use super::*;
use gpui_kit::component::WindowExt;

impl OrdinaryStartupView {
    fn companion_target(
        &self,
        receipt: &MobileReceipt,
        kind: &str,
        text: Option<&str>,
    ) -> Result<Selection, &'static str> {
        let target = self.cli_target().ok_or("Select a saved Muse chat first.")?;
        let task = target.task_id.as_deref().ok_or("Select a saved Muse chat first.")?;
        if self.temporary_chat.open() || self.navigation.writing || self.closing || self.opening
            || !receipt.permits(kind, &target.project_id, task, text)
        {
            return Err("The selected desktop chat changed. Select the chat again.");
        }
        if !self.local_cli.owns_mobile_chat(&target) {
            return Err("Connect Muse to this chat on your desktop first.");
        }
        Ok(target)
    }

    pub(super) fn mobile_send(
        &mut self,
        receipt: MobileReceipt,
        text: String,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let target = self.companion_target(&receipt, "send", Some(&text))?;
        if text.contains('\0') || text.encode_utf16().take(16_001).count() > 16_000
            || text.trim_matches(|c: char| c == '\u{feff}' || c != '\u{85}' && c.is_whitespace()).is_empty()
        {
            return Err("Use a message up to 16,000 characters.");
        }
        if self.chat_selection_busy() || self.local_cli.preview_blocked()
            || self.navigation.reviewing_navigation() || self.navigation.reviewing_setup()
            || self.chat_library.is_open()
            || self.workspace_tools_open() || self.feedback.is_some() || self.plan.open() || self.project_preview.active() || self.session_browser_open() || self.gallery.open() || self.side_draft_pending(cx)
            || self.composer.blocks_mobile_send(w, cx) || self.local_cli.composing(w, cx)
            || self.prompt_queue.dirty(w, cx) || w.has_active_dialog(cx) || w.has_active_sheet(cx)
        {
            return Err("Finish the current request or review the chat on your desktop first.");
        }
        if self.local_cli.connected_muse() {
            self.mobile_send_msp(&target, receipt, text, cx)
        } else {
            self.mobile_send_exec(&target, receipt, text, w, cx)
        }
    }

    pub(in crate::ordinary_startup_view) fn mobile_stop(
        &mut self,
        receipt: MobileReceipt,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let target = self.companion_target(&receipt, "stop", None)?;
        if !receipt.authorized() {
            return Err("The paired device is no longer available.");
        }
        // The retained connection watcher can resume a Stop after an
        // in-progress journal write. The same chat may now own a different
        // run, so recheck the original activity at this actual stop boundary.
        if !receipt.snapshot_matches(&self.mobile_activity_stamp()) {
            return Err("Desktop activity changed. Refresh chats on the phone before trying again.");
        }
        if self.local_cli.connected_muse() {
            if self.local_cli.composing(w, cx) || self.composer.blocks_mobile_send(w, cx) {
                return Err("Save or discard your desktop edits before disconnecting Muse.");
            }
            self.mobile_stop_msp(&target, receipt, w, cx)
        } else if self.mobile_stop_goal(&target, &receipt)? || self.mobile_stop_queue(&target, &receipt)? {
            cx.notify();
            Ok(())
        } else {
            self.mobile_stop_exec(receipt, cx)
        }
    }
}
