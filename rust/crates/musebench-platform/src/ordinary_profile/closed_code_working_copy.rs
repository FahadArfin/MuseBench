use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::atomic::AtomicBool;

const DEFAULT_REQUEST: &str = "Review and update this project in the working copy.";
const NOTICE: &str = "Working copy created from the reviewed source files. Dependencies, Git metadata and known secret filenames were excluded. Your original project is unchanged.";

fn selected(db: &Connection, project: &str, task: Option<&str>) -> Result<Target> {
    let target = refresh_target(db, project, task)?;
    let state = json_value(&target.app)?;
    let current = &state["task"];
    if !ledger_idle(db)?
        || state["projects"].as_array().is_none_or(|p| p.len() >= 100)
        || current["archived"] == true
        || current["goal"]["driver"]["armed"] == true
        || current["validationRun"]["status"] == "running"
        || matches!(current["check"]["status"].as_str(), Some("running" | "unknown"))
        || task.is_some() && current["projectId"] != project
        || task.is_none() && !current.is_null()
    {
        return Err(Unsupported);
    }
    let request = current["request"].as_str().unwrap_or(DEFAULT_REQUEST);
    if request.trim().is_empty() || request.contains('\0') || request.encode_utf16().count() > 12_000 {
        return Err(Unsupported);
    }
    Ok(target)
}

struct Source {
    root: File,
    link: Option<managed_checkout::ManagedCheckout>,
    capture: RefCell<source::SourceCapture>,
}

impl Source {
    fn inspect(roots: &OrdinarySourceRoots, project: &Value, deadline: Instant) -> Result<Self> {
        no_pending_session_open(roots)?;
        let path = project["root"].as_str().ok_or(Stale)?;
        let workspace = roots.hold_project_workspace(path)?;
        let root = source::held_checkout_root(roots, &workspace)?;
        // The two admitted project roots are siblings. The copy always goes
        // in projects/, so that directory itself cannot be the source.
        if file_identity(&root)? == roots.handles.directories[1].facts.identity {
            return Err(Unsupported);
        }
        let link = if project["worktree"].is_null() {
            drop(optional_leaf(&root, ".git", false)?);
            None
        } else {
            let link = managed_checkout::ManagedCheckout::open(roots, path)?;
            if !managed_checkout::registered_project(project, link.record()) {
                return Err(Stale);
            }
            Some(link)
        };
        // This inventory reads the Git index itself. No Git process, hooks,
        // package script or runtime is involved in preparing a working copy.
        let capture = source::SourceCapture::observe(roots, path, deadline, true)?;
        let source = Self { root, link, capture: RefCell::new(capture) };
        source.verify(roots, deadline)?;
        Ok(source)
    }

    fn verify(&self, roots: &OrdinarySourceRoots, deadline: Instant) -> Result<()> {
        if Instant::now() >= deadline {
            return Err(Stale);
        }
        no_pending_session_open(roots)?;
        if let Some(link) = &self.link {
            link.verify(roots)?;
        }
        self.capture.borrow().verify(roots, deadline)
    }
}

struct Folder {
    dir: DirectoryLease,
    names: BTreeSet<String>,
}

// Keep every FILE_CREATE handle through commit. Rollback never looks up a
// name for deletion and cannot remove pre-existing or concurrently added files.
#[derive(Default)]
struct Staged {
    dirs: BTreeMap<String, Folder>,
    files: Vec<(File, Identity)>,
    published: bool,
}

impl Drop for Staged {
    fn drop(&mut self) {
        if !self.published {
            // Unwinding has no caller to receive an error. Normal failure
            // paths explicitly call rollback and report unconfirmed cleanup.
            let _ = self.rollback();
        }
    }
}

impl Staged {
    fn rollback(&mut self) -> Result<()> {
        let mut confirmed = true;
        while let Some((file, _)) = self.files.pop() {
            confirmed &= mark_delete_on_close(&file).is_ok();
        }
        // Each parent key is a strict prefix of its children's keys.
        while let Some((_, folder)) = self.dirs.pop_last() {
            confirmed &= mark_delete_on_close(&folder.dir.file).is_ok();
        }
        if confirmed { Ok(()) } else { Err(Unknown) }
    }
}

fn new_folder(parent: &DirectoryLease, name: &str) -> Result<Folder> {
    let file = nt_open_shared_inner(Some(&parent.file), name, true, false, Some(1), true)?;
    let opened = (|| -> Result<Folder> {
        let dir = DirectoryLease::from_file(file.try_clone().map_err(|_| Stale)?)?;
        check_parent(&parent.facts, &dir.facts)?;
        if dir.facts.guid_path.rsplit('\\').next() != Some(name) {
            return Err(Stale);
        }
        Ok(Folder { dir, names: BTreeSet::new() })
    })();
    if opened.is_err() && mark_delete_on_close(&file).is_err() {
        return Err(Unknown);
    }
    opened
}

impl Staged {
    fn root(&self) -> Result<&DirectoryLease> {
        self.dirs.get("").map(|f| &f.dir).ok_or(Stale)
    }

    fn copy(
        &mut self, source_root: &File, path: &str, record: &Value, deadline: Instant,
    ) -> Result<()> {
        if Instant::now() >= deadline || path.contains('\\') || path.split('/').any(source_excluded) {
            return Err(Unsupported);
        }
        // Reuse Windows path syntax validation before any component reaches
        // the relative NT opener. Only the manifest provides component names.
        let root = normalized_path(&self.root()?.file, 0)?;
        let base = root.strip_prefix(r"\\?\").ok_or(Unsupported)?;
        let destination = format!("{base}\\{}", path.replace('/', "\\"));
        validated_parts(Path::new(&destination)).map_err(|_| Unsupported)?;
        let mut src = source_root.try_clone().map_err(|_| Stale)?;
        let mut prefix = String::new();
        let mut parts = path.split('/').peekable();
        while let Some(name) = parts.next() {
            if parts.peek().is_some() {
                src = optional_leaf(&src, name, false)?.ok_or(Stale)?;
                let key = format!("{prefix}{name}/");
                if !self.dirs.contains_key(&key) {
                    let parent = self.dirs.get_mut(&prefix).ok_or(Stale)?;
                    let folder = new_folder(&parent.dir, name)?;
                    parent.names.insert(name.to_owned());
                    self.dirs.insert(key.clone(), folder);
                }
                prefix = key;
                continue;
            }
            let original = optional_leaf(&src, name, true)?.ok_or(Stale)?;
            let bytes = bounded_bytes(&original, 2 * 1024 * 1024)?;
            if record["size"].as_u64() != Some(bytes.len() as u64)
                || record["hash"] != format!("{:x}", Sha256::digest(&bytes))
            {
                return Err(Stale);
            }
            let parent = self.dirs.get_mut(&prefix).ok_or(Stale)?;
            let file = nt_open_shared_inner(Some(&parent.dir.file), name, true, true, Some(1), true)?;
            let result = (|| -> Result<Identity> {
                let id = file_identity(&file)?;
                check_regular(&file, id)?;
                if normalized_path(&file, 0)?.strip_prefix(r"\\?\") != Some(destination.as_str()) {
                    return Err(Stale);
                }
                (&file).write_all(&bytes).and_then(|_| file.sync_all()).map_err(|_| Stale)?;
                if bounded_bytes(&file, bytes.len())? != bytes {
                    return Err(Stale);
                }
                Ok(id)
            })();
            if result.is_err() && mark_delete_on_close(&file).is_err() {
                return Err(Unknown);
            }
            self.files.push((file, result?));
            parent.names.insert(name.to_owned());
        }
        Ok(())
    }

    fn verify(&self, roots: &OrdinarySourceRoots, deadline: Instant) -> Result<()> {
        check_parent(&roots.handles.directories[1].facts, &self.root()?.facts)?;
        for (file, id) in &self.files {
            if Instant::now() >= deadline {
                return Err(Stale);
            }
            check_regular(file, *id)?;
        }
        for folder in self.dirs.values() {
            folder.dir.revalidate()?;
            let mut remaining = folder.names.clone();
            for entry in std::fs::read_dir(&folder.dir.facts.guid_path).map_err(|_| Stale)? {
                let name = entry.map_err(|_| Stale)?.file_name().into_string().map_err(|_| Stale)?;
                if Instant::now() >= deadline || !remaining.remove(&name) {
                    return Err(Stale);
                }
            }
            if !remaining.is_empty() {
                return Err(Stale);
            }
        }
        Ok(())
    }
}

include!("closed_project_import.rs");

pub struct SavedWorkingCopy {
    roots: OrdinarySourceRoots,
    project: String,
    task: Option<String>,
    database: Identity,
    stamp: DatabaseStamp,
    epoch: u64,
    app_hash: [u8; 32],
    origin: Identity,
    revision: String,
    name: String,
    files: Vec<(String, u64)>,
    used: AtomicBool,
}

impl SavedWorkingCopy {
    pub fn matches(&self, project: &str, task: Option<&str>) -> bool {
        self.project == project && self.task.as_deref() == task
    }

    pub fn name(&self) -> &str { &self.name }
    pub fn files(&self) -> &[(String, u64)] { &self.files }
    pub fn bytes(&self) -> u64 { self.files.iter().map(|row| row.1).sum() }

    pub fn review(
        profile: Arc<OrdinaryProfile>, project: &str, task: Option<&str>, deadline: Instant,
    ) -> Result<Self> {
        if !valid_id(project) || task.is_some_and(|t| !valid_id(t)) {
            return Err(Unsupported);
        }
        let roots = OrdinarySourceRoots::prepare(profile)?;
        let (database, stamp, epoch, target) =
            read_closed_db(&roots, deadline, |db| selected(db, project, task))?;
        let name = target.project["name"].as_str()
            .filter(|s| !s.is_empty() && s.len() <= 4000 && !s.contains('\0')).ok_or(Unsupported)?;
        let source = Source::inspect(&roots, &target.project, deadline)?;
        let capture = source.capture.borrow();
        let files = capture.files_json.as_object().ok_or(Unsupported)?.iter()
            .map(|(path, item)| Ok((path.clone(), item["size"].as_u64().ok_or(Unsupported)?)))
            .collect::<Result<Vec<_>>>()?;
        if capture.files_json.to_string().len() > 2 * 1024 * 1024 {
            return Err(Unsupported);
        }
        Ok(Self {
            roots, project: project.to_owned(), task: task.map(str::to_owned),
            database, stamp, epoch, app_hash: Sha256::digest(target.app.as_bytes()).into(),
            origin: file_identity(&source.root)?, revision: capture.revision.clone(),
            name: name.to_owned(), files, used: AtomicBool::new(false),
        })
    }

    pub fn create(
        &self,
        prior_project: Option<&str>,
        prior_task: Option<&str>,
        defaults: &crate::ordinary_profile::NewChatDefaults,
        deadline: Instant,
    ) -> Result<()> {
        if prior_project != Some(self.project.as_str()) || prior_task != self.task.as_deref()
            || self.used.swap(true, Ordering::AcqRel)
        {
            return Err(Stale);
        }
        let options = defaults.options().ok_or(Unsupported)?;
        let roots = &self.roots;
        let _slot = exec_turn::offline_slot(roots)?;
        let inspect = |db: &Connection| selected(db, &self.project, prior_task);
        let (file, stamp, epoch, target) = read_closed_db(roots, deadline, inspect)?;
        if file != self.database || stamp != self.stamp || epoch != self.epoch
            || <[u8; 32]>::from(Sha256::digest(target.app.as_bytes())) != self.app_hash
        {
            return Err(Stale);
        }
        let source = Source::inspect(roots, &target.project, deadline)?;
        if file_identity(&source.root)? != self.origin || source.capture.borrow().revision != self.revision {
            return Err(Stale);
        }
        let mut staged = RefCell::new(Staged::default());
        let verify = || {
            source.verify(roots, deadline)?;
            staged.borrow().verify(roots, deadline)
        };
        let result = commit_closed(roots, file, &stamp, epoch, deadline, |db| {
            if inspect(db)? != target {
                return Err(Stale);
            }
            source.verify(roots, deadline)?;
            let id = journal::uuid(db)?;
            let folder = format!("working-copy-{}", journal::uuid(db)?);
            let mut copy = staged.borrow_mut();
            copy.dirs.insert(String::new(), new_folder(&roots.handles.directories[1], &folder)?);
            let path = normalized_path(&copy.root()?.file, 0)?;
            let path = path.strip_prefix(r"\\?\").ok_or(Unsupported)?.to_owned();
            let mut capture = source.capture.borrow_mut();
            for (relative, record) in capture.files_json.as_object().ok_or(Unsupported)? {
                copy.copy(&source.root, relative, record, deadline)?;
            }
            copy.verify(roots, deadline)?;
            let project = json!({
                "id":id, "name":format!("{} · working copy", self.name), "root":path,
                "demo":target.project["demo"] == true, "scripts":capture.scripts,
                "branch":null, "repositoryUrl":null
            });
            let record = project.to_string();
            if record.len() > 524288 {
                return Err(Unsupported);
            }
            let mut app = json_value(&target.app)?;
            let request = app["task"]["request"].as_str().unwrap_or(DEFAULT_REQUEST);
            let now: String = db.query_row("SELECT strftime('%Y-%m-%dT%H:%M:%fZ','now')", [], |r| r.get(0))?;
            let mut task = create_task(
                db, &id, request, ChatMode::DisconnectedMuse, Some(&options),
                &capture.files_json, &capture.revision, &now,
            )?;
            exec_turn::append_relation_message(
                db, &mut task,
                json!({"id":journal::uuid(db)?, "role":"system", "at":now, "text":NOTICE}),
            )?;
            let task_id = task["id"].as_str().ok_or(Stale)?.to_owned();
            let task_raw = task.to_string();
            app["projects"].as_array_mut().ok_or(Stale)?.push(project.clone());
            app["activeProject"] = project;
            app["drafts"] = original_drafts(db)?;
            app["error"] = Value::Null;
            let rows = app["tasks"].as_array_mut().ok_or(Stale)?;
            rows.insert(0, json!({
                "id":task_id, "projectId":id, "title":task["title"], "mode":"muse",
                "createdAt":now, "updatedAt":now, "chatRelation":null, "acceptedRevision":null,
                "runtimeBusy":false, "runtimeStatus":null, "runtimeComplete":false,
                "pinned":false, "archived":false, "archivedAt":null
            }));
            rows.sort_by(|a, b| b["updatedAt"].as_str().cmp(&a["updatedAt"].as_str()));
            app["task"] = task;
            let post = app.to_string();
            if post.len() > MEMBERS_LIMIT as usize {
                return Err(Unsupported);
            }
            capture.publish(roots, deadline)?;
            if db.execute("INSERT INTO projects(id,json) VALUES(?,?)", params![id, record])? != 1
                || db.execute("INSERT INTO tasks(id,json) VALUES(?,?)", params![task_id, task_raw])? != 1
                || db.execute("UPDATE app SET json=? WHERE id=1 AND json=?", params![post, target.app])? != 1
            {
                return Err(Stale);
            }
            Ok((id, task_id, path, post, record, task_raw))
        }, verify);

        // Keep the complete workspace if SQLite may have committed its owner.
        if result.is_ok() || matches!(result, Err(Unknown)) {
            staged.get_mut().published = true;
        } else if staged.get_mut().rollback().is_err() {
            // A failed deletion can leave an unregistered copy on disk.
            // Preserve uncertainty instead of reporting a clean rejection.
            return Err(Unknown);
        }
        let ((id, task_id, path, post, record, task_raw), committed) = result?;
        let confirm = || -> Result<()> {
            let (saved, _, actual, matches) = read_closed_db(roots, deadline, |db| {
                current_schema(db)?;
                Ok(db.query_row(
                    "SELECT EXISTS(SELECT 1 FROM app a JOIN projects p ON p.id=?1
                       JOIN tasks t ON t.id=?2 JOIN baselines b ON t.id=b.task_id
                     WHERE a.id=1 AND a.json=?3 AND p.json=?4 AND t.json=?5
                       AND b.revision=?6 AND b.json=?7)",
                    params![id, task_id, post, record, task_raw, self.revision,
                        source.capture.borrow().files_json.to_string()],
                    |row| row.get::<_, bool>(0),
                )?)
            })?;
            if saved != file || committed != actual || !matches {
                return Err(Stale);
            }
            source.verify(roots, deadline)?;
            let copy = staged.into_inner();
            copy.verify(roots, deadline)?;
            let identity = copy.root()?.facts.identity;
            // Release exclusive creation handles before the normal read-only
            // checkout walker reacquires the destination by its saved path.
            drop(copy);
            let workspace = roots.hold_project_workspace(&path)?;
            let root = source::held_checkout_root(roots, &workspace)?;
            if file_identity(&root)? != identity {
                return Err(Stale);
            }
            let reopened = source::SourceCapture::observe(roots, &path, deadline, true)?;
            if reopened.revision != self.revision || reopened.files_json != source.capture.borrow().files_json {
                return Err(Stale);
            }
            open_folder::remembered(roots, &root, true)?;
            source.verify(roots, deadline)?;
            reopened.verify(roots, deadline)
        };
        confirm().map_err(|_| Unknown)
    }
}
