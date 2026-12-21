use super::*;

impl OrdinaryCodeView {
    pub(super) fn local_journal_selected(&self) -> bool {
        self.active().is_some_and(|owner| {
            self.tasks.iter().any(|task| {
                owner.task_id.as_ref() == Some(&task.id)
                    && owner.project_id == task.project_id
                    && task.archived != Some(true)
                    && matches!(task.mode.as_deref(), Some("demo" | "manual"))
            })
        })
    }

    pub(super) fn journal_draft_ready(&self) -> bool {
        if !self.local_journal_selected()
            || self.closing
            || self.actor_stopped
            || self.dirty()
            || self.stale
            || self.pending.is_some()
            || self.speech.busy()
            || !self.editable
            || !self.available(OrdinaryCodeMethod::CodeMessageSend)
        {
            return false;
        }
        let Some((_, _, shelf)) = self.attachment_shelf() else {
            return false;
        };
        let Some(draft) = &shelf.draft else {
            return false;
        };
        draft.mode == "chat"
            && matches!(&draft.text, OrdinaryCodeData::Inline(text) if text == &self.saved && !text.trim().is_empty())
            && matches!(&draft.files, OrdinaryCodeData::Inline(files) if files.is_empty())
            && matches!(&draft.images, OrdinaryCodeData::Inline(images) if images.is_empty())
            && draft.annotations.as_ref().is_none_or(
                |rows| matches!(rows, OrdinaryCodeData::Inline(items) if items.is_empty()),
            )
    }

    pub(super) fn send_journal_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.journal_draft_ready()
            || self.input.update(cx, |input, cx| {
                input.marked_text_range(window, cx).is_some()
            })
            || self.input.read(cx).value().as_ref() != self.saved
        {
            return;
        }
        let Some((target, selection, _)) = self.attachment_shelf() else {
            return;
        };
        let refresh = PromptRefresh {
            target: target.clone(),
            selection: selection.clone(),
            baseline: self.saved.clone(),
        };
        let op = OrdinaryCodeOperation::CodeMessageSend(OrdinaryCodeMessageSendParams {
            target: OrdinaryCodeMessageSendParamsTarget {
                project_id: target.project_id.clone(),
                task_id: target.task_id.clone(),
            },
            expected: OrdinaryCodeMessageSendParamsExpected {
                selection: selection.clone(),
            },
            text: self.saved.clone(),
            mode: Some(OrdinaryCodeMessageSendParamsMode::V0),
            files: Some(vec![]),
            images: Some(vec![]),
            annotations: Some(vec![]),
        });
        self.send(Pending::JournalSend(refresh), op);
    }

    pub(super) fn finish_journal_send(
        &mut self,
        refresh: PromptRefresh,
        result: Option<&OrdinaryCodeResult>,
    ) {
        self.stale = true;
        self.reviewed_shelf = None;
        if matches!(result, Some(OrdinaryCodeResult::CodeMessageSend(receipt)) if matches!(receipt.outcome, OrdinaryCodeOutcome::Applied))
        {
            self.prompt_refresh = Some(refresh);
            self.recovery_insertion = None;
            self.history.clear();
            self.status = "Message added to the local journal.".into();
        } else {
            self.status =
                "Journal entry unconfirmed. Review the chat history before adding it again.".into();
        }
    }
}
