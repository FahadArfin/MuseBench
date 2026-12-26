mod retention {
    use super::*;
    include!("closed_exec_retention.rs");
}
pub(super) use retention::{append as append_run, prune as prune_runs};
pub(super) fn eligible(db: &Connection, task: &str) -> Result<()> {
    let ok:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM history_coverage WHERE task_id=?1 AND coverage IN ('retained-legacy','app-received')) AND
        NOT EXISTS(SELECT 1 FROM execution_receipts WHERE task_id=?1 AND (json_extract(json,'$.phase') IS NOT 'settled' OR json_extract(json,'$.result') IS 'unknown' OR json_extract(json,'$.delivery') IS 'submitted')) AND
        NOT EXISTS(SELECT 1 FROM run_changes WHERE task_id=?1 AND json_extract(json,'$.status')='pending') AND
        NOT EXISTS(SELECT 1 FROM json_each((SELECT json FROM tasks WHERE id=?1),'$.messages') m LEFT JOIN chat_history h ON h.task_id=?1 AND h.message_id=json_extract(m.value,'$.id')
         WHERE h.message_id IS NULL OR h.role IS NOT json_extract(m.value,'$.role') OR json_extract(h.metadata,'$.id') IS NOT h.message_id OR
        (CASE WHEN json_extract(m.value,'$.contextTruncated') THEN substr(h.text,1,length(json_extract(m.value,'$.text'))) ELSE h.text END) IS NOT json_extract(m.value,'$.text'))
        ",[task],|r|r.get(0))?;
    if !ok {
        return Err(Unsupported);
    }
    retention::capacity(db, task)?;
    Ok(())
}
pub(super) fn now(db: &Connection) -> Result<String> {
    Ok(
        db.query_row("SELECT strftime('%Y-%m-%dT%H:%M:%fZ','now')", [], |r| {
            r.get(0)
        })?,
    )
}
fn clip(text: &str, limit: usize) -> Result<String> {
    let mut units = 0;
    for (index, c) in text.char_indices() {
        if units == limit {
            return Ok(text[..index].into());
        }
        if c.len_utf16() > limit - units {
            // Keep a valid UTF-8 prefix when a supplementary character
            // straddles the UTF-16 display limit. Rejecting here would
            // prevent the saved turn from settling.
            return Ok(text[..index].into());
        }
        units += c.len_utf16();
    }
    Ok(text.into())
}
#[cfg(test)]
#[test]
fn clip_keeps_valid_prefix_when_supplementary_character_crosses_limit() {
    let text = format!("{}🧭tail", "a".repeat(15_999));
    let clipped = clip(&text, 16_000).unwrap();
    assert_eq!(clipped, "a".repeat(15_999));
    assert_eq!(clip("a🧭b", 3).unwrap(), "a🧭");
    assert_eq!(clip("🧭", 1).unwrap(), "");
    assert_eq!(clip("🧭", 0).unwrap(), "");
}

fn list_mut<'a>(row: &'a mut Value, key: &str) -> Result<&'a mut Vec<Value>> {
    if row.get(key).is_none() {
        row[key] = json!([]);
    }
    row[key].as_array_mut().ok_or(Unsupported)
}
pub(super) fn message(db: &Connection, task: &str, m: &Value, full: &str) -> Result<()> {
    index_message(db, task, m, full, true)
}
pub(super) fn index_message(db: &Connection, task: &str, m: &Value, full: &str, count_user: bool) -> Result<()> {
    let id = m["id"].as_str().ok_or(Unsupported)?;
    let role = m["role"].as_str().ok_or(Unsupported)?;
    let mut meta = json!({"id":id,"role":role,"at":m["at"],"captureTruncated":false});
    for field in ["turnId", "images", "annotations", "outcome"] {
        if let Some(v) = m.get(field) {
            meta[field] = v.clone();
        }
    }
    db.execute(
        "INSERT INTO chat_history(task_id,message_id,role,text,metadata) VALUES(?1,?2,?3,?4,?5)",
        params![task, id, role, full, meta.to_string()],
    )?;
    for image in m["images"].as_array().into_iter().flatten(){
        for reference in std::iter::once(image).chain(image["annotation"].get("source")){
            let image_id=reference["id"].as_str().ok_or(Unsupported)?;
            db.execute("INSERT OR IGNORE INTO history_images(task_id,message_id,image_id) VALUES(?1,?2,?3)",params![task,id,image_id])?;
        }
    }
    let mut statement =
        db.prepare("INSERT INTO history_terms(task_id,term,message_id) VALUES(?1,?2,?3)")?;
    for term in musebench_core::history_find::history_terms(full) {
        statement.execute(params![task, term, id])?;
    }
    if count_user && role == "user" {
        db.execute(
            "INSERT OR IGNORE INTO analytics_events VALUES(?1,?2,'messages',?3,'')",
            params![task, id, m["at"].as_str().ok_or(Unsupported)?],
        )?;
    }
    Ok(())
}
pub(super) fn push_message(task: &mut Value, m: Value) -> Result<()> {
    let list = list_mut(task, "messages")?;
    list.push(m);
    if list.len() > 150 {
        list.remove(0);
    }
    Ok(())
}
pub(super) fn save(db: &Connection, raw: &Rows, t: &mut Value) -> Result<()> {
    let id = t["id"].as_str().ok_or(Unsupported)?.to_owned();
    let previous = t["updatedAt"].as_str().ok_or(Unsupported)?;
    let modified:String=db.query_row("SELECT max(strftime('%Y-%m-%dT%H:%M:%fZ','now'),strftime('%Y-%m-%dT%H:%M:%fZ',?1,'+0.001 seconds'))",[previous],|r|r.get(0))?;
    t["updatedAt"] = json!(modified);
    let text = t.to_string();
    if text.len() > MEMBERS_LIMIT as usize
        || db.execute(
            "UPDATE tasks SET json=?1 WHERE id=?2 AND json=?3",
            params![text, id, raw.task],
        )? != 1
    {
        return Err(Stale);
    }
    if raw.background {
        super::scheduled::scheduled_save(db, raw, t, &id, &modified)?;
    } else {
    let app:String=db.query_row("SELECT json_set(?1,'$.task',json(?2),'$.error',NULL,
       '$.drafts',json((SELECT json_group_object(draft_key,json(json)) FROM code_drafts)),
       '$.tasks',json((SELECT json_group_array(json(s)) FROM (
         SELECT CASE WHEN t.id=?3 THEN json_set(s.value,'$.updatedAt',?4,'$.runtimeComplete',json(CASE WHEN json_extract(?2,'$.runtimeComplete') THEN 'true' ELSE 'false' END),'$.acceptedRevision',json_extract(?2,'$.acceptedRevision')) ELSE s.value END s
         FROM json_each(?1,'$.tasks') s JOIN tasks t ON t.id=json_extract(s.value,'$.id')
         ORDER BY json_extract(t.json,'$.updatedAt') DESC,t.rowid DESC))))",params![raw.app,text,id,modified],|r|r.get(0))?;
    if app.len() > MEMBERS_LIMIT as usize
        || db.execute(
            "UPDATE app SET json=?1 WHERE id=1 AND json=?2",
            params![app, raw.app],
        )? != 1
    {
        return Err(Stale);
    }
    }
    db.execute("INSERT INTO analytics_chats VALUES(?1,?2) ON CONFLICT(task_id) DO UPDATE SET title=excluded.title WHERE title!=excluded.title",params![id,clip(t["title"].as_str().unwrap_or("Untitled chat"),200)?])?;
    Ok(())
}
pub(super) fn begin(
    db: &Connection,
    raw: &Rows,
    input: &SavedExecInput,
    prepared: &context::PreparedContext,
    binary: &str,
    version: Option<&str>,
) -> Result<(String, String, Vec<Value>)> {
    let task = &input.task_id;
    eligible(db, task)?;
    let mut t = parse(&raw.task)?;
    if let Some(queued)=&input.queued { queued.sending(&mut t)?; }
    let id = journal::uuid(db)?;
    let assistant = format!("runtime:{}", journal::uuid(db)?);
    let at = now(db)?;
    let m = json!({"id":id,"role":"user","text":input.draft_text,"files":input.files,"images":[],"annotations":[],"sources":prepared.attachments,"at":at});
    message(db, task, &m, &input.draft_text)?;
    push_message(&mut t, m)?;
    let run = json!({"id":id,"promptId":id,"prompt":clip(&input.draft_text,1000)?,"runId":null,"ownedRunIds":[],"status":"queued","startedAt":at,"reason":"","activities":[],"visuals":[],"visualsTruncated":false,"truncated":false});
    let evicted = retention::append(db, &mut t, run)?;
    if let Some(obj) = t.as_object_mut() {
        obj.remove("queueError");
    }
    t["skillReceipts"] = json!([]);
    t["nativeUsage"] = Value::Null;
    t["runtimeComplete"] = json!(false);
    t["acceptedRevision"] = Value::Null;
    t["contextSummary"] = prepared.summary.clone();
    let mut record = json!({"id":id,"taskId":task,"nativeRecovery":{"version":1,"owner":"musebench-gpui-restricted-exec","projectId":input.project_id,"taskId":input.task_id,"promptId":id,"root":input.workspace_root,"promptHash":prepared.summary["receipt"]["promptHash"],"revision":prepared.revision},"promptHash":prepared.summary["receipt"]["promptHash"],"revision":prepared.revision,"nativeSessionId":null,
        "binary":binary,"hostVersion":version,"processId":null,"runId":null,"phase":"intent","result":"unknown","acceptance":"unknown","delivery":"not-requested","createdAt":at,"updatedAt":at});
    if let Some(goal)=&input.goal {record["nativeGoalDriverId"]=json!(goal.id);}
    if input.chat_only {
        record["nativeChatOnly"] = json!({
            "permissionProfile": ":read-only", "preset": "empty", "tools": [],
            "shell": false, "writes": false, "sandbox": "setup_required",
        });
    }
    if let Some(queued)=&input.queued { record["nativeQueuedPlan"]=serde_json::to_value(queued).map_err(|_|Unsupported)?; }
    db.execute(
        "INSERT INTO execution_receipts VALUES(?1,?2,?3)",
        params![id, task, record.to_string()],
    )?;
    let baseline = context::baseline(&prepared.files)?;
    let capture = json!({"taskId":task,"runId":id,"root":input.workspace_root,"status":"pending","createdAt":at,"baseline":baseline});
    db.execute(
        "INSERT INTO run_changes VALUES(?1,?2,?3)",
        params![task, id, capture.to_string()],
    )?;
    retention::prune(db, task)?;
    save(db, raw, &mut t)?;
    Ok((id, assistant, evicted))
}
fn receipt(db: &Connection, id: &str, task: &str) -> Result<Value> {
    let v: Option<String> = db
        .query_row(
            "SELECT json FROM execution_receipts WHERE id=?1 AND task_id=?2",
            params![id, task],
            |r| r.get(0),
        )
        .optional()?;
    let value = parse(v.as_deref().ok_or(Stale)?)?;
    if value["id"] != id || value["taskId"] != task || value["phase"] == "settled" {
        return Err(Stale);
    }
    Ok(value)
}
fn update_receipt(db: &Connection, id: &str, record: &mut Value) -> Result<()> {
    record["updatedAt"] = json!(now(db)?);
    if db.execute(
        "UPDATE execution_receipts SET json=?1 WHERE id=?2",
        params![record.to_string(), id],
    )? != 1
    {
        return Err(Stale);
    }
    Ok(())
}
pub(super) fn dispatch(db: &Connection, task: &str, id: &str) -> Result<()> {
    let mut r = receipt(db, id, task)?;
    if r["phase"] != "intent" {
        return Err(Stale);
    }
    r["phase"] = json!("dispatched");
    update_receipt(db, id, &mut r)
}
pub(super) fn correlated(before: &Value, after: &Value) -> bool {
    ["runId", "commandId", "nativeSessionId"]
        .iter()
        .all(|k| before[k] == after[k])
        && (before["inputAccepted"] != true || after["inputAccepted"] == true)
}
fn active_run<'a>(t: &'a mut Value, id: &str) -> Result<&'a mut Value> {
    list_mut(t, "runs")?
        .iter_mut()
        .find(|v| v["id"] == id && v["promptId"] == id)
        .ok_or(Stale)
}
pub(super) fn observe(db: &Connection, raw: &Rows, id: &str, seen: &Value) -> Result<()> {
    let mut t = parse(&raw.task)?;
    let task = t["id"].as_str().ok_or(Unsupported)?.to_owned();
    let mut r = receipt(db, id, &task)?;
    if !matches!(r["phase"].as_str(), Some("dispatched" | "running"))
        || !r["runId"].is_null() && r["runId"] != seen["runId"]
    {
        return Err(Stale);
    }
    r["phase"] = json!("running");
    r["runId"] = seen["runId"].clone();
    r["nativeSessionId"] = seen["nativeSessionId"].clone();
    r["acceptance"] = json!(if seen["inputAccepted"] == true {
        "accepted"
    } else {
        "unknown"
    });
    if seen["inputAccepted"]==true { QueuedPlan::apply(&mut t,&r,"accepted")?; }
    let run = active_run(&mut t, id)?;
    run["runId"] = seen["runId"].clone();
    run["ownedRunIds"] = json!([seen["runId"]]);
    run["status"] = json!("working");
    update_receipt(db, id, &mut r)?;
    save(db, raw, &mut t)
}
pub(super) fn activity(db: &Connection, task: &str, id: &str, kind: &str, at: &str) -> Result<()> {
    let key = format!(
        "{:x}",
        Sha256::digest(json!([task, "run", id, kind, ""]).to_string().as_bytes())
    );
    db.execute(
        "INSERT OR IGNORE INTO activity_inbox VALUES(?1,?2,'run',?3,?4,?5,NULL)",
        params![key, task, id, kind, at],
    )?;
    Ok(())
}
pub(super) fn finish(
    db: &Connection,
    raw: &Rows,
    id: &str,
    assistant: &str,
    status: &SavedExecResult,
    seen: Option<&Value>,
    completed: Option<&Value>,
    body: &str,
    change: Option<&Value>,
) -> Result<()> {
    let mut t = parse(&raw.task)?;
    let task = t["id"].as_str().ok_or(Unsupported)?.to_owned();
    let mut r = receipt(db, id, &task)?;
    let at = now(db)?;
    if let Some(seen) = seen {
        if !r["runId"].is_null() && r["runId"] != seen["runId"] {
            return Err(Stale);
        }
        r["runId"] = seen["runId"].clone();
        r["nativeSessionId"] = seen["nativeSessionId"].clone();
    }
    let reason = completed
        .and_then(|v| v["reason"].as_str())
        .map(|v| clip(v, 1000))
        .transpose()?;
    r["phase"] = json!("settled");
    r["result"] = json!(status.result);
    r["acceptance"] = json!(status.acceptance);
    r["cleanup"] = json!(if status.cleanup_confirmed {
        "confirmed"
    } else {
        "unknown"
    });
    r["reason"] = json!(reason);
    update_receipt(db, id, &mut r)?;
    let queued=QueuedPlan::apply(&mut t,&r,&status.acceptance)?;
    let rejected = status.result == "rejected";
    if rejected {
        list_mut(&mut t, "runs")?.retain(|v| v["id"] != id);
        list_mut(&mut t, "messages")?.retain(|v| v["id"] != id);
        db.execute(
            "DELETE FROM chat_history WHERE task_id=?1 AND message_id=?2",
            params![task, id],
        )?;
    } else {
        let state = match status.result.as_str() {
            "completed" => "completed",
            "cancelled" => "cancelled",
            "failed" => "failed",
            _ => "interrupted",
        };
        let run = active_run(&mut t, id)?;
        run["status"] = json!(state);
        run["endedAt"] = json!(at);
        run["reason"] = json!(reason.as_deref().unwrap_or(""));
        if !r["runId"].is_null() {
            run["runId"] = r["runId"].clone();
            run["ownedRunIds"] = json!([r["runId"]]);
        }
        if let Some(done) = completed {
            let activity = &done["activity"];
            let items = activity["items"].as_array().ok_or(Unsupported)?;
            run["activities"] = json!(items);
            run["truncated"] = json!(activity["truncated"] == true);
            index_run_activities(db,&task,id,run["startedAt"].as_str().ok_or(Unsupported)?,items.iter())?;
            t["nativeUsage"] = done["usage"].clone();
        }
        if let Some(user) = list_mut(&mut t, "messages")?
            .iter_mut()
            .find(|v| v["id"] == id)
        {
            user["outcome"] = json!(state);
        }
        db.execute("UPDATE chat_history SET metadata=json_set(metadata,'$.outcome',?3) WHERE task_id=?1 AND message_id=?2",params![task,id,state])?;
        if !body.is_empty() && seen.is_some() {
            let m = json!({"id":assistant,"role":"assistant","text":clip(body,16000)?,"at":at,"turnId":id,"outcome":state,"contextTruncated":body.encode_utf16().count()>16000});
            message(db, &task, &m, body)?;
            push_message(&mut t, m)?;
        }
        let kind = match state {
            "completed" => "run_completed",
            "cancelled" => "run_stopped",
            _ => "run_attention",
        };
        activity(db, &task, id, kind, &at)?;
    }
    t["runtimeComplete"] = json!(status.result == "completed");
    if r["nativeQueuedPlan"]["resumed"]==true {
        let remaining=t["promptQueue"].as_array().is_some_and(|v|!v.is_empty());
        // Each subsequent dispatch requires the live reviewed sequence and this exact committed result.
        t["queuePaused"]=json!(remaining || status.result!="completed");t["queueHold"]=json!(remaining);
    }
    if status.result != "completed" && !queued {
        t["queuePaused"] = json!(true);
        t["queueHold"] = json!(t["promptQueue"].as_array().is_some_and(|v| !v.is_empty()));
    }
    if !queued && r["nativeMobileText"] != true && r["nativeWorkRequest"].is_null() && r["nativeGoalDriverId"].is_null() && (!raw.background || r["nativeConcurrentDraft"]==true) && status.acceptance == "accepted" {
        let key = format!("{}:{}", t["projectId"].as_str().ok_or(Unsupported)?, task);
        if db.execute(
            "DELETE FROM code_drafts WHERE draft_key=?1 AND json=?2",
            params![key, raw.draft.as_deref().ok_or(Stale)?],
        )? != 1
        {
            return Err(Stale);
        }
    }
    let mut capture = if let Some(change) = change {
        let mut v = change.clone();
        v["root"] = json!(parse(&raw.project)?["root"]);
        v["capturedAt"] = json!(at);
        v["status"] = json!("complete");
        v
    } else {
        json!({"status":"unavailable","reason":"The original after-snapshot could not be confirmed."})
    };
    capture["taskId"] = json!(task);
    capture["runId"] = json!(id);
    capture["createdAt"] = r["createdAt"].clone();
    if db.execute("UPDATE run_changes SET json=?1 WHERE task_id=?2 AND run_id=?3 AND json_extract(json,'$.status')='pending'",params![capture.to_string(),task,id])?!=1{return Err(Stale);}
    save(db, raw, &mut t)
}

// Both local execution paths project the original analytics identity for a run activity.
pub(in super::super) fn index_run_activities<'a>(db:&Connection,task:&str,id:&str,start:&str,items:impl Iterator<Item=&'a Value>)->Result<()>{
    for item in items {
        let Some(kind) = item["kind"]
            .as_str()
            .filter(|k| matches!(*k, "tool" | "agent"))
        else {
            continue;
        };
        let item_id = item["id"].as_str().ok_or(Unsupported)?;
        let label = if kind == "agent" {
            "Sub-agent / workflow"
        } else {
            item["tool"]
                .as_str()
                .filter(|s| {
                    !s.is_empty()
                        && s.len() <= 160
                        && s.bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"_:./-".contains(&b))
                })
                .unwrap_or("Unspecified tool")
        };
        db.execute(
            "INSERT OR IGNORE INTO analytics_events VALUES(?1,?2,?3,?4,?5)",
            params![
                task,
                format!("{id}:{item_id}"),
                if kind == "tool" { "tools" } else { "agents" },
                start,
                label
            ],
        )?;
    }
    Ok(())
}
