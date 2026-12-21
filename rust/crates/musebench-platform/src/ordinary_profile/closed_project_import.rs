// An external path is read-only. Only a new directory under projects/ can
// become a checkout. The picker grant is exchanged for one expiring manifest.
use crate::windows_services::ProjectDirectory;
const IMPORT_OFFLINE: u32 = 0x0044_1440;

#[derive(Clone, Default, PartialEq)]
struct ImportManifest {
    files: BTreeMap<String, Value>,
    bytes: usize,
    inline: usize,
    entries: usize,
    scripts: Option<Value>,
}

fn checked_component(name: &str) -> bool {
    !name
        .chars()
        .any(|c| c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
        && !name.ends_with([' ', '.'])
        && !name.contains(['\\', '/', ':'])
}
impl ImportManifest {
    fn visit(&mut self, dir: &File, prefix: &str, depth: usize, deadline: Instant) -> Result<()> {
        if depth > 16 || Instant::now() >= deadline {
            return Err(Unsupported);
        }
        check_directory(dir)?;
        let entries = source::copy_entries(dir, deadline)?;
        self.entries += entries.len();
        if self.entries > 400
            || entries
                .keys()
                .any(|name| name.eq_ignore_ascii_case(".musebench-native-profile.json"))
        {
            return Err(Unsupported);
        }
        for (name, is_dir) in entries {
            if Instant::now() >= deadline || !checked_component(&name) {
                return Err(Unsupported);
            }
            if matches!(
                name.to_ascii_lowercase().as_str(),
                ".codex"
                    | ".muse"
                    | ".claude"
                    | ".cursor"
                    | ".idea"
                    | ".vscode"
                    | ".gitmodules"
                    | "auth.json"
                    | "tokens.json"
                    | "id_dsa"
                    | "id_ecdsa"
                    | "desktop.ini"
                    | "thumbs.db"
            ) || [
                ".lnk",
                ".url",
                ".exe",
                ".dll",
                ".msi",
                ".sys",
                ".crt",
                ".ppk",
                ".jks",
                ".sqlite",
                ".sqlite-wal",
                ".sqlite-shm",
            ]
            .iter()
            .any(|ext| name.to_ascii_lowercase().ends_with(ext))
            {
                continue;
            }
            let relative = format!("{prefix}{name}");
            if relative.len() > 720 {
                return Err(Unsupported);
            }
            let leaf = optional_leaf(dir, &name, !is_dir)?.ok_or(Stale)?;
            if file_information(&leaf)?[0] & IMPORT_OFFLINE != 0
                || normalized_path(&leaf, 1)?.rsplit('\\').next() != Some(name.as_str())
            {
                return Err(Unsupported);
            }
            if is_dir {
                self.visit(&leaf, &format!("{relative}/"), depth + 1, deadline)?;
                continue;
            }
            let bytes = bounded_bytes(&leaf, 2 * 1024 * 1024)?;
            self.bytes += bytes.len();
            if self.bytes > 16 * 1024 * 1024 {
                return Err(Unsupported);
            }
            let text = std::str::from_utf8(&bytes)
                .ok()
                .filter(|t| !t.contains('\0'));
            if text.is_some() && bytes.len() <= 128 * 1024 {
                self.inline += bytes.len();
            }
            if self.inline > 1024 * 1024 {
                return Err(Unsupported);
            }
            if relative.eq_ignore_ascii_case("package.json") {
                if self.scripts.is_some() {
                    return Err(Unsupported);
                }
                self.scripts =
                    Some(source::SourceCapture::parse_manifest(text.ok_or(Unsupported)?)?.1);
            }
            let hash = format!("{:x}", Sha256::digest(&bytes));
            self.files.insert(
                relative,
                json!({"hash":hash,"size":bytes.len(),"binary":text.is_none()}),
            );
        }
        Ok(())
    }
}

pub struct SavedProjectImport {
    roots: OrdinarySourceRoots,
    path: std::path::PathBuf,
    identity: Identity,
    manifest: ImportManifest,
    database: Identity,
    stamp: DatabaseStamp,
    epoch: u64,
    app_hash: [u8; 32],
    expires: Instant,
    used: AtomicBool,
    rebind: Option<RebindReview>,
}
struct RebindReview {
    project: String,
    root: String,
    identity: Identity,
    previous: ImportManifest,
    merged: ImportManifest,
}

fn merge_import(selected: &ImportManifest, previous: &ImportManifest) -> Result<ImportManifest> {
    let mut result = selected.clone();
    for (path, value) in &previous.files {
        if let Some(existing) = result.files.get(path) {
            if existing != value { return Err(Unsupported); }
        } else {
            result.files.insert(path.clone(), value.clone());
        }
    }
    let mut names = BTreeSet::new();
    let mut dirs = BTreeMap::new();
    result.bytes = 0;
    result.inline = 0;
    for (path, value) in &result.files {
        if !names.insert(path.to_lowercase()) { return Err(Unsupported); }
        let size = value["size"].as_u64().and_then(|n| usize::try_from(n).ok()).ok_or(Unsupported)?;
        result.bytes = result.bytes.checked_add(size).ok_or(Unsupported)?;
        if value["binary"] == false && size <= 128 * 1024 {
            result.inline = result.inline.checked_add(size).ok_or(Unsupported)?;
        }
        let mut parent = path.as_str();
        while let Some((ancestor, _)) = parent.rsplit_once('/') {
            if dirs.insert(ancestor.to_lowercase(), ancestor.to_owned()).is_some_and(|old| old != ancestor) {
                return Err(Unsupported);
            }
            parent = ancestor;
        }
    }
    if names.iter().any(|name| dirs.contains_key(name)) { return Err(Unsupported); }
    result.entries = names.len().checked_add(dirs.len()).ok_or(Unsupported)?;
    if result.entries > 400 || result.bytes > 16 * 1024 * 1024 || result.inline > 1024 * 1024 {
        return Err(Unsupported);
    }
    if result.scripts.is_none() { result.scripts = previous.scripts.clone(); }
    Ok(result)
}

fn rebind_project(db: &Connection, app: &Value, id: &str, deadline: Instant) -> Result<String> {
    let project = &app["activeProject"];
    let migration = &project["localMigration"];
    if project["id"] != id || migration["mode"] != "detached-code-conversations-and-drafts-v1"
        || migration["workspaceRestored"] != false || !migration["privateCopyRebound"].is_null()
        || !project["worktree"].is_null() || !ledger_idle(db)?
    {
        return Err(Unsupported);
    }
    let root = project["root"].as_str().ok_or(Unsupported)?;
    let suffix = format!("\\musebench-native-workspaces\\recovered-{:x}", Sha256::digest(id.as_bytes()));
    if !root.ends_with(&suffix) { return Err(Unsupported); }
    let stored: String = db.query_row(
        "SELECT json FROM projects WHERE id=?1 AND length(CAST(json AS BLOB))<=524288",
        [id], |row| row.get(0))?;
    if json_value(&stored)? != *project { return Err(Stale); }
    let mut tasks = db.prepare(
        "SELECT id,CASE WHEN length(CAST(json AS BLOB))<=16777216 THEN json END
         FROM tasks WHERE json_extract(json,'$.projectId')=?1 LIMIT 25001")?;
    let mut rows = tasks.query([id])?;
    let mut count = 0usize;
    let mut bytes = 0usize;
    while let Some(row) = rows.next()? {
        count += 1;
        if count > 25000 || Instant::now() >= deadline { return Err(Unsupported); }
        let task_id: String = row.get(0)?;
        let raw = row.get_ref(1)?.as_str().map_err(|_| Unsupported)?;
        bytes = bytes.checked_add(raw.len()).ok_or(Unsupported)?;
        if bytes > 32 * 1024 * 1024 { return Err(Unsupported); }
        let task = json_value(raw)?;
        if task["id"] != task_id || task["projectId"] != id || !task["nativeSession"].is_null() || task["goal"]["driver"]["armed"] == true
            || !task["reviewContract"].is_null()
            || !task["acceptedRevision"].is_null() || !task["previewRevision"].is_null()
            || task["planApproved"] == true || task["runtimeComplete"] == true
            || task["promptQueue"].as_array().is_some_and(|queue| !queue.is_empty() &&
                (task["queuePaused"] != true || task["queueHold"] != true))
            || matches!(task["check"]["status"].as_str(), Some("running"|"unknown"|"passed"))
            || matches!(task["validationRun"]["status"].as_str(), Some("running"|"unknown"|"passed"))
            || task["checkReceipts"].as_array().is_some_and(|checks|
                checks.iter().any(|check| check["status"] == "passed"))
            || task["runs"].as_array().is_some_and(|runs| runs.iter().any(|run|
                matches!(run["status"].as_str(), Some("working"|"waiting"|"queued"|"unknown"))))
            || task["promptQueue"].as_array().is_some_and(|queue| queue.iter().any(|row|
                matches!(row["delivery"].as_str(), Some("sending"|"unknown"))))
        {
            return Err(Unsupported);
        }
    }
    if db.query_row(
        "SELECT EXISTS(SELECT 1 FROM restore_operations r JOIN tasks t ON t.id=r.task_id
         WHERE json_extract(t.json,'$.projectId')=?1
           AND json_extract(r.json,'$.status') IS NOT 'completed')",
        [id], |r| r.get::<_, bool>(0))? { return Err(Unsupported); }
    if db.query_row("SELECT EXISTS(SELECT 1 FROM code_schedules WHERE json_extract(json,'$.spec.projectId')=?1)",
        [id], |r| r.get::<_, bool>(0))? { return Err(Unsupported); }
    Ok(root.to_owned())
}

fn check_rebind_prompt(prompt: &Value, manifest: &ImportManifest) -> Result<()> {
    let Some(files) = prompt.get("files") else { return Ok(()); };
    for file in files.as_array().filter(|files| files.len() <= 8).ok_or(Unsupported)? {
        let path = file["path"].as_str().ok_or(Unsupported)?;
        let hash = file["hash"].as_str().ok_or(Unsupported)?;
        if manifest.files.get(path).is_none_or(|entry| entry["hash"] != hash) {
            return Err(Unsupported);
        }
    }
    Ok(())
}

fn check_rebind_files(db: &Connection, project: &str, manifest: &ImportManifest, deadline: Instant) -> Result<()> {
    let prefix = format!("{project}:");
    let drafts = original_drafts(db)?;
    for (owner, draft) in drafts.as_object().ok_or(Unsupported)? {
        if Instant::now() >= deadline { return Err(Stale); }
        if owner.starts_with(&prefix) { check_rebind_prompt(draft,manifest)?; }
    }
    let mut prompts = db.prepare(
        "SELECT CASE WHEN length(CAST(json AS BLOB))<=524288 THEN json END
         FROM saved_prompts WHERE substr(owner_key,1,?2)=?1 LIMIT 10001")?;
    let mut rows = prompts.query(params![prefix,prefix.chars().count() as i64])?;
    let mut count = 0usize;
    let mut bytes = 0usize;
    while let Some(row) = rows.next()? {
        count += 1;
        if count > 10000 || Instant::now() >= deadline { return Err(Unsupported); }
        let raw = row.get_ref(0)?.as_str().map_err(|_| Unsupported)?;
        bytes = bytes.checked_add(raw.len()).ok_or(Unsupported)?;
        if bytes > 16 * 1024 * 1024 { return Err(Unsupported); }
        check_rebind_prompt(&json_value(raw)?,manifest)?;
    }
    let mut tasks = db.prepare(
        "SELECT CASE WHEN length(CAST(json AS BLOB))<=16777216 THEN json_extract(json,'$.promptQueue') END
         FROM tasks WHERE json_extract(json,'$.projectId')=?1 LIMIT 25001")?;
    let mut rows = tasks.query([project])?;
    let mut count = 0usize;
    let mut bytes = 0usize;
    while let Some(row) = rows.next()? {
        count += 1;
        if count > 25000 || Instant::now() >= deadline { return Err(Unsupported); }
        let raw: Option<String> = row.get(0)?;
        if let Some(raw) = raw {
            bytes = bytes.checked_add(raw.len()).ok_or(Unsupported)?;
            if bytes > 16 * 1024 * 1024 { return Err(Unsupported); }
            let queue = json_value(&raw)?;
            for prompt in queue.as_array().ok_or(Unsupported)? {
                check_rebind_prompt(prompt,manifest)?;
            }
        }
    }
    Ok(())
}

fn read_detached(roots: &OrdinarySourceRoots, root: &str, deadline: Instant) -> Result<(File, ImportManifest)> {
    let parent = normalized_path(&roots.handles.directories[1].file,0)?;
    let parent = parent.strip_prefix(r"\\?\").ok_or(Unsupported)?;
    let relative = root.strip_prefix(parent).ok_or(Unsupported)?;
    if relative.split('\\').count() != 3 || !relative.starts_with(r"\musebench-native-workspaces\recovered-") {
        return Err(Unsupported);
    }
    let workspace = roots.hold_project_workspace(root)?;
    let file = source::held_checkout_root(roots, &workspace)?;
    if optional_leaf(&file, ".git", false)?.is_some() { return Err(Unsupported); }
    let mut manifest = ImportManifest::default();
    manifest.visit(&file, "", 0, deadline)?;
    roots.check_project_workspace(&workspace)?;
    Ok((file, manifest))
}

fn read_import(
    roots: &OrdinarySourceRoots,
    path: &Path,
    deadline: Instant,
) -> Result<(File, ImportManifest)> {
    if !cfg!(feature = "standalone-image") || Instant::now() >= deadline {
        return Err(Unsupported);
    }
    let (drive, parts) = validated_parts(path).map_err(|_| Unsupported)?;
    let control = Control::default();
    let mut chain = root_lease(&drive, &control)?;
    if parts.is_empty() {
        return Err(Unsupported);
    }
    for part in parts {
        if !checked_component(&part)
            || source_excluded(&part)
            || matches!(
                part.to_ascii_lowercase().as_str(),
                "appdata"
                    | ".muse"
                    | ".codex"
                    | ".claude"
                    | "windows"
                    | "programdata"
                    | "program files"
                    | "program files (x86)"
            )
        {
            return Err(Unsupported);
        }
        chain.descend(&part, &control)?;
        let dir = chain.last();
        if dir.facts.identity == roots.profile.chain.last().facts.identity
            || dir.facts.guid_path.rsplit('\\').next() != Some(part.as_str())
            || file_information(&dir.file)?[0] & IMPORT_OFFLINE != 0
        {
            return Err(Unsupported);
        }
    }
    let root = chain.last();
    if roots
        .profile
        .chain
        .directories
        .iter()
        .any(|d| d.facts.identity == root.facts.identity)
        || normalized_path(&root.file, 0)?.strip_prefix(r"\\?\") != path.to_str()
    {
        return Err(Unsupported);
    }
    let mut manifest = ImportManifest::default();
    manifest.visit(&root.file, "", 0, deadline)?;
    if manifest.files.is_empty() {
        return Err(Unsupported);
    }
    chain.revalidate()?;
    roots.revalidate()?;
    Ok((root.file.try_clone().map_err(|_| Stale)?, manifest))
}
impl SavedProjectImport {
    pub fn location(&self) -> &str {
        self.path.to_str().unwrap_or_default()
    }
    fn reviewed_manifest(&self) -> &ImportManifest {
        self.rebind.as_ref().map_or(&self.manifest, |review| &review.merged)
    }
    pub fn is_rebind(&self) -> bool { self.rebind.is_some() }
    /// The project bound to a detached rebind review, if this is a rebind.
    pub fn rebind_project_id(&self) -> Option<&str> { self.rebind.as_ref().map(|r| r.project.as_str()) }
    pub fn files(&self) -> impl Iterator<Item = (&str, u64)> {
        self.reviewed_manifest()
            .files
            .iter()
            .map(|(name, item)| (name.as_str(), item["size"].as_u64().unwrap_or_default()))
    }
    pub fn count(&self) -> usize {
        self.reviewed_manifest().files.len()
    }
    pub fn bytes(&self) -> usize {
        self.reviewed_manifest().bytes
    }
    pub fn review(
        profile: Arc<OrdinaryProfile>,
        p: Option<&str>,
        t: Option<&str>,
        directory: ProjectDirectory,
        current: impl Fn() -> bool,
        deadline: Instant,
    ) -> Result<Self> {
        Self::review_inner(profile,p,t,directory,current,deadline,false)
    }

    pub fn review_rebind(
        profile: Arc<OrdinaryProfile>, project: &str, task: Option<&str>,
        directory: ProjectDirectory, current: impl Fn() -> bool, deadline: Instant,
    ) -> Result<Self> {
        Self::review_inner(profile,Some(project),task,directory,current,deadline,true)
    }

    pub fn rebind_eligible(
        profile: Arc<OrdinaryProfile>, project: &str, task: Option<&str>, deadline: Instant,
    ) -> Result<bool> {
        let roots = OrdinarySourceRoots::prepare(profile)?;
        no_pending_session_open(&roots)?;
        match read_closed_db(&roots,deadline,|db|{
            let (_,app)=navigation_owner(db,Some(project),task,true,&[])?;
            rebind_project(db,&app,project,deadline)
        }) {
            Ok(_) => Ok(true),
            Err(Unsupported | Stale) => Ok(false),
            Err(error) => Err(error),
        }
    }

    fn review_inner(
        profile: Arc<OrdinaryProfile>, p: Option<&str>, t: Option<&str>,
        directory: ProjectDirectory, current: impl Fn() -> bool, deadline: Instant, rebind: bool,
    ) -> Result<Self> {
        if !current() {
            return Err(Stale);
        }
        let path = directory.source_path().map_err(|_| Stale)?.to_owned();
        let roots = OrdinarySourceRoots::prepare(profile)?;
        no_pending_session_open(&roots)?;
        let (database, stamp, epoch, (raw, app, old_root)) =
            read_closed_db(&roots, deadline, |db| {
                let (raw, app) = navigation_owner(db,p,t,true,&[])?;
                let old_root = if rebind { Some(rebind_project(db,&app,p.ok_or(Unsupported)?,deadline)?) } else { None };
                Ok((raw,app,old_root))
            })?;
        if !rebind && app["projects"].as_array().is_none_or(|ps| ps.len() >= 100) {
            return Err(Unsupported);
        }
        let (src, manifest) = read_import(&roots, &path, deadline)?;
        let rebind = if let Some(root) = old_root {
            let (old, previous) = read_detached(&roots,&root,deadline)?;
            let merged = merge_import(&manifest,&previous)?;
            let project = p.ok_or(Unsupported)?;
            let (file, current_stamp, current_epoch, ()) = read_closed_db(&roots,deadline,|db| {
                let (_,app)=navigation_owner(db,p,t,true,&[])?;
                if rebind_project(db,&app,project,deadline)? != root { return Err(Stale); }
                check_rebind_files(db,project,&merged,deadline)
            })?;
            if file != database || current_stamp != stamp || current_epoch != epoch { return Err(Stale); }
            Some(RebindReview { project:p.ok_or(Unsupported)?.to_owned(), root,
                identity:file_identity(&old)?, previous, merged })
        } else { None };
        directory.revalidate().map_err(|_| Stale)?;
        let identity = file_identity(&src)?;
        let (volume, index) = directory.identity();
        if !current()
            || identity.file != index
            || index == 0
            || identity.volume != u64::from(volume)
            || Instant::now() >= deadline
        {
            return Err(Stale);
        }
        Ok(Self {
            roots,
            path,
            identity,
            manifest,
            database,
            stamp,
            epoch,
            app_hash: Sha256::digest(raw.as_bytes()).into(),
            expires: Instant::now() + Duration::from_secs(180),
            used: AtomicBool::new(false),
            rebind,
        })
    }

    pub fn create(&self, p: Option<&str>, t: Option<&str>, deadline: Instant) -> Result<()> {
        if Instant::now() >= self.expires || self.used.swap(true, Ordering::AcqRel) {
            return Err(Stale);
        }
        let deadline = if self.rebind.is_some() { deadline.min(self.expires) } else { deadline };
        let roots = &self.roots;
        let _slot = exec_turn::offline_slot(roots)?;
        let inspect = |db: &Connection| {
            let (raw, app) = navigation_owner(db, p, t, true, &[])?;
            if <[u8; 32]>::from(Sha256::digest(raw.as_bytes())) != self.app_hash
                || !ledger_idle(db)?
            {
                return Err(Stale);
            }
            if let Some(review) = &self.rebind {
                if p != Some(review.project.as_str()) || rebind_project(db,&app,&review.project,deadline)? != review.root { return Err(Stale); }
                check_rebind_files(db,&review.project,&review.merged,deadline)?;
            }
            Ok((raw, app))
        };
        let (db, stamp, epoch, _) = read_closed_db(roots, deadline, inspect)?;
        if self.database != db || self.stamp != stamp || self.epoch != epoch {
            return Err(Stale);
        }
        let (source, manifest) = read_import(roots, &self.path, deadline)?;
        if file_identity(&source)? != self.identity || manifest != self.manifest {
            return Err(Stale);
        }
        let old_source = if let Some(review) = &self.rebind {
            let (old, previous) = read_detached(roots,&review.root,deadline)?;
            if file_identity(&old)? != review.identity || previous != review.previous
                || merge_import(&manifest,&previous)? != review.merged { return Err(Stale); }
            Some(old)
        } else { None };
        let manifest = self.reviewed_manifest();
        let mut staged = RefCell::new(Staged::default());
        let mut objects = Vec::new();
        let verify = || {
            no_pending_session_open(roots)?;
            staged.borrow().verify(roots, deadline)
        };
        let result = commit_closed(
            roots,
            db,
            &stamp,
            epoch,
            deadline,
            |conn| {
                let (raw, mut app) = inspect(conn)?;
                no_pending_session_open(roots)?;
                let id = if let Some(review) = &self.rebind { review.project.clone() } else { journal::uuid(conn)? };
                let leaf = format!("import-{}", journal::uuid(conn)?);
                let mut copy = staged.borrow_mut();
                copy.dirs.insert(
                    String::new(),
                    new_folder(&roots.handles.directories[1], &leaf)?,
                );
                let dest = normalized_path(&copy.root()?.file, 0)?;
                let path = dest.strip_prefix(r"\\?\").ok_or(Unsupported)?.to_owned();
                let name = self
                    .path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .ok_or(Unsupported)?;
                let project = if let Some(review) = &self.rebind {
                    let mut project = app["activeProject"].clone();
                    project["root"] = json!(path);
                    project["scripts"] = manifest.scripts.clone().unwrap_or_else(||json!({}));
                    project["branch"] = Value::Null;
                    project["repositoryUrl"] = Value::Null;
                    project["localMigration"]["privateCopyRebound"] = json!(true);
                    project["localMigration"]["previousPrivateRoot"] = json!(review.root);
                    project
                } else {
                    json!({"id":id,"name":format!("{name} · imported copy"),"root":path,"demo":false,
                        "scripts":manifest.scripts.clone().unwrap_or_else(||json!({})),"branch":null,"repositoryUrl":null})
                };
                let record = project.to_string();
                if record.len() > 524288 {
                    return Err(Unsupported);
                }
                let projects = app["projects"].as_array_mut().ok_or(Stale)?;
                if self.rebind.is_some() {
                    let old = projects.iter_mut().find(|row| row["id"] == id).ok_or(Stale)?;
                    *old = project.clone();
                } else {
                    projects.push(project.clone());
                    app["task"] = Value::Null;
                }
                app["activeProject"] = project;
                app["error"] = Value::Null;
                app["drafts"] = original_drafts(conn)?;
                let post = app.to_string();
                if post.len() > MEMBERS_LIMIT as usize {
                    return Err(Unsupported);
                }
                let dir =
                    match optional_leaf(roots.controller_directory(), "source-objects", false)? {
                        Some(d) => d,
                        None => open_relative(
                            roots.controller_directory(),
                            "source-objects",
                            true,
                            false,
                        )?,
                    };
                check_directory(&dir)?;
                for (relative, entry) in &manifest.files {
                    let from = if self.manifest.files.contains_key(relative) {
                        &source
                    } else {
                        old_source.as_ref().ok_or(Stale)?
                    };
                    copy.copy(from, relative, entry, deadline)?;
                    if entry["binary"] == false {
                        let (file, _) = copy.files.last().ok_or(Stale)?;
                        let bytes = bounded_bytes(file, 2 * 1024 * 1024)?;
                        let hash = entry["hash"].as_str().ok_or(Stale)?;
                        if format!("{:x}", Sha256::digest(&bytes)) != hash {
                            return Err(Stale);
                        }
                        objects.push(store_blob(&dir, hash, &bytes, true)?.ok_or(Stale)?);
                    }
                }
                copy.verify(roots, deadline)?;
                let changed = if self.rebind.is_some() {
                    conn.execute("UPDATE projects SET json=?2 WHERE id=?1",params![id,record])?
                } else {
                    conn.execute("INSERT INTO projects(id,json) VALUES(?1,?2)",params![id,record])?
                };
                if changed != 1
                    || conn.execute(
                        "UPDATE app SET json=?1 WHERE id=1 AND json=?2",
                        params![post, raw],
                    )? != 1
                {
                    return Err(Stale);
                }
                Ok((id, path, record, post))
            },
            verify,
        );
        if result.is_ok() || matches!(result, Err(Unknown)) {
            staged.get_mut().published = true
        }
        let ((id, path, record, post), committed) = result?;
        let confirm = || -> Result<()> {
            let (file, _, saved, ok) = read_closed_db(roots, deadline, |conn| {
                current_schema(conn)?;
                Ok(conn.query_row("SELECT EXISTS(SELECT 1 FROM projects p JOIN app a ON a.id=1 WHERE p.id=?1 AND p.json=?2 AND a.json=?3)",
                    params![id,record,post],|r|r.get::<_,bool>(0))?)
            })?;
            if !ok || db != file || committed != saved {
                return Err(Stale);
            }
            let copy = staged.into_inner();
            copy.verify(roots, deadline)?;
            let identity = copy.root()?.facts.identity;
            drop(copy);
            let workspace = roots.hold_project_workspace(&path)?;
            let root = source::held_checkout_root(roots, &workspace)?;
            if file_identity(&root)? != identity {
                return Err(Stale);
            }
            let captured = source::SourceCapture::observe(roots, &path, deadline, true)?;
            let files = captured.files_json.as_object().ok_or(Stale)?;
            if files.len() != manifest.files.len()
                || manifest.files.iter().any(|(name, item)| {
                    files
                        .get(name)
                        .is_none_or(|f| f["hash"] != item["hash"] || f["size"] != item["size"])
                })
            {
                return Err(Stale);
            }
            open_folder::remembered(roots, &root, true)?;
            captured.verify(roots, deadline)
        };
        confirm().map_err(|_| Unknown)
    }
}
