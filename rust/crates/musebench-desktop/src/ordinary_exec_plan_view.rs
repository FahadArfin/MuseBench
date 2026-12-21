use super::*;
use crate::ordinary_code_actor::ComposerTurn;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

pub(super) struct InFlight {
    pub refresh: PromptRefresh,
    cancel: Arc<AtomicBool>,
    queued: bool,
    kind: ComposerTurn,
}
impl InFlight {
    pub fn stop(&self) {
        self.cancel.store(true, Ordering::Release);
    }
}
impl Drop for InFlight {
    fn drop(&mut self) {
        self.stop();
    }
}

impl OrdinaryCodeView {
    fn plan_chat(&self) -> bool {
        self.selected_task()
            .is_some_and(|t| t.mode.as_deref() == Some("muse") && t.archived != Some(true))
    }
    fn turn_ready(&self, kind: ComposerTurn) -> bool {
        let draft_mode = match kind {
            ComposerTurn::Plan => "plan",
            ComposerTurn::ChatNoShell => "chat",
        };
        if self.draft_mode != draft_mode {
            return false;
        }
        if !self.plan_chat()
            || self.closing
            || self.actor_stopped
            || self.stale
            || self.dirty()
            || self.pending.is_some()
            || !self.editable
            || self.speech.busy()
            || !self.available(OrdinaryCodeMethod::CodeMessageSend)
        {
            return false;
        }
        let Some((owner, selection, shelf)) = self.attachment_shelf() else {
            return false;
        };
        self.plan_connection.as_ref().is_some_and(|(t,s)|s==selection&&t.project_id==owner.project_id&&t.task_id==owner.task_id)
            && shelf.draft.as_ref().is_some_and(|d| d.mode==draft_mode
                && matches!(&d.text,OrdinaryCodeData::Inline(text) if text==&self.saved && !text.trim().is_empty())
                && matches!(&d.files,OrdinaryCodeData::Inline(files) if files.is_empty())
                && matches!(&d.images,OrdinaryCodeData::Inline(images) if images.is_empty())
                && d.annotations.as_ref().is_none_or(|v|matches!(v,OrdinaryCodeData::Inline(rows) if rows.is_empty())))
    }

    // A separately reviewed mode change preserves attachments and historical extension fields.
    fn save_draft_mode(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.closing
            || self.actor_stopped
            || self.pending.is_some()
            || self.speech.busy()
            || !self.editable
            || self
                .input
                .update(cx, |v, cx| v.marked_text_range(window, cx).is_some())
            || self.input.read(cx).value().as_ref() != self.draft
            || self.draft.trim().is_empty()
            || self.draft.encode_utf16().count() > 16000
        {
            return;
        }
        let Some((owner, selection, shelf)) = self.attachment_shelf() else {
            return;
        };
        let prev = shelf.draft.as_ref().map(|d| d.mode.as_str());
        if !matches!(prev, None | Some("chat" | "plan")) {
            return;
        }
        let (mode, previous_mode) = match prev {
            Some("chat") => (
                OrdinaryCodeDraftSaveParamsMode::V1,
                Some(OrdinaryCodeDraftSaveParamsPreviousMode::V0),
            ),
            Some("plan") => (
                OrdinaryCodeDraftSaveParamsMode::V0,
                Some(OrdinaryCodeDraftSaveParamsPreviousMode::V1),
            ),
            None => (OrdinaryCodeDraftSaveParamsMode::V1, None),
            _ => return,
        };
        let p = OrdinaryCodeDraftSaveParams {
            owner: OrdinaryCodeDraftSaveParamsOwner {
                project_id: owner.project_id.clone(),
                task_id: owner.task_id.clone(),
            },
            expected_draft_revision: shelf.draft_revision,
            text: self.draft.clone(),
            mode,
            previous_mode,
            files: vec![],
            images: vec![],
            annotations: vec![],
            text_only: Some(true),
            selection: Some(selection.clone()),
        };
        self.send(
            Pending::Save(self.draft.clone(), false),
            OrdinaryCodeOperation::CodeDraftSave(p),
        );
    }

    fn submit_saved_turn(
        &mut self,
        kind: ComposerTurn,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.turn_ready(kind)
            || self
                .input
                .update(cx, |v, cx| v.marked_text_range(window, cx).is_some())
            || self.input.read(cx).value().as_ref() != self.saved
        {
            return;
        }
        let Some((owner, selection, _)) = self.attachment_shelf() else {
            return;
        };
        let refresh = PromptRefresh {
            target: owner.clone(),
            selection: selection.clone(),
            baseline: self.saved.clone(),
        };
        let p = OrdinaryCodeMessageSendParams {
            target: OrdinaryCodeMessageSendParamsTarget {
                project_id: owner.project_id.clone(),
                task_id: owner.task_id.clone(),
            },
            expected: OrdinaryCodeMessageSendParamsExpected {
                selection: selection.clone(),
            },
            text: self.saved.clone(),
            mode: Some(kind.mode()),
            files: Some(vec![]),
            images: Some(vec![]),
            annotations: Some(vec![]),
        };
        let cancel = Arc::new(AtomicBool::new(false));
        match self.actor.submit_composer_turn(kind, p, cancel.clone()) {
            Ok(ticket) => {
                self.pending = Some((
                    Pending::ExecPlan(InFlight {
                        refresh,
                        cancel,
                        queued: false,
                        kind,
                    }),
                    ticket,
                    self.event_epoch,
                ));
                self.status = "Submitting the saved draft to the selected Muse CLI…".into();
            }
            Err(_) => self.status = "The selected chat could not start this turn.".into(),
        }
    }

    pub(super) fn submit_reviewed_queue_plan(
        &mut self,
        head: crate::ordinary_code_actor::ReviewedQueuePlan,
        target: Target,
        selection: String,
    ) {
        if self.pending.is_some()
            || !self.plan_connection.as_ref().is_some_and(|(t, s)| {
                s == &selection && t.project_id == target.project_id && t.task_id == target.task_id
            })
        {
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let refresh = PromptRefresh {
            target,
            selection,
            baseline: self.saved.clone(),
        };
        match self.actor.submit_queued_plan(head, cancel.clone()) {
            Ok(ticket) => {
                self.pending = Some((
                    Pending::ExecPlan(InFlight {
                        refresh,
                        cancel,
                        queued: true,
                        kind: ComposerTurn::Plan,
                    }),
                    ticket,
                    self.event_epoch,
                ));
                self.status = "Submitting the reviewed queue entry to Muse…".into();
            }
            Err(_) => self.status = "This queued entry could not be submitted.".into(),
        }
    }
    pub(super) fn finish_plan_request(
        &mut self,
        turn: InFlight,
        result: Option<&OrdinaryCodeResult>,
    ) {
        if turn.queued {
            self.finish_queue_delivery(&turn.refresh, result);
            return;
        }
        self.reviewed_shelf = None;
        self.stale = true;
        if matches!(result,Some(OrdinaryCodeResult::CodeMessageSend(r)) if matches!(r.outcome,OrdinaryCodeOutcome::Applied))
        {
            self.prompt_refresh = Some(PromptRefresh {
                target: turn.refresh.target.clone(),
                selection: turn.refresh.selection.clone(),
                baseline: turn.refresh.baseline.clone(),
            });
            self.recovery_insertion = None;
            self.history.clear();
            self.status = match turn.kind {
                ComposerTurn::Plan => {
                    "Muse accepted the plan. Loading the saved run and conversation."
                }
                ComposerTurn::ChatNoShell => {
                    "Muse accepted the chat. Loading its run and workspace changes."
                }
            }
            .into();
        } else {
            self.status="Submission was not confirmed. Review the saved draft, workspace changes and run history before sending again.".into();
        }
        self.runtime_reread = Some((turn.refresh.target.clone(), turn.refresh.selection.clone()));
    }

    pub(super) fn plan_controls(
        &self,
        mut panel: Stateful<Div>,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        if let Some((Pending::ExecPlan(turn), _, _)) = self.pending.as_ref() {
            return panel.child(
                Button::new("ordinary.plan.stop-owned")
                    .label(match turn.kind {
                        ComposerTurn::Plan => "Stop this plan",
                        ComposerTurn::ChatNoShell => "Stop this chat turn",
                    })
                    .on_activate(
                        false,
                        cx.listener(|this, _, _, cx| {
                            if let Some((Pending::ExecPlan(turn), _, _)) = &this.pending {
                                turn.stop();
                                this.status = "Stopping the turn and checking its process…".into();
                                cx.notify();
                            }
                        }),
                    ),
            );
        }
        if !self.plan_chat() {
            return panel;
        }
        panel = panel.child(
            Button::new("ordinary.draft.change-mode")
                .label(if self.draft_mode == "plan" {
                    "Save as chat draft"
                } else {
                    "Save as plan draft"
                })
                .on_activate(
                    busy || self.stale
                        || !self.editable
                        || self.draft.trim().is_empty()
                        || self.attachment_shelf().is_none(),
                    cx.listener(|this, _, window, cx| {
                        this.save_draft_mode(window, cx);
                        cx.notify();
                    }),
                ),
        );
        if self.draft_mode == "plan" {
            panel = panel.child(
                Button::new("ordinary.plan.send-owned")
                    .label("Send read-only plan to Muse")
                    .on_activate(
                        busy || !self.turn_ready(ComposerTurn::Plan),
                        cx.listener(|this, _, window, cx| {
                            this.submit_saved_turn(ComposerTurn::Plan, window, cx);
                            cx.notify();
                        }),
                    ),
            );
        } else if self.draft_mode == "chat" && self.plan_connection.is_some() {
            panel = panel
                .child(div().child("Muse can write files in this workspace and use web search. Shell access is off. If Muse requests approval, the turn stops."))
                .child(Button::new("ordinary.chat.send-no-shell").label("Send chat without shell")
                    .on_activate(busy || !self.turn_ready(ComposerTurn::ChatNoShell), cx.listener(|this, _, window, cx| {
                        this.submit_saved_turn(ComposerTurn::ChatNoShell, window, cx);
                        cx.notify();
                    })));
        }
        panel
    }
}
