use super::*;
#[cfg(not(feature = "standalone"))]
use crate::code_context::image_annotation_editor as editor;
use crate::platform_runtime::{NativeModalUi, PlatformRuntime, RuntimeReply};
#[cfg(feature = "standalone")]
#[path = "image_annotation_editor.rs"]
mod editor;
use editor::{Editor, ImageBounds, Tool};
use gpui_kit::component::input::{Input, InputState};
use musebench_core::code_protocol::{
    CodeDraftSaveParamsImagesItem as SavedImage,
    CodeDraftSaveParamsImagesItemAnnotationMarksItem as Mark,
    CodeDraftSaveParamsImagesItemAnnotationMarksItemV1PointsItem as Point,
};
use musebench_platform::services::{
    CODE_DRAFT_IMAGE_EXTENSIONS, CODE_DRAFT_IMAGE_LIMIT, FileFilter, FilePurpose,
    PlatformOutcome, PlatformRequest,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use serde_json::Value;
use std::{
    cell::RefCell,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

#[cfg(feature = "standalone")]
#[path = "ordinary_draft_png_paste.rs"]
mod png_paste;
#[cfg(feature = "standalone")]
#[path = "ordinary_startup_composer_drop.rs"]
mod dropped;

// A picker may finish after a different chat became active. Do not install
// its retained draft owner or status into the newly selected composer.
fn image_picker_completion_current<T: PartialEq>(
    selected: &Option<T>, current: &Option<T>, active: &Option<T>, bound: &Option<T>,
    profile: bool, revision: bool, saving: bool,
) -> bool {
    selected.is_some() && selected == current && selected == active && selected == bound
        && profile && revision && saving
}

// Only the exact picker that took this owner may release its Saving state.
fn image_picker_operation_owned<T: PartialEq>(
    selected: &Option<T>, bound: &Option<T>, profile: bool, revision: bool, saving: bool,
) -> bool {
    selected.is_some() && selected == bound && profile && revision && saving
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn image_picker_completion_rejects_changed_selection_and_profile() {
    let a = Some("chat-a"); let b = Some("chat-b");
    assert!(image_picker_completion_current(&a, &a, &a, &a, true, true, true));
    assert!(!image_picker_completion_current(&a, &b, &a, &a, true, true, true));
    assert!(!image_picker_completion_current(&a, &a, &b, &a, true, true, true));
    assert!(!image_picker_completion_current(&a, &a, &a, &a, false, true, true));
    assert!(!image_picker_completion_current(&a, &a, &a, &a, true, false, true));
    // A changed selection retires the same operation, but never a newer owner.
    assert!(image_picker_operation_owned(&a, &a, true, true, true));
    assert!(!image_picker_operation_owned(&a, &b, true, true, true));
    assert!(!image_picker_operation_owned(&a, &a, false, true, true));
    assert!(!image_picker_operation_owned(&a, &a, true, false, true));
    assert!(!image_picker_operation_owned(&a, &a, true, true, false));
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn pasted_image_completion_retires_only_original_owner_after_chat_switch() {
    let original = Some("chat-a");
    let current = Some("chat-b");
    // The original operation still owns its bound draft, but its completion
    // must be treated as stale rather than applied to the selected chat.
    assert!(!image_picker_completion_current(
        &original, &current, &current, &original, true, true, true,
    ));
    assert!(image_picker_operation_owned(&original, &original, true, true, true));
    // Once the bound composer or revision is replaced, the old completion
    // must not release or install an owner into the newer operation.
    assert!(!image_picker_operation_owned(&original, &current, true, true, true));
    assert!(!image_picker_operation_owned(&original, &original, true, false, true));
}

struct Preview {
    index: usize,
    id: String,
    name: String,
    image: Arc<RenderImage>,
    edit: Option<Editor>,
}
const ANNOTATION_RECOVERY_BYTES: usize = 1024 * 1024;

struct AnnotationRecovery {
    profile: Arc<musebench_platform::ordinary_profile::OrdinaryProfile>,
    owner: Selection,
    revision: Rc<()>,
    index: usize,
    id: String,
    instance: u64,
    report: String,
}

impl AnnotationRecovery {
    fn current(&self, view: &OrdinaryStartupView) -> bool {
        view.section == Section::Code && !view.closing && !view.opening && self.owns(view)
    }

    fn owns(&self, view: &OrdinaryStartupView) -> bool {
        view.selected.as_ref() == Some(&self.owner)
            && view.saved.sidebar.active.as_ref() == Some(&self.owner)
            && view.composer.bound.as_ref() == Some(&self.owner)
            && Arc::ptr_eq(&self.profile, &view.saved.profile)
            && Rc::ptr_eq(&self.revision, &view.composer.media.revision)
            && view.composer.media.preview.as_ref().is_some_and(|preview|
                preview.index == self.index && preview.id == self.id
                    && preview.edit.as_ref().is_some_and(|edit| edit.instance == self.instance))
    }
}

pub(super) struct Media {
    #[cfg(feature = "standalone")]
    drop_review: Option<dropped::DropReview>,
    #[cfg(feature = "standalone")]
    drop_notice: Option<String>,
    open: bool,
    revision: Rc<()>,
    images: Option<Vec<SavedImage>>,
    notes: Vec<Value>,
    preview: Option<Preview>,
    failed_annotation: Option<Rc<AnnotationRecovery>>,
    remove: Option<(bool, usize, String)>,
    note: Entity<InputState>,
    _note_change: Subscription,
}
impl Media {
    pub(super) fn new(w: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> Self {
        let note = cx.new(|cx| {
            InputState::new(w, cx)
                .placeholder("Image comment")
                .validate(|v, _| v.encode_utf16().count() <= 1000 && !v.contains('\0'))
        });
        let sub = cx.subscribe_in(&note, w, |_, _, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify()
            }
        });
        Self {
            #[cfg(feature = "standalone")]
            drop_review: None,
            #[cfg(feature = "standalone")]
            drop_notice: None,
            open: false,
            revision: Rc::new(()),
            images: Some(Vec::new()),
            notes: Vec::new(),
            preview: None,
            failed_annotation: None,
            remove: None,
            note,
            _note_change: sub,
        }
    }
    pub(super) fn accept(&mut self, owner: &OrdinarySavedComposer) {
        self.clear_drop();
        self.revision = Rc::new(());
        self.images = owner.saved_images().ok();
        self.notes = owner.saved_browser_annotations().unwrap_or_default();
        self.preview = None;
        self.failed_annotation = None;
        self.remove = None;
    }
    pub(super) fn show_attachments(&mut self) {
        if !self.editing() && !self.open {
            self.open = true;
            self.preview = None;
            self.remove = None;
        }
    }
    pub(super) fn editing(&self) -> bool {
        self.preview.as_ref().is_some_and(|p| p.edit.is_some())
    }
    pub(super) fn drop_pending(&self) -> bool {
        #[cfg(feature = "standalone")]
        { self.drop_review.is_some() }
        #[cfg(not(feature = "standalone"))]
        { false }
    }
    pub(super) fn clear_drop(&mut self) {
        #[cfg(feature = "standalone")]
        {
            self.drop_review = None;
            self.drop_notice = None;
        }
    }
}
enum Op {
    View(usize, String, bool),
    Marks(usize, String, Vec<Mark>),
    Remove(bool, usize, String),
}
impl OrdinaryStartupView {
    #[cfg(feature = "standalone")]
    pub(in crate::ordinary_startup_view) fn save_browser_notes_to_draft(
        &mut self,
        notes: Vec<Value>,
        screenshot: Option<Arc<Vec<u8>>>,
        review_batch: bool,
        current: Arc<std::sync::atomic::AtomicBool>,
        w: &mut Window,
        cx: &mut Context<Self>,
        done: impl FnOnce(&mut Self, bool, bool, &'static str, &mut Window, &mut Context<Self>) + 'static,
    ) {
        if !current.load(Ordering::Acquire) || self.busy() || self.composer.close_review
            || self.selected.is_none() || self.selected != self.saved.sidebar.active
            || !self.composer.preview_ready(&self.selected) || self.composer.media.editing()
            || self.composer.composing(w, cx)
        {
            done(self, false, false, "Finish the active draft operation before adding browser notes.", w, cx);
            return;
        }
        let Some(mut owner) = self.composer.owner.take() else {
            done(self, false, false, "Reopen the selected draft before adding browser notes.", w, cx);
            return;
        };
        let selected = self.selected.clone();
        let profile = self.saved.profile.clone();
        let revision = self.composer.media.revision.clone();
        let text = self.composer.input.read(cx).value().to_string();
        let mode = self.composer.mode.clone();
        let include_image = screenshot.is_some();
        self.composer.state = State::Saving;
        let job = cx.background_executor().spawn(async move {
            let deadline = Instant::now() + Duration::from_secs(15);
            let prompt = if review_batch && text.trim().is_empty() {
                "Please address the attached page comments together. Use the marked areas and screenshot to locate each change."
            } else { &text };
            let result = owner.attach_browser_notes(
                prompt, &mode, &notes, screenshot.as_ref().map(|b| b.as_slice()),
                || current.load(Ordering::Acquire) && Instant::now() < deadline,
                deadline,
            );
            (owner, result, text, mode)
        });
        cx.spawn_in(w, async move |this, cx| {
            let (owner, result, submitted, mode) = job.await;
            let _ = this.update_in(cx, |s, w, cx| {
                if s.composer.bound != selected || s.composer.state != State::Saving
                    || !Arc::ptr_eq(&profile, &s.saved.profile)
                    || !Rc::ptr_eq(&revision, &s.composer.media.revision) {
                    done(s, false, false, "The chat changed. Reopen the original draft to check its notes.", w, cx);
                    return;
                }
                let mut interrupted_save = false;
                let message = match result {
                    Ok(()) => {
                        let interrupted = s.composer.interrupted_save(&submitted, &mode, w, cx);
                        interrupted_save = interrupted;
                        if interrupted { s.bind_saved_draft(owner); }
                        else { s.accept_saved_draft(owner, w, cx); }
                        s.composer.media.show_attachments();
                        if interrupted { "Browser feedback saved. Review the later edits still in your draft." }
                        else if include_image { "Browser notes and screenshot saved to the draft." }
                        else { "Browser notes saved to the draft." }
                    }
                    Err(error) => {
                        s.composer.owner = Some(owner);
                        match error {
                            ColdComposerError::Unknown => {
                                s.composer.state = State::Unknown;
                                "The save is unconfirmed. Reopen the draft to check its notes."
                            }
                            ColdComposerError::Stale => {
                                s.composer.state = State::Stale;
                                "The page or draft changed. Reopen the draft before adding notes."
                            }
                            ColdComposerError::Unsupported => {
                                s.composer.state = State::Ready;
                                "Shorten the notes or omit the screenshot. A draft holds 20 notes, 20,000 annotation characters and four images."
                            }
                        }
                    }
                };
                s.composer.status = message.into();
                done(s, result.is_ok(), !interrupted_save, message, w, cx);
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn media_ready(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        !self.busy()
            && !self.composer.media.drop_pending()
            && self.composer.state == State::Ready
            && !self.composer.close_review
            && self.selected == self.composer.bound
            && self.selected.is_some()
            && self.selected == self.saved.sidebar.active
            && !self.composer.needs_review(w, cx)
    }

    fn media_result(
        &mut self,
        owner: OrdinarySavedComposer,
        status: Result<(), ColdComposerError>,
        message: &str,
        cx: &mut Context<Self>,
    ) {
        self.composer.state = State::Ready;
        match status{
            Ok(())=>{self.composer.media.accept(&owner);self.composer.status=message.into();}
            Err(ColdComposerError::Unsupported)=>self.composer.status="This attachment could not be applied. Choose a supported image up to 8 MB, and keep up to four distinct images.".into(),
            Err(ColdComposerError::Stale)=>{self.composer.media.preview=None;self.composer.state=State::Stale;self.composer.status="The selected draft or image changed. Reload the saved draft.".into();}
            Err(ColdComposerError::Unknown)=>{self.composer.media.preview=None;self.composer.state=State::Unknown;self.composer.status="The image change could not be confirmed. Reopen the saved draft to check its attachments.".into();}
        }
        self.composer.owner = Some(owner);
        cx.notify();
    }

    fn review_annotation_attempt(&self, index: usize, id: &str, marks: &[Mark], cx: &App)
        -> Option<Rc<AnnotationRecovery>> {
        let owner = self.selected.clone()?;
        let preview = self.composer.media.preview.as_ref().filter(|preview| preview.index == index && preview.id == id)?;
        let edit = preview.edit.as_ref().filter(|editor| editor.pending.is_none() && editor.marks.len() == marks.len()
            && editor.marks.iter().zip(marks).all(|(left,right)| annotation::same_mark(left,right)))?;
        if marks.len() > 40 { return None; }
        let report = serde_json::to_string_pretty(&serde_json::json!({
            "description":"Unconfirmed image annotation edit. Historical recovery copy only.",
            "projectId":owner.project_id,"taskId":owner.task_id,"imageId":id,"imageName":preview.name,
            "imageIndex":index,"marks":marks,"commentField":self.composer.media.note.read(cx).value().to_string(),
        })).ok()?;
        if report.len() > ANNOTATION_RECOVERY_BYTES { return None; }
        Some(Rc::new(AnnotationRecovery { profile:self.saved.profile.clone(), owner,
            revision:self.composer.media.revision.clone(), index,id:id.into(),instance:edit.instance,report }))
    }

    fn change_draft_media(&mut self, op: Op, w: &mut Window, cx: &mut Context<Self>) {
        if !self.media_ready(w, cx) {
            return;
        }
        if self.composer.media.failed_annotation.is_some() { return; }
        let attempt = if let Op::Marks(index,id,marks) = &op {
            if crate::ordinary_startup_view::native_composition()
                || self.composer.media.note.update(cx, |field,cx| field.marked_text_range(w,cx).is_some()) {
                self.composer.status = "Finish composing the image comment before saving.".into();
                cx.notify();
                return;
            }
            let Some(review) = self.review_annotation_attempt(*index,id,marks,cx) else {
                self.composer.status = "The annotation edit changed or exceeds the recovery limit. Keep the editor open.".into();
                cx.notify();
                return;
            };
            Some(review)
        } else { None };
        let profile = self.saved.profile.clone();
        let selected = self.selected.clone();
        let revision = self.composer.media.revision.clone();
        let Some(mut owner) = self.composer.owner.take() else {
            return;
        };
        self.composer.state = if matches!(op, Op::View(..)) {
            State::ReadingFiles
        } else {
            State::Saving
        };
        self.composer.media.remove = None;
        let job = cx.background_executor().spawn(async move {
            let until = Instant::now() + Duration::from_secs(20);
            let result = match op {
                Op::View(index, id, original) => (|| {
                    let row = owner
                        .saved_images()?
                        .into_iter()
                        .nth(index)
                        .filter(|r| r.id == id)
                        .ok_or(ColdComposerError::Stale)?;
                    let mut pixels = owner.preview_saved_image(index, &id, original, until)?;
                    for p in pixels.pixels_mut() {
                        p.0.swap(0, 2);
                    }
                    let image = Arc::new(RenderImage::new(vec![image::Frame::new(pixels)]));
                    let edit = original
                        .then(|| Editor::new(row.annotation.map(|a| a.marks).unwrap_or_default()));
                    Ok(Some(Preview {
                        index,
                        id,
                        name: row.name,
                        image,
                        edit,
                    }))
                })(),
                Op::Marks(i, id, marks) => owner
                    .annotate_saved_image(i, &id, &marks, until)
                    .map(|_| None),
                Op::Remove(true, i, id) => owner.remove_saved_image(i, &id, until).map(|_| None),
                Op::Remove(false, i, id) => owner
                    .remove_saved_browser_annotation(i, &id, until)
                    .map(|_| None),
            };
            (owner, result)
        });
        cx.spawn_in(w, async move |this, cx| {
            let (owner, outcome) = job.await;
            let _ = this.update_in(cx, |s, w, cx| {
                if s.selected != selected || s.saved.sidebar.active != selected || s.composer.bound != selected
                    || !Arc::ptr_eq(&profile,&s.saved.profile) || !Rc::ptr_eq(&revision,&s.composer.media.revision)
                    || !matches!(s.composer.state, State::Saving | State::ReadingFiles) { return; }
                if let (Some(review),Err(error)) = (attempt.as_ref(),outcome.as_ref()) {
                    if !review.owns(s) { return; }
                    s.composer.owner = Some(owner);
                    match error {
                        ColdComposerError::Unsupported => {
                            s.composer.state = State::Ready;
                            s.composer.status = "The image annotations could not be saved. Your edits are still open for review.".into();
                        }
                        ColdComposerError::Stale | ColdComposerError::Unknown => {
                            s.composer.state = if *error == ColdComposerError::Stale { State::Stale } else { State::Unknown };
                            s.composer.media.failed_annotation = Some(review.clone());
                            s.composer.status = "Annotation save was not confirmed. Copy the retained edit or discard the local recovery before reopening. No save will be retried here.".into();
                        }
                    }
                    cx.notify();
                    return;
                }
                match outcome {
                Ok(Some(preview)) => {
                    s.composer.state = State::Ready;
                    s.composer.owner = Some(owner);
                    s.composer.media.preview = Some(preview);
                    s.composer
                        .media
                        .note
                        .update(cx, |v, cx| v.set_value("", w, cx));
                    s.composer.status.clear();
                    cx.notify();
                }
                other => s.media_result(owner, other.map(|_| ()), "Draft attachments updated.", cx),
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn choose_saved_image(
        &mut self, multiple: bool, revision: &Rc<()>, w: &mut Window, cx: &mut Context<Self>,
    ) {
        if !self.media_ready(w, cx) || !self.composer_available() || self.composer_review_open()
            || self.temporary_chat.open() || !self.composer.media.open || self.composer.media.remove.is_some()
            || !Rc::ptr_eq(revision, &self.composer.media.revision)
            || !w.is_visible() || !w.is_window_active()
        {
            return;
        }
        let Some(images) = &self.composer.media.images else { return };
        let remaining = CODE_DRAFT_IMAGE_LIMIT.saturating_sub(images.len());
        if remaining == 0 || multiple && remaining < 2 { return; }
        let purpose = if multiple { FilePurpose::CodeDraftImages } else { FilePurpose::CodeImage };
        let hwnd = match w.window_handle().map(|h| h.as_raw()) {
            Ok(RawWindowHandle::Win32(h)) => h.hwnd.get() as usize,
            _ => return,
        };
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let generation = NEXT.fetch_add(1, Ordering::Relaxed);
        let Ok(mut runtime) =
            PlatformRuntime::new(hwnd, generation, format!("saved-image-{generation}"))
        else {
            self.composer.status = "The Windows image chooser is unavailable.".into();
            cx.notify();
            return;
        };
        let request = PlatformRequest::PickOpen {
            purpose,
            filters: vec![FileFilter {
                name: "PNG, JPEG or WebP image".into(),
                extensions: CODE_DRAFT_IMAGE_EXTENSIONS.iter().copied()
                    .map(str::to_owned)
                    .collect(),
            }],
        };
        let Ok(modal) = NativeModalUi::begin(&mut runtime, request, 1, w, cx, None) else {
            runtime.revoke();
            self.composer.status = "The Windows image chooser could not open.".into();
            cx.notify();
            return;
        };
        let Some(mut owner) = self.composer.owner.take() else {
            runtime.revoke();
            return;
        };
        let selected = self.selected.clone();
        let profile = self.saved.profile.clone();
        let token = revision.clone();
        self.composer.state = State::Saving;
        cx.spawn_in(w, async move |this, cx| {
            let current = |s: &WeakEntity<Self>, cx: &mut AsyncWindowContext| {
                s.update(cx, |s, _| {
                    !s.closing && !s.opening && s.section == Section::Code && !s.temporary_chat.open()
                        && s.composer.state == State::Saving
                        && s.composer.bound == selected
                        && Rc::ptr_eq(&token, &s.composer.media.revision)
                        && Arc::ptr_eq(&profile, &s.saved.profile)
                        && s.selected == selected
                        && s.saved.sidebar.active == selected
                })
                .unwrap_or(false)
            };
            let (valid, response) = loop {
                let valid = current(&this, cx);
                if !valid {
                    let _ = runtime.set_document_epoch(2);
                }
                match modal.request.reply.poll() {
                    Ok(None) => {
                        cx.background_executor()
                            .timer(Duration::from_millis(45))
                            .await
                    }
                    reply => break (valid, reply),
                }
            };
            let restored = this
                .update_in(cx, |_, w, cx| {
                    modal.finish(&mut runtime, if valid { 1 } else { 2 }, w, cx)
                })
                .is_ok_and(|r| r.is_ok_and(|v| v.current));
            let transfer = async {
                if !valid || !restored || !current(&this, cx) {
                    return Err(ColdComposerError::Stale);
                }
                let grants = match response {
                    Ok(Some(PlatformOutcome::Completed(RuntimeReply::FileGrant(grant)))) if !multiple =>
                        vec![grant],
                    Ok(Some(PlatformOutcome::Completed(RuntimeReply::CodeDraftImageGrants(grants))))
                        if multiple && (1..=remaining).contains(&grants.len()) => grants,
                    Ok(Some(PlatformOutcome::Cancelled)) => return Ok(None),
                    _ => return Err(ColdComposerError::Unsupported),
                };
                let mut files = Vec::with_capacity(grants.len());
                for grant in &grants {
                    if !current(&this, cx) || !grant.is_current()
                        || grant.document_epoch() != 1 || grant.purpose() != purpose
                    {
                        return Err(ColdComposerError::Stale);
                    }
                    let reply = if multiple {
                        runtime.consume_code_draft_image(grant.clone())
                    } else {
                        runtime.consume_code_image(grant.clone())
                    }.map_err(|_| ColdComposerError::Unsupported)?;
                    loop {
                        match reply.poll() {
                            Ok(None) => cx.background_executor().timer(Duration::from_millis(30)).await,
                            Ok(Some(Ok(file))) => { files.push(file); break; }
                            _ => return Err(ColdComposerError::Unsupported),
                        }
                    }
                }
                if !current(&this, cx) || !grants.iter().all(|grant| grant.is_current()) {
                    return Err(ColdComposerError::Stale);
                }
                if multiple {
                    let _ = this.update(cx, |s, cx| {
                        s.composer.status = "Checking the selected images before saving…".into();
                        cx.notify();
                    });
                }
                Ok(Some((files, grants)))
            }.await;
            let (owner, outcome, notice) = match transfer {
                Ok(Some((files, grants))) => {
                    cx.background_executor().spawn(async move {
                        let count = files.len();
                        let result = (|| {
                            let mut named = Vec::with_capacity(count);
                            for file in files {
                                let name = crate::native_file_name::import_file_name(&file, "codeImage")
                                    .map_err(|_| ColdComposerError::Unsupported)?;
                                named.push((file, name));
                            }
                            let live = || grants.iter().all(|grant| grant.is_current());
                            let deadline = Instant::now() + Duration::from_secs(20);
                            if multiple {
                                owner.attach_saved_images(named, live, deadline)
                            } else {
                                let (file, name) = named.pop().ok_or(ColdComposerError::Unsupported)?;
                                owner.attach_saved_image(file, &name, live, deadline)
                            }
                        })();
                        let message = if count == 1 { "Image attached to the saved draft.".to_owned() }
                            else { format!("{count} images attached to the saved draft.") };
                        (owner, result, message)
                    }).await
                }
                Ok(None) => (owner, Ok(()), "Image selection cancelled.".to_owned()),
                Err(error) => (owner, Err(error), String::new()),
            };
            runtime.revoke();
            let _ = this.update(cx, |s, cx| {
                if !image_picker_completion_current(
                    &selected, &s.selected, &s.saved.sidebar.active, &s.composer.bound,
                    Arc::ptr_eq(&profile, &s.saved.profile),
                    Rc::ptr_eq(&token, &s.composer.media.revision),
                    s.composer.state == State::Saving,
                ) {
                    if image_picker_operation_owned(
                        &selected, &s.composer.bound,
                        Arc::ptr_eq(&profile, &s.saved.profile),
                        Rc::ptr_eq(&token, &s.composer.media.revision),
                        s.composer.state == State::Saving,
                    ) {
                        // The old owner remains bound to its original chat only.
                        // The write may have completed; require a fresh read.
                        s.composer.owner = Some(owner);
                        s.composer.media.preview = None;
                        s.composer.state = State::Stale;
                        s.status = "Image selection ended after the chat changed. Reopen the original chat and check its saved attachments.".into();
                        cx.notify();
                    }
                    return;
                }
                s.media_result(owner, outcome, &notice, cx);
                if multiple && matches!(outcome, Err(ColdComposerError::Unsupported)) {
                    s.composer.status = format!("No images attached. Choose up to {remaining} distinct PNG, JPEG or WebP images, each up to 8 MiB.");
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn draft_media_trigger(&self, disabled: bool, dirty: bool, cx: &mut Context<Self>) -> Div {
        if self.selected.is_none() || self.selected != self.saved.sidebar.active { return div(); }
        let media = &self.composer.media;
        let owner = self.selected.clone();
        let revision = media.revision.clone();
        let label = if media.open { "Close draft images and notes".to_owned() }
            else if let Some(images) = &media.images {
                format!("Draft images and notes · {} images, {} notes", images.len(), media.notes.len())
            } else { "Draft images and notes · image count unavailable".to_owned() };
        div().child(Button::new("ordinary.saved.media.toggle").ghost().icon(ShellIcon::ImagePlus)
            .selected(media.open).tooltip(label.clone()).accessibility_label(label)
            .on_activate(disabled || self.composer.busy() || !self.composer_available() || self.composer_review_open()
                || self.composer.files.reviewing_paste()
                || (!media.open && dirty) || media.editing(), cx.listener(move |s, _, w, cx| {
                if s.busy() || s.composer.busy() || !s.composer_available() || s.composer_review_open()
                    || s.composer.files.reviewing_paste() || s.composer.composing(w,cx)
                    || (!s.composer.media.open && s.composer.needs_review(w,cx))
                    || s.selected != owner || s.composer.bound != owner
                    || s.saved.sidebar.active != owner || s.composer.media.editing()
                    || !Rc::ptr_eq(&revision, &s.composer.media.revision) { return; }
                let m = &mut s.composer.media;
                m.open = !m.open;
                m.revision = Rc::new(());
                m.preview = None;
                m.remove = None;
                cx.notify();
            })))
    }

    pub(super) fn draft_media_controls(&self, panel:Div, disabled:bool, cx:&mut Context<Self>)->Div {
        if self.selected.is_none() || self.selected != self.saved.sidebar.active { return panel; }
        if !self.composer.media.open { return panel; }
        let inner = self.media_panel(div().flex().flex_col().gap_2().child("Draft images and notes"), disabled, cx);
        if !self.composer.media.open { return panel.child(inner); }
        let mut area=div().id("ordinary.saved.media.scroll").max_h(px(300.)).overflow_y_scroll().child(inner);
        if self.composer.media.editing() && !self.composer.status.is_empty(){
            let label=self.composer.status.clone();
            area=area.child(div().id("ordinary.saved.media.status").role(Role::Status).aria_label(label.clone()).child(label));
        }
        panel.child(area)
    }
    fn annotation_recovery_panel(&self, mut panel: Div, preview: &Preview, edit: &Editor,
        recovery: &Rc<AnnotationRecovery>, cx: &mut Context<Self>) -> Div {
        if !recovery.current(self) { return panel; }
        panel = panel.child("The image annotations could not be confirmed. The original editor is retained for review only. Copy the complete local recovery report, including marks and the comment field, before discarding. Check the saved image after reopening before making another edit.")
            .child(format!("{} retained marks · {} UTF-8 bytes · private clipboard report",edit.marks.len(),recovery.report.len()))
            .child("The clipboard copy contains private image annotation text and coordinates. Review them before sharing.");
        let copy = recovery.clone();
        let discard = recovery.clone();
        panel = panel.child(Button::new("ordinary.saved.image.recovery.copy").label("Copy retained annotation report")
            .on_activate(false,cx.listener(move |view,_,w,cx| {
                if !copy.current(view) || view.composer.busy() || view.composer.close_review
                    || !w.is_visible() || !w.is_window_active() || view.composer.composing(w,cx)
                    || view.composer.media.failed_annotation.as_ref().is_none_or(|held| !Rc::ptr_eq(held,&copy)) { return; }
                view.composer.status = if crate::ordinary_startup_view::feedback::copy_report(copy.report.clone(),cx) {
                    "Retained annotation report copied. The image save is still unconfirmed."
                } else { "Clipboard unavailable. The retained annotation report remains available." }.into();
                cx.notify();
            })))
            .child(Button::new("ordinary.saved.image.recovery.discard").label("Discard retained annotation review")
                .on_activate(false,cx.listener(move |view,_,w,cx| {
                    if !discard.current(view) || view.composer.busy() || view.composer.close_review
                        || !w.is_visible() || !w.is_window_active()
                        || view.composer.media.failed_annotation.as_ref().is_none_or(|held| !Rc::ptr_eq(held,&discard)) { return; }
                    view.composer.media.failed_annotation = None;
                    view.composer.media.preview = None;
                    cx.notify();
                })));
        self.saved_annotation_editor(panel,preview,edit,true,cx)
    }

    fn media_panel(
        &self,
        mut panel: Div,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let media = &self.composer.media;
        if self.selected.is_none() || self.selected != self.saved.sidebar.active {
            return panel;
        }
        if !media.open {
            return panel;
        }
        if let Some(preview) = &media.preview {
            if let Some(edit) = &preview.edit {
                if let Some(recovery) = &media.failed_annotation {
                    return self.annotation_recovery_panel(panel,preview,edit,recovery,cx);
                }
                return self.saved_annotation_editor(panel, preview, edit, disabled, cx);
            }
            let size = preview.image.size(0);
            let width = size.width.0.max(1) as f32;
            let height = size.height.0.max(1) as f32;
            let scale = (360.0 / width).min(210.0 / height).min(1.0);
            let id = preview.id.clone();
            let index = preview.index;
            let close_id = id.clone();
            let close_owner = self.selected.clone();
            let close_revision = media.revision.clone();
            return panel
                .child(
                    div()
                        .id("ordinary.saved.image.preview")
                        .role(Role::Image)
                        .aria_label(preview.name.clone())
                        .w(px(width * scale))
                        .h(px(height * scale))
                        .child(img(preview.image.clone()).size_full()),
                )
                .child(
                    Button::new("ordinary.saved.image.edit")
                        .label("Annotate image")
                        .on_activate(
                            disabled,
                            cx.listener(move |s, _, w, cx| {
                                s.change_draft_media(Op::View(index, id.clone(), true), w, cx)
                            }),
                        ),
                )
                .child(
                    Button::new("ordinary.saved.image.close")
                        .label("Close image preview")
                        .on_activate(
                            disabled,
                            cx.listener(move |s, _, _, cx| {
                                if s.busy() || s.selected != close_owner || s.composer.bound != close_owner
                                    || s.saved.sidebar.active != close_owner || !Rc::ptr_eq(&close_revision,&s.composer.media.revision)
                                    || s.composer.media.preview.as_ref().is_none_or(|p| p.index != index || p.id != close_id || p.edit.is_some()) { return; }
                                s.composer.media.preview = None;
                                cx.notify();
                            }),
                        ),
                );
        }
        let Some(images) = &media.images else {
            return panel.child("The saved media references are unavailable.");
        };
        let remaining = CODE_DRAFT_IMAGE_LIMIT.saturating_sub(images.len());
        let limit = format!("{} of {} image slots used. Attach distinct PNG, JPEG or WebP files up to 8 MiB (8,388,608 bytes) per image. {}",
            images.len(), CODE_DRAFT_IMAGE_LIMIT, if remaining==0 {
                "Remove an image to attach another.".to_owned()
            }else{
                format!("{remaining} image slot{} available.",if remaining==1{""}else{"s"})
            });
        panel=panel.child(div().id("ordinary.saved.image.limits").role(Role::Status)
            .aria_label(limit.clone()).child(limit));
        let revision = media.revision.clone();
        panel = panel.child(
            Button::new("ordinary.saved.image.choose")
                .label("Attach image from this computer")
                .on_activate(
                    disabled || images.len() >= CODE_DRAFT_IMAGE_LIMIT || media.remove.is_some(),
                    cx.listener(move |s, _, w, cx| s.choose_saved_image(false, &revision, w, cx)),
                ),
        );
        #[cfg(feature = "standalone")]
        {
            if remaining >= 2 {
                let revision = media.revision.clone();
                panel = panel.child(Button::new("ordinary.saved.image.choose-many")
                    .label(format!("Attach multiple images (up to {remaining})"))
                    .on_activate(disabled || media.remove.is_some(),
                        cx.listener(move |s, _, w, cx| s.choose_saved_image(true, &revision, w, cx))))
                    .child("Select with Ctrl or Shift. Multiple images save together.");
            }
            let revision = media.revision.clone();
            panel = panel.child(Button::new("ordinary.saved.image.paste-png")
                .label("Paste bitmap image from clipboard")
                .on_activate(disabled || images.len() >= CODE_DRAFT_IMAGE_LIMIT || media.preview.is_some() || media.remove.is_some(),
                    cx.listener(move |s, _, w, cx| s.paste_saved_png(&revision, w, cx))));
            let revision = media.revision.clone();
            panel = panel.child(Button::new("ordinary.saved.image.paste-files")
                .label("Paste copied image files")
                .on_activate(disabled || remaining == 0 || media.preview.is_some() || media.remove.is_some(),
                    cx.listener(move |s, _, w, cx| s.paste_copied_image_files(&revision, w, cx))));
        }
        for (index, item) in images.iter().enumerate() {
            let id = item.id.clone();
            let open = id.clone();
            panel = panel.child(
                Button::new(("ordinary.saved.image.view", index))
                    .label(format!("View {}", item.name))
                    .on_activate(
                        disabled,
                        cx.listener(move |s, _, w, cx| {
                            s.change_draft_media(Op::View(index, open.clone(), false), w, cx)
                        }),
                    ),
            );
            panel=panel.child(div().id(("ordinary.saved.image.bytes",index)).role(Role::Group)
                .aria_label(format!("{} · {} saved bytes",item.name,item.bytes))
                .child(format!("{} bytes",item.bytes)));
            if let Some(annotation) = &item.annotation {
                for (n, mark) in annotation.marks.iter().enumerate() {
                    let text = mark_label(mark, n);
                    panel = panel.child(
                        div()
                            .id(SharedString::from(format!(
                                "ordinary.saved.image.{index}.mark.{n}"
                            )))
                            .role(Role::Group)
                            .aria_label(text.clone())
                            .child(text),
                    );
                }
            }
            panel = self.remove_media_button(panel, true, index, &id, &item.name, disabled, cx);
        }
        for (index, row) in media.notes.iter().enumerate() {
            let id = row["id"].as_str().unwrap_or_default();
            let page = row["page"].as_str().unwrap_or_default();
            let selector = row["target"]["selector"].as_str().unwrap_or_default();
            let note = row["note"].as_str().unwrap_or_default();
            let styles = row["styleChanges"]
                .as_object()
                .map(|m| {
                    m.iter()
                        .map(|(k, v)| format!("{k} = {}", v.as_str().unwrap_or_default()))
                        .collect::<Vec<_>>()
                        .join(", ")
                })
                .unwrap_or_default();
            let mut text = format!("{page} · {selector}");
            if !note.is_empty() {
                text.push_str(&format!(" · {note}"));
            }
            if !styles.is_empty() {
                text.push_str(&format!(" · {styles}"));
            }
            panel = panel.child(
                div()
                    .id(("ordinary.saved.browser.note", index))
                    .role(Role::Group)
                    .aria_label(text.clone())
                    .child(text),
            );
            panel = self.remove_media_button(panel, false, index, id, "browser note", disabled, cx);
        }
        panel
    }
    fn remove_media_button(
        &self,
        mut panel: Div,
        image: bool,
        index: usize,
        id: &str,
        name: &str,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let key = (image, index, id.to_owned());
        let remove = self.composer.media.remove.as_ref() == Some(&key);
        let label = format!(
            "{} {name}",
            if remove {
                "Confirm removal of"
            } else {
                "Remove"
            }
        );
        panel = panel.child(
            Button::new(SharedString::from(format!(
                "ordinary.saved.media.remove.{image}.{index}"
            )))
            .label(label)
            .on_activate(
                disabled,
                cx.listener(move |s, _, w, cx| {
                    if remove {
                        s.change_draft_media(Op::Remove(image, index, key.2.clone()), w, cx);
                    } else {
                        s.composer.media.remove = Some(key.clone());
                        cx.notify();
                    }
                }),
            ),
        );
        if remove {
            panel = panel.child(
                Button::new("ordinary.saved.media.keep")
                    .label("Keep attachment")
                    .on_activate(
                        disabled,
                        cx.listener(|s, _, _, cx| {
                            s.composer.media.remove = None;
                            cx.notify();
                        }),
                    ),
            );
        }
        panel
    }
}
fn mark_label(mark: &Mark, n: usize) -> String {
    match mark {
        Mark::V0(v) => format!("Comment {} · {}", n + 1, v.text),
        Mark::V1(v) => format!("Drawing {} · {:?} · {}", n + 1, v.kind, v.color),
    }
}

#[path = "ordinary_startup_image_annotation.rs"]
mod annotation;
