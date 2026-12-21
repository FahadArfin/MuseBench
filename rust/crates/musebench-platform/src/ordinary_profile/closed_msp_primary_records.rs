use super::*;

include!("closed_msp_primary_items.rs");
include!("closed_msp_primary_recovery.rs");
const OWNER: &str = "musebench-gpui-primary-msp";

fn clipped(value: &str, max: usize) -> &str {
    let mut units = 0;
    for (i, c) in value.char_indices() {
        units += c.len_utf16();
        if units > max {
            return &value[..i];
        }
    }
    value
}

struct Orphan {
    id: String,
    receipt_raw: String,
    receipt: Value,
    capture_raw: String,
    capture: Value,
}

// A persisted local dispatch has no foreign turn ID. Only its original draft,
// task, queued run, full history and before-snapshot can establish ownership.
fn orphan(db: &Connection, task: &Value, prior: Option<&Link>) -> Result<Option<Orphan>> {
    let id = task["id"].as_str().ok_or(Unsupported)?;
    let project = task["projectId"].as_str().ok_or(Unsupported)?;
    let mut matches=db.prepare("SELECT id,CASE WHEN length(CAST(json AS BLOB))<=65536 THEN json END FROM execution_receipts WHERE task_id=?1 AND json_extract(json,'$.nativeRecovery.owner')=?2 AND json_extract(json,'$.phase')='dispatched' LIMIT 2")?;
    let mut rows = matches.query(params![id, OWNER])?;
    let Some(first) = rows.next()? else {
        return Ok(None);
    };
    let prompt: String = first.get(0)?;
    let receipt_raw = first.get::<_, Option<String>>(1)?.ok_or(Unsupported)?;
    if rows.next()?.is_some() {
        return Err(Unsupported);
    }
    let link = prior.ok_or(Stale)?;
    let root = scope(task, project, id, &link.id)?;
    if root != link.root || !valid_id(&prompt) {
        return Err(Stale);
    }
    let r: Value = serde_json::from_str(&receipt_raw).map_err(|_| Unsupported)?;
    let marker = &r["nativeRecovery"];
    if r["id"] != prompt
        || r["taskId"] != id
        || r["nativeSessionId"] != link.id
        || r["result"] != "unknown"
        || r["acceptance"] != "unknown"
        || r["delivery"] != "not-requested"
        || !r["runId"].is_null()
        || marker["version"] != 1
        || marker["projectId"] != project
        || marker["taskId"] != id
        || marker["sessionId"] != link.id
        || marker["promptId"] != prompt
        || marker["commandId"]
            .as_str()
            .is_none_or(|s| !uuid_v7(s) || s == prompt)
        || task["contextSummary"]["receipt"]["promptHash"] != r["promptHash"]
        || task["contextSummary"]["receipt"]["revision"] != r["revision"]
    {
        return Err(Stale);
    }
    let mut owned = task["runs"]
        .as_array()
        .ok_or(Stale)?
        .iter()
        .filter(|v| v["id"] == prompt || v["promptId"] == prompt);
    let run = owned.next().ok_or(Stale)?;
    if owned.next().is_some()
        || run["id"] != prompt
        || run["promptId"] != prompt
        || run["status"] != "queued"
        || !run["runId"].is_null()
        || run["startedAt"] != r["createdAt"]
    {
        return Err(Stale);
    }
    let mut candidates = task["messages"]
        .as_array()
        .ok_or(Stale)?
        .iter()
        .filter(|m| m["id"] == prompt || m["turnId"] == prompt);
    let user = candidates.next().ok_or(Stale)?;
    if candidates.next().is_some()
        || user["id"] != prompt
        || user["role"] != "user"
        || user["at"] != r["createdAt"]
    {
        return Err(Stale);
    }
    let d: Value = if marker["mobileText"] == true {
        if marker.get("queue").is_some() || marker.get("composerText").is_some() {
            return Err(Stale);
        }
        mobile_payload(user["text"].as_str().ok_or(Stale)?)?
    } else if marker.get("mobileText").is_some() {
        return Err(Stale);
    } else if marker["queue"].is_null() {
        let key = format!("{project}:{id}");
        let draft:Option<(String,String)>=db.query_row(
            "SELECT d.json,j.value FROM code_drafts d JOIN app a ON a.id=1 JOIN json_each(a.json,'$.drafts') j ON j.key=d.draft_key WHERE d.draft_key=?1 AND length(CAST(d.json AS BLOB))<=1048576 AND length(CAST(j.value AS BLOB))<=1048576",
            [key],|row|Ok((row.get(0)?,row.get(1)?))).optional()?;
        let (raw, mirror) = draft.ok_or(Stale)?;
        let d: Value = serde_json::from_str(&raw).map_err(|_| Unsupported)?;
        let mirror: Value = serde_json::from_str(&mirror).map_err(|_| Unsupported)?;
        if d != mirror { return Err(Stale); }
        d
    } else {
        let claim: queue_claim::QueueClaim = serde_json::from_value(marker["queue"].clone()).map_err(|_| Unsupported)?;
        let head = claim.verify_sending(task)?;
        let files = super::super::draft_files::references(head)?;
        let media = PromptMedia::read(head)?;
        json!({"text":head["text"],"mode":"chat","files":files,"images":media.images,"annotations":media.annotations})
    };
    let files = d.get("files").cloned().unwrap_or_else(|| json!([]));
    let media=PromptMedia::read(&d)?;
    if media.images!=user["images"] || media.annotations!=user["annotations"] {return Err(Stale);}
    let raw_text = d["text"].as_str().ok_or(Stale)?;
    let user_text = if marker["composerText"] == true && marker["queue"].is_null() {
        submission_text(&d, raw_text).ok_or(Stale)?
    } else if marker.get("composerText").is_none() {
        raw_text
    } else {
        return Err(Stale);
    };
    if marker["draftHash"] != digest(&d.to_string())
        || user_text != user["text"]
        || files != user["files"]
    {
        return Err(Stale);
    }
    let indexed: Option<String> = db.query_row(
        "SELECT metadata FROM chat_history WHERE task_id=?1 AND message_id=?2 AND role='user' AND text=?3 AND length(CAST(metadata AS BLOB))<=1048576 AND json_extract(metadata,'$.id')=message_id AND json_extract(metadata,'$.at')=?4 AND json_extract(metadata,'$.captureTruncated')=0",
        params![id,prompt,user_text,r["createdAt"].as_str().ok_or(Stale)?],
        |row| row.get(0),
    ).optional()?;
    let indexed: Value=serde_json::from_str(&indexed.ok_or(Stale)?).map_err(|_|Unsupported)?;
    if indexed["images"]!=media.images || indexed["annotations"]!=media.annotations {return Err(Stale);}
    let expected:BTreeSet<&str>=media.images.as_array().ok_or(Stale)?.iter().flat_map(|image|
        std::iter::once(image).chain(image["annotation"].get("source"))
    ).map(|r|r["id"].as_str().ok_or(Stale)).collect::<Result<_>>()?;
    let mut images=db.prepare("SELECT image_id FROM history_images WHERE task_id=?1 AND message_id=?2 LIMIT 9")?;
    let actual=images.query_map(params![id,prompt],|r|r.get::<_,String>(0))?.collect::<rusqlite::Result<BTreeSet<_>>>()?;
    if actual.len()!=expected.len() || actual.iter().any(|image|!expected.contains(image.as_str())) {return Err(Stale);}
    let capture_raw:Option<String>=db.query_row("SELECT CASE WHEN length(CAST(json AS BLOB))<=16777216 THEN json END FROM run_changes WHERE task_id=?1 AND run_id=?2",params![id,prompt],|row|row.get(0)).optional()?.flatten();
    let capture_raw = capture_raw.ok_or(Stale)?;
    let c: Value = serde_json::from_str(&capture_raw).map_err(|_| Unsupported)?;
    if c["taskId"] != id
        || c["runId"] != prompt
        || c["root"] != root
        || c["createdAt"] != r["createdAt"]
        || c["status"] != "pending"
        || !c["baseline"].is_object()
        || marker["baselineHash"] != digest(&c["baseline"].to_string())
    {
        return Err(Stale);
    }
    Ok(Some(Orphan {
        id: prompt,
        receipt_raw,
        receipt: r,
        capture_raw,
        capture: c,
    }))
}

pub(in super::super) fn dispatched(
    db: &Connection,
    task: &Value,
    prior: Option<&Link>,
) -> Result<Option<String>> {
    Ok(orphan(db, task, prior)?.map(|row| row.id))
}

pub(in super::super) fn verified_queue_dispatch(db: &Connection, task: &Value) -> bool {
    let link = match serde_json::from_value::<Link>(task["nativeSession"].clone()) { Ok(v) => v, Err(_) => return false };
    orphan(db, task, Some(&link)).ok().flatten().is_some_and(|saved| !saved.receipt["nativeRecovery"]["queue"].is_null())
}

pub(in super::super) fn interrupt_orphan(
    db: &Connection,
    task: &mut Value,
    prior: Option<&Link>,
) -> Result<()> {
    let Some(saved) = orphan(db, task, prior)? else {
        return Ok(());
    };
    interrupt(db,task,saved,"The app reopened before the retained Muse session confirmed receipt of the turn.")
}
fn interrupt(db:&Connection,task:&mut Value,mut saved:Orphan,reason:&str)->Result<()> {
    if saved.receipt["acceptance"] == "unknown" && !saved.receipt["nativeRecovery"]["queue"].is_null() {
        let claim: queue_claim::QueueClaim = serde_json::from_value(saved.receipt["nativeRecovery"]["queue"].clone()).map_err(|_| Unsupported)?;
        claim.settle(task, "unknown")?;
    }
    let id = task["id"].as_str().ok_or(Stale)?.to_owned();
    let at = now(db)?;
    saved.receipt["phase"] = json!("settled");
    saved.receipt["result"] = json!("unknown");
    saved.receipt["cleanup"] = json!("unknown");
    saved.receipt["reason"] = json!(reason);
    saved.receipt["updatedAt"] = json!(at);
    if db.execute(
        "UPDATE execution_receipts SET json=?1 WHERE task_id=?2 AND id=?3 AND json=?4",
        params![saved.receipt.to_string(), id, saved.id, saved.receipt_raw],
    )? != 1
    {
        return Err(Stale);
    }
    let capture = json!({"taskId":id,"runId":saved.id,"root":saved.capture["root"],"createdAt":saved.capture["createdAt"],"status":"unavailable","reason":reason});
    if db.execute(
        "UPDATE run_changes SET json=?1 WHERE task_id=?2 AND run_id=?3 AND json=?4",
        params![capture.to_string(), id, saved.id, saved.capture_raw],
    )? != 1
    {
        return Err(Stale);
    }
    if db.execute("UPDATE chat_history SET metadata=json_set(metadata,'$.outcome','interrupted') WHERE task_id=?1 AND message_id=?2 AND role='user'",params![id,saved.id])?!=1{return Err(Stale);}
    let run = list(task, "runs")?
        .iter_mut()
        .find(|r| r["id"] == saved.id)
        .ok_or(Stale)?;
    run["status"] = json!("interrupted");
    run["endedAt"] = json!(at);
    run["reason"] = json!(reason);
    let messages=list(task,"messages")?;
    if let Some(user)=messages.iter_mut().find(|m|m["id"]==saved.id && m["role"]=="user"){
        user["outcome"]=json!("interrupted");
    } else if messages.len()!=150{return Err(Stale);}
    save_items(db,task,&id,&saved.id,&[],Some("interrupted"),&at)?;
    task["runtimeComplete"] = json!(false);
    task["nativeSession"]["status"] = json!("needs-recovery");
    task["queuePaused"] = json!(true);
    task["queueHold"] = json!(task["promptQueue"]
        .as_array()
        .is_some_and(|q| !q.is_empty()));
    let key = format!(
        "{:x}",
        Sha256::digest(
            json!([id, "run", saved.id, "run_attention", ""])
                .to_string()
                .as_bytes()
        )
    );
    db.execute(
        "INSERT OR IGNORE INTO activity_inbox VALUES(?1,?2,'run',?3,'run_attention',?4,NULL)",
        params![key, id, saved.id, at],
    )?;
    Ok(())
}
fn list<'a>(task: &'a mut Value, key: &str) -> Result<&'a mut Vec<Value>> {
    if task.get(key).is_none() {
        task[key] = json!([]);
    }
    task[key].as_array_mut().ok_or(Unsupported)
}
pub(in super::super) fn update_summary(app: &mut Value, task: &Value) -> Result<()> {
    let rows = app["tasks"].as_array_mut().ok_or(Unsupported)?;
    let mut matched = rows
        .iter_mut()
        .filter(|summary| summary["id"] == task["id"]);
    let summary = matched.next().ok_or(Stale)?;
    if matched.next().is_some() || summary["projectId"] != task["projectId"] {
        return Err(Stale);
    }
    summary["acceptedRevision"] = task["acceptedRevision"].clone();
    summary["runtimeComplete"] = json!(task["runtimeComplete"] == true);
    Ok(())
}
fn scope<'a>(task: &'a Value, project: &str, id: &str, session: &str) -> Result<&'a str> {
    let link = &task["nativeSession"];
    if task["id"] != id
        || task["projectId"] != project
        || link["id"] != session
        || link["transport"] != "msp"
    {
        return Err(Stale);
    }
    link["root"].as_str().ok_or(Unsupported)
}

pub(super) fn begin(
    db: &Connection,
    task: &mut Value,
    app: &mut Value,
    prompt: &str,
    command: &str,
    review: &PrimaryTurnReview,
    version: &'static str,
) -> Result<Vec<Value>> {
    let d = &review.draft;
    let root = scope(task, &d.project, &d.task, &d.session)?.to_owned();
    if app["task"]["id"] != d.task
        || app["activeProject"]["id"] != d.project
        || task["nativeSession"]["status"] != "ready"
        || prompt == command
        || !uuid_v7(command)
    {
        return Err(Stale);
    }
    if review.mobile {
        if d.raw.is_some() || d.value != mobile_payload(d.text())? || review.recent.is_some() {
            return Err(Stale);
        }
    } else {
        let (raw, value) = saved_draft(db, app, &d.project, &d.task)?;
        if raw.is_none() || raw != d.raw || value != d.value {
            return Err(Stale);
        }
        if app.get("drafts").is_none() {
            app["drafts"] = json!({});
        }
        app["drafts"]
            .as_object_mut()
            .ok_or(Unsupported)?
            .insert(format!("{}:{}", d.project, d.task), d.value.clone());
    }
    exec_turn::primary_records_eligible(db, &d.task)?;
    let at = now(db)?;
    let text = review.text();
    let attachments = d.value.get("files").cloned().unwrap_or_else(|| json!([]));
    let message = json!({"id":prompt,"role":"user","text":text,"files":attachments,"images":review.media.images,"annotations":review.media.annotations,"sources":review.prepared.attachments,"at":at});
    exec_turn::append_steering_user(db, task, message, text)?;
    let evicted = exec_turn::primary_append_run(db, task, json!({"id":prompt,"promptId":prompt,"prompt":clipped(text,1000),"runId":null,"ownedRunIds":[],"status":"queued","startedAt":at,"reason":"","activities":[],"visuals":[],"visualsTruncated":false,"truncated":false}))?;
    task["contextSummary"] = review.prepared.summary.clone();
    task["runtimeComplete"] = json!(false);
    task["acceptedRevision"] = Value::Null;
    update_summary(app, task)?;
    task["nativeUsage"] = Value::Null;
    task["skillReceipts"] = json!([]);
    task.as_object_mut()
        .ok_or(Unsupported)?
        .remove("queueError");
    let baseline = exec_turn::primary_baseline(&review.prepared.files)?;
    let mut marker = json!({"draftHash":digest(&d.value.to_string()),"baselineHash":digest(&baseline.to_string()),"version":1,"owner":OWNER,"projectId":d.project,"taskId":d.task,"sessionId":d.session,"promptId":prompt,"commandId":command});
    if review.mobile { marker["mobileText"] = json!(true); }
    if text != d.text() { marker["composerText"] = json!(true); }
    let receipt = json!({"id":prompt,"taskId":d.task,"nativeRecovery":marker,"promptHash":review.prepared.summary["receipt"]["promptHash"],
        "revision":review.prepared.revision,"nativeSessionId":d.session,"binary":null,"hostVersion":version,"processId":null,"runId":null,
        "phase":"dispatched","result":"unknown","acceptance":"unknown","delivery":"not-requested","createdAt":at,"updatedAt":at});
    db.execute(
        "INSERT INTO execution_receipts(id,task_id,json) VALUES(?1,?2,?3)",
        params![prompt, d.task, receipt.to_string()],
    )?;
    let capture = json!({"taskId":d.task,"runId":prompt,"root":root,"status":"pending","createdAt":at,"baseline":baseline});
    db.execute(
        "INSERT INTO run_changes(task_id,run_id,json) VALUES(?1,?2,?3)",
        params![d.task, prompt, capture.to_string()],
    )?;
    exec_turn::primary_prune_runs(db, &d.task)?;
    Ok(evicted)
}

pub(super) fn begin_queue(
    db: &Connection, task: &mut Value, app: &mut Value, prompt: &str, command: &str,
    review: &super::queue_send::PrimaryQueueTurnReview,
    version: &'static str,
) -> Result<Vec<Value>> {
    let d = &review.draft;
    let root = scope(task, &d.project, &d.task, &d.session)?.to_owned();
    if app["task"]["id"] != d.task || app["activeProject"]["id"] != d.project
        || task["nativeSession"]["status"] != "ready" || prompt == command || !uuid_v7(command) { return Err(Stale); }
    exec_turn::primary_records_eligible(db, &d.task)?;
    review.claim.sending(task)?;
    let at = now(db)?;
    let text = review.text();
    let message = json!({"id":prompt,"role":"user","text":text,"files":d.value["files"],"images":review.media.images,"annotations":review.media.annotations,"sources":review.prepared.attachments,"at":at});
    exec_turn::append_steering_user(db, task, message, text)?;
    let evicted = exec_turn::primary_append_run(db, task, json!({"id":prompt,"promptId":prompt,"prompt":clipped(text,1000),"runId":null,"ownedRunIds":[],"status":"queued","startedAt":at,"reason":"","activities":[],"visuals":[],"visualsTruncated":false,"truncated":false}))?;
    task["contextSummary"] = review.prepared.summary.clone();
    task["runtimeComplete"] = json!(false);
    task["acceptedRevision"] = Value::Null;
    update_summary(app, task)?;
    task["nativeUsage"] = Value::Null;
    task["skillReceipts"] = json!([]);
    task.as_object_mut().ok_or(Unsupported)?.shift_remove("queueError");
    let baseline = exec_turn::primary_baseline(&review.prepared.files)?;
    let marker = json!({"draftHash":digest(&d.value.to_string()),"baselineHash":digest(&baseline.to_string()),"version":1,
        "owner":OWNER,"projectId":d.project,"taskId":d.task,"sessionId":d.session,"promptId":prompt,"commandId":command,"queue":review.claim});
    let receipt = json!({"id":prompt,"taskId":d.task,"nativeRecovery":marker,"promptHash":review.prepared.summary["receipt"]["promptHash"],
        "revision":review.prepared.revision,"nativeSessionId":d.session,"binary":null,"hostVersion":version,"processId":null,"runId":null,
        "phase":"dispatched","result":"unknown","acceptance":"unknown","delivery":"not-requested","createdAt":at,"updatedAt":at});
    db.execute("INSERT INTO execution_receipts(id,task_id,json) VALUES(?1,?2,?3)", params![prompt, d.task, receipt.to_string()])?;
    let capture = json!({"taskId":d.task,"runId":prompt,"root":root,"status":"pending","createdAt":at,"baseline":baseline});
    db.execute("INSERT INTO run_changes(task_id,run_id,json) VALUES(?1,?2,?3)", params![d.task, prompt, capture.to_string()])?;
    exec_turn::primary_prune_runs(db, &d.task)?;
    Ok(evicted)
}

fn receipt(db: &Connection, p: &PendingInteractiveTurn) -> Result<(String, Value)> {
    let raw:Option<String>=db.query_row("SELECT json FROM execution_receipts WHERE id=?1 AND task_id=?2 AND length(CAST(json AS BLOB))<=524288",params![p.prompt,p.task],|row|row.get(0)).optional()?;
    let raw = raw.ok_or(Stale)?;
    let row: Value = serde_json::from_str(&raw).map_err(|_| Unsupported)?;
    let baseline = exec_turn::primary_baseline(&p.files)?;
    let mut expected = json!({"draftHash":digest(&p.draft.to_string()),"baselineHash":digest(&baseline.to_string()),"version":1,"owner":OWNER,"projectId":p.project,"taskId":p.task,"sessionId":p.session,"promptId":p.prompt,"commandId":p.command});
    if p.mobile {
        if p.queue.is_some() || p.recent.is_some()
            || p.draft != mobile_payload(p.draft["text"].as_str().ok_or(Stale)?)?
        { return Err(Stale); }
        expected["mobileText"] = json!(true);
    } else if let Some(queue) = &p.queue {
        expected["queue"] = serde_json::to_value(queue).map_err(|_| Unsupported)?;
    } else {
        let raw_text = p.draft["text"].as_str().ok_or(Stale)?;
        if submission_text(&p.draft, raw_text).ok_or(Stale)? != raw_text {
            expected["composerText"] = json!(true);
        }
    }
    if row["nativeRecovery"] != expected
        || row["nativeSessionId"] != p.session
        || row["id"] != p.prompt
        || row["taskId"] != p.task
        || row["result"] != "unknown"
    {
        return Err(Stale);
    }
    Ok((raw, row))
}
fn replace_receipt(
    db: &Connection,
    p: &PendingInteractiveTurn,
    raw: &str,
    row: &mut Value,
    at: &str,
) -> Result<()> {
    row["updatedAt"] = json!(at);
    if db.execute(
        "UPDATE execution_receipts SET json=?1 WHERE id=?2 AND task_id=?3 AND json=?4",
        params![row.to_string(), p.prompt, p.task, raw],
    )? != 1
    {
        return Err(Stale);
    }
    Ok(())
}
fn active<'a>(task: &'a mut Value, p: &PendingInteractiveTurn) -> Result<&'a mut Value> {
    let runs = list(task, "runs")?;
    let mut matching = runs
        .iter_mut()
        .filter(|r| r["id"] == p.prompt && r["promptId"] == p.prompt);
    let run = matching.next().ok_or(Stale)?;
    if matching.next().is_some() {
        return Err(Stale);
    }
    Ok(run)
}
pub(super) fn accept(
    db: &Connection,
    task: &mut Value,
    app: &mut Value,
    p: &PendingInteractiveTurn,
    turn: &str,
) -> Result<()> {
    scope(task, &p.project, &p.task, &p.session)?;
    if !valid_session(turn) {
        return Err(Unsupported);
    }
    let (old, mut row) = receipt(db, p)?;
    if row["phase"] != "dispatched" || row["acceptance"] != "unknown" || !row["runId"].is_null() {
        return Err(Stale);
    }
    let other:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM execution_receipts WHERE id!=?1 AND task_id=?2 AND json_extract(json,'$.nativeSessionId')=?3 AND json_extract(json,'$.runId')=?4)",params![p.prompt,p.task,p.session,turn],|r|r.get(0))?;
    if other {
        return Err(Stale);
    }
    if let Some(queue) = &p.queue {
        queue.settle(task, "accepted")?;
    } else if !p.mobile {
        let (raw, draft) = saved_draft(db, app, &p.project, &p.task)?;
        let raw = raw.ok_or(Stale)?;
        if draft != p.draft { return Err(Stale); }
        let key = format!("{}:{}", p.project, p.task);
        if db.execute("DELETE FROM code_drafts WHERE draft_key=?1 AND json=?2", params![key, raw])? != 1 { return Err(Stale); }
        app["drafts"].as_object_mut().ok_or(Stale)?.remove(&key);
    }
    let run = active(task, p)?;
    if run["status"] != "queued" || !run["runId"].is_null() {
        return Err(Stale);
    }
    run["runId"] = json!(turn);
    run["ownedRunIds"] = json!([turn]);
    run["status"] = json!("working");
    task["nativeSession"]["status"] = json!("running");
    task["nativeSession"]["seeded"] = json!(true);
    row["phase"] = json!("running");
    row["runId"] = json!(turn);
    row["acceptance"] = json!("accepted");
    replace_receipt(db, p, &old, &mut row, &now(db)?)
}

pub(super) fn settle(
    db: &Connection,
    task: &mut Value,
    app: &mut Value,
    p: &PendingInteractiveTurn,
    turn: Option<&str>,
    status: &str,
    items: &[(String, String)],
    capture: Option<&Value>,
    observed_reason: Option<&str>,
    late_capture:bool,
) -> Result<()> {
    let root = scope(task, &p.project, &p.task, &p.session)?.to_owned();
    let (old, mut row) = receipt(db, p)?;
    let accepted = row["acceptance"] == "accepted";
    if accepted {
        let run = active(task, p)?;
        if row["phase"] != "running"
            || row["runId"].as_str().is_none_or(|id| !valid_session(id))
            || (turn.is_some() || status != "unknown") && row["runId"].as_str() != turn
            || run["status"] != "working"
            || run["runId"] != row["runId"]
            || run["ownedRunIds"]
                .as_array()
                .is_none_or(|ids| !ids.contains(&row["runId"]))
        {
            return Err(Stale);
        }
    } else if row["phase"] != "dispatched"
        || row["acceptance"] != "unknown"
        || !row["runId"].is_null()
        || turn.is_some()
        || active(task, p)?["status"] != "queued"
    {
        return Err(Stale);
    }
    let rejected = status == "not-sent";
    let unknown = status == "unknown";
    let finished = matches!(status, "completed" | "failed" | "cancelled");
    if !(finished && accepted || rejected && !accepted || unknown)
        || (!finished && capture.is_some()) || (!items.is_empty() && !accepted)
    {
        return Err(Stale);
    }
    if !accepted {
        if let Some(queue) = &p.queue { queue.settle(task, if rejected { "rejected" } else { "unknown" })?; }
    }
    let at = now(db)?;
    let shown = if unknown { "interrupted" } else { status };
    let mark = if rejected { "rejected" } else { status };
    row["phase"] = json!("settled");
    row["result"] = json!(mark);
    if rejected {
        row["acceptance"] = json!("rejected");
    }
    row["cleanup"] = json!(if unknown { "unknown" } else { "confirmed" });
    row["reason"] = if let Some(reason)=observed_reason.filter(|_|matches!(status,"failed"|"cancelled"|"unknown")) {
        json!(clipped(reason,1000))
    } else if unknown {
        json!("The retained Muse session could not confirm the turn outcome.")
    } else {
        Value::Null
    };
    replace_receipt(db, p, &old, &mut row, &at)?;
    let raw:Option<String>=db.query_row("SELECT CASE WHEN length(CAST(json AS BLOB))<=16777216 THEN json END FROM run_changes WHERE task_id=?1 AND run_id=?2",params![p.task,p.prompt],|r|r.get(0))?;
    let raw = raw.ok_or(Unsupported)?;
    let prior: Value = serde_json::from_str(&raw).map_err(|_| Unsupported)?;
    if late_capture {
        if !super::super::late_reports::invalidated(&prior,&p.task,&p.prompt) || capture.is_some() {
            return Err(Stale);
        }
    } else {
    if prior["status"] != "pending"
        || prior["taskId"] != p.task
        || prior["runId"] != p.prompt
        || prior["root"] != root
        || row["nativeRecovery"]["baselineHash"] != digest(&prior["baseline"].to_string())
    {
        return Err(Stale);
    }
    let mut changes = match capture {
        Some(value)
            if value["beforeFiles"] == prior["baseline"]
                && value["files"].is_array()
                && value["capturedFiles"].is_array() =>
        {
            let mut v = value.clone();
            v["status"] = json!("complete");
            v["capturedAt"] = json!(at);
            v
        }
        Some(_) => return Err(Stale),
        None => {
            json!({"status":"unavailable","reason":"The original after-snapshot could not be confirmed."})
        }
    };
    changes["taskId"] = json!(p.task);
    changes["runId"] = json!(p.prompt);
    changes["root"] = json!(root);
    changes["createdAt"] = prior["createdAt"].clone();
    if db.execute(
        "UPDATE run_changes SET json=?1 WHERE task_id=?2 AND run_id=?3 AND json=?4",
        params![changes.to_string(), p.task, p.prompt, raw],
    )? != 1
    {
        return Err(Stale);
    }
    }
    if rejected {
        list(task, "runs")?.retain(|r| r["id"] != p.prompt);
        list(task, "messages")?.retain(|m| m["id"] != p.prompt);
        if db.execute(
            "DELETE FROM chat_history WHERE task_id=?1 AND message_id=?2 AND role='user'",
            params![p.task, p.prompt],
        )? != 1
        {
            return Err(Stale);
        }
        db.execute(
            "DELETE FROM analytics_events WHERE task_id=?1 AND event_id=?2 AND kind='messages'",
            params![p.task, p.prompt],
        )?;
    } else {
        let run = active(task, p)?;
        run["status"] = json!(shown);
        run["endedAt"] = json!(at);
        run["reason"] = json!(row["reason"].as_str().unwrap_or(""));
        // Preserve the original controller's terminal reconciliation when the peer
        // disappeared before it could publish the final activity snapshot.
        for item in run["activities"].as_array_mut().into_iter().flatten(){
            if matches!(item["status"].as_str(),Some("queued"|"working"|"waiting")){
                item["status"]=json!(if status=="cancelled"{"cancelled"}else{"interrupted"});
            }
        }
        let messages=list(task,"messages")?;
        if let Some(user)=messages.iter_mut().find(|m|m["id"]==p.prompt && m["role"]=="user") {
            user["outcome"]=json!(shown);
        } else if messages.len()!=150 { return Err(Stale); }
        if db.execute("UPDATE chat_history SET metadata=json_set(metadata,'$.outcome',?3) WHERE task_id=?1 AND message_id=?2 AND role='user'",params![p.task,p.prompt,shown])?!=1{return Err(Stale);}
        save_items(db,task,&p.task,&p.prompt,items,Some(shown),&at)?;
        let kind = match status {
            "completed" => "run_completed",
            "cancelled" => "run_stopped",
            _ => "run_attention",
        };
        let key = format!(
            "{:x}",
            Sha256::digest(
                json!([p.task, "run", p.prompt, kind, ""])
                    .to_string()
                    .as_bytes()
            )
        );
        db.execute(
            "INSERT OR IGNORE INTO activity_inbox VALUES(?1,?2,'run',?3,?4,?5,NULL)",
            params![key, p.task, p.prompt, kind, at],
        )?;
    }
    task["nativeSession"]["status"] = json!(if matches!(status,"completed"|"not-sent") { "ready" } else { "needs-recovery" });
    task["runtimeComplete"] = json!(status == "completed");
    update_summary(app, task)?;
    if status != "completed" && !rejected {
        task["queuePaused"] = json!(true);
        task["queueHold"] = json!(task["promptQueue"]
            .as_array()
            .is_some_and(|q| !q.is_empty()));
    }
    Ok(())
}
