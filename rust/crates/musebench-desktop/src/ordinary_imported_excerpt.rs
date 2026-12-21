//! Explicit excerpt insertion into the already selected ordinary editor only.
use super::*;
use crate::ordinary_code_actor::ImportedMessage;

pub(super) struct ExcerptIntent {
    ticket: ImportedTicket,
    request: ImportedRead,
    message: ImportedMessage,
    title: String,
    source_revision: Revision,
    target: Target,
    selection: String,
    draft_revision: Revision,
    baseline: String,
    mode: String,
    serial: u64,
    epoch: u64,
    cancelled: bool,
}
impl ExcerptIntent {
    pub(super) fn cancel(&mut self) {
        self.cancelled = true;
    }
}
// Mirrors useCodeDraft.appendDraftText: preserve whitespace, join non-empty
// strings with two newlines, and count JavaScript UTF-16 units, not UTF-8 bytes.
fn append_excerpt(before: &str, excerpt: &str) -> Option<String> {
    if excerpt.is_empty() {
        return None;
    }
    let size = before
        .encode_utf16()
        .count()
        .checked_add(excerpt.encode_utf16().count())?
        .checked_add(if before.is_empty() { 0 } else { 2 })?;
    if size > 16000 {
        return None;
    }
    Some(if before.is_empty() {
        excerpt.to_owned()
    } else {
        format!("{before}\n\n{excerpt}")
    })
}

impl OrdinaryCodeView {
    pub(super) fn excerpt_available(&self) -> bool {
        !self.closing
            && !self.close_started
            && !self.stale
            && !self.actor_stopped
            && !self.syncing
            && self.pending.is_none()
            && self.pending_ack.is_none()
            && self.editable
            && self.draft_revision.is_some()
            && self.attachment_shelf().is_some()
            && self.available(OrdinaryCodeMethod::CodeDraftSave)
            && self.retained_draft.is_none()
            && self.recovery_insertion.is_none()
            && !self.recovery_confirmation_waiting
            && self.recovery_request.is_none()
            && self.retirement_ticket.is_none()
            && !self.retirement_unknown
            && !self.prompt_review_required
            && !self.prompt_refresh_blocked
            && self.prompt_refresh.is_none()
            && !self.metadata_uncertain
            && !self.creation_uncertain
            && !self.instructions_uncertain
            && !self.memories.uncertain
            && !self.speech.busy()
            && !self.personal.shown
            && !self.editor.active()
            && !self.sites_preview.active()
            && self.imported_history.ticket.is_none()
            && self.imported_history.excerpt.is_none()
            && self.active().is_some_and(|owner| {
                owner.task_id.is_none()
                    || self
                        .selected_task()
                        .is_some_and(|task| task.archived == Some(false))
            })
    }
    pub(super) fn add_imported_excerpt(
        &mut self,
        token: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.excerpt_available() {
            return;
        }
        let Some(page) = self.imported_history.page.as_ref() else {
            return;
        };
        let Some(message) = page
            .messages
            .iter()
            .find(|m| m.excerpt_cursor == token)
            .cloned()
        else {
            return;
        };
        if self.imported_history.grants.get(&page.id) != Some(&page.search_request_id) {
            return;
        }
        let (Some(target), Some(snapshot), Some(draft_revision)) =
            (self.active(), self.snapshot.as_ref(), self.draft_revision)
        else {
            return;
        };
        let selection = snapshot.selection.clone();
        let baseline = self.input.read(cx).value().to_string();
        if self.input.update(cx, |input, cx| {
            input.marked_text_range(window, cx).is_some()
        }) || self.find_input.update(cx, |input, cx| {
            input.marked_text_range(window, cx).is_some()
        }) || baseline != self.draft
        {
            self.imported_history.status = "Finish composing before adding an excerpt.".into();
            return;
        }
        let request = ImportedRead {
            search_request_id: page.search_request_id.clone(),
            id: page.id.clone(),
            cursor: Some(token),
        };
        let title = page.title.clone();
        let source_revision = page.revision;
        match self.actor.read_imported(request.clone()) {
            Ok(ticket) => {
                self.imported_history.excerpt = Some(ExcerptIntent {
                    ticket,
                    request,
                    message,
                    title,
                    source_revision,
                    target,
                    selection,
                    draft_revision,
                    baseline,
                    mode: self.draft_mode.clone(),
                    serial: self.find_serial,
                    epoch: self.event_epoch,
                    cancelled: false,
                });
                self.imported_history.status =
                    "Rechecking the viewed source before adding its excerpt…".into();
            }
            Err(_) => {
                self.imported_history.status =
                    "The viewed source could not be rechecked. Nothing was inserted.".into()
            }
        }
    }
    pub(super) fn poll_imported_excerpt(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(result) = self
            .imported_history
            .excerpt
            .as_ref()
            .and_then(|v| v.ticket.poll())
        else {
            return false;
        };
        let Some(intent) = self.imported_history.excerpt.take() else {
            return false;
        };
        if intent.cancelled {
            return true;
        }
        let valid = self.excerpt_available()
            && self.find_serial == intent.serial
            && self.event_epoch == intent.epoch
            && self.draft_revision == Some(intent.draft_revision)
            && self.draft_mode == intent.mode
            && self.snapshot.as_ref().is_some_and(|s| {
                s.selection == intent.selection
                    && s.active.as_ref().is_some_and(|a| {
                        a.project_id == intent.target.project_id
                            && a.task_id == intent.target.task_id
                    })
            })
            && self.imported_history.grants.get(&intent.request.id)
                == Some(&intent.request.search_request_id)
            && self.imported_history.page.as_ref().is_some_and(|p| {
                p.id == intent.request.id
                    && p.revision == intent.source_revision
                    && p.messages
                        .iter()
                        .any(|m| m.excerpt_cursor == intent.message.excerpt_cursor)
            });
        let actual = self.input.read(cx).value().to_string();
        let composing = self.input.update(cx, |input, cx| {
            input.marked_text_range(window, cx).is_some()
        });
        let query_composing = self.find_input.update(cx, |input, cx| {
            input.marked_text_range(window, cx).is_some()
        });
        if !valid
            || composing
            || query_composing
            || actual != intent.baseline
            || self.draft != intent.baseline
        {
            self.imported_history.status="The source, selected draft or composition changed. Nothing was inserted; review again.".into();
            return true;
        }
        let Ok(Some(page)) = result else {
            self.imported_history.status =
                "The original source could not confirm this excerpt. Nothing was inserted.".into();
            return true;
        };
        let same = page.id == intent.request.id
            && page.search_request_id == intent.request.search_request_id
            && page.revision == intent.source_revision
            && page.title == intent.title
            && page.messages.first().is_some_and(|m| {
                m.text == intent.message.text
                    && m.role == intent.message.role
                    && m.at == intent.message.at
                    && m.offset == intent.message.offset
                    && m.text_length == intent.message.text_length
                    && m.capture_truncated == intent.message.capture_truncated
            });
        let Some(excerpt) = page.excerpt.filter(|_| same) else {
            self.imported_history.status =
                "The viewed source no longer matches. Nothing was inserted.".into();
            return true;
        };
        let Some(after) = append_excerpt(&actual, &excerpt) else {
            self.imported_history.status =
                "This excerpt and draft exceed 16,000 characters. Nothing was inserted.".into();
            return true;
        };
        self.retirement_candidate = None;
        self.syncing = true;
        self.input
            .update(cx, |input, cx| input.replace_all(after.clone(), window, cx));
        self.syncing = false;
        let observed = self.input.read(cx).value().to_string();
        self.draft = observed.clone();
        if observed != after {
            self.retained_draft = Some((intent.target, actual));
            self.imported_history.status =
                "The editor changed the text. The original draft is retained for review.".into();
            return true;
        }
        self.input.update(cx, |input, cx| input.focus(window, cx));
        self.imported_history.status="Viewed excerpt added to the selected draft. Nothing was sent. Save explicitly; saved attachments are unchanged.".into();
        true
    }
}
#[cfg(test)]
mod tests {
    use super::append_excerpt;
    #[::core::prelude::v1::test]
    fn append_preserves_dirty_unicode_and_uses_original_utf16_limit() {
        let excerpt =
            "Imported conversation excerpt (Saved; date unavailable):\n漢字 e\u{301} 🧭\r\n";
        assert_eq!(
            append_excerpt("dirty 🧭\n", excerpt),
            Some(format!("dirty 🧭\n\n\n{excerpt}"))
        );
        assert_eq!(append_excerpt("", excerpt).as_deref(), Some(excerpt));
        assert_eq!(append_excerpt(" ", "x").as_deref(), Some(" \n\nx"));
        assert!(append_excerpt(&"🧭".repeat(7998), "xx").is_some());
        assert!(append_excerpt(&"🧭".repeat(7999), "x").is_none());
        assert!(append_excerpt("keep", "").is_none());
    }
}
