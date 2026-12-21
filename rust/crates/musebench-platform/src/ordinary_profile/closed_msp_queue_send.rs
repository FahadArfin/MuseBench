use super::*;
use super::queue_claim::QueueClaim;
use crate::ordinary_profile::{SavedQueue, SavedQueueChange};

pub struct PrimaryQueueTurnReview {
    pub(super) draft: PrimaryDraftReview,
    pub(super) claim: QueueClaim,
    pub(super) row: Value,
    pub(super) media: PromptMedia,
    pub(super) recent: Option<Value>,
    pub(super) prepared: exec_turn::PreparedContext,
    pub(super) model: String,
    pub(super) reasoning: String,
}
impl PrimaryQueueTurnReview {
    pub fn position(&self) -> usize { self.claim.position }
    pub fn revision(&self) -> u64 { self.row["revision"].as_u64().unwrap_or(0) }
    pub fn text(&self) -> &str { self.draft.text() }
    pub fn context(&self) -> &Value { &self.prepared.summary }
    pub fn model(&self) -> &str { &self.model }
    pub fn reasoning(&self) -> &str { &self.reasoning }
    pub fn files(&self) -> impl Iterator<Item=&str> { self.draft.value["files"].as_array().into_iter().flatten().filter_map(|f| f["path"].as_str()) }
    pub fn image_names(&self) -> impl Iterator<Item=&str> { self.draft.image_names() }
    pub fn annotation_count(&self) -> usize { self.draft.annotation_count() }
    pub fn browser_notes(&self) -> impl Iterator<Item=(&str,&str,&str)> { self.draft.browser_notes() }
}
impl OrdinaryMspSession {
    // A live queue belongs to a particular foreground turn. Never use the
    // idle send path to change it, or rebase an action on a different row.
    pub fn live_prompt_queue(
        &self, peer: &InteractiveMspSession, root: &str, deadline: Instant,
    ) -> Result<(SavedQueue, Vec<bool>)> {
        retained_grant::current(self, peer, deadline).map_err(|_| Stale)?;
        if self.owned_active_turn_id() != Some(root) { return Err(Stale); }
        let review = self.steering_base(peer, 0, deadline)?;
        let source = &self.source;
        let queue = SavedQueue::retained(self.project_id(), self.task_id(), source.file,
            &source.stamp, source.epoch, &source.basis.task, None)?;
        if !queue.held && !queue.rows.is_empty() { return Err(Unsupported); }
        let mut ready = vec![false; queue.rows.len()];
        for (i, head) in review.queue_choices() {
            if let Some(row) = queue.rows.get(i) {
                ready[i] = review.can_steer && head.id == row.id && head.revision == row.revision;
            }
        }
        Ok((queue, ready))
    }

    pub fn change_live_prompt_queue(
        &mut self, peer: &InteractiveMspSession, root: &str, view: &SavedQueue,
        action: SavedQueueChange, deadline: Instant,
    ) -> Result<(SavedQueue, Vec<bool>)> {
        if !matches!(action, SavedQueueChange::Move { .. } | SavedQueueChange::Remove(_) | SavedQueueChange::EditPrompt { .. }) {
            return Err(Unsupported);
        }
        let (queue, _) = self.live_prompt_queue(peer, root, deadline)?;
        if !queue.same_review(view) { return Err(Stale); }
        let selected = self.task_record()?;
        if selected["mode"] != "muse" || selected["archived"] == true
            || selected["goal"]["driver"]["armed"] == true || !selected["reviewContract"].is_null()
            || selected["nativeSession"]["id"] != self.id
            || queue.rows.iter().any(|row| matches!(row.delivery.as_str(), "unknown" | "sending")) {
            return Err(Unsupported);
        }
        let (project, chat) = (self.project_id().to_owned(), self.task_id().to_owned());
        self.commit_connected_queue(peer, Some(root), deadline, 0, |_, task, app| {
            if *task != selected || app["activeProject"]["id"] != project || app["task"]["id"] != chat {
                return Err(Stale);
            }
            action.apply_existing(task)
        })?;
        self.live_prompt_queue(peer, root, deadline).map_err(|_| Unknown)
    }

    pub fn primary_queue_choices(
        &self, peer: &InteractiveMspSession, deadline: Instant,
    ) -> Result<(SavedQueue, Vec<bool>)> {
        let task = self.selected_primary(peer, deadline)?;
        let source = &self.source;
        let choices = SavedQueue::retained(self.project_id(), self.task_id(), source.file,
            &source.stamp, source.epoch, &source.basis.task, None)?;
        if !choices.held && !choices.rows.is_empty() { return Err(Unsupported); }
        let ready = (0..choices.rows.len()).map(|i| QueueClaim::review_at(&task, &self.id, i).is_ok()).collect();
        Ok((choices, ready))
    }
    pub fn change_connected_queue(
        &mut self, peer: &InteractiveMspSession, view: &SavedQueue, action: SavedQueueChange, deadline: Instant,
    ) -> Result<(SavedQueue, Vec<bool>)> {
        self.change_connected_queue_inner(peer, view, action, deadline, 0)
    }

    #[cfg(test)]
    pub(in crate::ordinary_profile::native) fn fixture_change_lost_ack(
        &mut self, peer: &InteractiveMspSession, view: &SavedQueue,
        action: SavedQueueChange, mismatch: bool, deadline: Instant,
    ) -> Result<(SavedQueue, Vec<bool>)> {
        self.change_connected_queue_inner(peer, view, action, deadline, if mismatch { 2 } else { 1 })
    }

    fn change_connected_queue_inner(
        &mut self, peer: &InteractiveMspSession, view: &SavedQueue,
        action: SavedQueueChange, deadline: Instant, injection: u8,
    ) -> Result<(SavedQueue, Vec<bool>)> {
        let selected = self.selected_primary(peer, deadline)?;
        let source = &self.source;
        view.check_turn_review(self.project_id(), self.task_id(), source.file,
            &source.stamp, source.epoch, &source.basis.task, None)?;
        if selected["mode"] != "muse" || selected["archived"] == true || selected["goal"]["driver"]["armed"] == true {
            return Err(Unsupported);
        }
        let (project, chat) = (self.project_id().to_owned(), self.task_id().to_owned());
        self.commit_connected_queue(peer, None, deadline, injection, |_, task, app| {
            if *task != selected || app["activeProject"]["id"] != project || app["task"]["id"] != chat {
                return Err(Stale);
            }
            action.apply_existing(task)
        })?;
        self.primary_queue_choices(peer, deadline).map_err(|_| Unknown)
    }
    pub fn review_selected_queue_turn(
        &self, peer: &InteractiveMspSession, position: usize, id: &str, revision: u64, deadline: Instant,
    ) -> Result<PrimaryQueueTurnReview> {
        let (review, _) = self.primary_queue_prompt(peer, position, deadline)?;
        if review.row["id"] != id || review.revision() != revision { return Err(Stale); }
        Ok(review)
    }
    pub fn review_primary_queue_turn(&self, peer: &InteractiveMspSession, deadline: Instant) -> Result<PrimaryQueueTurnReview> {
        self.primary_queue_prompt(peer, 0, deadline).map(|(review, _)| review)
    }
    fn primary_queue_prompt(&self, peer: &InteractiveMspSession, position: usize, deadline: Instant) -> Result<(PrimaryQueueTurnReview, navigation::PromptImages)> {
        let task = self.selected_primary(peer, deadline)?;
        let (claim, row) = if position == 0 { QueueClaim::review(&task, &self.id)? }
            else { QueueClaim::review_at(&task, &self.id, position)? };
        let text = row["text"].as_str().ok_or(Unsupported)?.to_owned();
        let opts = &row["runOptions"];
        let reasoning = opts["reasoning"].as_str().ok_or(Unsupported)?.to_owned();
        let model = peer.review_start(opts["model"].as_str(), &reasoning, deadline).map_err(|_| Unsupported)?;
        let recent = if row["recentContext"].is_null() { None } else {
            Some(recent_context::normalized(&task, &self.id, &row["recentContext"])?)
        };
        let refs = super::super::super::draft_files::references(&row)?;
        let media = PromptMedia::read(&row)?;
        let images = navigation::prompt_images(&self.source.roots, self.project_id(), &row, deadline)?;
        let draft = PrimaryDraftReview { opening:self.opening_command.clone(), session:self.id.clone(),
            project:self.project_id().into(), task:self.task_id().into(), basis:self.source.basis.task.clone(), raw:None,
            value:json!({"text":text,"mode":"chat","files":refs,"images":media.images,"annotations":media.annotations}) };
        let prepared = self.source.read_owned(deadline, |db| {
            let app = current_app(db)?;
            if app["activeProject"]["id"] != draft.project || app["task"]["id"] != draft.task { return Err(Stale); }
            let project = app["projects"].as_array().and_then(|p| p.iter().find(|p| p["id"] == draft.project)).ok_or(Stale)?;
            exec_turn::primary_records_eligible(db, &draft.task)?;
            exec_turn::assemble_primary_context(&task, project, app["memories"].as_str().ok_or(Unsupported)?, draft.text(), &refs,
                &self.source.roots, &self.source.workspace, task["nativeSession"]["seeded"] == true, recent.as_ref(), Some(&media), deadline)
        })?;
        Ok((PrimaryQueueTurnReview { draft, claim, row, recent, prepared, media, model, reasoning }, images))
    }
    pub fn begin_primary_queue_turn(&mut self, peer: &InteractiveMspSession, review: PrimaryQueueTurnReview, deadline: Instant) -> Result<PendingInteractiveTurn> {
        if peer.restored_queue_held() { return Err(Stale); }
        let (fresh, images) = self.primary_queue_prompt(peer, review.position(), deadline)?;
        if !self.matches_primary(&review.draft) || fresh.claim != review.claim || fresh.row != review.row
            || fresh.model != review.model || fresh.reasoning != review.reasoning || fresh.recent != review.recent
            || fresh.prepared.summary != review.prepared.summary || fresh.prepared.files != review.prepared.files
            || fresh.prepared.prompt != review.prepared.prompt { return Err(Stale); }
        let version = peer.opened().verified_host_version().ok_or(Stale)?;
        let roots = self.source.roots.clone();
        let snapshot = Arc::new(exec_turn::ReviewedCheckout::open(&roots, self.workspace_root(), deadline)?);
        if snapshot.revision() != review.prepared.revision || snapshot.files() != &review.prepared.files { return Err(Stale); }
        let (command, prompt, model_command) = (command_uuid_v7()?, command_uuid_v7()?,command_uuid_v7()?);
        let mut evicted = Vec::new();
        self.source.edit_with_app(deadline, |db, task, app| {
            snapshot.verify(&roots, deadline)?;
            images.verify(&roots, deadline)?;
            let (claim, row) = QueueClaim::review_at(task, &review.draft.session, review.position())?;
            if claim != review.claim || row != review.row { return Err(Stale); }
            evicted = records::begin_queue(db, task, app, &prompt, &command, &review, version)?;
            Ok(())
        }, |_| Ok(()))?;
        self.source.transaction.as_ref().ok_or(Unknown)?.bind(Some(&self.id), Some(&prompt)).map_err(|_| Unknown)?;
        if !evicted.is_empty() {
            self.source.read_owned(deadline, |db| {
                for image in &evicted {
                    super::navigation::release_removed_images(db, &roots, &review.draft.project, &json!({"images":[image]}), &json!({"images":[]}))?;
                }
                Ok(())
            }).map_err(|_| Unknown)?;
        }
        let pictures = images.wire.clone();
        let grant = DispatchProof::capture_with_source(self, Some(Arc::new(move |until| { images.verify(&roots, until)?; snapshot.verify(&roots, until) }))).map_err(|_| Unknown)?;
        Ok(PendingInteractiveTurn { owner:peer.turn_owner(), opening:self.opening_command.clone(), project:review.draft.project,
            task:review.draft.task, session:self.id.clone(), command, prompt, model_command, model:review.model, reasoning:review.reasoning,
            wire:review.prepared.prompt, pictures, draft:review.draft.value, recent:review.recent, queue:Some(review.claim), mobile:false, files:review.prepared.files,
            observed:std::sync::atomic::AtomicU64::new(0), issued:std::sync::atomic::AtomicBool::new(false), dispatch:grant })
    }
}
