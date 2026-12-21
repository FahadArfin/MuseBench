//! Explicit native attachment action. The platform reader snapshots and
//! validates supported clipboard raster formats for this foreground window.
use super::*;
use windows::Win32::{
    System::DataExchange::GetClipboardSequenceNumber,
    UI::WindowsAndMessaging::GetForegroundWindow,
};

fn foreground(hwnd: isize) -> bool {
    unsafe { GetForegroundWindow().0 as isize == hwnd }
}
impl OrdinaryStartupView {
    pub(super) fn paste_saved_png(
        &mut self,
        revision: &Rc<()>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.composer_available() || !self.media_ready(w, cx)
            || self.temporary_chat.open() || self.composer_review_open()
            || !w.is_visible() || !w.is_window_active()
        {
            return;
        }
        let media = &self.composer.media;
        if !Rc::ptr_eq(revision, &media.revision) || !media.open || media.preview.is_some()
            || media.remove.is_some() || media.images.as_ref().is_none_or(|rows| rows.len() >= CODE_DRAFT_IMAGE_LIMIT)
        {
            return;
        }
        let hwnd = match w.window_handle().map(|handle| handle.as_raw()) {
            Ok(RawWindowHandle::Win32(handle)) => handle.hwnd.get(),
            _ => return,
        };
        if !foreground(hwnd) { return; }
        let sequence = unsafe { GetClipboardSequenceNumber() };
        let Some(mut owner) = self.composer.owner.take() else { return };
        let profile = self.saved.profile.clone();
        let source = profile.clone();
        let selected = self.selected.clone();
        let token = revision.clone();
        self.composer.state = State::Saving;
        self.composer.status = "Checking the copied image…".into();
        let job = cx.background_executor().spawn(async move {
            let deadline = Instant::now() + Duration::from_secs(20);
            let result = (|| {
                source.revalidate().map_err(|_| ColdComposerError::Stale)?;
                let bytes = musebench_platform::windows_services::read_clipboard_image_png(hwnd, sequence).ok_or(ColdComposerError::Unsupported)?;
                owner.attach_pasted_png(bytes, || foreground(hwnd) && Instant::now() < deadline, deadline)
            })();
            (owner, result)
        });
        cx.spawn_in(w, async move |this, cx| {
            let (owner, result) = job.await;
            let _ = this.update(cx, |view, cx| {
                if !image_picker_completion_current(
                    &selected, &view.selected, &view.saved.sidebar.active, &view.composer.bound,
                    Arc::ptr_eq(&profile, &view.saved.profile),
                    Rc::ptr_eq(&token, &view.composer.media.revision),
                    view.composer.state == State::Saving,
                ) {
                    if image_picker_operation_owned(
                        &selected, &view.composer.bound,
                        Arc::ptr_eq(&profile, &view.saved.profile),
                        Rc::ptr_eq(&token, &view.composer.media.revision),
                        view.composer.state == State::Saving,
                    ) {
                        // The write may have completed for the original chat.
                        // Retain its owner only to reopen and verify the draft.
                        view.composer.owner = Some(owner);
                        view.composer.media.preview = None;
                        view.composer.state = State::Stale;
                        view.status = "Image paste ended after the chat changed. Reopen the original chat and check its saved attachments.".into();
                        cx.notify();
                    }
                    return;
                }
                let unsupported = matches!(result, Err(ColdComposerError::Unsupported));
                view.media_result(owner, result, "Pasted image attached to the saved draft.", cx);
                if unsupported {
                    view.composer.status = "Couldn’t attach the clipboard image. Copy a distinct supported raster image up to 8 MiB or choose an image file.".into();
                }
            });
        }).detach();
        cx.notify();
    }
}
