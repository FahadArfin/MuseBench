use super::*;
use std::cell::RefCell;

fn details(name: &str, goals: &str, context: &str) -> Result<(String, String)> {
    let name = name.trim();
    let stem = name.split('.').next().unwrap_or("").to_ascii_lowercase();
    let reserved = matches!(stem.as_str(), "con" | "prn" | "aux" | "nul")
        || stem
            .strip_prefix("com")
            .or_else(|| stem.strip_prefix("lpt"))
            .is_some_and(|s| {
                s.chars().count() == 1 && s.chars().all(|c| c.is_ascii_digit() || "¹²³".contains(c))
            });
    if name.is_empty()
        || name.encode_utf16().count() > 80
        || reserved
        || name.starts_with('.')
        || name.ends_with(['.', ' '])
        || name.chars().any(|c| c < ' ' || r#"<>:"/\|?*"#.contains(c))
        || goals.encode_utf16().count() > 1500
        || context.encode_utf16().count() > 2000
        || goals.contains('\0')
        || context.contains('\0')
    {
        return Err(Unsupported);
    }
    let mut instructions = goals.trim().to_owned();
    if !context.trim().is_empty() {
        if !instructions.is_empty() {
            instructions.push_str("\n\n");
        }
        instructions.push_str("Context:\n");
        instructions.push_str(context.trim());
    }
    Ok((name.into(), instructions))
}

struct Staged {
    directory: DirectoryLease,
    readme: Option<File>,
    object: Option<File>,
    new_object: bool,
    published: bool,
}
impl Drop for Staged {
    fn drop(&mut self) {
        // Only exact exclusively-created FILE_CREATE handles are disposable.
        // A commit with an unknown outcome must keep its complete workspace.
        if !self.published {
            if self.new_object {
                if let Some(f) = self.object.take() {
                    let _ = mark_delete_on_close(&f);
                }
            }
            if let Some(f) = self.readme.take() {
                let _ = mark_delete_on_close(&f);
            }
            let _ = mark_delete_on_close(&self.directory.file);
        }
    }
}
impl Staged {
    fn prepare(roots: &OrdinarySourceRoots, folder: &str, readme: &[u8]) -> Result<Self> {
        let parent = &roots.handles.directories[2];
        let dir = nt_open_shared_inner(Some(&parent.file), folder, true, false, Some(1), true)?;
        let directory = DirectoryLease::from_file(dir)?;
        let mut stage = Self {
            directory,
            readme: None,
            object: None,
            new_object: false,
            published: false,
        };
        check_parent(&parent.facts, &stage.directory.facts)?;
        stage.readme = Some(nt_open_shared_inner(
            Some(&stage.directory.file),
            "README.md",
            true,
            true,
            Some(1),
            true,
        )?);
        let file = stage.readme.as_mut().ok_or(Unsupported)?;
        file.write_all(readme).map_err(|_| Unsupported)?;
        file.sync_all().map_err(|_| Unsupported)?;
        let data = &roots.handles.directories[0].file;
        let objects = match open_relative(data, "source-objects", false, false) {
            Ok(dir) => dir,
            Err(ProfileError::MissingEntry) => open_relative(data, "source-objects", true, false)?,
            Err(e) => return Err(e.into()),
        };
        check_directory(&objects)?;
        let hash = format!("{:x}", Sha256::digest(readme));
        match nt_open_shared(Some(&objects), &hash, false, true, Some(1)) {
            Ok(file) => {
                check_regular(&file, file_identity(&file)?)?;
                let mut bytes = vec![0u8; readme.len()];
                if file.metadata().map_err(|_| Unsupported)?.len() != readme.len() as u64
                    || file.seek_read(&mut bytes, 0).map_err(|_| Stale)? != bytes.len()
                    || bytes != readme
                {
                    return Err(Unsupported);
                }
                stage.object = Some(file);
            }
            Err(ProfileError::MissingEntry) => {
                let file = nt_open_shared_inner(Some(&objects), &hash, true, true, Some(1), true)?;
                stage.new_object = true;
                stage.object = Some(file);
                let file = stage.object.as_mut().ok_or(Unsupported)?;
                file.write_all(readme).map_err(|_| Unsupported)?;
                file.sync_all().map_err(|_| Unsupported)?;
            }
            Err(e) => return Err(e.into()),
        }
        Ok(stage)
    }
    fn verify(&self, roots: &OrdinarySourceRoots) -> Result<()> {
        self.directory.revalidate()?;
        check_parent(&roots.handles.directories[2].facts, &self.directory.facts)?;
        let file = self.readme.as_ref().ok_or(Unsupported)?;
        check_regular(file, file_identity(file)?)?;
        let mut entries = std::fs::read_dir(&self.directory.facts.guid_path).map_err(|_| Stale)?;
        if entries
            .next()
            .transpose()
            .map_err(|_| Stale)?
            .is_none_or(|e| e.file_name() != "README.md")
            || entries.next().is_some()
        {
            return Err(Stale);
        }
        Ok(())
    }
}
impl OrdinarySavedNavigation {
    pub fn create_project(
        profile: Arc<OrdinaryProfile>,
        prior_project: Option<&str>,
        prior_task: Option<&str>,
        name: &str,
        goals: &str,
        context: &str,
        deadline: Instant,
    ) -> Result<String> {
        let (name, instructions) = details(name, goals, context)?;
        let roots = OrdinarySourceRoots::prepare(profile)?;
        let inspect = |db: &Connection| -> Result<String> {
            current_schema(db)?;
            let app: String = db.query_row(
                "SELECT json FROM app WHERE id=1 AND length(CAST(json AS BLOB))<=?",
                [MEMBERS_LIMIT],
                |r| r.get(0),
            )?;
            let state = json_value(&app)?;
            if state["activeProject"]["id"].as_str() != prior_project
                || state["task"]["id"].as_str() != prior_task
            {
                return Err(Stale);
            }
            if state["projects"].as_array().is_none_or(|v| v.len() >= 100)
                || state["busy"] == true
                || state["preview"]["status"] != "stopped"
                || state["runtime"]["permissionVerified"] == true
                || !state["runtime"]["sessionId"].is_null()
                || matches!(
                    state["runtime"]["cleanup"].as_str(),
                    Some("pending" | "unconfirmed")
                )
                || !state["task"].is_null() && !simple_saved_task(&state["task"])
                    && (state["task"]["chatRelation"].is_null()
                        || navigation_owner(db,prior_project,prior_task,false,&[]).is_err())
                || state["tasks"]
                    .as_array()
                    .is_none_or(|ts| ts.iter().any(|t| t["runtimeBusy"] == true))
            {
                return Err(Unsupported);
            }
            if let Some(id) = prior_project {
                let same:bool = db.query_row("SELECT EXISTS(SELECT 1 FROM projects WHERE id=?1 AND json(json)=json_extract(?2,'$.activeProject'))", params![id, app], |r|r.get(0))?;
                if !same {
                    return Err(Stale);
                }
            }
            if let Some(id) = prior_task {
                let same:bool = db.query_row("SELECT EXISTS(SELECT 1 FROM tasks WHERE id=?1 AND json(json)=json_extract(?2,'$.task'))", params![id, app], |r|r.get(0))?;
                if !same {
                    return Err(Stale);
                }
            }
            Ok(app)
        };
        let (file, stamp, epoch, raw) = read_closed_db(&roots, deadline, inspect)?;
        let mut app = json_value(&raw)?;
        let active = app["activeProject"]["root"]
            .as_str()
            .map(|path| roots.hold_project_workspace(path))
            .transpose()?;
        let staged = RefCell::new(None::<Staged>);
        let result = commit_closed(
            &roots,
            file,
            &stamp,
            epoch,
            deadline,
            |db| {
                if inspect(db)? != raw {
                    return Err(Stale);
                }
                let id = journal::uuid(db)?;
                let folder = format!("project-{}", journal::uuid(db)?);
                let project = Staged::prepare(
                    &roots,
                    &folder,
                    format!("# {name}\n\n{instructions}\n").as_bytes(),
                )?;
                let path = normalized_path(&project.directory.file, 0)?;
                let path = path.strip_prefix(r"\\?\").ok_or(Unsupported)?;
                let record = json!({"id":id,"name":name,"root":path,"demo":false,"scripts":{},"instructions":instructions,"repositoryUrl":null,"branch":null});
                staged.replace(Some(project));
                db.execute(
                    "INSERT INTO projects(id,json) VALUES(?,?)",
                    params![id, record.to_string()],
                )?;
                app["projects"]
                    .as_array_mut()
                    .ok_or(Unsupported)?
                    .push(record.clone());
                app["activeProject"] = record;
                app["task"] = Value::Null;
                app["error"] = Value::Null;
                let size:i64=db.query_row("SELECT coalesce(sum(length(CAST(json AS BLOB))+length(CAST(draft_key AS BLOB))+8),0) FROM code_drafts",[],|r|r.get(0))?;
                if size > MEMBERS_LIMIT {
                    return Err(Unsupported);
                }
                let drafts: String = db.query_row(
                    "SELECT json_group_object(draft_key,json(json)) FROM code_drafts",
                    [],
                    |r| r.get(0),
                )?;
                if drafts.len() > MEMBERS_LIMIT as usize {
                    return Err(Unsupported);
                }
                app["drafts"] = json_value(&drafts)?;
                let post = app.to_string();
                if post.len() > MEMBERS_LIMIT as usize {
                    return Err(Unsupported);
                }
                if db.execute(
                    "UPDATE app SET json=? WHERE id=1 AND json=?",
                    params![post, raw],
                )? != 1
                {
                    return Err(Stale);
                }
                Ok((id, post))
            },
            || {
                if let Some(owner) = &active {
                    roots.check_project_workspace(owner)?;
                }
                staged.borrow().as_ref().ok_or(Stale)?.verify(&roots)
            },
        );
        if result.is_ok() || matches!(result, Err(Unknown)) {
            if let Some(project) = staged.borrow_mut().as_mut() {
                project.published = true;
            }
        }
        let ((project, after), new_epoch) = result?;
        let (current, _, next, stored) = read_closed_db(&roots, deadline, |db| {
            Ok(db.query_row("SELECT json FROM app WHERE id=1", [], |r| {
                r.get::<_, String>(0)
            })?)
        })
        .map_err(|_| Unknown)?;
        if current != file
            || next != new_epoch
            || stored != after
            || staged
                .borrow()
                .as_ref()
                .ok_or(Unknown)?
                .verify(&roots)
                .is_err()
        {
            return Err(Unknown);
        }
        Ok(project)
    }
}

impl OrdinaryProfile {
    /// Consume the CodeConversation picker handle directly. Only the decoded
    /// text is returned to the project form, never the selected file name.
    pub fn read_project_context(file: File) -> std::result::Result<String, String> {
        const LIMIT: usize = 8_000;
        const CHOOSE: &str = "Choose a small .txt or .md file.";
        const CHANGED: &str = "The selected file changed or is unavailable. Choose it again.";
        let identity = file_identity(&file).map_err(|_| CHANGED)?;
        check_regular(&file, identity).map_err(|_| CHOOSE)?;
        let metadata = file.metadata().map_err(|_| CHANGED)?;
        let path = Zeroizing::new(normalized_path(&file, 0).map_err(|_| CHANGED)?);
        let supported = Path::new(path.as_str())
            .file_name()
            .and_then(|name| name.to_str())
            .filter(|name| !name.contains(':'))
            .and_then(|name| name.rsplit_once('.'))
            .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("md") || ext.eq_ignore_ascii_case("txt"));
        if !supported || metadata.len() > LIMIT as u64 {
            return Err(CHOOSE.into());
        }

        let mut bytes = Zeroizing::new(vec![0u8; LIMIT + 1]);
        let mut used = 0;
        loop {
            let n = file.seek_read(&mut bytes[used..], used as u64).map_err(|_| CHANGED)?;
            if n == 0 {
                break;
            }
            used += n;
            if used > LIMIT {
                return Err(CHOOSE.into());
            }
        }
        check_regular(&file, identity).map_err(|_| CHANGED)?;
        let after = file.metadata().map_err(|_| CHANGED)?;
        if used as u64 != metadata.len()
            || after.len() != metadata.len()
            || after.last_write_time() != metadata.last_write_time()
            || Zeroizing::new(normalized_path(&file, 0).map_err(|_| CHANGED)?).as_str() != path.as_str()
        {
            return Err(CHANGED.into());
        }
        let text = std::str::from_utf8(&bytes[..used]).map_err(|_| "Choose a UTF-8 text file.")?;
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        if text.contains('\0') {
            return Err("Choose a plain text file.".into());
        }
        if text.encode_utf16().count() > 2_000 {
            return Err("Project context can contain up to 2,000 characters.".into());
        }
        Ok(text.to_owned())
    }
}
