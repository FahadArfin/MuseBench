use super::*;
use zeroize::Zeroizing;

mod share {
    include!("ordinary_startup_chat_share.rs");
}
pub(super) use share::Share;

#[derive(Clone)]
struct Target {
    owner: Selection,
    root: Option<String>,
    generation: String,
    profile: Arc<OrdinaryProfile>,
}

impl Target {
    fn current(&self, view: &OrdinaryStartupView) -> bool {
        view.section == Section::Code
            && !view.closing
            && !view.opening
            && !view.has_full_view()
            && view.document_viewer.is_none()
            && view.history_tools.visible
            && view.history_owner().as_ref() == Some(&self.owner)
            && view.saved.sidebar.active_project_root == self.root
            && view.saved.generation == self.generation
            && Arc::ptr_eq(&self.profile, &view.saved.profile)
            && !view.plan.open()
            && !view.gallery.open()
            && !view.session_browser_open()
            && !view.workspace_tools_open()
            && !view.context_review_open()
            && !view.organizing()
            && !view.temporary_chat.open()
            && view.feedback.is_none()
            && !view.project_preview.active()
    }
}

#[derive(Clone, Copy)]
enum Operation {
    Copy,
    WorkingDirectory,
    Link,
    Preview,
    CopyReviewed(u64, [u8; 32]),
}

enum Prepared {
    Copy(Transcript),
    Directory(String),
    Link(String),
    Preview(Share),
}

fn prepare(target: Target, operation: Operation) -> Option<Prepared> {
    let task = target.owner.task_id.as_deref()?;
    let project = &target.owner.project_id;
    let until = Instant::now() + Duration::from_secs(8);
    if matches!(operation, Operation::WorkingDirectory|Operation::Link) {
        let root =
            Transcript::working_directory(target.profile.clone(), project, task, until).ok()?;
        if target.root.as_ref()!=Some(&root){return None}
        if matches!(operation,Operation::Link){
            let link=format!("musebench://chat/{task}");
            return (crate::ordinary_startup_view::chat_library::linked_chat(&link)==Some(task)).then_some(Prepared::Link(link));
        }
        return Some(Prepared::Directory(root));
    }
    let body = Transcript::capture(
        target.profile.clone(),
        project,
        task,
        Source::ChatClipboard,
        until,
    )
    .ok()?;
    match operation {
        Operation::Preview => Some(Prepared::Preview(Share::new(target, &body)?)),
        Operation::CopyReviewed(_, expected) if body.clipboard_revision().ok()? != expected => None,
        _ => Some(Prepared::Copy(body)),
    }
}

impl OrdinaryStartupView {
    #[cfg(feature = "standalone")]
    pub(in crate::ordinary_startup_view) fn palette_review_chat_share(
        &mut self, w: &mut Window, cx: &mut Context<Self>,
    ) {
        if self.section != Section::Code || !self.palette_available(cx)
            || self.history_tools.exporting || self.response_actions.pending() || !w.is_visible() || !w.is_window_active()
        { return; }
        let Some(owner) = self.history_owner() else { return; };
        if !self.show_chat_find(true, w, cx) { return; }
        let target = Target {
            owner,
            root: self.saved.sidebar.active_project_root.clone(),
            generation: self.saved.generation.clone(),
            profile: self.saved.profile.clone(),
        };
        self.prepare_chat_copy(target, Operation::Preview, w, cx);
    }

    pub(super) fn clipboard_controls(&self, busy: bool, cx: &mut Context<Self>) -> Div {
        let target = self.history_owner().map(|owner| Target {
            owner,
            root: self.saved.sidebar.active_project_root.clone(),
            generation: self.saved.generation.clone(),
            profile: self.saved.profile.clone(),
        });
        let mut buttons = div().flex().flex_wrap().gap_2();
        for (id, label, description, operation) in [
            (
                "ordinary.saved.history-copy-markdown",
                "Copy unfiltered Markdown",
                "Copy original Markdown without filtering. Use Share chat for a filtered preview.",
                Operation::Copy,
            ),
            (
                "ordinary.saved.history-share",
                "Share chat…",
                "Preview saved chat Markdown before copying or saving",
                Operation::Preview,
            ),
            (
                "ordinary.saved.history-copy-link",
                "Copy chat link",
                "Copy a local link for Chat Library",
                Operation::Link,
            ),
            (
                "ordinary.saved.history-copy-directory",
                "Copy working directory",
                "Copy the selected chat’s project folder path",
                Operation::WorkingDirectory,
            ),
        ] {
            let target = target.clone();
            let missing = matches!(operation, Operation::WorkingDirectory|Operation::Link)
                && target.as_ref().is_none_or(|t| t.root.is_none());
            buttons = buttons.child(
                Button::new(id)
                    .label(label)
                    .accessibility_label(description)
                    .on_activate(
                        busy || missing
                            || self.history_tools.exporting
                            || self.closing
                            || target.is_none()
                            || self.response_actions.pending(),
                        cx.listener(move |v, _, w, cx| {
                            if let Some(target) = &target {
                                v.prepare_chat_copy(target.clone(), operation, w, cx);
                            }
                        }),
                    ),
            );
        }
        buttons
    }

    fn prepare_chat_copy(
        &mut self,
        target: Target,
        operation: Operation,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !target.current(self)
            || self.busy()
            || self.history_tools.exporting
            || self.response_actions.pending()
            || !w.is_window_active()
            || !w.is_visible()
            || shortcuts::native_composition()
            || !self.copy_operation_current(operation)
        {
            return;
        }
        self.history_tools.exporting = true;
        self.status = match operation {
            Operation::Link => "Checking this chat’s local link…",
            Operation::WorkingDirectory => "Checking this chat’s working directory…",
            Operation::Preview => "Preparing a private Markdown preview…",
            _ => "Preparing saved messages for the clipboard…",
        }
        .into();
        let requested = target.clone();
        let job = cx
            .background_executor()
            .spawn(async move { prepare(requested, operation) });
        cx.spawn_in(w, async move |this, cx| {
            let result = job.await;
            let _ = this.update_in(cx, |v, w, cx| {
                if !v.history_tools.exporting { return; }
                v.history_tools.exporting = false;
                cx.notify();
                if !target.current(v) || !v.copy_operation_current(operation)
                    || !w.is_window_active() || !w.is_visible() {
                    v.status = "The active window or chat changed. Nothing was copied.".into();
                    return;
                }
                let body = match result {
                    Some(Prepared::Link(link)) => {
                        cx.write_to_clipboard(ClipboardItem::new_string(link));
                        v.status = "Chat link copied. Paste it in Chat Library to find this chat.".into();
                        return;
                    }
                    Some(Prepared::Directory(root)) => {
                        cx.write_to_clipboard(ClipboardItem::new_string(root));
                        v.status = "Working directory copied.".into();
                        return;
                    }
                    Some(Prepared::Preview(review)) => {
                        v.app_control.suspend_document_frame();
                        v.history_tools.pending_scan = None;
                        v.history_tools.share = Some(review);
                        v.keyboard.history.focus(w, cx);
                        v.status = "Review the Markdown before copying or saving it.".into();
                        return;
                    }
                    Some(Prepared::Copy(body)) => body,
                    None => {
                        v.status = match operation {
                            Operation::Link => "Could not verify a local link for this chat.",
                            Operation::WorkingDirectory => "This working directory could not be verified. Nothing was copied.",
                            Operation::CopyReviewed(..) => "The reviewed transcript could not be verified. Reopen Share chat before copying.",
                            Operation::Preview => "The transcript or filtered preview could not be verified within 16 MiB. Check the saved chat.",
                            _ => "Could not prepare this saved chat. Check the selection or export retained history for longer chats.",
                        }.into();
                        return;
                    }
                };
                let Ok(markdown) = body.clipboard_markdown() else {
                    v.status = "The chat changed while preparing Markdown. Nothing was copied.".into();
                    return;
                };
                // The fresh revision above authenticates the underlying transcript.
                // A reviewed action copies only the exact projection shown on screen.
                if matches!(operation, Operation::CopyReviewed(..)) {
                    let Some(review) = v.history_tools.share.as_ref() else { return };
                    if review.masked() {
                        cx.write_to_clipboard(ClipboardItem::new_string(review.displayed().to_owned()));
                        v.status = "Filtered Markdown copied. Review for any remaining private details.".into();
                        return;
                    }
                }
                cx.write_to_clipboard(ClipboardItem::new_string(markdown.to_owned()));
                v.status = if body.truncated == 0 {
                    "Saved chat copied as Markdown.".into()
                } else {
                    format!("Saved chat copied as Markdown. Shortened captures marked in the text · {}", body.truncated)
                };
            });
        }).detach();
        cx.notify();
    }
}
