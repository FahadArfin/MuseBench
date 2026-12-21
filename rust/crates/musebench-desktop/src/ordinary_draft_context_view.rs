use super::*;
use serde_json::json;
use sha2::{Digest, Sha256};

#[derive(Default)]
pub(super) struct DraftContextUi {
    pending: Option<(Target, String, Revision, u64, OrdinaryTicket)>,
    result: Option<(Target, String, Revision, u64, OrdinaryCodeContext)>,
    message: String,
}
impl DraftContextUi {
    pub(super) fn busy(&self) -> bool {
        self.pending.is_some()
    }
}
impl OrdinaryCodeView {
    fn draft_context_current(
        &self,
        owner: &Target,
        selection: &str,
        revision: Revision,
        epoch: u64,
    ) -> bool {
        !self.stale
            && !self.closing
            && !self.actor_stopped
            && !self.dirty()
            && !self.instructions_dirty()
            && !self.instructions_uncertain
            && !self.memories.dirty()
            && !self.memories.uncertain
            && self.event_epoch == epoch
            && self.snapshot.as_ref().is_some_and(|s| {
                s.selection == selection
                    && s.active.as_ref().is_some_and(|o| {
                        o.project_id == owner.project_id && o.task_id == owner.task_id
                    })
            })
            && self.reviewed_shelf.as_ref().is_some_and(|(o, s, shelf)| {
                o.project_id == owner.project_id
                    && o.task_id == owner.task_id
                    && s == selection
                    && shelf.draft_revision == revision
            })
    }
    fn inspect_saved_draft_context(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending.is_some()
            || self.draft_context.busy()
            || self.stale
            || self.dirty()
            || self.instructions_dirty()
            || self.instructions_uncertain
            || self.memories.dirty()
            || self.memories.uncertain
            || self.actor_stopped
            || self.closing
        {
            return;
        }
        if self
            .input
            .update(cx, |v, cx| v.marked_text_range(window, cx).is_some())
        {
            self.draft_context.message =
                "Finish composing before inspecting the saved draft.".into();
            return;
        }
        let Some((owner, selection, shelf)) = self.reviewed_shelf.as_ref() else {
            self.draft_context.message = "Load the selected saved draft first.".into();
            return;
        };
        if owner.task_id.is_none()
            || !self.draft_context_current(owner, selection, shelf.draft_revision, self.event_epoch)
        {
            return;
        }
        let Some(draft) = shelf.draft.as_ref() else {
            self.draft_context.message = "Save a draft before inspecting its context.".into();
            return;
        };
        let Ok(draft_value) = serde_json::to_value(draft) else {
            return;
        };
        if incomplete_projection(&draft_value) {
            self.draft_context.message =
                "The full saved draft or attachments could not be loaded.".into();
            return;
        }
        let (Some(text), Some(files)) = (
            draft_value["text"].as_str(),
            draft_value["files"].as_array(),
        ) else {
            return;
        };
        if text != self.saved || self.input.read(cx).value().as_ref() != self.saved.as_str() {
            return;
        }
        let annotations = draft_value
            .get("annotations")
            .filter(|v| v.is_array())
            .cloned()
            .unwrap_or_else(|| json!([]));
        let params = json!({"projectId":owner.project_id,"taskId":owner.task_id,"text":text,"files":files,"annotations":annotations});
        let Ok(params) = serde_json::from_value::<OrdinaryCodeContextInspectParams>(params) else {
            self.draft_context.message =
                "This saved draft exceeds the inspectable context limits.".into();
            return;
        };
        let (owner, selection, revision, epoch) = (
            owner.clone(),
            selection.clone(),
            shelf.draft_revision,
            self.event_epoch,
        );
        self.draft_context.result = None;
        match self
            .actor
            .submit(OrdinaryCodeOperation::CodeContextInspect(params))
        {
            Ok(ticket) => {
                self.draft_context.pending = Some((owner, selection, revision, epoch, ticket));
                self.draft_context.message =
                    "Inspecting the original saved draft and source files…".into();
            }
            Err(_) => {
                self.draft_context.message = "Saved draft context inspection is unavailable.".into()
            }
        }
    }
    pub(super) fn poll_draft_context(&mut self) -> bool {
        let Some((owner, selection, revision, epoch, ticket)) = self.draft_context.pending.take()
        else {
            return false;
        };
        let Some(response) = ticket.poll() else {
            self.draft_context.pending = Some((owner, selection, revision, epoch, ticket));
            return false;
        };
        if !self.draft_context_current(&owner, &selection, revision, epoch) {
            self.draft_context.message =
                "The selected draft changed; reload it before inspecting.".into();
            return true;
        }
        match response
            .ok()
            .filter(|r| r.error.is_none())
            .and_then(|r| r.result)
        {
            Some(OrdinaryCodeResult::CodeContextInspect(OrdinaryCodeData::Inline(context)))
                if matches!(&context.prompt, OrdinaryCodeData::Inline(_))
                    && matches!(&context.attachments, OrdinaryCodeData::Inline(_)) =>
            {
                self.draft_context.result = Some((owner, selection, revision, epoch, context));
                self.draft_context.message = "Original context inspected. Nothing was sent.".into();
            }
            _ => self.draft_context.message =
                "The saved context or a referenced source changed or could not be read completely."
                    .into(),
        }
        true
    }
    pub(super) fn draft_context_controls(
        &self,
        mut panel: Stateful<Div>,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let disabled = busy
            || self.draft_context.busy()
            || self.stale
            || self.dirty()
            || self.instructions_dirty()
            || self.instructions_uncertain
            || self.memories.dirty()
            || self.memories.uncertain
            || self.actor_stopped
            || !self.available(OrdinaryCodeMethod::CodeContextInspect);
        panel = panel
            .child(
                div()
                    .id("ordinary.draft.context.heading")
                    .role(Role::Heading)
                    .child("Saved draft context"),
            )
            .child(
                Button::new("ordinary.draft.context.inspect")
                    .label("Inspect saved draft context")
                    .disabled(disabled || self.active().and_then(|o| o.task_id).is_none())
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.inspect_saved_draft_context(window, cx);
                        cx.notify();
                    })),
            );
        if !self.draft_context.message.is_empty() {
            panel = panel.child(self.draft_context.message.clone());
        }
        let Some((owner, selection, revision, epoch, context)) = &self.draft_context.result else {
            return panel;
        };
        if !self.draft_context_current(owner, selection, *revision, *epoch) {
            return panel;
        }
        panel = panel.child(format!(
            "{} characters · approximately {} tokens · {} history messages included · {} omitted",
            context.characters,
            context.estimated_tokens,
            context.included_messages,
            context.omitted_messages
        ));
        if let OrdinaryCodeData::Inline(attachments) = &context.attachments {
            for (i, file) in attachments.iter().enumerate() {
                panel = panel.child(
                    div()
                        .id(SharedString::from(format!(
                            "ordinary.draft.context.file.{i}"
                        )))
                        .role(Role::Group)
                        .child(format!(
                            "Saved source: {} · SHA-256 {}",
                            file.path, file.hash
                        )),
                );
            }
        }
        panel=panel.child("This is the composed text. Saved image attachments remain separate; their annotation comments are included below.");
        if let OrdinaryCodeData::Inline(text) = &context.prompt {
            panel = panel.child(format!(
                "Composed text SHA-256: {:x}",
                Sha256::digest(text.as_bytes())
            ));
            for (i, part) in accessible_message_chunks(text).into_iter().enumerate() {
                panel = panel.child(
                    div()
                        .id(SharedString::from(format!(
                            "ordinary.draft.context.part.{i}"
                        )))
                        .role(Role::Group)
                        .aria_label(part.clone())
                        .child(part),
                );
            }
        }
        panel
    }
}
