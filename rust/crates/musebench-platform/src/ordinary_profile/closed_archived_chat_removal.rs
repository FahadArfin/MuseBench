use super::*;
use std::collections::BTreeMap;
use std::sync::atomic::AtomicBool;

const CHANGED: &str = "The chat, project or saved records changed. Search again and review the chat.";
const UNAVAILABLE: &str = "Choose an idle, unpinned chat with complete local history. Switch away from the chat first. Chats with dependents, unsupported attachments, schedules, unsupported queues, runs or unverified checks are kept.";
const UNKNOWN: &str = "Deletion could not be confirmed. Reopen the profile and search for the chat before trying again.";

fn display(error: ColdComposerError) -> String {
    match error {
        Stale => CHANGED,
        Unsupported => UNAVAILABLE,
        Unknown => UNKNOWN,
    }.into()
}

// An owner key is also used as a literal JSON member in the app draft map.
// Reserve the new-chat draft and reject ambiguous paths.
fn local_id(s: &str) -> bool {
    valid_id(s) && s != "new" && s.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c,b'_'|b'-'|b'.'))
}

struct TargetRow {
    archived: bool,
    project: String,
    task: String,
    name: String,
    title: String,
    updated: String,
    owner: String,
}

#[derive(PartialEq)]
struct Snapshot {
    chat: Review,
    project_raw: String,
    rows: BTreeMap<&'static str, usize>,
    content: Content,
    drafts: RemovalDrafts,
    digest: [u8; 32],
    index: usize,
}

/// Single use. Hold the approved folders, but no SQLite connection or writer
/// lock, while the user decides whether to remove this particular chat.
pub struct ArchivedChatRemovalReview {
    roots: OrdinarySourceRoots,
    target: TargetRow,
    workspace: OrdinaryModelWorkspace,
    selected: Option<OrdinaryModelWorkspace>,
    database: Identity,
    stamp: DatabaseStamp,
    epoch: u64,
    before: Snapshot,
    summary: String,
    expires: Instant,
    used: AtomicBool,
}

// A separate entry point and token domain keep the archived-only contract intact.
// The inner seal is private. Both types use the same single-use commit path.
#[cfg(feature = "standalone-image")]
pub struct UnarchivedChatRemovalReview(ArchivedChatRemovalReview);

fn field(hash: &mut Sha256, bytes: &[u8]) {
    hash.update((bytes.len() as u64).to_le_bytes());
    hash.update(bytes);
}

fn source_hash(roots: &OrdinarySourceRoots, file: Identity, stamp: &DatabaseStamp, epoch: u64) -> Sha256 {
    let mut hash = Sha256::new();
    hash.update(b"musebench.archive.review.v1");
    field(&mut hash, roots.migration_root_identity().as_bytes());
    hash.update(file.volume.to_le_bytes());
    hash.update(file.file.to_le_bytes());
    hash.update(stamp.counter);
    hash.update(stamp.modified.to_le_bytes());
    hash.update(stamp.bytes.to_le_bytes());
    hash.update(epoch.to_le_bytes());
    hash
}

fn revision(source: &Sha256, folder: Identity, project: &str, task: &str, archived: bool) -> String {
    let mut hash = source.clone();
    if !archived {
        field(&mut hash, b"musebench.unarchived.review.v1");
    }
    hash.update(folder.volume.to_le_bytes());
    hash.update(folder.file.to_le_bytes());
    field(&mut hash, project.as_bytes());
    field(&mut hash, task.as_bytes());
    format!("{:x}", hash.finalize())
}

impl ArchivedChatRemovalReview {
    // Called once in the same closed read as the visible search results.
    // A live WAL can be browsed but cannot authorize a destructive action.
    pub(in crate::ordinary_profile::native) fn catalog_source(roots: &OrdinarySourceRoots) -> Option<Sha256> {
        clean(roots).ok()?;
        let file = database_file(roots, 1).ok()?;
        Some(source_hash(roots, file_identity(&file).ok()?, &database_stamp(&file).ok()?,
            roots.controller_epoch().load(Ordering::Acquire)))
    }

    pub(in crate::ordinary_profile::native) fn catalog_revision(
        db: &Connection, source: &Sha256, folder: Identity, project: &str, task: &str, archived: bool,
    ) -> Option<String> {
        if !local_id(project) || !local_id(task) || !archived && !cfg!(feature = "standalone-image") {
            return None;
        }
        let (p, t): (String, String) = db.query_row(
            "SELECT p.json,t.json FROM projects p,tasks t WHERE p.id=?1 AND t.id=?2
             AND length(CAST(p.json AS BLOB))<=524288 AND length(CAST(t.json AS BLOB))<=524288
             AND (?3 OR (coalesce(json_type(t.json,'$.archived'),'false')='false'
                  AND coalesce(json_type(t.json,'$.pinned'),'false')='false'
                  AND json_extract(t.json,'$.archivedAt') IS NULL))",
            params![project, task, archived], |row| Ok((row.get(0)?,row.get(1)?)),
        ).ok()?;
        Some(revision(source, folder, &p, &t, archived))
    }
}

fn empty(value: &Value) -> bool {
    value.is_null() || value.as_array().is_some_and(Vec::is_empty)
}

// SQLite and serde may resolve duplicate object keys differently. A hidden
// owner, draft or attachment must never disappear behind the other value.
fn unique_object(db: &Connection, raw: &str) -> Result<Value> {
    let value = json_value(raw)?;
    if !value.is_object() || !db.query_row(
        "SELECT NOT EXISTS(SELECT 1 FROM json_tree(?1) WHERE typeof(key)='text'
                           GROUP BY parent,key HAVING count(*)>1)",
        [raw], |r| r.get::<_, bool>(0),
    )? {
        return Err(Unsupported);
    }
    Ok(value)
}

include!("closed_archived_chat_content.rs");
include!("closed_archived_chat_drafts.rs");

#[cfg(all(test, feature = "standalone-image"))]
#[path = "closed_archived_chat_transaction_tests.rs"]
mod transaction_tests;
include!("closed_archived_chat_checks.rs");

// Reject hidden media in unrecognized locations. Only the explicit fields
// checked by Content may contribute to the reviewed attachment counts.
fn text_only(value: &Value) -> bool {
    match value {
        Value::Array(items) => items.iter().all(text_only),
        Value::Object(fields) => fields.iter().all(|(key, child)| match key.as_str() {
            "images" | "annotations" | "files" | "attachments" | "archiveAttachments" => empty(child),
            "kind" => child != "contentRef",
            "truncated" | "captureTruncated" | "contextTruncated" => child != true,
            _ => text_only(child),
        }),
        _ => true,
    }
}

fn supported_prompt(value: &Value) -> bool {
    value.as_object().is_some_and(|fields| fields.keys().all(|k| matches!(k.as_str(),
        "text" | "mode" | "files" | "images" | "annotations" | "updatedAt")))
        && value["text"].as_str().is_some_and(|text| text.encode_utf16().count() <= 16_000 && !text.contains('\0'))
        && (value["mode"].is_null() || matches!(value["mode"].as_str(), Some("chat" | "plan")))
        && attachment_free_except_record(value)
}

fn unrelated(db: &Connection, target: &TargetRow) -> Result<()> {
    // Never discard recovery, run, image, schedule, or other-chat ownership.
    // Check the persisted task graph, including records outside the sidebar.
    let clear: bool = db.query_row(
        "SELECT NOT EXISTS(SELECT 1 FROM imported_chats WHERE id=?1)
            AND NOT EXISTS(SELECT 1 FROM execution_receipts WHERE task_id=?1)
            AND NOT EXISTS(SELECT 1 FROM run_changes WHERE task_id=?1)
            AND NOT EXISTS(SELECT 1 FROM checkpoints WHERE task_id=?1)
            AND NOT EXISTS(SELECT 1 FROM restore_operations WHERE task_id=?1)
            AND NOT EXISTS(SELECT 1 FROM tasks t WHERE t.id<>?1 AND (
                 json_extract(t.json,'$.id')=?1
                 OR EXISTS(SELECT 1 FROM json_tree(t.json) j WHERE j.atom=?1
                     AND (lower(substr(j.key,-6))='taskid' OR j.key='forkedFrom'))
                 OR EXISTS(SELECT 1 FROM json_each(t.json,'$.reviewChildren') WHERE value=?1)))
            AND NOT EXISTS(SELECT 1 FROM projects p,json_each(p.json,'$.lessons') l
                 WHERE json_extract(l.value,'$.sourceTaskId')=?1)
            AND NOT EXISTS(SELECT 1 FROM code_schedules s WHERE json_extract(s.json,'$.spec.projectId')=?2
                 OR EXISTS(SELECT 1 FROM json_tree(s.json) WHERE atom=?1))
            AND NOT EXISTS(SELECT 1 FROM app a,json_tree(a.json) j WHERE a.id=1 AND j.atom=?1
                 AND j.key IN ('parentTaskId','sourceTaskId','taskId','forkedFrom'))
            AND NOT EXISTS(SELECT 1 FROM app a,json_each(a.json,'$.codeSchedules') s
                 WHERE a.id=1 AND json_extract(s.value,'$.spec.projectId')=?2)",
        params![target.task,target.project], |row| row.get(0),
    )?;
    if clear { Ok(()) } else { Err(Unsupported) }
}

// Advisory only: called after the existing snapshot has already refused.
// These fixed labels never include task content, identifiers or paths. A
// diagnostic cannot authorize deletion and unclassified cases stay generic.
fn task_block_reason(task: &Value, drafts_supported: bool) -> Option<&'static str> {
    if !drafts_supported && !empty(&task["promptQueue"]) {
        return Some("This chat has saved queued prompts. Review the queue before attempting deletion.");
    }
    if !empty(&task["executionReceipts"]) || !empty(&task["workflowReceipts"]) {
        return Some("This chat has saved execution or workflow receipts that this deletion cannot remove.");
    }
    if !task["scheduleOrigin"].is_null() {
        return Some("This chat is linked to a schedule. Its schedule records are retained.");
    }
    if !drafts_supported && !task["goal"].is_null() {
        return Some("This chat has saved goal data that this deletion cannot remove.");
    }
    if ["sourceTaskId", "importSource"].iter().any(|k| !task[*k].is_null())
        || !task["imported"].is_null() && task["imported"] != false {
        return Some("This chat has imported or linked-chat source data that must be retained.");
    }
    if task["localMigration"]["hadNativeSession"] == true || task["runtimeComplete"] == true {
        return Some("This chat has saved session or completed-run state that this deletion cannot remove.");
    }
    if ["acceptedRevision", "previewRevision"].iter().any(|k| !task[*k].is_null()) {
        return Some("This chat has a saved preview or accepted revision that this deletion cannot remove.");
    }
    if !task["recentContext"]["prepared"].is_null() || !task["recentContext"]["stagedDigest"].is_null() {
        return Some("This chat has prepared or staged context that must be reviewed first.");
    }
    None
}

fn diagnose_refusal(db: &Connection, target: &TargetRow, deadline: Instant) -> &'static str {
    fn checked(db: &Connection, target: &TargetRow, deadline: Instant) -> Result<Option<&'static str>> {
        if Instant::now() >= deadline { return Ok(None); }
        current_schema(db)?;
        let raw: String = db.query_row(
            "SELECT json FROM tasks WHERE id=?1 AND length(CAST(json AS BLOB))<=524288
             AND json_extract(json,'$.id')=?1 AND json_extract(json,'$.projectId')=?2
             AND json_extract(json,'$.updatedAt')=?3",
            params![target.task, target.project, target.updated], |row| row.get(0),
        )?;
        let task = unique_object(db, &raw)?;
        let drafts_supported = RemovalDrafts::inspect(db, &task, target.archived).is_ok();
        if let Some(reason) = task_block_reason(&task, drafts_supported) { return Ok(Some(reason)); }
        for (sql, reason) in [
            ("SELECT EXISTS(SELECT 1 FROM execution_receipts WHERE task_id=?1)", "This chat has saved execution receipts that this deletion cannot remove."),
            ("SELECT EXISTS(SELECT 1 FROM run_changes WHERE task_id=?1)", "This chat has saved run changes that this deletion cannot remove."),
            ("SELECT EXISTS(SELECT 1 FROM checkpoints WHERE task_id=?1)", "This chat has saved checkpoints that this deletion cannot remove."),
            ("SELECT EXISTS(SELECT 1 FROM restore_operations WHERE task_id=?1)", "This chat has saved restore records that this deletion cannot remove."),
            ("SELECT EXISTS(SELECT 1 FROM imported_chats WHERE id=?1)", "This chat has an imported-chat record that this deletion cannot remove."),
            ("SELECT EXISTS(SELECT 1 FROM tasks t WHERE t.id<>?1 AND (json_extract(t.json,'$.id')=?1 OR EXISTS(SELECT 1 FROM json_tree(t.json) j WHERE j.atom=?1 AND (lower(substr(j.key,-6))='taskid' OR j.key='forkedFrom')) OR EXISTS(SELECT 1 FROM json_each(t.json,'$.reviewChildren') WHERE value=?1)))", "Another saved chat depends on this chat. Review its links first."),
            ("SELECT EXISTS(SELECT 1 FROM projects p,json_each(p.json,'$.lessons') l WHERE json_extract(l.value,'$.sourceTaskId')=?1)", "A saved project lesson refers to this chat. Review the lesson first."),
            ("SELECT EXISTS(SELECT 1 FROM code_schedules s WHERE json_extract(s.json,'$.spec.projectId')=?2 OR EXISTS(SELECT 1 FROM json_tree(s.json) WHERE atom=?1))", "A saved schedule is associated with this project or chat. Review schedules first."),
            ("SELECT EXISTS(SELECT 1 FROM app a,json_tree(a.json) j WHERE a.id=1 AND j.atom=?1 AND j.key IN ('parentTaskId','sourceTaskId','taskId','forkedFrom'))", "A saved app record refers to this chat. Its dependent data is retained."),
            ("SELECT EXISTS(SELECT 1 FROM app a,json_each(a.json,'$.codeSchedules') s WHERE a.id=1 AND json_extract(s.value,'$.spec.projectId')=?2)", "A saved schedule is associated with this project. Review schedules first."),
        ] {
            if Instant::now() >= deadline { return Ok(None); }
            // Bind both arguments even for queries using only ?1.
            let found = if sql.contains("?2") {
                db.query_row(sql, params![target.task,target.project], |row| row.get::<_,bool>(0))?
            } else {
                db.query_row(sql, [&target.task], |row| row.get::<_,bool>(0))?
            };
            if found { return Ok(Some(reason)); }
        }
        Ok(None)
    }
    checked(db, target, deadline).ok().flatten().unwrap_or(UNAVAILABLE)
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn archived_chat_refusal_reasons_are_fixed_and_non_sensitive() {
    let queued = json!({"promptQueue":[{"text":"private prompt","id":"secret"}]});
    assert_eq!(task_block_reason(&queued, false), Some("This chat has saved queued prompts. Review the queue before attempting deletion."));
    assert!(task_block_reason(&queued, true).is_none());
    for row in [json!({"scheduleOrigin":{"name":"secret"}}), json!({"goal":{"objective":"secret"}}),
        json!({"executionReceipts":[{"text":"secret"}]}), json!({"previewRevision":"secret"})] {
        assert!(!task_block_reason(&row, false).unwrap().contains("secret"));
    }
    assert!(task_block_reason(&json!({"promptQueue":[]}), true).is_none());
}

// Every row included in a removal must be counted and hashed at review.
// Output and inbox rows additionally require a one-to-one verified check ID.
// Only static identifiers are used in SQL. All owner values are bound.
const STORES: &[(&str, &str, &str, usize)] = &[
    ("chat_history", "task_id", "CAST(seq AS TEXT),message_id,role,text,metadata", 10_000),
    ("history_images", "task_id", "message_id,image_id", 16_000),
    ("history_coverage", "task_id", "coverage", 1),
    ("history_terms", "task_id", "term,message_id", 50_000),
    ("baselines", "task_id", "revision,json", 1),
    ("code_drafts", "draft_key", "json", 1),
    ("saved_prompts", "owner_key", "id,json", 20),
    ("captured_outputs", "task_id", "CAST(seq AS TEXT),id,label,body,
        CASE WHEN typeof(received)='integer' AND capture_truncated=0 AND source_truncated=0
             THEN CAST(received AS TEXT) END,status", 40),
    ("activity_inbox", "task_id", "id,source,source_id,kind,at,
        CASE WHEN read_at IS NULL THEN '' WHEN strftime('%Y-%m-%dT%H:%M:%fZ',read_at)=read_at
             THEN read_at END", 40),
    ("analytics_chats", "task_id", "title", 1),
    ("analytics_events", "task_id", "event_id,kind,at,label", 250),
];

impl TargetRow {
    fn key(&self, column: &str) -> &str {
        if column == "task_id" { &self.task } else { &self.owner }
    }
}

fn owned_rows(
    db: &Connection, target: &TargetRow, chat: &Review, app: &Value, deadline: Instant,
) -> Result<(BTreeMap<&'static str, usize>, [u8; 32], Content)> {
    let mut content = Content::default();
    let mut image_index = BTreeSet::new();
    let task = &chat.record;
    let checks = checked_receipts(db, task)?;
    let mut checked_outputs = BTreeSet::new();
    let mut checked_events = BTreeSet::new();
    let messages = task["messages"].as_array().ok_or(Unsupported)?;
    // The controller keeps only the newest 150 messages on a task. History
    // is authoritative for earlier rows. An arbitrary gap in the retained
    // tail must not turn a partial snapshot into authorization for more rows.
    let total: usize = db.query_row(
        "SELECT count(*) FROM (SELECT 1 FROM chat_history WHERE task_id=?1 LIMIT 10001)",
        [&target.task], |r| r.get::<_, i64>(0),
    )?.try_into().map_err(|_| Unsupported)?;
    if total > 10_000 || messages.len() != total.min(150) { return Err(Unsupported); }
    let prefix = total - messages.len();
    let mut hash = Sha256::new();
    let mut remaining = 16usize * 1024 * 1024;
    let mut prompt_space = (512usize * 1024).checked_sub(chat.task_raw.len()).ok_or(Unsupported)?;
    let mut counts = BTreeMap::new();
    let mut draft = None;
    for &(table, column, fields, max_rows) in STORES {
        let sql = format!("SELECT {fields} FROM {table} WHERE {column}=?1 ORDER BY rowid LIMIT ?2");
        let mut stmt = db.prepare(&sql)?;
        let mut rows = stmt.query(params![target.key(column), (max_rows + 1) as i64])?;
        let mut count = 0;
        field(&mut hash, table.as_bytes());
        while let Some(row) = rows.next()? {
            if count == max_rows || Instant::now() >= deadline { return Err(Unsupported); }
            let text = |i: usize| -> Result<&str> {
                row.get_ref(i)?.as_str().map_err(|_| Unsupported)
            };
            for i in 0..row.as_ref().column_count() {
                let bytes = text(i)?.as_bytes();
                remaining = remaining.checked_sub(bytes.len()).ok_or(Unsupported)?;
                field(&mut hash, bytes);
            }
            match table {
                "chat_history" => {
                    let metadata = unique_object(db, text(4)?)?;
                    let (id, role, body) = (text(1)?, text(2)?, text(3)?);
                    if !valid_id(id) || !matches!(role, "user" | "assistant" | "system")
                        || !attachment_free_except_record(&metadata) || metadata["id"] != id || metadata["role"] != role
                        || !metadata["outcome"].is_null()
                        || metadata.get("taskId").is_some_and(|owner| owner != &target.task)
                    {
                        return Err(Unsupported);
                    }
                    if let Some(index) = count.checked_sub(prefix) {
                        let message = messages.get(index).ok_or(Unsupported)?;
                        if message["id"] != id || message["role"] != role || message["text"] != body
                            || !equivalent_media(message,&metadata,"images")
                            || !equivalent_media(message,&metadata,"annotations")
                            || ["files","sources"].iter().any(|key| !empty(&metadata[*key])
                                && !equivalent_media(message,&metadata,key))
                        {
                            return Err(Unsupported);
                        }
                        // Some controllers retain only the source snapshot on the task.
                        content.record(message,Some(id))?;
                    } else {
                        content.record(&metadata,Some(id))?;
                    }
                }
                "history_images" => {
                    if !image_index.insert((text(0)?.to_owned(),text(1)?.to_owned())) {
                        return Err(Unsupported);
                    }
                }
                "history_coverage" if !matches!(text(0)?, "app-received" | "retained-legacy") => return Err(Unsupported),
                "baselines" => {
                    if text(0)? != task["baselineRevision"].as_str().ok_or(Unsupported)?
                        || text(1)?.len() > 2 * 1024 * 1024 || !json_value(text(1)?)?.is_object()
                    {
                        return Err(Unsupported);
                    }
                }
                "captured_outputs" => {
                    let id = text(1)?;
                    let receipt = checks.get(id).ok_or(Unsupported)?;
                    if !checked_outputs.insert(id.to_owned()) { return Err(Stale); }
                    check_output(&task["check"], receipt, text(2)?, text(3)?, text(4)?, text(5)?)?;
                    content.check_bytes += text(3)?.len();
                }
                "activity_inbox" => {
                    let id = text(2)?;
                    if text(1)? != "check" || !checked_events.insert(id.to_owned()) {
                        return Err(Unsupported);
                    }
                    let receipt = checks.get(id).ok_or(Unsupported)?;
                    check_event(&target.task, receipt, text(0)?, text(3)?, text(4)?)?;
                    content.unread_checks += usize::from(text(5)?.is_empty());
                }
                "code_drafts" | "saved_prompts" => {
                    let saved = table == "saved_prompts";
                    if saved && !valid_id(text(0)?) { return Err(Unsupported); }
                    let raw = text(if saved { 1 } else { 0 })?;
                    prompt_space = prompt_space.checked_sub(raw.len()).ok_or(Unsupported)?;
                    let prompt = unique_object(db, raw)?;
                    if !supported_prompt(&prompt) { return Err(Unsupported); }
                    content.record(&prompt,None)?;
                    if !saved { draft = Some(prompt); }
                }
                _ => {}
            }
            count += 1;
        }
        hash.update((count as u64).to_le_bytes());
        counts.insert(table, count);
    }
    let cached = app["drafts"].get(target.owner.as_str());
    if counts["chat_history"] != total || counts["history_coverage"] != 1
        || cached.is_some() && cached != draft.as_ref()
        || !app["drafts"].is_null() && !app["drafts"].is_object()
    {
        return Err(Unsupported);
    }
    if image_index != content.index || checked_outputs.len() != checks.len()
        || !checks.is_empty() && counts["baselines"] != 1
    { return Err(Unsupported); }
    Ok((counts, hash.finalize().into(), content))
}

fn snapshot(db: &Connection, target: &TargetRow, deadline: Instant) -> Result<Snapshot> {
    current_schema(db)?;
    let (active_project, active_task): (Option<String>, Option<String>) = db.query_row(
        "SELECT json_extract(json,'$.activeProject.id'),json_extract(json,'$.task.id')
         FROM app WHERE id=1 AND length(CAST(json AS BLOB))<=?1",
        [MEMBERS_LIMIT], |r| Ok((r.get(0)?,r.get(1)?)),
    )?;
    if active_task.as_deref() == Some(target.task.as_str()) || !ledger_idle(db)? {
        return Err(Unsupported);
    }
    let chat = review_for_action(db, active_project.as_deref(), active_task.as_deref(),
        &target.project, &target.task, &target.updated, false, EditScope::Removal)?;
    let project_raw: String = db.query_row(
        "SELECT json FROM projects WHERE id=?1 AND length(CAST(json AS BLOB))<=524288",
        [&target.project], |row| row.get(0),
    )?;
    let project = unique_object(db, &project_raw)?;
    let app = unique_object(db, &chat.app)?;
    let task = &chat.record;
    let sidebar = app["tasks"].as_array().ok_or(Stale)?;
    let index = sidebar.iter().position(|r| r["id"] == target.task).ok_or(Stale)?;
    let row = &sidebar[index];
    // A newly created local task can omit both false flags. Its summary must
    // explicitly confirm them. The full task and app are sealed and compared
    // again at commit, including the difference between omitted and false.
    let exact_state = if target.archived {
        task["archived"] == true && task["pinned"] == false
    } else {
        cfg!(feature = "standalone-image")
            && ["archived", "pinned", "runtimeBusy"].iter()
                .all(|key| task.get(*key).is_none_or(|v| v.as_bool() == Some(false)))
            && task["archivedAt"].is_null() && row["runtimeBusy"] == false
    };
    if task["id"] != target.task || task["projectId"] != target.project || task["title"] != target.title
        || !exact_state || row["archived"] != target.archived
        || row["pinned"] != false || row["mode"] != task["mode"]
        || row["archivedAt"] != task["archivedAt"] || row["chatRelation"] != task["chatRelation"]
        || project["id"] != target.project || project["name"] != target.name || project["root"] != chat.root
        || !app["projects"].as_array().is_some_and(|ps|
            ps.iter().filter(|p| p["id"] == target.project).eq([&project]))
        || active_project.as_deref() == Some(target.project.as_str())
            && !OrdinarySourceRoots::selected_project_matches(&app["activeProject"], &project)
    {
        return Err(Stale);
    }
    if !matches!(task["mode"].as_str(), Some("manual" | "muse"))
        || !supported_task_content(task) || task["runtimeComplete"] == true || row["runtimeComplete"] == true
        || task["localMigration"]["hadNativeSession"] == true
        || !task["imported"].is_null() && task["imported"] != false
        || ["sourceTaskId","importSource","scheduleOrigin","acceptedRevision","previewRevision"]
            .iter().any(|k| !task[*k].is_null())
        || ["executionReceipts","workflowReceipts"].iter().any(|k| !empty(&task[*k]))
        || !task["recentContext"]["prepared"].is_null() || !task["recentContext"]["stagedDigest"].is_null()
        || app["busy"] != false || !empty(&app["workActivity"]) || !app["runtime"]["pending"].is_null()
        || app["runtime"]["cleanup"] != "confirmed" || app["runtime"]["liveVerified"] == true
        || !matches!(app["runtime"]["status"].as_str(), Some("unavailable" | "disconnected" | "idle"))
        || task["messages"].as_array().is_none_or(|rows| rows.len() > 150)
    {
        return Err(Unsupported);
    }
    let canonical: bool = db.query_row(
        "SELECT (CASE WHEN ?3 THEN julianday(json_extract(?1,'$.archivedAt')) IS NOT NULL
                      ELSE json_extract(?1,'$.archivedAt') IS NULL END)
            AND NOT EXISTS(SELECT 1 FROM json_tree(?1) WHERE key IS NOT NULL
                           GROUP BY parent,key HAVING count(*)>1)
            AND NOT EXISTS(SELECT 1 FROM history_terms t WHERE t.task_id=?2
                AND NOT EXISTS(SELECT 1 FROM chat_history h WHERE h.task_id=t.task_id AND h.message_id=t.message_id))",
        params![chat.task_raw, target.task, target.archived], |row| row.get(0),
    )?;
    if !canonical { return Err(Unsupported); }
    unrelated(db, target)?;
    let drafts = RemovalDrafts::inspect(db, task, target.archived)?;
    let (rows, digest, content) = owned_rows(db, target, &chat, &app, deadline)?;
    Ok(Snapshot { chat, project_raw, rows, digest, content, index, drafts })
}

fn verify_absent(db: &Connection, target: &TargetRow, project_raw: &str, post: &str) -> Result<()> {
    current_schema(db)?;
    unrelated(db, target)?;
    let ok: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM app a WHERE a.id=1 AND a.json=?1
                       AND NOT EXISTS(SELECT 1 FROM json_each(a.json,'$.tasks') WHERE json_extract(value,'$.id')=?2)
                       AND NOT EXISTS(SELECT 1 FROM json_each(a.json,'$.drafts') WHERE key=?3))
            AND NOT EXISTS(SELECT 1 FROM tasks WHERE id=?2)
            AND EXISTS(SELECT 1 FROM projects WHERE id=?4 AND json=?5)",
        params![post, target.task, target.owner, target.project, project_raw], |r| r.get(0),
    )?;
    if !ok { return Err(Stale); }
    for &(table, column, _, _) in STORES {
        let sql = format!("SELECT EXISTS(SELECT 1 FROM {table} WHERE {column}=?1)");
        if db.query_row(&sql, [target.key(column)], |row| row.get::<_,bool>(0))? {
            return Err(Stale);
        }
    }
    Ok(())
}

fn remove(db: &Connection, target: &TargetRow, before: &Snapshot) -> Result<String> {
    // Leave every unrelated summary, the active selection and opaque app
    // fields in the controller's original encoding.
    let post: String = db.query_row(
        "SELECT json_remove(?1,?2,?3)",
        params![before.chat.app, format!("$.tasks[{}]", before.index),
            format!("$.drafts.\"{}\"", target.owner)],
        |row| row.get(0),
    )?;
    let mut expected = json_value(&before.chat.app)?;
    let rows = expected["tasks"].as_array_mut().ok_or(Stale)?;
    if rows.remove(before.index)["id"] != target.task { return Err(Stale); }
    if let Some(drafts) = expected.get_mut("drafts").and_then(Value::as_object_mut) {
        drafts.remove(&target.owner);
    }
    if json_value(&post)? != expected { return Err(Stale); }
    for &(table, column, _, _) in STORES {
        // The schema-qualified history triggers own both sets of index rows.
        // verify_absent requires both to be empty before the commit.
        if matches!(table, "history_terms" | "history_images") { continue; }
        let sql = format!("DELETE FROM {table} WHERE {column}=?1");
        if db.execute(&sql, [target.key(column)])? != before.rows[table] {
            return Err(Stale);
        }
    }
    if db.execute("DELETE FROM tasks WHERE id=?1 AND json=?2",
        params![target.task, before.chat.task_raw])? != 1
        || db.execute("UPDATE app SET json=?1 WHERE id=1 AND json=?2",
            params![post, before.chat.app])? != 1
    {
        return Err(Stale);
    }
    verify_absent(db, target, &before.project_raw, &post)?;
    Ok(post)
}

fn idle(roots: &OrdinarySourceRoots) -> Result<()> {
    if roots.profile.schedule_runtime_in_use.load(Ordering::Acquire) { return Err(Unsupported); }
    no_pending_session_open(roots)
}

impl ArchivedChatRemovalReview {
    pub fn prepare(
        profile: Arc<OrdinaryProfile>,
        project_id: &str,
        task_id: &str,
        project_name: &str,
        title: &str,
        updated_at: &str,
        deletion_revision: &str,
        deadline: Instant,
    ) -> std::result::Result<Self, String> {
        Self::prepare_bound(profile, project_id, task_id, project_name, title, updated_at,
            deletion_revision, true, deadline)
    }

    fn prepare_bound(
        profile: Arc<OrdinaryProfile>, project_id: &str, task_id: &str, project_name: &str,
        title: &str, updated_at: &str, deletion_revision: &str, archived: bool, deadline: Instant,
    ) -> std::result::Result<Self, String> {
        if !local_id(project_id) || !local_id(task_id) || deletion_revision.len() != 64
            || [project_name, title, updated_at].iter().any(|s| s.is_empty() || s.len() > 4096 || s.contains('\0'))
        {
            return Err(CHANGED.into());
        }
        let target = TargetRow {
            archived,
            project: project_id.into(), task: task_id.into(), name: project_name.into(),
            title: title.into(), updated: updated_at.into(), owner: format!("{project_id}:{task_id}"),
        };
        let roots = OrdinarySourceRoots::prepare(profile).map_err(|_| UNAVAILABLE)?;
        idle(&roots).map_err(display)?;
        let (database, stamp, epoch, before) = read_closed_db(&roots, deadline, |db| {
            match snapshot(db, &target, deadline) {
                Ok(before) => Ok(Ok(before)),
                Err(Unsupported) => Ok(Err(diagnose_refusal(db, &target, deadline))),
                Err(error) => Err(error),
            }
        }).map_err(display)?;
        let before = before.map_err(str::to_owned)?;
        let workspace = roots.hold_project_workspace(&before.chat.root).map_err(|_| CHANGED)?;
        let folder = workspace.held.last().ok_or(CHANGED)?.facts.identity;
        let source = source_hash(&roots, database, &stamp, epoch);
        if revision(&source, folder, &before.project_raw, &before.chat.task_raw, archived) != deletion_revision {
            return Err(CHANGED.into());
        }
        let selected = before.chat.selected_root.as_ref().filter(|p| **p != before.chat.root)
            .map(|root| roots.hold_project_workspace(root)).transpose().map_err(|_| CHANGED)?;
        let counts = &before.rows;
        let mut summary = format!(
            "Messages and search history · {}   Drafts · {}   Saved prompts · {}   Baselines · {}   Local analytics records · {}",
            counts["chat_history"], counts["code_drafts"], counts["saved_prompts"], counts["baselines"],
            counts["analytics_chats"] + counts["analytics_events"],
        );
        before.drafts.describe(&mut summary);
        if let Some(older) = counts["chat_history"].checked_sub(150).filter(|n| *n > 0) {
            summary.push_str(&format!("\nThis includes {older} earlier messages outside the recent chat view."));
        }
        let content = &before.content;
        if counts["captured_outputs"] > 0 {
            summary.push_str(&format!(
                "\nAlso removes {} project check receipts and their saved logs, {} bytes of captured output and {} activity events ({} unread).",
                counts["captured_outputs"], content.check_bytes, counts["activity_inbox"], content.unread_checks,
            ));
        }
        if !before.chat.record["chatRelation"].is_null() {
            summary.push_str("\nOnly this branch will be removed. The parent chat stays unchanged.");
        }
        if !content.images.is_empty() || content.annotations + content.files + content.snapshots > 0 {
            summary.push_str(&format!(
                "\nAlso removes links to {} saved images, {} page notes, {} file references and {} saved excerpts. Original project files and saved image files remain on disk.",
                content.images.len(),content.annotations,content.files,content.snapshots));
        }
        if Instant::now() >= deadline { return Err(UNAVAILABLE.into()); }
        Ok(Self {
            roots, target, workspace, selected, database, stamp, epoch, before, summary,
            expires: Instant::now() + Duration::from_secs(600),
            used: AtomicBool::new(false),
        })
    }

    pub fn summary(&self) -> &str { &self.summary }

    pub fn confirm(&self, deadline: Instant) -> std::result::Result<(), String> {
        self.confirm_current(deadline, || true)
    }

    pub fn confirm_current(
        &self,
        deadline: Instant,
        current: impl Fn() -> bool,
    ) -> std::result::Result<(), String> {
        let cutoff = deadline.min(self.expires);
        if self.used.swap(true, Ordering::AcqRel) || !current() || Instant::now() >= cutoff {
            return Err("This deletion review is no longer current. Search and review the chat again.".into());
        }
        let _exclusive = super::super::super::exec_turn::offline_slot(&self.roots).map_err(display)?;
        let verify_folders = || -> Result<()> {
            self.roots.check_project_workspace(&self.workspace)?;
            if let Some(selected) = &self.selected { self.roots.check_project_workspace(selected)?; }
            Ok(())
        };
        let verify = || -> Result<()> {
            if !current() || Instant::now() >= cutoff { return Err(Stale); }
            idle(&self.roots)?;
            verify_folders()
        };
        verify().map_err(display)?;
        let (post, committed_epoch) = commit_closed(
            &self.roots, self.database, &self.stamp, self.epoch, cutoff,
            |db| {
                if snapshot(db, &self.target, cutoff)? != self.before { return Err(Stale); }
                verify()?;
                remove(db, &self.target, &self.before)
            },
            verify,
        ).map_err(display)?;
        let (actual, _, epoch, ()) = read_closed_db(&self.roots, deadline, |db|
            verify_absent(db, &self.target, &self.before.project_raw, &post)
        ).map_err(|_| UNKNOWN)?;
        if actual != self.database || epoch != committed_epoch || verify_folders().is_err() {
            return Err(UNKNOWN.into());
        }
        Ok(())
    }
}

#[cfg(feature = "standalone-image")]
impl UnarchivedChatRemovalReview {
    pub fn prepare(
        profile: Arc<OrdinaryProfile>, project_id: &str, task_id: &str, project_name: &str,
        title: &str, updated_at: &str, deletion_revision: &str, deadline: Instant,
    ) -> std::result::Result<Self, String> {
        ArchivedChatRemovalReview::prepare_bound(profile, project_id, task_id, project_name,
            title, updated_at, deletion_revision, false, deadline).map(Self)
    }

    pub fn summary(&self) -> &str { self.0.summary() }

    pub fn confirm(self, deadline: Instant) -> std::result::Result<(), String> {
        self.0.confirm(deadline)
    }
}
