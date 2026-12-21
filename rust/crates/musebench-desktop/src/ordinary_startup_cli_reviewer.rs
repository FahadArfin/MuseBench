use super::*;
use gpui_kit::component::{input::{Input, InputEvent, InputState}};
use musebench_platform::ordinary_profile::{SavedReviewerIntegration, SavedReviewerRequest, ReviewedReviewerStop};

#[derive(Default)]
enum ReviewerMode {
    #[default]
    Inspecting,
    Parent,
    Finished(Arc<SavedReviewerIntegration>),
    Blocked,
    CheckoutUnavailable,
}

#[derive(Default)]
pub(super) struct ReviewerUi {
    mode: ReviewerMode,
    field: Option<Entity<InputState>>,
    stopped: Option<ReviewedReviewerStop>,
    stop_unavailable: bool,
    stop_inspection: Option<Arc<()>>,
    choices:Vec<(String,String)>,
    destination:Option<String>,
    watch: Option<Subscription>,
    inspection: Option<Arc<()>>,
    pub(super) request: Option<SavedReviewerRequest>,
}

fn reviewer_inspection_current(token: bool, profile: bool, generation: bool, owner: bool,
    field: bool, question: bool, destination: bool, closing: bool) -> bool {
    token && profile && generation && owner && field && question && destination && !closing
}
#[derive(Clone, Copy)]
struct StopContext {
    same_request: bool,
    same_profile: bool,
    same_generation: bool,
    same_owner: bool,
    same_field: bool,
    parent_visible: bool,
    busy_or_closing: bool,
}

impl StopContext {
    fn current(self) -> bool {
        self.same_request && self.same_profile && self.same_generation && self.same_owner
            && self.same_field && self.parent_visible && !self.busy_or_closing
    }
}

fn reviewer_checkout_result<T, E>(result: Result<T, E>) -> Result<T, ReviewerMode> {
    result.map_err(|_| ReviewerMode::CheckoutUnavailable)
}

impl OrdinaryStartupView {
    pub(super) fn reviewer_target(&self) -> Option<Selection> {
        let target = self.selected.as_ref()?;
        let task = target.task_id.as_ref()?;
        if self.saved.sidebar.active.as_ref() != Some(target) {
            return None;
        }
        self.saved
            .sidebar.known_tasks()
            .any(|r| {
                r.id == *task
                    && r.project_id == target.project_id
                    && matches!(r.mode.as_str(), "manual" | "muse")
            })
            .then(|| target.clone())
    }
    fn inspect_reviewer(&mut self, role: &'static str, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || self.closing || !self.allow_native_navigation(w, cx) {
            return;
        }
        let Some(owner) = self.reviewer_target() else {
            return;
        };
        let Some(parent) = owner.task_id.clone() else {
            return;
        };
        let Some(field) = &self.local_cli.reviewer.field else {
            return;
        };
        if !matches!(self.local_cli.reviewer.mode, ReviewerMode::Parent)
            || field.update(cx, |i, cx| i.marked_text_range(w, cx).is_some()) { return; }
        let question = field.read(cx).value().to_string();
        let expected_question = question.clone();
        let expected_field = field.entity_id();
        let expected_destination = self.local_cli.reviewer.destination.clone();
        let project = owner.project_id.clone();
        let dest=self.local_cli.reviewer.destination.clone().unwrap_or_else(||project.clone());
        self.local_cli.review = None;
        self.local_cli.turn.clear_review();
        self.local_cli.reviewer.request = None;
        self.local_cli.owner = Some(owner.clone());
        self.local_cli.running = true;
        self.local_cli.notice = "Checking the selected chat and project revision…".into();
        let profile = self.saved.profile.clone();
        let expected_profile = profile.clone();
        let generation = self.saved.generation.clone();
        let inspection = Arc::new(());
        self.local_cli.reviewer.inspection = Some(inspection.clone());
        let job = cx.background_executor().spawn(async move {
            SavedReviewerRequest::inspect_checkout(
                profile,
                &project,
                &parent,
                &dest,
                role,
                &question,
                Instant::now() + READ_BUDGET,
            )
        });
        cx.spawn_in(w,async move|this,cx|{
            let result=job.await;
            let _=this.update(cx,|this,cx|{
                let same_token = this.local_cli.reviewer.inspection.as_ref().is_some_and(|current| Arc::ptr_eq(current,&inspection));
                if !same_token { return; }
                this.local_cli.reviewer.inspection = None;
                this.local_cli.running=false;
                let field = this.local_cli.reviewer.field.as_ref();
                if reviewer_inspection_current(same_token, Arc::ptr_eq(&expected_profile,&this.saved.profile),
                    generation == this.saved.generation, this.reviewer_target().as_ref()==Some(&owner),
                    field.is_some_and(|f|f.entity_id()==expected_field),
                    field.is_some_and(|f|f.read(cx).value().as_ref()==expected_question.as_str()),
                    this.local_cli.reviewer.destination==expected_destination, this.closing) {
                    match result{
                        Ok(request)=>{
                            this.local_cli.reviewer.request=Some(request);
                            this.local_cli.review=Some((owner,Check::Turn));
                            this.local_cli.notice.clear();
                        }
                        Err(_)=>{this.local_cli.notice="This review needs an idle parent chat, a remaining review slot, and matching files in the chosen checkout. Recheck the selection if its branch or files changed.".into();}
                    }
                } else if Arc::ptr_eq(&expected_profile,&this.saved.profile)
                    && generation == this.saved.generation && this.reviewer_target().as_ref()==Some(&owner)
                    && this.local_cli.reviewer.field.as_ref().is_some_and(|f|f.entity_id()==expected_field) && !this.closing {
                    this.local_cli.notice="The review question or checkout changed. Review the current selection again.".into();
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
    fn load_reviewer_checkouts(&mut self,w:&mut Window,cx:&mut Context<Self>){
        let Some(owner)=self.reviewer_target()else{return;};
        let Some(task)=owner.task_id.clone()else{return;};
        let Some(id) = self.local_cli.reviewer.field.as_ref().map(|f| f.entity_id()) else { return };
        self.local_cli.reviewer.mode = ReviewerMode::Inspecting;
        self.local_cli.reviewer.stop_inspection = None;
        self.local_cli.owner = Some(owner.clone());
        let project=owner.project_id.clone();
        let profile=self.saved.profile.clone();
        let expected_profile=profile.clone();
        let generation=self.saved.generation.clone();
        let inspection=Arc::new(());
        self.local_cli.reviewer.inspection=Some(inspection.clone());
        let job=cx.background_executor().spawn(async move{
            let mode = match SavedReviewerIntegration::review(profile.clone(), &project, &task,
                Instant::now() + Duration::from_secs(14)) {
                Ok(Some(review)) => ReviewerMode::Finished(Arc::new(review)),
                Ok(None) => ReviewerMode::Parent,
                Err(_) => ReviewerMode::Blocked,
            };
            if !matches!(mode, ReviewerMode::Parent) { return (mode, Vec::new(), None, false); }
            let stop=ReviewedReviewerStop::inspect(profile.clone(),&project,&task,Instant::now()+READ_BUDGET);
            let (stopped, stop_unavailable) = match stop { Ok(review) => (review, false), Err(_) => (None, true) };
            match reviewer_checkout_result(SavedReviewerRequest::checkout_choices(profile,&project,&task,Instant::now()+READ_BUDGET)) {
                Ok(choices) => (mode, choices, stopped, stop_unavailable),
                Err(failure) => (failure, Vec::new(), None, stop_unavailable),
            }
        });
        cx.spawn_in(w,async move|this,cx|{
            let result=job.await;
            let _=this.update(cx,|this,cx|{
                let same_token = this.local_cli.reviewer.inspection.as_ref().is_some_and(|current|Arc::ptr_eq(current,&inspection));
                if !same_token { return; }
                this.local_cli.reviewer.inspection=None;
                if Arc::ptr_eq(&expected_profile,&this.saved.profile) && generation==this.saved.generation
                    && !this.closing && this.reviewer_target().as_ref()==Some(&owner)
                    && this.local_cli.reviewer.field.as_ref().is_some_and(|f| f.entity_id() == id) {
                    this.local_cli.reviewer.mode = result.0;
                    this.local_cli.reviewer.choices=result.1;
                    this.local_cli.reviewer.stopped=result.2;
                    this.local_cli.reviewer.stop_unavailable=result.3;
                    cx.notify();
                } else if !this.closing && this.local_cli.reviewer.field.as_ref().is_some_and(|f| f.entity_id() == id) {
                    // The pending read belongs to the previous context. Do not
                    // leave its spinner in a surviving reviewer pane forever.
                    this.local_cli.reviewer.mode = ReviewerMode::CheckoutUnavailable;
                    cx.notify();
                }
            });
        }).detach();
    }
    pub(super) fn reviewer_controls(&self, disabled: bool, cx: &mut Context<Self>) -> Div {
        let mut area = div().flex().flex_col().gap_2();
        let Some(field) = &self.local_cli.reviewer.field else {
            return area.child(
                Button::new("ordinary.saved.reviewer.open")
                    .label("Independent reviewer…")
                    .on_activate(
                        disabled,
                        cx.listener(|this, _, w, cx| {
                            let field = cx.new(|cx| {
                                InputState::new(w, cx)
                                    .placeholder("Review question")
                                    .validate(|text, _| text.encode_utf16().count() <= 2000)
                            });
                            let watch = cx.subscribe_in(&field, w, |_, _, event, _, cx| {
                                if matches!(event, InputEvent::Change) {
                                    cx.notify()
                                }
                            });
                            this.local_cli.reviewer.field = Some(field);
                            this.local_cli.reviewer.watch = Some(watch);
                            this.load_reviewer_checkouts(w,cx);
                            cx.notify();
                        }),
                    ),
            );
        };
        let close = Button::new("ordinary.saved.reviewer.close")
            .label("Close reviewer")
            .on_activate(disabled, cx.listener(|this, _, _, cx| {
                this.local_cli.reviewer = Default::default();
                cx.notify();
            }));
        match &self.local_cli.reviewer.mode {
            ReviewerMode::Inspecting => return area.child("Checking this chat and its reviewer records…").child(close),
            ReviewerMode::Blocked => return area.child("Review unavailable. Check for a complete, unused JSON report, an empty parent draft, and unchanged files in both checkouts.")
                .child(Button::new("ordinary.saved.reviewer.retry").label("Check again")
                    .on_activate(disabled, cx.listener(|v, _, w, cx| { v.load_reviewer_checkouts(w, cx); cx.notify(); })))
                .child(close),
            ReviewerMode::CheckoutUnavailable => return area.child("Reviewer checkouts could not be verified. Check the saved chat and try again before starting a review.")
                .child(Button::new("ordinary.saved.reviewer.checkout.retry").label("Check again")
                    .on_activate(disabled, cx.listener(|v, _, w, cx| { v.load_reviewer_checkouts(w, cx); cx.notify(); })))
                .child(close),
            ReviewerMode::Finished(review) => {
                let reviewed = review.clone();
                return area.child(format!("Parent draft · {} / {}", review.parent_project(), review.parent_title()))
                    .child("Review the findings below. This copies them into the empty parent draft without sending a message.")
                    .child(div().id("ordinary.saved.reviewer.preview").role(Role::Group)
                        .aria_label("Independent review draft").max_h(px(200.)).overflow_y_scroll()
                        .child(review.draft().to_owned()))
                    .child(Button::new("ordinary.saved.reviewer.integrate").label("Copy findings to parent draft")
                        .on_activate(disabled, cx.listener(move |v, _, w, cx| {
                            let ReviewerMode::Finished(current) = &v.local_cli.reviewer.mode else { return };
                            if !Arc::ptr_eq(current, &reviewed) || v.local_cli.uncertain || v.closing
                                || v.reviewer_target().is_none() || v.navigation.reviewing_navigation() { return; }
                            v.navigate_saved(navigation::Action::IntegrateReviewer(reviewed.clone()), w, cx);
                        })))
                    .child(close);
            }
            ReviewerMode::Parent => {}
        }
        area = area.child(
            Input::new(field)
                .aria_label("Independent review question")
                .disabled(disabled),
        );
        if self.local_cli.reviewer.choices.len()>1{
            let selected=self.local_cli.reviewer.destination.as_ref().or_else(||self.selected.as_ref().map(|v|&v.project_id));
            area=area.child("Review checkout");
            for (id,name) in &self.local_cli.reviewer.choices {
                let clicked=id.clone();
                area=area.child(Button::new(format!("ordinary.saved.reviewer.checkout.{id}"))
                    .label(if Some(id)==selected{format!("{name} · selected")}else{name.clone()})
                    .on_activate(disabled||Some(id)==selected,cx.listener(move|this,_,_,cx|{
                        this.local_cli.reviewer.destination=Some(clicked.clone());
                        this.local_cli.reviewer.request=None;
                        cx.notify();
                    })));
            }
        }
        if let Some(stopped) = &self.local_cli.reviewer.stopped {
            let count = stopped.reviewers().len();
            let label = if count == 1 { "Verify reviewer has stopped".to_string() } else { format!("Verify all {count} reviewers have stopped") };
            let expected_field = field.entity_id();
            area=area.child(Button::new("ordinary.saved.reviewer.confirm-stopped").label(label)
                .on_activate(disabled,cx.listener(move |this,_,_,cx|{
                    let Some(owner)=this.reviewer_target() else {return;};
                    if !matches!(this.local_cli.reviewer.mode, ReviewerMode::Parent)
                        || this.local_cli.reviewer.field.as_ref().is_none_or(|f|f.entity_id()!=expected_field) { return; }
                    if let Some(review)=this.local_cli.reviewer.stopped.take(){
                        let profile=this.saved.profile.clone();
                        let generation=this.saved.generation.clone();
                        let token=Arc::new(());
                        this.local_cli.reviewer.stop_inspection=Some(token.clone());
                        this.local_cli.reviewer.stop_unavailable=true;
                        this.local_cli.notice="Verifying the saved reviewer receipts…".into();
                        cx.notify();
                        let job=cx.background_executor().spawn(async move{review.submit(Instant::now()+READ_BUDGET)});
                        cx.spawn(async move|this,cx|{let result=job.await;let _=this.update(cx,|this,cx|{
                            let same_token=this.local_cli.reviewer.stop_inspection.as_ref().is_some_and(|current|Arc::ptr_eq(current,&token));
                            if !same_token { return; }
                            this.local_cli.reviewer.stop_inspection=None;
                            let context = StopContext {
                                same_request: same_token,
                                same_profile: Arc::ptr_eq(&profile, &this.saved.profile),
                                same_generation: generation == this.saved.generation,
                                same_owner: this.reviewer_target().as_ref() == Some(&owner),
                                same_field: this.local_cli.reviewer.field.as_ref().is_some_and(|f| f.entity_id() == expected_field),
                                parent_visible: matches!(this.local_cli.reviewer.mode, ReviewerMode::Parent),
                                busy_or_closing: this.closing || this.local_cli.running,
                            };
                            if context.current() {
                                this.local_cli.reviewer.stop_unavailable=result.is_err();
                                this.local_cli.notice=match result { Ok(1)=>"The reviewer has stopped.".into(),
                                    Ok(n)=>format!("All {n} reviewers have stopped."),
                                    Err(_)=>"The reviewer state changed. Refresh reviewer state before relying on it.".into() };
                                cx.notify();
                            }
                        });}).detach();
                    }
                })));
        }
        if self.local_cli.reviewer.stop_unavailable {
            area = area.child("Stopped-reviewer state could not be verified. Refresh before relying on a previous reviewer having stopped.")
                .child(Button::new("ordinary.saved.reviewer.stop.retry").label("Refresh reviewer state")
                    .on_activate(disabled, cx.listener(|v, _, w, cx| { v.load_reviewer_checkouts(w, cx); cx.notify(); })));
        }
        let empty = field.read(cx).value().trim().is_empty();
        for (role, label) in [
            ("correctness", "Review correctness"),
            ("tests", "Review tests"),
            ("investigator", "Investigate a question"),
        ] {
            area = area.child(
                Button::new(format!("ordinary.saved.reviewer.{role}"))
                    .label(label)
                    .on_activate(
                        disabled || empty,
                        cx.listener(move |this, _, w, cx| this.inspect_reviewer(role, w, cx)),
                    ),
            );
        }
        area.child(close)
    }
    pub(super) fn reviewer_confirm(
        &self,
        request: &SavedReviewerRequest,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        div().flex().flex_col().gap_2()
            .child(format!("Independent {} review · {}",request.role(),request.workspace_root()))
            .child(format!("Source revision {}",request.revision()))
            .child(request.question().to_owned())
            .child("Starts a separate read-only reviewer in this checkout using one of this chat’s three review slots. Up to three minutes and eight steps.")
            .child(Button::new("ordinary.saved.reviewer.run").label("Choose Muse CLI and start review")
                .on_activate(disabled,cx.listener(|this,_,w,cx|this.select_local_cli(Check::Turn,w,cx))))
            .child(Button::new("ordinary.saved.reviewer.cancel").label("Back to review question")
                .on_activate(disabled,cx.listener(|this,_,_,cx|{this.local_cli.reviewer.request=None;this.local_cli.review=None;cx.notify();})))
    }
}

#[cfg(test)]
mod reviewer_inspection_tests {
    use super::{reviewer_checkout_result, reviewer_inspection_current, StopContext, ReviewerMode};
    #[::core::prelude::v1::test]
    fn stopped_reviewer_result_requires_the_original_context() {
        let valid = StopContext {
            same_request: true, same_profile: true, same_generation: true,
            same_owner: true, same_field: true, parent_visible: true, busy_or_closing: false,
        };
        assert!(valid.current());
        for stale in [
            StopContext { same_request: false, ..valid },
            StopContext { same_profile: false, ..valid },
            StopContext { same_generation: false, ..valid },
            StopContext { same_owner: false, ..valid },
            StopContext { same_field: false, ..valid },
            StopContext { parent_visible: false, ..valid },
            StopContext { busy_or_closing: true, ..valid },
        ] {
            assert!(!stale.current());
        }
    }
    #[::core::prelude::v1::test]
    fn failed_checkout_read_is_not_an_empty_catalog() {
        let empty = reviewer_checkout_result::<Vec<String>, ()>(Ok(Vec::new()));
        assert!(matches!(empty, Ok(rows) if rows.is_empty()));
        assert!(matches!(reviewer_checkout_result::<Vec<String>, ()>(Err(())), Err(ReviewerMode::CheckoutUnavailable)));
    }
    #[::core::prelude::v1::test]
    fn review_must_match_current_owner_question_and_checkout() {
        assert!(reviewer_inspection_current(true,true,true,true,true,true,true,false));
        assert!(!reviewer_inspection_current(false,true,true,true,true,true,true,false));
        assert!(!reviewer_inspection_current(true,false,true,true,true,true,true,false));
        assert!(!reviewer_inspection_current(true,true,false,true,true,true,true,false));
        assert!(!reviewer_inspection_current(true,true,true,false,true,true,true,false));
        assert!(!reviewer_inspection_current(true,true,true,true,false,true,true,false));
        assert!(!reviewer_inspection_current(true,true,true,true,true,false,true,false));
        assert!(!reviewer_inspection_current(true,true,true,true,true,true,false,false));
        assert!(!reviewer_inspection_current(true,true,true,true,true,true,true,true));
    }
}
