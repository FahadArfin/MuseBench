// The bundled SQLite rejects file URLs with a remote authority. Keep
// bootstrap local and avoid interpreting an extended UNC name as relative.
fn bootstrap_url_path(path: &str) -> Option<&str> {
    let local = path.strip_prefix(r"\\?\")?;
    match local.as_bytes() {
        [drive, b':', b'\\', ..] if drive.is_ascii_alphabetic() => Some(local),
        _ => None,
    }
}

#[cfg(test)]
#[test]
fn bootstrap_url_path_requires_a_local_drive_root() {
    assert_eq!(bootstrap_url_path(r"\\?\C:\data\musebench.sqlite"),
        Some(r"C:\data\musebench.sqlite"));
    assert!(bootstrap_url_path(r"\\?\UNC\server\share\musebench.sqlite").is_none());
    assert!(bootstrap_url_path(r"\\?\C:relative.sqlite").is_none());
    assert!(bootstrap_url_path(r"C:\data\musebench.sqlite").is_none());
}

fn persisted_sidebar(
    db: &Connection,
    deadline: Instant,
) -> Result<Value, ReadError> {
    persisted_sidebar_with_check_owner(db,deadline,None)
}

fn persisted_sidebar_with_check_owner(db:&Connection,deadline:Instant,pending:Option<&std::cell::Cell<bool>>)->Result<Value,ReadError>{
    check_table(db,"app","CREATE TABLE app(id INTEGER PRIMARY KEY CHECK(id=1),json TEXT NOT NULL)")?;
    let (project,task,has_owner):(Option<String>,Option<String>,bool)=db.query_row("SELECT json_extract(json,'$.activeProject.id'),json_extract(json,'$.task.id'),CASE WHEN ?1 THEN json_type(json,'$.task.check.nativeCheckOwner') IS 'object' AND json_extract(json,'$.task.check.status') IS 'running' ELSE 0 END FROM app WHERE id=1 AND length(CAST(json AS BLOB))<=16777216",
        [pending.is_some()],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?;
    if let Some(pending)=pending {pending.set(has_owner);}
    let (projects,project_page)=sidebar_project_page(db,project.as_deref(),0,None,deadline)?;
    if project
        .as_ref()
        .is_some_and(|id| !projects.iter().any(|p| p["id"].as_str() == Some(id)))
        || project.is_none() && task.is_some()
    {
        return Err(ReadError::Compatibility);
    }
    let active = project
        .as_ref()
        .map(|project_id| json!({"projectId":project_id,"taskId":task}));
    let project_id=project.as_deref().unwrap_or("");
    let page=sidebar_task_page(db,project_id,task.as_deref(),false,0,None,deadline)?;
    let mut rows = snapshot_sidebar(
        db,
        &json!({"active":active,"projects":projects,"tasks":page.ids}),
        deadline,
        if project_page["total"].as_u64().unwrap_or(0)>SIDEBAR_PAGE_SIZE as u64 { SidebarMembers::LargeProjectPage }else{ SidebarMembers::SelectedPage },
    )?;
    if project_page["total"].as_u64().unwrap_or(0)>SIDEBAR_PAGE_SIZE as u64{rows["projectPage"]=project_page;}
    if page.total>SIDEBAR_PAGE_SIZE{rows["chatPage"]=page.metadata(project_id);}
    rows["active"] = json!(active);
    rows["activeProjectRoot"] = projects.iter()
        .find(|row| row["id"].as_str() == project.as_deref())
        .map_or(Value::Null, |row| row["root"].clone());
    Ok(rows)
}

impl OrdinarySourceRoots {
    pub(crate) fn open_sidebar_with_check_recovery(&self,deadline:Instant)->Result<Option<Value>,crate::process::ProcessError>{
        use crate::process::ProcessError::{Rejected,ProjectCheckRecoveryRequired};
        let pending=std::cell::Cell::new(false);
        let snapshot=self.read_projected_bootstrap_db(deadline,|db|persisted_sidebar_with_check_owner(db,deadline,Some(&pending)),sidebar_project_ids).map_err(|_|Rejected)?;
        if pending.get(){
            let selected=snapshot.as_ref().ok_or(ProjectCheckRecoveryRequired)?;
            let project=selected["active"]["projectId"].as_str().ok_or(ProjectCheckRecoveryRequired)?;
            let task=selected["active"]["taskId"].as_str().ok_or(ProjectCheckRecoveryRequired)?;
            if closed_code_composer::SavedProjectChecks::recover_selected(self,project,task,deadline).map_err(|_|ProjectCheckRecoveryRequired)? {
                return self.read_bootstrap_sidebar(deadline).map_err(|_|ProjectCheckRecoveryRequired);
            }
        }
        Ok(snapshot)
    }
    pub(crate) fn read_bootstrap_sidebar(
        &self,
        deadline: Instant,
    ) -> Result<Option<Value>, ProfileError> {
        self.read_projected_bootstrap_db(deadline, |db| persisted_sidebar(db, deadline),sidebar_project_ids)
    }
    pub(crate) fn read_bootstrap_project_tasks(
        &self,
        project_id: &str,
        deadline: Instant,
    ) -> Result<Option<Value>, ProfileError> {
        Ok(self.read_bootstrap_task_page(project_id,None,0,None,deadline)?.map(|mut value|value["tasks"].take()))
    }
    pub(crate) fn read_bootstrap_history(
        &self,
        task_id: &str,
        before: Option<&str>,
        deadline: Instant,
    ) -> Result<Option<Value>, ProfileError> {
        self.read_bootstrap_history_page(task_id,before,false,deadline)
    }
    pub(super) fn with_bootstrap_db<T>(
        &self,
        deadline: Instant,
        read: impl FnOnce(&Connection) -> Result<T, ReadError>,
    ) -> Result<Option<T>, ProfileError> {
        let _reader = self.handles.database_access.read(deadline)?;
        self.revalidate()?;
        let directory = &self.handles.directories[0].file;
        let sidecar = |name: &str| match open_relative(directory, name, false, true) {
            Ok(f) => {
                check_regular(&f, file_identity(&f)?)?;
                Ok(true)
            }
            Err(ProfileError::MissingEntry) => Ok(false),
            Err(e) => Err(e),
        };
        if sidecar("musebench.sqlite-journal")? {
            return Ok(None);
        }
        let wal = sidecar("musebench.sqlite-wal")?;
        let shm = sidecar("musebench.sqlite-shm")?;
        if wal && shm {
            return self.read_controller_snapshot(deadline, read);
        }
        if wal || shm {
            return Ok(None);
        }
        // An immutable SQLite connection must never ignore a live writer or a
        // hot journal. Hold the canonical DB without write/delete sharing for
        // its entire lifetime, and verify absence of all recovery sidecars.
        let file = match nt_open_shared(Some(directory), "musebench.sqlite", false, true, Some(1)) {
            Ok(file) => file,
            Err(ProfileError::MissingEntry) => return Ok(None),
            Err(error) => return Err(error),
        };
        let identity = file_identity(&file)?;
        check_regular(&file, identity)?;
        let clean = || -> Result<bool, ProfileError> {
            Ok(!sidecar("musebench.sqlite-wal")?
                && !sidecar("musebench.sqlite-shm")?
                && !sidecar("musebench.sqlite-journal")?)
        };
        if !clean()? {
            return Ok(None);
        }
        let path = normalized_path(&file, 0)?;
        let Some(file_path) = bootstrap_url_path(&path) else {
            return Ok(None);
        };
        let mut uri =
            url::Url::from_file_path(file_path).map_err(|_| ProfileError::InvalidRequest)?;
        uri.set_query(Some("mode=ro&immutable=1"));
        let mut db = match Connection::open_with_flags(
            uri.as_str(),
            OpenFlags::SQLITE_OPEN_URI
                | OpenFlags::SQLITE_OPEN_READ_ONLY
                | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        ) {
            Ok(db) => db,
            Err(_) => return Ok(None),
        };
        db.progress_handler(2000, Some(move || Instant::now() >= deadline)).map_err(|_| ProfileError::IdentityChanged)?;
        db.execute_batch("PRAGMA trusted_schema=OFF;PRAGMA query_only=ON;BEGIN")
            .map_err(|_| ProfileError::IdentityChanged)?;
        let result = read(&db);
        db.close().map_err(|_| ProfileError::IdentityChanged)?;
        check_regular(
            &open_relative(directory, "musebench.sqlite", false, true)?,
            identity,
        )?;
        self.revalidate()?;
        if !clean()? {
            return Err(ProfileError::IdentityChanged);
        }
        match result {
            Ok(value) => Ok(Some(value)),
            Err(ReadError::Compatibility) => Ok(None),
            Err(ReadError::Stale) => Err(ProfileError::IdentityChanged),
        }
    }
}
