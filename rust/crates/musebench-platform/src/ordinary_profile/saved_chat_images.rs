// Only the original chat's image references and completed run captures are
// eligible. A gallery index never accepts an arbitrary path or image digest.
use super::*;

mod catalog { include!("chat_image_catalog.rs"); }
pub use catalog::ChatImageCatalog;

const GALLERY_LIMIT: usize = 100;
const MAX_IMAGE_BYTES: usize = 8 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SavedChatImage {
    pub name: String,
    pub kind: String,
    pub path: Option<String>,
}

#[derive(PartialEq, Eq)]
struct Upload {
    id: String,
    mime: String,
    bytes: u64,
}

#[derive(PartialEq, Eq)]
enum Source {
    History {
        message: String,
        revision: String,
        image: Upload,
        image_revision: String,
    },
    Prompt {
        queue_id: Option<String>,
        revision: [u8; 32],
        image: Upload,
    },
    Run(Capture),
}

#[derive(PartialEq, Eq)]
struct Capture {
    run: String,
    revision: String,
    path: String,
    hash: String,
    added: bool,
}

#[derive(Default)]
struct Manifest {
    seen: BTreeSet<String>,
    items: Vec<SavedChatImage>,
    sources: Vec<Source>,
    omitted: usize,
}

pub struct SavedChatImages {
    owner: OrdinaryProjectDocuments,
    items: Vec<SavedChatImage>,
    sources: Vec<Source>,
    omitted: usize,
}

impl Manifest {
    fn read(owner: &OrdinaryProjectDocuments, deadline: Instant, current: &dyn Fn() -> bool) -> Result<Self> {
        let (project, task) = (owner.project.as_str(), owner.task.as_str());
        if !current() {
            return Err(Stale);
        }
        let list = snapshot(owner, deadline, |db| {
            let mut list = Manifest::default();
            OrdinarySourceRoots::visit_saved_chat_images(
                db, project, task, &owner.location, deadline, current,
                |message, revision, role, item, image_revision| {
                    list.upload(item, role == "assistant", |image| Source::History {
                        message: message.into(),
                        revision: revision.into(),
                        image,
                        image_revision,
                    });
                },
            )?;
            if !current() {
                return Err(Stale);
            }
            for (queue_id, prompt) in SavedQueue::gallery_prompts(db, project, task)? {
                let revision = prompt_revision(&prompt);
                for item in prompt["images"].as_array().into_iter().flatten() {
                    list.upload(item, false, |image| Source::Prompt {
                        queue_id: queue_id.clone(), revision, image,
                    });
                }
            }
            for capture in captures(db, owner, deadline, None, current)? {
                list.captured(capture);
            }
            Ok(list)
        })?;
        Ok(list)
    }

    fn add(&mut self, key: &str, entry: SavedChatImage, source: Source) {
        if !self.seen.insert(key.into()) {
            return;
        }
        if self.items.len() == GALLERY_LIMIT {
            self.omitted += 1;
            return;
        }
        self.items.push(entry);
        self.sources.push(source);
    }

    fn upload(&mut self, image: &Value, created: bool, source: impl FnOnce(Upload) -> Source) {
        let Some(id) = image["id"].as_str() else { return };
        let Some(name) = image["name"].as_str() else { return };
        if name.chars().any(|c| c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')) {
            return;
        }
        let entry = SavedChatImage {
            name: name.into(),
            kind: if created { "created" } else { "uploaded" }.into(),
            path: None,
        };
        let (Some(mime), Some(bytes)) = (image["mime"].as_str(), image["bytes"].as_u64()) else {
            return;
        };
        self.add(id, entry, source(Upload { id: id.into(), mime: mime.into(), bytes }));
    }

    fn captured(&mut self, capture: Capture) {
        let path = capture.path.clone();
        let entry = SavedChatImage {
            name: path.rsplit('/').next().unwrap_or_default().into(),
            kind: if capture.added { "created" } else { "modified" }.into(),
            path: Some(path.clone()),
        };
        self.add(&path, entry, Source::Run(capture));
    }
}

fn snapshot<T>(
    owner: &OrdinaryProjectDocuments,
    deadline: Instant,
    read: impl FnOnce(&Connection) -> Result<T>,
) -> Result<T> {
    if Instant::now() >= deadline {
        return Err(Unsupported);
    }
    owner.roots.read_existing_task_snapshot(&owner.task, deadline, |db| {
        current_schema(db)?;
        let active: bool = db.query_row(
            "SELECT EXISTS (
                SELECT 1 FROM app a JOIN tasks t ON t.id=?1 JOIN projects p ON p.id=?2
                 WHERE a.id=1 AND json_extract(a.json,'$.task.id')=t.id
                   AND json_extract(a.json,'$.task.projectId')=p.id
                   AND json_extract(a.json,'$.activeProject.id')=p.id
                   AND json_extract(a.json,'$.activeProject.root')=?3
                   AND json_extract(t.json,'$.id')=t.id AND json_extract(t.json,'$.projectId')=p.id
                   AND coalesce(json_type(t.json,'$.archived'),'false')='false'
                   AND json_extract(p.json,'$.id')=p.id AND json_extract(p.json,'$.root')=?3
                   AND length(CAST(a.json AS BLOB))<=?4 AND length(CAST(t.json AS BLOB))<=?4
                   AND length(CAST(p.json AS BLOB))<=?4
            )",
            params![owner.task, owner.project, owner.location, MEMBERS_LIMIT],
            |row| row.get(0),
        )?;
        if !active {
            return Err(Stale);
        }
        read(db)
    })?.ok_or(Stale)?
}

fn prompt_revision(prompt: &Value) -> [u8; 32] {
    Sha256::digest(prompt.to_string().as_bytes()).into()
}

fn prompt_image(
    owner: &OrdinaryProjectDocuments,
    queue_id: &Option<String>,
    revision: &[u8; 32],
    image: &str,
    deadline: Instant,
) -> Result<Value> {
    snapshot(owner, deadline, |db| {
        let prompts = SavedQueue::gallery_prompts(db, &owner.project, &owner.task)?;
        let (_, prompt) = prompts.iter().find(|(id, _)| id == queue_id).ok_or(Stale)?;
        if &prompt_revision(prompt) != revision {
            return Err(Stale);
        }
        prompt["images"].as_array().into_iter().flatten()
            .find(|item| item["id"] == image).cloned().ok_or(Stale)
    })
}

fn image_path(path: &str) -> bool {
    path.encode_utf16().take(1000).count() < 1000
        && path.rsplit_once('.').is_some_and(|(_, ext)| {
            matches!(ext.to_ascii_lowercase().as_str(), "png" | "jpg" | "jpeg" | "webp")
        })
        && OrdinaryProjectDocuments::supports_link(path)
}

fn digest_text(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
}

// Project only the saved per-run review rows. Task changes, Markdown links,
// before-snapshots and unreviewed project files cannot become image candidates.
fn captures(
    db: &Connection,
    owner: &OrdinaryProjectDocuments,
    deadline: Instant,
    only: Option<&str>,
    current: &dyn Fn() -> bool,
) -> Result<Vec<Capture>> {
    let mut runs = db.prepare(
        "WITH records AS (
             SELECT item.key AS ordinal, CASE WHEN item.type='object'
                       AND json_type(item.value,'$.id')='text' AND length(json_extract(item.value,'$.id'))<=200
                       THEN json_extract(item.value,'$.id') END AS id
               FROM tasks t, json_each(t.json,'$.runs') item
              WHERE t.id=?1 AND json_type(t.json,'$.runs')='array'
         )
         SELECT id, count(*) OVER (PARTITION BY id)
           FROM records ORDER BY ordinal DESC LIMIT 40",
    )?;
    let mut files = db.prepare(
        "WITH saved AS MATERIALIZED (
            SELECT json_extract(json,'$.revision') AS revision,
                   json_extract(json,'$.files') AS files
              FROM run_changes
             WHERE task_id=?1 AND run_id=?2 AND length(CAST(json AS BLOB))<=?4
               AND json_extract(json,'$.taskId')=task_id AND json_extract(json,'$.runId')=run_id
               AND json_extract(json,'$.root')=?3 AND json_extract(json,'$.status')='complete'
               AND json_type(json,'$.revision')='text' AND length(json_extract(json,'$.revision'))=64
               AND json_type(json,'$.files')='array' AND json_array_length(json,'$.files')<=100
         )
         SELECT saved.revision, json_extract(file.value,'$.path'),
                json_extract(file.value,'$.afterHash'), json_extract(file.value,'$.status')
           FROM saved, json_each(saved.files) file
          WHERE file.type='object' AND json_type(file.value,'$.afterHash')='text'
            AND length(json_extract(file.value,'$.afterHash'))=64
            AND json_type(file.value,'$.path')='text' AND length(json_extract(file.value,'$.path'))<1000
            AND json_extract(file.value,'$.status') IN ('added','modified')
          ORDER BY file.key",
    )?;
    let mut out = Vec::new();
    let mut rows = runs.query([&owner.task])?;
    while let Some(row) = rows.next()? {
        if Instant::now() >= deadline || !current() {
            return Err(Unsupported);
        }
        let Some(run) = row.get::<_, Option<String>>(0)? else { continue };
        if !valid_id(&run) || row.get::<_, i64>(1)? != 1 || only.is_some_and(|id| id != run) {
            continue;
        }
        let mut found = files.query(params![owner.task, run, owner.location, MEMBERS_LIMIT])?;
        while let Some(file) = found.next()? {
            if Instant::now() >= deadline || !current() {
                return Err(Unsupported);
            }
            let path: String = file.get(1)?;
            let hash: String = file.get(2)?;
            let Some(revision) = file.get::<_, Option<String>>(0)? else { continue };
            if !image_path(&path) || !digest_text(&hash) || !digest_text(&revision) {
                continue;
            }
            out.push(Capture {
                run: run.clone(),
                revision,
                path,
                hash,
                added: file.get::<_, String>(3)? == "added",
            });
            if out.len() == GALLERY_LIMIT {
                return Ok(out);
            }
        }
    }
    Ok(out)
}

fn confirm_capture(
    owner: &OrdinaryProjectDocuments,
    expected: &Capture,
    deadline: Instant,
) -> Result<()> {
    snapshot(owner, deadline, |db| {
        let entries = captures(db, owner, deadline, Some(&expected.run), &|| true)?;
        let mut matching = entries.iter().filter(|c| c.path == expected.path);
        if matching.next() != Some(expected) || matching.next().is_some() {
            return Err(Stale);
        }
        Ok(())
    })
}

fn captured_pixels(
    owner: &OrdinaryProjectDocuments,
    capture: &Capture,
    deadline: Instant,
) -> Result<image::RgbaImage> {
    confirm_capture(owner, capture, deadline)?;
    let root = &owner.ancestry.first().ok_or(Stale)?.file;
    // Keep the entire parent chain and deny-write regular file open across
    // hashing, decoding and the final run ownership check.
    let (folders, file, stamp) = outputs::resolve(root, &capture.path, deadline)?;
    if !(8..=MAX_IMAGE_BYTES as u64).contains(&stamp.size) {
        return Err(Unsupported);
    }
    let bytes = bounded_bytes(&file, MAX_IMAGE_BYTES)?;
    if bytes.len() as u64 != stamp.size || format!("{:x}", Sha256::digest(&bytes)) != capture.hash {
        return Err(Stale);
    }
    let mime = match image::guess_format(&bytes).ok() {
        Some(image::ImageFormat::Png) => "image/png",
        Some(image::ImageFormat::Jpeg) => "image/jpeg",
        Some(image::ImageFormat::WebP) => "image/webp",
        _ => return Err(Unsupported),
    };
    if Instant::now() >= deadline {
        return Err(Unsupported);
    }
    let pixels = crate::image_media::decode_raster(&bytes, mime).ok_or(Unsupported)?.into_rgba8();
    confirm_capture(owner, capture, deadline)?;
    if !stamp.same(Fingerprint::read(&file)?, false) {
        return Err(Stale);
    }
    drop(folders);
    Ok(pixels)
}

impl SavedChatImages {
    pub fn read(
        profile: Arc<OrdinaryProfile>,
        project: &str,
        task: &str,
        deadline: Instant,
    ) -> Result<Self> {
        let owner = OrdinaryProjectDocuments::hold(profile, project, task, deadline)?;
        let list = Manifest::read(&owner, deadline, &|| true)?;
        owner.verify(deadline)?;
        Ok(Self { owner, items: list.items, sources: list.sources, omitted: list.omitted })
    }

    pub fn items(&self) -> &[SavedChatImage] {
        &self.items
    }

    pub fn omitted(&self) -> usize {
        self.omitted
    }

    pub fn pixels(&self, index: usize, deadline: Instant) -> Result<image::RgbaImage> {
        let source = self.sources.get(index).ok_or(Stale)?;
        let owner = &self.owner;
        owner.verify(deadline)?;
        let pixels = match source {
            Source::History { message, revision, image, image_revision } => {
                owner.roots.profile.saved_message_image(
                    &owner.project, &owner.task, message, revision, &image.id, image_revision, deadline,
                )?.0
            }
            Source::Prompt { queue_id, revision, image } => {
                let item = prompt_image(owner, queue_id, revision, &image.id, deadline)?;
                let bytes = owner.roots.saved_screenshot_bytes(&owner.project, &item)?;
                if Instant::now() >= deadline {
                    return Err(Unsupported);
                }
                let mime = item["mime"].as_str().ok_or(Unsupported)?;
                let pixels = crate::image_media::decode_raster(&bytes, mime)
                    .ok_or(Unsupported)?.into_rgba8();
                prompt_image(owner, queue_id, revision, &image.id, deadline)?;
                pixels
            }
            Source::Run(capture) => captured_pixels(owner, capture, deadline)?,
        };
        owner.verify(deadline)?;
        Ok(pixels)
    }
}
