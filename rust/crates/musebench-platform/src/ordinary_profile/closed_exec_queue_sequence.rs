use super::*;
use std::collections::BTreeSet;

/// This receipt is private to this process and is produced after committing the
/// preceding turn. An unrelated edit or a copied result cannot advance a queue.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SequenceBasis {
    file: Identity,
    epoch: u64,
    change: [u8; 4],
    modified: u64,
    bytes: u64,
    source: [u8; 32],
}
impl SequenceBasis {
    pub(super) fn read(s: &Source) -> Self {
        let mut h = Sha256::new();
        for part in [&s.rows.task, &s.rows.app, &s.rows.project] {
            h.update((part.len() as u64).to_le_bytes());
            h.update(part.as_bytes());
        }
        if let Some(draft) = &s.rows.draft {
            h.update([1]);
            h.update(draft.as_bytes());
        }
        Self {
            file: s.file,
            epoch: s.epoch,
            change: s.stamp.counter,
            modified: s.stamp.modified,
            bytes: s.stamp.bytes,
            source: h.finalize().into(),
        }
    }
}
#[derive(Debug)]
pub struct ReviewedQueueStep {
    pub id: String,
    pub revision: u64,
    pub text: String,
    pub reasoning: String,
    pub model: Option<String>,
    pub budget: String,
    pub steps: u16,
    pub minutes: u16,
}
pub struct SavedQueueSequence {
    profile: Arc<OrdinaryProfile>,
    mode: RestrictedTurnMode,
    project: String,
    task: String,
    first: Option<SavedExecReview>,
    expected: SequenceBasis,
    workspace_revision: String,
    rows: Vec<Value>,
    steps: Vec<ReviewedQueueStep>,
    consumed: usize,
    awaiting: bool,
    last_receipt: Option<String>,
}
impl SavedExecReview {
    pub(in crate::ordinary_profile::native) fn retained_queue(
        profile: Arc<OrdinaryProfile>,
        project: &str,
        task: &str,
        deadline: Instant,
    ) -> Result<SavedQueue> {
        Self::inspect_retained_queue(profile, project, task, deadline, false, |_, queue, _| Ok(queue))
    }

    pub(in crate::ordinary_profile::native::closed_code_composer) fn inspect_retained_queue<T>(
        profile: Arc<OrdinaryProfile>,
        project: &str,
        task: &str,
        deadline: Instant,
        media: bool,
        inspect: impl FnOnce(&OrdinarySourceRoots, SavedQueue, &Value) -> Result<T>,
    ) -> Result<T> {
        if !valid_id(project) || !valid_id(task) {
            return Err(Unsupported);
        }
        let roots = OrdinarySourceRoots::prepare(profile)?;
        let (file, stamp, epoch, raw) = read_closed_db(&roots, deadline, |db| {
            let raw = rows(db, project, task)?;
            if media {
                for record in [&raw.app, &raw.task, &raw.project] {
                    SavedQueue::validate_retained_media_record(db, record)?;
                }
            }
            Ok(raw)
        })?;
        let (a, t, p) = (parse(&raw.app)?, parse(&raw.task)?, parse(&raw.project)?);
        if !t["runs"].as_array().is_some_and(|v| !v.is_empty()) {
            return Err(Unsupported);
        }
        state(&a, &t, &p, None)?;
        let root = p["root"].as_str().ok_or(Unsupported)?;
        let workspace = roots.hold_project_workspace(root)?;
        let queue = SavedQueue::retained(
            project,
            task,
            file,
            &stamp,
            epoch,
            &raw.task,
            raw.draft.as_deref(),
        )?.bind_retained_media(&roots, &workspace);
        let output = inspect(&roots, queue, &t)?;
        let (next_file, next_stamp, next_epoch, confirmed) =
            read_closed_db(&roots, deadline, |db| rows(db, project, task))?;
        roots.check_project_workspace(&workspace)?;
        if next_file != file || stamp != next_stamp || epoch != next_epoch || raw != confirmed {
            return Err(Stale);
        }
        Ok(output)
    }
}
impl SavedQueueSequence {
    pub fn load(
        profile: Arc<OrdinaryProfile>,
        project: &str,
        task: &str,
        queue: &SavedQueue,
        deadline: Instant,
    ) -> Result<Self> {
        Self::load_mode(
            profile,
            project,
            task,
            queue,
            RestrictedTurnMode::Plan,
            deadline,
        )
    }
    /// A Chat may change files. Expose its prepared input for a separate
    /// confirmation, never as part of a batch of read-only Plans.
    pub fn load_chat_head(
        profile: Arc<OrdinaryProfile>,
        project: &str,
        task: &str,
        queue: &SavedQueue,
        deadline: Instant,
    ) -> Result<Self> {
        Self::load_mode(
            profile,
            project,
            task,
            queue,
            RestrictedTurnMode::ChatNoShell,
            deadline,
        )
    }
    fn load_mode(
        profile: Arc<OrdinaryProfile>,
        project: &str,
        task: &str,
        queue: &SavedQueue,
        mode: RestrictedTurnMode,
        deadline: Instant,
    ) -> Result<Self> {
        let first = SavedExecReview::load_source(
            profile.clone(),
            project,
            task,
            Some((queue, mode)),
            None,
            None,
            None,
            deadline,
        )?;
        let t = parse(&first.source.rows.task)?;
        let items = t["promptQueue"].as_array().ok_or(Unsupported)?.clone();
        if !queue.held || first.input.mode != mode || queue.rows.len() != items.len() {
            return Err(Stale);
        }
        let mut steps = Vec::new();
        let mut ids = BTreeSet::new();
        for row in &items {
            if !row["id"]
                .as_str()
                .is_some_and(|id| valid_id(id) && ids.insert(id))
            {
                return Err(Unsupported);
            }
        }
        // The unread suffix remains fingerprinted. Unsupported rows are never
        // dropped, coerced or accidentally authorized by a shorter UI excerpt.
        let limit = if mode == RestrictedTurnMode::ChatNoShell {
            1
        } else {
            items.len()
        };
        for i in 0..limit {
            let mut remaining = t.clone();
            remaining["promptQueue"] = json!(&items[i..]);
            let mut reviewed = queue.clone();
            reviewed.rows.drain(..i);
            let Ok((_, _, opts)) = QueuedPlan::review(&remaining, &reviewed, mode) else {
                break;
            };
            let row = &items[i];
            let Some(text) = row["text"].as_str().filter(|s| {
                !s.trim().is_empty() && !s.contains('\0') && s.encode_utf16().count() <= 16000
            }) else {
                break;
            };
            if validate_options(&opts, true).is_err() {
                break;
            }
            let reasoning = opts["reasoning"].as_str().ok_or(Unsupported)?;
            let model = opts.get("model").and_then(Value::as_str);
            let budget = opts["budget"].as_str().unwrap_or("extended");
            let (n, m) = match budget {
                "standard" => (8, 3),
                "extended" => (32, 15),
                "deep" => (96, 45),
                _ => break,
            };
            steps.push(ReviewedQueueStep {
                id: reviewed.rows[0].id.clone(),
                revision: reviewed.rows[0].revision,
                text: text.into(),
                reasoning: reasoning.into(),
                model: model.map(str::to_owned),
                budget: budget.into(),
                steps: n,
                minutes: m,
            });
        }
        if steps.is_empty() {
            return Err(Unsupported);
        }
        let expected = SequenceBasis::read(&first.source);
        Ok(Self {
            profile,
            mode,
            project: project.into(),
            task: task.into(),
            workspace_revision: first.prepared.revision.clone(),
            first: Some(first),
            expected,
            rows: items,
            steps,
            consumed: 0,
            awaiting: false,
            last_receipt: None,
        })
    }
    pub fn steps(&self) -> &[ReviewedQueueStep] {
        &self.steps
    }
    pub fn reviewed_chat(&self) -> Option<&SavedExecInput> {
        if self.mode != RestrictedTurnMode::ChatNoShell || self.steps.len() != 1 {
            return None;
        }
        self.first.as_ref().map(SavedExecReview::input)
    }
    pub fn matches_review(&self, queue: &SavedQueue) -> bool {
        let Some(first) = &self.first else {
            return false;
        };
        let s = &first.source;
        queue.held
            && queue.rows.len() == self.rows.len()
            && queue
                .check_turn_review(
                    &self.project,
                    &self.task,
                    s.file,
                    &s.stamp,
                    s.epoch,
                    &s.rows.task,
                    s.rows.draft.as_deref(),
                )
                .is_ok()
            && self.rows.iter().zip(&queue.rows).all(|(raw, row)| {
                raw["id"] == row.id
                    && raw["text"] == row.text
                    && raw["mode"] == row.mode
                    && raw.get("revision").map_or(Some(0), Value::as_u64) == Some(row.revision)
            })
    }
    pub fn unreviewed_count(&self) -> usize {
        self.rows.len() - self.steps.len()
    }
    pub fn project_id(&self) -> &str {
        &self.project
    }
    pub fn task_id(&self) -> &str {
        &self.task
    }
    pub fn next_turn(&mut self, deadline: Instant) -> Result<Option<SavedExecReview>> {
        // The public sequence iterator remains Plan-only. A Chat can only
        // be consumed through the separately confirmed restricted grant.
        if self.mode != RestrictedTurnMode::Plan {
            return Err(Unsupported);
        }
        self.next_restricted_turn(deadline)
    }
    fn next_restricted_turn(&mut self, deadline: Instant) -> Result<Option<SavedExecReview>> {
        if self.awaiting {
            return Err(Unknown);
        }
        if self.consumed == self.steps.len() {
            return Ok(None);
        }
        let mut turn = if let Some(first) = self.first.take() {
            first
        } else {
            if self.mode != RestrictedTurnMode::Plan {
                return Err(Stale);
            }
            let q = OrdinarySavedNavigation::review_queue(
                self.profile.clone(),
                &self.project,
                &self.task,
                deadline,
            )?;
            SavedExecReview::load_queue_head(
                self.profile.clone(),
                &self.project,
                &self.task,
                &q,
                deadline,
            )?
        };
        turn.source.current(deadline)?;
        if self.expected != SequenceBasis::read(&turn.source)
            || turn.prepared.revision != self.workspace_revision
        {
            return Err(Stale);
        }
        let t = parse(&turn.source.rows.task)?;
        let step = &self.steps[self.consumed];
        if t["promptQueue"] != json!(&self.rows[self.consumed..])
            || turn.input.draft_text != step.text
            || turn.input.mode != self.mode
            || turn.input.approval != "ask"
            || turn.input.reasoning != step.reasoning
            || turn.input.model != step.model
            || turn.input.budget.as_deref().unwrap_or("extended") != step.budget
            || t["archived"] == true
            || self.consumed > 0
                && (t["runtimeComplete"] != true
                    || t["runs"]
                        .as_array()
                        .and_then(|a| a.last())
                        .is_none_or(|r| r["id"].as_str() != self.last_receipt.as_deref()))
        {
            return Err(Stale);
        }
        let marker = turn.input.queued.as_mut().ok_or(Unsupported)?;
        if marker.id != step.id
            || marker.single_chat
            || marker.chat_no_shell != (self.mode == RestrictedTurnMode::ChatNoShell)
            || marker.chat_no_shell && (self.consumed != 0 || self.steps.len() != 1)
        {
            return Err(Stale);
        }
        marker.resumed = true;
        self.awaiting = true;
        self.consumed += 1;
        Ok(Some(turn))
    }
    pub fn confirm_completed(&mut self, result: &SavedExecResult) -> Result<()> {
        if !self.awaiting
            || result.result != "completed"
            || result.acceptance != "accepted"
            || !result.cleanup_confirmed
        {
            return Err(Unknown);
        }
        let proof = result.sequence_source.as_ref().ok_or(Stale)?;
        let head = &self.steps[self.consumed - 1];
        if proof.0 != head.id || proof.1 != self.expected {
            return Err(Stale);
        }
        self.expected = proof.2.clone();
        self.last_receipt = Some(result.prompt_id.clone());
        self.awaiting = false;
        Ok(())
    }
}

mod public {
    include!("closed_exec_queue_grant.rs");
}
pub use public::{QueueResumeState, RetainedQueueResume};
