use super::*;
struct Target {
    path: String,
    before: Option<[u8; 32]>,
    after: Option<[u8; 32]>,
    bytes: Vec<u8>,
}
impl OrdinaryCheckpointReview {
    pub fn apply(
        mut self,
        paths: &[String],
        directory: ProjectDirectory,
        authorized: impl Fn() -> bool,
        deadline: Instant,
    ) -> Result<CheckpointApplied> {
        if paths.is_empty()
            || paths.len() > 100
            || paths.iter().collect::<BTreeSet<_>>().len() != paths.len()
            || paths
                .iter()
                .any(|s| !self.paths.iter().any(|r| r.restorable && r.path == *s))
        {
            return Err(Unsupported);
        }
        let directory = Arc::new(directory);
        let assert_grant = || -> Result<()> {
            if !authorized() || Instant::now() >= deadline {
                return Err(Stale);
            }
            let path = directory
                .source_path()
                .map_err(|_| Stale)?
                .to_str()
                .ok_or(Unsupported)?;
            if !same_path(
                path.strip_prefix(r"\\?\").unwrap_or(path),
                self.folder.strip_prefix(r"\\?\").unwrap_or(&self.folder),
            ) {
                return Err(Stale);
            }
            Ok(())
        };
        assert_grant()?;
        self.source.current(deadline)?;
        let roots = self.source.roots.clone();
        let task = self.source.task.clone();
        let checkpoint_id = self.id.clone();
        if context::workspace_identity(&roots, &self.folder)? != directory.identity() {
            return Err(Stale);
        }
        let _slot = recovery::process_slot(&roots)?;
        let mut targets = Vec::new();
        let mut operation = json!({});
        let mut backup_id = String::new();
        let mut expected_after = String::new();
        context::reviewer_snapshot(
            &roots,
            &self.folder,
            deadline,
            Some(&self.revision),
            |current, revision, verify| {
                if revision != self.revision
                    || change_paths(current, &self.saved["files"])?
                        .iter()
                        .filter(|r| paths.contains(&r.path) && r.restorable)
                        .count()
                        != paths.len()
                {
                    return Err(Stale);
                }
                let mut before = serde_json::Map::new();
                let mut after = serde_json::Map::new();
                let mut total = 0;
                for path in paths {
                    let left = current.get(path);
                    let right = self.saved["files"].get(path);
                    let previous = bounded_text(&roots, left, deadline)?;
                    let next = bounded_text(&roots, right, deadline)?;
                    total +=
                        previous.as_ref().map_or(0, Vec::len) + next.as_ref().map_or(0, Vec::len);
                    if total > 16 * 1024 * 1024 {
                        return Err(Unsupported);
                    }
                    targets.push(Target {
                        path: path.clone(),
                        before: previous.as_deref().map(hash),
                        after: next.as_deref().map(hash),
                        bytes: next.unwrap_or_default(),
                    });
                    if let Some(v) = left {
                        before.insert(path.clone(), v.clone());
                    }
                    if let Some(v) = right {
                        after.insert(path.clone(), v.clone());
                    }
                }
                let mut projected = map_files(current)?.clone();
                for path in paths {
                    match self.saved["files"].get(path) {
                        Some(row) => {
                            projected.insert(path.clone(), row.clone());
                        }
                        None => {
                            projected.remove(path);
                        }
                    }
                }
                expected_after = super::revision(&Value::Object(projected))?;
                self.source.edit(deadline,|db,raw|{
                assert_grant()?;idle(&roots,db,raw)?;verify()?;
                if metadata(db,&task,&checkpoint_id)?!=self.saved{return Err(Stale);}
                let t=parse(&raw.task)?;let pr=parse(&raw.project)?;if pr["root"]!=self.folder{return Err(Stale);}
                let title=t["title"].as_str().ok_or(Unsupported)?;
                let created=records::now(db)?;backup_id=journal::uuid(db)?;
                let info=json!({"id":backup_id,"taskId":task,"title":format!("Before restore · {title}"),"revision":revision,"createdAt":created});
                let mut backup=info.clone();backup["files"]=current.clone();
                db.execute("INSERT INTO checkpoints(id,task_id,revision,json) VALUES(?1,?2,?3,?4)",params![backup_id,task,revision,backup.to_string()])?;
                let app=parse(&raw.app)?;let mut entries=app["checkpoints"].as_array().cloned().ok_or(Unsupported)?;
                if entries.len()>=4096{return Err(Unsupported);}entries.insert(0,info);
                if db.execute("UPDATE app SET json=json_set(json,'$.checkpoints',json(?1)) WHERE id=1 AND json=?2",params![Value::Array(entries).to_string(),raw.app])?!=1{return Err(Stale);}
                let id=journal::uuid(db)?;
                operation=json!({"id":id,"status":"applying","paths":paths,"before":before,"after":after,"completed":[]});
                db.execute("INSERT INTO restore_operations(id,task_id,json) VALUES(?1,?2,?3)",params![id,task,operation.to_string()])?;
                Ok(())
            })
            },
        )?;
        // From the first durable intent onward an interruption may have changed
        // files. Preserve the pending path and original backup for inspection.
        let applied = (|| {
            for target in targets {
                assert_grant()?;
                let mut pending = operation.clone();
                pending["pending"] = json!(target.path);
                update_operation(
                    &mut self.source,
                    &operation,
                    &pending,
                    deadline,
                    &assert_grant,
                )?;
                operation = pending;
                let mut writer = CheckpointFileWrite::prepare_transition_after_pending(
                    directory.clone(),
                    &target.path,
                    target.before,
                    target.after,
                    target.bytes,
                )
                .map_err(|_| Unknown)?;
                assert_grant()?;
                self.source.current(deadline)?;
                writer.publish_after_pending().map_err(|_| Unknown)?;
                drop(writer);
                let mut next = operation.clone();
                next.as_object_mut().ok_or(Unknown)?.remove("pending");
                next["completed"]
                    .as_array_mut()
                    .ok_or(Unknown)?
                    .push(json!(target.path));
                update_operation(&mut self.source, &operation, &next, deadline, &assert_grant)?;
                operation = next;
            }
            context::reviewer_snapshot(
                &roots,
                &self.folder,
                deadline,
                Some(&expected_after),
                |live, rev, verify| {
                    for name in paths {
                        if live.get(name).map(|f| &f["hash"])
                            != self.saved["files"].get(name).map(|f| &f["hash"])
                        {
                            return Err(Unknown);
                        }
                    }
                    self.source.edit(deadline,|db,raw|{
                    assert_grant()?;verify()?;
                    let mut t=parse(&raw.task)?;
                    let stored:(String,String)=db.query_row("SELECT revision,json FROM baselines WHERE task_id=?1 AND length(CAST(json AS BLOB))<=?2",params![task,MEMBERS_LIMIT],|r|Ok((r.get(0)?,r.get(1)?)))?;
                    if t["baselineRevision"]!=stored.0{return Err(Stale);}
                    t["changes"]=navigation::snapshot_changes(&parse(&stored.1)?,&stored.0,live,rev,deadline)?;
                    t["revision"]=json!(rev);t["check"]=Value::Null;t["checkReceipts"]=json!([]);t["previewRevision"]=Value::Null;t["acceptedRevision"]=Value::Null;
                    let body="Selected files restored. Use the Before restore checkpoint to redo. Git staging and conversation history were not changed.";
                    let message=json!({"id":journal::uuid(db)?,"role":"system","text":body,"at":records::now(db)?});
                    records::message(db,&task,&message,body)?;records::push_message(&mut t,message)?;
                    records::save(db,raw,&mut t)?;
                    let mut done=operation.clone();done["status"]=json!("completed");
                    write_operation(db,&task,&operation,&done)
                })
                },
            )
        })();
        applied.map_err(|_| Unknown)?;
        Ok(CheckpointApplied {
            files: paths.len(),
            backup_id,
        })
    }
}
fn write_operation(db: &Connection, task: &str, prior: &Value, next: &Value) -> Result<()> {
    let id = prior["id"].as_str().ok_or(Unknown)?;
    if db.execute(
        "UPDATE restore_operations SET json=?1 WHERE id=?2 AND task_id=?3 AND json=?4",
        params![next.to_string(), id, task, prior.to_string()],
    )? != 1
    {
        return Err(Stale);
    }
    Ok(())
}
fn update_operation(
    source: &mut Source,
    prior: &Value,
    next: &Value,
    deadline: Instant,
    current: &dyn Fn() -> Result<()>,
) -> Result<()> {
    let task = source.task.clone();
    source.edit(deadline, |db, _| {
        current()?;
        write_operation(db, &task, prior, next)
    })
}
