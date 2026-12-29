use crate::platform_runtime::{NativeModalUi, Pending, PlatformRuntime, RuntimeReply};
use gpui_kit::{App, Window};
use musebench_platform::{
    services::{FileFilter, FilePurpose, PlatformError, PlatformOutcome, PlatformRequest},
    windows_services::{MuseSelectionError, VerifiedGoalNode, VerifiedMuseExecutable},
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(1);
const EPOCH: u64 = 1;

enum Stage<I: SelectedImage> {
    Pick(NativeModalUi),
    Verify(Pending<Result<I, I::VerificationError>>),
}

pub(crate) enum FilePoll<I = VerifiedMuseExecutable> {
    Waiting,
    Verifying,
    Cancelled,
    Failed,
    Ready(I),
}

/// Retain the native window's grant, even after the image check completes.
pub(crate) struct ExecutablePicker<I: SelectedImage> {
    runtime: PlatformRuntime,
    stage: Option<Stage<I>>,
    selection: String,
    failure: &'static str,
}

pub(crate) type MuseImagePicker = ExecutablePicker<VerifiedMuseExecutable>;
pub(crate) type GoalNodePicker = ExecutablePicker<VerifiedGoalNode>;

pub(crate) trait SelectedImage: Sized + Send + 'static {
    const PURPOSE: FilePurpose;
    const LABEL: &'static str;
    const SELECTION_FAILURE: &'static str = "Executable selection could not be verified. Choose the executable again.";
    type VerificationError: Send + 'static;
    fn rejection(error: Self::VerificationError) -> &'static str;
    fn verify(
        runtime: &mut PlatformRuntime,
        grant: crate::platform_runtime::FileGrantCapability,
        selection: String,
    ) -> Result<Pending<Result<Self, Self::VerificationError>>, PlatformError>;
    fn current(&self, selection: &str) -> bool;
}
impl SelectedImage for VerifiedMuseExecutable {
    const PURPOSE: FilePurpose = FilePurpose::MuseExecutable;
    const LABEL: &'static str = "Muse CLI executable";
    const SELECTION_FAILURE: &'static str = "Choose a verified Muse CLI for Windows x64. Version 1.5.5-R11585.1 supports saved chat only.";
    type VerificationError = MuseSelectionError;
    fn rejection(error: MuseSelectionError) -> &'static str {
        match error {
            MuseSelectionError::UnrecognizedSize => "Choose Muse CLI 1.4.14, 1.5.1-R11278.1 or 1.5.5-R11585.1 (saved chat only) for Windows x64.",
            MuseSelectionError::DigestMismatch => "The executable contents do not match the pinned Muse CLI release. Choose an original supported executable.",
            MuseSelectionError::SelectionChanged => "The selection expired or changed. Choose the CLI again.",
            MuseSelectionError::VerificationFailed => "The selected Muse CLI could not be verified. Choose the original Windows x64 executable again.",
        }
    }
    fn verify(
        runtime: &mut PlatformRuntime,
        grant: crate::platform_runtime::FileGrantCapability,
        selection: String,
    ) -> Result<Pending<Result<Self, Self::VerificationError>>, PlatformError> {
        runtime.consume_muse_executable(grant, selection)
    }
    fn current(&self, selection: &str) -> bool {
        self.is_current_for(selection)
    }
}
impl SelectedImage for VerifiedGoalNode {
    const PURPOSE: FilePurpose = FilePurpose::GoalValidationNode;
    const LABEL: &'static str = "Node executable for project validation";
    type VerificationError = PlatformError;
    fn rejection(_: PlatformError) -> &'static str {
        "The selected validation executable could not be verified."
    }
    fn verify(
        runtime: &mut PlatformRuntime,
        grant: crate::platform_runtime::FileGrantCapability,
        selection: String,
    ) -> Result<Pending<Result<Self, PlatformError>>, PlatformError> {
        runtime.consume_goal_node(grant, selection)
    }
    fn current(&self, selection: &str) -> bool {
        self.is_current_for(selection)
    }
}
#[cfg(feature = "standalone")]
impl ExecutablePicker<VerifiedMuseExecutable> {
    /// Called by the native send action. Resolution, retention, hashing and
    /// Authenticode checks all run off the UI thread, with no picker dialog.
    pub(crate) fn begin_installed(selection: &str, window: &mut Window) -> Result<Self, PlatformError> {
        let mut runtime = Self::window_runtime(window)?;
        runtime.set_document_epoch(EPOCH)?;
        let pending = runtime.installed_chat_cli(selection.to_owned())?;
        Ok(Self {
            runtime,
            stage: Some(Stage::Verify(pending)),
            selection: selection.to_owned(),
            failure: "The installed Muse CLI couldn’t be verified. Choose a supported executable.",
        })
    }
}
impl<I: SelectedImage> ExecutablePicker<I> {
    fn window_runtime(window: &mut Window) -> Result<PlatformRuntime, PlatformError> {
        let Ok(RawWindowHandle::Win32(hwnd)) = window.window_handle().map(|w| w.as_raw()) else {
            return Err(PlatformError::Unavailable);
        };
        let generation = NEXT.fetch_add(1, Ordering::Relaxed);
        PlatformRuntime::new(
            hwnd.hwnd.get() as usize,
            generation,
            format!("muse-cli-{generation}"),
        )
    }

    pub(crate) fn begin(
        selection: &str,
        window: &mut Window,
        cx: &mut App,
    ) -> Result<Self, PlatformError> {
        let mut runtime = Self::window_runtime(window)?;
        let request = PlatformRequest::PickOpen {
            purpose: I::PURPOSE,
            filters: vec![FileFilter {
                name: I::LABEL.into(),
                extensions: vec!["exe".into()],
            }],
        };
        let modal = NativeModalUi::begin(&mut runtime, request, EPOCH, window, cx, None)?;
        Ok(Self {
            runtime,
            stage: Some(Stage::Pick(modal)),
            selection: selection.into(),
            failure: I::SELECTION_FAILURE,
        })
    }

    #[cfg(all(test, feature = "standalone", debug_assertions))]
    pub(crate) fn private_window_lifetime(selection: &str, window: &mut Window) -> Self {
        let RawWindowHandle::Win32(hwnd) = raw_window_handle::HasWindowHandle::window_handle(window).unwrap().as_raw() else { panic!("Expected a native Windows window") };
        let generation = NEXT.fetch_add(1, Ordering::Relaxed);
        let runtime = PlatformRuntime::new(hwnd.hwnd.get() as usize, generation, format!("test-window-{generation}")).unwrap();
        Self { runtime, stage: None, selection: selection.into(), failure: "Executable selection could not be verified." }
    }

    pub(crate) fn failure_notice(&self) -> &'static str { self.failure }

    pub(crate) fn revoke(&mut self) {
        let _ = self.runtime.set_document_epoch(EPOCH + 1);
    }

    pub(crate) fn poll(&mut self, current: bool, window: &mut Window, cx: &mut App) -> FilePoll<I> {
        if !current {
            self.failure = "The selection changed. Choose the executable again.";
            self.revoke();
        }
        match self.stage.take() {
            Some(Stage::Pick(dialog)) => {
                let reply = dialog.request.reply.poll();
                if matches!(reply, Ok(None)) {
                    self.stage = Some(Stage::Pick(dialog));
                    return FilePoll::Waiting;
                }
                let epoch = if current { EPOCH } else { EPOCH + 1 };
                if !dialog
                    .finish(&mut self.runtime, epoch, window, cx)
                    .is_ok_and(|done| done.current)
                    || !current
                {
                    return FilePoll::Failed;
                }
                match reply {
                    Ok(Some(PlatformOutcome::Completed(RuntimeReply::FileGrant(grant)))) => {
                        match I::verify(&mut self.runtime, grant, self.selection.clone()) {
                            Ok(ticket) => {
                                self.stage = Some(Stage::Verify(ticket));
                                FilePoll::Verifying
                            }
                            Err(_) => FilePoll::Failed,
                        }
                    }
                    Ok(Some(PlatformOutcome::Cancelled)) => FilePoll::Cancelled,
                    _ => FilePoll::Failed,
                }
            }
            Some(Stage::Verify(ticket)) => match ticket.poll() {
                Ok(None) => {
                    self.stage = Some(Stage::Verify(ticket));
                    FilePoll::Waiting
                }
                Ok(Some(Ok(image))) if current && image.current(&self.selection) => {
                    FilePoll::Ready(image)
                }
                Ok(Some(Err(error))) if current => {
                    self.failure = I::rejection(error);
                    FilePoll::Failed
                }
                Ok(Some(Ok(_))) if current => {
                    self.failure = "The selection expired or changed. Choose the executable again.";
                    FilePoll::Failed
                }
                _ => FilePoll::Failed,
            },
            None => FilePoll::Failed,
        }
    }
}
