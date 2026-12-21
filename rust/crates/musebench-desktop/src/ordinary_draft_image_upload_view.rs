use super::*;
use crate::{
    code_platform::CodeAssetKind,
    ordinary_code_actor::{DraftFileBinding, DraftImageAttachOutcome, DraftImageAttachTicket},
    platform_runtime::{
        FileGrantCapability, NativeModalUi, Pending, PlatformRuntime, RuntimeReply,
    },
};
use musebench_platform::services::{FilePurpose, PlatformError, PlatformOutcome, PlatformRequest};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{
    fs::File,
    sync::atomic::{AtomicU64, Ordering},
};

static NEXT_OWNER: AtomicU64 = AtomicU64::new(1);
const EPOCH: u64 = 1;

enum Job {
    Modal(DraftFileBinding, NativeModalUi),
    Consume(
        DraftFileBinding,
        FileGrantCapability,
        Pending<Result<File, PlatformError>>,
    ),
    Attach(DraftFileBinding, DraftImageAttachTicket),
}

#[derive(Default)]
pub(super) struct Picker {
    runtime: Option<PlatformRuntime>,
    job: Option<Job>,
    status: Option<&'static str>,
    cancelled: bool,
    close_requested: bool,
}

impl Picker {
    pub(super) fn request_close(&mut self) -> &'static str {
        if self.cancelled || matches!(self.job, Some(Job::Modal(..))) {
            self.close_requested = true;
            "The window will close after you cancel the image picker."
        } else {
            "Finish attaching the image before closing."
        }
    }

    fn finish(&mut self, status: Option<&'static str>) {
        if let Some(runtime) = self.runtime.as_mut() {
            runtime.revoke();
        }
        self.status = status;
    }
}

impl OrdinaryCodeView {
    pub(super) fn draft_image_picker_busy(&self) -> bool {
        self.draft_image_picker.runtime.is_some()
    }

    fn choose_draft_image(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.closing
            || self.actor_stopped
            || self.stale
            || self.pending.is_some()
            || self.draft_image_picker_busy()
            || self.draft_files_busy()
            || self.draft_attachment_removal.is_some()
            || self.dirty()
            || self.retained_draft.is_some()
            || self.input.read(cx).value().as_ref() != self.saved.as_str()
            || self.input.update(cx, |input, cx| {
                input.marked_text_range(window, cx).is_some()
            })
        {
            return;
        }
        let Some((owner, selection, shelf)) = self.attachment_shelf() else {
            return;
        };
        if shelf.draft.as_ref().is_some_and(
            |draft| !matches!(&draft.images, OrdinaryCodeData::Inline(images) if images.len() < 4),
        ) {
            self.draft_image_picker.status =
                Some("This draft already has four images, or its image list is unavailable.");
            return;
        }
        let binding = DraftFileBinding {
            owner: owner.clone(),
            selection: selection.clone(),
            revision: shelf.draft_revision,
        };
        self.close_draft_file_picker();
        self.attachment_review = None;
        self.attachment_detail = None;
        self.draft_image = None;
        let hwnd = match window.window_handle().map(|handle| handle.as_raw()) {
            Ok(RawWindowHandle::Win32(handle)) => handle.hwnd.get() as usize,
            _ => {
                self.draft_image_picker.status = Some("The image file picker is unavailable.");
                return;
            }
        };
        let generation = NEXT_OWNER.fetch_add(1, Ordering::Relaxed);
        let Ok(mut runtime) = PlatformRuntime::new(
            hwnd,
            generation,
            format!("ordinary-draft-image-{generation}"),
        ) else {
            self.draft_image_picker.status = Some("The image file picker is unavailable.");
            return;
        };
        let request = PlatformRequest::PickOpen {
            purpose: FilePurpose::CodeImage,
            filters: CodeAssetKind::Image.filters(),
        };
        match NativeModalUi::begin(&mut runtime, request, EPOCH, window, cx, None) {
            Ok(modal) => {
                self.draft_image_picker.job = Some(Job::Modal(binding, modal));
                self.draft_image_picker.runtime = Some(runtime);
                self.draft_image_picker.status = Some("Choose a PNG, JPEG or WebP image.");
            }
            Err(_) => {
                self.draft_image_picker.runtime = Some(runtime);
                self.draft_image_picker
                    .finish(Some("The image file picker is unavailable."));
            }
        }
    }

    pub(super) fn poll_draft_image_picker(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(job) = self.draft_image_picker.job.take() else {
            let Some(runtime) = self.draft_image_picker.runtime.as_mut() else {
                return false;
            };
            match runtime.poll_closed() {
                Ok(false) => return false,
                Ok(true) => {}
                Err(_) => {
                    self.draft_image_picker.close_requested = false;
                    self.draft_image_picker.status = Some("The image picker closed with an error.")
                }
            }
            self.draft_image_picker.runtime = None;
            let close = self.draft_image_picker.close_requested && self.draft_image_picker.cancelled;
            self.draft_image_picker.close_requested = false;
            self.draft_image_picker.cancelled = false;
            if close {
                self.begin_close(window, cx);
            }
            return true;
        };
        let binding = match &job {
            Job::Modal(binding, _) | Job::Consume(binding, _, _) | Job::Attach(binding, _) => {
                binding
            }
        };
        let current =
            !self.closing && !self.actor_stopped && self.draft_file_binding_current(binding);
        let runtime = self
            .draft_image_picker
            .runtime
            .as_mut()
            .expect("image picker owns its native runtime");
        if !current && runtime.set_document_epoch(EPOCH + 1).is_err() {
            // If advancing the document scope fails, revoke all grants while
            // the outstanding native picker is still drained below.
            runtime.revoke();
        }
        match job {
            Job::Modal(binding, modal) => match modal.request.reply.poll() {
                Ok(None) => {
                    self.draft_image_picker.job = Some(Job::Modal(binding, modal));
                    return false;
                }
                response => {
                    let restored = modal
                        .finish(runtime, if current { EPOCH } else { EPOCH + 1 }, window, cx)
                        .is_ok_and(|completed| completed.current);
                    self.draft_image_picker.cancelled = current
                        && restored
                        && matches!(&response, Ok(Some(PlatformOutcome::Cancelled)));
                    if restored && current {
                        if let Ok(Some(PlatformOutcome::Completed(RuntimeReply::FileGrant(
                            grant,
                        )))) = response
                        {
                            if grant.document_epoch() == EPOCH
                                && grant.purpose() == FilePurpose::CodeImage
                                && grant.is_current()
                            {
                                if let Ok(pending) = runtime.consume_code_image(grant.clone()) {
                                    self.draft_image_picker.job =
                                        Some(Job::Consume(binding, grant, pending));
                                    return true;
                                }
                            }
                        }
                    }
                    self.draft_image_picker.finish(Some(if current {
                        "No image was attached."
                    } else {
                        "The selected draft changed. Choose the image again."
                    }));
                }
            },
            Job::Consume(binding, grant, pending) => match pending.poll() {
                Ok(None) => {
                    self.draft_image_picker.job = Some(Job::Consume(binding, grant, pending));
                    return false;
                }
                Ok(Some(Ok(file))) if current => {
                    match self.actor.attach_draft_image(binding.clone(), file, grant) {
                        Ok(ticket) => {
                            self.draft_image_picker.job = Some(Job::Attach(binding, ticket));
                            self.draft_image_picker.status =
                                Some("Validating and attaching the selected image…");
                        }
                        Err(_) => self
                            .draft_image_picker
                            .finish(Some("The image attachment is unavailable.")),
                    }
                }
                _ => self.draft_image_picker.finish(Some(
                    "The selected image grant expired. Choose the image again.",
                )),
            },
            Job::Attach(binding, ticket) => match ticket.poll() {
                None => {
                    self.draft_image_picker.job = Some(Job::Attach(binding, ticket));
                    return false;
                }
                Some(Ok(DraftImageAttachOutcome::Attached)) => {
                    self.draft_image_picker.finish(None);
                    self.reviewed_shelf = None;
                    self.stale = true;
                    self.status = "Image attached. Reloading the saved draft…".into();
                }
                Some(Ok(DraftImageAttachOutcome::Rejected(message))) => {
                    self.draft_image_picker.finish(Some(message))
                }
                Some(Err(HostError::Rejected)) => self
                    .draft_image_picker
                    .finish(Some("The selected image could not be opened.")),
                Some(Err(_)) => self.draft_image_picker.finish(Some(
                    "The image attachment is unconfirmed. Review the saved draft.",
                )),
            },
        }
        true
    }

    pub(super) fn draft_image_picker_controls(&self, busy: bool, cx: &mut Context<Self>) -> Div {
        let mut controls = div().flex().flex_col().gap_1().child(
            Button::new("ordinary.draft.image.attach")
                .label("Attach image…")
                .disabled(
                    busy || self.attachment_shelf().is_none()
                        || self.dirty()
                        || self.retained_draft.is_some(),
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.choose_draft_image(window, cx);
                    cx.notify();
                })),
        );
        if let Some(status) = self.draft_image_picker.status {
            controls = controls.child(
                div()
                    .id("ordinary.draft.image.attach.status")
                    .role(Role::Status)
                    .aria_label(status)
                    .child(status),
            );
        }
        controls
    }
}
