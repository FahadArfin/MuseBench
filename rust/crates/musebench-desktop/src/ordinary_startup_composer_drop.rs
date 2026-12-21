use super::*;
use musebench_platform::windows_services::{ClipboardMediaKind, NativeDroppedFile, clipboard_media_kind};
use std::path::PathBuf;

// A window property is removed by Windows when its owning window is destroyed.
// The unique name binds a background operation to this particular window
// lifetime, even if Windows subsequently reuses the numeric HWND.
struct DropWindowProof {
    hwnd: isize,
    name: Vec<u16>,
}
#[link(name = "user32")]
unsafe extern "system" {
    fn SetPropW(hwnd: isize, name: *const u16, data: *mut std::ffi::c_void) -> i32;
    fn GetPropW(hwnd: isize, name: *const u16) -> *mut std::ffi::c_void;
    fn RemovePropW(hwnd: isize, name: *const u16) -> *mut std::ffi::c_void;
}
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetCurrentThreadId() -> u32;
}
impl DropWindowProof {
    fn acquire(hwnd: isize) -> Option<Self> {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let window = windows::Win32::Foundation::HWND(hwnd as *mut _);
        if window.is_invalid() || unsafe {
            windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(window, None)
                != GetCurrentThreadId()
        } { return None; }
        let id = NEXT.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1)).ok()?;
        let name: Vec<u16> = format!("MuseBench.Drop.{}.{}", std::process::id(), id)
            .encode_utf16().chain(Some(0)).collect();
        // The value is an opaque sentinel, never a pointer to allocated data.
        if unsafe { SetPropW(hwnd, name.as_ptr(), 1usize as *mut _) } == 0 { return None; }
        Some(Self { hwnd, name })
    }
    fn alive(&self) -> bool {
        unsafe { GetPropW(self.hwnd, self.name.as_ptr()) as usize == 1 }
    }
    fn foreground(&self) -> bool {
        self.alive() && unsafe {
            windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow().0 as isize == self.hwnd
        }
    }
}
impl Drop for DropWindowProof {
    fn drop(&mut self) {
        // Remove only our unique property. A destroyed window has already lost it.
        unsafe {
            if GetPropW(self.hwnd, self.name.as_ptr()) as usize == 1 {
                RemovePropW(self.hwnd, self.name.as_ptr());
            }
        }
    }
}

enum ImageSelection {
    Drop(Vec<PathBuf>),
    Clipboard { hwnd: isize, sequence: u32 },
    RasterClipboard { hwnd: isize, sequence: u32 },
}

enum ReviewedImages {
    Files { files: Vec<NativeDroppedFile>, names: Vec<String>, copied: bool },
    Raster { bytes: Vec<u8>, thumbnail: Arc<RenderImage> },
}

pub(super) struct DropReview {
    token: Rc<()>,
    selected: Option<Selection>,
    revision: Rc<()>,
    images: ReviewedImages,
}

impl OrdinaryStartupView {
    fn draft_drop_ready(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        self.composer_available()
            && self.media_ready(w, cx)
            && !self.composer_review_open()
            && !self.composer.files.reviewing_paste()
            && !self.temporary_chat.open()
            && !self.composer.voice.has_input(w, cx)
            && !self.composer.media.editing()
            && self.composer.media.preview.is_none()
            && self.composer.media.remove.is_none()
            && w.is_visible()
    }

    pub(in crate::ordinary_startup_view) fn dropped_images_target(
        &self, editor: Div, offered: bool, cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let binding = self.composer.media.revision.clone();
        let selection = self.selected.clone();
        let profile = self.saved.profile.clone();
        let remaining = self.composer.media.images.as_ref().map_or(0, |rows|
            CODE_DRAFT_IMAGE_LIMIT.saturating_sub(rows.len()));
        let mut area = div().id("ordinary.saved.image.drop").flex().flex_col().gap_1().child(editor);
        if offered && remaining > 0 {
            area = area.aria_label(format!("Drop or paste up to {remaining} distinct PNG, JPEG or WebP images here to review."))
                .drag_over::<ExternalPaths>(|style, _, _, cx| style.bg(cx.theme().accent));
        }
        if let Some(message) = &self.composer.media.drop_notice {
            area = area.child(div().id("ordinary.saved.image.drop.rejected").role(Role::Status)
                .aria_label(message.clone()).child(message.clone()));
        }
        area
            .on_drop(cx.listener(move |view, paths: &ExternalPaths, w, cx| {
                if view.section != Section::Code || selection.is_none() || view.selected != selection
                    || view.composer.bound != selection || view.saved.sidebar.active != selection
                    || !Arc::ptr_eq(&profile, &view.saved.profile) || view.closing || view.opening {
                    return;
                }
                if !Rc::ptr_eq(&binding, &view.composer.media.revision) {
                    view.reject_image_drop("The draft attachments changed. Drop the files again.", cx);
                    return;
                }
                if let Some(message) = view.draft_drop_rejection(offered, w, cx) {
                    view.reject_image_drop(message, cx);
                    return;
                }
                view.prepare_selected_images(ImageSelection::Drop(paths.0.iter().cloned().collect()), w, cx);
            }))
    }

    fn reject_image_drop(&mut self, reason: &str, cx: &mut Context<Self>) {
        self.composer.media.drop_notice = Some(format!("No images attached. {reason}"));
        cx.notify();
    }

    fn draft_drop_rejection(&mut self, offered: bool, w: &mut Window, cx: &mut Context<Self>)
        -> Option<&'static str>
    {
        let Some(images) = &self.composer.media.images else {
            return Some("Reopen the saved draft to check its attachments.");
        };
        if images.len() >= CODE_DRAFT_IMAGE_LIMIT {
            return Some("The draft already has four images. Remove an image before adding more.");
        }
        if self.composer.needs_review(w,cx) {
            return Some("Finish composing and save or discard draft changes before adding images.");
        }
        if !offered || !self.draft_drop_ready(w,cx) {
            return Some("Finish the current chat action or attachment review, then select the images again.");
        }
        None
    }

    pub(super) fn paste_copied_image_files(
        &mut self, revision: &Rc<()>, w: &mut Window, cx: &mut Context<Self>,
    ) {
        if !self.draft_drop_ready(w, cx) || !w.is_window_active()
            || !self.composer.media.open || !Rc::ptr_eq(revision, &self.composer.media.revision)
        { return; }
        let hwnd = match w.window_handle().map(|handle| handle.as_raw()) {
            Ok(RawWindowHandle::Win32(handle)) => handle.hwnd.get(),
            _ => return,
        };
        let sequence = unsafe { windows::Win32::System::DataExchange::GetClipboardSequenceNumber() };
        if sequence == 0 || unsafe {
            windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow().0 as isize != hwnd
        } { return; }
        self.prepare_selected_images(ImageSelection::Clipboard { hwnd, sequence }, w, cx);
    }

    pub(in crate::ordinary_startup_view) fn keyboard_paste(
        &mut self, w: &mut Window, cx: &mut Context<Self>,
    ) -> bool {
        if self.section != Section::Code || self.closing || self.opening || !w.is_visible()
            || !w.is_window_active() || self.selected.is_none() || self.composer.bound != self.selected
            || self.saved.sidebar.active != self.selected {
            return false;
        }
        if self.preserve_pending_paste(cx) { return true; }
        let hwnd = match w.window_handle().map(|handle| handle.as_raw()) {
            Ok(RawWindowHandle::Win32(handle)) => handle.hwnd.get(),
            _ => return false,
        };
        let sequence = unsafe { windows::Win32::System::DataExchange::GetClipboardSequenceNumber() };
        let selection = match clipboard_media_kind(hwnd, sequence) {
            Some(ClipboardMediaKind::Other) => return self.review_keyboard_clipboard_text(hwnd,sequence,w,cx),
            Some(ClipboardMediaKind::FileList) => ImageSelection::Clipboard { hwnd, sequence },
            Some(ClipboardMediaKind::Raster) => ImageSelection::RasterClipboard { hwnd, sequence },
            None => {
                self.reject_image_drop("The clipboard changed or is unavailable. Copy the content again.", cx);
                return true;
            }
        };
        // A recognized media gesture is consumed even if its selected draft
        // is dirty, full, or the advertised payload later fails validation.
        // Do not insert the clipboard's alternate text or bitmap instead.
        if let Some(reason) = self.draft_drop_rejection(true, w, cx) {
            self.reject_image_drop(reason, cx);
            return true;
        }
        self.prepare_selected_images(selection, w, cx);
        true
    }

    fn prepare_selected_images(&mut self, input: ImageSelection, w: &mut Window, cx: &mut Context<Self>) {
        if !self.draft_drop_ready(w, cx) { return; }
        self.composer.media.drop_notice = None;
        let media = &self.composer.media;
        let Some(images) = &media.images else { return; };
        let remaining = CODE_DRAFT_IMAGE_LIMIT.saturating_sub(images.len());
        if matches!(&input, ImageSelection::Drop(paths) if paths.is_empty()) {
            self.reject_image_drop("No image files were delivered. Drop local PNG, JPEG or WebP files.", cx);
            return;
        }
        if remaining == 0 || matches!(&input, ImageSelection::Drop(paths) if !(1..=remaining).contains(&paths.len())) {
            self.composer.status = format!("No images attached. The draft has space for {remaining} more images.");
            cx.notify();
            return;
        }
        let profile = self.saved.profile.clone();
        let source = profile.clone();
        let selected = self.selected.clone();
        let revision = media.revision.clone();
        self.composer.state = State::ReadingFiles;
        let copied = matches!(&input, ImageSelection::Clipboard { .. });
        let raster = matches!(&input, ImageSelection::RasterClipboard { .. });
        self.composer.status = if raster { "Checking copied clipboard image…" }
            else if copied { "Checking copied image files…" } else { "Checking dropped image files…" }.into();
        let job = cx.background_executor().spawn(async move {
            source.revalidate().map_err(|_| ColdComposerError::Stale)?;
            let (paths, clipboard) = match input {
                ImageSelection::Drop(paths) => (paths, None),
                ImageSelection::Clipboard { hwnd, sequence } => {
                    let paths = musebench_platform::windows_services::read_clipboard_image_files(hwnd, sequence)
                        .ok_or(ColdComposerError::Unsupported)?;
                    (paths, Some((hwnd, sequence)))
                }
                ImageSelection::RasterClipboard { hwnd, sequence } => {
                    let bytes = musebench_platform::windows_services::read_clipboard_image_png(hwnd, sequence)
                        .ok_or(ColdComposerError::Unsupported)?;
                    let mut preview = musebench_platform::image_media::decode_raster(&bytes,"image/png")
                        .ok_or(ColdComposerError::Unsupported)?.thumbnail(480,280).into_rgba8();
                    for pixel in preview.pixels_mut() { pixel.0.swap(0,2); }
                    let thumbnail = Arc::new(RenderImage::new(vec![image::Frame::new(preview)]));
                    return Ok(ReviewedImages::Raster { bytes, thumbnail });
                }
            };
            if !(1..=remaining).contains(&paths.len()) { return Err(ColdComposerError::Unsupported); }
            let current = || clipboard.is_none_or(|(hwnd, sequence)| unsafe {
                windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow().0 as isize == hwnd
                    && windows::Win32::System::DataExchange::GetClipboardSequenceNumber() == sequence
            });
            let mut files = Vec::with_capacity(paths.len());
            let mut names = Vec::with_capacity(paths.len());
            for path in paths {
                if !current() { return Err(ColdComposerError::Stale); }
                let dropped = NativeDroppedFile::open(&path, FilePurpose::CodeDraftImages)
                    .map_err(|_| ColdComposerError::Unsupported)?;
                let file = dropped.file().map_err(|_| ColdComposerError::Unsupported)?;
                let name = crate::native_file_name::import_file_name(&file, "codeImage")
                    .map_err(|_| ColdComposerError::Unsupported)?;
                names.push(name);
                files.push(dropped);
            }
            if !current() { return Err(ColdComposerError::Stale); }
            Ok::<_, ColdComposerError>(ReviewedImages::Files { files, names, copied })
        });
        cx.spawn_in(w, async move |this, cx| {
            let result = job.await;
            let _ = this.update_in(cx, |view, w, cx| {
                if view.composer.state != State::ReadingFiles || view.composer.bound != selected
                    || !Arc::ptr_eq(&profile, &view.saved.profile)
                    || !Rc::ptr_eq(&revision, &view.composer.media.revision)
                { return; }
                view.composer.state = State::Ready;
                if !view.draft_drop_ready(w, cx) {
                    view.composer.status = "The draft changed. Select the images again after reopening or saving the draft.".into();
                } else {
                    match result {
                        Ok(images) => {
                            view.composer.media.drop_review = Some(DropReview { token: Rc::new(()), selected, revision, images });
                            view.composer.status.clear();
                        }
                        Err(_) => view.composer.status = if raster {
                            "No image attached. Copy a supported PNG, JPEG, WebP or Windows bitmap image that fits the 8 MiB saved-image limit."
                        } else if copied {
                            "No images attached. Copy distinct local PNG, JPEG or WebP files in File Explorer, up to 8 MiB each, within the remaining image limit."
                        } else {
                            "No images attached. Drop distinct local PNG, JPEG or WebP files up to 8 MiB each."
                        }.into(),
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    pub(in crate::ordinary_startup_view) fn dropped_images_review(
        &self, panel: Div, disabled: bool, cx: &mut Context<Self>,
    ) -> Div {
        let Some(review) = &self.composer.media.drop_review else { return panel; };
        let confirm = review.token.clone();
        let cancel = confirm.clone();
        let heading = match &review.images {
            ReviewedImages::Files { copied: true, .. } => "Review copied image files",
            ReviewedImages::Files { copied: false, .. } => "Review dropped images",
            ReviewedImages::Raster { .. } => "Review pasted clipboard image",
        };
        let mut area = div().flex().flex_col().gap_2()
            .child(div().id("ordinary.saved.image.drop.heading").role(Role::Heading).child(heading));
        match &review.images {
            ReviewedImages::Files { names, .. } => {
                area = area.child("Attach these files to this saved draft. All files must pass validation together.");
                for name in names { area = area.child(name.clone()); }
            }
            ReviewedImages::Raster { bytes, thumbnail } => {
                area = area.child(format!("Pasted screenshot.png · {} bytes. Attach this image to the saved draft.", bytes.len()))
                    .child(div().id("ordinary.saved.image.paste-preview").role(Role::Image)
                        .aria_label("Clipboard image preview").w_full().h(px(280.)).child(img(thumbnail.clone()).size_full().object_fit(ObjectFit::Contain)));
            }
        }
        panel.child(area
            .child(Button::new("ordinary.saved.image.drop.confirm").label("Attach reviewed images")
                .on_activate(disabled, cx.listener(move|this,_,w,cx| this.confirm_dropped_images(&confirm,w,cx))))
            .child(Button::new("ordinary.saved.image.drop.cancel").label("Cancel")
                .on_activate(false, cx.listener(move|this,_,_,cx| {
                    if this.composer.media.drop_review.as_ref().is_none_or(|review| !Rc::ptr_eq(&review.token,&cancel)) {
                        return;
                    }
                    this.composer.media.clear_drop();
                    this.composer.status = "Image attachment cancelled.".into();
                    cx.notify();
                }))))
    }

    fn confirm_dropped_images(&mut self, token: &Rc<()>, w: &mut Window, cx: &mut Context<Self>) {
        if self.composer.media.drop_review.as_ref().is_none_or(|review| !Rc::ptr_eq(&review.token,token)) {
            return;
        }
        let Some(review) = self.composer.media.drop_review.take() else { return; };
        if !self.draft_drop_ready(w, cx) || !w.is_window_active() || self.selected != review.selected
            || !Rc::ptr_eq(&review.revision, &self.composer.media.revision)
        {
            self.composer.status = "The selected draft changed. Select the files again after saving or reopening it.".into();
            cx.notify();
            return;
        }

        let hwnd = match w.window_handle().map(|h| h.as_raw()) {
            Ok(RawWindowHandle::Win32(h)) => h.hwnd.get(),
            _ => return,
        };
        let Some(window_proof) = DropWindowProof::acquire(hwnd) else {
            self.composer.status = "The window could not be verified. Select the images again.".into();
            cx.notify();
            return;
        };
        let Some(mut owner) = self.composer.owner.take() else { return; };
        let profile = self.saved.profile.clone();
        let source = profile.clone();
        let selected = review.selected;
        let revision = review.revision;
        let images = review.images;
        let count = match &images { ReviewedImages::Files { files, .. } => files.len(), ReviewedImages::Raster { .. } => 1 };
        self.composer.state = State::Saving;
        self.composer.status = "Validating and attaching the reviewed images…".into();
        let job = cx.background_executor().spawn(async move {
            let deadline = Instant::now() + Duration::from_secs(20);
            let result = (|| {
                source.revalidate().map_err(|_| ColdComposerError::Stale)?;
                let live = || Instant::now() < deadline && window_proof.foreground();
                match images {
                    ReviewedImages::Files { files, names, .. } => {
                        let named = files.iter().zip(names).map(|(dropped,name)| {
                            dropped.file().map(|file| (file, name)).map_err(|_| ColdComposerError::Stale)
                        }).collect::<Result<Vec<_>, _>>()?;
                        owner.attach_saved_images(named, live, deadline)
                    }
                    ReviewedImages::Raster { bytes, .. } => owner.attach_pasted_png(bytes, live, deadline),
                }
            })();
            (owner, result)
        });
        cx.spawn_in(w, async move |this, cx| {
            let (owner, result) = job.await;
            let _ = this.update(cx, |view, cx| {
                if view.composer.state != State::Saving || view.composer.bound != selected
                    || !Arc::ptr_eq(&profile, &view.saved.profile)
                    || !Rc::ptr_eq(&revision, &view.composer.media.revision)
                { return; }
                let success = result.is_ok();
                let unsupported = matches!(result, Err(ColdComposerError::Unsupported));
                view.media_result(owner, result, &format!("{count} reviewed images attached to the saved draft."), cx);
                if success {
                    view.composer.media.show_attachments();
                } else if unsupported {
                    view.composer.status = "No images attached. Use distinct supported images within the four-image limit.".into();
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
}


#[cfg(test)]
#[::core::prelude::v1::test]
fn dropped_image_window_proof_expires_when_window_is_destroyed() {
    use windows::{core::w, Win32::UI::WindowsAndMessaging::*};
    let hwnd = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE::default(), w!("STATIC"), w!("MuseBench hidden fixture"),
            WS_OVERLAPPEDWINDOW, 0, 0, 10, 10, None, None, None, None,
        )
    }.unwrap();
    let proof = DropWindowProof::acquire(hwnd.0 as isize).unwrap();
    assert!(proof.alive());
    unsafe { DestroyWindow(hwnd) }.unwrap();
    assert!(!proof.alive());
}
