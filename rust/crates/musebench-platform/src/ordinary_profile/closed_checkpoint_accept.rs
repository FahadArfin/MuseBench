// A snapshot is not evidence that the user inspected a page. The native
// preview additionally supplies the live, revocable navigation witness.
pub struct SavedPreviewSnapshot {
    source: Source,
    root: String,
    files: Value,
    pub revision: String,
    pub acceptance_block: Option<String>,
    // A stopped or replaced viewer must never supply an inspection to the
    // next navigation, even when it renders identical bytes.
    inspection: std::sync::Mutex<Option<(String, std::sync::Weak<AtomicBool>)>>,
}

fn acceptance_block(task: &Value, project: &Value, rev: &str) -> Result<Option<String>> {
    if task["acceptedRevision"] == rev {
        return Ok(Some("This revision already has a saved checkpoint.".into()));
    }
    if task["revision"] != rev {
        return Ok(Some(
            "Refresh project changes and run checks on these files first.".into(),
        ));
    }
    if task["planApproved"] != true {
        return Ok(Some(
            "Approve the plan before accepting this revision.".into(),
        ));
    }
    if task["runtimeComplete"] != true {
        return Ok(Some(
            "Finish the active work or approve a manual plan first.".into(),
        ));
    }
    let missing =
        crate::ordinary_profile::SavedProjectChecks::missing_validation(task, project, rev)?;
    if !missing.is_empty() {
        return Ok(Some(format!(
            "Run the remaining validation steps for this revision: {}.",
            missing.join(", ")
        )));
    }
    let check = &task["check"];
    if check["nodeMode"] == "static-tutorial-v1" {
        if task["mode"] != "demo"
            || project["demo"] != true
            || check["tutorialCheck"]["filterEnabled"] != true
            || check["tutorialCheck"]["revision"] != rev
            || check["script"] != "test"
            || check["exitCode"] != 0
            || check["cleanupConfirmed"] != true
            || !check["id"].as_str().is_some_and(valid_id)
            || !task["checkReceipts"]
                .as_array()
                .and_then(|items| items.last())
                .is_some_and(|last| {
                    [
                        "id",
                        "nodeMode",
                        "script",
                        "status",
                        "revision",
                        "exitCode",
                        "cleanupConfirmed",
                        "tutorialCheck",
                    ]
                    .iter()
                    .all(|field| last[*field] == check[*field])
                })
        {
            return Ok(Some(
                "Run the tutorial check after applying the filter change.".into(),
            ));
        }
    }
    if !matches!(
        check.get("action"),
        None | Some(Value::Null) | Some(Value::Bool(false))
    ) || check["status"] != "passed"
        || check["revision"] != rev
        || check["cleanupConfirmed"] == false
        || !check["nativeCheckOwner"].is_null()
        || (!check["exitCode"].is_null() && check["exitCode"] != 0)
    {
        return Ok(Some(
            "Run a passing project check on this revision first.".into(),
        ));
    }
    Ok(None)
}

fn can_save(roots: &OrdinarySourceRoots, db: &Connection, raw: &Rows, task: &str) -> Result<()> {
    idle(roots, db, raw)?;
    if db.query_row("SELECT EXISTS(SELECT 1 FROM restore_operations WHERE task_id=? AND json_extract(json,'$.status') IS NOT 'completed')",[task],|r|r.get::<_,bool>(0))? {
        return Err(Unsupported);
    }
    Ok(())
}

impl SavedPreviewSnapshot {
    pub fn inspect(
        profile: Arc<OrdinaryProfile>,
        project: &str,
        task: &str,
        deadline: Instant,
    ) -> Result<Self> {
        if !valid_id(project) || !valid_id(task) {
            return Err(Unsupported);
        }
        let roots = OrdinarySourceRoots::prepare(profile)?;
        let (file, stamp, epoch, (raw, root, ready)) = read_closed_db(&roots, deadline, |db| {
            let (_, root) = history_tools::selected(db, project, task)?;
            let raw = rows(db, project, task)?;
            let ready = match can_save(&roots, db, &raw, task) {
                Ok(()) => true,
                Err(Unsupported) => false,
                Err(e) => return Err(e),
            };
            Ok((raw, root, ready))
        })?;
        let workspace = Arc::new(roots.hold_project_workspace(&root)?);
        let (files, revision) =
            context::reviewer_snapshot(&roots, &root, deadline, None, |files, rev, verify| {
                verify()?;
                if super::revision(files)? != rev {
                    return Err(Stale);
                }
                Ok((files.clone(), rev.to_owned()))
            })?;
        let acceptance_block = if ready {
            acceptance_block(&parse(&raw.task)?, &parse(&raw.project)?, &revision)?
        } else {
            Some("Finish active sessions, checks or pending restores before accepting.".into())
        };
        let source = Source {
            transaction: None,
            scheduled: None,
            roots,
            workspace,
            file,
            stamp,
            epoch,
            rows: raw,
            project: project.into(),
            task: task.into(),
        };
        source.current(deadline)?;
        Ok(Self {
            source,
            root,
            files,
            revision,
            acceptance_block,
            inspection: std::sync::Mutex::new(None),
        })
    }

    pub fn matches_owner(&self, project: &str, task: &str) -> bool {
        self.source.project == project && self.source.task == task
    }

    pub fn html_paths(&self) -> Vec<String> {
        let mut paths: Vec<_> = self
            .files
            .as_object()
            .into_iter()
            .flat_map(|m| m.iter())
            .filter(|(name, row)| {
                row["binary"] == false
                    && name.rsplit_once('.').is_some_and(|(_, ext)| {
                        ext.eq_ignore_ascii_case("html") || ext.eq_ignore_ascii_case("htm")
                    })
            })
            .map(|(name, _)| name.to_owned())
            .collect();
        paths.sort_by_key(|path| (!path.eq_ignore_ascii_case("index.html"), path.clone()));
        paths
    }

    pub fn verify_resource(&self, relative: &str, bytes: &[u8]) -> bool {
        if !path_allowed(relative) || bytes.len() > 2 * 1024 * 1024 {
            return false;
        }
        let Some(record) = self.files.get(relative) else {
            return false;
        };
        record["size"] == bytes.len() && record["hash"] == format!("{:x}", Sha256::digest(bytes))
    }
    pub fn verify_html(&self, relative: &str, bytes: &[u8]) -> bool {
        self.files[relative]["binary"] == false
            && relative.rsplit_once('.').is_some_and(|(_, ext)| {
                ext.eq_ignore_ascii_case("html") || ext.eq_ignore_ascii_case("htm")
            })
            && self.verify_resource(relative, bytes)
    }
    pub fn tutorial_filter_enabled(&self) -> Option<bool> {
        navigation::OrdinarySavedNavigation::tutorial_filter_enabled(&self.files)
    }

    // The standalone controller keeps the inspection with the live viewer.
    // Cold startup, Stop and every new navigation start with no inspection.
    pub fn mark_inspected(
        &self,
        page: &str,
        live: &Arc<AtomicBool>,
        deadline: Instant,
    ) -> Result<()> {
        let source = &self.source;
        let authorize = || {
            if !live.load(std::sync::atomic::Ordering::Acquire) || Instant::now() >= deadline {
                return Err(Stale);
            }
            source.roots.check_project_workspace(&source.workspace)?;
            Ok(())
        };
        authorize()?;
        if (page.is_empty() && self.vite_scripts().is_empty())
            || (!page.is_empty() && !self.html_paths().iter().any(|p| p == page))
            || parse(&source.rows.task)?["revision"] != self.revision
        {
            return Err(Unsupported);
        }
        source.current(deadline)?;
        context::reviewer_snapshot(
            &source.roots,
            &self.root,
            deadline,
            None,
            |files, revision, verify| {
                if revision != self.revision || files != &self.files {
                    return Err(Stale);
                }
                verify()?;
                source.current(deadline)?;
                authorize()?;
                // Never wait for another inspection on the UI or shutdown path.
                // Workspace authorization above may perform filesystem work, so
                // keep it outside the inspection lock.
                let mut saved = self.inspection.try_lock().map_err(|_| Stale)?;
                if !live.load(std::sync::atomic::Ordering::Acquire) || Instant::now() >= deadline {
                    return Err(Stale);
                }
                *saved = Some((page.to_owned(), Arc::downgrade(live)));
                Ok(())
            },
        )?;
        if !self.is_inspected(page, live) {
            return Err(Stale);
        }
        Ok(())
    }

    pub fn is_inspected(&self, page: &str, live: &AtomicBool) -> bool {
        live.load(std::sync::atomic::Ordering::Acquire)
            && self.inspection.try_lock().is_ok_and(|entry| {
                entry.as_ref().is_some_and(|(expected, viewer)| {
                    expected == page
                        && viewer
                            .upgrade()
                            .is_some_and(|held| std::ptr::eq(held.as_ref(), live))
                })
            })
    }

    // Require both the original database generation and the current workspace.
    // A successful, repeated click on an expired preview can never re-publish.
    pub fn accept(&self, page: &str, live: &AtomicBool, deadline: Instant) -> Result<String> {
        let src = &self.source;
        let rev = self.revision.as_str();
        let task = &src.task;
        let authorize = || {
            if !self.is_inspected(page, live) || Instant::now() >= deadline {
                return Err(Stale);
            }
            src.roots.check_project_workspace(&src.workspace)?;
            Ok(())
        };
        if self.acceptance_block.is_some() || !self.html_paths().iter().any(|s| s == page) {
            return Err(Unsupported);
        }
        authorize()?;
        src.current(deadline)?;
        let ((id, expected), expected_epoch) = context::reviewer_snapshot(
            &src.roots,
            &self.root,
            deadline,
            Some(rev),
            |files, revision, verify| {
                if revision != rev || files != &self.files {
                    return Err(Stale);
                }
                authorize()?;
                commit_closed(
                    &src.roots,
                    src.file,
                    &src.stamp,
                    src.epoch,
                    deadline,
                    |db| {
                        let raw = rows(db, &src.project, task)?;
                        if raw != src.rows
                            || history_tools::selected(db, &src.project, task)?.1 != self.root
                        {
                            return Err(Stale);
                        }
                        can_save(&src.roots, db, &raw, task)?;
                        let mut t = parse(&raw.task)?;
                        let project = parse(&raw.project)?;
                        if project["root"] != self.root
                            || (t["check"]["nodeMode"] == "static-tutorial-v1"
                                && self.tutorial_filter_enabled() != Some(true))
                            || acceptance_block(&t, &project, rev)?.is_some()
                        {
                            return Err(Stale);
                        }
                        let stored:(String,String)=db.query_row("SELECT revision,json FROM baselines WHERE task_id=?1 AND length(CAST(json AS BLOB))<=?2",params![task,MEMBERS_LIMIT],|r|Ok((r.get(0)?,r.get(1)?)))?;
                        if t["baselineRevision"] != stored.0 {
                            return Err(Stale);
                        }
                        t["changes"] = navigation::snapshot_changes(
                            &parse(&stored.1)?,
                            &stored.0,
                            files,
                            rev,
                            deadline,
                        )?;
                        let id = journal::uuid(db)?;
                        let created = records::now(db)?;
                        let info = json!({"id":id,"taskId":task,"title":t["title"].as_str().ok_or(Unsupported)?,"revision":rev,"createdAt":created});
                        let mut saved = info.clone();
                        saved["files"] = files.clone();
                        let text = saved.to_string();
                        if text.len() > MEMBERS_LIMIT as usize {
                            return Err(Unsupported);
                        }
                        let mut entries = parse(&raw.app)?["checkpoints"]
                            .as_array()
                            .cloned()
                            .ok_or(Unsupported)?;
                        if entries.len() >= 4096 {
                            return Err(Unsupported);
                        }
                        entries.insert(0, info);
                        authorize()?;
                        db.execute(
                            "INSERT INTO checkpoints(id,task_id,revision,json) VALUES(?1,?2,?3,?4)",
                            params![id, task, rev, text],
                        )?;
                        t["acceptedRevision"] = json!(rev);
                        // The preview is released on success. Never persist a lease to a dead viewer.
                        t["previewRevision"] = Value::Null;
                        let body = format!("Local checkpoint saved for revision {}.", &rev[..12]);
                        let msg = json!({"id":journal::uuid(db)?,"role":"system","text":body,"at":created});
                        records::message(db, task, &msg, &body)?;
                        records::push_message(&mut t, msg)?;
                        records::save(db, &raw, &mut t)?;
                        if db.execute("UPDATE app SET json=json_set(json,'$.checkpoints',json(?1)) WHERE id=1 AND json_extract(json,'$.task.id')=?2 AND json_extract(json,'$.task.acceptedRevision')=?3",params![Value::Array(entries).to_string(),task,rev])?!=1{return Err(Stale);}
                        let expected = rows(db, &src.project, task)?;
                        if metadata(db, task, &id)? != saved
                            || parse(&expected.app)?["checkpoints"][0]["id"] != id
                        {
                            return Err(Stale);
                        }
                        Ok((id, expected))
                    },
                    || {
                        verify()?;
                        authorize()
                    },
                )
            },
        )?;
        let (file, _, epoch, readback) = read_closed_db(&src.roots, deadline, |db| {
            if metadata(db, task, &id)?["revision"] != rev {
                return Err(Stale);
            }
            rows(db, &src.project, task)
        })
        .map_err(|_| Unknown)?;
        if file != src.file || epoch != expected_epoch || readback != expected {
            return Err(Unknown);
        }
        Ok(id)
    }
}
