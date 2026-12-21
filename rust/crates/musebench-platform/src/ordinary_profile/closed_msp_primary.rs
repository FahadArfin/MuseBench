use super::super::{exec_turn, recent_context, navigation, prompt_media::PromptMedia};
use super::child_receipts::{ChildDispatchToken, DispatchProof};
use super::*;
use crate::process::{InteractiveMspSession, InteractiveTurnOwner};

/// This grant is constructed only after the persisted prompt and its source snapshot
/// have been verified. The actor consumes its wire token at most once.
pub struct PendingInteractiveTurn {
    owner: InteractiveTurnOwner,
    opening: String,
    project: String,
    task: String,
    session: String,
    command: String,
    model_command:String,
    prompt: String,
    model: String,
    reasoning: String,
    wire: String,
    pictures: Arc<[(String,String)]>,
    draft: Value,
    recent: Option<Value>,
    queue: Option<queue_claim::QueueClaim>,
    mobile: bool,
    files: Value,
    observed: std::sync::atomic::AtomicU64,
    issued: std::sync::atomic::AtomicBool,
    dispatch: Arc<DispatchProof>,
}
impl PendingInteractiveTurn {
    pub(crate) fn model_command_id(&self)->&str{&self.model_command}
    pub fn command_id(&self) -> &str {
        &self.command
    }
    pub fn project_id(&self) -> &str {
        &self.project
    }
    pub fn task_id(&self) -> &str {
        &self.task
    }
    pub fn session_id(&self) -> &str {
        &self.session
    }
    pub fn prompt_id(&self) -> &str {
        &self.prompt
    }
    pub(crate) fn actor_owner(&self) -> &InteractiveTurnOwner {
        &self.owner
    }
    pub(crate) fn opening_command(&self) -> &str {
        &self.opening
    }
    pub(crate) fn wire_text(&self) -> &str {
        &self.wire
    }
    pub(crate) fn pictures(&self)->&Arc<[(String,String)]>{&self.pictures}
    pub(crate) fn model(&self) -> Option<&str> {
        Some(&self.model)
    }
    pub(crate) fn reasoning(&self) -> &str {
        &self.reasoning
    }
    pub(crate) fn take_dispatch_token(&self) -> Result<ChildDispatchToken> {
        self.dispatch.claim()
    }
}

/// The editor retains the exact selected peer and original draft preimage. No
/// native process, source read or turn begins as a side effect of opening it.
pub struct PrimaryDraftReview {
    opening: String,
    session: String,
    project: String,
    task: String,
    basis: String,
    raw: Option<String>,
    value: Value,
}
// Mirrors App.tsx submitMessage and queueMessage, including JavaScript whitespace.
fn submission_text<'a>(draft: &Value, input: &'a str) -> Option<&'a str> {
    let text = input.trim_matches(|c: char| c == '\u{feff}' || c != '\u{85}' && c.is_whitespace());
    if !text.is_empty() {
        Some(text)
    } else if draft["annotations"].as_array().is_some_and(|notes| !notes.is_empty()) {
        Some("Please address the attached page annotations.")
    } else if draft["images"].as_array().is_some_and(|images| images.iter().any(|image|
        image.pointer("/annotation/marks").and_then(Value::as_array).is_some_and(|marks| !marks.is_empty())
    )) {
        Some("Please address the feedback on the annotated images.")
    } else {
        None
    }
}
impl PrimaryDraftReview {
    pub fn submission_text_for<'a>(&self, input: &'a str) -> Option<&'a str> {
        submission_text(&self.value, input)
    }
    pub fn submission_text(&self) -> Option<&str> {
        self.submission_text_for(self.text())
    }
    pub fn image_ids(&self)->impl Iterator<Item=&str>{self.value["images"].as_array().into_iter().flatten().filter_map(|i|i["id"].as_str())}
    pub fn browser_notes(&self)->impl Iterator<Item=(&str,&str,&str)>{self.value["annotations"].as_array().into_iter().flatten().filter_map(|a|Some((a["id"].as_str()?,a["page"].as_str()?,a["note"].as_str()?)))}
    pub fn image_names(&self)->impl Iterator<Item=&str>{self.value["images"].as_array().into_iter().flatten().filter_map(|i|i["name"].as_str())}
    pub fn annotation_count(&self)->usize{self.value["annotations"].as_array().map_or(0,Vec::len)}
    pub fn has_references(&self)->bool{["images","annotations","files"].iter().any(|k|self.value[*k].as_array().is_some_and(|a|!a.is_empty()))}
    pub fn text(&self) -> &str {
        self.value["text"].as_str().unwrap_or("")
    }
}

pub struct PrimaryTurnReview {
    mobile: bool,
    media: PromptMedia,
    draft: PrimaryDraftReview,
    recent: Option<Value>,
    prepared: exec_turn::PreparedContext,
    model: String,
    reasoning: String,
}
impl PrimaryTurnReview {
    pub fn image_names(&self)->impl Iterator<Item=&str>{self.draft.image_names()}
    pub fn annotation_count(&self)->usize{self.draft.annotation_count()}
    pub fn draft_text(&self) -> &str {
        self.draft.text()
    }
    pub fn text(&self) -> &str {
        if self.mobile { self.draft.text() } else { self.draft.submission_text().expect("reviewed submission") }
    }
    pub fn model(&self) -> &str {
        &self.model
    }
    pub fn reasoning(&self) -> &str {
        &self.reasoning
    }
    pub fn context(&self) -> &Value {
        &self.prepared.summary
    }
}
fn saved_draft(
    db: &Connection,
    _app: &Value,
    project: &str,
    task: &str,
) -> Result<(Option<String>, Value)> {
    let key = format!("{project}:{task}");
    let row: Option<Option<String>> = db.query_row(
        "SELECT CASE WHEN length(CAST(json AS BLOB))<=1048576 THEN json END FROM code_drafts WHERE draft_key=?1", [&key], |row|row.get(0)
    ).optional()?;
    let raw = row.map(|s| s.ok_or(Unsupported)).transpose()?;
    let parsed = raw
        .as_ref()
        .map(|text| serde_json::from_str::<Value>(text).map_err(|_| Unsupported))
        .transpose()?;
    // Acknowledged composer edits update code_drafts immediately. The original
    // app.drafts mirror may lag until the next controller publication.
    let value = parsed.unwrap_or_else(
        || json!({"text":"","mode":"chat","images":[],"annotations":[],"files":[]}),
    );
    if value["mode"] != "chat"
        || value["text"]
            .as_str()
            .is_none_or(|s| s.contains('\0') || s.encode_utf16().count() > 16000)

    {
        return Err(Unsupported);
    }
    navigation::check_fork_media(&value)?;
    super::super::draft_files::references(&value)?;
    Ok((raw, value))
}
pub(super) mod records {
    include!("closed_msp_primary_records.rs");
}
include!("closed_msp_context_review.rs");
include!("closed_msp_primary_dispatch.rs");
include!("closed_msp_primary_images.rs");
include!("closed_msp_primary_files.rs");
include!("closed_msp_primary_options.rs");
fn current_app(db: &Connection) -> Result<Value> {
    let raw: String = db.query_row(
        "SELECT json FROM app WHERE id=1 AND length(CAST(json AS BLOB))<=?1",
        [MEMBERS_LIMIT],
        |row| row.get(0),
    )?;
    serde_json::from_str(&raw).map_err(|_| Unsupported)
}
fn now(db: &Connection) -> Result<String> {
    Ok(
        db.query_row("SELECT strftime('%Y-%m-%dT%H:%M:%fZ','now')", [], |r| {
            r.get(0)
        })?,
    )
}
impl OrdinaryMspSession {
    fn selected_primary(&self, peer: &InteractiveMspSession, deadline: Instant) -> Result<Value> {
        retained_grant::current(self, peer, deadline).map_err(|_| Stale)?;
        let row = self.task_record()?;
        let app = self.source.read_owned(deadline, |db| current_app(db))?;
        if self.recovery
            || self.restored_turn.is_some()
            || app["task"]["id"] != self.task_id()
            || app["activeProject"]["id"] != self.project_id()
            || row["nativeSession"]["id"] != self.id
            || row["nativeSession"]["status"] != "ready"
            || !row["reviewContract"].is_null()
            || row["runs"].as_array().is_some_and(|rs| {
                rs.iter()
                    .any(|r| matches!(r["status"].as_str(), Some("queued" | "working" | "waiting")))
            })
        {
            return Err(Stale);
        }
        Ok(row)
    }
    pub fn review_primary_draft(
        &self,
        peer: &InteractiveMspSession,
        deadline: Instant,
    ) -> Result<PrimaryDraftReview> {
        self.selected_primary(peer, deadline)?;
        self.source.read_owned(deadline, |db| {
            let app = current_app(db)?;
            let (raw, value) = saved_draft(db, &app, self.project_id(), self.task_id())?;
            Ok(PrimaryDraftReview {
                opening: self.opening_command.clone(),
                session: self.id.clone(),
                project: self.project_id().into(),
                task: self.task_id().into(),
                basis: self.source.basis.task.clone(),
                raw,
                value,
            })
        })
    }
    fn matches_primary(&self, review: &PrimaryDraftReview) -> bool {
        review.opening == self.opening_command
            && review.session == self.id
            && review.project == self.source.project
            && review.task == self.source.task
            && review.basis == self.source.basis.task
    }
}
