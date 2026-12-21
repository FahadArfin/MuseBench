//! Standalone Code library export. A visible scope review precedes the native
//! directory grant, and both the review and grant remain bound during capture.
use super::*;
use crate::platform_runtime::chosen::{Choice, Chooser, CodeExportFolder};
use musebench_platform::ordinary_profile::{export_portable_code, OrdinaryProfile, ProfileError};
use std::sync::atomic::{AtomicBool, Ordering};

struct Review {
    profile: Arc<OrdinaryProfile>,
    generation: u64,
    expires: Instant,
    fence: Arc<AtomicBool>,
}

#[derive(Default)]
pub(super) struct ExportUi {
    review: Option<Review>,
    pending: bool,
    message: String,
}

impl ExportUi {
    pub(super) fn pending(&self) -> bool {
        self.pending
    }

    pub(super) fn reviewing(&self) -> bool {
        self.review.is_some()
    }

    pub(super) fn reset(&mut self) {
        if let Some(review) = &self.review {
            review.fence.store(false, Ordering::Release);
        }
        // The chooser/worker still owns the operation until it reports closure.
        if !self.pending {
            self.review = None;
        }
        self.message.clear();
    }
}

impl Drop for ExportUi {
    fn drop(&mut self) {
        self.reset();
    }
}

impl OrdinaryStartupView {
    fn code_export_ready(&self) -> bool {
        self.section == Section::Code && self.chat_library.visible
            && self.chat_library.removal.is_none() && self.chat_library.reading.is_none()
            && !self.busy() && !self.closing && !self.opening && !self.has_full_view()
            && !self.temporary_chat.open() && !self.navigation.reviewing_navigation()
    }

    fn code_export_current(&self, profile: &Arc<OrdinaryProfile>, generation: u64, fence: &Arc<AtomicBool>) -> bool {
        self.section == Section::Code && self.chat_library.visible
            && !self.closing && !self.opening && !self.has_full_view()
            && Arc::ptr_eq(profile, &self.saved.profile)
            && self.chat_library.generation == generation
            && self.chat_library.export.review.as_ref().is_some_and(|review| {
                Arc::ptr_eq(&review.profile, profile) && review.generation == generation
                    && Arc::ptr_eq(&review.fence, fence) && fence.load(Ordering::Acquire)
                    && Instant::now() < review.expires
            })
    }

    fn review_code_export(&mut self, cx: &mut Context<Self>) {
        if !self.code_export_ready() || self.chat_library.export.reviewing() {
            return;
        }
        self.chat_library.export.message.clear();
        self.chat_library.export.review = Some(Review {
            profile: self.saved.profile.clone(),
            generation: self.chat_library.generation,
            expires: Instant::now() + Duration::from_secs(300),
            fence: Arc::new(AtomicBool::new(true)),
        });
        cx.notify();
    }

    fn choose_code_export_folder(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.code_export_ready() {
            return;
        }
        let Some(review) = &self.chat_library.export.review else { return; };
        let profile = review.profile.clone();
        let generation = review.generation;
        let fence = review.fence.clone();
        let expires = review.expires;
        if !self.code_export_current(&profile, generation, &fence) {
            self.chat_library.export.reset();
            self.chat_library.export.message = "The export review changed or expired. Review the scope again.".into();
            cx.notify();
            return;
        }
        let Ok(mut chooser) = Chooser::<CodeExportFolder>::open(w, cx) else {
            self.chat_library.export.message = "The export folder dialog could not open.".into();
            cx.notify();
            return;
        };
        self.chat_library.export.pending = true;
        self.chat_library.export.message = "Choose a folder for the portable Code export.".into();
        cx.spawn_in(w, async move |this, cx| {
            let mut message = "Code export cancelled.".to_owned();
            loop {
                let step = this.update_in(cx, |view, w, cx| {
                    let current = view.chat_library.export.pending
                        && view.code_export_current(&profile, generation, &fence);
                    chooser.poll(current, w, cx)
                });
                match step {
                    Ok(Choice::Selected(folder, grant)) => {
                        if this.update(cx, |view, cx| {
                            if view.code_export_current(&profile, generation, &fence) {
                                view.chat_library.export.message = "Preparing the reviewed portable Code snapshot…".into();
                                cx.notify();
                            } else {
                                fence.store(false, Ordering::Release);
                            }
                        }).is_err() {
                            fence.store(false, Ordering::Release);
                        }
                        let source = profile.clone();
                        let current = fence.clone();
                        let deadline = expires.min(Instant::now() + Duration::from_secs(120));
                        let result = cx.background_executor().spawn(async move {
                            export_portable_code(source, &folder,
                                || current.load(Ordering::Acquire) && grant.is_current(), deadline)
                        }).await;
                        message = match result {
                            Ok(name) if !fence.load(Ordering::Acquire) => format!("Export completed before cancellation took effect — {name}. This stage passed migration review. Keep the completed folder for import."),
                            Ok(name) => format!("Export saved — {name}. To import, open the native profile chooser, select the export stage folder and choose Migrate a reviewed snapshot to a separate native profile."),
                            Err(_) if !fence.load(Ordering::Acquire) => "Export cancellation requested. No completed snapshot was confirmed. Inspect the chosen folder before retrying, and import only a stage that passes migration review.".into(),
                            Err(ProfileError::Collision) => "An existing file or folder blocked the export. Check the chosen folder before retrying, or choose another folder. Import only a completed stage that passes migration review.".into(),
                            Err(_) => "The Code export could not be confirmed. Check the chosen folder before retrying. The saved library may have changed or exceeded supported export limits. Import only a completed stage that passes migration review.".into(),
                        };
                        chooser.finish();
                    }
                    Ok(Choice::Cancelled) if chooser.failed() => {
                        message = "The selected export folder could not be verified.".into();
                    }
                    Ok(Choice::Closed) | Err(_) => break,
                    Ok(Choice::Pending | Choice::Cancelled) => {}
                }
                cx.background_executor().timer(Duration::from_millis(35)).await;
            }
            fence.store(false, Ordering::Release);
            let _ = this.update(cx, |view, cx| {
                let export = &mut view.chat_library.export;
                if export.review.as_ref().is_some_and(|review| Arc::ptr_eq(&review.fence, &fence)) {
                    export.pending = false;
                    export.reset();
                    if Arc::ptr_eq(&profile, &view.saved.profile) {
                        export.message = message;
                    }
                    cx.notify();
                }
            });
        }).detach();
        cx.notify();
    }

    pub(super) fn code_export_button(&self, mut panel: Div, busy: bool, cx: &mut Context<Self>) -> Div {
        panel = panel.child(Button::new("ordinary.code.library.export.review")
            .label("Review portable Code library export")
            .on_activate(busy || !self.code_export_ready(), cx.listener(|view, _, _, cx| view.review_code_export(cx))));
        if !self.chat_library.export.message.is_empty() {
            panel = panel.child(div().id("ordinary.code.library.export.status").role(Role::Status)
                .child(self.chat_library.export.message.clone()));
        }
        panel
    }

    pub(super) fn code_export_panel(&self, panel: Div, busy: bool, cx: &mut Context<Self>) -> Div {
        let export = &self.chat_library.export;
        let expected = export.review.as_ref().map(|review| review.fence.clone());
        let choose_expected = expected.clone();
        let mut panel = panel.child(div().id("ordinary.code.library.export.heading").role(Role::Heading)
            .child("Review portable Code library export"))
            .child("Export saved projects, chats (including archived chats), imported conversation records, drafts, saved prompts and queued prompt text. The snapshot removes live execution state and selected metadata.")
            .child("Supported stored images, historical attachment labels and validated saved text captures are included. Only managed, verified attachment data is captured from the profile. Missing or unsupported required attachment data can block the export.")
            .child("Conversation text, drafts and saved attachment content remain unredacted. The export also includes original project paths and instructions. It may contain private information or secrets. Keep this unencrypted export private.")
            .child("Project lessons, schedule templates, workflows, global memories, execution receipts, live sessions, tool activity, analytics, original workspace baselines, checkpoints, captured outputs, account connections and unsaved edits are excluded.")
            .child("Import creates detached projects and can recover verified captured draft files. Original workspace trees are excluded and queued prompts remain disabled. The export may refuse unsupported or oversized data. Keep the completed stage folder in its original location for import.");
        if !export.message.is_empty() {
            panel = panel.child(div().id("ordinary.code.library.export.status").role(Role::Status)
                .child(export.message.clone()));
        }
        panel.child(Button::new("ordinary.code.library.export.choose").label("Choose folder and export")
            .on_activate(busy || export.pending || !self.code_export_ready(), cx.listener(move |view, _, w, cx| {
                if view.chat_library.export.review.as_ref().is_some_and(|review| choose_expected.as_ref().is_some_and(|fence| Arc::ptr_eq(&review.fence, fence))) {
                    view.choose_code_export_folder(w, cx);
                }
            })))
            .child(Button::new("ordinary.code.library.export.cancel").label(if export.pending && export.review.as_ref().is_some_and(|r| !r.fence.load(Ordering::Acquire)) {
                "Cancellation requested"
            } else { "Cancel export" })
                .on_activate(export.pending && export.review.as_ref().is_none_or(|r| !r.fence.load(Ordering::Acquire)), cx.listener(move |view, _, _, cx| {
                    let export = &mut view.chat_library.export;
                    if !export.review.as_ref().is_some_and(|review| expected.as_ref().is_some_and(|fence| Arc::ptr_eq(&review.fence, fence))) {
                        return;
                    }
                    if export.pending {
                        if let Some(review) = &export.review {
                            review.fence.store(false, Ordering::Release);
                            export.message = "Stopping the export and waiting for the folder operation to settle. A snapshot folder may remain; check it before retrying.".into();
                        }
                    } else {
                        export.reset();
                    }
                    cx.notify();
                })))
    }
}
