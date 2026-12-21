use super::*;
use serde_json::json;

#[derive(Default)]
pub(super) struct HandoffUi {
    recipient: Option<(Target, String, Vec<String>)>,
    reviewed: Option<(Target, String, Revision, String)>,
    pending: Option<(bool, Target, String, OrdinaryTicket)>,
    unknown: bool,
    message: String,
}
impl HandoffUi {
    pub(super) fn busy(&self) -> bool {
        self.pending.is_some()
    }
}
impl OrdinaryCodeView {
    fn handoff_recipient_read(&mut self) {
        if self.stale
            || self.dirty()
            || self.pending.is_some()
            || self.handoff.busy()
            || self.handoff.unknown
        {
            return;
        }
        let Some(target) = self.active().filter(|v| v.task_id.is_some()) else {
            return;
        };
        let Some(snapshot) = &self.snapshot else {
            return;
        };
        let selection = snapshot.selection.clone();
        let title = self
            .tasks
            .iter()
            .find(|t| Some(&t.id) == target.task_id.as_ref())
            .map(|t| t.title.clone())
            .unwrap_or_else(|| "Selected chat".into());
        self.handoff.recipient = None;
        self.handoff.reviewed = None;
        match self.actor.submit(OrdinaryCodeOperation::CodeTaskRead(
            OrdinaryCodeTaskReadParams {
                target: target.clone(),
                section: OrdinaryCodeTaskReadParamsSection::V2,
                cursor: None,
            },
        )) {
            Ok(ticket) => {
                self.handoff.pending = Some((false, target, selection, ticket));
                self.handoff.message = format!("Reading paused queue for {title}…");
            }
            Err(_) => self.handoff.message = "Recipient review is unavailable.".into(),
        }
    }
    fn handoff_review_source(&mut self) {
        if self.stale || self.dirty() || self.handoff.busy() || self.handoff.unknown {
            return;
        }
        let Some((recipient, _, _)) = &self.handoff.recipient else {
            return;
        };
        let Some((owner, selection, shelf)) = &self.reviewed_shelf else {
            return;
        };
        let current = self.snapshot.as_ref().is_some_and(|s| {
            s.selection == *selection
                && s.active
                    .as_ref()
                    .is_some_and(|a| a.project_id == owner.project_id && a.task_id == owner.task_id)
        });
        if !current || owner.task_id.is_none() || owner.task_id == recipient.task_id {
            return;
        }
        let Some(draft) = shelf.draft.as_ref() else {
            self.handoff.message = "Save a source draft first.".into();
            return;
        };
        let OrdinaryCodeData::Inline(text) = &draft.text else {
            self.handoff.message = "This saved draft cannot be reviewed inline.".into();
            return;
        };
        if text.trim().is_empty() || text.encode_utf16().count() > 16000 {
            return;
        }
        self.handoff.reviewed = Some((
            owner.clone(),
            selection.clone(),
            shelf.draft_revision,
            text.clone(),
        ));
    }
    fn handoff_confirm(&mut self) {
        if self.stale
            || self.dirty()
            || self.pending.is_some()
            || self.handoff.busy()
            || self.handoff.unknown
        {
            return;
        }
        let Some((owner, selection, revision, text)) = self.handoff.reviewed.clone() else {
            return;
        };
        let Some((recipient, _, _)) = self.handoff.recipient.as_ref() else {
            return;
        };
        let Some(target_task_id) = recipient.task_id.clone() else {
            return;
        };
        let Some(source_task_id) = owner.task_id.clone() else {
            return;
        };
        let valid = self.reviewed_shelf.as_ref().is_some_and(|(o, s, shelf)| {
            o.project_id == owner.project_id
                && o.task_id == owner.task_id
                && s == &selection
                && shelf.draft_revision == revision
                && shelf
                    .draft
                    .as_ref()
                    .is_some_and(|d| matches!(&d.text,OrdinaryCodeData::Inline(v) if v==&text))
        }) && self.snapshot.as_ref().is_some_and(|s| {
            s.selection == selection
                && s.active
                    .as_ref()
                    .is_some_and(|a| a.project_id == owner.project_id && a.task_id == owner.task_id)
        });
        if !valid {
            return;
        }
        let mut random = [0u8; 16];
        if getrandom::fill(&mut random).is_err() {
            self.handoff.message = "Handoff identity is unavailable.".into();
            return;
        }
        let id = format!(
            "handoff-{}",
            random
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>()
        );
        let params = json!({"target":owner,"expected":{"selection":selection},"id":id,"sourceTaskId":source_task_id,"targetTaskId":target_task_id,"text":text,"files":[]});
        let Ok(params) = serde_json::from_value(params) else {
            return;
        };
        match self
            .actor
            .submit(OrdinaryCodeOperation::CodeContextHandoff(params))
        {
            Ok(ticket) => {
                self.handoff.pending = Some((true, owner, selection, ticket));
                self.handoff.message = "Saving reviewed handoff to the paused queue…".into();
            }
            Err(_) => self.handoff.message = "Handoff admission is unavailable.".into(),
        }
    }
    pub(super) fn poll_handoff(&mut self) -> bool {
        let Some((mutation, owner, selection, ticket)) = self.handoff.pending.take() else {
            return false;
        };
        let Some(result) = ticket.poll() else {
            self.handoff.pending = Some((mutation, owner, selection, ticket));
            return false;
        };
        if mutation {
            let outcome = result
                .ok()
                .filter(|r| r.error.is_none())
                .and_then(|r| r.result)
                .and_then(|r| r.mutation_identity().map(|i| i.outcome.clone()));
            self.handoff.reviewed = None;
            self.handoff.recipient = None;
            match outcome {
                Some(OrdinaryCodeOutcome::Applied) => {
                    self.handoff.message =
                        "Handoff saved to the paused recipient queue; nothing was sent.".into();
                    self.refresh();
                }
                Some(OrdinaryCodeOutcome::Rejected) => {
                    self.handoff.message = "Handoff rejected; review both chats again.".into()
                }
                _ => {
                    self.handoff.unknown = true;
                    self.handoff.message="Handoff outcome is unconfirmed. Reopen and check the recipient before retrying.".into();
                }
            }
            return true;
        }
        let current = !self.stale
            && self.snapshot.as_ref().is_some_and(|s| {
                s.selection == selection
                    && s.active.as_ref().is_some_and(|a| {
                        a.project_id == owner.project_id && a.task_id == owner.task_id
                    })
            });
        if current {
            if let Some(OrdinaryCodeResult::CodeTaskRead(OrdinaryCodeData::Inline(page))) = result
                .ok()
                .filter(|r| r.error.is_none())
                .and_then(|r| r.result)
            {
                if page.next_cursor.is_none() && page.items.len() == 1 {
                    if let OrdinaryCodeData::Inline(OrdinaryCodeSectionValue::Queue(queue)) =
                        &page.items[0]
                    {
                        if queue.queue_paused == Some(true) && queue.queue_hold == Some(true) {
                            if let OrdinaryCodeData::Inline(items) = &queue.items {
                                let mut rows = Vec::new();
                                for item in items {
                                    if let OrdinaryCodeData::Inline(text) = &item.text {
                                        rows.push(text.clone());
                                    } else {
                                        self.handoff.message =
                                            "A queued item cannot be reviewed inline.".into();
                                        return true;
                                    }
                                }
                                let title = self
                                    .tasks
                                    .iter()
                                    .find(|t| Some(&t.id) == owner.task_id.as_ref())
                                    .map(|t| t.title.clone())
                                    .unwrap_or_else(|| "Selected chat".into());
                                self.handoff.recipient = Some((owner, title, rows));
                                self.handoff.message="Recipient queue reviewed. Select another chat and review its saved draft.".into();
                                return true;
                            }
                        }
                    }
                }
            }
        }
        self.handoff.message =
            "Pause the recipient queue, then review its complete saved queue.".into();
        true
    }
    pub(super) fn handoff_controls(
        &self,
        mut panel: Stateful<Div>,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let disabled =
            busy || self.handoff.busy() || self.handoff.unknown || self.stale || self.dirty();
        panel = panel
            .child(
                div()
                    .id("ordinary.handoff.heading")
                    .role(Role::Heading)
                    .child("Handoff to paused chat"),
            )
            .child(
                Button::new("ordinary.handoff.recipient")
                    .label("Review selected chat as recipient")
                    .disabled(disabled || self.active().and_then(|o| o.task_id).is_none())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.handoff_recipient_read();
                        cx.notify();
                    })),
            );
        if !self.handoff.message.is_empty() {
            panel = panel.child(self.handoff.message.clone());
        }
        if let Some((target, title, rows)) = &self.handoff.recipient {
            panel = panel.child(format!("Recipient: {title} · {} queued", rows.len()));
            for (i, text) in rows.iter().enumerate() {
                for (n, part) in accessible_message_chunks(text).into_iter().enumerate() {
                    panel = panel.child(
                        div()
                            .id(SharedString::from(format!(
                                "ordinary.handoff.queue.{i}.{n}"
                            )))
                            .role(Role::Group)
                            .aria_label(part.clone())
                            .child(part),
                    );
                }
            }
            let another = self
                .active()
                .is_some_and(|o| o.task_id.is_some() && o.task_id != target.task_id);
            panel = panel.child(
                Button::new("ordinary.handoff.review")
                    .label("Review saved draft for recipient")
                    .disabled(disabled || !another)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.handoff_review_source();
                        cx.notify();
                    })),
            );
            if let Some((_, _, _, text)) = &self.handoff.reviewed {
                panel=panel.child("Confirm this saved text for the paused recipient. Drafts and attachments stay in their original chats; nothing is sent.");
                for (i, part) in accessible_message_chunks(text).into_iter().enumerate() {
                    panel = panel.child(
                        div()
                            .id(SharedString::from(format!("ordinary.handoff.text.{i}")))
                            .role(Role::Group)
                            .aria_label(part.clone())
                            .child(part),
                    );
                }
                panel = panel
                    .child(
                        Button::new("ordinary.handoff.confirm")
                            .label("Confirm paused handoff")
                            .disabled(disabled)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.handoff_confirm();
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("ordinary.handoff.cancel")
                            .label("Cancel handoff review")
                            .disabled(disabled)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.handoff.reviewed = None;
                                cx.notify();
                            })),
                    );
            }
        }
        panel
    }
}

#[derive(Default)]
pub(super) struct TransferUi {
    reviewed: Option<(Target, String, OrdinaryCodeDraftTransferParamsExpected)>,
    pending: Option<(bool, Target, String, OrdinaryTicket)>,
    unknown: bool,
    message: String,
}
impl TransferUi {
    pub(super) fn busy(&self) -> bool {
        self.pending.is_some()
    }
}
impl OrdinaryCodeView {
    fn transfer_load(&mut self) {
        if self.stale
            || self.dirty()
            || self.pending.is_some()
            || self.handoff.busy()
            || self.draft_transfer.busy()
            || self.draft_transfer.unknown
        {
            return;
        }
        let Some((target, _, _)) = &self.handoff.recipient else {
            return;
        };
        let Some(snapshot) = &self.snapshot else {
            return;
        };
        if !snapshot
            .active
            .as_ref()
            .is_some_and(|o| o.project_id == target.project_id && o.task_id == target.task_id)
        {
            return;
        }
        let empty = self
            .reviewed_shelf
            .as_ref()
            .is_some_and(|(owner, selection, shelf)| {
                owner.project_id == target.project_id
                    && owner.task_id == target.task_id
                    && selection == &snapshot.selection
                    && shelf.draft.is_none()
            });
        if !empty {
            self.draft_transfer.message =
                "The selected recipient needs an empty saved draft. Reload its draft first.".into();
            return;
        }
        let selection = snapshot.selection.clone();
        let target = target.clone();
        match self.actor.submit(OrdinaryCodeOperation::CodePromptsRead(
            OrdinaryCodePromptsReadParams {
                project_id: target.project_id.clone(),
                task_id: None,
            },
        )) {
            Ok(ticket) => {
                self.draft_transfer.reviewed = None;
                self.draft_transfer.pending = Some((false, target, selection, ticket));
                self.draft_transfer.message = "Reading the saved project new-chat draft…".into();
            }
            Err(_) => self.draft_transfer.message = "The project draft is unavailable.".into(),
        }
    }
    fn transfer_confirm(&mut self) {
        if self.stale
            || self.dirty()
            || self.pending.is_some()
            || self.draft_transfer.busy()
            || self.draft_transfer.unknown
        {
            return;
        }
        let Some((target, selection, expected)) = self.draft_transfer.reviewed.clone() else {
            return;
        };
        if !self.snapshot.as_ref().is_some_and(|s| {
            s.selection == selection
                && s.active.as_ref().is_some_and(|o| {
                    o.project_id == target.project_id && o.task_id == target.task_id
                })
        }) {
            return;
        }
        let Some(target_task_id) = target.task_id.clone() else {
            return;
        };
        let params = OrdinaryCodeDraftTransferParams {
            project_id: target.project_id.clone(),
            task_id: None,
            target_task_id,
            expected,
        };
        match self
            .actor
            .submit(OrdinaryCodeOperation::CodeDraftTransfer(params))
        {
            Ok(ticket) => {
                self.draft_transfer.pending = Some((true, target, selection, ticket));
                self.draft_transfer.message = "Moving the reviewed project draft…".into();
            }
            Err(_) => self.draft_transfer.message = "The draft transfer is unavailable.".into(),
        }
    }
    pub(super) fn poll_draft_transfer(&mut self) -> bool {
        let Some((mutation, target, selection, ticket)) = self.draft_transfer.pending.take() else {
            return false;
        };
        let Some(result) = ticket.poll() else {
            self.draft_transfer.pending = Some((mutation, target, selection, ticket));
            return false;
        };
        if mutation {
            let outcome = result
                .ok()
                .filter(|r| r.error.is_none())
                .and_then(|r| r.result)
                .and_then(|r| r.mutation_identity().map(|i| i.outcome.clone()));
            self.draft_transfer.reviewed = None;
            match outcome {
                Some(OrdinaryCodeOutcome::Applied) => {
                    self.draft_transfer.message =
                        "Project draft moved to the selected chat. Nothing was sent.".into();
                    self.refresh();
                }
                Some(OrdinaryCodeOutcome::Rejected) => {
                    self.draft_transfer.message =
                        "Draft transfer rejected. Review both drafts again.".into()
                }
                _ => {
                    self.draft_transfer.unknown = true;
                    self.draft_transfer.message =
                        "Draft transfer outcome is unconfirmed. Reopen and check both drafts."
                            .into();
                }
            }
            return true;
        }
        let current = !self.stale
            && self.snapshot.as_ref().is_some_and(|s| {
                s.selection == selection
                    && s.active.as_ref().is_some_and(|o| {
                        o.project_id == target.project_id && o.task_id == target.task_id
                    })
            });
        if current {
            if let Some(OrdinaryCodeResult::CodePromptsRead(OrdinaryCodeData::Inline(shelf))) =
                result
                    .ok()
                    .filter(|r| r.error.is_none())
                    .and_then(|r| r.result)
            {
                if let Some(draft) = shelf.draft {
                    if let Ok(value) = serde_json::to_value(draft) {
                        if let Ok(expected) =
                            serde_json::from_value::<OrdinaryCodeDraftTransferParamsExpected>(value)
                        {
                            self.draft_transfer.reviewed = Some((target, selection, expected));
                            self.draft_transfer.message =
                                "Review the project draft and confirm its move to this empty chat."
                                    .into();
                            return true;
                        }
                    }
                }
            }
        }
        self.draft_transfer.message =
            "The project new-chat draft is empty or exceeds the review limit.".into();
        true
    }
    pub(super) fn draft_transfer_controls(
        &self,
        mut panel: Stateful<Div>,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let disabled = busy
            || self.draft_transfer.busy()
            || self.draft_transfer.unknown
            || self.stale
            || self.dirty();
        panel = panel
            .child(
                div()
                    .id("ordinary.draft.transfer.heading")
                    .role(Role::Heading)
                    .child("Move project new-chat draft"),
            )
            .child(
                Button::new("ordinary.draft.transfer.read")
                    .label("Review project draft for selected recipient")
                    .disabled(disabled || self.handoff.recipient.is_none())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.transfer_load();
                        cx.notify();
                    })),
            );
        if !self.draft_transfer.message.is_empty() {
            panel = panel.child(self.draft_transfer.message.clone());
        }
        if let Some((_, _, draft)) = &self.draft_transfer.reviewed {
            panel=panel.child(format!("Move this draft with {} files, {} images and {} annotations. The project draft is cleared after the move.",draft.files.len(),draft.images.as_ref().map_or(0,Vec::len),draft.annotations.as_ref().map_or(0,Vec::len)));
            for (i, part) in accessible_message_chunks(&draft.text)
                .into_iter()
                .enumerate()
            {
                panel = panel.child(
                    div()
                        .id(SharedString::from(format!(
                            "ordinary.draft.transfer.text.{i}"
                        )))
                        .role(Role::Group)
                        .aria_label(part.clone())
                        .child(part),
                );
            }
            panel = panel
                .child(
                    Button::new("ordinary.draft.transfer.confirm")
                        .label("Confirm move project draft")
                        .disabled(disabled)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.transfer_confirm();
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("ordinary.draft.transfer.cancel")
                        .label("Cancel draft move")
                        .disabled(disabled)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.draft_transfer.reviewed = None;
                            cx.notify();
                        })),
                );
        }
        panel
    }
}
