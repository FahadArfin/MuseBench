//! Resolve only explicit references inside the validated, held ZIP snapshot.
//! No archive string is an OS path, hyperlink, executable, or model input.
use super::{deadline_check, zip::Entry, Conversation, Export};
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{collections::HashMap, sync::Arc, time::Instant};

// Base64 plus descriptors must fit a 1 MiB history metadata row. The selected
// payload plus text, dates and names must fit the 8 MiB imported chat reader.
pub const MESSAGE_ATTACHMENTS: usize = 8;
pub const ARCHIVE_MESSAGE_IMAGES: usize = 4;
pub const ARCHIVE_MESSAGE_ATTACHMENTS: usize = MESSAGE_ATTACHMENTS + ARCHIVE_MESSAGE_IMAGES;
pub const ARCHIVE_IMAGE_BYTES: usize = 8 * 1024 * 1024;
pub const ARCHIVE_PART_IMAGE_BYTES: usize = ARCHIVE_MESSAGE_IMAGES * ARCHIVE_IMAGE_BYTES;
pub const ARCHIVE_IMAGE_TOTAL: usize = 64 * 1024 * 1024;
pub const MESSAGE_ATTACHMENT_BYTES: usize = 704 * 1024;
pub const SELECTED_ATTACHMENT_BYTES: usize = 2 * 1024 * 1024;
pub const CONVERSATION_ATTACHMENTS: usize = 512;
const PER_ARCHIVE: usize = 8192;
const PATH_BYTES: usize = 1024;

// The fingerprint includes the name, exact byte count and SHA-256. Exclude
// payloads from both debug output and generic conversation serialization.
#[derive(Clone, Serialize)]
pub struct Attachment {
    name: String,
    size: usize,
    sha256: String,
    #[serde(skip)]
    bytes: Arc<[u8]>,
    #[serde(skip)]
    archive_image_mime: Option<String>,
}

impl std::fmt::Debug for Attachment {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Attachment").field("size", &self.size).finish_non_exhaustive()
    }
}

impl Attachment {
    pub fn from_bytes(name: &str, bytes: &[u8]) -> Option<Self> {
        if !leaf(name) || bytes.len() > MESSAGE_ATTACHMENT_BYTES {
            return None;
        }
        Some(Self {
            name: name.to_owned(),
            size: bytes.len(),
            sha256: format!("{:x}", Sha256::digest(bytes)),
            bytes: bytes.into(),
            archive_image_mime: None,
        })
    }

    pub fn from_archive_image(name: &str, bytes: &[u8], mime: &str) -> Option<Self> {
        if !leaf(name) || bytes.is_empty() || bytes.len() > ARCHIVE_IMAGE_BYTES
            || !archive_image_matches(bytes, mime) {
            return None;
        }
        Some(Self {
            name: name.to_owned(),
            size: bytes.len(),
            sha256: format!("{:x}", Sha256::digest(bytes)),
            bytes: bytes.into(),
            archive_image_mime: Some(mime.to_owned()),
        })
    }

    pub fn archive_image_mime(&self) -> Option<&str> { self.archive_image_mime.as_deref() }
    pub fn name(&self) -> &str { &self.name }
    pub fn sha256(&self) -> &str { &self.sha256 }
    pub fn bytes(&self) -> &[u8] { &self.bytes }
}

fn archive_image_matches(bytes: &[u8], mime: &str) -> bool {
    match mime {
        "image/png" => bytes.starts_with(b"\x89PNG\r\n\x1a\n") && bytes.get(12..16) == Some(b"IHDR"),
        "image/jpeg" => bytes.starts_with(&[0xff, 0xd8, 0xff]) && bytes.ends_with(&[0xff, 0xd9]),
        "image/webp" => bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP")
            && bytes.get(4..8).and_then(|size| size.try_into().ok()).map(u32::from_le_bytes)
                .is_some_and(|size| usize::try_from(size).ok().and_then(|n| n.checked_add(8)) == Some(bytes.len())),
        _ => false,
    }
}

pub(super) fn leaf(name: &str) -> bool {
    !name.is_empty() && name.len() <= 255 && name.trim() == name
        && !name.ends_with('.') && !name.chars().any(|c| c.is_control() || matches!(c,
            '/' | '\\' | ':' | '?' | '#' | '%' | '*' | '<' | '>' | '|' | '"'
            | '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}' | '\u{feff}'))
}

fn relative(path: &str) -> Option<String> {
    if path.len() > PATH_BYTES || !path.split(['/', '\\']).all(leaf) { return None; }
    Some(path.replace('\\', "/"))
}

fn member_id(stem: &str) -> Option<&str> {
    // Portable MuseBench image IDs and file object names can be SHA-256.
    if let Some(hash) = stem.get(..64).filter(|s| s.bytes().all(|b| b.is_ascii_hexdigit())) {
        if matches!(stem.as_bytes().get(64), None | Some(b'.')) { return Some(hash); }
    }
    // ChatGPT file IDs may have a dash followed by the original filename.
    if let Some(rest) = stem.strip_prefix("file-").or_else(|| stem.strip_prefix("file_")) {
        let token = rest.split(['-', '.', '_']).next()?;
        if !token.is_empty() && token.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return Some(&stem[..5 + token.len()]);
        }
    }
    // Claude exports can use the file UUID as a filename or a parent folder.
    let id = stem.get(..36)?;
    (id.bytes().enumerate().all(|(i, b)| match i {
        8 | 13 | 18 | 23 => b == b'-',
        _ => b.is_ascii_hexdigit(),
    }) && matches!(stem.as_bytes().get(36), None | Some(b'.' | b'-'))).then_some(id)
}

fn supplied<'a>(value: &'a Value, fields: &[&str]) -> Option<&'a str> {
    fields.iter().find_map(|key| value[*key].as_str())
}

// MIME and extension are only hints. The ZIP member is CRC checked,
// signature checked and decoded before it can become an external image.
fn image_hint(reference: &Value, member: &[u8]) -> Result<Option<&'static str>, ()> {
    let mut mime = None;
    let mut add = |candidate: &'static str| {
        if mime.replace(candidate).is_some_and(|previous| previous != candidate) {
            return Err(());
        }
        Ok(())
    };
    for key in ["mime", "mime_type", "mimeType", "file_type", "fileType", "content_type"] {
        let Some(value) = reference[key].as_str() else { continue };
        match value.to_ascii_lowercase().as_str() {
            "image/png" | "png" => add("image/png")?,
            "image/jpeg" | "image/jpg" | "jpg" | "jpeg" => add("image/jpeg")?,
            "image/webp" | "webp" => add("image/webp")?,
            _ => {}
        }
    }
    for name in [std::str::from_utf8(member).ok(), supplied(reference, &["file_name", "fileName", "filename", "name"])]
        .into_iter().flatten()
    {
        let Some((_, extension)) = name.rsplit_once('.') else { continue };
        match extension.to_ascii_lowercase().as_str() {
            "png" => add("image/png")?,
            "jpeg" | "jpg" => add("image/jpeg")?,
            "webp" => add("image/webp")?,
            _ => {}
        }
    }
    Ok(mime)
}

pub(super) struct Assets<'a> {
    files: Vec<Entry<'a>>,
    paths: HashMap<String, usize>,
    ids: HashMap<String, Option<usize>>,
    // Separate the native signature-only cache from fully decoded images.
    checked: HashMap<(usize, Option<String>, bool), Option<Attachment>>,
    pub(super) validator: Option<super::ImageValidator>,
    prefix: Option<String>,
    remaining: usize,
    archive_image_remaining: usize,
    image_inspection_remaining: usize,
    deadline: Instant,
}

impl<'a> Assets<'a> {
    pub(super) fn new(files: Vec<Entry<'a>>, remaining: usize, deadline: Instant) -> Result<Self, String> {
        let mut paths = HashMap::new();
        let mut ids = HashMap::new();
        for (i, file) in files.iter().enumerate() {
            deadline_check(deadline)?;
            let Some(path) = std::str::from_utf8(file.name).ok().and_then(relative) else { continue; };
            // An ID alone must name exactly one file, even across subfolders.
            let mut parts = path.rsplit('/');
            let name = parts.next().unwrap_or_default();
            let folder = parts.next().unwrap_or_default();
            for id in [member_id(name), member_id(folder).filter(|&id| id == folder)].into_iter().flatten() {
                ids.entry(id.to_owned()).and_modify(|old| {
                    if *old != Some(i) { *old = None; }
                }).or_insert(Some(i));
            }
            paths.insert(path, i);
        }
        Ok(Self { files, paths, ids, checked: HashMap::new(), validator: None, prefix: None, remaining, archive_image_remaining: ARCHIVE_IMAGE_TOTAL, image_inspection_remaining: ARCHIVE_IMAGE_TOTAL, deadline })
    }

    pub(super) fn scope(&mut self, document: &[u8]) {
        self.prefix = std::str::from_utf8(document).ok().and_then(relative)
            .map(|path| path.rsplit_once('/').map_or(String::new(), |(p, _)| format!("{p}/")));
    }

    fn locate(&self, reference: &Value) -> Option<usize> {
        let prefix = self.prefix.as_deref()?;
        let mut explicit = None;
        for key in ["archivePath", "archive_path", "zipPath", "zip_path", "file_path", "filePath", "path"] {
            if reference[key].is_null() { continue; }
            let path = reference[key].as_str()?;
            if explicit.replace(path).is_some_and(|previous| previous != path) { return None; }
        }
        let pointer = reference["asset_pointer"].as_str().or_else(|| reference.as_str());
        let by_id = |id: &str| {
            if id.len() > 255 || member_id(id)? != id { return None; }
            let i = self.ids.get(id).copied().flatten()?;
            let path = relative(std::str::from_utf8(self.files[i].name).ok()?)?;
            path.starts_with(prefix).then_some(i)
        };
        let mut path = explicit;
        if let Some(p) = pointer {
            if explicit.is_some_and(|path| path != p) { return None; }
            if let Some(id) = p.strip_prefix("file-service://").or_else(|| p.strip_prefix("sediment://")) {
                return by_id(id);
            }
            path = Some(p);
        }
        if path.is_none() {
            if let Some(id) = supplied(reference, &["file_id", "fileId", "id", "uuid"]) {
                if self.ids.contains_key(id) || id.starts_with("file-") || id.starts_with("file_") {
                    return by_id(id);
                }
            }
            // A remote URL must never silently degrade to a local basename.
            if ["url", "uri", "href", "src", "asset_pointer"].iter().any(|k| !reference[*k].is_null()) {
                return None;
            }
            path = supplied(reference, &["file_name", "fileName", "filename", "name"]);
        }
        let hash = supplied(reference, &["sha256", "sha256Hash", "hash", "id"])
            .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()));
        if let Some(id) = hash.filter(|s| pointer.is_none() && self.ids.contains_key(*s)
            && supplied(reference, &["archivePath", "archive_path", "zipPath", "zip_path"]).is_none())
        {
            if let Some(path) = path { relative(path)?; }
            return by_id(id);
        }
        let name = relative(path?)?;
        if name.contains('/') {
            // A path is precise. Never retry an unresolved path as a leaf.
            let local = self.paths.get(&format!("{prefix}{name}")).copied();
            let absolute = self.paths.get(&name).copied().filter(|_| name.starts_with(prefix));
            return match (local, absolute) {
                (Some(a), Some(b)) if a != b => None,
                _ => local.or(absolute),
            };
        }
        let mut found = None;
        for dir in ["", "files/", "attachments/", "images/", "uploads/"] {
            if let Some(&i) = self.paths.get(&format!("{prefix}{dir}{name}")) {
                if found.replace(i).is_some() { return None; }
            }
        }
        found
    }

    pub(super) fn for_message<'v>(
        &mut self, refs: impl Iterator<Item = &'v Value>, export: &mut Export, row: &mut Conversation,
        mut details: Option<&mut super::ArchiveDetails>,
    ) -> Result<Vec<Attachment>, String> {
        let mut files = Vec::<Attachment>::new();
        let mut used = HashMap::<usize, usize>::new();
        let mut remaining = MESSAGE_ATTACHMENT_BYTES;
        let mut inline_count = 0;
        let mut image_count = 0;
        for (ordinal, reference) in refs.enumerate() {
            deadline_check(self.deadline)?;
            if reference["available"] == false { continue; }
            let Some(i) = self.locate(reference) else { continue; };
            let file = &self.files[i];
            // A retained copy uses the generic portable envelope. Only
            // explicit image descriptors opt it into the decoded image path.
            let portable_image = row.format == "MuseBench" && matches!(
                reference["mime"].as_str(), Some("image/png" | "image/jpeg" | "image/webp")
            );
            let external = details.is_none()
                && (portable_image || matches!(row.format.as_str(), "ChatGPT" | "Claude"));
            let image_mime = if details.is_some() {
                reference["mime"].as_str().filter(|m| matches!(*m, "image/png" | "image/jpeg" | "image/webp"))
            } else if external && self.validator.is_some() {
                let Ok(hint) = image_hint(reference, file.name) else { continue };
                hint
            } else {
                None
            };
            if ["size", "size_bytes", "sizeBytes", "file_size", "fileSize", "bytes"].iter().any(|key| {
                let n = &reference[*key];
                !n.is_null() && n.as_u64() != Some(file.size as u64)
            }) { continue; }
            let matches = |attachment: &Attachment| ["sha256", "sha256Hash", "hash", "id"].iter().all(|key| {
                let hash = &reference[*key];
                if *key == "id" && !hash.as_str().is_some_and(|s| s.len() == 64
                    && s.bytes().all(|b| b.is_ascii_hexdigit())) { return true; }
                hash.is_null() || hash.as_str().is_some_and(|s| s.eq_ignore_ascii_case(attachment.sha256()))
            });
            if let Some(&index) = used.get(&i) {
                // A ChatGPT attachment may also appear as a content pointer.
                if matches(&files[index]) && files[index].archive_image_mime() == image_mime {
                    if let Some(details) = details.as_deref_mut() {
                        details.references.get_mut(ordinal).ok_or("Invalid archive reference.")?.file = Some(index);
                    } else if !reference["annotation"].is_null() {
                        row.omitted_blocks += 1;
                    }
                    row.omitted_blocks -= 1;
                }
                continue;
            }
            let fits = if image_mime.is_some() {
                image_count < ARCHIVE_MESSAGE_IMAGES && file.size <= ARCHIVE_IMAGE_BYTES
                    && file.size <= self.archive_image_remaining
            } else {
                inline_count < MESSAGE_ATTACHMENTS && file.size <= remaining && file.size <= self.remaining
            };
            let conversation_limit = if image_mime.is_some() {
                ARCHIVE_PART_IMAGE_BYTES.saturating_sub(row.image_bytes)
            } else {
                SELECTED_ATTACHMENT_BYTES.saturating_sub(row.attachment_bytes)
            };
            if !fits || details.is_none() && (file.size > conversation_limit
                    || files.len() >= MESSAGE_ATTACHMENTS || row.attachment_count >= CONVERSATION_ATTACHMENTS)
                || export.attachment_count >= PER_ARCHIVE
            {
                continue;
            }
            let name = supplied(reference, &["file_name", "fileName", "filename", "name"]).filter(|n| leaf(n))
                .or_else(|| std::str::from_utf8(file.name).ok()?.rsplit(['/', '\\']).next());
            let Some(name) = name else { continue; };
            // Inflate and CRC-check a member only once, including on a digest
            // mismatch. Charge all logical copies against the aggregate limit.
            if image_mime.is_none() { self.remaining -= file.size; }
            let cache_key = (i, image_mime.map(str::to_owned), external && image_mime.is_some());
            if let std::collections::hash_map::Entry::Vacant(slot) = self.checked.entry(cache_key.clone()) {
                if image_mime.is_some() {
                    // Bound work on malformed inputs independently of the bytes
                    // retained in chats. Cached references need no new inflate.
                    let Some(left) = self.image_inspection_remaining.checked_sub(file.size) else {
                        continue;
                    };
                    self.image_inspection_remaining = left;
                }
                let bytes = file.checked(self.deadline)?;
                let data = match image_mime {
                    Some(mime) => Attachment::from_archive_image(name, &bytes, mime),
                    None => Attachment::from_bytes(name, &bytes),
                };
                let accepted = data.filter(|_| match (external, image_mime) {
                    (true, Some(mime)) => self.validator.is_some_and(|decode| decode(&bytes, mime)),
                    _ => true,
                });
                deadline_check(self.deadline)?;
                // Cache a refused member as well. A repeated bad pointer must
                // not trigger another full raster decode.
                slot.insert(accepted);
            }
            let Some(Some(data)) = self.checked.get(&cache_key) else { continue; };
            if !matches(data) { continue; }
            let mut attachment = data.clone();
            attachment.name = name.to_owned();
            used.insert(i, files.len());
            if image_mime.is_some() {
                self.archive_image_remaining -= file.size;
                image_count += 1;
                row.image_bytes += file.size;
                export.image_bytes += file.size;
            } else {
                inline_count += 1;
                remaining -= file.size;
                row.attachment_bytes += file.size;
                export.attachment_bytes += file.size;
            }
            row.attachment_count += 1;
            row.omitted_blocks -= 1;
            if let Some(details) = details.as_deref_mut() {
                details.references.get_mut(ordinal).ok_or("Invalid archive reference.")?.file = Some(files.len());
            } else if !reference["annotation"].is_null() { row.omitted_blocks += 1; }
            export.attachment_count += 1;
            files.push(attachment);
        }
        Ok(files)
    }
}

#[cfg(test)]
#[test]
fn archive_image_webp_rejects_oversized_length() {
    let bytes = b"RIFF\xff\xff\xff\xffWEBP";
    assert!(!archive_image_matches(bytes, "image/webp"));
    assert!(archive_image_matches(b"RIFF\x04\x00\x00\x00WEBP", "image/webp"));
}
