//! A derived, explicitly detached Code candidate. Never a workspace restore.
//! The transaction owner authenticates the immutable SQLite/asset inputs and
//! owns destination directories/files. This helper opens no pathname, follows
//! no legacy root and grants no activation or migration authority.
use super::{inventory::qualify_snapshot, StorageError};
#[path = "local_migration_chat_annotations.rs"]
mod chat_annotations;
#[path = "local_migration_chat_files.rs"]
mod chat_files;
#[path = "local_migration_chat_index.rs"]
mod chat_index;
#[path = "local_migration_import_attachments.rs"]
pub(crate) mod import_attachments;
#[path = "portable_code_source.rs"]
pub(crate) mod portable_code_source;
use import_attachments::ArchiveBudget;
use musebench_core::storage::StoreId;
use rusqlite::{types::ValueRef, Connection};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    io::{Seek, SeekFrom, Write},
    sync::Arc,
    time::{Duration, Instant},
};

type Result<T> = std::result::Result<T, StorageError>;
const MAX_IMAGE: usize = 64 * 1024 * 1024;
const MAX_JSON: usize = 32 * 1024 * 1024;
const MAX_ROW: usize = 2 * 1024 * 1024;
const MAX_ROWS: usize = 100_000;
const MAX_ASSETS: usize = 96 * 1024 * 1024;
const MAX_FILE: usize = 2 * 1024 * 1024;
const MODE: &str = "detached-code-conversations-and-drafts-v1";

/// Explicit user choice; a caller cannot interpret this output as full Code or
/// full external-workspace migration. Original snapshot bytes stay untouched.
#[derive(Clone, Copy)]
pub enum CodeMigrationChoice {
    DetachedConversationsAndDrafts,
    DetachedConversationsDraftsAndPausedTemplates,
}

/// This is a description, not directory authority. The transaction must retain
/// actual newly allocated managed directory handles and verify this exact map.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeProjectRootMapping {
    pub project_id: String,
    pub source_root: String,
    pub destination_root: String,
}
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeAssetReceipt {
    pub path: String,
    pub sha256: String,
    pub bytes: u64,
}
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DetachedCodeReceipt {
    pub mode: &'static str,
    pub source_sha256: String,
    pub candidate_sha256: String,
    pub projects: usize,
    pub tasks: usize,
    pub history_rows: usize,
    pub imported_conversations: usize,
    #[serde(skip_serializing_if = "is_zero")]
    pub imported_attachment_count: usize,
    #[serde(skip_serializing_if = "is_zero")]
    pub imported_attachment_bytes: usize,
    pub drafts: usize,
    pub mapped_roots: Vec<CodeProjectRootMapping>,
    pub required_assets: Vec<CodeAssetReceipt>,
    pub required_store_ids: Vec<String>,
    pub captured_draft_files: usize,
    pub historical_external_file_references: usize,
    #[serde(skip_serializing_if = "is_zero")]
    pub recovered_journal_files: usize,
    #[serde(skip_serializing_if = "chat_files::JournalOmissions::is_empty")]
    journal_omissions: chat_files::JournalOmissions,
    pub unavailable_binary_snapshots: usize,
    pub invalidated_checks: usize,
    pub omitted_schedules: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub paused_schedule_templates: Option<usize>,
    pub workspace_restored: bool,
    pub requires_managed_root_binding: bool,
    pub requires_original_owner_reopen: bool,
}
/// Captured bytes for one current or parked draft attachment, never guessed workspace
/// files. Copy only below the mapped project directory through held handles.
pub struct CapturedCodeDraftFile {
    pub project_id: String,
    pub relative_path: String,
    pub sha256: String,
    bytes: Vec<u8>,
}
impl CapturedCodeDraftFile {
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
}
pub struct DetachedCodeCandidate {
    image: Vec<u8>,
    pub(super) eligible_schedule_templates: usize,
    pub receipt: DetachedCodeReceipt,
    pub draft_files: Vec<CapturedCodeDraftFile>,
}
impl DetachedCodeCandidate {
    pub fn image(&self) -> &[u8] {
        &self.image
    }
    /// Only a caller-retained, new empty destination mainfile is accepted. A
    /// successful write is not a profile activation or original-reader receipt.
    pub fn write_candidate(&self, destination: &mut File) -> Result<()> {
        if !destination
            .metadata()
            .map_err(|_| StorageError("IO"))?
            .is_file()
        {
            return Err(StorageError("INVALID"));
        }
        if destination
            .metadata()
            .map_err(|_| StorageError("IO"))?
            .len()
            != 0
        {
            return Err(StorageError("CONFLICT"));
        }
        write_candidate_image(destination, &self.image, |file| file.sync_all())
    }
}
fn write_candidate_image<W: Write + Seek>(
    destination: &mut W,
    image: &[u8],
    sync: impl FnOnce(&mut W) -> std::io::Result<()>,
) -> Result<()> {
    destination.seek(SeekFrom::Start(0)).map_err(|_| StorageError("IO"))?;
    destination.write_all(image).map_err(|_| StorageError("IO"))?;
    sync(destination).map_err(|_| StorageError("IO"))
}

#[cfg(test)]
mod candidate_write_failure_tests {
    use super::*;
    use std::io::{self, Cursor};

    struct FailingWrite { bytes: Cursor<Vec<u8>>, remaining: usize }
    impl Write for FailingWrite {
        fn write(&mut self, data: &[u8]) -> io::Result<usize> {
            if self.remaining == 0 { return Err(io::ErrorKind::Other.into()); }
            let take = data.len().min(self.remaining);
            let wrote = self.bytes.write(&data[..take])?;
            self.remaining -= wrote;
            Ok(wrote)
        }
        fn flush(&mut self) -> io::Result<()> { Ok(()) }
    }
    impl Seek for FailingWrite {
        fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> { self.bytes.seek(pos) }
    }

    #[test]
    fn candidate_write_and_sync_failures_are_not_success() {
        let mut partial = FailingWrite { bytes: Cursor::new(Vec::new()), remaining: 2 };
        let mut synced = false;
        let err = write_candidate_image(&mut partial, b"candidate", |_| { synced = true; Ok(()) });
        assert!(err.is_err());
        assert!(!synced);
        assert_eq!(partial.bytes.get_ref(), b"ca");

        let mut complete = Cursor::new(Vec::new());
        let err = write_candidate_image(&mut complete, b"candidate", |_| Err(io::ErrorKind::Other.into()));
        assert!(err.is_err());
        assert_eq!(complete.get_ref(), b"candidate");
    }
}
fn fail<T>(code: &'static str) -> Result<T> {
    Err(StorageError(code))
}
fn is_zero(value: &usize) -> bool { *value == 0 }
fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn hash_id(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}
fn ident(value: &str) -> bool {
    !value.is_empty() && value.len() <= 200 && !value.chars().any(char::is_control)
}
fn absolute_root(value: &str) -> bool {
    let normalized = value.replace('\\', "/");
    !value.contains('\0')
        && value.len() <= 32768
        && normalized.len() > 3
        && (normalized.starts_with('/') && !normalized.starts_with("//")
            || normalized.as_bytes().get(1) == Some(&b':')
                && normalized.as_bytes()[0].is_ascii_alphabetic()
                && normalized.as_bytes().get(2) == Some(&b'/'))
        && normalized.split('/').skip(1).all(|s| s != ".." && s != ".")
}
fn relative_file(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 4096
        && value.split('/').count() <= 32
        && value.split('/').all(|part| {
            let stem = part.split('.').next().unwrap_or("").to_ascii_uppercase();
            !part.is_empty()
                && part != "."
                && part != ".."
                && !part.ends_with(['.', ' '])
                && !part.contains(['\\', ':', '\0'])
                && !part.chars().any(char::is_control)
                && !matches!(
                    part.to_ascii_lowercase().as_str(),
                    ".git" | ".ssh" | ".aws" | ".azure" | ".gnupg" | ".credentials" | ".secrets"
                )
                && !matches!(
                    stem.as_str(),
                    "CON"
                        | "PRN"
                        | "AUX"
                        | "NUL"
                        | "COM1"
                        | "COM2"
                        | "COM3"
                        | "COM4"
                        | "COM5"
                        | "COM6"
                        | "COM7"
                        | "COM8"
                        | "COM9"
                        | "LPT1"
                        | "LPT2"
                        | "LPT3"
                        | "LPT4"
                        | "LPT5"
                        | "LPT6"
                        | "LPT7"
                        | "LPT8"
                        | "LPT9"
                )
        })
}
struct Budget {
    deadline: Instant,
    json: usize,
    rows: usize,
}
impl Budget {
    fn check(&self) -> Result<()> {
        if Instant::now() >= self.deadline {
            fail("CANCELLED")
        } else {
            Ok(())
        }
    }
    fn parse(&mut self, bytes: &[u8]) -> Result<Value> {
        self.check()?;
        self.rows += 1;
        self.json = self
            .json
            .checked_add(bytes.len())
            .ok_or(StorageError("UNSUPPORTED"))?;
        if self.rows > MAX_ROWS || bytes.len() > MAX_ROW || self.json > MAX_JSON {
            return fail("UNSUPPORTED");
        }
        serde_json::from_slice(bytes).map_err(|_| StorageError("CORRUPT"))
    }
}
fn exists(db: &Connection, table: &str) -> Result<bool> {
    db.query_row(
        "SELECT count(*) FROM sqlite_schema WHERE type='table' AND name=?",
        [table],
        |r| r.get::<_, i64>(0),
    )
    .map(|n| n == 1)
    .map_err(|_| StorageError("CORRUPT"))
}
fn rows(db: &Connection, table: &str, key: &str, b: &mut Budget) -> Result<Vec<(String, Value)>> {
    if !exists(db, table)? {
        return Ok(vec![]);
    }
    let mut query = db
        .prepare(&format!("SELECT {key},json FROM {table} ORDER BY rowid"))
        .map_err(|_| StorageError("CORRUPT"))?;
    let mut cursor = query.query([]).map_err(|_| StorageError("CORRUPT"))?;
    let mut result = Vec::new();
    while let Some(row) = cursor.next().map_err(|_| StorageError("CORRUPT"))? {
        let (ValueRef::Text(id), ValueRef::Text(bytes)) = (
            row.get_ref(0).map_err(|_| StorageError("CORRUPT"))?,
            row.get_ref(1).map_err(|_| StorageError("CORRUPT"))?,
        ) else {
            return fail("CORRUPT");
        };
        let id = std::str::from_utf8(id)
            .map_err(|_| StorageError("CORRUPT"))?
            .to_owned();
        if id.len() > 4096 || id.contains('\0') {
            return fail("UNSUPPORTED");
        }
        let value = b.parse(bytes)?;
        if matches!(table, "code_drafts" | "saved_prompts") {
            chat_annotations::check_record(db, bytes)?;
        }
        result.push((id, value));
    }
    Ok(result)
}
fn write_json(db: &Connection, table: &str, key: &str, id: &str, value: &Value) -> Result<()> {
    let json = serde_json::to_string(value).map_err(|_| StorageError("CORRUPT"))?;
    let changed = db.execute(
        &format!("UPDATE {table} SET json=? WHERE {key}=?"),
        [json.as_str(), id],
    )
    .map_err(|_| StorageError("IO"))?;
    if changed != 1 {
        return fail("CONFLICT");
    }
    Ok(())
}
struct Assets<'a, F> {
    inventory: BTreeMap<String, &'a CodeAssetReceipt>,
    required: BTreeMap<String, CodeAssetReceipt>,
    reader: F,
    cache: BTreeMap<String, Arc<Vec<u8>>>,
    deadline: Instant,
    read_bytes: usize,
    binary: usize,
    historical: usize,
}
impl<F: FnMut(&CodeAssetReceipt) -> Result<Vec<u8>>> Assets<'_, F> {
    fn get(
        &mut self,
        path: &str,
        expected_hash: &str,
        expected_size: Option<u64>,
    ) -> Result<Arc<Vec<u8>>> {
        if Instant::now() >= self.deadline {
            return fail("CANCELLED");
        }
        let item = *self
            .inventory
            .get(path)
            .ok_or(StorageError("UNSUPPORTED"))?;
        if item.sha256 != expected_hash || expected_size.is_some_and(|size| size != item.bytes) {
            return fail("CORRUPT");
        }
        if let Some(bytes) = self.cache.get(path) {
            return Ok(Arc::clone(bytes));
        }
        self.read_bytes = self
            .read_bytes
            .checked_add(
                item.bytes
                    .try_into()
                    .map_err(|_| StorageError("UNSUPPORTED"))?,
            )
            .ok_or(StorageError("UNSUPPORTED"))?;
        if self.read_bytes > MAX_ASSETS {
            return fail("UNSUPPORTED");
        }
        let bytes = (self.reader)(item)?;
        if bytes.len() as u64 != item.bytes || hash(&bytes) != item.sha256 {
            return fail("CORRUPT");
        }
        let bytes = Arc::new(bytes);
        self.cache.insert(path.into(), Arc::clone(&bytes));
        self.required.insert(path.into(), item.clone());
        Ok(bytes)
    }
    fn inspect(&mut self, value: &Value, project: &str, depth: usize) -> Result<()> {
        if Instant::now() >= self.deadline {
            return fail("CANCELLED");
        }
        if depth > 64 {
            return fail("UNSUPPORTED");
        }
        match value {
            Value::Array(items) => {
                for item in items {
                    self.inspect(item, project, depth + 1)?;
                }
            }
            Value::Object(fields) => {
                if let Some(object) = fields.get("object").and_then(Value::as_str) {
                    if fields.contains_key("hash") || fields.contains_key("size") {
                        let id = fields
                            .get("hash")
                            .and_then(Value::as_str)
                            .ok_or(StorageError("CORRUPT"))?;
                        let size = fields
                            .get("size")
                            .and_then(Value::as_u64)
                            .ok_or(StorageError("CORRUPT"))?;
                        if !hash_id(id)
                            || object != id
                            || fields.get("binary") == Some(&Value::Bool(true))
                        {
                            return fail("CORRUPT");
                        }
                        let bytes = self.get(&format!("source-objects/{id}"), id, Some(size))?;
                        std::str::from_utf8(&bytes).map_err(|_| StorageError("CORRUPT"))?;
                    }
                } else if fields.get("binary") == Some(&Value::Bool(true))
                    && fields.contains_key("hash")
                {
                    self.binary += 1;
                }
                if let (Some(id), Some(mime), Some(size)) = (
                    fields.get("id").and_then(Value::as_str),
                    fields.get("mime").and_then(Value::as_str),
                    fields.get("bytes").and_then(Value::as_u64),
                ) {
                    let extension = match mime {
                        "image/png" => "png",
                        "image/jpeg" => "jpg",
                        "image/webp" => "webp",
                        _ => return fail("UNSUPPORTED"),
                    };
                    if !hash_id(id) || size > 8 * 1024 * 1024 {
                        return fail("CORRUPT");
                    }
                    let bytes = self.get(
                        &format!("code-images/{}/{id}.{extension}", hash(project.as_bytes())),
                        id,
                        Some(size),
                    )?;
                    let actual = if bytes.starts_with(&[137, 80, 78, 71, 13, 10, 26, 10]) {
                        "image/png"
                    } else if bytes.starts_with(&[255, 216, 255]) {
                        "image/jpeg"
                    } else if bytes.get(..4) == Some(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
                        "image/webp"
                    } else {
                        return fail("CORRUPT");
                    };
                    if actual != mime {
                        return fail("CORRUPT");
                    }
                }
                if let Some(Value::Array(files)) = fields.get("files") {
                    self.historical += files.iter().filter(|f| f.get("path").is_some()).count();
                }
                for v in fields.values() {
                    self.inspect(v, project, depth + 1)?;
                }
            }
            _ => {}
        }
        Ok(())
    }
}
fn invalidate_check(check: &mut Value, count: &mut usize) {
    if let Some(record) = check.as_object_mut() {
        if let Some(original) = record.get("status").cloned() {
            record.insert("migrationOriginalStatus".into(), original);
            record.insert("status".into(), json!("stale"));
            *count += 1;
        }
    }
}
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeSourceProject {
    pub project_id: String,
    pub name: String,
    pub source_root: String,
}
/// Bounded descriptive preview. A successful preview is not Code availability,
/// a retained root mapping, or permission to read any external project path.
pub fn detached_code_projects(source: &[u8], deadline: Instant) -> Result<Vec<CodeSourceProject>> {
    if Instant::now() >= deadline {
        return fail("CANCELLED");
    }
    if source.len() < 100 || source.len() > MAX_IMAGE || &source[..16] != b"SQLite format 3\0" {
        return fail("UNSUPPORTED");
    }
    let mut image = source.to_vec();
    if image[18..20] == [2, 2] {
        image[18] = 1;
        image[19] = 1;
    }
    let mut db = Connection::open_in_memory().map_err(|_| StorageError("IO"))?;
    db.deserialize_read_exact("main", image.as_slice(), image.len(), true)
        .map_err(|_| StorageError("CORRUPT"))?;
    db.execute_batch("PRAGMA query_only=ON; PRAGMA trusted_schema=OFF; PRAGMA temp_store=MEMORY")
        .map_err(|_| StorageError("CORRUPT"))?;
    if !qualify_snapshot(&db, StoreId::Controller)? {
        return fail("UNSUPPORTED");
    }
    let mut budget = Budget {
        deadline: deadline.min(Instant::now() + Duration::from_secs(30)),
        rows: 0,
        json: 0,
    };
    let bytes: Vec<u8> = db
        .query_row("SELECT CAST(json AS BLOB) FROM app WHERE id=1", [], |r| {
            r.get(0)
        })
        .map_err(|_| StorageError("CORRUPT"))?;
    let app = budget.parse(&bytes)?;
    let stored = rows(&db, "projects", "id", &mut budget)?;
    let projects = app
        .get("projects")
        .and_then(Value::as_array)
        .ok_or(StorageError("UNSUPPORTED"))?;
    if projects.len() > 256 || projects.len() != stored.len() {
        return fail("UNSUPPORTED");
    }
    let mut seen = BTreeSet::new();
    let mut result = Vec::new();
    for p in projects {
        let id = p
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| ident(s))
            .ok_or(StorageError("CORRUPT"))?;
        let name = p
            .get("name")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty() && s.len() <= 4096 && !s.contains('\0'))
            .ok_or(StorageError("UNSUPPORTED"))?;
        let root = p
            .get("root")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty() && s.len() <= 32768 && !s.contains('\0'))
            .ok_or(StorageError("UNSUPPORTED"))?;
        if !seen.insert(id) || !stored.iter().any(|(key, row)| key == id && row == p) {
            return fail("CONFLICT");
        }
        result.push(CodeSourceProject {
            project_id: id.into(),
            name: name.into(),
            source_root: root.into(),
        });
    }
    budget.check()?;
    Ok(result)
}
fn keep(value: &Value, fields: &[&str]) -> Value {
    Value::Object(
        fields
            .iter()
            .filter_map(|key| value.get(*key).map(|v| ((*key).into(), v.clone())))
            .collect(),
    )
}
fn detach_message(message: &Value) -> Value {
    let mut retained = keep(
        message,
        &[
            "id",
            "role",
            "text",
            "at",
            "outcome",
            "files",
            "images",
            "annotations",
            "sources",
        ],
    );
    for key in ["contextTruncated", "captureTruncated"] {
        if let Some(flag) = message[key].as_bool() {
            retained[key] = Value::Bool(flag);
        }
    }
    retained
}
fn detach_task(task: &mut Value, root: &str, count: &mut usize) -> Result<()> {
    let had_native_session = task.get("nativeSession").is_some_and(|v| !v.is_null());
    *task = keep(
        task,
        &[
            "id",
            "projectId",
            "title",
            "createdAt",
            "updatedAt",
            "request",
            "requestOrigin",
            "mode",
            "plan",
            "criteria",
            "baselineRevision",
            "revision",
            "changes",
            "messages",
            "runs",
            "promptQueue",
            "check",
            "checkReceipts",
            "validationRun",
            "pinned",
            "archived",
            "archivedAt",
            "chatRelation",
            "forkedFrom",
            "goal",
        ],
    );
    chat_index::detach_lineage(task)?;
    let object = task.as_object_mut().ok_or(StorageError("CORRUPT"))?;
    if object.get("promptQueue").is_some_and(|v| !v.is_array()) {
        return fail("UNSUPPORTED");
    }
    object.insert("localMigration".into(),json!({"mode":MODE,"originalProjectRoot":root,"hadNativeSession":had_native_session,"workspaceRestored":false,"executionMetadataRetained":false}));
    if let Some(messages) = object.get_mut("messages").and_then(Value::as_array_mut) {
        for message in messages {
            *message = detach_message(message);
        }
    }
    if let Some(queue) = object.get_mut("promptQueue").and_then(Value::as_array_mut) {
        for prompt in queue {
            let unknown = prompt
                .get("delivery")
                .and_then(Value::as_str)
                .is_some_and(|s| matches!(s, "sending" | "unknown"));
            *prompt = keep(
                prompt,
                &[
                    "id",
                    "text",
                    "files",
                    "images",
                    "annotations",
                    "mode",
                    "at",
                    "revision",
                ],
            );
            prompt["enabled"] = json!(false);
            if unknown {
                prompt["delivery"] = json!("unknown");
            }
        }
    }
    if let Some(runs) = object.get_mut("runs").and_then(Value::as_array_mut) {
        for run in runs {
            *run = keep(
                run,
                &[
                    "id",
                    "promptId",
                    "prompt",
                    "status",
                    "startedAt",
                    "endedAt",
                    "reason",
                    "visuals",
                    "visualsTruncated",
                    "truncated",
                ],
            );
            if run
                .get("status")
                .and_then(Value::as_str)
                .is_some_and(|s| matches!(s, "working" | "waiting" | "queued"))
            {
                run["status"] = json!("interrupted");
            }
            run["runId"] = Value::Null;
            run["ownedRunIds"] = json!([]);
            run["activities"] = json!([]);
        }
    }
    object.insert("nativeSession".into(), Value::Null);
    object.insert("queuePaused".into(), json!(true));
    let queue_hold = object
        .get("promptQueue")
        .and_then(Value::as_array)
        .is_some_and(|a| !a.is_empty());
    object.insert("queueHold".into(), json!(queue_hold));
    for name in ["acceptedRevision", "previewRevision"] {
        object.insert(name.into(), Value::Null);
    }
    for name in ["planApproved", "runtimeComplete"] {
        object.insert(name.into(), json!(false));
    }
    if let Some(goal) = object.get_mut("goal").filter(|v| !v.is_null()) {
        *goal = keep(goal, &["objective", "acceptance", "createdAt", "updatedAt"]);
        goal["status"] = json!("paused");
    }
    if let Some(check) = object.get_mut("check") {
        invalidate_check(check, count);
    }
    if let Some(checks) = object
        .get_mut("checkReceipts")
        .and_then(Value::as_array_mut)
    {
        for check in checks {
            invalidate_check(check, count);
        }
    }
    if let Some(validation) = object
        .get_mut("validationRun")
        .and_then(Value::as_object_mut)
    {
        let original = validation.get("status").cloned().unwrap_or(Value::Null);
        validation.insert("migrationOriginalStatus".into(), original);
        validation.insert("status".into(), json!("stale"));
    }
    Ok(())
}

// A schedule belongs to a project. Its run IDs and task links belong to prior
// occurrences and must never confer ownership on a new schedule.
fn paused_templates(
    db: &Connection,
    budget: &mut Budget,
    mappings: &BTreeMap<String, &CodeProjectRootMapping>,
    count: usize,
) -> Result<Vec<(String, String, String)>> {
    use musebench_core::schedules_protocol::{valid_schedule_spec, ScheduleSpec};
    if count > 50 {
        return fail("UNSUPPORTED");
    }
    let timestamp = |s: &str| -> Result<bool> {
        if s.len() != 24 || !s.ends_with('Z') || s < "1970" {
            return Ok(false);
        }
        db.query_row("SELECT strftime('%Y-%m-%dT%H:%M:%fZ',?1) IS ?1", [s], |r| r.get(0))
            .map_err(|_| StorageError("CORRUPT"))
    };
    let mut templates = Vec::new();
    for (id, row) in rows(db, "code_schedules", "id", budget)? {
        if !ident(&id) || row["id"] != id
            || !row["revision"].as_u64().is_some_and(|n| (1..9_007_199_254_740_991).contains(&n))
            || !row["enabled"].is_boolean()
            || row.get("active") != Some(&Value::Null)
            || !row["attempts"].as_u64().is_some_and(|n| n <= 100)
            || !row["history"].as_array().is_some_and(|list| list.len() <= 30)
        {
            continue;
        }
        let Ok(mut spec) = serde_json::from_value::<ScheduleSpec>(row["spec"].clone()) else {
            continue;
        };
        let Some(created) = row["createdAt"].as_str() else { continue };
        if !valid_schedule_spec(&spec) || spec.project_id.contains(':')
            || !timestamp(&spec.start_at)? || !timestamp(created)?
        {
            continue;
        }
        let Some(mapping) = mappings.get(&spec.project_id) else { continue };
        if row["root"] != mapping.source_root {
            continue;
        }
        if mapping.destination_root.encode_utf16().count() > 4096 {
            return fail("UNSUPPORTED");
        }
        spec.full_access = false;
        spec.run_options.approval = "ask".into();
        spec.run_options.model = None;
        let key = format!("template-{}", hash(&serde_json::to_vec(&(&spec.project_id, &id))
            .map_err(|_| StorageError("INVALID"))?));
        // A destination folder identity can only be bound after publication,
        // when the user reviews and saves this template in that workspace.
        let raw = json!({
            "id": key, "revision": 1, "spec": spec, "root": mapping.destination_root,
            "rootIdentity": null, "enabled": false, "nextAt": null, "attempts": 0,
            "active": null, "history": [], "outcomes": 0, "historyTruncated": false,
            "reason": "Imported paused. Review the new project folder and choose a future start time.",
            "createdAt": created
        }).to_string();
        if raw.len() > 262144 {
            return fail("UNSUPPORTED");
        }
        templates.push((spec.project_id, key, raw));
    }
    Ok(templates)
}

/// Resolve an attachment from a current draft or a parked prompt. A named
/// managed object must verify exactly. Only the same indexed task's bound
/// inline baseline can serve as fallback; project-level drafts cannot borrow
/// another chat's files.
fn materialize_prompt_files<F>(
    db: &Connection,
    key: &str,
    project: &str,
    prompt: &Value,
    indexed: &BTreeSet<String>,
    assets: &mut Assets<'_, F>,
    budget: &Budget,
    materialized: &mut BTreeMap<(String, String), CapturedCodeDraftFile>,
    materialized_bytes: &mut usize,
) -> Result<()>
where F: FnMut(&CodeAssetReceipt) -> Result<Vec<u8>>,
{
    let Some(files) = prompt.get("files") else { return Ok(()); };
    let mut inline = None;
    let files = files.as_array().filter(|v| v.len() <= 8).ok_or(StorageError("UNSUPPORTED"))?;
    for file in files {
        budget.check()?;
        let path = file["path"].as_str().filter(|p| chat_files::safe_path(p))
            .ok_or(StorageError("UNSUPPORTED"))?;
        let id = file["hash"].as_str().filter(|h| hash_id(h))
            .ok_or(StorageError("CORRUPT"))?;
        let object = format!("source-objects/{id}");
        let bytes = if assets.inventory.contains_key(&object) {
            assets.get(&object, id, None)?
        } else {
            let task = key.strip_prefix(project).and_then(|suffix| suffix.strip_prefix(':'))
                .filter(|id| indexed.contains(*id)).ok_or(StorageError("UNSUPPORTED"))?;
            if file.as_object().is_none_or(|row| row.len() != 2) {
                return fail("UNSUPPORTED");
            }
            if inline.is_none() {
                inline = Some(chat_files::BoundBaseline::read(db, project, task, budget)?);
            }
            Arc::new(inline.as_ref().ok_or(StorageError("CORRUPT"))?.bytes(path, id)?)
        };
        if bytes.len() > MAX_FILE || std::str::from_utf8(&bytes).is_err() || bytes.contains(&0) {
            return fail("UNSUPPORTED");
        }
        let key = (project.to_owned(), path.to_lowercase());
        if let Some(old) = materialized.get(&key) {
            if old.relative_path != path || old.sha256 != id {
                return fail("CONFLICT");
            }
        } else {
            *materialized_bytes = (*materialized_bytes).checked_add(bytes.len())
                .ok_or(StorageError("UNSUPPORTED"))?;
            if *materialized_bytes > MAX_ASSETS || materialized.len() >= 10_000 {
                return fail("UNSUPPORTED");
            }
            materialized.insert(key, CapturedCodeDraftFile {
                project_id: project.to_owned(),
                relative_path: path.into(),
                sha256: id.into(),
                bytes: (*bytes).clone(),
            });
        }
    }
    Ok(())
}
/// The only supported local Code conversion. `read_asset` must read the exact
/// caller-authenticated asset through its retained source handle. Every returned
/// byte is independently checked here; no pathname is opened by this module.
pub fn prepare_detached_code<F>(
    source: &[u8],
    choice: CodeMigrationChoice,
    mappings: &[CodeProjectRootMapping],
    asset_inventory: &[CodeAssetReceipt],
    mut read_asset: F,
    deadline: Instant,
) -> Result<DetachedCodeCandidate>
where
    F: FnMut(&CodeAssetReceipt) -> Result<Vec<u8>>,
{
    if source.len() < 100 || source.len() > MAX_IMAGE || &source[..16] != b"SQLite format 3\0" {
        return fail("UNSUPPORTED");
    }
    let deadline = deadline.min(Instant::now() + Duration::from_secs(30));
    let mut budget = Budget {
        deadline,
        json: 0,
        rows: 0,
    };
    budget.check()?;
    let mut image = source.to_vec();
    if image[18..20] == [2, 2] {
        image[18] = 1;
        image[19] = 1;
    }
    let mut db = Connection::open_in_memory().map_err(|_| StorageError("IO"))?;
    db.deserialize_read_exact("main", image.as_slice(), image.len(), false)
        .map_err(|_| StorageError("CORRUPT"))?;
    db.execute_batch(
        "PRAGMA trusted_schema=OFF; PRAGMA temp_store=MEMORY; PRAGMA secure_delete=ON",
    )
    .map_err(|_| StorageError("CORRUPT"))?;
    if !qualify_snapshot(&db, StoreId::Controller)? {
        return fail("UNSUPPORTED");
    }
    if db
        .query_row("PRAGMA integrity_check(1)", [], |r| r.get::<_, String>(0))
        .map_err(|_| StorageError("CORRUPT"))?
        != "ok"
    {
        return fail("CORRUPT");
    }
    let app_bytes: Vec<u8> = db
        .query_row("SELECT CAST(json AS BLOB) FROM app WHERE id=1", [], |r| {
            r.get(0)
        })
        .map_err(|_| StorageError("CORRUPT"))?;
    let original_app = budget.parse(&app_bytes)?;
    let mut app = keep(&original_app, &["projects", "activeProject", "drafts"]);
    let stored_projects = rows(&db, "projects", "id", &mut budget)?;
    let mut tasks = rows(&db, "tasks", "id", &mut budget)?;
    let mut projects = app
        .get("projects")
        .and_then(Value::as_array)
        .ok_or(StorageError("UNSUPPORTED"))?
        .clone();
    let mut map = BTreeMap::new();
    let mut destinations = BTreeSet::new();
    for m in mappings {
        if !ident(&m.project_id)
            || m.source_root.is_empty()
            || m.source_root.len() > 32768
            || m.source_root.contains('\0')
            || !absolute_root(&m.destination_root)
            || m.source_root
                .replace('\\', "/")
                .eq_ignore_ascii_case(&m.destination_root.replace('\\', "/"))
            || !destinations.insert(m.destination_root.replace('\\', "/").to_lowercase())
            || map.insert(m.project_id.clone(), m).is_some()
        {
            return fail("INVALID");
        }
    }
    for left in &destinations {
        for right in &destinations {
            if left != right && right.starts_with(&(left.trim_end_matches('/').to_owned() + "/")) {
                return fail("INVALID");
            }
        }
    }
    if mappings.len() != projects.len()
        || stored_projects.len() != projects.len()
        || projects.len() > 256
    {
        return fail("UNSUPPORTED");
    }
    let mut project_ids = BTreeSet::new();
    for p in &mut projects {
        let id = p
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| ident(s))
            .ok_or(StorageError("CORRUPT"))?
            .to_owned();
        let m = *map.get(&id).ok_or(StorageError("UNSUPPORTED"))?;
        if !project_ids.insert(id.clone())
            || p.get("root").and_then(Value::as_str) != Some(m.source_root.as_str())
            || !stored_projects
                .iter()
                .any(|(key, row)| key == &id && row == p)
        {
            return fail("CONFLICT");
        }
        let old_name = p
            .get("name")
            .and_then(Value::as_str)
            .ok_or(StorageError("CORRUPT"))?
            .to_owned();
        let had_worktree = p.get("worktree").is_some_and(|v| !v.is_null());
        // Older snapshots may not have passed through the portable exporter.
        // Preserve lesson text without trusting a prior checkout's approvals.
        let lessons = portable_code_source::detached_lessons(p)?;
        *p = keep(
            p,
            &[
                "id",
                "name",
                "root",
                "instructions",
                "createdAt",
                "updatedAt",
            ],
        );
        if let Some(lessons) = lessons { p["lessons"] = lessons; }
        p["name"] = json!(format!("{old_name} (recovered conversations)"));
        p["root"] = json!(m.destination_root);
        p["scripts"] = json!({});
        p["demo"] = json!(false);
        p["localMigration"] = json!({"mode":MODE,"originalRoot":m.source_root,"originalName":old_name,"hadWorktree":had_worktree,"workspaceRestored":false});
    }
    let mut task_projects = BTreeMap::new();
    let mut owners = BTreeMap::new();
    for p in &project_ids {
        owners.insert(format!("{p}:new"), p.clone());
    }
    for (id, task) in &tasks {
        let project = task
            .get("projectId")
            .and_then(Value::as_str)
            .ok_or(StorageError("CORRUPT"))?;
        if !ident(id)
            || task.get("id").and_then(Value::as_str) != Some(id.as_str())
            || !project_ids.contains(project)
            || task_projects
                .insert(id.clone(), project.to_owned())
                .is_some()
        {
            return fail("CONFLICT");
        }
        if owners.insert(format!("{project}:{id}"), project.into()).is_some() {
            // A draft key must have one unambiguous project and task owner.
            return fail("CONFLICT");
        }
    }
    let mut checks = 0;
    for (id, task) in &mut tasks {
        detach_task(task, &map[&task_projects[id]].source_root, &mut checks)?;
    }
    chat_index::restore(&mut app, &original_app, &tasks, &project_ids, &budget)?;
    let indexed: BTreeSet<_> = app["tasks"].as_array().ok_or(StorageError("CORRUPT"))?
        .iter().filter_map(|entry| entry["id"].as_str().map(str::to_owned)).collect();
    let mut imported_conversations = 0;
    let mut import_budgets = BTreeMap::new();
    let mut imported_metadata = Vec::new();
    if exists(&db, "imported_chats")? {
        let mut q = db
            .prepare("SELECT id,CAST(provenance AS BLOB) FROM imported_chats ORDER BY rowid")
            .map_err(|_| StorageError("CORRUPT"))?;
        let mut cursor = q.query([]).map_err(|_| StorageError("CORRUPT"))?;
        while let Some(row) = cursor.next().map_err(|_| StorageError("CORRUPT"))? {
            let id: String = row.get(0).map_err(|_| StorageError("CORRUPT"))?;
            let metadata: Vec<u8> = row.get(1).map_err(|_| StorageError("CORRUPT"))?;
            let metadata = budget.parse(&metadata)?;
            let metadata = keep(
                &metadata,
                &[
                    "format",
                    "sourceName",
                    "sourceDigest",
                    "importedAt",
                    "messageCount",
                    "omittedMessages",
                    "omittedBlocks",
                ],
            );
            imported_metadata.push((id.clone(), metadata));
            import_budgets.insert(id.clone(), ArchiveBudget::default());
            if !ident(&id) || task_projects.insert(id, String::new()).is_some() {
                return fail("CONFLICT");
            }
            imported_conversations += 1;
        }
    }
    let mut inventory = BTreeMap::new();
    for a in asset_inventory {
        if !relative_file(&a.path)
            || !hash_id(&a.sha256)
            || a.bytes > MAX_ASSETS as u64
            || inventory.insert(a.path.clone(), a).is_some()
        {
            return fail("INVALID");
        }
    }
    let mut assets = Assets {
        inventory,
        required: BTreeMap::new(),
        reader: &mut read_asset,
        cache: BTreeMap::new(),
        deadline,
        read_bytes: 0,
        binary: 0,
        historical: 0,
    };
    for (id, task) in &tasks {
        assets.inspect(task, &task_projects[id], 0)?;
    }
    let mut history_metadata = Vec::new();
    let mut messages = 0usize;
    if exists(&db, "chat_history")? {
        let mut query=db.prepare("SELECT task_id,CAST(metadata AS BLOB),length(CAST(text AS BLOB)),message_id,role FROM chat_history ORDER BY seq").map_err(|_|StorageError("CORRUPT"))?;
        let mut cursor = query.query([]).map_err(|_| StorageError("CORRUPT"))?;
        while let Some(row) = cursor.next().map_err(|_| StorageError("CORRUPT"))? {
            let task: String = row.get(0).map_err(|_| StorageError("CORRUPT"))?;
            let metadata: Vec<u8> = row.get(1).map_err(|_| StorageError("CORRUPT"))?;
            let text_bytes: usize = row
                .get::<_, i64>(2)
                .map_err(|_| StorageError("CORRUPT"))?
                .try_into()
                .map_err(|_| StorageError("UNSUPPORTED"))?;
            budget.json = budget
                .json
                .checked_add(text_bytes)
                .ok_or(StorageError("UNSUPPORTED"))?;
            let original_metadata = budget.parse(&metadata)?;
            let message_id: String = row.get(3).map_err(|_| StorageError("CORRUPT"))?;
            let archived = original_metadata.get("archiveAttachments").is_some()
                || original_metadata.get("archiveDetails").is_some();
            let role: String = row.get(4).map_err(|_| StorageError("CORRUPT"))?;
            if let Some(archive) = import_budgets.get_mut(&task) {
                if archived && (!task.starts_with("import:") || !(8..100).contains(&task.len())
                    || !task[7..].bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.')))
                {
                    return fail("CORRUPT");
                }
                archive.message(&metadata, &original_metadata, &message_id, &role, text_bytes,
                    |sha256,size,mime| {
                        let path = import_attachments::archive_image_path(&task, sha256, mime)?;
                        let bytes = assets.get(&path, sha256, Some(size as u64)).ok()?;
                        Some(bytes.as_ref().clone())
                    })
                    .ok_or(StorageError("CORRUPT"))?;
            } else if archived {
                // These bytes belong exclusively to imported history. A live
                // task cannot turn an arbitrary field into a recoverable file.
                return fail("UNSUPPORTED");
            }
            let mut value = keep(
                &original_metadata,
                &[
                    "id",
                    "role",
                    "at",
                    "outcome",
                    "images",
                    "annotations",
                    "captureTruncated",
                    "archiveAttachments",
                    "archiveDetails",
                ],
            );
            let project = task_projects.get(&task).ok_or(StorageError("CONFLICT"))?;
            if !project.is_empty() {
                chat_files::retain_history(&original_metadata, &mut value, &message_id, &role)?;
            }
            assets.inspect(&value, project, 0)?;
            history_metadata.push((task, message_id, value));
            messages += 1;
        }
    }
    if import_budgets.values().any(|archive| !archive.complete()) {
        return fail("CORRUPT");
    }
    for (table, key, owner) in [
        ("baselines", "task_id", "task_id"),
        ("checkpoints", "id", "task_id"),
        ("run_changes", "run_id", "task_id"),
        ("restore_operations", "id", "task_id"),
    ] {
        if exists(&db, table)? {
            let mut query = db
                .prepare(&format!(
                    "SELECT {owner},CAST(json AS BLOB) FROM {table} ORDER BY rowid"
                ))
                .map_err(|_| StorageError("CORRUPT"))?;
            let mut cursor = query.query([]).map_err(|_| StorageError("CORRUPT"))?;
            while let Some(row) = cursor.next().map_err(|_| StorageError("CORRUPT"))? {
                let task: String = row.get(0).map_err(|_| StorageError("CORRUPT"))?;
                let bytes: Vec<u8> = row.get(1).map_err(|_| StorageError("CORRUPT"))?;
                let value = budget.parse(&bytes)?;
                assets.inspect(
                    &value,
                    task_projects.get(&task).ok_or(StorageError("CONFLICT"))?,
                    0,
                )?;
            }
            let _ = key;
        }
    }
    let drafts = if exists(&db, "code_drafts")? {
        rows(&db, "code_drafts", "draft_key", &mut budget)?
    } else {
        chat_annotations::check_record(&db, &app_bytes)?;
        app.get("drafts")
            .and_then(Value::as_object)
            .map(|d| d.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
            .unwrap_or_default()
    };
    let mut materialized_bytes = 0usize;
    let mut materialized = BTreeMap::<(String, String), CapturedCodeDraftFile>::new();
    for (key, draft) in &drafts {
        let project = owners.get(key).ok_or(StorageError("CONFLICT"))?;
        if draft.as_object().is_none_or(|o| {
            o.keys().any(|k| {
                !matches!(
                    k.as_str(),
                    "text" | "files" | "images" | "annotations" | "mode" | "updatedAt"
                )
            })
        }) {
            return fail("UNSUPPORTED");
        }
        if draft
            .get("text")
            .and_then(Value::as_str)
            .is_none_or(|s| s.encode_utf16().count() > 16000)
            || draft
                .get("mode")
                .is_some_and(|m| !matches!(m.as_str(), Some("chat" | "plan")))
        {
            return fail("UNSUPPORTED");
        }
        chat_annotations::validate(draft)?;
        let historical = assets.historical;
        assets.inspect(draft, project, 0)?;
        assets.historical = historical;
        materialize_prompt_files(
            &db, key, project, draft, &indexed, &mut assets, &budget,
            &mut materialized, &mut materialized_bytes,
        )?;
    }
    for (key, prompt) in rows(&db, "saved_prompts", "owner_key", &mut budget)? {
        let project = owners.get(&key).ok_or(StorageError("CONFLICT"))?;
        if prompt.as_object().is_none_or(|o| {
            o.keys().any(|k| {
                !matches!(
                    k.as_str(),
                    "text" | "files" | "images" | "annotations" | "mode" | "updatedAt"
                )
            })
        }) {
            return fail("UNSUPPORTED");
        }
        chat_annotations::validate(&prompt)?;
        if prompt["text"].as_str().is_none_or(|s| s.encode_utf16().count() > 16000)
            || prompt.get("mode").is_some_and(|v| !matches!(v.as_str(), Some("chat" | "plan")))
        {
            return fail("UNSUPPORTED");
        }
        let historical = assets.historical;
        assets.inspect(&prompt, project, 0)?;
        assets.historical = historical;
        materialize_prompt_files(
            &db, &key, project, &prompt, &indexed, &mut assets, &budget,
            &mut materialized, &mut materialized_bytes,
        )?;
    }
    // A shared fresh project cannot hold two conflicting file versions, or
    // both a file and a directory at the same case-insensitive path.
    let mut directory_spellings = BTreeMap::new();
    for ((project, _), file) in &materialized {
        let mut parent = file.relative_path.as_str();
        while let Some((ancestor, _)) = parent.rsplit_once('/') {
            let key = (project.clone(), ancestor.to_lowercase());
            if materialized.contains_key(&key)
                || directory_spellings.insert(key, ancestor.to_owned()).is_some_and(|old| old != ancestor)
            {
                return fail("CONFLICT");
            }
            parent = ancestor;
        }
    }
    let schedules = if exists(&db, "code_schedules")? {
        db.query_row("SELECT count(*) FROM code_schedules", [], |r| r.get::<_, i64>(0))
            .map_err(|_| StorageError("CORRUPT"))?
            .try_into()
            .map_err(|_| StorageError("UNSUPPORTED"))?
    } else {
        0usize
    };
    let with_templates = matches!(choice, CodeMigrationChoice::DetachedConversationsDraftsAndPausedTemplates);
    // Preview against the same sealed image, without reopening the snapshot
    // or ever attaching an optional schedule to the default candidate.
    let mut templates = if schedules > 0 {
        let mut preview = Budget { deadline, rows: budget.rows, json: budget.json };
        match paused_templates(&db, &mut preview, &map, schedules) {
            Ok(rows) => rows,
            Err(_) if !with_templates => Vec::new(),
            Err(error) => return Err(error),
        }
    } else {
        Vec::new()
    };
    let eligible_schedule_templates = templates.len();
    if !with_templates {
        templates.clear();
    }
    for (project_id, key, _) in &templates {
        let project = projects.iter_mut().find(|p| p["id"] == project_id.as_str())
            .ok_or(StorageError("CONFLICT"))?;
        let ids = &mut project["localMigration"]["pausedScheduleTemplateIds"];
        if ids.is_null() {
            *ids = json!([]);
        }
        ids.as_array_mut().ok_or(StorageError("CONFLICT"))?.push(json!(key));
    }
    if let Some(active) = app.get("activeProject").filter(|v| !v.is_null()) {
        let id = active
            .get("id")
            .and_then(Value::as_str)
            .ok_or(StorageError("CONFLICT"))?;
        let p = projects
            .iter()
            .find(|p| p["id"] == id)
            .ok_or(StorageError("CONFLICT"))?;
        app["activeProject"] = p.clone();
    }
    app["drafts"] = Value::Object(drafts.iter().cloned().collect());
    app["memories"] = json!("");
    app["workflows"] = json!([]);
    app["projects"] = Value::Array(projects.clone());
    app["preview"] = json!({"status":"stopped","url":null,"log":"","script":null});
    app["runtime"] = json!({"status":"unavailable","binary":null,"liveVerified":false});
    app["busy"] = json!(false);
    app["error"] = Value::Null;
    app["localMigration"] = json!({"mode":MODE,"workspaceRestored":false});
    let journal_recovery = chat_files::recover_journal(
        &db, &mut tasks, &mut app, &indexed, &mut history_metadata, &assets.cache, &mut budget,
    )?;
    let app_json = serde_json::to_string(&app).map_err(|_| StorageError("CORRUPT"))?;
    // A detached index must fit the native cold reader's app record limit.
    if app_json.len() > 16 * 1024 * 1024 {
        return fail("UNSUPPORTED");
    }
    budget.check()?;
    db.execute_batch("BEGIN IMMEDIATE")
        .map_err(|_| StorageError("IO"))?;
    for p in &projects {
        write_json(
            &db,
            "projects",
            "id",
            p["id"].as_str().ok_or(StorageError("CORRUPT"))?,
            p,
        )?;
    }
    for (id, task) in &tasks {
        write_json(&db, "tasks", "id", id, task)?;
    }
    for table in [
        "execution_receipts",
        "code_schedules",
        "activity_inbox",
        "analytics_chats",
        "analytics_events",
    ] {
        if exists(&db, table)? {
            db.execute(&format!("DELETE FROM {table}"), [])
                .map_err(|_| StorageError("IO"))?;
        }
    }
    for (_, id, raw) in &templates {
        budget.check()?;
        if db.execute("INSERT INTO code_schedules(id,json) VALUES(?1,?2)", [id, raw])
            .map_err(|_| StorageError("CONFLICT"))? != 1
        {
            return fail("CONFLICT");
        }
    }
    for (id, metadata) in &imported_metadata {
        db.execute(
            "UPDATE imported_chats SET provenance=? WHERE id=?",
            [metadata.to_string(), id.clone()],
        )
        .map_err(|_| StorageError("IO"))?;
    }
    for (task, message, metadata) in &history_metadata {
        db.execute(
            "UPDATE chat_history SET metadata=? WHERE task_id=? AND message_id=?",
            rusqlite::params![metadata.to_string(), task, message],
        )
        .map_err(|_| StorageError("IO"))?;
    }
    db.execute("UPDATE app SET json=? WHERE id=1", [app_json])
        .map_err(|_| StorageError("IO"))?;
    if exists(&db, "captured_outputs")? {
        db.execute("UPDATE captured_outputs SET status='stale'", [])
            .map_err(|_| StorageError("IO"))?;
    }
    db.execute_batch("COMMIT; VACUUM")
        .map_err(|_| StorageError("IO"))?;
    budget.check()?;
    let mut image = db
        .serialize("main")
        .map_err(|_| StorageError("IO"))?
        .to_vec();
    // In-memory SQLite emits a self-contained rollback image. Publish the
    // checkpointed page set in the format expected by the closed WAL owner,
    // before hashing it for both the migration plan and rollback receipt.
    if image.len() > MAX_IMAGE || image.get(18..20) != Some(&[1, 1]) {
        return fail("UNSUPPORTED");
    }
    image[18..20].copy_from_slice(&[2, 2]);
    let mut required_store_ids = vec!["controller".to_owned()];
    if assets
        .required
        .keys()
        .any(|p| p.starts_with("source-objects/"))
    {
        required_store_ids.push("source-objects".into());
    }
    if assets
        .required
        .keys()
        .any(|p| p.starts_with("code-images/"))
    {
        required_store_ids.push("code-images".into());
    }
    let receipt = DetachedCodeReceipt {
        mode: MODE,
        source_sha256: hash(source),
        candidate_sha256: hash(&image),
        projects: projects.len(),
        tasks: tasks.len(),
        history_rows: messages,
        imported_conversations,
        imported_attachment_count: import_budgets.values().map(|b| b.count).sum(),
        imported_attachment_bytes: import_budgets.values().map(|b| b.bytes + b.image_bytes).sum(),
        drafts: drafts.len(),
        mapped_roots: mappings.to_vec(),
        required_assets: assets.required.into_values().collect(),
        required_store_ids,
        captured_draft_files: materialized.len(),
        historical_external_file_references: assets.historical,
        recovered_journal_files: journal_recovery.recovered,
        journal_omissions: journal_recovery.omissions,
        unavailable_binary_snapshots: assets.binary,
        invalidated_checks: checks,
        omitted_schedules: schedules.checked_sub(templates.len()).ok_or(StorageError("CONFLICT"))?,
        paused_schedule_templates: with_templates.then_some(templates.len()),
        workspace_restored: false,
        requires_managed_root_binding: true,
        requires_original_owner_reopen: true,
    };
    Ok(DetachedCodeCandidate {
        image,
        eligible_schedule_templates,
        receipt,
        draft_files: materialized.into_values().collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_candidate_requires_new_destination_and_verified_image() {
        use std::fs::{self, OpenOptions};
        use std::io::{self, Read};
        use std::time::{SystemTime, UNIX_EPOCH};

        struct FixtureDir(std::path::PathBuf);
        impl Drop for FixtureDir {
            fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); }
        }
        let suffix = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let path = std::env::temp_dir().join(format!("mb-code-candidate-{}-{suffix}", std::process::id()));
        fs::create_dir(&path).unwrap();
        let fixture = FixtureDir(path);
        let (source, mappings, assets, bytes) = source();
        let prepare = || prepare_detached_code(
            &source, CodeMigrationChoice::DetachedConversationsAndDrafts,
            &mappings, &assets, |_| Ok(bytes.clone()),
            Instant::now() + Duration::from_secs(5),
        ).unwrap();
        let candidate = prepare();
        let failed_path = fixture.0.join("failed.sqlite");
        let mut failed = OpenOptions::new().read(true).write(true).create_new(true)
            .open(&failed_path).unwrap();
        // The complete bytes on disk cannot be accepted after a failed sync.
        assert!(write_candidate_image(&mut failed, candidate.image(), |_| {
            Err(io::ErrorKind::Other.into())
        }).is_err());
        assert_eq!(candidate.write_candidate(&mut failed).unwrap_err().0, "CONFLICT");
        drop(failed);
        let mut read_only = File::open(&failed_path).unwrap();
        assert!(candidate.write_candidate(&mut read_only).is_err());
        drop(read_only);

        let fresh = prepare();
        let mut destination = OpenOptions::new().read(true).write(true).create_new(true)
            .open(fixture.0.join("fresh.sqlite")).unwrap();
        fresh.write_candidate(&mut destination).unwrap();
        destination.seek(SeekFrom::Start(0)).unwrap();
        let mut stored = Vec::new();
        destination.read_to_end(&mut stored).unwrap();
        assert_eq!(hash(&stored), fresh.receipt.candidate_sha256);
        let reopened = open(&stored);
        let task_count: i64 = reopened.query_row("SELECT count(*) FROM tasks", [], |r| r.get(0)).unwrap();
        assert_eq!(task_count, 1);
        drop(reopened);
        drop(destination);
    }
    #[test]
    fn write_json_requires_exactly_one_target_row() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE items(id TEXT, json TEXT); INSERT INTO items VALUES('duplicate','{}'),('duplicate','{}'),('single','{}');").unwrap();
        assert!(write_json(&db, "items", "id", "missing", &json!({})).is_err());
        assert!(write_json(&db, "items", "id", "duplicate", &json!({})).is_err());
        assert!(write_json(&db, "items", "id", "single", &json!({})).is_ok());
    }
    fn source() -> (
        Vec<u8>,
        Vec<CodeProjectRootMapping>,
        Vec<CodeAssetReceipt>,
        Vec<u8>,
    ) {
        let mut db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE app(id INTEGER PRIMARY KEY CHECK(id=1),json TEXT NOT NULL); CREATE TABLE projects(id TEXT PRIMARY KEY,json TEXT NOT NULL); CREATE TABLE tasks(id TEXT PRIMARY KEY,json TEXT NOT NULL); CREATE TABLE baselines(task_id TEXT PRIMARY KEY,revision TEXT NOT NULL,json TEXT NOT NULL); CREATE TABLE checkpoints(id TEXT PRIMARY KEY,task_id TEXT NOT NULL,revision TEXT NOT NULL,json TEXT NOT NULL); CREATE TABLE code_drafts(draft_key TEXT PRIMARY KEY NOT NULL,json TEXT NOT NULL);").unwrap();
        let bytes = "Actual captured draft attachment 猫\n".as_bytes().to_vec();
        let sha = hash(&bytes);
        let project = json!({"id":"project","name":"Original project","root":"C:/original/external","scripts":{},
            "lessons":[{"id":"lesson-1","title":"Check","text":"Keep these instructions","applicability":"Before saving",
                "status":"accepted","base":"old","sourceTaskId":"old-task","sourceRevision":"abc",
                "validation":{"status":"passed","revision":"abc"}}]});
        let task = json!({"id":"chat","projectId":"project","title":"Original chat","messages":[{"id":"m1","role":"user","text":"Original Unicode draft 🧭"}],"promptQueue":[],"revision":"old-revision","nativeSession":{"id":"old-native-session","root":"C:/original/external","status":"ready","transport":"msp","token":"FIXTURE_SESSION_PRIVATE_TOKEN"},"planApproved":true,"acceptedRevision":"old-revision","runtimeComplete":true,"check":{"id":"old-check","script":"test","status":"passed","revision":"old-revision","log":"actual original log"},"checkReceipts":[]});
        let draft = json!({"text":"Unsent exact 🧭","mode":"plan","files":[{"path":"notes/attached.txt","hash":sha}],"images":[],"annotations":[]});
        let app = json!({"projects":[project],"activeProject":project,"task":task,"drafts":{"project:chat":draft}});
        db.execute("INSERT INTO app VALUES(1,?)", [app.to_string()])
            .unwrap();
        db.execute(
            "INSERT INTO projects VALUES('project',?)",
            [project.to_string()],
        )
        .unwrap();
        db.execute("INSERT INTO tasks VALUES('chat',?)", [task.to_string()])
            .unwrap();
        db.execute(
            "INSERT INTO code_drafts VALUES('project:chat',?)",
            [draft.to_string()],
        )
        .unwrap();
        let baseline = json!({"notes/attached.txt":{"hash":sha,"object":sha,"size":bytes.len(),"binary":false,"text":String::from_utf8(bytes.clone()).unwrap()}});
        db.execute(
            "INSERT INTO baselines VALUES('chat','old-revision',?)",
            [baseline.to_string()],
        )
        .unwrap();
        (
            db.serialize("main").unwrap().to_vec(),
            vec![CodeProjectRootMapping {
                project_id: "project".into(),
                source_root: "C:/original/external".into(),
                destination_root: "C:/native/managed/recovered".into(),
            }],
            vec![CodeAssetReceipt {
                path: format!("source-objects/{sha}"),
                sha256: sha,
                bytes: bytes.len() as u64,
            }],
            bytes,
        )
    }
    fn open(bytes: &[u8]) -> Connection {
        let mut db = Connection::open_in_memory().unwrap();
        let mut memory = bytes.to_vec();
        if memory[18..20] == [2, 2] { memory[18..20].copy_from_slice(&[1, 1]); }
        db.deserialize_read_exact("main", memory.as_slice(), memory.len(), true)
            .unwrap();
        db
    }
    #[test]
    fn detached_draft_keeps_browser_notes_without_reopening_a_page() {
        let (image, mappings, inventory, bytes) = source();
        let mut source_db = Connection::open_in_memory().unwrap();
        source_db
            .deserialize_read_exact("main", image.as_slice(), image.len(), false)
            .unwrap();
        let mut draft: Value = serde_json::from_str(
            &source_db
                .query_row("SELECT json FROM code_drafts", [], |r| {
                    r.get::<_, String>(0)
                })
                .unwrap(),
        )
        .unwrap();
        draft["annotations"] = json!([{
            "id":"comment-1","page":"https://example.invalid/preview",
            "target":{"selector":"html > body > button:nth-of-type(2)","tag":"button",
                "title":"Continue","text":"Next","styles":{"color":"red"},
                "rect":{"x":0.25,"y":0.25,"width":0.5,"height":0.5}},
            "note":"Retain this note 🧭","styleChanges":{"color":"blue"}
        }]);
        let raw = draft.to_string();
        source_db
            .execute("UPDATE code_drafts SET json=?1", [&raw])
            .unwrap();
        source_db.execute_batch(
            "CREATE TABLE saved_prompts(id TEXT PRIMARY KEY,owner_key TEXT NOT NULL,json TEXT NOT NULL);
             CREATE INDEX saved_prompts_owner ON saved_prompts(owner_key);",
        ).unwrap();
        let parked = json!({"text":"Parked", "annotations":draft["annotations"]}).to_string();
        source_db
            .execute(
                "INSERT INTO saved_prompts VALUES('saved','project:chat',?1)",
                [&parked],
            )
            .unwrap();
        let image = source_db.serialize("main").unwrap().to_vec();
        let candidate = prepare_detached_code(
            &image,
            CodeMigrationChoice::DetachedConversationsAndDrafts,
            &mappings,
            &inventory,
            |_| Ok(bytes.clone()),
            Instant::now() + Duration::from_secs(5),
        )
        .unwrap();
        let reopened = open(candidate.image());
        let stored: String = reopened
            .query_row("SELECT json FROM code_drafts", [], |r| r.get(0))
            .unwrap();
        assert_eq!(stored, raw);
        let saved: String = reopened
            .query_row(
                "SELECT json FROM saved_prompts WHERE id='saved' AND owner_key='project:chat'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(saved, parked);
        let app: String = reopened
            .query_row("SELECT json FROM app", [], |r| r.get(0))
            .unwrap();
        let app: Value = serde_json::from_str(&app).unwrap();
        assert_eq!(app["drafts"]["project:chat"], draft);
        assert_eq!(app["preview"]["status"], "stopped");
        assert!(app["preview"]["url"].is_null());
        assert_eq!(candidate.draft_files.len(), 1);
        assert!(!serde_json::to_string(&candidate.receipt)
            .unwrap()
            .contains("example.invalid"));
    }
    #[test]
    fn detached_candidate_keeps_original_ids_drafts_and_blobs_without_current_acceptance() {
        let (source, mapping, assets, bytes) = source();
        let before = source.clone();
        let mut reads = 0;
        let candidate = prepare_detached_code(
            &source,
            CodeMigrationChoice::DetachedConversationsAndDrafts,
            &mapping,
            &assets,
            |_| {
                reads += 1;
                Ok(bytes.clone())
            },
            Instant::now() + Duration::from_secs(5),
        )
        .unwrap();
        assert_eq!(source, before);
        assert!(!candidate
            .image()
            .windows(b"FIXTURE_SESSION_PRIVATE_TOKEN".len())
            .any(|w| w == b"FIXTURE_SESSION_PRIVATE_TOKEN"));
        assert!(!candidate
            .image()
            .windows(b"old-native-session".len())
            .any(|w| w == b"old-native-session"));
        assert_eq!(reads, 1);
        assert_eq!(candidate.draft_files.len(), 1);
        assert_eq!(candidate.draft_files[0].bytes(), bytes);
        assert!(!candidate.receipt.workspace_restored);
        assert_eq!(
            candidate.receipt.required_store_ids,
            vec!["controller", "source-objects"]
        );
        let db = open(candidate.image());
        let app: Value = serde_json::from_str(
            &db.query_row("SELECT json FROM app", [], |r| r.get::<_, String>(0))
                .unwrap(),
        )
        .unwrap();
        assert_eq!(app["activeProject"]["id"], "project");
        assert_eq!(app["activeProject"]["root"], mapping[0].destination_root);
        assert_eq!(app["task"]["id"], "chat");
        assert_eq!(app["task"]["messages"][0]["id"], "m1");
        let lesson = &app["projects"][0]["lessons"][0];
        assert_eq!(lesson["text"], "Keep these instructions");
        assert_eq!(lesson["status"], "accepted");
        for field in ["base", "sourceTaskId", "sourceRevision", "validation"] {
            assert!(lesson[field].is_null());
        }
        assert_eq!(app["task"]["check"]["status"], "stale");
        assert_eq!(app["task"]["check"]["migrationOriginalStatus"], "passed");
        assert!(app["task"]["acceptedRevision"].is_null());
        assert!(app["task"]["nativeSession"].is_null());
        assert_eq!(app["task"]["queuePaused"], true);
        let original = open(&source);
        let old: String = original
            .query_row("SELECT json FROM code_drafts", [], |r| r.get(0))
            .unwrap();
        let new: String = db
            .query_row("SELECT json FROM code_drafts", [], |r| r.get(0))
            .unwrap();
        assert_eq!(new, old);
    }
    #[test]
    fn missing_mapping_foreign_root_missing_or_tampered_blob_never_produces_a_candidate() {
        let (source, mut mappings, assets, bytes) = source();
        let choice = CodeMigrationChoice::DetachedConversationsAndDrafts;
        assert!(prepare_detached_code(
            &source,
            choice,
            &[],
            &assets,
            |_| Ok(bytes.clone()),
            Instant::now() + Duration::from_secs(5)
        )
        .is_err());
        mappings[0].source_root = "C:/different".into();
        assert!(prepare_detached_code(
            &source,
            choice,
            &mappings,
            &assets,
            |_| Ok(bytes.clone()),
            Instant::now() + Duration::from_secs(5)
        )
        .is_err());
        mappings[0].source_root = "C:/original/external".into();
        assert!(prepare_detached_code(
            &source,
            choice,
            &mappings,
            &[],
            |_| Ok(bytes.clone()),
            Instant::now() + Duration::from_secs(5)
        )
        .is_err());
        assert!(prepare_detached_code(
            &source,
            choice,
            &mappings,
            &assets,
            |_| Ok(b"tampered".to_vec()),
            Instant::now() + Duration::from_secs(5)
        )
        .is_err());
    }
    #[test]
    fn expired_requests_and_unsupported_schema_stop_before_source_assets_are_read() {
        let (source, mappings, assets, _) = source();
        let choice = CodeMigrationChoice::DetachedConversationsAndDrafts;
        assert_eq!(
            prepare_detached_code(
                &source,
                choice,
                &mappings,
                &assets,
                |_| panic!("asset read after deadline"),
                Instant::now()
            )
            .err()
            .unwrap()
            .0,
            "CANCELLED"
        );
        let mut image = source.clone();
        let mut changed = Connection::open_in_memory().unwrap();
        changed
            .deserialize_read_exact("main", image.as_slice(), image.len(), false)
            .unwrap();
        changed
            .execute_batch("CREATE TABLE unsupported(value TEXT)")
            .unwrap();
        image = changed.serialize("main").unwrap().to_vec();
        assert_eq!(
            prepare_detached_code(
                &image,
                choice,
                &mappings,
                &assets,
                |_| panic!("unsupported asset read"),
                Instant::now() + Duration::from_secs(5)
            )
            .err()
            .unwrap()
            .0,
            "UNSUPPORTED"
        );
    }
}
