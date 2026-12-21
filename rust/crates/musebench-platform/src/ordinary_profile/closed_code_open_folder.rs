use super::*;
use crate::windows_services::ProjectDirectory;

// The original ordinary owner remembers folder identities for its lifetime.
// This cache grants no authority. Every caller must first hold a managed root.
pub(super) fn remembered(roots: &OrdinarySourceRoots, handle: &File, register: bool) -> Result<bool> {
    if roots.work_controller.is_some() { return Ok(false); }
    let path = normalized_path(handle, 1)?;
    let identity = file_identity(handle)?;
    let mut entries = roots.handles.opened_project_folders.try_lock().map_err(|_| Stale)?;
    if let Some((_, previous)) = entries.iter().find(|(key, _)| same_path(key, &path)) {
        return if *previous == identity { Ok(true) } else { Err(Stale) };
    }
    if register {
        if entries.len() >= 256 { return Err(Unsupported); }
        entries.push((path, identity));
    }
    Ok(register)
}

// The picker owns the original directory and each ancestor. Independently
// resolve the same directory beneath the profile's retained project roots.
struct Folder {
    directory: ProjectDirectory,
    workspace: OrdinaryModelWorkspace,
    handle: File,
    path: String,
    guid: String,
}
impl Folder {
    fn hold(roots: &OrdinarySourceRoots, directory: ProjectDirectory) -> Result<Self> {
        let requested = directory.source_path().map_err(|_| Stale)?.to_str().ok_or(Unsupported)?;
        let workspace = roots.hold_project_workspace(requested).map_err(|_| Unsupported)?;
        let handle = source::held_checkout_root(roots, &workspace)?;
        let path = normalized_path(&handle, 0)?.strip_prefix(r"\\?\").ok_or(Unsupported)?.to_owned();
        let guid = normalized_path(&handle, 1)?;
        if !same_path(requested.strip_prefix(r"\\?\").unwrap_or(requested), &path) {
            return Err(Stale);
        }
        let folder = Self { directory, workspace, handle, path, guid };
        folder.verify(roots)?;
        remembered(roots, &folder.handle, true)?;
        Ok(folder)
    }

    fn matches(&self, path: &str) -> bool {
        same_path(path.strip_prefix(r"\\?\").unwrap_or(path), &self.path)
            || same_path(path, &self.guid)
    }

    fn verify(&self, roots: &OrdinarySourceRoots) -> Result<()> {
        self.directory.revalidate().map_err(|_| Stale)?;
        roots.check_project_workspace(&self.workspace)?;
        let id = file_identity(&self.handle)?;
        let (volume, index) = self.directory.identity();
        if index == 0 || id.file != index || id.volume != u64::from(volume)
            || normalized_path(&self.handle, 1)? != self.guid
            || normalized_path(&self.handle, 0)?.strip_prefix(r"\\?\") != Some(self.path.as_str())
        {
            return Err(Stale);
        }
        Ok(())
    }
}

fn inspect(
    db: &Connection, prior_project: Option<&str>, prior_task: Option<&str>, folder: &Folder,
) -> Result<(String, Option<String>)> {
    let (raw, app) = navigation_owner(db, prior_project, prior_task, true, &[])?;
    let projects = app["projects"].as_array().ok_or(Unsupported)?;
    if projects.len() > 100 { return Err(Unsupported); }
    // Check both catalogs. A missing sidebar row, orphaned registration or
    // duplicate spelling must never turn an existing project into a new one.
    let mut known = BTreeSet::new();
    let mut selected = None;
    let mut stmt = db.prepare(
        "SELECT id,CASE WHEN length(CAST(json AS BLOB))<=524288 THEN json_extract(json,'$.root') END,
                   json_extract(json,'$.id') FROM projects LIMIT 101",
    )?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let id: String = row.get(0)?;
        let root: String = row.get(1)?;
        if !valid_id(&id) || !known.insert(id.clone()) || row.get::<_, String>(2)? != id
            || root.encode_utf16().count() > MAX_PATH_UNITS || root.contains('\0')
        {
            return Err(Stale);
        }
        let mut items = projects.iter().filter(|p| p["id"] == id);
        let item = items.next().ok_or(Stale)?;
        if items.next().is_some() || item["root"] != root { return Err(Stale); }
        if folder.matches(&root) {
            if selected.replace(id).is_some() { return Err(Stale); }
        }
    }
    if known.len() != projects.len() { return Err(Stale); }
    if let Some(id) = &selected {
        let target = target_for_navigation(db, prior_project, prior_task, id,
            &Operation::Select(None, None), true, &[])?;
        if !folder.matches(target.project["root"].as_str().ok_or(Stale)?) {
            return Err(Stale);
        }
    } else if projects.len() >= 100 {
        return Err(Unsupported);
    }
    Ok((raw, selected))
}

fn checked_worktree(roots: &OrdinarySourceRoots, project: &Value) -> Result<Option<managed_checkout::ManagedCheckout>> {
    if project["worktree"].is_null() { return Ok(None); }
    let link = managed_checkout::ManagedCheckout::open(roots, project["root"].as_str().ok_or(Stale)?)?;
    if !managed_checkout::registered_project(project, link.record()) { return Err(Stale); }
    Ok(Some(link))
}

impl OrdinarySavedNavigation {
    pub fn open_folder(
        profile: Arc<OrdinaryProfile>,
        prior_project: Option<&str>,
        prior_task: Option<&str>,
        directory: ProjectDirectory,
        current: impl Fn() -> bool,
        deadline: Instant,
    ) -> Result<()> {
        if prior_project.is_some_and(|id| !valid_id(id)) || prior_task.is_some_and(|id| !valid_id(id))
            || prior_project.is_none() && prior_task.is_some()
        {
            return Err(Unsupported);
        }
        let deadline = deadline.min(Instant::now() + Duration::from_secs(30));
        if !current() || Instant::now() >= deadline { return Err(Stale); }
        let roots = OrdinarySourceRoots::prepare(profile)?;
        let folder = Folder::hold(&roots, directory)?;
        let _slot = exec_turn::offline_slot(&roots)?;
        let grant = || -> Result<()> {
            if !current() || Instant::now() >= deadline { return Err(Stale); }
            no_pending_session_open(&roots)?;
            folder.verify(&roots)?;
            if !current() || Instant::now() >= deadline { return Err(Stale); }
            Ok(())
        };
        let read = |db: &Connection| {
            grant()?;
            inspect(db, prior_project, prior_task, &folder)
        };
        let (file, stamp, epoch, (raw, existing)) = read_closed_db(&roots, deadline, read)?;
        let mut app = json_value(&raw)?;
        let previous = app["activeProject"]["root"].as_str()
            .map(|path| roots.hold_project_workspace(path)).transpose()?;
        let previous_link = checked_worktree(&roots, &app["activeProject"])?;
        let selected_link = if let Some(id) = &existing {
            let project = app["projects"].as_array().ok_or(Stale)?.iter()
                .find(|p| p["id"] == *id).ok_or(Stale)?;
            checked_worktree(&roots, project)?
        } else {
            None
        };
        // Linked checkouts must already carry their matching managed-project
        // registration. A picker grant cannot manufacture a worktree owner.
        let authorize = || -> Result<()> {
            if let Some(workspace) = &previous { roots.check_project_workspace(workspace)?; }
            if let Some(link) = &previous_link { link.verify(&roots)?; }
            if let Some(link) = &selected_link {
                link.verify(&roots)?;
            } else {
                drop(optional_leaf(&folder.handle, ".git", false)?);
            }
            grant()
        };
        authorize()?;
        let mut source = source::SourceCapture::observe(&roots, &folder.path, deadline, true)?;
        authorize()?;
        if let Some(id) = existing {
            // Preserve the ordinary project switch, newest unarchived task,
            // diff refresh and exact readback, including the no-op case.
            source.publish(&roots, deadline)?;
            Self::apply_authorized(&roots, prior_project, prior_task, &id,
                Operation::Select(None, None), Some((file, &stamp, epoch)), &[],
                Some((&source, &authorize)), None, deadline)?;
            return Ok(());
        }
        let name = source.package_name.as_deref()
            .or_else(|| Path::new(&folder.path).file_name()?.to_str())
            .filter(|name| name.len() <= 4096 && !name.contains('\0'))
            .ok_or(Unsupported)?.to_owned();
        let capture = std::cell::RefCell::new(source);
        let verify = || -> Result<()> {
            capture.borrow().verify(&roots, deadline)?;
            authorize()
        };
        let ((id, record, post), committed_epoch) = commit_closed(
            &roots, file, &stamp, epoch, deadline,
            |db| {
                let (now, registered) = read(db)?;
                if now != raw || registered.is_some() { return Err(Stale); }
                let id = journal::uuid(db)?;
                let project = json!({"id":id,"name":name,"root":folder.path,"demo":false,
                    "scripts":capture.borrow().scripts,"branch":null,"repositoryUrl":null});
                let record = project.to_string();
                if record.len() > 524288 { return Err(Unsupported); }
                app["projects"].as_array_mut().ok_or(Stale)?.push(project.clone());
                app["activeProject"] = project;
                app["task"] = Value::Null;
                app["drafts"] = original_drafts(db)?;
                app["error"] = Value::Null;
                let post = app.to_string();
                if post.len() > MEMBERS_LIMIT as usize { return Err(Unsupported); }
                authorize()?;
                // Only the ordinary profile's immutable source history is
                // published. No chooser path is ever opened for writing.
                capture.borrow_mut().publish(&roots, deadline)?;
                if db.execute("INSERT INTO projects(id,json) VALUES(?1,?2)", params![id, record])? != 1
                    || db.execute("UPDATE app SET json=?1 WHERE id=1 AND json=?2", params![post, raw])? != 1
                {
                    return Err(Stale);
                }
                Ok((id, record, post))
            },
            verify,
        )?;
        let (stored, _, actual_epoch, confirmed) = read_closed_db(&roots, deadline, |db| {
            current_schema(db)?;
            Ok(db.query_row(
                "SELECT EXISTS(SELECT 1 FROM projects p JOIN app a ON a.id=1
                    WHERE p.id=?1 AND p.json=?2 AND a.json=?3 AND json_extract(a.json,'$.activeProject.id')=p.id
                    AND json_extract(a.json,'$.task') IS NULL)",
                params![id, record, post], |row| row.get::<_, bool>(0),
            )?)
        }).map_err(|_| Unknown)?;
        if stored != file || actual_epoch != committed_epoch || !confirmed || verify().is_err() {
            return Err(Unknown);
        }
        Ok(())
    }
}
