use super::*;
use gpui_kit::component::{
    input::{InputEvent, Textarea, TextareaState},
};
use musebench_platform::{
    ordinary_profile::{SteeringReview, SteeringSource},
    process::InteractiveSteeringReceipt,
};

#[derive(Default)]
pub(super) struct Steering {
    form: Option<Form>,
    pending_generation: Arc<()>,
    replies: VecDeque<InteractiveSteeringReceipt>,
    // Failed writes may have reached storage. Keep receipts out of automatic retry.
    uncertain_replies: VecDeque<InteractiveSteeringReceipt>,
}
struct Form {
    review: Arc<SteeringReview>,
    input: Entity<TextareaState>,
    _change: Subscription,
    choice: Option<SteeringSource>,
    choice_token: Arc<()>,
    page: usize,
}

fn steering_choice_current<T>(expected_review: &Arc<T>, current_review: &Arc<T>, expected_choice: &Arc<()>, current_choice: &Arc<()>) -> bool {
    Arc::ptr_eq(expected_review, current_review) && Arc::ptr_eq(expected_choice, current_choice)
}

struct SteeringTarget<T> {
    generation: Arc<()>,
    peer: Arc<T>,
    turn: String,
}

impl<T> SteeringTarget<T> {
    fn matches(&self, generation: &Arc<()>, peer: &Arc<T>, turn: Option<&str>, reviewed: &str) -> bool {
        Arc::ptr_eq(&self.generation, generation)
            && Arc::ptr_eq(&self.peer, peer)
            && turn == Some(self.turn.as_str())
            && reviewed == self.turn
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn steering_open_rejects_pending_event_or_replaced_turn() {
    let generation = Arc::new(());
    let peer = Arc::new(());
    let target = SteeringTarget {
        generation: generation.clone(),
        peer: peer.clone(),
        turn: "first".into(),
    };
    assert!(target.matches(&generation, &peer, Some("first"), "first"));
    assert!(!target.matches(&Arc::new(()), &peer, Some("first"), "first"));
    assert!(!target.matches(&generation, &Arc::new(()), Some("first"), "first"));
    assert!(!target.matches(&generation, &peer, Some("next"), "first"));
    assert!(!target.matches(&generation, &peer, None, "first"));
    assert!(!target.matches(&generation, &peer, Some("first"), "next"));
}

struct SteeringInputState {
    same_input: bool,
    empty: bool,
    composing: bool,
    has_choice: bool,
}

fn queued_steering_result_current<T>(expected_review:&Arc<T>, current_review:&Arc<T>,
    expected_choice:&Arc<()>, current_choice:&Arc<()>, state: SteeringInputState)->bool {
    steering_choice_current(expected_review,current_review,expected_choice,current_choice)
        && state.same_input && state.empty && !state.composing && !state.has_choice
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn queued_steering_result_keeps_newer_text_and_composition() {
    let review=Arc::new(()); let choice=Arc::new(());
    let check=|input,empty,composing,chosen|queued_steering_result_current(&review,&review,&choice,&choice, SteeringInputState { same_input: input, empty, composing, has_choice: chosen });
    assert!(check(true,true,false,false));
    assert!(!check(false,true,false,false)); assert!(!check(true,false,false,false));
    assert!(!check(true,true,true,false)); assert!(!check(true,true,false,true));
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn stale_steering_confirmation_cannot_send_a_new_choice() {
    let review = Arc::new(()); let choice = Arc::new(());
    assert!(steering_choice_current(&review, &review, &choice, &choice));
    assert!(!steering_choice_current(&review, &review, &choice, &Arc::new(())));
    assert!(!steering_choice_current(&review, &Arc::new(()), &choice, &choice));
}

impl Steering {
    pub(super) fn reviewing_prompt(&self) -> bool { self.form.is_some() }
    pub(super) fn composing(&self,w:&mut Window,cx:&mut Context<OrdinaryStartupView>)->bool {
        self.form.as_ref().is_some_and(|f|f.input.update(cx,|i,cx|i.marked_text_range(w,cx).is_some()))
    }
    pub(super) fn observe_turn(&mut self, view: &InteractivePendingView) {
        // Invalidate a review that has not returned yet as well as a form.
        self.pending_generation = Arc::new(());
        if self.form.as_ref().is_some_and(|f| {
            view.active_turn_id.as_deref() != Some(f.review.turn_id.as_str())
                || view.awaiting > 0
                || !view.requests.is_empty()
        }) {
            self.form = None;
        }
    }
    pub(super) fn receive(&mut self, reply: InteractiveSteeringReceipt) {
        if !self.replies.iter().chain(self.uncertain_replies.iter())
            .any(|r| r.command_id() == reply.command_id() && r.status() == reply.status())
        {
            self.replies.push_back(reply);
        }
    }
}

enum CorrectionRecordError {
    BeforeWrite,
    UncertainWrite,
}

impl CorrectionRecordError {
    fn notice(&self) -> &'static str {
        match self {
            Self::BeforeWrite => "The chat was unavailable before saving the Muse reply. Review the saved correction.",
            Self::UncertainWrite => "Muse answered but its saved correction needs review.",
        }
    }
}

impl Owners {
    fn record_correction(&self, reply: &InteractiveSteeringReceipt) -> Result<bool, CorrectionRecordError> {
        let deadline = Instant::now()+Duration::from_secs(8);
        let mut saved = self.saved_until(deadline).map_err(|_| CorrectionRecordError::BeforeWrite)?;
        saved.record_steering_event(reply, deadline)
            .map_err(|_| CorrectionRecordError::UncertainWrite)
    }
    fn send_correction(&self, review:&SteeringReview, source:SteeringSource) -> Result<InteractiveReadStatus, &'static str> {
        let deadline=Instant::now()+Duration::from_secs(8);
        let mut saved=self.saved_until(deadline).map_err(|_| "The saved chat is unavailable.")?;
        let grant = saved.retained_steering(&self.peer,review,source,deadline)
            .map_err(|_| "This turn or its queue changed. Review the correction before sending.")?;
        grant.submit(deadline).map_err(|_| correction_submission_unknown())
    }
}

fn correction_submission_unknown() -> &'static str {
    "Could not confirm whether Muse received the correction. Review the saved request and outcome before taking further action; do not send it again while delivery is unknown."
}

fn response(status: InteractiveReadStatus) -> &'static str {
    match status {
        InteractiveReadStatus::Accepted => "Muse accepted the correction for this turn.",
        InteractiveReadStatus::Rejected => "Muse declined the correction.",
        InteractiveReadStatus::Unconfirmed => {
            correction_submission_unknown()
        }
    }
}

impl OrdinaryStartupView {
    fn open_steering(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.open_prompt_steering(None, w, cx);
    }

    pub(super) fn open_prompt_steering(&mut self,
        queued: Option<(musebench_platform::ordinary_profile::SavedQueue, usize)>,
        w: &mut Window, cx: &mut Context<Self>) {
        if self.local_cli.live.steering.form.is_some() || !w.is_window_active() { return; }
        let from_queue = queued.is_some();
        let Some(owner) = self.local_cli.live.owners.clone() else {
            return;
        };
        if self.local_cli.running || owner.needs_recovery {
            return;
        }
        let Some(turn) = owner.owned_turn.clone() else { return };
        let attempt = self.local_cli.attempt;
        let target = SteeringTarget {
            generation: self.local_cli.live.steering.pending_generation.clone(),
            peer: owner.peer.clone(),
            turn,
        };
        self.local_cli.running = true;
        let job = cx.background_executor().spawn(async move {
            let deadline = Instant::now() + Duration::from_secs(8);
            let saved = owner.saved_until(deadline).ok()?;
            if let Some((snapshot, index)) = queued {
                let root = owner.owned_turn.as_deref()?;
                saved.review_live_queued_prompt(&owner.peer, root, &snapshot, index, deadline).ok()
            } else {
                saved.review_steering(&owner.peer, deadline).ok()
            }
        });
        cx.spawn_in(w,async move |this,cx| {
            let result=job.await;
            let _=this.update_in(cx,|this,w,cx| {
                let Some(cli) = this.connection_runtime_mut(attempt) else { return; };
                cli.running=false;
                let ready = !cli.uncertain && !cli.live.close_requested
                    && cli.live.stopped.is_none() && !cli.live.prompts.has_pending();
                if let Some(review) = result.filter(|review| {
                    ready && review.can_steer && cli.live.owners.as_ref().is_some_and(|owner| {
                        !owner.needs_recovery && target.matches(
                            &cli.live.steering.pending_generation,
                            &owner.peer,
                            owner.owned_turn.as_deref(),
                            &review.turn_id,
                        )
                    })
                }) {
                    let input=cx.new(|cx|TextareaState::new(w,cx).auto_grow(2,5));
                    let change=cx.subscribe_in(&input,w,|_,_,event,_,cx|{if matches!(event,InputEvent::Change){cx.notify();}});
                    let direct = from_queue && review.queue_head.as_ref().is_some_and(|row|
                        row.files.is_empty() && row.image_names.is_empty() && row.annotation_pages.is_empty()
                        && row.source_revision.is_none() && row.prepared.ends_with(&format!("\n\nCurrent request:\n{}",row.text)));
                    let review = Arc::new(review);
                    let token = Arc::new(());
                    cli.live.steering.form=Some(Form{review:review.clone(),input,_change:change,
                        choice:from_queue.then_some(SteeringSource::QueueHead),choice_token:token.clone(),page:0});
                    if direct && w.is_window_active() && this.local_cli.attempt == attempt && this.active_message_editor() {
                        this.confirm_correction(&review, &token, w, cx);
                    }
                } else {
                    if from_queue { cli.live.primary.queue_choices = None; }
                    cli.notice="This turn cannot currently accept a correction. Review its pending requests and saved outcomes.".into();
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn review_queued_correction(&mut self, position: usize, w: &mut Window, cx: &mut Context<Self>) {
        let cli = &mut self.local_cli;
        let Some(owner) = cli.live.owners.clone() else { return; };
        let Some(form) = cli.live.steering.form.as_ref() else { return; };
        if cli.running || owner.needs_recovery || owner.owned_turn.is_none() || form.choice.is_some()
            || !form.review.can_steer || !form.input.read(cx).value().is_empty()
            || form.input.update(cx, |input, cx| input.marked_text_range(w, cx).is_some()) {
            return;
        }
        let attempt = cli.attempt;
        let original = form.review.clone();
        let original_choice = form.choice_token.clone();
        let original_input = form.input.clone();
        let reviewed = original.clone();
        cli.running = true;
        cli.notice = "Preparing the selected correction…".into();
        let work = cx.background_executor().spawn(async move {
            let deadline = Instant::now() + Duration::from_secs(8);
            let saved = owner.saved_until(deadline).ok()?;
            saved.review_queued_steering(&owner.peer, &reviewed, position, deadline).ok()
        });
        cx.spawn_in(w, async move |this, cx| {
            let result = work.await;
            let _ = this.update_in(cx, |this, w, cx| {
                let Some(cli) = this.connection_runtime_mut(attempt) else { return; };
                cli.running = false;
                let current = cli.live.steering.form.as_mut().filter(|f| {
                    let empty=f.input.read(cx).value().is_empty();
                    let composing=f.input.update(cx, |input,cx| input.marked_text_range(w,cx).is_some());
                    queued_steering_result_current(&original,&f.review,&original_choice,&f.choice_token,
                        SteeringInputState { same_input: f.input == original_input, empty, composing, has_choice: f.choice.is_some() })
                });
                if let (Some(form), Some(review)) = (current, result) {
                    form.review = Arc::new(review);
                    form.choice = Some(SteeringSource::QueueHead);
                    form.choice_token = Arc::new(());
                    form.page = 0;
                    cli.notice = "Review the correction. This uses the active turn’s settings.".into();
                } else {
                    cli.notice = "The turn, queue, or source files changed. Reopen corrections to refresh.".into();
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn can_attach_correction(&self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let cli = &self.local_cli;
        let live = &cli.live;
        let Some(owner) = &live.owners else { return false; };
        let opened = owner.peer.opened();
        self.section == Section::Code
            && !self.closing && !self.opening && !self.navigation.writing
            && !cli.running && !cli.uncertain && !owner.needs_recovery
            && owner.owned_turn.is_some() && !live.close_requested && live.stopped.is_none()
            && !live.prompts.has_pending()
            && self.selected == cli.owner && self.selected == self.saved.sidebar.active
            && self.selected.as_ref().is_some_and(|s| {
                s.project_id == opened.project && s.task_id.as_ref() == Some(&opened.task)
            })
            && !self.composer.busy() && !self.composer.blocks_mobile_send(w, cx)
            && !live.primary.dirty(cx) && !live.primary.composing(w, cx)
            && !live.steering.composing(w, cx)
    }

    fn review_annotated_correction(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.can_attach_correction(w, cx) {
            self.local_cli.notice = "Finish saving edits and resolve pending requests before reviewing page annotations.".into();
            cx.notify();
            return;
        }
        let cli = &mut self.local_cli;
        let Some(owner) = cli.live.owners.clone() else { return; };
        let Some(form) = cli.live.steering.form.as_ref() else { return; };
        let text = form.input.read(cx).value().to_string();
        if form.choice.is_some() || !form.review.can_steer
            || text.contains('\0') || text.encode_utf16().take(16001).count() > 16000 {
            return;
        }
        let attempt = cli.attempt;
        let original = form.review.clone();
        let reviewed = original.clone();
        cli.running = true;
        cli.notice = "Preparing the correction with this chat’s saved page annotations…".into();
        let work = cx.background_executor().spawn(async move {
            let deadline = Instant::now() + Duration::from_secs(8);
            let saved = owner.saved_until(deadline).ok()?;
            saved.review_annotated_steering(
                &owner.peer, &reviewed, &text, deadline,
            ).ok()
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                let Some(cli) = this.connection_runtime_mut(attempt) else { return; };
                cli.running = false;
                let current = cli.live.steering.form.as_mut()
                    .filter(|f| Arc::ptr_eq(&f.review, &original) && f.choice.is_none());
                if let Some((form, review)) = current.zip(result).filter(|(f, r)| {
                    r.matches_annotation_input(f.input.read(cx).value().as_ref())
                }) {
                    form.review = Arc::new(review);
                    form.choice = Some(SteeringSource::ReviewedAnnotations);
                    form.choice_token = Arc::new(());
                    form.page = 0;
                    cli.notice = "Review the complete request before sending it to Muse.".into();
                } else {
                    cli.notice = "Couldn’t verify page annotations for this turn. Check that the selected chat has saved page annotations without files, images or staged excerpts.".into();
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn confirm_correction(
        &mut self, reviewed: &Arc<SteeringReview>, choice_token: &Arc<()>, w: &mut Window, cx: &mut Context<Self>,
    ) {
        if self.local_cli.running {
            return;
        }
        if let Some(form) = self.local_cli.live.steering.form.as_ref() {
            if !steering_choice_current(reviewed, &form.review, choice_token, &form.choice_token) {
                return;
            }
            if matches!(form.choice, Some(SteeringSource::ReviewedAnnotations))
                && (!self.can_attach_correction(w, cx)
                    || !form.review.matches_annotation_input(form.input.read(cx).value().as_ref()))
            {
                self.local_cli.notice = "The correction or active chat changed. Review the annotations again.".into();
                cx.notify();
                return;
            }
        }
        let live = &mut self.local_cli.live;
        let Some(owner) = live.owners.clone() else {
            return;
        };
        let Some(form) = live.steering.form.as_mut() else {
            return;
        };
        let Some(choice) = form.choice.take() else {
            return;
        };
        let refresh = matches!(choice, SteeringSource::QueueHead) && live.primary.queue_choices.take().is_some();
        let with_annotations = matches!(choice, SteeringSource::ReviewedAnnotations);
        let review = form.review.clone();
        form.page = 0;
        if !with_annotations {
            live.steering.form = None;
        }
        let attempt = self.local_cli.attempt;
        self.local_cli.running = true;
        self.local_cli.notice = "Sending the reviewed correction…".into();
        let job = cx
            .background_executor()
            .spawn(async move {
                let result = owner.send_correction(&review, choice);
                let queue = owner.owned_turn.as_deref().filter(|_| refresh && matches!(result,
                    Ok(InteractiveReadStatus::Accepted | InteractiveReadStatus::Rejected))).and_then(|root| {
                    let deadline = Instant::now() + Duration::from_secs(4);
                    owner.saved_until(deadline).ok()?.live_prompt_queue(&owner.peer, root, deadline).ok()
                });
                (result, queue, owner.owned_turn.clone())
            });
        cx.spawn(async move |this, cx| {
            let (result, queue, root) = job.await;
            let _ = this.update(cx, |this, cx| {
                let Some(cli) = this.connection_runtime_mut(attempt) else { return; };
                cli.running = false;
                if refresh && root == cli.live.primary.queue_root {
                    cli.live.primary.queue_choices = queue.filter(|(q, _)| !q.rows.is_empty());
                }
                if matches!(result, Ok(InteractiveReadStatus::Accepted)) {
                    cli.live.history_dirty = true;
                    if with_annotations {
                        cli.live.steering.form = None;
                    }
                }
                cli.notice = match result {
                    Ok(s) => response(s),
                    Err(e) => e,
                }
                .into();
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn reconcile_corrections(&mut self, attempt:u64, cx: &mut Context<Self>) -> bool {
        let Some(cli)=self.connection_runtime_mut(attempt) else {return false;};
        let Some(owner) = cli.live.owners.clone() else {
            return false;
        };
        let batch = std::mem::take(&mut cli.live.steering.replies);
        if batch.is_empty() {
            return false;
        }
        cli.running = true;
        let job = cx.background_executor().spawn(async move {
            let mut last = None;
            let mut accepted = false;
            let mut remaining = batch;
            while let Some(r) = remaining.pop_front() {
                match owner.record_correction(&r) {
                    Ok(true) => {
                        accepted |= matches!(r.status(), InteractiveReadStatus::Accepted);
                        last = Some(r.status());
                    }
                    Ok(false) => {}
                    Err(error) => return (last, accepted, Some((r, error)), remaining),
                }
            }
            (last, accepted, None, remaining)
        });
        cx.spawn(async move |this, cx| {
            let (last, accepted, failure, mut remaining) = job.await;
            let _ = this.update(cx, |this, cx| {
                let Some(cli)=this.connection_runtime_mut(attempt) else{return;};
                cli.running = false;
                if accepted {
                    cli.live.history_dirty = true;
                }
                // Preserve ordering for receipts received while the job was running.
                remaining.append(&mut cli.live.steering.replies);
                cli.live.steering.replies = remaining;
                if let Some((receipt, error)) = failure {
                    let uncertain = &mut cli.live.steering.uncertain_replies;
                    const MAX_RETAINED: usize = 128;
                    if uncertain.len() == MAX_RETAINED {
                        uncertain.pop_front();
                    }
                    uncertain.push_back(receipt);
                    // A duplicate may have arrived while the write was in progress.
                    let uncertain = &cli.live.steering.uncertain_replies;
                    cli.live.steering.replies.retain(|reply| {
                        !uncertain.iter().any(|held|
                            held.command_id() == reply.command_id() && held.status() == reply.status())
                    });
                    cli.notice = error.notice().into();
                } else if let Some(status) = last {
                    cli.notice = response(status).into();
                }
                cx.notify();
            });
        })
        .detach();
        true
    }
}

#[path = "ordinary_startup_steering_view.rs"]
mod display;

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn uncertain_correction_does_not_invite_a_retry() {
        let notice = response(InteractiveReadStatus::Unconfirmed);
        assert_eq!(notice, correction_submission_unknown());
        assert!(notice.contains("whether Muse received"));
        assert!(notice.contains("do not send it again"));
        assert!(!notice.contains("turn or its queue changed"));
    }
}
