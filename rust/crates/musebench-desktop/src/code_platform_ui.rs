//! Named native Code platform actions, polled by its existing GPUI owner.
//! No OS action runs from construction or an automatic retry.
use crate::{
    code_platform::{
        CodeActionBinding, CodeAssetGrant, CodeAssetKind, CodeGeneratedUploadTask, CodeRevokeTask,
        CodeUploadTask,
    },
    host_service::HostHandle,
    native_file_io::FileIoError,
    native_file_service::NativeFileHandle,
    platform_runtime::{
        FileGrantCapability, NativeModalUi, Pending, PlatformRuntime, RuntimeReply,
    },
};
use gpui_kit::{App, Window};
use musebench_core::code_protocol::{CodeMethod, CodeOutcome};
use musebench_platform::services::{PlatformError, PlatformOutcome, PlatformRequest};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{
    fs::File,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc,
    },
};
static NEXT_OWNER: AtomicU64 = AtomicU64::new(1);

enum NativeRuntime {
    Native(PlatformRuntime),
    #[cfg(test)]
    Inert,
}
impl NativeRuntime {
    fn native_mut(&mut self) -> Result<&mut PlatformRuntime, PlatformError> {
        match self {
            Self::Native(runtime) => Ok(runtime),
            #[cfg(test)]
            Self::Inert => Err(PlatformError::Denied),
        }
    }
    fn advance(&mut self, epoch: u64) -> Result<(), PlatformError> {
        match self {
            Self::Native(runtime) => runtime.set_document_epoch(epoch),
            #[cfg(test)]
            Self::Inert => Ok(()),
        }
    }
    fn revoke(&mut self) {
        match self {
            Self::Native(runtime) => runtime.revoke(),
            #[cfg(test)]
            Self::Inert => {}
        }
    }
    fn poll_closed(&mut self) -> Result<bool, PlatformError> {
        match self {
            Self::Native(runtime) => runtime.poll_closed(),
            #[cfg(test)]
            Self::Inert => Ok(true),
        }
    }
}

enum Job {
    Modal(CodeActionBinding, CodeAssetKind, NativeModalUi),
    Consume(
        CodeActionBinding,
        CodeAssetKind,
        Pending<Result<File, PlatformError>>,
        FileGrantCapability,
    ),
    Upload(CodeUploadTask),
    Generated(CodeGeneratedUploadTask),
    Clipboard(CodeActionBinding, Pending<PlatformOutcome<RuntimeReply>>),
    Revoke(CodeRevokeTask),
}
pub enum CodePlatformEvent {
    Asset(CodeAssetGrant),
    Generated(CodeAssetGrant),
    Clipboard(CodeActionBinding, String),
    Released(CodeAssetGrant),
}
pub struct CodePlatformUi {
    runtime: NativeRuntime,
    file_host: NativeFileHandle,
    host: HostHandle,
    hwnd: usize,
    native_generation: u64,
    pub window_id: String,
    pub epoch: u64,
    serial: u64,
    pub action_id: String,
    live: Arc<AtomicBool>,
    job: Option<Job>,
    granted: Option<CodeAssetGrant>,
    source: Option<(String, CodeMethod)>,
    cleanup_due: bool,
    visible: bool,
    closing: bool,
    unknown: bool,
    pub status: String,
}
impl CodePlatformUi {
    pub fn new(host: &HostHandle, window: &Window) -> Result<Self, &'static str> {
        let hwnd = match HasWindowHandle::window_handle(window)
            .map_err(|_| "Native Code window unavailable.")?
            .as_raw()
        {
            RawWindowHandle::Win32(handle) => handle.hwnd.get() as usize,
            _ => return Err("Native Code file actions require Windows."),
        };
        let native_generation = NEXT_OWNER.fetch_add(1, Ordering::Relaxed);
        let window_id = format!("native-code-window-{native_generation}");
        let runtime = PlatformRuntime::new(hwnd, native_generation, window_id.clone())
            .map_err(|_| "Native Code platform service unavailable.")?;
        let file_host = host
            .new_file_channel()
            .map_err(|_| "Native Code file channel unavailable.")?;
        Ok(Self {
            runtime: NativeRuntime::Native(runtime),
            file_host,
            host: host.clone(),
            hwnd,
            native_generation,
            window_id,
            epoch: 0,
            serial: 0,
            action_id: "unissued".into(),
            live: Arc::new(AtomicBool::new(false)),
            job: None,
            granted: None,
            source: None,
            cleanup_due: false,
            visible: true,
            closing: false,
            unknown: false,
            status: "Choose an image or conversation export.".into(),
        })
    }
    pub fn ready(&self) -> bool {
        self.visible
            && !self.closing
            && !self.unknown
            && !self.file_host.unknown()
            && self.job.is_none()
            && self.granted.is_none()
            && self.source.is_none()
            && !self.cleanup_due
    }
    pub fn next_action(&mut self) -> Option<(u64, String)> {
        if !self.ready() {
            return None;
        }
        self.serial = self.serial.checked_add(1)?;
        self.epoch = self.epoch.checked_add(1)?;
        self.action_id = format!("code-action-{}-{}", self.native_generation, self.serial);
        self.live = Arc::new(AtomicBool::new(true));
        Some((self.epoch, self.action_id.clone()))
    }
    pub fn choose(
        &mut self,
        binding: CodeActionBinding,
        kind: CodeAssetKind,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        if !self.ready()
            || binding.document_epoch != self.epoch
            || binding.action_id != self.action_id
            || binding.window_id != self.window_id
            || binding.registration().is_err()
        {
            return false;
        }
        let request = PlatformRequest::PickOpen {
            purpose: kind.platform_purpose(),
            filters: kind.filters(),
        };
        // CodeContext is wholly native. There is no retained browser view here.
        match self.runtime.native_mut().and_then(|runtime| {
            NativeModalUi::begin(runtime, request, self.epoch, window, cx, None)
        }) {
            Ok(modal) => {
                self.job = Some(Job::Modal(binding, kind, modal));
                self.status = "Waiting for the selected file.".into();
                true
            }
            Err(_) => {
                self.status = "Native file picker unavailable; draft retained.".into();
                false
            }
        }
    }
    pub fn stage_generated_image(
        &mut self,
        binding: CodeActionBinding,
        width: u32,
        height: u32,
        bytes: Vec<u8>,
        marks: Vec<musebench_core::code_protocol::CodeDraftSaveParamsImagesItemAnnotationMarksItem>,
    ) -> bool {
        if !self.ready()
            || binding.document_epoch != self.epoch
            || binding.action_id != self.action_id
            || binding.window_id != self.window_id
            || binding.registration().is_err()
        {
            return false;
        }
        match CodeGeneratedUploadTask::start(
            width,
            height,
            bytes,
            marks,
            self.file_host.clone(),
            binding,
            self.live.clone(),
        ) {
            Ok(task) => {
                self.job = Some(Job::Generated(task));
                self.status = "Staging the annotated image for this draft.".into();
                true
            }
            Err(_) => {
                self.status = "Annotated image could not be staged; draft retained.".into();
                false
            }
        }
    }
    pub fn abandon_generated(&mut self) {
        if self.source.is_none() {
            self.invalidate_action();
        }
    }
    pub fn fence_generated_receipt(&mut self) {
        self.unknown();
    }
    pub fn read_clipboard(&mut self, binding: CodeActionBinding) -> bool {
        if !self.ready()
            || binding.document_epoch != self.epoch
            || binding.action_id != self.action_id
            || binding.window_id != self.window_id
            || binding.registration().is_err()
        {
            return false;
        }
        if self.runtime.advance(self.epoch).is_err() {
            self.status = "Native clipboard unavailable; draft retained.".into();
            return false;
        }
        match self
            .runtime
            .native_mut()
            .and_then(|runtime| runtime.request_native(PlatformRequest::ClipboardReadText {}))
        {
            Ok(pending) => {
                self.job = Some(Job::Clipboard(binding, pending));
                self.status = "Reading clipboard text for this draft.".into();
                true
            }
            Err(_) => {
                self.status = "Native clipboard unavailable; draft retained.".into();
                false
            }
        }
    }
    fn binding_current(
        &self,
        captured: &CodeActionBinding,
        current: Option<&CodeActionBinding>,
    ) -> bool {
        self.visible && !self.closing && current.is_some_and(|now| captured.matches(now))
    }
    fn invalidate_action(&mut self) {
        if self.live.swap(false, Ordering::AcqRel) {
            self.epoch = self.epoch.saturating_add(1);
            let _ = self.runtime.advance(self.epoch);
        }
        match &self.job {
            Some(Job::Upload(upload)) => upload.cancel(),
            Some(Job::Generated(upload)) => upload.cancel(),
            _ => {}
        }
        if self.granted.is_some() && self.source.is_none() && !self.unknown {
            self.cleanup_due = true;
        }
    }
    pub fn set_visible(&mut self, visible: bool) {
        if self.visible == visible {
            return;
        }
        self.visible = visible;
        self.epoch = self.epoch.saturating_add(1);
        let _ = self.runtime.advance(self.epoch);
        if !visible {
            self.invalidate_action();
        }
    }
    pub fn admit_source(&mut self, current: Option<&CodeActionBinding>) -> bool {
        // The timer is only a background invalidation aid. Native input can
        // change between timer ticks, so admission checks the actual current
        // composer/input binding synchronously at the callback boundary.
        let current_grant = self.granted.as_ref().is_some_and(|grant| {
            self.binding_current(&grant.binding, current)
                && grant.native_current()
                && self.live.load(Ordering::Acquire)
        });
        if !current_grant {
            self.invalidate_action();
            return false;
        }
        !self.is_unknown() && !self.closing && self.source.is_none()
    }
    pub fn source_started(&mut self, id: String, method: CodeMethod) {
        if self.granted.is_some() && self.source.is_none() {
            self.source = Some((id, method));
        }
    }
    pub fn receipt_accepts_draft(&self, id: &str) -> bool {
        !self
            .source
            .as_ref()
            .is_some_and(|(pending, _)| pending == id)
            || self.visible && !self.closing && self.live.load(Ordering::Acquire)
    }
    pub fn source_receipt(&mut self, id: &str, method: CodeMethod, outcome: &CodeOutcome) {
        if !self
            .source
            .as_ref()
            .is_some_and(|(pending, operation)| pending == id && *operation == method)
        {
            return;
        }
        self.source = None;
        if matches!(outcome, CodeOutcome::Unknown) {
            self.unknown = true;
            self.status =
                "File action outcome unknown. Keep the original draft; do not replay.".into();
            return;
        }
        if method == CodeMethod::CodeImportPrepare && matches!(outcome, CodeOutcome::Applied) {
            self.status =
                "Conversation export staged. Review and confirm within one minute.".into();
        } else if matches!(
            method,
            CodeMethod::CodeImportConfirm | CodeMethod::CodeImportDiscard
        ) && !matches!(outcome, CodeOutcome::Applied)
        {
            // A known terminal rejection has no admitted import effect to
            // preserve. Explicit owned revoke works even after lease expiry;
            // keep the grant until that cleanup receipt confirms release.
            self.cleanup_due = true;
            self.status = "Import was not confirmed. Releasing the unconfirmed preview.".into();
        } else {
            self.cleanup_due = true;
        }
    }
    fn upload_failed(&mut self, error: FileIoError) {
        match upload_failure_message(error) {
            Some(message) => self.status = message.into(),
            None => self.unknown(),
        }
    }
    fn unknown(&mut self) {
        self.unknown = true;
        self.status = "Native file outcome or cleanup is unknown; no automatic retry.".into();
    }
    pub fn is_unknown(&self) -> bool {
        self.unknown || self.file_host.unknown()
    }
    pub fn is_busy(&self) -> bool {
        self.job.is_some() || self.source.is_some() || self.cleanup_due
    }
    pub fn poll(
        &mut self,
        current: Option<&CodeActionBinding>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<CodePlatformEvent> {
        let captured = match &self.job {
            Some(Job::Modal(b, _, _))
            | Some(Job::Consume(b, _, _, _))
            | Some(Job::Clipboard(b, _)) => Some(b),
            Some(Job::Upload(upload)) => Some(upload.binding()),
            Some(Job::Generated(upload)) => Some(upload.binding()),
            _ => self.granted.as_ref().map(|grant| &grant.binding),
        };
        if captured.is_some_and(|b| !self.binding_current(b, current)) {
            self.invalidate_action();
        }
        if self.job.is_none() && self.cleanup_due && self.source.is_none() && !self.is_unknown() {
            match CodeRevokeTask::start(self.file_host.clone()) {
                Ok(task) => {
                    self.job = Some(Job::Revoke(task));
                    self.cleanup_due = false;
                }
                Err(_) => self.unknown(),
            }
        }
        let job = self.job.take()?;
        match job {
            Job::Modal(binding, kind, modal) => match modal.request.reply.poll() {
                Ok(None) => self.job = Some(Job::Modal(binding, kind, modal)),
                response => {
                    let restored = self
                        .runtime
                        .native_mut()
                        .and_then(|runtime| modal.finish(runtime, self.epoch, window, cx))
                        .is_ok_and(|r| r.current);
                    if !restored || !self.binding_current(&binding, current) {
                        self.status = "Selection changed; draft retained.".into();
                        return None;
                    }
                    match response {
                        Ok(Some(PlatformOutcome::Completed(RuntimeReply::FileGrant(grant))))
                            if grant.is_current()
                                && grant.document_epoch() == binding.document_epoch
                                && grant.purpose() == kind.platform_purpose() =>
                        {
                            let consumed = match kind {
                                CodeAssetKind::Image => self
                                    .runtime
                                    .native_mut()
                                    .and_then(|runtime| runtime.consume_code_image(grant.clone())),
                                CodeAssetKind::Conversation => {
                                    self.runtime.native_mut().and_then(|runtime| {
                                        runtime.consume_code_conversation(grant.clone())
                                    })
                                }
                            };
                            match consumed {
                                Ok(pending) => {
                                    self.job = Some(Job::Consume(binding, kind, pending, grant))
                                }
                                Err(_) => {
                                    self.status =
                                        "Selected file grant unavailable; draft retained.".into()
                                }
                            }
                        }
                        Ok(Some(PlatformOutcome::Unknown(_))) => self.unknown(),
                        _ => self.status = "No file attached; draft retained.".into(),
                    }
                }
            },
            Job::Consume(binding, kind, pending, grant) => match pending.poll() {
                Ok(None) => self.job = Some(Job::Consume(binding, kind, pending, grant)),
                Ok(Some(Ok(file))) if self.binding_current(&binding, current) => {
                    match CodeUploadTask::start(
                        file,
                        self.file_host.clone(),
                        binding,
                        kind,
                        self.live.clone(),
                        grant,
                    ) {
                        Ok(task) => {
                            self.job = Some(Job::Upload(task));
                            self.status = "Staging selected file for the original draft.".into();
                        }
                        Err(_) => {
                            self.status =
                                "Selected file could not be staged; draft retained.".into()
                        }
                    }
                }
                _ => self.status = "Selected file no longer belongs to this action.".into(),
            },
            Job::Upload(mut task) => match task.poll() {
                None => self.job = Some(Job::Upload(task)),
                Some(Ok(grant)) => {
                    self.granted = Some(grant.clone());
                    if self.binding_current(&grant.binding, current) && grant.native_current() {
                        self.status = "Selected file staged for this draft.".into();
                        return Some(CodePlatformEvent::Asset(grant));
                    }
                    self.cleanup_due = true;
                    self.status = "Draft changed; staged file will be discarded.".into();
                }
                Some(Err(error)) => self.upload_failed(error),
            },
            Job::Generated(mut task) => match task.poll() {
                None => self.job = Some(Job::Generated(task)),
                Some(Ok(grant)) => {
                    self.granted = Some(grant.clone());
                    if self.binding_current(&grant.binding, current) && grant.native_current() {
                        self.status = "Annotated image staged for this draft.".into();
                        return Some(CodePlatformEvent::Generated(grant));
                    }
                    self.cleanup_due = true;
                    self.status = "Draft changed; annotated image will be discarded.".into();
                }
                Some(Err(FileIoError::Unknown)) => self.unknown(),
                Some(Err(_)) => {
                    self.status = "Image staging cancelled or rejected; draft retained.".into()
                }
            },
            Job::Clipboard(binding, pending) => match pending.poll() {
                Ok(None) => self.job = Some(Job::Clipboard(binding, pending)),
                Ok(Some(PlatformOutcome::Completed(RuntimeReply::Text(text))))
                    if self.binding_current(&binding, current) =>
                {
                    if text.encode_utf16().count() <= 16000 {
                        return Some(CodePlatformEvent::Clipboard(binding, text));
                    }
                    self.status =
                        "Clipboard text exceeds the draft limit; original draft retained.".into();
                }
                _ => {
                    self.status =
                        "Clipboard text unavailable or draft changed; original draft retained."
                            .into()
                }
            },
            Job::Revoke(mut task) => match task.poll() {
                None => self.job = Some(Job::Revoke(task)),
                Some(Ok(())) => {
                    let released = self.granted.take();
                    self.status = "File action complete; staging cleanup confirmed.".into();
                    if let Some(grant) = released {
                        return Some(CodePlatformEvent::Released(grant));
                    }
                }
                Some(Err(_)) => self.unknown(),
            },
        }
        None
    }
    pub fn begin_close(&mut self) {
        if self.closing {
            return;
        }
        self.closing = true;
        self.invalidate_action();
        self.runtime.revoke();
    }
    pub fn close_ready(&mut self) -> bool {
        if !self.closing
            || self.job.is_some()
            || self.source.is_some()
            || self.cleanup_due && !self.is_unknown()
        {
            return false;
        }
        match self.runtime.poll_closed() {
            Ok(closed) => closed,
            Err(_) => {
                self.unknown();
                true
            }
        }
    }
    pub fn resume(&mut self) -> bool {
        if !self.close_ready() || self.is_unknown() {
            return false;
        }
        let runtime =
            match PlatformRuntime::new(self.hwnd, self.native_generation, self.window_id.clone()) {
                Ok(runtime) => runtime,
                Err(_) => return false,
            };
        let file_host = match self.host.new_file_channel() {
            Ok(host) => host,
            Err(_) => return false,
        };
        self.runtime = NativeRuntime::Native(runtime);
        self.file_host = file_host;
        self.closing = false;
        self.granted = None;
        self.epoch = self.epoch.saturating_add(1);
        self.status = "Returned to the original draft.".into();
        true
    }
}

#[cfg(test)]
pub(crate) mod test_support {
    use super::*;
    /// The private source lane and retained grants stay real; only the OS
    /// resource is inert. This cannot issue a picker or clipboard request.
    pub fn empty(host: &HostHandle) -> CodePlatformUi {
        let native_generation = NEXT_OWNER.fetch_add(1, Ordering::Relaxed);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
        let file_host = loop {
            match host.new_file_channel() {
                Ok(channel) => break channel,
                Err(musebench_bridge::HostError::Rejected)
                    if std::time::Instant::now() < deadline =>
                {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                Err(error) => panic!("fixture file-channel admission failed: {error:?}"),
            }
        };
        CodePlatformUi {
            runtime: NativeRuntime::Inert,
            file_host,
            host: host.clone(),
            hwnd: 0,
            native_generation,
            window_id: format!("native-code-test-window-{native_generation}"),
            epoch: 0,
            serial: 0,
            action_id: "unissued".into(),
            live: Arc::new(AtomicBool::new(false)),
            job: None,
            granted: None,
            source: None,
            cleanup_due: false,
            visible: true,
            closing: false,
            unknown: false,
            status: "Owned test file action".into(),
        }
    }
    pub fn file_host(ui: &CodePlatformUi) -> NativeFileHandle {
        ui.file_host.clone()
    }
    pub fn hold(ui: &mut CodePlatformUi, grant: CodeAssetGrant) {
        assert!(ui.live.load(Ordering::Acquire));
        assert_eq!(ui.epoch, grant.binding.document_epoch);
        ui.granted = Some(grant);
    }
    pub fn retains_grant(ui: &CodePlatformUi) -> bool {
        ui.granted.is_some()
    }
}

// An unknown outcome requires the owner's persistent retry fence.
pub(crate) fn upload_failure_message(error: FileIoError) -> Option<&'static str> {
    match error {
        FileIoError::Unavailable => Some("The selected file could not be read or the file service is unavailable. Draft retained."),
        FileIoError::Rejected => Some("The selected file could not be accepted. Check its type and size. Draft retained."),
        FileIoError::Cancelled => Some("File staging cancelled. Draft retained."),
        FileIoError::Unknown => None,
    }
}
