// Connection-local visual inspection. Construction has no I/O. The runtime
// supplies the live, approved request predicate for every operation.
use super::*;
use base64::{engine::general_purpose::STANDARD, Engine as _};
use std::sync::OnceLock;

mod format { include!("chat_image_format.rs"); }

type Reply<T> = std::result::Result<T, &'static str>;
const CHANGED: &str = "The image or its project changed. Retry from the current chat.";
const UNAVAILABLE: &str = "Open the original active chat to view its images.";
const MISSING: &str = "The image is no longer part of this chat. List the images again.";
const INVALID: &str = "The image is invalid, unsupported, or exceeds the image limits.";
const BAD_PATH: &str = "Choose a regular PNG, JPEG or WebP inside the current project.";
const OUTPUT_LIMIT: &str = "Image output exceeds the visual inspection limit.";
const INPUT_BYTES: usize = 20 * 1024 * 1024;
const MAX_JSON: usize = 8 * 1024 * 1024;
// Leave room for the transport's untrusted-data envelope.
const MAX_METADATA: usize = 127 * 1024;

struct Call<'a> {
    deadline: Instant,
    current: &'a dyn Fn() -> bool,
}

impl Call<'_> {
    fn check(&self) -> Reply<()> {
        if Instant::now() >= self.deadline || !(self.current)() {
            return Err(UNAVAILABLE);
        }
        Ok(())
    }

    fn verify(&self, owner: &OrdinaryProjectDocuments) -> Reply<()> {
        self.check()?;
        owner.verify(self.deadline).map_err(|_| UNAVAILABLE)?;
        self.check()
    }
}

struct Listed {
    id: String,
    item: SavedChatImage,
    source: Source,
}

impl Listed {
    fn metadata(&self) -> Value {
        let name = self.item.name.rsplit(['/', '\\']).next()
            .filter(|name| !name.is_empty()).unwrap_or("image");
        let mut value = json!({"id":self.id, "name":name, "kind":self.item.kind});
        if let Some(path) = &self.item.path {
            value["path"] = json!(path);
        }
        value
    }

    fn verify(&self, owner: &OrdinaryProjectDocuments, call: &Call<'_>) -> Reply<()> {
        call.verify(owner)?;
        // Require current membership as well as the same message, prompt or
        // capture revision. A moved queue image needs a newly approved list.
        let fresh = Manifest::read(owner, call.deadline, call.current).map_err(|_| UNAVAILABLE)?;
        if !fresh.items.iter().zip(&fresh.sources)
            .any(|(item, source)| item == &self.item && source == &self.source)
        {
            return Err(MISSING);
        }
        call.check()
    }
}

pub struct ChatImageCatalog {
    profile: Arc<OrdinaryProfile>,
    project_id: String,
    task: String,
    owner: OnceLock<OrdinaryProjectDocuments>,
    listed: Vec<Listed>,
}

impl ChatImageCatalog {
    pub fn new(profile: Arc<OrdinaryProfile>, project: &str, task: &str) -> Self {
        Self {
            profile,
            project_id: project.into(),
            task: task.into(),
            owner: OnceLock::new(),
            listed: Vec::new(),
        }
    }

    fn owner(&self, call: &Call<'_>) -> Reply<&OrdinaryProjectDocuments> {
        call.check()?;
        if self.owner.get().is_none() {
            let owner = OrdinaryProjectDocuments::hold(
                self.profile.clone(), &self.project_id, &self.task, call.deadline,
            ).map_err(|_| UNAVAILABLE)?;
            call.check()?;
            let _ = self.owner.set(owner);
        }
        let owner = self.owner.get().ok_or(UNAVAILABLE)?;
        call.verify(owner)?;
        Ok(owner)
    }

    pub fn list(&mut self, deadline: Instant, current: impl Fn() -> bool) -> Reply<Value> {
        let call = Call { deadline, current: &current };
        let previous = std::mem::take(&mut self.listed);
        let owner = self.owner(&call)?;
        let manifest = Manifest::read(owner, deadline, &current).map_err(|_| UNAVAILABLE)?;
        let mut listed = Vec::new();
        let mut items = Vec::new();
        let mut omitted = manifest.omitted;
        let mut remaining = MAX_METADATA - 128;
        for (item, source) in manifest.items.into_iter().zip(manifest.sources) {
            call.check()?;
            let id = if let Some(old) = previous.iter().find(|e| e.source == source && e.item == item) {
                old.id.clone()
            } else {
                // Never turn the caller's ID into a path or an upload hash.
                let mut random = [0u8; 32];
                getrandom::fill(&mut random).map_err(|_| UNAVAILABLE)?;
                let kind = if matches!(&source, Source::Run(_)) { "file" } else { "upload" };
                format!("{kind}:{:x}", Sha256::digest(random))
            };
            let entry = Listed { id, item, source };
            let value = entry.metadata();
            let size = value.to_string().len() + 1;
            if size > remaining {
                omitted += 1;
                continue;
            }
            remaining -= size;
            items.push(value);
            listed.push(entry);
        }
        let result = json!({"items":items, "omitted":omitted});
        call.verify(owner)?;
        self.listed = listed;
        Ok(result)
    }

    pub fn chat(&self, id: &str, deadline: Instant, current: impl Fn() -> bool) -> Reply<Value> {
        let call = Call { deadline, current: &current };
        call.check()?;
        if id.is_empty() || id.len() > 200 {
            return Err(MISSING);
        }
        let listed = self.listed.iter().find(|entry| entry.id == id).ok_or(MISSING)?;
        let owner = self.owner.get().ok_or(MISSING)?;
        listed.verify(owner, &call)?;
        let metadata = listed.metadata();
        let result = match &listed.source {
            Source::History { image, .. } | Source::Prompt { image, .. } => {
                let reference = json!({
                    "id":image.id, "bytes":image.bytes, "mime":image.mime, "name":listed.item.name
                });
                call.check()?;
                let bytes = owner.roots.saved_screenshot_bytes(&owner.project, &reference)
                    .map_err(|_| CHANGED)?;
                normalize(&bytes, &image.mime, Some(&image.id), metadata, &call)?
            }
            Source::Run(capture) => {
                confirm_capture(owner, capture, deadline).map_err(|_| CHANGED)?;
                project_image(owner, &capture.path, Some(&capture.hash), metadata, &call)?
            }
        };
        listed.verify(owner, &call)?;
        Ok(result)
    }

    pub fn project(&self, path: &str, deadline: Instant, current: impl Fn() -> bool) -> Reply<Value> {
        let call = Call { deadline, current: &current };
        call.check()?;
        if path.is_empty() || path.encode_utf16().take(4097).count() > 4096
            || path.starts_with(['/', '\\']) || path.chars().any(char::is_control)
        {
            return Err(BAD_PATH);
        }
        let owner = self.owner(&call)?;
        let relative = relative_path(owner, path)?;
        let name = relative.rsplit('/').next().ok_or(BAD_PATH)?;
        let metadata = json!({"path":relative,"name":name});
        project_image(owner, &relative, None, metadata, &call)
    }
}

// An absolute DOS path is a spelling of a project-relative name only. No
// filesystem operation below takes a caller-supplied absolute path.
fn relative_path(owner: &OrdinaryProjectDocuments, path: &str) -> Reply<String> {
    let bytes = path.as_bytes();
    let relative = if bytes.len() >= 3 && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':' && matches!(bytes[2], b'/' | b'\\')
    {
        let dos = owner.workspace.cwd.to_str().ok_or(BAD_PATH)?;
        let root = dos.strip_prefix(r"\\?\").unwrap_or(dos).trim_end_matches('\\');
        let normalized = path.replace('/', "\\");
        let candidate = normalized.get(..root.len()).ok_or(BAD_PATH)?;
        if !same_path(candidate, root) {
            return Err(BAD_PATH);
        }
        normalized[root.len()..].strip_prefix('\\').ok_or(BAD_PATH)?.replace('\\', "/")
    } else {
        if path.contains('\\') {
            return Err(BAD_PATH);
        }
        path.into()
    };
    if !OrdinaryProjectDocuments::supports_link(&relative) || expected_mime(&relative).is_none() {
        return Err(BAD_PATH);
    }
    Ok(relative)
}

fn expected_mime(path: &str) -> Option<&'static str> {
    match path.rsplit_once('.')?.1.to_ascii_lowercase().as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "webp" => Some("image/webp"),
        _ => None,
    }
}

fn project_image(
    owner: &OrdinaryProjectDocuments,
    path: &str,
    hash: Option<&str>,
    metadata: Value,
    call: &Call<'_>,
) -> Reply<Value> {
    let mime = expected_mime(path).ok_or(BAD_PATH)?;
    call.verify(owner)?;
    let root = &owner.ancestry.first().ok_or(UNAVAILABLE)?.file;
    let (folders, file, stamp) = outputs::resolve(root, path, call.deadline).map_err(|_| BAD_PATH)?;
    let canonical = normalized_path(&file, 0).map_err(|_| CHANGED)?;
    let expected = owner.workspace.cwd.join(path.replace('/', "\\"));
    if !same_path(&canonical, expected.to_str().ok_or(CHANGED)?) {
        return Err(CHANGED);
    }
    if !(12..=INPUT_BYTES as u64).contains(&stamp.size) {
        return Err(INVALID);
    }
    let mut bytes = vec![0u8; stamp.size as usize];
    let mut offset = 0;
    while offset < bytes.len() {
        call.check()?;
        let end = (offset + 64 * 1024).min(bytes.len());
        let count = file.seek_read(&mut bytes[offset..end], offset as u64).map_err(|_| CHANGED)?;
        if count == 0 {
            return Err(CHANGED);
        }
        offset += count;
    }
    let value = normalize(&bytes, mime, hash, metadata, call)?;
    // Keep deny-write handles open across decoding. Confirm the named chain
    // still resolves to the held project, directories and file before release.
    let (parents, named, current) = outputs::resolve(root, path, call.deadline).map_err(|_| CHANGED)?;
    if !stamp.same(current, false)
        || !stamp.same(Fingerprint::read(&file).map_err(|_| CHANGED)?, false)
        || normalized_path(&named, 0).map_err(|_| CHANGED)? != canonical
        || parents.len() != folders.len()
    {
        return Err(CHANGED);
    }
    for (a, b) in parents.iter().zip(&folders) {
        if file_identity(&a.file).map_err(|_| CHANGED)? != file_identity(&b.file).map_err(|_| CHANGED)? {
            return Err(CHANGED);
        }
    }
    call.verify(owner)?;
    Ok(value)
}

fn normalize(
    bytes: &[u8],
    mime: &str,
    expected_hash: Option<&str>,
    mut value: Value,
    call: &Call<'_>,
) -> Reply<Value> {
    call.check()?;
    let hash = format!("{:x}", Sha256::digest(bytes));
    if expected_hash.is_some_and(|h| h != hash) {
        return Err(CHANGED);
    }
    let raster = format::decode(bytes, mime, call)?;
    let (width, height) = (raster.width(), raster.height());
    let long = width.max(height);
    let mut delivered = if long > 2048 {
        let scale = |n: u32| ((n * 2048 + long / 2) / long).max(1);
        (scale(width), scale(height))
    } else {
        (width, height)
    };
    // JPEG has no alpha. Flatten before resampling so fully transparent pixels
    // cannot contribute hidden color or create a dark border around the image.
    let raster = if raster.color().has_alpha() {
        let mut rgba = raster.into_rgba8();
        let channels: &mut [u8] = rgba.as_mut();
        for stripe in channels.chunks_mut(256 * 1024) {
            call.check()?;
            for pixel in stripe.chunks_exact_mut(4) {
                let alpha = u32::from(pixel[3]);
                for c in &mut pixel[..3] {
                    *c = ((u32::from(*c) * alpha + 255 * (255 - alpha) + 127) / 255) as u8;
                }
                pixel[3] = 255;
            }
        }
        image::DynamicImage::ImageRgba8(rgba)
    } else {
        raster
    };
    call.check()?;
    let mut rgb = if delivered == (width, height) {
        raster.into_rgb8()
    } else {
        let thumbnail = raster.thumbnail_exact(delivered.0, delivered.1);
        drop(raster);
        thumbnail.into_rgb8()
    };
    value["sha256"] = json!(hash);
    value["mimeType"] = json!(mime);
    value["originalWidth"] = json!(width);
    value["originalHeight"] = json!(height);
    value["imageDataUrl"] = json!("");
    const PREFIX: &str = "data:image/jpeg;base64,";
    for _ in 0..5 {
        call.check()?;
        let (w, h) = delivered;
        value["width"] = json!(w);
        value["height"] = json!(h);
        value["resized"] = json!(delivered != (width, height));
        let mut jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 90)
            .encode(rgb.as_raw(), w, h, image::ExtendedColorType::Rgb8)
            .map_err(|_| INVALID)?;
        call.check()?;
        // Base64 and the data URL prefix need no escaping in compact JSON.
        let size = value.to_string().len() + PREFIX.len() + 4 * jpeg.len().div_ceil(3);
        if size <= MAX_JSON {
            let mut url = String::with_capacity(PREFIX.len() + 4 * jpeg.len().div_ceil(3));
            url.push_str(PREFIX);
            STANDARD.encode_string(&jpeg, &mut url);
            value["imageDataUrl"] = Value::String(url);
            call.check()?;
            return Ok(value);
        }
        delivered = ((w * 3 / 4).max(1), (h * 3 / 4).max(1));
        rgb = image::imageops::thumbnail(&rgb, delivered.0, delivered.1);
    }
    Err(OUTPUT_LIMIT)
}
