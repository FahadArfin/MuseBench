// The removal transaction owns message and index rows only. A digest never
// authorizes deleting a project file, a screenshot, or the source of a markup.
use std::collections::BTreeSet;

#[derive(Default, PartialEq)]
struct Content {
    images: BTreeSet<String>,
    annotations: usize,
    files: usize,
    snapshots: usize,
    check_bytes: usize,
    unread_checks: usize,
    index: BTreeSet<(String, String)>,
}

fn validated_media(row: &Value) -> Result<()> {
    for name in ["files", "images", "annotations", "sources"] {
        if !row[name].is_null() && !row[name].is_array() { return Err(Unsupported); }
    }
    let mut media = json!({});
    for name in ["files", "images", "annotations"] {
        if !empty(&row[name]) { media[name] = row[name].clone(); }
    }
    check_fork_media(&media)?;
    super::super::super::draft_files::references(&media)?;
    if !empty(&row["sources"]) {
        let mut size = 24_000usize;
        let sources = row["sources"].as_array().filter(|s| s.len() <= 8).ok_or(Unsupported)?;
        let mut files = Vec::new();
        for v in sources {
            if v.as_object().is_none_or(|s| s.len()!=3) || !v["text"].is_string() {
                return Err(Unsupported);
            }
            size = size.checked_sub(v.to_string().encode_utf16().count()).ok_or(Unsupported)?;
            files.push(json!({"path":v["path"],"hash":v["hash"]}));
        }
        super::super::super::draft_files::references(&json!({"files":files}))?;
    }
    Ok(())
}

impl Content {
    fn record(&mut self, row: &Value, history: Option<&str>) -> Result<()> {
        validated_media(row)?;
        self.files += row["files"].as_array().map_or(0, Vec::len);
        self.snapshots += row["sources"].as_array().map_or(0, Vec::len);
        self.annotations += row["annotations"].as_array().map_or(0, Vec::len);
        for image in row["images"].as_array().into_iter().flatten() {
            for item in std::iter::once(image).chain(image["annotation"].get("source")) {
                let id = item["id"].as_str().ok_or(Unsupported)?;
                self.images.insert(id.to_owned());
                if let Some(message) = history {
                    self.index.insert((message.to_owned(),id.to_owned()));
                }
            }
        }
        if self.index.len() > 16_000 { return Err(Unsupported); }
        Ok(())
    }
}

// A local side chat or retained fork may point out to a parent. There is no
// authority to edit the parent. Require a matching summary and a same-project
// stored record. Incoming references are checked separately before removal.
fn local_parent(db: &Connection, task: &Value, app: &Value) -> Result<()> {
    let relation = &task["chatRelation"];
    if relation.is_null() { return Ok(()); }
    let id = task["id"].as_str().filter(|s| local_id(s)).ok_or(Unsupported)?;
    let project = task["projectId"].as_str().filter(|s| local_id(s)).ok_or(Unsupported)?;
    let parent = relation["parentTaskId"].as_str().filter(|s| local_id(s) && *s != id).ok_or(Unsupported)?;
    let supported = match (relation["kind"].as_str(),relation["context"].as_str()) {
        (Some("side"),Some("fresh")) => task["forkedFrom"].is_null()
            && task["requestOrigin"]=="placeholder" && relation.get("messageId").is_none(),
        (Some("fork"),Some("retained")) => task["forkedFrom"] == parent
            && matches!(task["requestOrigin"].as_str(),Some("history"|"initial"))
            && relation.get("messageId").is_none_or(|m| m.as_str().is_some_and(valid_id)),
        _ => false,
    };
    if !supported || !relation.as_object().is_some_and(|o| o.keys().all(|s|
        matches!(s.as_str(),"kind"|"context"|"parentTaskId"|"parentTitle"|"messageId"|"createdAt")))
        || relation["parentTitle"].as_str().is_none_or(|s| s.is_empty() || s.encode_utf16().count()>500)
        || !relation["createdAt"].is_string()
    { return Err(Unsupported); }
    let rows = app["tasks"].as_array().ok_or(Unsupported)?;
    if rows.iter().find(|r|r["id"]==id).is_none_or(|r| r["chatRelation"]!=*relation)
    { return Err(Stale); }
    let mut matches = rows.iter().filter(|r|r["id"]==parent);
    let summary = matches.next().ok_or(Stale)?;
    if matches.next().is_some() || summary["projectId"]!=project || summary["runtimeBusy"]==true {
        return Err(Stale);
    }
    let raw:String=db.query_row(
        "SELECT json FROM tasks WHERE id=?1 AND length(CAST(json AS BLOB))<=?2 AND julianday(?3) IS NOT NULL",
        params![parent,MEMBERS_LIMIT,relation["createdAt"].as_str()],|r|r.get(0))?;
    let record=unique_object(db,&raw)?;
    if ["id","projectId","updatedAt","title","chatRelation"].iter().any(|k|record[*k]!=summary[*k]) {
        return Err(Stale);
    }
    Ok(())
}

// Validate media and lineage independently, then apply all existing local
// task restrictions to a private projection. Never serialize this projection.
// Queue, goal, run configuration and session authority do not use this path.
pub(super) fn local_metadata_target(db:&Connection, task:&Value, app:&Value) -> Result<()> {
    local_parent(db,task,app)?;
    let mut normalized = task.clone();
    if !task["chatRelation"].is_null() {
        normalized["chatRelation"] = Value::Null;
        normalized["forkedFrom"] = Value::Null;
        normalized["requestOrigin"] = json!("initial");
    }
    for message in normalized["messages"].as_array_mut().filter(|m| m.len()<=150).ok_or(Unsupported)? {
        validated_media(message)?;
        let fields = message.as_object_mut().ok_or(Unsupported)?;
        for k in ["images","files","annotations","sources"] { fields.remove(k); }
    }
    if !simple_saved_task(&normalized) { return Err(Unsupported); }
    Ok(())
}

// Navigation only. A manual chat with media is outside simple_saved_task:
// normalizing it as a new task would overwrite its original source excerpts.
// Only inspect the retained references, never open or reconstruct media files.
pub(in super::super) fn can_select_attached_manual(db: &Connection, task: &Value, app: &Value) -> bool {
    if task["mode"] != "manual" || !task["chatRelation"].is_null()
        || task["messages"].as_array().is_none_or(|messages| !messages.iter().any(|message| {
            ["images", "annotations", "files", "sources"].iter().any(|k| !empty(&message[*k]))
        }))
    { return false; }
    verified_attached_manual(db, task, app).is_ok()
}

fn verified_attached_manual(db: &Connection, task: &Value, app: &Value) -> Result<()> {
    local_metadata_target(db, task, app)?;
    if !supported_task_content(task) || !ledger_idle(db)? { return Err(Unsupported); }
    let id = task["id"].as_str().filter(|s| valid_id(s)).ok_or(Unsupported)?;
    let mut rows = app["tasks"].as_array().ok_or(Stale)?.iter().filter(|r| r["id"] == id);
    let summary = rows.next().ok_or(Stale)?;
    if rows.next().is_some() || ["projectId","updatedAt","title","mode"].iter().any(|k| summary[*k] != task[*k])
        || (summary["archived"] == true) != (task["archived"] == true)
        || !summary["chatRelation"].is_null()
    { return Err(Stale); }
    let raw: String = db.query_row(
        "SELECT json FROM tasks WHERE id=?1 AND octet_length(json)<=?2
         AND EXISTS(SELECT 1 FROM history_coverage WHERE task_id=?1 AND coverage IN ('app-received','retained-legacy'))",
        params![id, MEMBERS_LIMIT], |r| r.get(0),
    )?;
    if &unique_object(db, &raw)? != task { return Err(Stale); }
    let mut history = db.prepare(
        "SELECT message_id,role,text,metadata FROM chat_history WHERE task_id=?1
         ORDER BY seq DESC LIMIT 150",
    )?;
    let mut images = db.prepare(
        "SELECT image_id FROM history_images WHERE task_id=?1 AND message_id=?2 LIMIT 9",
    )?;
    let mut stored = history.query([id])?;
    let mut budget = MEMBERS_LIMIT as usize;
    for message in task["messages"].as_array().ok_or(Stale)?.iter().rev() {
        let row = stored.next()?.ok_or(Stale)?;
        let mid = message["id"].as_str().ok_or(Stale)?;
        let raw = row.get_ref(3)?.as_str().map_err(|_| Unsupported)?;
        budget = budget.checked_sub(raw.len()).ok_or(Unsupported)?;
        let meta = unique_object(db, raw)?;
        if row.get_ref(0)?.as_str().ok() != Some(mid)
            || row.get_ref(1)?.as_str().ok() != message["role"].as_str()
            || row.get_ref(2)?.as_str().ok() != message["text"].as_str()
            || meta["id"] != mid || meta["role"] != message["role"]
            || !attachment_free_except_record(&meta)
            || meta.get("taskId").is_some_and(|t| t != id)
            || !equivalent_media(message, &meta, "images")
            || !equivalent_media(message, &meta, "annotations")
            || ["files","sources"].iter().any(|key| !empty(&meta[*key]) && !equivalent_media(message, &meta, key))
        { return Err(Stale); }
        let mut media = Content::default();
        media.record(message, Some(mid))?;
        let mut entries = images.query(params![id,mid])?;
        while let Some(image) = entries.next()? {
            if !media.index.remove(&(mid.to_owned(), image.get::<_,String>(0)?)) { return Err(Stale); }
        }
        if !media.index.is_empty() { return Err(Stale); }
    }
    if stored.next()?.is_some() { return Err(Stale); }
    Ok(())
}

fn attachment_free_except_record(row: &Value) -> bool {
    row.as_object().is_some_and(|o| o.iter().all(|(key,value)| {
        if matches!(key.as_str(),"images"|"annotations"|"files"|"sources") { return true; }
        match key.as_str() {
            "truncated" | "captureTruncated" | "contextTruncated" => value != true,
            "kind" => value != "contentRef",
            "attachments" | "archiveAttachments" => empty(value),
            _ => text_only(value),
        }
    }))
}

fn supported_task_content(task:&Value) -> bool {
    let mut remainder=task.clone();
    let Some(messages) = remainder.as_object_mut().and_then(|o|o.remove("messages")) else {return false};
    text_only(&remainder) && messages.as_array().is_some_and(|m|m.iter().all(attachment_free_except_record))
}

fn equivalent_media(left:&Value, right:&Value, key:&str) -> bool {
    left[key]==right[key] || (empty(&left[key]) && empty(&right[key]))
}
