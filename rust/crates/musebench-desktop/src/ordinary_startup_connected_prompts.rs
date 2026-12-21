use super::*;
#[path = "ordinary_startup_connected_prompt_recovery.rs"]
mod recovery;
#[path = "ordinary_startup_connected_prompt_import.rs"]
mod answer_import;
use recovery::{ResponseFailure, recover_answer};
use gpui_kit::component::input::{InputEvent, Textarea, TextareaState};

#[derive(Default)]
pub(super) struct Prompts {
    view: Option<InteractivePendingView>,
    // Parallel to the exact request snapshot. None means no receipt check yet.
    barriers: Option<Vec<Option<&'static str>>>,
    revision: u64,
    form: Option<ResponseForm>,
    // Explicit, connection-local drafts. Never retain a confirmation, an
    // editor's undo history or an authorization across requests.
    drafts: Vec<(ReviewedInteractiveRequest, Vec<AnswerDraft>)>,
    focused_inputs: Vec<ReviewedInteractiveRequest>,
    page: usize,
    replies: VecDeque<InteractivePendingReceipt>,
}

struct ResponseForm {
    target: ReviewedInteractiveRequest,
    questions: Vec<QuestionField>,
    collapsed: bool,
    raw_questions: bool,
    import: Option<Arc<answer_import::Import>>,
    input_focus: Option<(FocusHandle, Subscription)>,
    confirm: Option<(String, PendingResponseAction)>,
}

const MAX_ANSWER_DRAFTS: usize = 6;
struct AnswerDraft {
    text: String,
    labels: Vec<String>,
    free_text: bool,
}

struct QuestionField {
    id: String,
    labels: Vec<String>,
    free_text: bool,
    input: Entity<TextareaState>,
    _change: Subscription,
}

impl OrdinaryStartupView {
    /// Resolve each foreground or parked request through the live owner's
    /// original session and turn checks. Activity cannot submit a response.
    pub(in crate::ordinary_startup_view) fn activity_requests(
        &mut self, selection: &Selection,
    ) -> Vec<ReviewedInteractiveRequest> {
        let Some(cli) = self.task_runtime_mut(selection) else { return Vec::new(); };
        let (Some(owner), Some(view)) = (&cli.live.owners, &cli.live.prompts.view) else {
            return Vec::new();
        };
        if cli.uncertain || cli.live.close_requested || cli.live.stopped.is_some() {
            return Vec::new();
        }
        view.requests.iter().filter(|r| cli.live.prompts.available(r) && owner.can_respond(r)
            && r.project() == selection.project_id && Some(r.task()) == selection.task_id.as_deref())
            .take(32).cloned().collect()
    }
}

impl Prompts {
    pub(super) fn composing(&self,w:&mut Window,cx:&mut Context<OrdinaryStartupView>)->bool {
        self.form.as_ref().is_some_and(|f|f.questions.iter().any(|q|q.input.update(cx,|i,cx|i.marked_text_range(w,cx).is_some())))
    }
    pub(super) fn pending_kind(&self,owner:&Owners)->Option<&'static str>{
        let target=self.view.as_ref()?.requests.iter().find(|target|self.available(target) && owner.can_respond(target))?;
        Some(match &target.request().body{PendingRequestBody::Input(_)=>"input",PendingRequestBody::Approval(_)=>"approval"})
    }
    pub(super) fn has_pending(&self) -> bool {
        self.view.as_ref().is_some_and(|v| !v.requests.is_empty())
    }
    fn has(&self, target: &ReviewedInteractiveRequest) -> bool {
        self.view.as_ref().is_some_and(|v| {
            v.active_turn_id.as_deref() == Some(target.turn_id())
                && v.requests.iter().any(|r| r.same(target))
        })
    }

    fn invalidate(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        self.barriers = None;
        if let Some(form) = &mut self.form {
            form.import = None;
        }
    }

    fn barrier(&self, target: &ReviewedInteractiveRequest) -> Option<&'static str> {
        let result = self.view.as_ref().and_then(|v| v.requests.iter().position(|r| r.same(target)))
            .and_then(|index| self.barriers.as_ref()?.get(index));
        result.copied().unwrap_or(Some("Checking saved responses…"))
    }

    fn available(&self, target: &ReviewedInteractiveRequest) -> bool {
        self.has(target) && self.barrier(target).is_none()
    }

    pub(super) fn update(&mut self, view: InteractivePendingView) {
        if !self.view.as_ref().is_some_and(|old| old.active_turn_id == view.active_turn_id
            && old.requests.len() == view.requests.len()
            && old.requests.iter().zip(&view.requests).all(|(a,b)| a.same(b))) {
            self.invalidate();
        }
        self.page = self.page.min(view.requests.len().saturating_sub(1) / 6);
        self.focused_inputs
            .retain(|target| view.requests.iter().any(|r| r.same(target)));
        self.drafts.retain(|(target, _)| {
            view.active_turn_id.as_deref() == Some(target.turn_id())
                && view.requests.iter().any(|r| r.same(target))
        });
        self.view = Some(view);
        if self
            .form
            .as_ref()
            .is_some_and(|form| !self.has(&form.target))
        {
            self.form = None;
        }
    }

    pub(super) fn receive(&mut self, reply: InteractivePendingReceipt) {
        if !self
            .replies
            .iter()
            .any(|r| r.command_id() == reply.command_id() && r.status() == reply.status())
        {
            self.invalidate();
            self.replies.push_back(reply);
        }
    }
}

fn response_dispatch_current(running: bool, uncertain: bool, closing: bool, opening: bool,
    close_requested: bool, stopped: bool, same_owner: bool) -> bool {
    !running && !uncertain && !closing && !opening && !close_requested && !stopped && same_owner
}

impl Owners {
    fn can_respond(&self, target: &ReviewedInteractiveRequest) -> bool {
        !self.needs_recovery
            && target.root_turn_id().is_some_and(|root| self.owned_turn.as_deref() == Some(root))
            && self.peer.owns_request(target)
    }

    fn record_response(&self, reply: &InteractivePendingReceipt) -> Result<bool, &'static str> {
        let deadline = Instant::now() + Duration::from_secs(8);
        let mut saved = self
            .saved_until(deadline)
            .map_err(|_| "The saved chat is unavailable.")?;
        saved
            .record_pending_event(reply, deadline)
            .map_err(|_| "Muse replied, but the saved response needs review.")
    }

    fn send_response(
        &self,
        target: &ReviewedInteractiveRequest,
        action: PendingResponseAction,
    ) -> Result<String, ResponseFailure> {
        use ResponseFailure::{BeforeSubmission, NeedsReview};
        if !self.can_respond(target) || !target.allows(&action) {
            return Err(BeforeSubmission("This request has changed."));
        }
        let until = Instant::now() + Duration::from_secs(8);
        let ticket = {
            let mut saved = self
                .saved_until(until)
                .map_err(|_| BeforeSubmission("The saved chat is unavailable."))?;
            if matches!(
                action,
                PendingResponseAction::Answer { .. } | PendingResponseAction::CancelInput
            ) {
                if let Some(input) = saved
                    .retained_input(&self.peer, target, &action, until)
                    .map_err(|_| BeforeSubmission("This question has changed."))?
                {
                    return match input.submit(until)
                        .map_err(|_| NeedsReview("The saved question response needs review."))? {
                        Some(reply)=>Ok(response_notice(&reply)),
                        None=>Ok("The response outcome is unknown. Check the saved chat before taking further action.".into())
                    };
                }
            }
            saved
                .hold_pending_response(&self.peer, target, action, until)
                .map_err(|_| BeforeSubmission("This request has changed or already has a recorded response."))?
        };
        match self.peer.respond_admitted(&ticket, until) {
            Ok(reply) => {
                self.record_response(&reply).map_err(NeedsReview)?;
                Ok(response_notice(&reply))
            }
            Err(_) => {
                // The admission deadline can have elapsed. Allow a separate,
                // bounded reconciliation step without re-sending the answer.
                let recovery = Instant::now() + Duration::from_secs(8);
                self.saved_until(recovery)
                    .map_err(|_| NeedsReview("The saved response needs review."))?
                    .abandon_pending_response(&ticket, recovery)
                    .map_err(|_| NeedsReview("The saved response needs review."))?;
                Ok("The response outcome is unknown. Check the saved chat before taking further action.".into())
            }
        }
    }
}

fn response_notice(reply: &InteractivePendingReceipt) -> String {
    match reply.status() {
        "settled" => format!(
            "Muse confirmed the response · {}",
            reply.outcome().unwrap_or("settled")
        ),
        "accepted" => "Muse accepted the response. Waiting for the final result.".into(),
        "rejected" => "Muse declined the response.".into(),
        _ => "The response is recorded with an unknown outcome. Check the saved chat before taking further action.".into(),
    }
}

impl OrdinaryStartupView {
    pub(super) fn check_prompt_receipts(&mut self, attempt:u64, cx:&mut Context<Self>) -> bool {
        let Some(cli) = self.connection_runtime_mut(attempt) else { return false };
        if cli.running || cli.uncertain || cli.live.stopped.is_some() || cli.live.close_requested
            || cli.live.prompts.barriers.is_some() { return false; }
        let Some(owner) = cli.live.owners.clone() else { return false };
        let prompts = &cli.live.prompts;
        let Some(view) = prompts.view.as_ref().filter(|v| !v.requests.is_empty()) else { return false };
        let requests = view.requests.clone();
        let count = requests.len();
        let revision = prompts.revision;
        cli.running = true;
        let job = cx.background_executor().spawn(async move {
            let until = Instant::now() + Duration::from_secs(8);
            owner.saved_until(until).ok()?.pending_response_barriers(&owner.peer, &requests, until).ok()
        });
        cx.spawn(async move |this,cx| {
            let result = job.await;
            let _ = this.update(cx, |this,cx| {
                let Some(cli) = this.connection_runtime_mut(attempt) else { return };
                cli.running = false;
                let prompts = &mut cli.live.prompts;
                if prompts.revision == revision {
                    prompts.barriers = Some(result.filter(|v| v.len()==count).unwrap_or_else(||
                        vec![Some("Saved responses could not be verified. Read pending requests again.");count]));
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
        true
    }

    pub(super) fn reconcile_prompt_replies(&mut self, attempt:u64, cx: &mut Context<Self>) -> bool {
        let Some(cli)=self.connection_runtime_mut(attempt) else {return false;};
        let Some(owner) = cli.live.owners.clone() else {
            return false;
        };
        let batch = std::mem::take(&mut cli.live.prompts.replies);
        if batch.is_empty() {
            return false;
        }
        cli.running = true;
        let job = cx.background_executor().spawn(async move {
            let mut notice = None;
            let mut failed = None;
            for response in batch {
                match owner.record_response(&response) {
                    Ok(true) => notice = Some(response_notice(&response)),
                    Ok(false) => {},
                    Err(reason) => failed = Some(reason),
                }
            }
            if let Some(reason) = failed { return Err(reason); }
            Ok::<_, &'static str>(notice)
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                let Some(cli)=this.connection_runtime_mut(attempt) else{return;};
                cli.running = false;
                match result {
                    Ok(Some(notice)) => cli.notice = notice,
                    Ok(None) => {}
                    Err(error) => cli.notice = error.into(),
                }
                cx.notify();
            });
        })
        .detach();
        true
    }

    fn refresh_pending(&mut self, cx: &mut Context<Self>) {
        if self.local_cli.running {
            return;
        }
        let Some(owner) = self.local_cli.live.owners.clone() else {
            return;
        };
        let attempt = self.local_cli.attempt;
        let revision = self.local_cli.live.prompts.revision;
        self.local_cli.running = true;
        let job = cx.background_executor().spawn(async move {
            owner
                .peer
                .pending_requests(Instant::now() + Duration::from_secs(8))
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                let Some(cli) = this.connection_runtime_mut(attempt) else { return };
                cli.running = false;
                let prompts = &mut cli.live.prompts;
                if prompts.revision == revision {
                    prompts.invalidate();
                    match result {
                        Ok(view) => prompts.update(view),
                        Err(_) => {
                            let count = prompts.view.as_ref().map_or(0, |v| v.requests.len());
                            prompts.barriers = Some(vec![Some("Refresh failed. Read pending requests again before responding."); count]);
                            cli.notice = "Muse could not refresh its pending requests.".into();
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn open_response_form(
        &mut self,
        target: ReviewedInteractiveRequest,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let live = &mut self.local_cli.live;
        if self.local_cli.running || live.prompts.form.is_some() || !live.prompts.has(&target) {
            return;
        }
        let mut questions = Vec::new();
        let mut input_focus = None;
        if let PendingRequestBody::Input(list) = &target.request().body {
            let focus = cx.focus_handle();
            let reviewed = target.clone();
            let subscription = cx.on_focus_in(&focus, w, move |this, _, cx| {
                this.engage_question(&reviewed, cx);
            });
            input_focus = Some((focus, subscription));
            let saved = if live.prompts.available(&target)
                && live.owners.as_ref().is_some_and(|o| o.can_respond(&target))
            {
                live.prompts.drafts.iter().position(|(r, _)| r.same(&target))
                    .map(|i| live.prompts.drafts.remove(i).1)
                    .filter(|rows| rows.len() == list.len())
            } else { None };
            for (index, q) in list.iter().enumerate() {
                let input = cx.new(|cx| TextareaState::new(w, cx).auto_grow(1, 3));
                let draft = saved.as_ref().and_then(|rows| rows.get(index));
                if let Some(draft) = draft.filter(|row| row.free_text) {
                    input.update(cx, |i, cx| i.set_value(draft.text.clone(), w, cx));
                }
                let change = cx.subscribe_in(&input, w, |_, _, event, _, cx| {
                    if matches!(event, InputEvent::Change) {
                        cx.notify();
                    }
                });
                questions.push(QuestionField {
                    id: q.id.clone(),
                    labels: draft.map(|row| row.labels.clone()).unwrap_or_default(),
                    free_text: draft.is_some_and(|row| row.free_text),
                    input,
                    _change: change,
                });
            }
        }
        live.prompts.form = Some(ResponseForm {
            target,
            questions,
            collapsed: false,
            raw_questions: false,
            import: None,
            input_focus,
            confirm: None,
        });
        cx.notify();
    }

    fn engage_question(&mut self, target: &ReviewedInteractiveRequest, cx: &mut Context<Self>) {
        let cli = &mut self.local_cli;
        let live = &mut cli.live;
        if self.closing
            || self.opening
            || self.navigation.writing
            || self.section != Section::Code
            || self.selected != self.saved.sidebar.active
            || self.selected != cli.owner
            || !self.selected.as_ref().is_some_and(|s| {
                s.project_id == target.project() && s.task_id.as_deref() == Some(target.task())
            })
            || cli.running
            || cli.uncertain
            || live.close_requested
            || live.stopped.is_some()
            || !matches!(&target.request().body, PendingRequestBody::Input(_))
            || !live.prompts.available(target)
            || !live.prompts.form.as_ref().is_some_and(|f| {
                f.confirm.is_none() && f.input_focus.is_some() && f.target.same(target)
            })
            || live.prompts.focused_inputs.iter().any(|r| r.same(target))
        {
            return;
        }
        let Some(owner) = live.owners.as_ref().filter(|o| o.can_respond(target)).cloned() else {
            return;
        };
        // Best effort once per question revision. Failure must leave both
        // the question and the user's unsubmitted answer alone.
        live.prompts.focused_inputs.push(target.clone());
        let target = target.clone();
        let deadline = Instant::now() + Duration::from_secs(2);
        cx.background_executor()
            .spawn(async move {
                let Ok(saved) = owner.saved.try_lock() else { return; };
                if Instant::now() < deadline {
                    let _ = saved.engage_pending_input(&owner.peer, &target, deadline);
                }
            })
            .detach();
    }

    fn review_response(
        &mut self,
        target: &ReviewedInteractiveRequest,
        label: String,
        action: PendingResponseAction,
        cx: &mut Context<Self>,
    ) {
        let live = &mut self.local_cli.live;
        if !response_dispatch_current(self.local_cli.running, self.local_cli.uncertain, self.closing, self.opening,
                live.close_requested, live.stopped.is_some(),
                self.local_cli.owner.is_some() && self.local_cli.owner == self.selected && self.selected == self.saved.sidebar.active)
            || !live.owners.as_ref().is_some_and(|o| o.can_respond(target))
            || !live.prompts.available(target)
            || !target.allows(&action)
        {
            return;
        }
        if let Some(form) = live
            .prompts
            .form
            .as_mut()
            .filter(|f| f.target.same(target) && f.import.is_none())
        {
            form.confirm = Some((label, action));
            cx.notify();
        }
    }

    fn send_reviewed_response(
        &mut self,
        target: &ReviewedInteractiveRequest,
        cx: &mut Context<Self>,
    ) {
        let live = &mut self.local_cli.live;
        let Some(owner) = live.owners.clone() else {
            return;
        };
        if !response_dispatch_current(self.local_cli.running, self.local_cli.uncertain, self.closing, self.opening,
                live.close_requested, live.stopped.is_some(),
                self.local_cli.owner.is_some() && self.local_cli.owner == self.selected && self.selected == self.saved.sidebar.active)
            || !owner.can_respond(target) || !live.prompts.available(target) {
            return;
        }
        let Some(form) = live
            .prompts
            .form
            .as_mut()
            .filter(|f| f.target.same(target))
        else {
            return;
        };
        let Some((_, action)) = form.confirm.take() else {
            return;
        };
        let target = form.target.clone();
        // Keep only the unconfirmed question editor on the UI thread. Never
        // restore an approval, cancellation or single-use confirmation.
        let answer = live.prompts.form.take()
            .filter(|_| matches!(&action, PendingResponseAction::Answer { .. }));
        live.prompts.invalidate();
        let revision = live.prompts.revision;
        let attempt = self.local_cli.attempt;
        self.local_cli.running = true;
        self.local_cli.notice = "Submitting the reviewed response…".into();
        let job = cx
            .background_executor()
            .spawn(async move { owner.send_response(&target, action) });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                let Some(cli) = this.connection_runtime_mut(attempt) else { return };
                cli.running = false;
                let live = &mut cli.live;
                let restored = recover_answer(&result, answer, |form| {
                    !cli.uncertain && !live.close_requested && live.stopped.is_none()
                        && live.prompts.revision == revision && live.prompts.form.is_none()
                        && live.prompts.has(&form.target)
                        && live.owners.as_ref().is_some_and(|owner| owner.can_respond(&form.target))
                });
                cli.notice = result.unwrap_or_else(|error| error.message().to_owned());
                if let Some(form) = restored {
                    // The barrier stays closed until saved receipts are checked.
                    live.prompts.form = Some(form);
                    cli.notice.push_str(" Your answers are still here. Review them again before sending.");
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

#[path = "ordinary_startup_connected_prompt_view.rs"]
mod display;

#[cfg(test)]
mod response_dispatch_guard_tests {
    use super::response_dispatch_current;
    #[::core::prelude::v1::test]
    fn stale_or_closing_response_cannot_be_confirmed() {
        assert!(response_dispatch_current(false,false,false,false,false,false,true));
        assert!(!response_dispatch_current(true,false,false,false,false,false,true));
        assert!(!response_dispatch_current(false,true,false,false,false,false,true));
        assert!(!response_dispatch_current(false,false,true,false,false,false,true));
        assert!(!response_dispatch_current(false,false,false,true,false,false,true));
        assert!(!response_dispatch_current(false,false,false,false,true,false,true));
        assert!(!response_dispatch_current(false,false,false,false,false,true,true));
        assert!(!response_dispatch_current(false,false,false,false,false,false,false));
    }
}
