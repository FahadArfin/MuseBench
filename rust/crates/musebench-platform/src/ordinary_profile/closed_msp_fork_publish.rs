use super::*;
use journal::{copied_message, relation_clip as clip};

pub(super) fn preflight(source: &Source, task: &Value, deadline: Instant) -> Result<String> {
    let (id, stamp, epoch, _) = read_closed_db(&source.roots, deadline, |db| {
        if snapshot(db, &source.project, &source.task)? != source.basis {
            return Err(Stale);
        }
        let valid:bool=db.query_row("SELECT (SELECT count(*) FROM baselines WHERE task_id=?1 AND revision=?2)=1
            AND NOT EXISTS(SELECT 1 FROM execution_receipts WHERE task_id=?1 AND json_extract(json,'$.phase') IS NOT 'settled')",
            params![source.task,task["baselineRevision"].as_str().ok_or(Unsupported)?],|r|r.get(0))?;
        if !valid {
            return Err(Unsupported);
        }
        Ok(())
    })?;
    if id != source.file || stamp != source.stamp || epoch != source.epoch {
        return Err(Stale);
    }
    clip(task["request"].as_str().ok_or(Unsupported)?, 100)?;
    clip(
        &format!("Fork - {}", task["title"].as_str().ok_or(Unsupported)?),
        100,
    )?;
    let mut ids = BTreeSet::new();
    for m in task["messages"].as_array().ok_or(Unsupported)? {
        if !ids.insert(
            m["id"]
                .as_str()
                .filter(|id| valid_session(id))
                .ok_or(Unsupported)?,
        ) || !matches!(m["role"].as_str(), Some("user" | "assistant" | "system"))
            || m["text"]
                .as_str()
                .is_none_or(|s| s.encode_utf16().count() > 16000)
            || !m["at"].is_string()
        {
            return Err(Unsupported);
        }
        super::super::super::navigation::check_fork_media(m)?;
    }
    super::super::super::exec_turn::reviewer_snapshot(
        &source.roots,
        &source.basis.root,
        deadline,
        None,
        |_, revision, verify| {
            verify()?;
            Ok(revision.to_string())
        },
    )
}
pub(super) fn publish(
    s: &Source,
    p: &PendingNativeFork,
    leave: &PendingForkLeave,
    cursor: &str,
    deadline: Instant,
) -> Result<String> {
    let before = &s.basis;
    let ((expected, id), epoch) = super::super::super::exec_turn::reviewer_snapshot(
        &s.roots,
        &before.root,
        deadline,
        Some(&p.revision),
        |files, revision, verify| {
            if revision != p.revision {
                return Err(Stale);
            }
            verify()?;
            commit_closed(
                &s.roots,
                s.file,
                &s.stamp,
                s.epoch,
                deadline,
                |db| {
                    if snapshot(db, &s.project, &s.task)? != *before {
                        return Err(Stale);
                    }
                    let mut original: Value =
                        serde_json::from_str(&before.task).map_err(|_| Unsupported)?;
                    validate_parent(&original)?;
                    let (index, turn) = cut(&original, p.message.as_deref())?;
                    if index != p.index || turn != p.last_turn_id() {
                        return Err(Stale);
                    }
                    if receipts(&original)?
                        .iter()
                        .find(|r| r["commandId"] == p.command)
                        .is_none_or(|r| {
                            r["status"] != "releasing"
                                || r["childSessionId"] != leave.child
                                || r["leaveCommandId"] != leave.command
                        })
                    {
                        return Err(Stale);
                    }
                    let duplicate:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM tasks WHERE json_extract(json,'$.nativeSession.id')=?1 OR
                json_extract(json,'$.forkedFrom')=?2 AND EXISTS(SELECT 1 FROM json_each(tasks.json,'$.forkReceipts') WHERE json_extract(value,'$.commandId')=?3))",
                params![leave.child,s.task,p.command],|r|r.get(0))?;
                    if duplicate {
                        return Err(Stale);
                    }
                    let receipt = update_row(
                        &mut original,
                        p,
                        &json!({"status":"released","childSessionId":leave.child,"leaveCommandId":leave.command,"release":{"outcome":"released","viewCursor":cursor}}),
                    )?;
                    let now:String=db.query_row("SELECT max(strftime('%Y-%m-%dT%H:%M:%fZ','now'),strftime('%Y-%m-%dT%H:%M:%fZ',?1,'+0.001 seconds'))",[before.updated.as_str()],|r|r.get(0))?;
                    original["updatedAt"] = json!(now);
                    let raw = original.to_string();
                    if raw.len() > MEMBERS_LIMIT as usize
                        || db.execute(
                            "UPDATE tasks SET json=?1 WHERE id=?2 AND json=?3",
                            params![raw, s.task, before.task],
                        )? != 1
                    {
                        return Err(Stale);
                    }
                    let child_now: String = db.query_row(
                        "SELECT strftime('%Y-%m-%dT%H:%M:%fZ',?1,'+0.001 seconds')",
                        [now.as_str()],
                        |r| r.get(0),
                    )?;
                    let mut child = super::super::super::navigation::fork_shell(
                        db, &s.project, &original, files, revision, &child_now,
                    )?;
                    let id = child["id"].as_str().ok_or(Unsupported)?.to_owned();
                    let title = clip(
                        &format!("Fork - {}", original["title"].as_str().ok_or(Unsupported)?),
                        100,
                    )?;
                    let mut relation = json!({"kind":"fork","parentTaskId":s.task,"parentTitle":original["title"],"context":"native","createdAt":child_now});
                    if let Some(message) = &p.message {
                        relation["messageId"] = json!(message);
                    }
                    child["title"] = json!(title);
                    child["requestOrigin"] = json!("history");
                    child["chatRelation"] = relation.clone();
                    child["forkedFrom"] = json!(s.task);
                    child["nativeSession"] = original["nativeSession"].clone();
                    child["nativeSession"]["id"] = json!(leave.child);
                    child["nativeSession"]["seeded"] = json!(true);
                    child["nativeSession"]["status"] = json!("ready");
                    child["forkReceipts"] = json!([receipt]);
                    let messages = original["messages"].as_array().ok_or(Unsupported)?;
                    let copied: Vec<_> = messages[..index]
                        .iter()
                        .filter(|m| m["role"] != "system")
                        .collect();
                    let skip = copied.len().saturating_sub(149);
                    for source in copied.into_iter().skip(skip) {
                        let copy = copied_message(db, &original, source)?;
                        super::super::super::exec_turn::append_relation_message(db, &mut child, copy)?;
                    }
                    let text="Native conversation fork. Its saved history resumes independently after normal connection and tool review.";
                    let note =
                        json!({"id":journal::uuid(db)?,"role":"system","text":text,"at":child_now});
                    super::super::super::exec_turn::append_relation_message(db, &mut child, note)?;
                    let payload = child.to_string();
                    if payload.len() > MEMBERS_LIMIT as usize {
                        return Err(Unsupported);
                    }
                    db.execute(
                        "INSERT INTO tasks(id,json) VALUES(?1,?2)",
                        params![id, payload],
                    )?;
                    db.execute(
                        "UPDATE analytics_chats SET title=?1 WHERE task_id=?2",
                        params![title, id],
                    )?;
                    let mut app: Value =
                        serde_json::from_str(&before.app).map_err(|_| Unsupported)?;
                    if let Some(m) = p.message.as_ref().and_then(|id| {
                        messages
                            .iter()
                            .find(|m| m["id"] == *id && m["role"] == "user")
                    }) {
                        let key = format!("{}:{id}", s.project);
                        let a = |k: &str| m.get(k).cloned().unwrap_or_else(|| json!([]));
                        let draft = json!({"text":m["text"],"files":a("files"),"images":a("images"),"annotations":a("annotations"),"mode":"chat","updatedAt":child_now});
                        if draft.to_string().len() > DRAFT_LIMIT as usize {
                            return Err(Unsupported);
                        }
                        db.execute(
                            "INSERT INTO code_drafts(draft_key,json) VALUES(?1,?2)",
                            params![key, draft.to_string()],
                        )?;
                        app["drafts"]
                            .as_object_mut()
                            .ok_or(Unsupported)?
                            .insert(key, draft);
                    }
                    let summaries = app["tasks"].as_array_mut().ok_or(Unsupported)?;
                    summaries
                        .iter_mut()
                        .find(|r| r["id"] == s.task)
                        .ok_or(Stale)?["updatedAt"] = json!(now);
                    summaries.insert(0,json!({"id":id,"projectId":s.project,"title":title,"chatRelation":relation,"mode":"muse","createdAt":child_now,"updatedAt":child_now,
                "acceptedRevision":null,"runtimeBusy":false,"runtimeStatus":null,"runtimeComplete":false,"pinned":false,"archived":false,"archivedAt":null}));
                    summaries.sort_by(|a, b| b["updatedAt"].as_str().cmp(&a["updatedAt"].as_str()));
                    app["task"] = child;
                    app["error"] = Value::Null;
                    let raw = app.to_string();
                    if raw.len() > MEMBERS_LIMIT as usize
                        || db.execute(
                            "UPDATE app SET json=?1 WHERE id=1 AND json=?2",
                            params![raw, before.app],
                        )? != 1
                    {
                        return Err(Stale);
                    }
                    let post = snapshot(db, &s.project, &id)?;
                    Ok((post, id))
                },
                || {
                    verify()?;
                    Ok(s.roots.check_project_workspace(&s.workspace)?)
                },
            )
        },
    )?;
    let (file, _, seen, actual) =
        read_closed_db(&s.roots, deadline, |db| snapshot(db, &s.project, &id))
            .map_err(|_| Unknown)?;
    if file != s.file || seen != epoch || expected != actual {
        return Err(Unknown);
    }
    Ok(id)
}
