// The original controller holds its mutation queue while requesting this
// read-only plan. It compares the exact raw row again on its writer connection.
use musebench_core::ordinary_code_protocol::OrdinaryCodeDraftSaveParams;
use musebench_core::work::json::js_stringify;
use sha2::{Digest, Sha256};

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct DraftPlanSource {
    pub(crate) previous_hash: Option<String>,
    pub(crate) updated_at: String,
}

const MAX_DRAFT_JSON: usize = 512 * 1024;

fn draft_plan(
    raw: Option<&str>,
    input: &OrdinaryCodeDraftSaveParams,
    source: &DraftPlanSource,
) -> Result<Value, ReadError> {
    let updated = source.updated_at.as_bytes();
    let date_ok = updated.len() == 24
        && updated.iter().enumerate().all(|(i, c)| match i {
            4 | 7 => *c == b'-',
            10 => *c == b'T',
            13 | 16 => *c == b':',
            19 => *c == b'.',
            23 => *c == b'Z',
            _ => c.is_ascii_digit(),
        });
    if input.text_only != Some(true)
        || input.selection.as_deref().is_none_or(str::is_empty)
        || !input.files.is_empty()
        || !input.images.is_empty()
        || !input.annotations.is_empty()
        || input.text.encode_utf16().count() > 16000
        || !date_ok
    {
        return Err(ReadError::Stale);
    }
    let hash = raw.map(|s| format!("{:x}", Sha256::digest(s.as_bytes())));
    if hash != source.previous_hash {
        return Err(ReadError::Stale);
    }
    let mode = serde_json::to_value(&input.mode).map_err(|_| ReadError::Compatibility)?;
    if input.previous_mode.is_some() && raw.is_none() { return Err(ReadError::Stale); }
    let prior = match raw {
        Some(text) => serde_json::from_str(text).map_err(|_| ReadError::Compatibility)?,
        None => Value::Null,
    };
    let mut draft = if prior.is_null() {
        json!({"text":"","mode":mode,"files":[],"images":[],"annotations":[]})
    } else {
        if !prior.is_object() {
            return Err(ReadError::Compatibility);
        }
        let previous_mode = prior
            .get("mode")
            .filter(|v| !v.is_null())
            .cloned()
            .unwrap_or_else(|| json!("chat"));
        let expected_mode = match &input.previous_mode { Some(v) => serde_json::to_value(v).map_err(|_|ReadError::Compatibility)?, None => mode.clone() };
        if previous_mode != expected_mode {
            return Err(ReadError::Stale);
        }
        prior
    };
    let fields = draft.as_object_mut().ok_or(ReadError::Compatibility)?;
    let empty_attachments = ["files", "images", "annotations"].iter().all(|k| {
        fields
            .get(*k)
            .is_none_or(|v| v.as_array().is_some_and(Vec::is_empty))
    });
    let standard = fields.keys().all(|k| {
        matches!(
            k.as_str(),
            "text" | "mode" | "files" | "images" | "annotations" | "updatedAt"
        )
    });
    let next = if input.text.is_empty() && empty_attachments && standard {
        None
    } else {
        fields.insert("text".into(), json!(input.text));
        fields.insert("mode".into(), mode);
        fields.insert("updatedAt".into(), json!(source.updated_at));
        let json = js_stringify(&draft).map_err(|_| ReadError::Compatibility)?;
        if json.len() > MAX_DRAFT_JSON {
            return Err(ReadError::Compatibility);
        }
        Some(json)
    };
    Ok(json!({"previousHash":hash,"json":next}))
}

impl OrdinarySourceRoots {
    pub(crate) fn prepare_draft(
        &self,
        input: &OrdinaryCodeDraftSaveParams,
        source: &Value,
        deadline: Instant,
    ) -> Result<Option<Value>, ProfileError> {
        let source: DraftPlanSource =
            serde_json::from_value(source.clone()).map_err(|_| ProfileError::InvalidRequest)?;
        self.read_controller_snapshot(deadline, |db| {
            check_table(db, "projects", "CREATE TABLE projects(id TEXT PRIMARY KEY,json TEXT NOT NULL)")?;
            check_table(db, "code_drafts", "CREATE TABLE code_drafts(draft_key TEXT PRIMARY KEY NOT NULL,json TEXT NOT NULL)")?;
            let owner = &input.owner;
            let project_exists: bool = db.query_row(
                "SELECT EXISTS(SELECT 1 FROM projects WHERE id=?)",
                [&owner.project_id],
                |row| row.get(0),
            )?;
            if !project_exists { return Err(ReadError::Stale); }
            if let Some(task) = &owner.task_id {
                check_table(db, "tasks", "CREATE TABLE tasks(id TEXT PRIMARY KEY,json TEXT NOT NULL)")?;
                let belongs: bool = db.query_row(
                    "SELECT EXISTS(SELECT 1 FROM tasks WHERE id=? AND json_extract(json,'$.projectId')=?)",
                    params![task, owner.project_id], |row| row.get(0),
                )?;
                if !belongs { return Err(ReadError::Stale); }
            }
            let key = format!("{}:{}", owner.project_id, owner.task_id.as_deref().unwrap_or("new"));
            // Keep oversized historical values on the original controller's storage path.
            let row: Option<Option<String>> = db.query_row(
                "SELECT CASE WHEN length(CAST(json AS BLOB))<=?2 THEN json END FROM code_drafts WHERE draft_key=?1",
                params![key, MAX_DRAFT_JSON as i64], |row| row.get(0),
            ).optional()?;
            let raw = match row {
                Some(None) => return Err(ReadError::Compatibility),
                Some(Some(json)) => Some(json),
                None => None,
            };
            draft_plan(raw.as_deref(), input, &source)
        })
    }
}
