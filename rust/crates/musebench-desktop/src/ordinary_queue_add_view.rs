use super::*;
#[derive(Default)]
pub(super) struct QueueAddUi {
    review: Option<AddReview>,
    pub(super) uncertain: bool,
}
struct AddReview {
    target: Target,
    selection: String,
    revision: Revision,
    text: String,
    mode: String,
    summary: String,
}
impl OrdinaryCodeView {
    fn queue_add_ready(&self) -> bool {
        !self.closing&&!self.stale&&!self.actor_stopped&&!self.queue_add.uncertain&&self.pending.is_none()&&!self.dirty()&&!self.instructions_dirty()&&!self.instructions_uncertain&&!self.memories.dirty()&&!self.memories.uncertain&&!self.speech.busy()&&self.available(OrdinaryCodeMethod::CodeQueueAdd)&&self.attachment_shelf().is_some_and(|(_,_,s)|s.draft.as_ref().is_some_and(|d|matches!(&d.text,OrdinaryCodeData::Inline(t) if !t.trim().is_empty()&&t==&self.saved)&&matches!(d.mode.as_str(),"chat"|"plan")))&&self.active().is_some_and(|o|self.tasks.iter().any(|t|Some(&t.id)==o.task_id.as_ref()&&t.project_id==o.project_id&&t.mode.as_deref()==Some("muse")&&t.archived!=Some(true)))
    }
    fn review_queue_add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.queue_add_ready() {
            return;
        }
        if self
            .input
            .update(cx, |v, cx| v.marked_text_range(window, cx).is_some())
            || self.input.read(cx).value().as_ref() != self.saved
        {
            return;
        }
        let Some((target, selection, shelf)) = self.attachment_shelf() else {
            return;
        };
        let Some(draft) = shelf.draft.as_ref() else {
            return;
        };
        let OrdinaryCodeData::Inline(text) = &draft.text else {
            return;
        };
        let summary=format!("Save this draft to the paused queue? It keeps mode {} · {} files · {} images · {} annotations. The matching saved draft will move out of the composer only after the source confirms it. Surrounding text whitespace is trimmed as in the original queue. Nothing is sent or resumed.",draft.mode,draft_attachment_count(&draft.files),draft_attachment_count(&draft.images),draft.annotations.as_ref().map(draft_attachment_count).unwrap_or_else(||"0".into()));
        self.queue_add.review = Some(AddReview {
            target: target.clone(),
            selection: selection.clone(),
            revision: shelf.draft_revision,
            text: text.clone(),
            mode: draft.mode.clone(),
            summary,
        });
    }
    fn confirm_queue_add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.queue_add_ready() {
            return;
        }
        let Some(review) = self.queue_add.review.as_ref() else {
            return;
        };
        if self
            .input
            .update(cx, |v, cx| v.marked_text_range(window, cx).is_some())
            || self.input.read(cx).value().as_ref() != review.text
            || self.saved != review.text
            || !self.attachment_shelf().is_some_and(|(o, s, shelf)| {
                o.project_id == review.target.project_id
                    && o.task_id == review.target.task_id
                    && s == &review.selection
                    && shelf.draft_revision == review.revision
            })
        {
            self.status = "The draft changed. Review the saved draft again before queueing.".into();
            return;
        }
        let refresh = PromptRefresh {
            target: review.target.clone(),
            selection: review.selection.clone(),
            baseline: review.text.clone(),
        };
        let op = OrdinaryCodeOperation::CodeQueueAdd(OrdinaryCodeQueueAddParams {
            target: OrdinaryCodeQueueAddParamsTarget {
                project_id: review.target.project_id.clone(),
                task_id: review.target.task_id.clone(),
            },
            expected: OrdinaryCodeQueueAddParamsExpected {
                selection: review.selection.clone(),
            },
            text: review.text.clone(),
            mode: Some(if review.mode == "plan" {
                OrdinaryCodeQueueAddParamsMode::V1
            } else {
                OrdinaryCodeQueueAddParamsMode::V0
            }),
            files: None,
            images: None,
            annotations: None,
            run_options: None,
        });
        self.send(Pending::QueueAdd(refresh), op);
    }
    pub(super) fn finish_queue_add(&mut self, refresh: PromptRefresh, result: &OrdinaryCodeResult) {
        self.queue_add.review = None;
        self.stale = true;
        self.reviewed_shelf = None;
        if result
            .mutation_identity()
            .is_some_and(|v| matches!(v.outcome, OrdinaryCodeOutcome::Applied))
        {
            self.prompt_refresh = Some(refresh);
            self.recovery_insertion = None;
            self.status="Saved draft moved to the paused queue. Refreshing the original source; nothing was sent.".into();
        } else {
            self.queue_add.uncertain = result
                .mutation_identity()
                .is_some_and(|v| matches!(v.outcome, OrdinaryCodeOutcome::Unknown));
            self.status="Moving the draft was not confirmed. Keep the current text and reload the saved draft and queue before trying again.".into();
        }
    }
    pub(super) fn queue_add_controls(
        &self,
        mut panel: Stateful<Div>,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        panel=panel.child(Button::new("ordinary.queue.add.review").label("Review saved draft for paused queue").disabled(busy||!self.queue_add_ready()).on_click(cx.listener(|this,_,window,cx|{this.review_queue_add(window,cx);cx.notify();})))
            .child(div().id("ordinary.queue.add.help").role(Role::Status).child("Save the draft first. Queues belong to disconnected Muse chats. Manual journals store entries locally. Source-owned attachments are checked again before moving a draft."));
        if let Some(review) = &self.queue_add.review {
            panel = panel
                .child(
                    div()
                        .id("ordinary.queue.add.confirmation")
                        .role(Role::Status)
                        .aria_label(review.summary.clone())
                        .child(review.summary.clone()),
                )
                .child(
                    Button::new("ordinary.queue.add.keep")
                        .label("Keep saved draft")
                        .disabled(busy)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.queue_add.review = None;
                            this.status = "Saved draft kept. No queue change was requested.".into();
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("ordinary.queue.add.confirm")
                        .label("Confirm move saved draft to paused queue")
                        .disabled(busy || !self.queue_add_ready())
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.confirm_queue_add(window, cx);
                            cx.notify();
                        })),
                );
        }
        panel
    }
}
