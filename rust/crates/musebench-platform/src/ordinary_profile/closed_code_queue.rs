use super::*;
use super::super::super::prompt_media::PromptMedia;
use super::super::super::draft_files;
mod attachments {
    include!("closed_code_queue_attachments.rs");
}
pub(super) use attachments::patch_edit;
mod handoff {
    include!("closed_code_handoff.rs");
}

#[derive(Clone, Debug)]
pub struct SavedQueueRow {
    pub id: String,
    pub text: String,
    pub mode: String,
    pub revision: u64,
    pub attachments: bool,
    pub files: usize,
    pub images: usize,
    pub annotations: usize,
    pub delivery: String,
    pub reviewed_context: bool,
    pub workflow: Option<String>,
    /// Original zero-based phase index, workflow length and phase title.
    /// Queue position can change independently of the workflow.
    pub workflow_step: Option<(u8, u8, String)>,
    pub handoff_from: Option<String>,
    pub editable: bool,
    pub removable: bool,
    // Same structural admission used again when the side-chat action commits.
    pub side_eligible: bool,
}
#[derive(Clone, Debug)]
pub struct SavedQueue {
    pub editable_task:bool,
    project: String,
    task: String,
    updated: String,
    owner: TaskReviewStamp,
    workspace: Option<QueueWorkspace>,
    // An offline retained snapshot can authorize read-only media inspection.
    // It must never acquire the workspace grant used for task edits.
    retained_workspace: Option<QueueWorkspace>,
    draft_hash: Option<[u8; 32]>,
    record_hash: [u8; 32],
    pub rows: Vec<SavedQueueRow>,
    // Preserve the bounded prompt bodies for exact edit readback, including
    // fields that are deliberately not part of the public row projection.
    prompt_records: Arc<Value>,
    pub enabled: bool,
    pub held: bool,
    pub draft: Option<(String, String)>,
    /// A saved draft exists, but cannot currently be added to this queue.
    pub draft_unavailable: bool,
    pub draft_files: Vec<String>,
    draft_media: Option<Value>,
    recipients: Arc<Vec<handoff::Recipient>>,
    handoff: Option<Arc<handoff::HandoffReview>>,
    attachment_review: Option<Arc<attachments::Evidence>>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
struct QueueWorkspace {
    path: std::path::PathBuf,
    roots: [Identity;2],
    chain: Vec<Identity>,
}
impl QueueWorkspace {
    fn capture(roots: &OrdinarySourceRoots, workspace: &OrdinaryModelWorkspace) -> Self {
        Self { path: workspace.cwd.clone(),
            roots: [roots.handles.directories[1].facts.identity, roots.handles.directories[2].facts.identity],
            chain: workspace.held.iter().map(|part|part.facts.identity).collect() }
    }
}
#[derive(Clone, Debug)]
pub enum SavedQueueChange {
    AddDraft,
    Handoff { text: String },
    SetEnabled(bool),
    Pause,
    Move {
        item: String,
        before: Option<String>,
    },
    BeginEdit(String),
    Edit {
        item: String,
        text: String,
    },
    EditPrompt {
        item: String,
        text: String,
        mode: String,
    },
    EditFiles {
        item: String,
        text: String,
        mode: String,
        files: Vec<Option<draft_files::DraftFileRow>>,
        notes: Vec<Option<String>>,
        // Indices in the reviewed original, never in the shortened array.
        remove_images: Vec<usize>,
    },
    Remove(String),
}
fn trim(s: &str) -> &str {
    s.trim_matches(|c: char| c == '\u{feff}' || c != '\u{85}' && c.is_whitespace())
}
fn clean_text(s: &str) -> bool {
    !s.contains('\0') && s.encode_utf16().count() <= 16000
}
pub(super) fn options(o: &Value) -> bool {
    o.as_object().is_some_and(|o| {
        o.keys()
            .all(|k| matches!(k.as_str(), "model" | "reasoning" | "approval" | "budget"))
    }) && matches!(
        o["reasoning"].as_str(),
        Some("none" | "minimal" | "low" | "medium" | "high" | "xhigh" | "max" | "ultra")
    ) && matches!(o["approval"].as_str(), Some("ask" | "auto" | "never"))
        && (o.get("budget").is_none()
            || matches!(o["budget"].as_str(), Some("standard" | "extended" | "deep")))
        && o.get("model").is_none_or(|m| {
            m.as_str().is_some_and(|s| {
                (1..=200).contains(&s.len())
                    && s.as_bytes()[0].is_ascii_alphanumeric()
                    && s.bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b"._:/-".contains(&c))
            })
        })
}
fn workflow_step(step: &Value) -> Option<(u8, u8, String)> {
    // Match the saved workflow review's five-slot bound, including older
    // records. Bad display metadata must not block delivery recovery.
    step["id"].as_str().filter(|id| valid_id(id))?;
    let index = step["index"].as_u64()?;
    let total = step["total"].as_u64()?;
    if index >= total || total > 5 {
        return None;
    }
    let title = step["title"].as_str()?;
    let phase = step["phase"].as_str()?;
    for label in [title, phase] {
        if trim(label).is_empty() || label.contains('\0') || label.encode_utf16().count() > 100 {
            return None;
        }
    }
    Some((index as u8, total as u8, trim(phase).to_owned()))
}

#[cfg(test)]
#[test]
fn queue_workflow_progress_preserves_delivery_and_ignores_invalid_metadata() {
    let mut task = json!({"promptQueue":[{
        "id":"prompt", "text":"Review", "mode":"chat", "delivery":"unknown",
        "workflow":{"id":"run","title":"Release","index":2,"total":3,"phase":"  Verify  "}
    }]});
    let row = items(&task).unwrap().remove(0);
    assert_eq!(row.workflow_step, Some((2, 3, "Verify".into())));
    assert_eq!(row.delivery, "unknown");
    assert!(!row.editable && row.removable);
    for (key, invalid) in [
        ("index", json!(-1)), ("index", json!(3)), ("index", json!(1.5)),
        ("total", json!(0)), ("total", json!(6)), ("phase", json!(" ")),
        ("phase", json!("🧭".repeat(51))), ("phase", Value::Null),
    ] {
        let mut malformed = task.clone();
        malformed["promptQueue"][0]["workflow"][key] = invalid;
        let row = items(&malformed).unwrap().remove(0);
        assert!(row.workflow_step.is_none());
        assert_eq!(row.workflow.as_deref(), Some("Release"));
        assert_eq!(row.delivery, "unknown");
        assert!(!row.editable && row.removable);
    }
    task["promptQueue"][0]["delivery"] = json!("sending");
    let row = items(&task).unwrap().remove(0);
    assert!(row.workflow_step.is_some());
    assert!(!row.editable && !row.removable);
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn queue_side_eligibility_uses_the_exact_relation_admission() {
    let mut task=json!({"promptQueue":[{"id":"prompt","revision":2,"text":"Review", "mode":"chat"}]});
    assert!(items(&task).unwrap()[0].side_eligible);
    for (key,value) in [
        ("delivery",json!("unknown")), ("requiredChecks",json!(["check"])),
        ("workflow",json!({"title":"Workflow"})), ("futureField",json!(true)),
        ("images",json!([{"bad":"shape"}])),
    ] {
        let mut changed=task.clone();changed["promptQueue"][0][key]=value;
        assert!(!items(&changed).unwrap()[0].side_eligible,"{key}");
    }
    task["promptQueue"][0]["delivery"]=json!("ready");
    assert!(items(&task).unwrap()[0].side_eligible);
}

pub(super) fn items(t: &Value) -> Result<Vec<SavedQueueRow>> {
    let empty = Vec::new();
    let rows = match t.get("promptQueue") {
        None => &empty,
        Some(v) => v.as_array().ok_or(Unsupported)?,
    };
    if rows.len() > 5 || serde_json::to_vec(rows).map_err(|_| Unsupported)?.len() > 512 * 1024 {
        return Err(Unsupported);
    }
    let mut ids = BTreeSet::new();
    let mut output = Vec::new();
    for row in rows {
        let id = row["id"]
            .as_str()
            .filter(|s| valid_id(s))
            .ok_or(Unsupported)?;
        let text = row["text"]
            .as_str()
            .filter(|s| clean_text(s))
            .ok_or(Unsupported)?;
        let mode = row["mode"]
            .as_str()
            .filter(|s| matches!(*s, "chat" | "plan"))
            .ok_or(Unsupported)?;
        let revision = row
            .get("revision")
            .map_or(Some(0), Value::as_u64)
            .filter(|n| *n <= 9_007_199_254_740_991)
            .ok_or(Unsupported)?;
        if !ids.insert(id) {
            return Err(Unsupported);
        }
        let mut attachments = false;
        for field in ["files", "images", "annotations"] {
            if let Some(v) = row.get(field) {
                attachments |= !v.as_array().ok_or(Unsupported)?.is_empty();
            }
        }
        let ready = row["delivery"].is_null() || row["delivery"] == "ready";
        let count = |key: &str| row[key].as_array().map_or(0, Vec::len);
        output.push(SavedQueueRow {
            id: id.into(),
            text: text.into(),
            mode: mode.into(),
            revision,
            attachments,
            files: count("files"),
            images: count("images"),
            annotations: count("annotations"),
            delivery: if ready { "ready" } else if row["delivery"] == "sending" { "sending" } else { "unknown" }.into(),
            reviewed_context: !row["recentContext"].is_null(),
            workflow: row["workflow"]["title"].as_str().map(|s| s.chars().take(120).collect()),
            workflow_step: workflow_step(&row["workflow"]),
            handoff_from: row["handoff"]["sourceTitle"].as_str().map(|s| s.chars().take(120).collect()),
            editable: ready && revision < 9_007_199_254_740_991,
            removable: ready || row["delivery"] == "unknown",
            side_eligible: super::super::relations::queue_choice(row).is_some(),
        });
    }
    Ok(output)
}
pub(super) fn append_matches(
    db: &Connection, project: &str, task: &str, expected_task: &str, expected_app: &str,
) -> Result<bool> {
    // Compare bytes rather than SQLite collation or a lossy public row. This
    // also checks the generated prompt identity, all media and the cached draft.
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM tasks WHERE id=?1 AND CAST(json AS BLOB)=CAST(?2 AS BLOB))
          AND EXISTS(SELECT 1 FROM app WHERE id=1 AND CAST(json AS BLOB)=CAST(?3 AS BLOB))
          AND NOT EXISTS(SELECT 1 FROM code_drafts WHERE draft_key=?4)",
        params![task, expected_task, expected_app, format!("{project}:{task}")],
        |row| row.get::<_, bool>(0),
    )?)
}

#[cfg(test)]
#[test]
fn offline_append_requires_exact_task_app_and_consumed_draft() {
    let db=Connection::open_in_memory().unwrap();
    db.execute_batch("CREATE TABLE tasks(id TEXT PRIMARY KEY,json TEXT COLLATE NOCASE);
        CREATE TABLE app(id INTEGER PRIMARY KEY,json TEXT);
        CREATE TABLE code_drafts(draft_key TEXT PRIMARY KEY,json TEXT);
        INSERT INTO tasks VALUES('t','A');
        INSERT INTO app VALUES(1,'updated');
        INSERT INTO code_drafts VALUES('p:other','{}');").unwrap();
    let matches=|task,app| append_matches(&db,"p","t",task,app).unwrap();
    assert!(matches("A","updated"));
    assert!(!matches("a","updated"));
    assert!(!matches("A","stale"));
    db.execute_batch("INSERT INTO code_drafts VALUES('p:t','{}')").unwrap();
    assert!(!matches("A","updated"));
}

fn draft_row(db: &Connection, project: &str, task: &str) -> Result<Option<String>> {
    let raw:Option<Option<String>>=db.query_row("SELECT CASE WHEN length(CAST(json AS BLOB))<=? THEN json END FROM code_drafts WHERE draft_key=?",params![DRAFT_LIMIT,format!("{project}:{task}")],|r|r.get(0)).optional()?;
    raw.map(|row| row.ok_or(Unsupported)).transpose()
}
fn draft_text(raw: Option<&str>) -> Option<(String, String)> {
    let draft = json_value(raw?).ok()?;
    if !draft.as_object()?.keys().all(|k| {
        matches!(
            k.as_str(),
            "text" | "mode" | "files" | "images" | "annotations" | "updatedAt"
        )
    }) {
        return None;
    }
    let media = PromptMedia::read(&draft).ok()?;
    let mut s = draft["text"].as_str()?;
    let mode = draft.get("mode").map_or(Some("chat"), Value::as_str)?;
    if !clean_text(s) { return None; }
    if trim(s).is_empty() {
        s = if media.annotations.as_array().is_some_and(|notes| !notes.is_empty()) {
            "Please address the attached page annotations."
        } else if media.images.as_array().is_some_and(|images| images.iter().any(|image|
            image.pointer("/annotation/marks").and_then(Value::as_array).is_some_and(|marks| !marks.is_empty()))) {
            "Please address the feedback on the annotated images."
        } else { return None; };
    }
    (clean_text(s) && !trim(s).is_empty() && matches!(mode, "chat" | "plan"))
        .then(|| (s.into(), mode.into()))
}

fn draft_unavailable(eligible: bool, raw: Option<&str>, draft: Option<&(String, String)>) -> bool {
    eligible && raw.is_some() && draft.is_none()
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn saved_queue_draft_projection_preserves_unavailable_rows() {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch("CREATE TABLE code_drafts(draft_key TEXT PRIMARY KEY,json TEXT NOT NULL)").unwrap();
    assert!(draft_row(&db, "p", "t").unwrap().is_none());
    assert!(!draft_unavailable(true, None, None));
    let raw = r#"{"text":"saved","mode":"unsupported"}"#;
    db.execute("INSERT INTO code_drafts VALUES(?1,?2)", params!["p:t", raw]).unwrap();
    let stored = draft_row(&db, "p", "t").unwrap();
    let parsed = draft_text(stored.as_deref());
    assert!(draft_unavailable(true, stored.as_deref(), parsed.as_ref()));
    assert!(!draft_unavailable(false, stored.as_deref(), parsed.as_ref()));
    assert_eq!(draft_row(&db, "p", "t").unwrap().as_deref(), Some(raw));
    db.execute("UPDATE code_drafts SET json=?1 WHERE draft_key=?2", params![r#"{"text":"hello","mode":"chat"}"#, "p:t"]).unwrap();
    let stored = draft_row(&db, "p", "t").unwrap();
    let parsed = draft_text(stored.as_deref());
    assert_eq!(parsed.as_ref().map(|v| v.0.as_str()), Some("hello"));
    assert!(!draft_unavailable(true, stored.as_deref(), parsed.as_ref()));
}
fn can_add(t: &Value, count: usize) -> bool {
    t["queueEnabled"] != false
        && count < 5
        && options(&t["runOptions"])
        && (t["recentContext"].is_null()
            || t["recentContext"]["stagedDigest"].is_null()
                && t["recentContext"]["prepared"].is_null())
}
fn digest(raw: &str) -> [u8; 32] {
    Sha256::digest(raw.as_bytes()).into()
}
// Exact queue postimage for a move. A no-op cannot prove that a write occurred.
fn moved_records(before: &Value, after: &Value, item: &str, anchor: Option<&str>) -> bool {
    let Some(mut rows)=before.as_array().cloned() else {return false;};
    let Some(index)=rows.iter().position(|r|r["id"].as_str()==Some(item)) else {return false;};
    if anchor==Some(item) {return false;}
    let row=rows.remove(index);
    let position=match anchor {
        Some(id) => match rows.iter().position(|r|r["id"].as_str()==Some(id)) {Some(i)=>i,None=>return false},
        None=>rows.len(),
    };
    rows.insert(position,row);
    let expected=Value::Array(rows);
    expected != *before && expected == *after
}

#[cfg(test)]
#[test]
fn queue_edit_readback_requires_same_workspace_identity() {
    let records=json!([{"id":"a","text":"before","mode":"chat","revision":1},{"id":"b","text":"other","mode":"chat","revision":0}]);
    let rows=items(&json!({"promptQueue":records.clone()})).unwrap();
    let id=|file| Identity {volume:1,file};
    let workspace=QueueWorkspace {path:std::path::PathBuf::from(r"C:\owned\project"),roots:[id(2),id(3)],chain:vec![id(4)]};
    let baseline=SavedQueue {editable_task:true,project:"project".into(),task:"task".into(),updated:"before".into(),
        owner:TaskReviewStamp {file:id(1),epoch:0,modified:0,bytes:0,counter:[0;4]},workspace:Some(workspace),retained_workspace:None,
        draft_hash:None,record_hash:[0;32],rows,prompt_records:Arc::new(records.clone()),enabled:true,held:true,
        draft:None,draft_unavailable:false,draft_files:Vec::new(),draft_media:None,recipients:Default::default(),handoff:None,attachment_review:None};
    let action=SavedQueueChange::EditPrompt {item:"a".into(),text:"after".into(),mode:"chat".into()};
    let mut updated=baseline.clone();let mut after=records.clone();
    after[0]["text"]=json!("after");after[0]["revision"]=json!(2);
    updated.prompt_records=Arc::new(after);
    assert!(baseline.observes_prompt_edit(&updated,&action));
    updated.workspace.as_mut().unwrap().chain[0]=id(9);
    assert!(!baseline.observes_prompt_edit(&updated,&action));
    assert!(!baseline.same_prompt_baseline(&updated,"a"));
    let mut moved=baseline.clone();moved.prompt_records=Arc::new(json!([records[1],records[0]]));
    let move_action=SavedQueueChange::Move {item:"a".into(),before:None};
    assert!(baseline.observes_prompt_move(&moved,&move_action));
    moved.workspace.as_mut().unwrap().roots[0]=id(10);
    assert!(!baseline.observes_prompt_move(&moved,&move_action));
}

#[cfg(test)]
#[test]
fn move_readback_requires_exact_non_noop_postimage() {
    let before=json!([{"id":"a","text":"one","files":["x"]},{"id":"b","text":"two"},{"id":"c","text":"three"}]);
    let after=json!([{"id":"b","text":"two"},{"id":"a","text":"one","files":["x"]},{"id":"c","text":"three"}]);
    assert!(moved_records(&before,&after,"a",Some("c")));
    assert!(!moved_records(&before,&before,"a",Some("b")));
    assert!(!moved_records(&before,&after,"a",Some("missing")));
    let mut changed=after.clone(); changed[1]["files"]=json!([]);
    assert!(!moved_records(&before,&changed,"a",Some("c")));
}

impl SavedQueue {
    pub(super) fn check_workspace(&self, roots: &OrdinarySourceRoots, workspace: &OrdinaryModelWorkspace) -> Result<()> {
        roots.check_project_workspace(workspace)?;
        if self.workspace.as_ref() != Some(&QueueWorkspace::capture(roots, workspace)) { return Err(Stale); }
        Ok(())
    }
    /// Reconcile only the exact reviewed queue reorder; no write is retried.
    pub fn observes_prompt_move(&self, next: &Self, action: &SavedQueueChange) -> bool {
        let SavedQueueChange::Move { item, before } = action else {return false;};
        self.same_prompt_owner(next) && moved_records(&self.prompt_records, &next.prompt_records, item, before.as_deref())
    }
    pub fn move_to_position(&self, from: usize, to: usize) -> Option<SavedQueueChange> {
        if from == to || to >= self.rows.len() { return None; }
        let item = self.rows.get(from)?.id.clone();
        // The insertion anchor is evaluated after removing the dragged row.
        let anchor = to + usize::from(from < to);
        Some(SavedQueueChange::Move { item, before: self.rows.get(anchor).map(|r| r.id.clone()) })
    }

    pub fn same_prompt_baseline(&self, next: &Self, item: &str) -> bool {
        self.same_prompt_owner(next) && self.record_hash == next.record_hash
            && self.rows.iter().any(|row| row.id == item && row.editable)
            && (self.attachment_review.is_none() && next.attachment_review.is_none()
                || self.same_prompt_review(next, item))
    }

    fn same_prompt_owner(&self, next: &Self) -> bool {
        self.editable_task && next.editable_task && self.held && next.held
            && self.owner.file == next.owner.file && self.project == next.project
            && self.task == next.task && self.draft_hash == next.draft_hash
            && self.workspace.is_some() && self.workspace == next.workspace
            && self.enabled == next.enabled
    }

    /// Read-only reconciliation after losing an edit acknowledgement. Matching
    /// text alone cannot identify a prompt with changed files or page notes.
    pub fn observes_prompt_edit(&self, next: &Self, edit: &SavedQueueChange) -> bool {
        if !self.same_prompt_owner(next) { return false; }
        let (item, text, mode) = match edit {
            SavedQueueChange::EditPrompt { item, text, mode }
            | SavedQueueChange::EditFiles { item, text, mode, .. } => (item, text, mode),
            _ => return false,
        };
        let mut expected = self.prompt_records.as_ref().clone();
        let Some(row) = expected.as_array_mut().and_then(|rows|
            rows.iter_mut().find(|row| row["id"].as_str() == Some(item.as_str()))) else { return false };
        let revision = match row.get("revision") {
            None => 0,
            Some(value) => match value.as_u64() {
                Some(n) if n < 9_007_199_254_740_991 => n,
                _ => return false,
            }
        };
        if let SavedQueueChange::EditFiles { files, notes, remove_images, .. } = edit {
            if attachments::remove_screenshots(row, remove_images).is_err() { return false; }
            if self.attachment_review.is_none()
                || row["files"].as_array().map_or(0, Vec::len) != files.len()
                || row["annotations"].as_array().map_or(0, Vec::len) != notes.len() {
                return false;
            }
            if !files.is_empty() {
                row["files"] = json!(files.iter().flatten().collect::<Vec<_>>());
            }
            if !notes.is_empty() {
                let Some(original) = row["annotations"].as_array_mut() else { return false };
                for (index, note) in notes.iter().enumerate().rev() {
                    if let Some(value) = note {
                        if !original[index].is_object() { return false; }
                        original[index]["note"] = json!(value);
                    } else {
                        original.remove(index);
                    }
                }
            }
        }
        row["text"] = json!(text);
        row["mode"] = json!(mode);
        row["revision"] = json!(revision + 1);
        &expected == next.prompt_records.as_ref()
    }

    pub fn same_review(&self, other: &Self) -> bool {
        self.project == other.project && self.task == other.task && self.owner == other.owner
            && self.workspace == other.workspace && self.retained_workspace == other.retained_workspace
            && self.record_hash == other.record_hash && self.draft_hash == other.draft_hash
            && self.editable_task == other.editable_task
    }

    pub(in super::super) fn matches_relation_source(
        &self, project: &str, task: &str, file: Identity, epoch: u64, stamp: &DatabaseStamp,
    ) -> bool {
        self.editable_task && self.project == project && self.task == task
            && self.owner == TaskReviewStamp::from(file, epoch, stamp)
    }

    pub(in crate::ordinary_profile::native::closed_code_composer) fn bind_retained_media(
        mut self, roots: &OrdinarySourceRoots, workspace: &OrdinaryModelWorkspace,
    ) -> Self {
        self.retained_workspace = Some(QueueWorkspace::capture(roots, workspace));
        self
    }

    pub(in crate::ordinary_profile::native::closed_code_composer) fn validate_retained_media_record(
        db: &Connection, raw: &str,
    ) -> Result<()> {
        attachments::reject_duplicate_keys(db, raw)
    }

    /// Preview the exact saved task image. A draft uses None. Revalidate the
    /// selected task and both DB records before and after reading the media.
    pub fn preview_screenshot(
        &self, profile: Arc<OrdinaryProfile>, project: &str, task: &str, item: Option<&str>,
        index: usize, original: bool, deadline: Instant,
    ) -> Result<(image::RgbaImage, bool)> {
        if project != self.project || task != self.task || index >= 4 {
            return Err(Stale);
        }
        if !self.editable_task {
            let id = item.ok_or(Stale)?;
            if self.retained_workspace.is_none() || !self.held { return Err(Stale); }
            return crate::ordinary_profile::SavedExecReview::inspect_retained_queue(
                profile, project, task, deadline, true, |roots, current, record| {
                    if !self.same_review(&current) || !current.held { return Err(Stale); }
                    let position = current.rows.iter().position(|row| row.id == id && row.images <= 4).ok_or(Stale)?;
                    let prompt = &record["promptQueue"][position];
                    if prompt["id"] != id { return Err(Stale); }
                    let image = prompt["images"].get(index).ok_or(Stale)?;
                    roots.saved_screenshot_preview(project, image, original)
                },
            );
        }
        let roots = OrdinarySourceRoots::prepare(profile)?;
        let read = || {
            let (file, stamp, epoch, (root, selected)) = read_closed_db(&roots, deadline, |db| {
                let before = review_queue_edit(db, Some(project), Some(task), project, task, &self.updated)?;
                let draft = draft_row(db, project, task)?;
                if digest(&before.task_raw) != self.record_hash || draft.as_deref().map(digest) != self.draft_hash {
                    return Err(Stale);
                }
                let selected = if let Some(id) = item {
                    attachments::reject_duplicate_keys(db, &before.task_raw)?;
                    let row = self.rows.iter().position(|r| r.id == id && r.images <= 4).ok_or(Stale)?;
                    let prompt = &before.record["promptQueue"][row];
                    if prompt["id"] != id { return Err(Stale); }
                    prompt["images"].get(index).cloned().ok_or(Stale)?
                } else {
                    attachments::reject_duplicate_keys(db, draft.as_deref().ok_or(Stale)?)?;
                    self.draft_media.as_ref().ok_or(Stale)?["images"].get(index).cloned().ok_or(Stale)?
                };
                Ok((before.root, selected))
            })?;
            if TaskReviewStamp::from(file, epoch, &stamp) != self.owner { return Err(Stale); }
            Ok((root, selected))
        };
        let (root, image) = read()?;
        let workspace = roots.hold_project_workspace(&root)?;
        let (pixels, annotated) = roots.saved_screenshot_preview(project, &image, original)?;
        if read()? != (root, image) { return Err(Stale); }
        roots.check_project_workspace(&workspace)?;
        Ok((pixels, annotated))
    }

    /// Read saved attachment labels from the same held queue and workspace.
    /// This never opens referenced files or visits the annotation URLs.
    pub fn retained_attachment_text(
        &self, profile: Arc<OrdinaryProfile>, project: &str, task: &str,
        item: &str, revision: u64, deadline: Instant,
    ) -> Result<(Vec<String>,Vec<String>)> {
        if self.editable_task || !self.held || self.retained_workspace.is_none()
            || self.project != project || self.task != task {return Err(Stale);}
        crate::ordinary_profile::SavedExecReview::inspect_retained_queue(
            profile, project, task, deadline, true, |_, current, record| {
                if !self.same_review(&current) || !current.held {return Err(Stale);}
                let index=current.rows.iter().position(|row|row.id==item && row.revision==revision).ok_or(Stale)?;
                let prompt=record["promptQueue"].get(index).ok_or(Stale)?;
                if prompt["id"] != item {return Err(Stale);}
                attachments::retained_text(prompt)
            },
        )
    }

    pub fn draft_image_names(&self) -> impl Iterator<Item = &str> {
        self.draft_media.iter().flat_map(|v| v["images"].as_array().into_iter().flatten())
            .filter_map(|image| image["name"].as_str())
    }
    pub fn draft_page_notes(&self) -> impl Iterator<Item = (&str, &str)> {
        self.draft_media.iter().flat_map(|v| v["annotations"].as_array().into_iter().flatten())
            .filter_map(|a| Some((a["page"].as_str()?, a["note"].as_str()?)))
    }
    pub(super) fn hold_media(&self, roots: &OrdinarySourceRoots, deadline: Instant) -> Result<PromptImages> {
        prompt_images(roots, &self.project, self.draft_media.as_ref().ok_or(Stale)?, deadline)
    }
    pub(in crate::ordinary_profile::native::closed_code_composer) fn retained(project:&str,task:&str,file:Identity,stamp:&DatabaseStamp,epoch:u64,raw:&str,draft:Option<&str>)->Result<Self>{
        let t=json_value(raw)?;
        let rows=items(&t)?;
        Ok(Self{editable_task:false,project:project.into(),task:task.into(),updated:t["updatedAt"].as_str().ok_or(Unsupported)?.into(),
            owner:TaskReviewStamp::from(file,epoch,stamp),workspace:None,retained_workspace:None,draft_hash:draft.map(digest),record_hash:digest(raw),rows,prompt_records:Arc::new(Value::Null),enabled:t["queueEnabled"]!=false,
            held:t["queuePaused"]==true && t["queueHold"]==true,draft:None,draft_unavailable:false,draft_files:Vec::new(),draft_media:None,recipients:Default::default(),handoff:None,attachment_review:None})
    }
    pub(in crate::ordinary_profile::native::closed_code_composer) fn check_turn_review(
        &self, project:&str, task:&str, file:Identity, stamp:&DatabaseStamp, epoch:u64,
        task_raw:&str, draft:Option<&str>,
    )->Result<()>{
        if self.project!=project || self.task!=task || self.owner!=TaskReviewStamp::from(file,epoch,stamp)
            || self.record_hash!=digest(task_raw) || self.draft_hash!=draft.map(digest) {return Err(Stale);}
        Ok(())
    }
}
impl OrdinarySavedNavigation {
    pub fn review_queue(profile:Arc<OrdinaryProfile>,project:&str,task:&str,deadline:Instant)->Result<SavedQueue>{
        match Self::review_editable_queue(profile.clone(),project,task,deadline) {Err(Unsupported)=>crate::ordinary_profile::SavedExecReview::retained_queue(profile,project,task,deadline),other=>other}
    }
    fn review_editable_queue(
        profile: Arc<OrdinaryProfile>,
        project: &str,
        task: &str,
        deadline: Instant,
    ) -> Result<SavedQueue> {
        if !valid_id(project) || !valid_id(task) {
            return Err(Unsupported);
        }
        let roots = OrdinarySourceRoots::prepare(profile)?;
        let (file, stamp, epoch, (before, raw)) = read_closed_db(&roots, deadline, |db| {
            let updated: String = db.query_row(
                "SELECT json_extract(json,'$.updatedAt') FROM tasks WHERE id=?",
                [task],
                |r| r.get(0),
            )?;
            Ok((
                review_queue_edit(db, Some(project), Some(task), project, task, &updated)?,
                draft_row(db, project, task)?,
            ))
        })?;
        let workspace = roots.hold_project_workspace(&before.root)?;
        let (last_file, last_stamp, last_epoch, ()) = read_closed_db(&roots, deadline, |_| Ok(()))?;
        roots.check_project_workspace(&workspace)?;
        if file != last_file || last_stamp != stamp || epoch != last_epoch {
            return Err(Stale);
        }
        let t = &before.record;
        if t["mode"] != "muse" || t["archived"] == true {
            return Err(Unsupported);
        }
        let rows = items(t)?;
        let enabled = t["queueEnabled"] != false;
        let mut draft_files = Vec::new();
        let mut draft_media = None;
        let draft = if can_add(t, rows.len()) {
            raw.as_deref().and_then(|s| {
                let text = draft_text(Some(s))?;
                let media = PromptMedia::read(&json_value(s).ok()?).ok()?;
                let reviewed = json!({"images":media.images,"annotations":media.annotations});
                prompt_images(&roots, project, &reviewed, deadline).ok()?;
                let src = source::SourceCapture::open(&roots, &before.root, deadline).ok()?;
                let files = source::reviewed_files(s, &src).ok()?;
                draft_media = Some(reviewed);
                draft_files = files
                    .iter()
                    .filter_map(|v| v["path"].as_str().map(str::to_owned))
                    .collect();
                Some(text)
            })
        } else {
            None
        };
        let draft_unavailable = draft_unavailable(can_add(t, rows.len()), raw.as_deref(), draft.as_ref());
        Ok(SavedQueue {
            editable_task:true,
            project: project.into(),
            task: task.into(),
            updated: t["updatedAt"].as_str().ok_or(Unsupported)?.into(),
            owner: TaskReviewStamp::from(file, epoch, &stamp),
            workspace: Some(QueueWorkspace::capture(&roots, &workspace)),
            retained_workspace: None,
            draft_hash: raw.as_deref().map(digest),
            record_hash: digest(&before.task_raw),
            prompt_records: Arc::new(t["promptQueue"].clone()),
            rows,
            enabled,
            held: t["queuePaused"] == true && t["queueHold"] == true,
            draft,
            draft_unavailable,
            draft_files,
            draft_media,
            recipients: Arc::new(handoff::recipients(&json_value(&before.app)?, task)),
            handoff: None,
            attachment_review: None,
        })
    }
    pub fn change_queue(
        profile: Arc<OrdinaryProfile>,
        view: SavedQueue,
        action: SavedQueueChange,
        deadline: Instant,
    ) -> Result<()> {
        let (p, t) = (view.project.clone(), view.task.clone());
        let (project, task, updated) = if matches!(action, SavedQueueChange::Handoff { .. }) {
            view.handoff.as_ref().ok_or(Unsupported)?.destination()
        } else {
            (p.clone(), t.clone(), view.updated.clone())
        };
        let confirmation = match &action {
            SavedQueueChange::Handoff { text } => Some((profile.clone(), view.clone(), text.clone())),
            _ => None,
        };
        let result = Self::edit_chat(
            profile,
            Some(&p),
            Some(&t),
            &project,
            &task,
            &updated,
            SavedChatChange::Queue(view, action),
            deadline,
        );
        if let Some((profile, review, text)) = confirmation {
            if !matches!(result, Err(Unsupported)) && review.handoff_confirmed(profile, &text, deadline).unwrap_or(false) {
                return Ok(());
            }
            return result.and(Err(Unknown));
        }
        result
    }
}
pub(super) fn apply(
    db: &Connection,
    queue: &SavedQueue,
    action: &SavedQueueChange,
    owner: TaskReviewStamp,
    before: &Review,
    source: Option<&source::SourceCapture>,
    t: &mut Value,
    now: &str,
) -> Result<()> {
    let p = &queue.project;
    let task = &queue.task;
    if matches!(action, SavedQueueChange::BeginEdit(_) | SavedQueueChange::Edit { .. }
        | SavedQueueChange::EditPrompt { .. } | SavedQueueChange::EditFiles { .. }) {
        attachments::reject_duplicate_keys(db, &before.task_raw)?;
    }
    if let SavedQueueChange::Handoff { text } = action {
        return handoff::apply(db, queue, text, owner, before, source, t, now);
    }
    if queue.owner != owner
        || digest(&before.task_raw) != queue.record_hash
        || t["id"] != *task
        || t["projectId"] != *p
        || t["mode"] != "muse"
        || t["archived"] == true
    {
        return Err(Stale);
    }
    let raw = draft_row(db, p, task)?;
    if raw.as_deref().map(digest) != queue.draft_hash {
        return Err(Stale);
    }
    let rows = items(t)?;
    if let SavedQueueChange::EditFiles { item, text, mode, files, notes, remove_images } = action {
        attachments::apply(queue, item, files, notes, remove_images, &before.root, source, t)?;
        return SavedQueueChange::EditPrompt {
            item: item.clone(), text: text.clone(), mode: mode.clone(),
        }.apply_existing(t);
    }
    if matches!(action, SavedQueueChange::AddDraft) {
            let (text, mode) = queue.draft.as_ref().ok_or(Unsupported)?;
            if !can_add(t, rows.len())
                || draft_text(raw.as_deref()).as_ref() != queue.draft.as_ref()
            {
                return Err(Stale);
            }
            let saved = raw.as_deref().ok_or(Stale)?;
            let files = source::reviewed_files(saved, source.ok_or(Unsupported)?)?;
            let media = PromptMedia::read(&json_value(saved)?)?;
            if queue.draft_media.as_ref() != Some(&json!({"images":media.images,"annotations":media.annotations})) {
                return Err(Stale);
            }
            let id = journal::uuid(db)?;
            let entry = json!({"id":id,"text":trim(text),"files":files,"images":media.images,"annotations":media.annotations,"mode":mode,"runOptions":t["runOptions"],"at":now});
            if t.get("promptQueue").is_none() {
                t["promptQueue"] = json!([]);
            }
            t["promptQueue"]
                .as_array_mut()
                .ok_or(Unsupported)?
                .push(entry);
            if db.execute(
                "DELETE FROM code_drafts WHERE draft_key=? AND json=?",
                params![format!("{p}:{task}"), raw],
            )? != 1
            {
                return Err(Stale);
            }
            return SavedQueueChange::Pause.apply_existing(t);
    }
    action.apply_existing(t)
}
impl SavedQueueChange {
    /// Both the disconnected task transaction and the selected MSP session
    /// authenticate their own snapshot before applying these queue-only edits.
    pub(in crate::ordinary_profile::native) fn apply_existing(&self, t: &mut Value) -> Result<()> {
    let action = self;
    let rows = items(t)?;
    if rows.iter().any(|r| r.delivery == "sending") { return Err(Stale); }
    let require = |id: &str| rows.iter().position(|r| r.id == id).ok_or(Stale);
    let mut hold = false;
    match action {
        SavedQueueChange::AddDraft | SavedQueueChange::Handoff { .. } | SavedQueueChange::EditFiles { .. } => return Err(Unsupported),
        SavedQueueChange::SetEnabled(enabled) => {
            t["queueEnabled"] = json!(enabled);
            hold = true;
        }
        SavedQueueChange::Pause => hold = true,
        SavedQueueChange::Move { item, before } => {
            let i = require(item)?;
            if before.as_deref() != Some(item) {
                if let Some(b) = before {
                    require(b)?;
                }
                let v = t["promptQueue"].as_array_mut().ok_or(Unsupported)?;
                let row = v.remove(i);
                let at = before
                    .as_ref()
                    .and_then(|id| v.iter().position(|r| r["id"] == *id))
                    .unwrap_or(v.len());
                v.insert(at, row);
            }
        }
        SavedQueueChange::BeginEdit(id) => {
            if !rows[require(id)?].editable {
                return Err(Unsupported);
            }
            hold = true;
        }
        SavedQueueChange::Edit { item, text } | SavedQueueChange::EditPrompt { item, text, .. } => {
            let i = require(item)?;
            let r = &rows[i];
            let mode = match action {
                SavedQueueChange::EditPrompt { mode, .. } => mode.as_str(),
                _ => r.mode.as_str(),
            };
            if t["queuePaused"] != true
                || t["queueHold"] != true
                || !r.editable
                || !clean_text(text)
                || !matches!(mode, "plan" | "chat")
                || trim(text).is_empty()
                || matches!(action, SavedQueueChange::Edit { .. }) && trim(text) != text
            {
                return Err(Unsupported);
            }
            t["promptQueue"][i]["text"] = json!(text);
            t["promptQueue"][i]["mode"] = json!(mode);
            t["promptQueue"][i]["revision"] = json!(r.revision + 1);
            hold = true;
        }
        SavedQueueChange::Remove(id) => {
            let i = require(id)?;
            if !rows[i].removable {
                return Err(Unsupported);
            }
            t["promptQueue"]
                .as_array_mut()
                .ok_or(Unsupported)?
                .remove(i);
        }
    }
    if hold {
        t["queueHold"] = json!(true);
        t["queuePaused"] = json!(true);
    }
    items(t)?;
    Ok(())
    }
}

impl SavedQueue {
    // A gallery is read-only and can be opened during a turn. Use the queue's
    // item validator and exact persisted draft key without granting edit rights.
    // The caller authenticates the selected task and project in this transaction.
    pub(in crate::ordinary_profile::native::closed_code_composer) fn gallery_prompts(
        db: &Connection,
        project: &str,
        task: &str,
    ) -> Result<Vec<(Option<String>, Value)>> {
        if !valid_id(project) || !valid_id(task) || task == "new" {
            return Err(Unsupported);
        }
        let raw: Option<String> = db.query_row(
            "SELECT CASE WHEN json_type(json,'$.promptQueue')='array'
                         AND length(CAST(json_extract(json,'$.promptQueue') AS BLOB))<=?3
                         THEN json_extract(json,'$.promptQueue') END
             FROM tasks WHERE id=?1 AND json_extract(json,'$.id')=?1
                 AND json_extract(json,'$.projectId')=?2 AND length(CAST(json AS BLOB))<=?4",
            params![task, project, DRAFT_LIMIT, MEMBERS_LIMIT],
            |row| row.get(0),
        )?;
        let mut result = Vec::new();
        if let Some(queue) = raw.as_deref().map(json_value).transpose()? {
            let record = json!({"promptQueue":queue});
            if let Ok(verified) = items(&record) {
                for (row, prompt) in verified.into_iter().zip(record["promptQueue"].as_array().into_iter().flatten()) {
                    if row.images != 0 && super::super::check_fork_media(prompt).is_ok() {
                        result.push((Some(row.id), prompt.clone()));
                    }
                }
            }
        }
        if let Some(raw) = draft_row(db, project, task)? {
            let draft = json_value(&raw)?;
            if draft.as_object().is_some_and(|map| map.keys().all(|k| {
                matches!(k.as_str(), "text" | "mode" | "files" | "images" | "annotations" | "updatedAt")
            })) && draft["text"].as_str().is_some_and(clean_text)
                && draft.get("mode").is_none_or(|v| matches!(v.as_str(), Some("chat" | "plan")))
                && draft.get("files").is_none_or(Value::is_array)
                && draft["images"].as_array().is_some_and(|images| !images.is_empty())
                && super::super::check_fork_media(&draft).is_ok()
            {
                result.push((None, draft));
            }
        }
        Ok(result)
    }
}
