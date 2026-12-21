use super::*;
use musebench_core::work::document::js_whitespace;

const ANNOTATION_REQUEST: &str = "Please address the attached page annotations.";

#[derive(PartialEq)]
pub(super) struct Correction {
    project: String,
    task: String,
    turn: String,
    raw: String,
    pub(super) input: String,
    pub(super) text: String,
    pub(super) wire: String,
    pub(super) annotations: Value,
    matches_draft: bool,
}

// The retained connection can also serve parked chats. Attaching page content
// requires the selected chat and its authoritative draft, never a mirror alone.
fn selected_draft(db: &Connection, project: &str, task: &str) -> Result<String> {
    let draft = db.query_row(
        "SELECT d.json FROM code_drafts d, app a WHERE a.id=1
         AND json_extract(a.json,'$.activeProject.id')=?1 AND json_extract(a.json,'$.task.id')=?2
         AND json_extract(a.json,'$.task.projectId')=?1
         AND d.draft_key=?3 AND length(CAST(d.json AS BLOB))<=?4",
        params![project, task, format!("{project}:{task}"), DRAFT_LIMIT],
        |r| r.get::<_, String>(0),
    ).optional()?;
    draft.ok_or(Stale)
}

pub(super) fn prepare(
    source: &Source,
    task: &Value,
    turn: &str,
    input: &str,
    deadline: Instant,
) -> Result<Correction> {
    if input.contains('\0') || input.encode_utf16().take(16001).count() > 16000
        || !task["recentContext"]["stagedDigest"].is_null()
    {
        return Err(Unsupported);
    }
    let raw = source.read_owned(deadline, |db| selected_draft(db, &source.project, &source.task))?;
    let draft: Value = serde_json::from_str(&raw).map_err(|_| Unsupported)?;
    let saved_text = draft["text"].as_str().ok_or(Unsupported)?;
    if saved_text.contains('\0') || saved_text.encode_utf16().count() > 16000
        || draft.get("mode").is_some_and(|m| m != "chat")
        || !draft.as_object().is_some_and(|d| d.keys().all(|key| {
            matches!(key.as_str(), "text" | "mode" | "annotations" | "files" | "images" | "updatedAt")
        }))
        || ["files", "images"].iter().any(|key| {
            draft.get(*key).is_some_and(|items| !items.as_array().is_some_and(Vec::is_empty))
        })
    {
        return Err(Unsupported);
    }
    let media = PromptMedia::read(&draft)?;
    if media.references.is_empty() {
        return Err(Unsupported);
    }
    // Match submitMessage only after the selected draft has yielded verified
    // page annotations. Keep the unmodified editor input for stale-review checks.
    let trimmed = input.trim_matches(js_whitespace);
    let text = if trimmed.is_empty() { ANNOTATION_REQUEST } else { trimmed };
    // Both forms use composeChatContext(history=false, nativeSession=true).
    // No image references, workspace paths, or saved draft text enter this input.
    let request = json!({"text":text, "annotations":media.annotations});
    let prepared = context::queue_input(source, task, &request, deadline)?;
    if !prepared.pictures.is_empty() || prepared.fence.is_some() || prepared.revision.is_some() {
        return Err(Unsupported);
    }
    Ok(Correction {
        project: source.project.clone(),
        task: source.task.clone(),
        turn: turn.into(),
        raw,
        input: input.into(),
        text: text.into(),
        wire: prepared.wire,
        annotations: media.annotations,
        matches_draft: saved_text == text,
    })
}

impl Correction {
    pub(super) fn check_draft(&self, db: &Connection) -> Result<()> {
        if selected_draft(db, &self.project, &self.task)? != self.raw {
            return Err(Stale);
        }
        Ok(())
    }
    pub(super) fn fence(self: &Arc<Self>, source: &Source) -> SourceFence {
        let roots = source.roots.clone();
        let file = source.file;
        let captured = self.clone();
        // The dispatch lease holds the deny-write database handle through the
        // native write. Check code_drafts too, since the app mirror can lag.
        Arc::new(move |until| {
            let (current, _, _, ()) = read_closed_db(&roots, until, |db| captured.check_draft(db))?;
            if current != file { return Err(Stale); }
            Ok(())
        })
    }
    pub(super) fn consume_if_unchanged(&self, db: &Connection, app: &mut Value) -> Result<()> {
        if !self.matches_draft {
            return Ok(());
        }
        let key = format!("{}:{}", self.project, self.task);
        let original: Value = serde_json::from_str(&self.raw).map_err(|_| Unsupported)?;
        if app["drafts"].get(&key).is_some_and(|mirror| mirror != &original) {
            return Ok(());
        }
        // A subsequent edit belongs to the user even if the turn accepted
        // the earlier correction. Preserve it and record the accepted message.
        if db.execute(
            "DELETE FROM code_drafts WHERE draft_key=?1 AND json=?2",
            params![key, self.raw],
        )? == 1 {
            if let Some(drafts) = app.get_mut("drafts").and_then(Value::as_object_mut) {
                drafts.remove(&key);
            }
        }
        Ok(())
    }
}

impl SteeringReview {
    pub fn matches_annotation_input(&self, input: &str) -> bool {
        self.annotated.as_ref().is_some_and(|item| item.input == input)
    }
    pub fn annotation_default_request(&self) -> Option<&str> {
        let item = self.annotated.as_ref()?;
        item.input.trim_matches(js_whitespace).is_empty().then_some(item.text.as_str())
    }
    pub fn annotated_correction(&self) -> Option<(&str, &str, usize, bool)> {
        let item = self.annotated.as_ref()?;
        Some((&item.text, &item.wire, item.annotations.as_array()?.len(), item.matches_draft))
    }
    pub(in super::super) fn annotation_params(&self) -> Option<(&str, &Value)> {
        let item = self.annotated.as_ref()?;
        Some((&item.text, &item.annotations))
    }
}

impl OrdinaryMspSession {
    pub fn review_annotated_steering(
        &self,
        peer: &InteractiveMspSession,
        prior: &SteeringReview,
        text: &str,
        deadline: Instant,
    ) -> Result<SteeringReview> {
        let mut current = self.steering_base(peer, prior.position, deadline)?;
        if !prior.can_steer || !current.can_steer || current.command != prior.command
            || current.epoch != prior.epoch || current.turn_id != prior.turn_id
            || current.root_turn != prior.root_turn || current.head != prior.head
        {
            return Err(Stale);
        }
        current.annotated = Some(Arc::new(prepare(
            &self.source, &self.task_record()?, &current.turn_id, text, deadline,
        )?));
        Ok(current)
    }
}
