use super::*;

#[derive(Default)]
pub(super) struct SideChatUi {
    review: Option<SideReview>,
    return_to: Option<(Target, String)>,
}
#[derive(Clone, Copy)]
enum LocalContext { Fork, Fresh }
pub(super) struct SideReview {
    local: Option<LocalContext>,
    target: Target,
    selection: String,
    queued: Option<(String, u64)>,
}
impl OrdinaryCodeView {
    fn side_chat_ready(&self) -> bool {
        !self.closing
            && !self.stale
            && !self.actor_stopped
            && !self.creation_uncertain
            && self.pending.is_none()
            && !self.dirty()
            && !self.instructions_dirty()
            && !self.instructions_uncertain
            && !self.memories.dirty()
            && !self.memories.uncertain
            && !self.speech.busy()
            && !self.queue_edit_open()
            && self.retained_draft.is_none()
            && self.recovery_insertion.is_none()
            && self.active().is_some_and(|o| {
                self.tasks.iter().any(|t| {
                    Some(&t.id) == o.task_id.as_ref()
                        && t.project_id == o.project_id
                        && t.archived != Some(true)
                        && matches!(t.mode.as_deref(), Some("manual" | "muse"))
                })
            })
    }
    pub(super) fn review_side_chat(
        &mut self,
        queued: Option<(String, u64)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.review_chat_context(queued, None, window, cx);
    }
    fn review_chat_context(&mut self, queued: Option<(String, u64)>, local: Option<LocalContext>, window: &mut Window, cx: &mut Context<Self>) {
        let method = if let Some(kind) = local {
            match kind { LocalContext::Fork => OrdinaryCodeMethod::CodeChatFork, LocalContext::Fresh => OrdinaryCodeMethod::CodeSessionRecover }
        } else if queued.is_some() {
            OrdinaryCodeMethod::CodeQueueSide
        } else {
            OrdinaryCodeMethod::CodeChatSide
        };
        if !self.side_chat_ready() || !self.available(method) {
            return;
        }
        let composing = self
            .input
            .update(cx, |v, cx| v.marked_text_range(window, cx).is_some());
        let instructions_composing = self
            .instructions_input
            .update(cx, |v, cx| v.marked_text_range(window, cx).is_some());
        if composing
            || instructions_composing
            || self.input.read(cx).value().as_ref() != self.saved
            || self.instructions_input.read(cx).value().as_ref() != self.instructions_saved
        {
            return;
        }
        let Some(snapshot) = self.snapshot.as_ref() else {
            return;
        };
        let Some(target) = snapshot.active.clone().filter(|t| t.task_id.is_some()) else {
            return;
        };
        let section = if queued.is_some() {
            OrdinaryCodeTaskReadParamsSection::V2
        } else {
            OrdinaryCodeTaskReadParamsSection::V0
        };
        let params = OrdinaryCodeTaskReadParams {
            target: OrdinaryCodeTaskReadParamsTarget {
                project_id: target.project_id.clone(),
                task_id: target.task_id.clone(),
            },
            section,
            cursor: None,
        };
        self.side_chats.review = None;
        self.send(
            Pending::SideReview(side_chats::SideReview {
                target,
                selection: snapshot.selection.clone(),
                queued, local,
            }),
            OrdinaryCodeOperation::CodeTaskRead(params),
        );
    }
    pub(super) fn finish_side_review(&mut self, review: SideReview, result: &OrdinaryCodeResult) {
        let current = self.snapshot.as_ref().is_some_and(|s| {
            s.selection == review.selection
                && s.active.as_ref().is_some_and(|o| {
                    o.project_id == review.target.project_id && o.task_id == review.target.task_id
                })
        });
        let OrdinaryCodeResult::CodeTaskRead(OrdinaryCodeData::Inline(page)) = result else {
            return;
        };
        if !current
            || self.stale
            || page.target.project_id != review.target.project_id
            || page.target.task_id != review.target.task_id
            || page.next_cursor.is_some()
            || page.items.len() != 1
        {
            return;
        }
        let supported = if let Some((id, revision)) = &review.queued {
            matches!(&page.items[0],OrdinaryCodeData::Inline(OrdinaryCodeSectionValue::Queue(q)) if q.queue_paused==Some(true)&&matches!(&q.items,OrdinaryCodeData::Inline(rows) if rows.len()<=5&&rows.iter().any(|r|r.id==*id&&r.revision.unwrap_or(0)==*revision&&side_queue_eligible(r))))
        } else {
            matches!(
                &page.items[0],
                OrdinaryCodeData::Inline(OrdinaryCodeSectionValue::Summary(_))
            )
        };
        if supported {
            self.side_chats.review = Some(review);
        } else {
            self.status="This entry cannot be safely moved to a fresh side chat. Keep it in its original queue.".into();
        }
    }
    fn confirm_side_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.side_chat_ready() {
            return;
        }
        let Some(review) = self.side_chats.review.as_ref() else {
            return;
        };
        if !self.snapshot.as_ref().is_some_and(|s| {
            s.selection == review.selection
                && s.active.as_ref().is_some_and(|o| {
                    o.project_id == review.target.project_id && o.task_id == review.target.task_id
                })
        }) {
            self.side_chats.review = None;
            return;
        }
        if self
            .input
            .update(cx, |v, cx| v.marked_text_range(window, cx).is_some())
            || self
                .instructions_input
                .update(cx, |v, cx| v.marked_text_range(window, cx).is_some())
            || self.input.read(cx).value().as_ref() != self.saved
            || self.instructions_input.read(cx).value().as_ref() != self.instructions_saved
        {
            return;
        }
        let Some(task_id) = review.target.task_id.clone() else {
            return;
        };
        let op = if let Some(kind) = review.local {
            match kind {
                LocalContext::Fork => OrdinaryCodeOperation::CodeChatFork(OrdinaryCodeChatForkParams {
                    target: OrdinaryCodeChatForkParamsTarget { project_id:review.target.project_id.clone(), task_id:Some(task_id.clone()) },
                    expected: OrdinaryCodeChatForkParamsExpected { selection:review.selection.clone() }, task_id:Some(task_id), message_id:None,
                }),
                LocalContext::Fresh => OrdinaryCodeOperation::CodeSessionRecover(OrdinaryCodeSessionRecoverParams {
                    target: OrdinaryCodeSessionRecoverParamsTarget { project_id:review.target.project_id.clone(), task_id:Some(task_id) },
                    expected: OrdinaryCodeSessionRecoverParamsExpected { selection:review.selection.clone() }, choice:OrdinaryCodeSessionRecoverParamsChoice::V1,
                }),
            }
        } else if let Some((id, revision)) = &review.queued {
            OrdinaryCodeOperation::CodeQueueSide(OrdinaryCodeQueueSideParams {
                target: OrdinaryCodeQueueSideParamsTarget {
                    project_id: review.target.project_id.clone(),
                    task_id: Some(task_id.clone()),
                },
                expected: OrdinaryCodeQueueSideParamsExpected {
                    selection: review.selection.clone(),
                },
                task_id,
                id: id.clone(),
                expected_revision: *revision,
            })
        } else {
            OrdinaryCodeOperation::CodeChatSide(OrdinaryCodeChatSideParams {
                target: OrdinaryCodeChatSideParamsTarget {
                    project_id: review.target.project_id.clone(),
                    task_id: Some(task_id.clone()),
                },
                expected: OrdinaryCodeChatSideParamsExpected {
                    selection: review.selection.clone(),
                },
                task_id,
                text: None,
            })
        };
        let source = review.target.clone();
        self.side_chats.review = None;
        self.send(Pending::SideCreate(source), op);
    }
    pub(super) fn finish_side_create(&mut self, source: Target, result: &OrdinaryCodeResult) {
        if let OrdinaryCodeResult::CodeSessionRecover(r) = result {
            if matches!(r.outcome,OrdinaryCodeOutcome::Applied) {
                self.side_chats.return_to=None;
                self.status="Cleared the disconnected local session context. Saved history and draft stay in this chat. Nothing was connected or sent.".into();
                self.reviewed_shelf=None;self.details=None;
                if !self.closing {self.refresh();}
                return;
            }
        }
        let value = match result {
            OrdinaryCodeResult::CodeChatSide(r) | OrdinaryCodeResult::CodeQueueSide(r) | OrdinaryCodeResult::CodeChatFork(r)
                if matches!(r.outcome, OrdinaryCodeOutcome::Applied) =>
            {
                match &r.value {
                    Some(OrdinaryCodeData::Inline(v)) => Some(v),
                    _ => None,
                }
            }
            _ => None,
        };
        if let Some(value) = value {
            self.side_chats.return_to = Some((source, value.task_id.clone()));
            self.status=if matches!(result,OrdinaryCodeResult::CodeChatFork(_)){"Opened an independent copy of the retained conversation window. The parent history and draft stay in their source chat. Nothing was connected or sent."}else{"Opened a fresh linked side chat. The original saved draft stays in its source chat. Nothing was sent or resumed."}.into();
            self.reviewed_shelf = None;
            self.details = None;
            if !self.closing {
                self.refresh();
            }
        } else {
            self.creation_uncertain = result
                .mutation_identity()
                .is_none_or(|r| matches!(r.outcome, OrdinaryCodeOutcome::Unknown));
            self.creation_reviewed = false;
            self.stale = true;
            self.status=if self.creation_uncertain{"Chat context change was not confirmed. It may already exist; reload and inspect saved chats before another attempt."}else{"Chat context change was rejected. The source keeps its saved draft and queue; reload before reviewing again."}.into();
        }
    }
    pub(super) fn side_chat_controls(
        &self,
        mut panel: Stateful<Div>,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        panel = panel.child(
            Button::new("ordinary.side.review")
                .label("Review fresh linked side chat")
                .disabled(
                    busy || !self.side_chat_ready()
                        || !self.available(OrdinaryCodeMethod::CodeChatSide),
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.review_side_chat(None, window, cx);
                    cx.notify();
                })),
        );
        for (id,label,kind,method) in [
            ("ordinary.fork.review","Review offline conversation fork",LocalContext::Fork,OrdinaryCodeMethod::CodeChatFork),
            ("ordinary.fresh.review","Review fresh local session context",LocalContext::Fresh,OrdinaryCodeMethod::CodeSessionRecover),
        ] {
            panel=panel.child(Button::new(id).label(label).disabled(busy||!self.side_chat_ready()||!self.available(method))
                .on_click(cx.listener(move |this,_,window,cx|{this.review_chat_context(None,Some(kind),window,cx);cx.notify();})));
        }
        if let Some((source, child)) = &self.side_chats.return_to {
            if self.active().is_some_and(|o| {
                o.project_id == source.project_id && o.task_id.as_ref() == Some(child)
            }) {
                let source = source.clone();
                panel = panel.child(
                    Button::new("ordinary.side.return")
                        .label("Return to source chat")
                        .disabled(busy || !self.side_chat_ready())
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if let Some(id) = source.task_id.clone() {
                                this.open_saved_target(
                                    id,
                                    source.project_id.clone(),
                                    false,
                                    window,
                                    cx,
                                );
                            }
                            cx.notify();
                        })),
                );
            }
        }
        if let Some(review) = &self.side_chats.review {
            let text = if let Some(kind)=review.local {
                match kind {
                    LocalContext::Fork => "Copy the retained conversation window into a new linked chat? Older stored history remains in the parent. The parent history and saved draft stay unchanged. Live/native sessions and individual message cuts are unavailable here. No process is started.",
                    LocalContext::Fresh => "Clear only this chat's saved local exec session context? Its history and draft stay unchanged. This is available only when this source has never acquired a runtime owner. It does not confirm cleanup of any other process, connect, replay or send.",
                }
            } else if review.queued.is_some() {
                "Move only this reviewed paused queue entry into a fresh linked side chat draft? Its saved text, mode and attachments move with it. Other queue entries and the source saved draft stay. Nothing is sent or resumed."
            } else {
                "Create a fresh linked side chat? It starts without the source conversation or draft. Your source saved draft stays in its original chat. No live session is forked and nothing is sent."
            };
            panel = panel
                .child(
                    div()
                        .id("ordinary.side.confirmation")
                        .role(Role::Status)
                        .aria_label(text)
                        .child(text),
                )
                .child(
                    Button::new("ordinary.side.keep")
                        .label("Keep current chat and queue")
                        .disabled(busy)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.side_chats.review = None;
                            this.status =
                                "Kept the original chat and queue. No context change was requested."
                                    .into();
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("ordinary.side.confirm")
                        .label(if let Some(kind)=review.local {
                            match kind {LocalContext::Fork=>"Confirm offline conversation fork",LocalContext::Fresh=>"Confirm fresh local session context"}
                        } else if review.queued.is_some() {
                            "Confirm move queued request to side chat"
                        } else {
                            "Confirm create fresh linked side chat"
                        })
                        .disabled(busy || !self.side_chat_ready())
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.confirm_side_chat(window, cx);
                            cx.notify();
                        })),
                );
        }
        panel
    }
}
pub(super) fn side_queue_eligible(row: &OrdinaryCodeQueueItem) -> bool {
    matches!(&row.text, OrdinaryCodeData::Inline(_))
        && matches!(row.mode.as_str(), "chat" | "plan")
        && !matches!(row.delivery.as_deref(), Some("sending" | "unknown"))
        && row.workflow.is_none()
        && row.handoff.is_none()
        && row
            .required_checks
            .as_ref()
            .is_none_or(|c| matches!(c,OrdinaryCodeData::Inline(items) if items.is_empty()))
        && matches!(&row.files, OrdinaryCodeData::Inline(_))
        && matches!(&row.images, OrdinaryCodeData::Inline(_))
        && matches!(&row.annotations, OrdinaryCodeData::Inline(_))
}
