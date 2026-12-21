use super::super::Section;
use super::{FinanceBrowse, OrdinaryStartupView, finance_text};
use crate::{
    accessibility::DirectButtonActivation,
    muse_image_picker::{FilePoll, MuseImagePicker},
};
use chrono::Utc;
use gpui_kit::{
    component::{
        button::Button,
        input::{Input, InputEvent, InputState},
    },
    *,
};
use musebench_platform::{
    ordinary_profile::{FinancePublicationError, FinanceQuestionReview},
    process::{OrdinaryWorker, SavedTurnError},
    windows_services::VerifiedMuseExecutable,
};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::Duration;

struct Form {
    question: Entity<InputState>,
    _edits: Subscription,
}
struct Selected {
    image: Arc<VerifiedMuseExecutable>,
    selection: String,
    _picker: MuseImagePicker,
}
#[derive(Default)]
pub(super) struct MuseQuestion {
    form: Option<Form>,
    review: Option<FinanceQuestionReview>,
    selected: Option<Selected>,
    picker: Option<MuseImagePicker>,
    selection: String,
    attempt: u64,
    review_epoch: u64,
    cancel: Option<Arc<AtomicBool>>,
    consent: bool,
    answer: Option<String>,
    message: String,
    message_dismissible: bool,
}
impl MuseQuestion {
    pub(super) fn active(&self) -> bool { self.form.is_some() || self.picking() || self.running() }
    pub(super) fn invalidate(&mut self) {
        self.review_epoch = self.review_epoch.wrapping_add(1);
        self.review = None;
        self.selected = None;
        self.consent = false;
        self.answer = None;
    }
    pub(super) fn cancel(&mut self) {
        if let Some(flag) = &self.cancel {
            flag.store(true, Ordering::Release)
        }
        if let Some(p) = &mut self.picker {
            p.revoke()
        }
    }
    pub(super) fn picking(&self) -> bool {
        self.picker.is_some()
    }
    pub(super) fn running(&self) -> bool {
        self.cancel.is_some()
    }
}
impl Drop for MuseQuestion {
    fn drop(&mut self) {
        self.cancel();
    }
}
impl FinanceBrowse {
    pub(in crate::ordinary_startup_view) fn leave_muse(&mut self) -> bool {
        if self.muse.running() || self.muse.picking() {
            self.muse.cancel();
            self.muse.message = "Stopping the Finance question or file selection…".into();
            self.muse.message_dismissible = false;
            return false;
        }
        self.muse.invalidate();
        true
    }
    pub(in crate::ordinary_startup_view) fn stop_muse(&mut self) -> bool {
        if self.muse.running() || self.muse.picking() {
            self.muse.cancel();
            self.muse.message = "Stopping Muse…".into();
            self.muse.message_dismissible = false;
            true
        } else {
            false
        }
    }
    fn open_muse(&mut self, w: &mut Window, cx: &mut Context<OrdinaryStartupView>) {
        if self.busy || self.muse.picking() {
            return;
        }
        let input = cx.new(|cx| InputState::new(w, cx).placeholder("Ask about your finances"));
        let changes = cx.subscribe_in(&input, w, |this, _, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                this.finance.muse.invalidate();
                this.finance.muse.message.clear();
                cx.notify();
            }
        });
        self.muse.form = Some(Form {
            question: input,
            _edits: changes,
        });
        self.muse.invalidate();
        self.muse.message.clear();
        cx.notify();
    }
    fn review_muse(&mut self, w: &mut Window, cx: &mut Context<OrdinaryStartupView>) {
        if self.busy || self.muse.picking() || self.requires_reopen {
            return;
        }
        let Some((revision, month, code)) = self.report_scope() else {
            return;
        };
        let Some(form) = &self.muse.form else { return };
        if form
            .question
            .update(cx, |v, cx| v.marked_text_range(w, cx).is_some())
        {
            return;
        }
        let question = form.question.read(cx).value().to_string();
        let Some(mut owner) = self.owner.take() else {
            return;
        };
        self.muse.invalidate();
        self.muse.message.clear();
        self.busy = true;
        let generation = self.generation;
        let review_epoch = self.muse.review_epoch;
        let task = cx.background_executor().spawn(async move {
            let result = owner.review_muse_question(
                revision,
                &month,
                &code,
                &Utc::now().date_naive().to_string(),
                &question,
            );
            (owner, result)
        });
        cx.spawn(async move|this,cx|{let (owner,result)=task.await;let _=this.update(cx,|this,cx|{
            let f=&mut this.finance;if f.generation!=generation{return}f.owner=Some(owner);f.busy=false;
            // The owner must be returned even if the question was edited or
            // the review was dismissed while the read was in flight.
            if f.muse.review_epoch != review_epoch && !matches!(&result, Err(FinancePublicationError::Unknown)) {
                cx.notify();
                return;
            }
            match result {
                Ok(review)=>f.muse.review=Some(review),
                Err(FinancePublicationError::Unknown)=>{
                    f.muse.message="The saved Finance owner could not be verified. Reopen MuseBench before reviewing a question.".into();
                    f.muse.message_dismissible=false;
                }
                Err(FinancePublicationError::Stale)=>{
                    f.muse.message="Saved Finance changed. Refresh Finance and review the current summary before sending.".into();
                    f.muse.message_dismissible=true;
                }
                Err(FinancePublicationError::Rejected)=>{
                    f.muse.message="This question or summary cannot be reviewed safely. Check your question and current Finance data.".into();
                    f.muse.message_dismissible=true;
                }
            }
            cx.notify();
        });}).detach();
        cx.notify();
    }
    fn choose_muse(&mut self, w: &mut Window, cx: &mut Context<OrdinaryStartupView>) {
        if self.busy || self.muse.review.is_none() || self.muse.picking() {
            return;
        }
        self.muse.selected = None;
        self.muse.attempt = self.muse.attempt.wrapping_add(1);
        let selection = format!("finance-question-{}-{}", self.generation, self.muse.attempt);
        match MuseImagePicker::begin(&selection, w, cx) {
            Ok(picker) => {
                self.muse.picker = Some(picker);
                self.muse.selection = selection;
                self.muse.message = "Select the Muse CLI executable.".into();
                self.muse.message_dismissible = false;
            }
            Err(_) => {
                self.muse.message = "Could not open the Muse CLI file picker.".into();
                self.muse.message_dismissible = true;
                cx.notify();
                return;
            }
        }
        let generation = self.generation;
        cx.spawn_in(w, async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(40))
                    .await;
                if !this
                    .update_in(cx, |this, w, cx| this.poll_finance_muse(generation, w, cx))
                    .unwrap_or(false)
                {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }
    pub(super) fn muse_controls(&self, cx: &mut Context<OrdinaryStartupView>) -> Div {
        let mut panel = div().flex().flex_col().gap_2().child(
            finance_text("startup.finance.muse.heading", Role::Heading, "Ask Muse").text_lg(),
        );
        if self.muse.form.is_none() {
            return panel.child(
                Button::new("startup.finance.muse.open")
                    .label("Ask a question…")
                    .on_activate(
                        self.busy,
                        cx.listener(|this, _, w, cx| this.finance.open_muse(w, cx)),
                    ),
            );
        }
        let form = self.muse.form.as_ref().expect("checked");
        panel = panel.child(
            Input::new(&form.question)
                .aria_label("Question for Muse")
                .disabled(self.busy || self.muse.picking()),
        );
        if self.muse.running() {
            let status = if self.muse.message.is_empty() {
                "Muse is answering the reviewed question…"
            } else {
                self.muse.message.as_str()
            };
            return panel
                .child(finance_text(
                    "startup.finance.muse.running",
                    Role::Status,
                    status.to_owned(),
                ))
                .child(
                    Button::new("startup.finance.muse.stop")
                        .label("Stop")
                        .on_activate(
                            false,
                            cx.listener(|this, _, _, cx| {
                                this.finance.stop_muse();
                                cx.notify();
                            }),
                        ),
                );
        }
        panel = panel.child(
            Button::new("startup.finance.muse.review")
                .label("Review what will be sent")
                .on_activate(
                    self.busy || self.muse.picking(),
                    cx.listener(|this, _, w, cx| this.finance.review_muse(w, cx)),
                ),
        );
        if let Some(review) = &self.muse.review {
            panel=panel.child(finance_text("startup.finance.muse.preview.heading",Role::Heading,"Exact prompt to Muse"))
                .child(finance_text("startup.finance.muse.preview",Role::Group,review.prompt().to_owned()))
                .child(finance_text("startup.finance.muse.privacy",Role::Group,"This sends the displayed financial summary and question to Muse. The provider’s retention settings apply."))
                .child(Button::new("startup.finance.muse.consent").label(if self.muse.consent{"Consent given · change"}else{"I consent to send this summary"}).on_activate(self.busy||self.muse.picking(),cx.listener(|this,_,_,cx|{this.finance.muse.consent=!this.finance.muse.consent;cx.notify();})))
                .child(Button::new("startup.finance.muse.choose").label(if self.muse.selected.is_some(){"Choose a different Muse CLI"}else{"Choose Muse CLI"}).on_activate(self.busy||self.muse.picking(),cx.listener(|this,_,w,cx|this.finance.choose_muse(w,cx))))
                .child(Button::new("startup.finance.muse.send").label("Send reviewed question").on_activate(self.busy||self.muse.picking()||!self.muse.consent||self.muse.selected.is_none(),cx.listener(|this,_,w,cx|this.send_finance_muse(w,cx))));
        }
        if let Some(answer) = &self.muse.answer {
            panel = panel.child(finance_text(
                "startup.finance.muse.answer",
                Role::Group,
                answer.clone(),
            ));
        }
        if !self.muse.message.is_empty() {
            panel = panel.child(self.finance_notice(
                "startup.finance.muse.status",
                &self.muse.message, self.muse.message_dismissible, |f| &mut f.muse.message, cx,
            ));
        }
        panel
    }
}
impl OrdinaryStartupView {
    fn poll_finance_muse(
        &mut self,
        generation: u64,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let current = !self.closing
            && self.section == Section::Finance
            && self.finance.generation == generation
            && self.finance.muse.review.is_some();
        let Some(mut picker) = self.finance.muse.picker.take() else {
            return false;
        };
        match picker.poll(current, w, cx) {
            FilePoll::Waiting | FilePoll::Verifying => {
                self.finance.muse.picker = Some(picker);
                cx.notify();
                true
            }
            FilePoll::Ready(image) if current => {
                let selection = self.finance.muse.selection.clone();
                self.finance.muse.selected = Some(Selected {
                    image: Arc::new(image),
                    selection,
                    _picker: picker,
                });
                self.finance.muse.message =
                    "Muse CLI selected. Review and consent before sending.".into();
                self.finance.muse.message_dismissible = false;
                cx.notify();
                false
            }
            FilePoll::Cancelled => {
                self.finance.muse.message = "Selection cancelled.".into();
                self.finance.muse.message_dismissible = true;
                cx.notify();
                false
            }
            _ => {
                self.finance.muse.message = picker.failure_notice().into();
                self.finance.muse.message_dismissible = true;
                cx.notify();
                false
            }
        }
    }
    fn send_finance_muse(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.finance.busy || !self.finance.muse.consent || self.section != Section::Finance {
            return;
        }
        let Some(review) = self.finance.muse.review.take() else {
            return;
        };
        let Some(selected) = self.finance.muse.selected.take() else {
            self.finance.muse.review = Some(review);
            return;
        };
        if !selected.image.is_current_for(&selected.selection) {
            self.finance.muse.review = Some(review);
            self.finance.muse.message = "Muse CLI selection expired or changed. Choose the CLI again before sending.".into();
            self.finance.muse.message_dismissible = true;
            cx.notify();
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        self.finance.muse.cancel = Some(cancel);
        self.finance.muse.consent = false;
        self.finance.muse.answer = None;
        self.finance.muse.message.clear();
        self.finance.busy = true;
        let generation = self.finance.generation;
        let Selected {
            image,
            selection,
            _picker: picker,
        } = selected;
        let job = cx.background_executor().spawn(async move {
            OrdinaryWorker::run_finance_question_with_reason(&review, &image, &selection, &flag)
        });
        cx.spawn_in(w, async move |this, cx| {
            let result = job.await;
            drop(picker);
            let _ =
                this.update_in(cx, |this, _window, cx| {
                    let f = &mut this.finance;
                    if f.generation != generation {
                        return;
                    }
                    f.busy = false;
                    let cancelled = f
                        .muse
                        .cancel
                        .as_ref()
                        .is_some_and(|flag| flag.load(Ordering::Acquire));
                    f.muse.cancel = None;
                    match result {
                        Err((SavedTurnError::Unconfirmed, _)) => {
                            f.requires_reopen = true;
                            f.muse_uncertain = true;
                            f.state = None;
                            f.overview = None;
                        }
                        _ if cancelled => {
                            f.muse.message = "Muse was stopped. Review again before sending.".into();
                            f.muse.message_dismissible = true;
                        }
                        Ok(answer) => {
                            f.muse.answer = Some(answer);
                            f.muse.message = "Answer from Muse · verify important figures.".into();
                            f.muse.message_dismissible = false;
                        }
                        Err((_, reason)) => {
                            f.muse.message = reason.into();
                            f.muse.message_dismissible = true;
                        }
                    };
                    cx.notify();
                });
        })
        .detach();
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn leaving_revokes_question_consent_and_cancels_owned_run() {
        let mut state = MuseQuestion::default();
        state.consent = true;
        state.answer = Some("transient answer".into());
        state.invalidate();
        assert!(!state.consent && state.answer.is_none() && state.review.is_none());
        let flag = Arc::new(AtomicBool::new(false));
        state.cancel = Some(flag.clone());
        drop(state);
        assert!(flag.load(Ordering::Acquire));
    }
}
