use super::*;
use gpui_kit::component::WindowExt;

/// A task switch or cold startup establishes a baseline from the first current tail.
/// Search hits and older pages never count as newly received replies.
#[derive(Default)]
pub(super) struct AutoPreview {
    selected: Option<Selection>,
    initialized: bool,
    last: Option<String>,
    pending: Option<(String, Option<String>)>,
}

impl AutoPreview {
    #[cfg(all(test, feature = "standalone", debug_assertions))]
    pub(super) fn baseline_for(&self, selection: &Option<Selection>) -> bool {
        self.initialized && &self.selected == selection
    }
    pub(super) fn select(&mut self, selection: &Option<Selection>) {
        if &self.selected != selection {
            *self = Self {
                selected: selection.clone(),
                ..Self::default()
            };
        }
    }

    fn take_ready(&mut self) -> Option<(String, String)> {
        if self.pending.as_ref().is_none_or(|(_, revision)| revision.is_none()) {
            return None;
        }
        let (message, revision) = self.pending.take()?;
        Some((message, revision?))
    }

    pub(super) fn observe(&mut self, reply: Option<&Message>) {
        let id = reply.map(|message| message.id.as_str());
        if self.initialized && (self.last.as_deref() != id || self.pending.is_some()) {
            self.pending = reply.map(|message| {
                // A live answer can acquire its final link and revision under the same ID.
                let ready = message.auto_preview_ready
                    && message.contains_preview(&message.id, message.response_revision(), 0);
                (
                    message.id.clone(),
                    ready.then(|| message.response_revision().to_owned()),
                )
            });
        }
        self.last = id.map(str::to_owned);
        self.initialized = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn answer(id: &str, revision: &str, ready: bool, index: usize) -> Message {
        serde_json::from_value(serde_json::json!({
            "id":id, "role":"assistant", "text":"[Report](report.md)", "revision":revision,
            "textLength":19, "offset":0, "autoPreviewReady":ready, "previewLinks":[{"index":index,"title":"Report"}]
        })).unwrap()
    }
    #[::core::prelude::v1::test]
    fn auto_preview_baselines_each_chat_and_waits_for_the_new_answer_under_its_original_id() {
        let chat = |id: &str| {
            Some(Selection {
                project_id: "project".into(),
                task_id: Some(id.into()),
            })
        };
        let mut state = AutoPreview::default();
        state.select(&chat("one"));
        state.observe(Some(&answer("old", "old revision", true, 0)));
        assert!(state.pending.is_none());
        state.observe(Some(&answer("new", "working", false, 0)));
        assert_eq!(state.pending, Some(("new".into(), None)));
        assert!(state.take_ready().is_none());
        assert_eq!(state.pending, Some(("new".into(), None)));
        state.observe(Some(&answer("new", "updated", true, 0)));
        assert_eq!(
            state.take_ready(),
            Some(("new".into(), "updated".into()))
        );
        assert!(state.take_ready().is_none());
        state.observe(Some(&answer("new", "updated", true, 0)));
        assert!(state.pending.is_none());
        state.observe(Some(&answer("later", "first link unavailable", true, 1)));
        assert_eq!(state.pending, Some(("later".into(), None)));
        state.select(&chat("two"));
        state.observe(Some(&answer("previous", "ref", true, 0)));
        assert!(state.pending.is_none());
    }
}

impl OrdinaryStartupView {
    pub(super) fn message_document_busy(&self) -> bool {
        self.closing || self.busy_with_cli(self.local_cli.preview_blocked())
    }

    pub(super) fn try_auto_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.plan.open() || self.project_preview.active() || self.feedback.is_some() || self.workspace_tools_open() || self.gallery.open() || self.session_browser_open() {return;}
        self.auto_preview.select(&self.selected);
        if self.auto_preview.pending.is_none() {
            return;
        }
        if self.section != Section::Code
            || self.has_full_view()
            || self.document_viewer.is_some()
            || !self
                .appearance
                .review
                .as_ref()
                .is_some_and(|r| r.value.auto_preview_files)
            || self.selected != self.saved.sidebar.active
            || self.closing
            || self.opening
            || self.after.is_some()
            || self.at_search_hit
            || self.chat_library.is_open()
            || self.navigation.reviewing_navigation()
            || self.side_draft_pending(cx)
            || window.has_active_dialog(cx)
            || window.has_active_sheet(cx)
        {
            self.auto_preview.pending = None;
            return;
        }
        // A response can be persisted before the held turn settles and its consumed
        // composer has reloaded. Wait for both owners before deciding once.
        if self.message_document_busy() || !self.composer.preview_ready(&self.selected) {
            return;
        }
        let Some((message, revision)) = self.auto_preview.take_ready() else {
            return;
        };
        if self.composer.blocks_auto_preview(window, cx) || self.prompt_queue.dirty(window, cx) {
            return;
        }
        if let Some(selected) = self.selected.clone() {
            self.show_message_document(selected, message, revision, 0, window, cx);
        }
    }
}
