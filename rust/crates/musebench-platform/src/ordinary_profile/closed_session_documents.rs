// Chat output candidates are display data. Only the matching project owner
// can resolve one, through the same relative handles as folder navigation.
use super::*;

const LIMIT: usize = 500;

pub(super) struct Output {
    pub(super) path: String,
    folders: Vec<Identity>,
    stamp: Fingerprint,
}

fn decode_target(target: &str, root: &str) -> Option<String> {
    let mut target = if target.starts_with("file:") {
        let url = url::Url::parse(target).ok()?;
        if url.host_str().is_some_and(|s| !s.is_empty()) || url.query().is_some() {
            return None;
        }
        url.to_file_path().ok()?.to_str()?.to_owned()
    } else {
        let mut raw = target.split('#').next()?.bytes();
        let mut bytes = Vec::new();
        while let Some(b) = raw.next() {
            if b == b'%' {
                let high = char::from(raw.next()?).to_digit(16)?;
                let low = char::from(raw.next()?).to_digit(16)?;
                bytes.push((high * 16 + low) as u8);
            } else {
                bytes.push(b);
            }
        }
        String::from_utf8(bytes).ok()?
    };
    if let Some(relative) = target.strip_prefix("./") {
        target = relative.to_owned();
    }
    if std::path::Path::new(&target).is_absolute() {
        let normalized = target.replace('\\', "/");
        let base = root.replace('\\', "/");
        let base = base.trim_end_matches('/');
        if base.is_empty() || normalized.get(..base.len())?.to_lowercase() != base.to_lowercase() {
            return None;
        }
        target = normalized.get(base.len()..)?.strip_prefix('/')?.to_owned();
    }
    Some(target)
}

#[derive(Default)]
struct Candidates {
    seen: std::collections::BTreeSet<String>,
    ordered: Vec<String>,
}
impl Candidates {
    fn add(&mut self, path: &str) -> bool {
        if self.ordered.len() >= LIMIT {
            return false;
        }
        if path.len() <= 4000 && path.encode_utf16().count() <= 1000 {
            let normalized = path.replace('\\', "/");
            let relative = normalized.strip_prefix("./").unwrap_or(&normalized);
            if OrdinaryProjectDocuments::supports_link(relative) && self.seen.insert(relative.to_owned()) {
                self.ordered.push(relative.to_owned());
            }
        }
        self.ordered.len() < LIMIT
    }
    fn rows(&mut self, rows: &Value) {
        for item in rows.as_array().into_iter().flatten() {
            if let Some(path) = item["path"].as_str() {
                if !self.add(path) { break; }
            }
        }
    }
}

fn candidates(owner: &OrdinaryProjectDocuments, deadline: Instant) -> Result<Vec<String>> {
    let read = |db: &Connection| -> Result<String> {
        db.query_row(
            "SELECT t.json FROM tasks t JOIN app a ON a.id=1
              WHERE t.id=?1 AND json_extract(t.json,'$.projectId')=?2
                AND length(CAST(t.json AS BLOB))<=?3
                AND json_extract(a.json,'$.task.id')=t.id
                AND json_extract(a.json,'$.task.projectId')=?2
                AND json_extract(a.json,'$.activeProject.id')=?2
                AND json_extract(a.json,'$.activeProject.root')=?4",
            params![owner.task, owner.project, MEMBERS_LIMIT, owner.location],
            |r| r.get::<_, String>(0),
        ).optional()?.ok_or(Stale)
    };
    let raw = owner.roots.read_existing_task_snapshot(&owner.task, deadline, read)?.ok_or(Stale)??;
    let task: Value = serde_json::from_str(&raw).map_err(|_| Unsupported)?;
    let mut list = Candidates::default();
    list.rows(&task["changes"]);
    for run in task["runs"].as_array().into_iter().flatten() {
        if list.ordered.len() == LIMIT { break; }
        if Instant::now() >= deadline { return Err(Unsupported); }
        list.rows(&run["changes"]);
    }
    if let Some(messages) = task["messages"].as_array() {
        for message in messages.iter().skip(messages.len().saturating_sub(500)) {
            if list.ordered.len() == LIMIT { break; }
            if Instant::now() >= deadline { return Err(Unsupported); }
            list.rows(&message["files"]);
            list.rows(&message["sources"]);
            if let Some(text) = message["text"].as_str() {
                musebench_core::document_links::visit_session_files(text, |target| {
                    if Instant::now() >= deadline || list.ordered.len() == LIMIT { return false; }
                    decode_target(target, &owner.location).is_none_or(|path| list.add(&path))
                });
            }
        }
    }
    if Instant::now() >= deadline { return Err(Unsupported); }
    Ok(list.ordered)
}

pub(super) fn resolve(
    root: &File, path: &str, deadline: Instant,
) -> Result<(Vec<Folder>, File, Fingerprint)> {
    if !OrdinaryProjectDocuments::supports_link(path) { return Err(Unsupported); }
    let mut parts = path.split('/');
    let leaf = parts.next_back().ok_or(Unsupported)?;
    let mut folders: Vec<Folder> = Vec::new();
    for name in parts {
        if Instant::now() >= deadline { return Err(Unsupported); }
        let parent = folders.last().map_or(root, |d| &d.file);
        let file = open_child(parent, name, true)?;
        folders.push(Folder { name: name.to_owned(), file });
    }
    let file = open_child(folders.last().map_or(root, |d| &d.file), leaf, false)?;
    let stamp = Fingerprint::read(&file)?;
    if !allowed_file_size(leaf, stamp.size) { return Err(Unsupported); }
    Ok((folders, file, stamp))
}
fn chain(folders: &[Folder]) -> Result<Vec<Identity>> {
    folders.iter().map(|f| Ok(file_identity(&f.file)?)).collect()
}

pub(super) fn list(owner: &OrdinaryProjectDocuments, deadline: Instant) -> Result<Vec<Output>> {
    let root = &owner.ancestry.first().ok_or(Stale)?.file;
    let mut outputs = Vec::new();
    for path in candidates(owner, deadline)? {
        if Instant::now() >= deadline { return Err(Unsupported); }
        let Ok((folders, _file, stamp)) = resolve(root, &path, deadline) else { continue };
        outputs.push(Output { path, folders: chain(&folders)?, stamp });
    }
    Ok(outputs)
}

impl OrdinaryProjectDocuments {
    pub(super) fn verify_session_file(&self, path: &str, deadline: Instant) -> Result<()> {
        if candidates(self, deadline)?.iter().any(|p| p == path) {
            Ok(())
        } else {
            Err(Stale)
        }
    }

    /// A separate owner retains the selected output folder for its resources,
    /// refresh and annotations. The browser keeps its own folder and page.
    pub fn open_session_file(
        &self, generation: u64, index: usize, deadline: Instant,
    ) -> Result<(Self, File)> {
        self.verify(deadline)?;
        if self.generation != generation { return Err(Stale); }
        let output = self.outputs.get(index).ok_or(Stale)?;
        let mut owner = Self::hold(self.roots.profile.clone(), &self.project, &self.task, deadline)?;
        if owner.db_id != self.db_id || owner.location != self.location
            || file_identity(&owner.ancestry[0].file)? != file_identity(&self.ancestry[0].file)?
        {
            return Err(Stale);
        }
        let (folders, file, stamp) = resolve(&owner.ancestry[0].file, &output.path, deadline)?;
        if chain(&folders)? != output.folders || !output.stamp.same(stamp, false) {
            return Err(Stale);
        }
        owner.ancestry.extend(folders);
        owner.session_file = Some(output.path.clone());
        owner.entries.push(Entry {
            row: ProjectDocumentRow {
                name: output.path.rsplit('/').next().ok_or(Stale)?.to_owned(),
                directory: false,
            },
            stamp,
        });
        owner.verify(deadline)?;
        Ok((owner, file))
    }
}
