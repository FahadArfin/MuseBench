// The sidebar owner supplies a held source and destination, a fresh capture
// and the surrounding write transaction. All records below share that write.

fn empty(value: &Value) -> bool {
    value.is_null() || value.as_array().is_some_and(Vec::is_empty)
}

fn owner(project: &str, task: &str) -> Result<String> {
    if !valid_id(project) || !valid_id(task) || task == "new" {
        return Err(Unsupported);
    }
    Ok(format!("{project}:{task}"))
}

// Composer and shelf edits update code_drafts without rewriting app.drafts.
// Only the table is authoritative after the controller's one-time import.
#[derive(PartialEq)]
struct Prompts {
    draft: Option<String>,
    saved: Vec<(i64, String, String)>,
}

fn prompt(db: &Connection, raw: &str) -> Result<Value> {
    let value = json_value(raw)?;
    if !value.as_object().is_some_and(|fields| {
        fields.keys().all(|k| {
            matches!(
                k.as_str(),
                "text" | "mode" | "files" | "images" | "annotations" | "updatedAt"
            )
        })
    }) || !value["text"]
        .as_str()
        .is_some_and(|s| !s.contains('\0') && s.encode_utf16().count() <= 16_000)
        || value
            .get("mode")
            .is_some_and(|mode| !matches!(mode.as_str(), Some("chat" | "plan")))
        || ["files", "images"].iter().any(|k| {
            value
                .get(*k)
                .is_some_and(|v| !v.as_array().is_some_and(Vec::is_empty))
        })
        || !db.query_row(
            "SELECT NOT EXISTS(SELECT 1 FROM json_tree(?1) WHERE typeof(key)='text'
                GROUP BY parent,key HAVING count(*)>1)",
            [raw],
            |row| row.get::<_, bool>(0),
        )?
    {
        return Err(Unsupported);
    }
    // A browser note may be plain text with a selector and style values.
    // Apply the same validation as the prompt shelf before changing owners.
    check_fork_media(&value)?;
    Ok(value)
}

impl Prompts {
    fn load(db: &Connection, key: &str) -> Result<Self> {
        let draft: Option<String> = db
            .query_row(
                "SELECT CASE WHEN length(CAST(json AS BLOB))<=?2 THEN json END
                FROM code_drafts WHERE draft_key=?1",
                params![key, DRAFT_LIMIT],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(raw) = &draft {
            prompt(db, raw)?;
        }
        let mut used = draft.as_ref().map_or(0, String::len);
        let mut saved = Vec::new();
        let mut statement = db.prepare(
            "SELECT rowid,id,CASE WHEN length(CAST(json AS BLOB))<=?2 THEN json END
                FROM saved_prompts WHERE owner_key=?1 ORDER BY rowid DESC LIMIT 21",
        )?;
        let mut rows = statement.query(params![key, DRAFT_LIMIT])?;
        while let Some(row) = rows.next()? {
            let id: String = row.get(1)?;
            let raw: String = row.get(2)?;
            used += id.len() + raw.len();
            if saved.len() == 20 || !valid_id(&id) || used > DRAFT_LIMIT as usize {
                return Err(Unsupported);
            }
            prompt(db, &raw)?;
            saved.push((row.get(0)?, id, raw));
        }
        Ok(Self { draft, saved })
    }

    fn vacant(db: &Connection, key: &str) -> Result<()> {
        if db.query_row(
            "SELECT EXISTS(SELECT 1 FROM code_drafts WHERE draft_key=?1)
                OR EXISTS(SELECT 1 FROM saved_prompts WHERE owner_key=?1)",
            [key],
            |row| row.get::<_, bool>(0),
        )? {
            return Err(Stale);
        }
        Ok(())
    }

    fn transfer(&self, db: &Connection, old: &str, new: &str) -> Result<()> {
        Self::vacant(db, new)?;
        if let Some(raw) = &self.draft {
            if db.execute(
                "UPDATE code_drafts SET draft_key=?1 WHERE draft_key=?2 AND json=?3",
                params![new, old, raw],
            )? != 1
            {
                return Err(Stale);
            }
        }
        if db.execute(
            "UPDATE saved_prompts SET owner_key=?1 WHERE owner_key=?2",
            params![new, old],
        )? != self.saved.len()
        {
            return Err(Stale);
        }
        Self::vacant(db, old)?;
        if Self::load(db, new)? != *self {
            return Err(Stale);
        }
        Ok(())
    }
}

fn no_project_media(value: &Value) -> bool {
    match value {
        Value::Array(items) => items.iter().all(no_project_media),
        Value::Object(fields) => fields.iter().all(|(key, child)| match key.as_str() {
            "images" | "visuals" | "attachments" | "archiveAttachments" => empty(child),
            _ => no_project_media(child),
        }),
        _ => true,
    }
}

// Chat history can contain images that have already aged out of the retained
// 150-message window. Check both the image index and original metadata.
fn history(db: &Connection, id: &str, task: &Value) -> Result<()> {
    let messages = task["messages"]
        .as_array()
        .filter(|m| m.len() <= 150)
        .ok_or(Unsupported)?;
    let supported: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM history_coverage WHERE task_id=?1
                       AND coverage IN ('app-received','retained-legacy'))
            AND NOT EXISTS(SELECT 1 FROM history_images WHERE task_id=?1)
            AND NOT EXISTS(SELECT 1 FROM chat_history h WHERE h.task_id=?1
                AND (json_extract(h.metadata,'$.id') IS NOT h.message_id
                  OR json_extract(h.metadata,'$.role') IS NOT h.role
                  OR EXISTS(SELECT 1 FROM json_each(h.metadata) field
                     WHERE field.key IN ('images','attachments','archiveAttachments')
                       AND field.type<>'null' AND (field.type<>'array' OR json_array_length(field.value)<>0))))",
        [id], |row| row.get(0),
    )?;
    if !supported {
        return Err(Unsupported);
    }
    // The retained body is at most 16,000 UTF-16 units. Read a bounded byte
    // prefix plus one extra byte to distinguish exact and truncated bodies.
    let mut statement = db.prepare(
        "SELECT message_id,role,coalesce(substr(CAST(text AS BLOB),1,64001),x'')
         FROM chat_history WHERE task_id=?1 ORDER BY seq DESC LIMIT 150",
    )?;
    let mut rows = statement.query([id])?;
    for (index, m) in messages.iter().enumerate().rev() {
        let row = rows.next()?.ok_or(Stale)?;
        let mid: String = row.get(0)?;
        let role: String = row.get(1)?;
        let body = row.get_ref(2)?.as_blob().map_err(|_| Unsupported)?;
        let text = m["text"].as_str().ok_or(Unsupported)?.as_bytes();
        if m["id"] != mid
            || m["role"] != role
            || !(body == text || m["contextTruncated"] == true && body.starts_with(text))
        {
            return Err(Stale);
        }
        // Indexing the new event may evict the first retained message.
        // Never evict its only copy of captured files, sources or annotations.
        if index == 0 && messages.len() == 150 {
            let raw: String = db.query_row(
                "SELECT metadata FROM chat_history WHERE task_id=?1 AND message_id=?2
                    AND length(CAST(metadata AS BLOB))<=?3",
                params![id, mid, DRAFT_LIMIT],
                |r| r.get(0),
            )?;
            let meta = json_value(&raw)?;
            for (key, value) in m.as_object().ok_or(Unsupported)? {
                if !matches!(key.as_str(), "text" | "contextTruncated")
                    && !empty(value)
                    && meta[key] != *value
                {
                    return Err(Unsupported);
                }
            }
        }
    }
    if rows.next()?.is_some() {
        return Err(Stale);
    }
    Ok(())
}

// Completed run reports and receipts are historical evidence. Keep their
// original root, project, task and run identities intact. Never retarget
// queued recovery or a checkpoint that could restore files in another root.
const IMPORT: &str = "Its import record belongs to the current project.";
const CHECKPOINT: &str = "Its checkpoints or restore history belong to the current project.";
const LINK: &str = "It has a link to another chat, fork or review in the current project.";
const SCHEDULE: &str = "It is linked to a schedule in the current project.";
const RECEIPT: &str = "It has saved run or workflow receipts tied to the current project.";

fn stored_dependency(db: &Connection, id: &str) -> Result<Option<&'static str>> {
    // Classify the same dependencies in a single read. Never return row data.
    let dependency: i64 = db.query_row(
        "SELECT CASE
            WHEN EXISTS(SELECT 1 FROM imported_chats WHERE id=?1) THEN 1
            WHEN EXISTS(SELECT 1 FROM checkpoints WHERE task_id=?1)
              OR EXISTS(SELECT 1 FROM restore_operations WHERE task_id=?1) THEN 2
            WHEN EXISTS(SELECT 1 FROM tasks t WHERE t.id<>?1 AND (
                 json_extract(t.json,'$.id')=?1
                 OR EXISTS(SELECT 1 FROM json_tree(t.json) j WHERE j.atom=?1
                     AND (lower(substr(j.key,-6))='taskid' OR j.key='forkedFrom'))
                 OR EXISTS(SELECT 1 FROM json_each(t.json,'$.reviewChildren') WHERE value=?1))) THEN 3
            WHEN EXISTS(SELECT 1 FROM projects p,json_each(p.json,'$.lessons') l
                 WHERE json_extract(l.value,'$.sourceTaskId')=?1) THEN 4
            WHEN EXISTS(SELECT 1 FROM code_schedules s,json_tree(s.json) j WHERE j.atom=?1) THEN 5
            WHEN EXISTS(SELECT 1 FROM captured_outputs WHERE task_id=?1 AND status NOT IN
                ('passed','failed','cancelled','interrupted','completed','expired','stale','skipped')) THEN 6
            WHEN EXISTS(SELECT 1 FROM execution_receipts e WHERE e.task_id=?1 AND (
                 json_extract(e.json,'$.id') IS NOT e.id OR json_extract(e.json,'$.taskId') IS NOT ?1
                 OR json_extract(e.json,'$.phase') IS NOT 'settled'
                 OR json_extract(e.json,'$.cleanup') IS NOT 'confirmed'
                 OR coalesce(json_extract(e.json,'$.result'),'') NOT IN ('completed','failed','cancelled','rejected')
                 OR coalesce(json_extract(e.json,'$.acceptance'),'') NOT IN ('accepted','rejected')
                 OR coalesce(json_extract(e.json,'$.delivery'),'') NOT IN
                    ('not-requested','suppressed','shown','failed','unsupported'))) THEN 7
            WHEN EXISTS(SELECT 1 FROM run_changes r WHERE r.task_id=?1 AND (
                 json_extract(r.json,'$.taskId') IS NOT ?1 OR json_extract(r.json,'$.runId') IS NOT r.run_id
                 OR coalesce(json_extract(r.json,'$.status'),'') NOT IN ('complete','unavailable'))) THEN 8
            ELSE 0 END",
        [id], |row| row.get(0),
    )?;
    Ok(Some(match dependency {
        0 => return Ok(None),
        1 => IMPORT,
        2 => CHECKPOINT,
        3 => LINK,
        4 => "A saved project lesson refers to this chat.",
        5 => SCHEDULE,
        6 => "A saved output has no confirmed final status.",
        7 => "A run receipt is incomplete or could not be verified.",
        8 => "The saved run changes are incomplete or could not be verified.",
        _ => return Err(Unsupported),
    }))
}

fn baseline(db: &Connection, id: &str, revision: &str) -> Result<String> {
    db.query_row(
        "SELECT json FROM baselines WHERE task_id=?1 AND revision=?2
           AND length(CAST(json AS BLOB))<=2097152 AND json_type(json)='object'",
        params![id, revision],
        |row| row.get(0),
    )
    .optional()?
    .ok_or(Stale)
}

fn checked_baseline(db: &Connection, id: &str, revision: &str) -> Result<String> {
    let raw = baseline(db, id, revision)?;
    unique(db, &raw)?;
    let files = json_value(&raw)?;
    // Recompute the revision in the controller's UTF-16 pathname ordering.
    // Using the same map on both sides also validates inline content hashes.
    snapshot_changes(
        &files,
        revision,
        &files,
        revision,
        Instant::now() + Duration::from_secs(2),
    )?;
    Ok(raw)
}

fn event_text(destination: &Value) -> Result<String> {
    let name = destination["name"].as_str().ok_or(Unsupported)?;
    let root = destination["root"].as_str().ok_or(Unsupported)?;
    let text = format!(
        "Moved to {name}. Future work uses {root}. Previous messages and activity are retained; file review starts from this folder's current contents."
    );
    if name.trim().is_empty()
        || root.is_empty()
        || text.contains('\0')
        || text.encode_utf16().count() > 16_000
    {
        return Err(Unsupported);
    }
    Ok(text)
}

#[derive(PartialEq)]
pub(super) struct Transfer {
    old: String,
    new: String,
    prompts: Prompts,
    baseline: String,
}

impl Transfer {
    pub(super) fn prompt_counts(&self) -> (bool, usize) {
        (self.prompts.draft.is_some(), self.prompts.saved.len())
    }
}

fn chat_dependency(app: &Value, task: &Value, id: &str) -> Option<&'static str> {
    if !task["importSource"].is_null() {
        Some(IMPORT)
    } else if ["chatRelation", "reviewContract", "forkedFrom", "sourceTaskId", "parentTaskId"]
        .iter().any(|key| !task[*key].is_null())
        || !empty(&task["reviewChildren"])
    {
        Some(LINK)
    } else if !task["scheduleOrigin"].is_null() {
        Some(SCHEDULE)
    } else if !empty(&task["forkReceipts"]) {
        Some("It has saved fork receipts tied to the current project.")
    } else if !empty(&task["executionReceipts"]) || !empty(&task["workflowReceipts"]) {
        Some(RECEIPT)
    } else if app["checkpoints"].as_array()
        .is_some_and(|rows| rows.iter().any(|r| r["taskId"] == id))
    {
        Some(CHECKPOINT)
    } else if !task["nativeSession"].is_null() {
        Some("Its saved session is tied to the current project.")
    } else if !empty(&task["promptQueue"]) {
        Some("It still has queued prompts. Review the queue first.")
    } else if !task["recentContext"]["prepared"].is_null()
        || !task["recentContext"]["stagedDigest"].is_null()
    {
        Some("It has prepared context tied to the current project.")
    } else if !no_project_media(task) {
        Some("Its attachments or project media cannot be transferred.")
    } else {
        None
    }
}

#[cfg(test)]
#[test]
fn sidebar_transfer_refusal_identifies_chat_dependencies_without_private_fields() {
    let db = Connection::open_in_memory().unwrap();
    let dest = json!({"id":"destination"});
    for (field, value, expected) in [
        ("chatRelation", json!({"title":"private-name"}), LINK),
        ("reviewChildren", json!(["private-name"]), LINK),
        ("importSource", json!({"path":"private-path"}), IMPORT),
        ("executionReceipts", json!([{"id":"private-name"}]), RECEIPT),
        ("workflowReceipts", json!([{"id":"private-name"}]), RECEIPT),
    ] {
        let mut task = json!({"id":"chat","projectId":"source"});
        task[field] = value;
        let mut reason = None;
        assert!(matches!(review(&db, &Value::Null, &task, &dest, &mut reason), Err(Unsupported)));
        assert_eq!(reason, Some(expected));
        assert!(!reason.unwrap().contains("private"));
    }
    let task = json!({"reviewChildren":[],"forkReceipts":[],"workflowReceipts":[]});
    let app = json!({"checkpoints":[{"taskId":"chat","path":"private-path"}]});
    assert_eq!(chat_dependency(&app, &task, "chat"), Some(CHECKPOINT));
    assert_eq!(chat_dependency(&app, &task, "other"), None);
}

#[cfg(test)]
#[test]
fn sidebar_transfer_refusal_checks_reverse_links_and_unsettled_receipts_read_only() {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch(r#"
        CREATE TABLE imported_chats(id);
        CREATE TABLE checkpoints(task_id);
        CREATE TABLE restore_operations(task_id);
        CREATE TABLE tasks(id,json);
        CREATE TABLE projects(json);
        CREATE TABLE code_schedules(json);
        CREATE TABLE captured_outputs(task_id,status);
        CREATE TABLE execution_receipts(task_id,id,json);
        CREATE TABLE run_changes(task_id,run_id,json);
        INSERT INTO imported_chats VALUES ('import');
        INSERT INTO restore_operations VALUES ('restored');
        INSERT INTO checkpoints VALUES ('saved');
        INSERT INTO tasks VALUES ('child','{"parentTaskId":"parent"}');
        INSERT INTO execution_receipts VALUES ('pending','run','{}'),
            ('done','run','{"id":"run","taskId":"done","phase":"settled","cleanup":"confirmed",
                            "result":"completed","acceptance":"accepted","delivery":"shown"}');
        PRAGMA query_only=ON;
    "#).unwrap();
    assert_eq!(stored_dependency(&db, "import").unwrap(), Some(IMPORT));
    assert_eq!(stored_dependency(&db, "parent").unwrap(), Some(LINK));
    assert_eq!(stored_dependency(&db, "saved").unwrap(), Some(CHECKPOINT));
    assert_eq!(stored_dependency(&db, "restored").unwrap(), Some(CHECKPOINT));
    assert!(stored_dependency(&db, "pending").unwrap().unwrap().contains("receipt"));
    assert_eq!(stored_dependency(&db, "done").unwrap(), None);
}

pub(super) fn review(
    db: &Connection,
    app: &Value,
    task: &Value,
    destination: &Value,
    reason: &mut Option<&'static str>,
) -> Result<Transfer> {
    let id = task["id"].as_str().ok_or(Unsupported)?;
    let from = task["projectId"].as_str().ok_or(Unsupported)?;
    let to = destination["id"].as_str().ok_or(Unsupported)?;
    let old = owner(from, id)?;
    let new = owner(to, id)?;
    if from == to
        || task["archived"] == true
        || task["runtimeBusy"] == true
        || task["sourceCapturePending"] == true
        || task["goal"]["driver"]["armed"] == true
    {
        return Err(Unsupported);
    }
    *reason = chat_dependency(app, task, id);
    if reason.is_some() || !passive_navigation_task(db, task, None) {
        return Err(Unsupported);
    }
    if app["task"] != *task
        || app["activeProject"]["id"] != from
        || !app["drafts"].is_null() && !app["drafts"].is_object()
    {
        return Err(Stale);
    }
    // A stopped manual check can be the only reason a legacy manual task
    // qualifies for navigation. It must remain selectable after clearing it.
    if !task["check"].is_null() {
        let mut reset = task.clone();
        reset["check"] = Value::Null;
        if !passive_navigation_task(db, &reset, None) {
            return Err(Unsupported);
        }
    }
    event_text(destination)?;
    *reason = stored_dependency(db, id)?;
    if reason.is_some() {
        return Err(Unsupported);
    }
    history(db, id, task)?;
    let baseline = checked_baseline(
        db,
        id,
        task["baselineRevision"].as_str().ok_or(Unsupported)?,
    )?;
    Prompts::vacant(db, &new)?;
    let prompts = Prompts::load(db, &old)?;
    Ok(Transfer {
        old,
        new,
        prompts,
        baseline,
    })
}

pub(super) fn apply(
    db: &Connection,
    reviewed: &Transfer,
    app: &Value,
    task: &mut Value,
    destination: &Value,
    files: &Value,
    revision: &str,
    now: &str,
) -> Result<()> {
    if db.is_autocommit() {
        return Err(Unsupported);
    }
    if &review(db, app, task, destination, &mut None)? != reviewed {
        return Err(Stale);
    }
    let id = task["id"].as_str().ok_or(Unsupported)?.to_owned();
    let snapshot = files.to_string();
    if !files.is_object()
        || snapshot.len() > 2 * 1024 * 1024
        || revision.len() != 64
        || !revision.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err(Unsupported);
    }
    let message = json!({
        "id": journal::uuid(db)?, "role": "system", "at": now, "text": event_text(destination)?
    });
    if db.execute(
        "UPDATE baselines SET revision=?1,json=?2 WHERE task_id=?3 AND revision=?4 AND json=?5",
        params![
            revision,
            snapshot,
            id,
            task["baselineRevision"].as_str().ok_or(Unsupported)?,
            reviewed.baseline,
        ],
    )? != 1
        || baseline(db, &id, revision)? != snapshot
    {
        return Err(Stale);
    }
    reviewed
        .prompts
        .transfer(db, &reviewed.old, &reviewed.new)?;
    task["projectId"] = destination["id"].clone();
    task["baselineRevision"] = json!(revision);
    task["revision"] = json!(revision);
    task["changes"] = json!([]);
    for key in ["check", "previewRevision", "acceptedRevision"] {
        task[key] = Value::Null;
    }
    task["runtimeComplete"] = json!(false);
    task["planApproved"] = json!(false);
    // Use the shared durable history/term writer before advancing the retained
    // window. A move records one system event, never another user turn.
    exec_turn::append_relation_message(db, task, message)?;
    if task.to_string().len() > MEMBERS_LIMIT as usize {
        return Err(Unsupported);
    }
    Ok(())
}

fn verify_event(db: &Connection, id: &str, project: &str, message: &Value) -> Result<()> {
    let raw: String = db.query_row(
        "SELECT json FROM projects WHERE id=?1 AND length(CAST(json AS BLOB))<=524288",
        [project],
        |row| row.get(0),
    )?;
    let text = event_text(&json_value(&raw)?)?;
    let mid = message["id"]
        .as_str()
        .filter(|s| valid_id(s))
        .ok_or(Stale)?;
    let meta = json!({"id":mid, "role":"system", "at":message["at"], "captureTruncated":false});
    let stored: String = db
        .query_row(
            "SELECT metadata FROM chat_history WHERE task_id=?1 AND message_id=?2 AND role='system'
            AND text=?3 AND seq=(SELECT max(seq) FROM chat_history WHERE task_id=?1)",
            params![id, mid, text],
            |row| row.get(0),
        )
        .optional()?
        .ok_or(Stale)?;
    if message["role"] != "system"
        || message["text"] != text
        || !message["at"].is_string()
        || json_value(&stored)? != meta
    {
        return Err(Stale);
    }
    let mut terms = musebench_core::history_find::history_terms(&text);
    let mut statement =
        db.prepare("SELECT term FROM history_terms WHERE task_id=?1 AND message_id=?2")?;
    let mut rows = statement.query(params![id, mid])?;
    while let Some(row) = rows.next()? {
        if !terms.remove(&row.get::<_, String>(0)?) {
            return Err(Stale);
        }
    }
    if !terms.is_empty() {
        return Err(Stale);
    }
    Ok(())
}

pub(super) fn verify(
    db: &Connection,
    reviewed: &Transfer,
    task: &Value,
    prior_project: &str,
    revision: &str,
) -> Result<()> {
    let id = task["id"].as_str().ok_or(Stale)?;
    let project = task["projectId"].as_str().ok_or(Stale)?;
    if prior_project == project
        || task["revision"] != revision
        || task["baselineRevision"] != revision
        || !task["changes"].as_array().is_some_and(Vec::is_empty)
        || !task["check"].is_null()
        || !task["acceptedRevision"].is_null()
        || !task["previewRevision"].is_null()
        || task["runtimeComplete"] != false
        || task["planApproved"] != false
    {
        return Err(Stale);
    }
    let old = owner(prior_project, id)?;
    let new = owner(project, id)?;
    Prompts::vacant(db, &old)?;
    let moved = Prompts::load(db, &new)?;
    if old != reviewed.old || new != reviewed.new || moved != reviewed.prompts {
        return Err(Stale);
    }
    let raw: String = db.query_row(
        "SELECT json FROM app WHERE id=1 AND length(CAST(json AS BLOB))<=?1",
        [MEMBERS_LIMIT],
        |row| row.get(0),
    )?;
    let app = json_value(&raw)?;
    if app["drafts"].get(old.as_str()).is_some()
        || app["drafts"].get(new.as_str())
            != moved.draft.as_deref().map(json_value).transpose()?.as_ref()
        || app["activeProject"]["id"] != project
        || app["task"] != *task
    {
        return Err(Stale);
    }
    checked_baseline(db, id, revision)?;
    let event = task["messages"]
        .as_array()
        .and_then(|rows| rows.last())
        .ok_or(Stale)?;
    verify_event(db, id, project, event)
}
