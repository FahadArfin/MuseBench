//! One native HWND lifetime, one STA worker, and host-only retained file handles.
//! Call only from native event handlers. Never expose this owner to WebView IPC.
#[path = "platform_runtime_state.rs"]
mod state;
use musebench_platform::{
    services::{
        FilePurpose, NativeActionContext, PlatformError, PlatformOutcome, PlatformReply,
        PlatformRequest, PlatformService, UnavailableReason,
    },
    windows_services::{
        PlatformWindows, PersonalPinsExportFolder, WorkExportFolder, PreferencesExportFolder, FinanceExportFolder, SitesExportFolder, CodeExportFolder, ProjectDirectory, SiteDirectory, MuseSelectionError, VerifiedMuseExecutable, VerifiedGoalNode, RetainedFiles, SystemWindowsBackend, WindowLifetime, WindowsBackend, ImportedTranscriptDestination, WorkBackupDestination, ProjectRecoveryDestination, DocumentDestination,
    },
};
pub use state::ModalTicket;
use state::{EpochOwner, EpochToken, ReceiveError, ReplyReceiver, ReplySender, RuntimeFence};
use std::{
    fs::File,
    sync::mpsc::{self, SyncSender},
    thread::JoinHandle,
    time::{Duration, Instant},
};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};

pub struct Pending<T: Send + 'static>(ReplyReceiver<T>);
impl<T: Send + 'static> Pending<T> {
    pub fn poll(&self) -> Result<Option<T>, PlatformError> {
        match self.0.poll() {
            Ok(reply) => Ok(reply),
            Err(ReceiveError::Revoked) => Err(PlatformError::Denied),
            Err(ReceiveError::Disconnected) => Err(PlatformError::Unavailable),
        }
    }
}
/// Host-only authority. Cloning never extends epoch, expiry or one-use rights.
/// Never serialize this capability or reveal its internal grant identifier.
#[derive(Clone)]
pub struct FileGrantCapability {
    id: String,
    purpose: FilePurpose,
    epoch: EpochToken,
}
impl FileGrantCapability {
    pub fn purpose(&self) -> FilePurpose {
        self.purpose
    }
    pub fn document_epoch(&self) -> u64 {
        self.epoch.epoch()
    }
    pub fn is_current(&self) -> bool {
        self.epoch.is_current()
    }
}
/// Test-only epoch authority for app-owned held-file fixtures. This does not
/// select a path, create an HWND, or exercise an operating-system picker.
#[cfg(test)]
pub(crate) mod code_test_support {
    use super::*;
    pub fn retained_grant(epoch: u64, purpose: FilePurpose) -> (FileGrantCapability, impl Fn()) {
        assert!(matches!(
            purpose,
            FilePurpose::CodeImage | FilePurpose::CodeConversation
        ));
        let owner = EpochOwner::default();
        assert!(owner.advance(epoch));
        let grant = FileGrantCapability {
            id: "owned-code-test-grant".into(),
            purpose,
            epoch: owner.token(),
        };
        (grant, move || owner.revoke())
    }
}
pub enum RuntimeReply {
    FileGrant(FileGrantCapability),
    WorkSourceGrants(Vec<FileGrantCapability>),
    WorkMediaGrants(Vec<FileGrantCapability>),
    CodeDraftImageGrants(Vec<FileGrantCapability>),
    Text(String),
    Acknowledged,
}
fn bind_reply(
    outcome: PlatformOutcome<PlatformReply>,
    epoch: EpochToken,
) -> PlatformOutcome<RuntimeReply> {
    match outcome {
        PlatformOutcome::Completed(PlatformReply::CodeDraftImageGrants { grant_ids }) => {
            PlatformOutcome::Completed(RuntimeReply::CodeDraftImageGrants(grant_ids.into_iter().map(|id| FileGrantCapability {
                id, purpose: FilePurpose::CodeDraftImages, epoch: epoch.clone(),
            }).collect()))
        }
        PlatformOutcome::Completed(PlatformReply::WorkMediaGrants { grant_ids }) => {
            PlatformOutcome::Completed(RuntimeReply::WorkMediaGrants(grant_ids.into_iter().map(|id| FileGrantCapability {
                id, purpose: FilePurpose::WorkMedia, epoch: epoch.clone(),
            }).collect()))
        }
        PlatformOutcome::Completed(PlatformReply::WorkSourceGrants { grant_ids }) => {
            PlatformOutcome::Completed(RuntimeReply::WorkSourceGrants(grant_ids.into_iter().map(|id| FileGrantCapability {
                id, purpose: FilePurpose::WorkSources, epoch: epoch.clone(),
            }).collect()))
        }
        PlatformOutcome::Completed(PlatformReply::FileGrant { grant_id, purpose }) => {
            PlatformOutcome::Completed(RuntimeReply::FileGrant(FileGrantCapability {
                id: grant_id,
                purpose,
                epoch,
            }))
        }
        PlatformOutcome::Completed(PlatformReply::Text { text }) => {
            PlatformOutcome::Completed(RuntimeReply::Text(text))
        }
        PlatformOutcome::Completed(PlatformReply::Acknowledged) => {
            PlatformOutcome::Completed(RuntimeReply::Acknowledged)
        }
        PlatformOutcome::Cancelled => PlatformOutcome::Cancelled,
        PlatformOutcome::Denied => PlatformOutcome::Denied,
        PlatformOutcome::Unavailable(reason) => PlatformOutcome::Unavailable(reason),
        PlatformOutcome::Unknown(id) => PlatformOutcome::Unknown(id),
    }
}
pub struct ModalRequest {
    pub ticket: ModalTicket,
    pub reply: Pending<PlatformOutcome<RuntimeReply>>,
}
/// UI-owned modal guard. The visibility binding must target one retained view
/// and reject changed document identity, just like the supplied host epoch.
/// Passing None is reserved for a native surface with no retained WebView.
pub type VisibilityBinding=std::rc::Rc<dyn Fn(bool,&mut gpui_kit::Window,&mut gpui_kit::App)->Result<(), &'static str>>;
pub struct NativeModalUi {
    pub request: ModalRequest,
    focus: Option<gpui_kit::FocusHandle>,
    visibility: Option<VisibilityBinding>,
    owner: WindowLifetime,
}
pub struct ModalCompletion {
    pub current: bool,
    pub focus_restored: bool,
}
// A dismissed picker can complete after the user has switched windows or
// focused a different control. Never restore its old focus in those cases.
fn modal_may_restore_focus(visible: bool, active: bool, focus_unclaimed: bool) -> bool {
    visible && active && focus_unclaimed
}

impl NativeModalUi {
    fn matches_owner(window: &gpui_kit::Window, owner: &WindowLifetime) -> bool {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        matches!(HasWindowHandle::window_handle(window).map(|handle| handle.as_raw()),
            Ok(RawWindowHandle::Win32(window)) if owner.owns_window(window.hwnd.get() as usize))
    }

    pub fn begin(
        runtime: &mut PlatformRuntime,
        request: PlatformRequest,
        epoch: u64,
        window: &mut gpui_kit::Window,
        cx: &mut gpui_kit::App,
        visibility: Option<VisibilityBinding>,
    ) -> Result<Self, PlatformError> {
        // Reject a second modal before touching its retained view visibility.
        if !runtime.fence.admits()
            || runtime.fence.pending()
            || !Self::matches_owner(window, &runtime.lifetime)
            || !request.valid()
            || !matches!(
                request,
                PlatformRequest::PickOpen { .. } | PlatformRequest::PickSave { .. }
            )
        {
            return Err(PlatformError::Denied);
        }
        runtime.set_document_epoch(epoch)?;
        let focus = window.focused(cx);
        if let Some(binding) = &visibility {
            binding(false, window, cx).map_err(|_| PlatformError::Unavailable)?;
        }
        match runtime.request_modal(request, epoch) {
            Ok(request) => Ok(Self {
                request,
                focus,
                visibility,
                owner: runtime.lifetime.clone(),
            }),
            Err(error) => {
                if let Some(binding) = &visibility {
                    // No asynchronous operation was admitted. The binding still
                    // validates its captured retained view before restoration.
                    binding(true, window, cx).map_err(|_| PlatformError::Unavailable)?;
                }
                Err(error)
            }
        }
    }
    pub fn finish(
        self,
        runtime: &mut PlatformRuntime,
        current_epoch: u64,
        window: &mut gpui_kit::Window,
        cx: &mut gpui_kit::App,
    ) -> Result<ModalCompletion, PlatformError> {
        if !self.owner.same_owner(&runtime.lifetime) || !Self::matches_owner(window, &self.owner) {
            self.owner.revoke();
            return Err(PlatformError::Denied);
        }
        if !runtime.finish_modal(self.request.ticket, current_epoch) {
            return Ok(ModalCompletion {
                current: false,
                focus_restored: false,
            });
        }
        if let Some(binding) = &self.visibility {
            binding(true, window, cx).map_err(|_| PlatformError::Unavailable)?;
        }
        if let Some(focus) = self.focus {
            // A keyboard or accessibility action may already have chosen a
            // different control between dismissal and this async completion.
            if modal_may_restore_focus(window.is_visible(), window.is_window_active(), window.focused(cx).is_none()) {
                focus.focus(window, cx);
            }
            return Ok(ModalCompletion {
                current: true,
                focus_restored: focus.is_focused(window) && window.is_window_active(),
            });
        }
        Ok(ModalCompletion {
            current: true,
            focus_restored: false,
        })
    }
}
enum Command {
    ConsumeImportedTranscript(FileGrantCapability, ReplySender<Result<ImportedTranscriptDestination, PlatformError>>),
    ConsumeWorkBackup(FileGrantCapability, ReplySender<Result<WorkBackupDestination, PlatformError>>),
    ConsumeDocumentCopy(FileGrantCapability, ReplySender<Result<DocumentDestination, PlatformError>>),
    ConsumeProjectRecovery(FileGrantCapability, ReplySender<Result<ProjectRecoveryDestination, PlatformError>>),
    Request(
        EpochToken,
        NativeActionContext,
        PlatformRequest,
        ReplySender<PlatformOutcome<RuntimeReply>>,
    ),
    ConsumeMuse(FileGrantCapability, String, ReplySender<Result<VerifiedMuseExecutable, MuseSelectionError>>),
    #[cfg(feature = "standalone")]
    InstalledChatCli(EpochToken, String, ReplySender<Result<VerifiedMuseExecutable, MuseSelectionError>>),
    ConsumeGoalNode(FileGrantCapability, String, ReplySender<Result<VerifiedGoalNode, PlatformError>>),
    ConsumePreferencesFolder(FileGrantCapability, ReplySender<Result<PreferencesExportFolder, PlatformError>>),
    ConsumePersonalPinsExportFolder(FileGrantCapability, ReplySender<Result<PersonalPinsExportFolder, PlatformError>>),
    ConsumeWorkExportFolder(FileGrantCapability, ReplySender<Result<WorkExportFolder, PlatformError>>),
    ConsumeFinanceExportFolder(FileGrantCapability, ReplySender<Result<FinanceExportFolder, PlatformError>>),
    ConsumeSitesExportFolder(FileGrantCapability, ReplySender<Result<SitesExportFolder, PlatformError>>),
    ConsumeCodeExportFolder(FileGrantCapability, ReplySender<Result<CodeExportFolder, PlatformError>>),
    ConsumeSiteFolder(FileGrantCapability, ReplySender<Result<SiteDirectory, PlatformError>>),
    ConsumeProject(FileGrantCapability, ReplySender<Result<ProjectDirectory, PlatformError>>),
    Consume(
        FileGrantCapability,
        FilePurpose,
        ReplySender<Result<File, PlatformError>>,
    ),
}
// Production and regression tests share the command/service loop. Tests replace
// only the OS picker boundary and synchronize its pre-receive scheduling point.
fn run_worker<B: WindowsBackend>(
    generation: u64,
    backend: B,
    scope: EpochOwner,
    owner: String,
    receiver: mpsc::Receiver<Command>,
    initialized: bool,
    #[cfg(test)] mut before_receive: impl FnMut(),
) {
    let files = RetainedFiles::new();
    let start = Instant::now();
    let grants =
        files.grant_store(move || start.elapsed().as_millis().min(u64::MAX as u128) as u64);
    let mut service = PlatformService::new(
        generation,
        PlatformWindows::new(backend, files.clone()),
        grants,
    );
    let mut worker_epoch = scope.epoch();
    loop {
        // Capture the reconciled epoch once; never mark a newer epoch as
        // purged if it advanced while retained handles were being revoked.
        let observed = scope.token();
        if observed.epoch() != worker_epoch || !observed.is_current() {
            files.revoke_owner(service.grants_mut(), &owner);
            worker_epoch = observed.epoch();
        }
        let _ = files.len();
        #[cfg(test)]
        before_receive();
        let command = match receiver.recv_timeout(Duration::from_millis(100)) {
            Ok(command) => command,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if scope.revoked() {
                    break;
                }
                continue;
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        };
        // Capture the reconciled epoch once; never mark a newer epoch as
        // purged if it advanced while retained handles were being revoked.
        let observed = scope.token();
        if observed.epoch() != worker_epoch || !observed.is_current() {
            files.revoke_owner(service.grants_mut(), &owner);
            worker_epoch = observed.epoch();
        }
        match command {
            Command::Request(epoch, context, request, reply) => {
                let outcome = if !scope.is_current(&epoch) {
                    PlatformOutcome::Denied
                } else if !initialized {
                    PlatformOutcome::Unavailable(UnavailableReason::CapabilityUnavailable)
                } else {
                    service.request(context, request)
                };
                if !scope.is_current(&epoch) {
                    files.revoke_owner(service.grants_mut(), &owner);
                }
                // Publication checks the same owner lock as epoch changes
                // and synchronously drops any stale result.
                reply.complete(bind_reply(outcome, epoch));
            }
            Command::ConsumeMuse(grant, selection, reply) => {
                let result = if initialized && scope.is_current(&grant.epoch) && grant.purpose == FilePurpose::MuseExecutable {
                    files.consume_muse_executable(service.grants_mut(), &owner, &grant.id, selection, move || grant.epoch.is_current())
                } else { Err(MuseSelectionError::VerificationFailed) };
                reply.complete(result);
            }
            #[cfg(feature = "standalone")]
            Command::InstalledChatCli(epoch, selection, reply) => {
                let result = if initialized && scope.is_current(&epoch) {
                    files.consume_installed_chat_cli(
                        service.grants_mut(), &owner, selection, move || epoch.is_current(),
                    )
                } else {
                    Err(MuseSelectionError::SelectionChanged)
                };
                reply.complete(result);
            }
            Command::ConsumeGoalNode(grant, selection, reply) => {
                let result = if initialized && scope.is_current(&grant.epoch) && grant.purpose == FilePurpose::GoalValidationNode {
                    files.consume_goal_node(service.grants_mut(), &owner, &grant.id, selection, move || grant.epoch.is_current())
                } else { Err(PlatformError::Denied) };
                reply.complete(result);
            }
            Command::ConsumePreferencesFolder(grant, reply) => {
                let result = if initialized && scope.is_current(&grant.epoch) && grant.purpose == FilePurpose::PreferencesExportFolder {
                    files.consume_preferences_export_folder(service.grants_mut(), &owner, &grant.id)
                } else { Err(PlatformError::Denied) };
                reply.complete(result);
            }
            Command::ConsumePersonalPinsExportFolder(grant, reply) => {
                let result = if initialized && scope.is_current(&grant.epoch) && grant.purpose == FilePurpose::PersonalPinsExportFolder {
                    files.consume_personal_pins_export_folder(service.grants_mut(), &owner, &grant.id)
                } else { Err(PlatformError::Denied) };
                reply.complete(result);
            }
            Command::ConsumeWorkExportFolder(grant, reply) => {
                let result = if initialized && scope.is_current(&grant.epoch) && grant.purpose == FilePurpose::WorkExportFolder {
                    files.consume_work_export_folder(service.grants_mut(), &owner, &grant.id)
                } else { Err(PlatformError::Denied) };
                reply.complete(result);
            }
            Command::ConsumeFinanceExportFolder(grant, reply) => {
                let result = if initialized && scope.is_current(&grant.epoch) && grant.purpose == FilePurpose::FinanceExportFolder {
                    files.consume_finance_export_folder(service.grants_mut(), &owner, &grant.id)
                } else { Err(PlatformError::Denied) };
                reply.complete(result);
            }
            Command::ConsumeSitesExportFolder(grant, reply) => {
                let result = if initialized && scope.is_current(&grant.epoch) && grant.purpose == FilePurpose::SitesExportFolder {
                    files.consume_sites_export_folder(service.grants_mut(), &owner, &grant.id)
                } else { Err(PlatformError::Denied) };
                reply.complete(result);
            }
            Command::ConsumeCodeExportFolder(grant, reply) => {
                let result = if initialized && scope.is_current(&grant.epoch) && grant.purpose == FilePurpose::CodeExportFolder {
                    files.consume_code_export_folder(service.grants_mut(), &owner, &grant.id)
                } else { Err(PlatformError::Denied) };
                reply.complete(result);
            }
            Command::ConsumeSiteFolder(grant, reply) => {
                let result=if initialized && scope.is_current(&grant.epoch) && grant.purpose==FilePurpose::SiteFolder {files.consume_site_folder(service.grants_mut(),&owner,&grant.id)} else {Err(PlatformError::Denied)};
                reply.complete(result);
            }
            Command::ConsumeProject(grant, reply) => {
                let result=if initialized && scope.is_current(&grant.epoch) && grant.purpose==FilePurpose::ProjectOpen {files.consume_project_directory(service.grants_mut(),&owner,&grant.id)} else {Err(PlatformError::Denied)};
                reply.complete(result);
            }
            Command::ConsumeImportedTranscript(grant, reply) => {
                let result = if initialized && scope.is_current(&grant.epoch) && grant.purpose == FilePurpose::ImportedTranscript {
                    files.consume_imported_transcript(service.grants_mut(), &owner, &grant.id)
                } else { Err(PlatformError::Denied) };
                reply.complete(result);
            }
            Command::ConsumeWorkBackup(grant, reply) => {
                let result = if initialized && scope.is_current(&grant.epoch) && grant.purpose == FilePurpose::WorkBackupCopy {
                    files.consume_work_backup_copy(service.grants_mut(), &owner, &grant.id)
                } else { Err(PlatformError::Denied) };
                reply.complete(result);
            }
            Command::ConsumeDocumentCopy(grant, reply) => {
                let result=if initialized && scope.is_current(&grant.epoch) && grant.purpose == FilePurpose::DocumentCopy {
                    files.consume_document_copy(service.grants_mut(),&owner,&grant.id)
                } else {Err(PlatformError::Denied)};
                reply.complete(result);
            }
            Command::ConsumeProjectRecovery(grant, reply) => {
                let result=if initialized && scope.is_current(&grant.epoch) && grant.purpose == FilePurpose::ProjectRecoveryCopy {
                    files.consume_project_recovery_copy(service.grants_mut(),&owner,&grant.id)
                } else {Err(PlatformError::Denied)};
                reply.complete(result);
            }
            Command::Consume(grant, purpose, reply) => {
                let result =
                    if initialized && scope.is_current(&grant.epoch) && grant.purpose == purpose {
                        files.consume_file(service.grants_mut(), &owner, &grant.id, purpose)
                    } else {
                        Err(PlatformError::Denied)
                    };
                reply.complete(result);
            }
        }
    }
    files.revoke_owner(service.grants_mut(), &owner);
}

/// Not Clone: a single window owner must revoke this before native destruction.
pub struct PlatformRuntime {
    generation: u64,
    owner: String,
    serial: u64,
    sender: Option<SyncSender<Command>>,
    worker: Option<JoinHandle<()>>,
    lifetime: WindowLifetime,
    scope: EpochOwner,
    fence: RuntimeFence,
    worker_panicked: bool,
}
impl PlatformRuntime {
    pub fn new(hwnd: usize, generation: u64, owner: String) -> Result<Self, PlatformError> {
        if generation == 0 || generation > 9_007_199_254_740_991 {
            return Err(PlatformError::Denied);
        }
        let backend = SystemWindowsBackend::new(hwnd, generation, owner.clone())?;
        let lifetime = backend.lifetime();
        let scope = EpochOwner::default();
        let worker_scope = scope.clone();
        let worker_owner = owner.clone();
        let (sender, receiver) = mpsc::sync_channel(8);
        let worker = std::thread::Builder::new()
            .name("musebench-native-platform-sta".into())
            .spawn(move || {
                let initialized = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
                struct Apartment(bool);
                impl Drop for Apartment {
                    fn drop(&mut self) {
                        if self.0 {
                            unsafe {
                                CoUninitialize();
                            }
                        }
                    }
                }
                let _apartment = Apartment(initialized);
                run_worker(
                    generation,
                    backend,
                    worker_scope,
                    worker_owner,
                    receiver,
                    initialized,
                    #[cfg(test)]
                    || {},
                );
            })
            .map_err(|_| PlatformError::Unavailable)?;
        Ok(Self {
            generation,
            owner,
            serial: 0,
            sender: Some(sender),
            worker: Some(worker),
            lifetime,
            scope,
            fence: RuntimeFence::default(),
            worker_panicked: false,
        })
    }
    fn dispatch(
        &mut self,
        request: PlatformRequest,
    ) -> Result<Pending<PlatformOutcome<RuntimeReply>>, PlatformError> {
        if !self.fence.admits() || !request.valid() {
            return Err(PlatformError::Denied);
        }
        self.serial = self.serial.checked_add(1).ok_or(PlatformError::Denied)?;
        let context = NativeActionContext {
            generation: self.generation,
            window_id: self.owner.clone(),
            action_id: format!("native-{}", self.serial),
        };
        let epoch = self.scope.token();
        if matches!(request, PlatformRequest::PickOpen { .. } | PlatformRequest::PickSave { .. }) {
            self.lifetime.track_picker(&context.action_id)?;
        }
        let (tx, rx) = self.scope.reply(&epoch).ok_or(PlatformError::Unavailable)?;
        self.sender
            .as_ref()
            .ok_or(PlatformError::Denied)?
            .try_send(Command::Request(epoch, context, request, tx))
            .map_err(|_| PlatformError::Unavailable)?;
        Ok(Pending(rx))
    }
    pub fn request_native(
        &mut self,
        request: PlatformRequest,
    ) -> Result<Pending<PlatformOutcome<RuntimeReply>>, PlatformError> {
        // No microphone capability is granted by this native owner. Stop/cancel
        // also cannot claim cleanup of a helper this owner did not launch.
        if matches!(request, PlatformRequest::Dictation { .. }) {
            return Err(PlatformError::Denied);
        }
        if matches!(
            request,
            PlatformRequest::PickOpen { .. } | PlatformRequest::PickSave { .. }
        ) || self.fence.pending()
        {
            return Err(PlatformError::Denied);
        }
        self.dispatch(request)
    }
    /// Native caller first hides retained WebViews, captures FocusHandle, and pins
    /// its current document epoch. A page-supplied epoch is never accepted here.
    pub fn request_modal(
        &mut self,
        request: PlatformRequest,
        epoch: u64,
    ) -> Result<ModalRequest, PlatformError> {
        if !matches!(
            request,
            PlatformRequest::PickOpen { .. } | PlatformRequest::PickSave { .. }
        ) {
            return Err(PlatformError::Denied);
        }
        self.set_document_epoch(epoch)?;
        let ticket = self.fence.begin(epoch).ok_or(PlatformError::Denied)?;
        match self.dispatch(request) {
            Ok(reply) => Ok(ModalRequest { ticket, reply }),
            Err(error) => {
                self.fence.finish(ticket, epoch);
                Err(error)
            }
        }
    }
    /// True authorizes restoration of the caller's retained view and saved focus.
    /// False means the view navigated, closed, or this completion was replayed.
    pub fn finish_modal(&mut self, ticket: ModalTicket, current_epoch: u64) -> bool {
        if self.set_document_epoch(current_epoch).is_err() {
            return false;
        }
        self.fence.finish(ticket, current_epoch)
    }
    fn consume(
        &self,
        grant: FileGrantCapability,
        purpose: FilePurpose,
    ) -> Result<Pending<Result<File, PlatformError>>, PlatformError> {
        if !self.fence.admits() || grant.purpose != purpose || !self.scope.is_current(&grant.epoch)
        {
            return Err(PlatformError::Denied);
        }
        let (tx, rx) = self
            .scope
            .reply(&grant.epoch)
            .ok_or(PlatformError::Denied)?;
        self.sender
            .as_ref()
            .ok_or(PlatformError::Denied)?
            .try_send(Command::Consume(grant, purpose, tx))
            .map_err(|_| PlatformError::Unavailable)?;
        Ok(Pending(rx))
    }
    // Explicit domain handoffs return original OS handles, never authority from a
    // page-provided path, content buffer, or a generic file/script RPC.
    pub fn consume_document_copy(&self, grant: FileGrantCapability) -> Result<Pending<Result<DocumentDestination, PlatformError>>, PlatformError> {
        if !self.fence.admits() || grant.purpose != FilePurpose::DocumentCopy || !self.scope.is_current(&grant.epoch) { return Err(PlatformError::Denied); }
        let (tx,rx)=self.scope.reply(&grant.epoch).ok_or(PlatformError::Denied)?;
        self.sender.as_ref().ok_or(PlatformError::Denied)?.try_send(Command::ConsumeDocumentCopy(grant,tx)).map_err(|_|PlatformError::Unavailable)?;
        Ok(Pending(rx))
    }
    pub fn consume_document_preview(&self, grant: FileGrantCapability) -> Result<Pending<Result<std::fs::File, PlatformError>>, PlatformError> {
        self.consume(grant, FilePurpose::DocumentPreview)
    }
    pub fn consume_site_image(&self, grant: FileGrantCapability) -> Result<Pending<Result<File, PlatformError>>, PlatformError> {
        self.consume(grant, FilePurpose::SiteImageImport)
    }
    pub fn consume_site_font(&self, grant: FileGrantCapability) -> Result<Pending<Result<File, PlatformError>>, PlatformError> {
        self.consume(grant, FilePurpose::SiteFontImport)
    }
    pub fn consume_work_source(&self, grant: FileGrantCapability) -> Result<Pending<Result<File, PlatformError>>, PlatformError> {
        self.consume(grant, FilePurpose::WorkSources)
    }
    pub fn consume_work_media(&self, grant: FileGrantCapability) -> Result<Pending<Result<File, PlatformError>>, PlatformError> {
        self.consume(grant, FilePurpose::WorkMedia)
    }
    pub fn consume_work_import(
        &self,
        grant: FileGrantCapability,
    ) -> Result<Pending<Result<File, PlatformError>>, PlatformError> {
        self.consume(grant, FilePurpose::WorkImport)
    }
    pub fn consume_code_transcript(&self, grant: FileGrantCapability) -> Result<Pending<Result<File, PlatformError>>, PlatformError> {
        self.consume(grant, FilePurpose::CodeTranscript)
    }
    pub fn consume_code_filtered_transcript(&self, grant: FileGrantCapability) -> Result<Pending<Result<File, PlatformError>>, PlatformError> {
        self.consume(grant, FilePurpose::CodeFilteredTranscript)
    }
    pub fn consume_project_text_copy(&self, grant: FileGrantCapability) -> Result<Pending<Result<File, PlatformError>>, PlatformError> {
        self.consume(grant, FilePurpose::ProjectTextCopy)
    }
    pub fn consume_code_terminal_output(&self, grant: FileGrantCapability) -> Result<Pending<Result<File, PlatformError>>, PlatformError> {
        self.consume(grant, FilePurpose::CodeTerminalOutput)
    }
    pub fn consume_imported_transcript(&self, grant: FileGrantCapability) -> Result<Pending<Result<ImportedTranscriptDestination, PlatformError>>, PlatformError> {
        if !self.fence.admits() || grant.purpose != FilePurpose::ImportedTranscript || !self.scope.is_current(&grant.epoch) { return Err(PlatformError::Denied); }
        let (tx, rx) = self.scope.reply(&grant.epoch).ok_or(PlatformError::Denied)?;
        self.sender.as_ref().ok_or(PlatformError::Denied)?.try_send(Command::ConsumeImportedTranscript(grant, tx)).map_err(|_| PlatformError::Unavailable)?;
        Ok(Pending(rx))
    }
    pub fn consume_work_backup(&self, grant: FileGrantCapability) -> Result<Pending<Result<WorkBackupDestination, PlatformError>>, PlatformError> {
        if !self.fence.admits() || grant.purpose != FilePurpose::WorkBackupCopy || !self.scope.is_current(&grant.epoch) { return Err(PlatformError::Denied); }
        let (tx,rx)=self.scope.reply(&grant.epoch).ok_or(PlatformError::Denied)?;
        self.sender.as_ref().ok_or(PlatformError::Denied)?.try_send(Command::ConsumeWorkBackup(grant,tx)).map_err(|_|PlatformError::Unavailable)?;
        Ok(Pending(rx))
    }
    pub fn consume_project_recovery(&self, grant: FileGrantCapability) -> Result<Pending<Result<ProjectRecoveryDestination, PlatformError>>, PlatformError> {
        if !self.fence.admits() || grant.purpose != FilePurpose::ProjectRecoveryCopy || !self.scope.is_current(&grant.epoch) { return Err(PlatformError::Denied); }
        let (tx,rx)=self.scope.reply(&grant.epoch).ok_or(PlatformError::Denied)?;
        self.sender.as_ref().ok_or(PlatformError::Denied)?.try_send(Command::ConsumeProjectRecovery(grant,tx)).map_err(|_|PlatformError::Unavailable)?;
        Ok(Pending(rx))
    }
    pub fn consume_spaces_content_import(
        &self, grant: FileGrantCapability,
    ) -> Result<Pending<Result<File, PlatformError>>, PlatformError> {
        self.consume(grant, FilePurpose::SpacesContentImport)
    }
    pub fn consume_personal_pins_import(
        &self, grant: FileGrantCapability,
    ) -> Result<Pending<Result<File, PlatformError>>, PlatformError> {
        self.consume(grant, FilePurpose::PersonalPinsImport)
    }
    pub fn consume_spaces_content_export(
        &self, grant: FileGrantCapability,
    ) -> Result<Pending<Result<File, PlatformError>>, PlatformError> {
        self.consume(grant, FilePurpose::SpacesContentExport)
    }
    pub fn consume_work_recovery_export(
        &self,
        grant: FileGrantCapability,
    ) -> Result<Pending<Result<File, PlatformError>>, PlatformError> {
        self.consume(grant, FilePurpose::WorkRecoveryExport)
    }
    pub fn consume_work_export(
        &self,
        grant: FileGrantCapability,
    ) -> Result<Pending<Result<File, PlatformError>>, PlatformError> {
        self.consume(grant, FilePurpose::WorkExport)
    }
    pub fn consume_finance_csv(
        &self,
        grant: FileGrantCapability,
    ) -> Result<Pending<Result<File, PlatformError>>, PlatformError> {
        self.consume(grant, FilePurpose::FinanceCsv)
    }
    pub fn consume_code_draft_image(
        &self,
        grant: FileGrantCapability,
    ) -> Result<Pending<Result<File, PlatformError>>, PlatformError> {
        self.consume(grant, FilePurpose::CodeDraftImages)
    }
    pub fn consume_code_image(
        &self,
        grant: FileGrantCapability,
    ) -> Result<Pending<Result<File, PlatformError>>, PlatformError> {
        self.consume(grant, FilePurpose::CodeImage)
    }
    pub fn consume_project_context(
        &self, grant:FileGrantCapability,
    )->Result<Pending<Result<File,PlatformError>>,PlatformError>{
        self.consume(grant,FilePurpose::ProjectContext)
    }
    pub fn consume_code_conversation(
        &self,
        grant: FileGrantCapability,
    ) -> Result<Pending<Result<File, PlatformError>>, PlatformError> {
        self.consume(grant, FilePurpose::CodeConversation)
    }
    #[allow(
        dead_code,
        reason = "Retained Personal file grant consumer; Personal picker integration remains unaccepted"
    )]
    pub fn consume_personal_project(
        &self,
        grant: FileGrantCapability,
    ) -> Result<Pending<Result<File, PlatformError>>, PlatformError> {
        self.consume(grant, FilePurpose::ProjectOpen)
    }
    #[cfg(feature = "standalone")]
    pub(crate) fn installed_chat_cli(
        &self,
        selection: String,
    ) -> Result<Pending<Result<VerifiedMuseExecutable, MuseSelectionError>>, PlatformError> {
        if !self.fence.admits() || self.fence.pending() {
            return Err(PlatformError::Denied);
        }
        let epoch = self.scope.token();
        let (tx, rx) = self.scope.reply(&epoch).ok_or(PlatformError::Denied)?;
        self.sender.as_ref().ok_or(PlatformError::Denied)?
            .try_send(Command::InstalledChatCli(epoch, selection, tx))
            .map_err(|_| PlatformError::Unavailable)?;
        Ok(Pending(rx))
    }
    pub fn consume_muse_executable(&self, grant: FileGrantCapability, selection: String) -> Result<Pending<Result<VerifiedMuseExecutable,MuseSelectionError>>,PlatformError> {
        if !self.fence.admits() || grant.purpose != FilePurpose::MuseExecutable || !self.scope.is_current(&grant.epoch) {return Err(PlatformError::Denied);}
        let (tx,rx)=self.scope.reply(&grant.epoch).ok_or(PlatformError::Denied)?;
        self.sender.as_ref().ok_or(PlatformError::Denied)?.try_send(Command::ConsumeMuse(grant,selection,tx)).map_err(|_|PlatformError::Unavailable)?;
        Ok(Pending(rx))
    }
    pub fn consume_goal_node(&self, grant: FileGrantCapability, selection: String) -> Result<Pending<Result<VerifiedGoalNode,PlatformError>>,PlatformError> {
        if !self.fence.admits() || grant.purpose != FilePurpose::GoalValidationNode || !self.scope.is_current(&grant.epoch) {return Err(PlatformError::Denied);}
        let (tx,rx)=self.scope.reply(&grant.epoch).ok_or(PlatformError::Denied)?;
        self.sender.as_ref().ok_or(PlatformError::Denied)?.try_send(Command::ConsumeGoalNode(grant,selection,tx)).map_err(|_|PlatformError::Unavailable)?;
        Ok(Pending(rx))
    }
    pub fn consume_preferences_folder(&self, grant: FileGrantCapability) -> Result<Pending<Result<PreferencesExportFolder, PlatformError>>, PlatformError> {
        if !self.fence.admits() || grant.purpose != FilePurpose::PreferencesExportFolder || !self.scope.is_current(&grant.epoch) { return Err(PlatformError::Denied); }
        let (tx, rx) = self.scope.reply(&grant.epoch).ok_or(PlatformError::Denied)?;
        self.sender.as_ref().ok_or(PlatformError::Denied)?.try_send(Command::ConsumePreferencesFolder(grant, tx)).map_err(|_|PlatformError::Unavailable)?;
        Ok(Pending(rx))
    }
    pub fn consume_personal_pins_export_folder(&self, grant: FileGrantCapability) -> Result<Pending<Result<PersonalPinsExportFolder, PlatformError>>, PlatformError> {
        if !self.fence.admits() || grant.purpose != FilePurpose::PersonalPinsExportFolder || !self.scope.is_current(&grant.epoch) { return Err(PlatformError::Denied); }
        let (tx, rx) = self.scope.reply(&grant.epoch).ok_or(PlatformError::Denied)?;
        self.sender.as_ref().ok_or(PlatformError::Denied)?.try_send(Command::ConsumePersonalPinsExportFolder(grant, tx)).map_err(|_|PlatformError::Unavailable)?;
        Ok(Pending(rx))
    }
    pub fn consume_work_export_folder(&self, grant: FileGrantCapability) -> Result<Pending<Result<WorkExportFolder, PlatformError>>, PlatformError> {
        if !self.fence.admits() || grant.purpose != FilePurpose::WorkExportFolder || !self.scope.is_current(&grant.epoch) { return Err(PlatformError::Denied); }
        let (tx, rx) = self.scope.reply(&grant.epoch).ok_or(PlatformError::Denied)?;
        self.sender.as_ref().ok_or(PlatformError::Denied)?.try_send(Command::ConsumeWorkExportFolder(grant, tx)).map_err(|_|PlatformError::Unavailable)?;
        Ok(Pending(rx))
    }
    pub fn consume_finance_export_folder(&self, grant: FileGrantCapability) -> Result<Pending<Result<FinanceExportFolder, PlatformError>>, PlatformError> {
        if !self.fence.admits() || grant.purpose != FilePurpose::FinanceExportFolder || !self.scope.is_current(&grant.epoch) { return Err(PlatformError::Denied); }
        let (tx, rx) = self.scope.reply(&grant.epoch).ok_or(PlatformError::Denied)?;
        self.sender.as_ref().ok_or(PlatformError::Denied)?.try_send(Command::ConsumeFinanceExportFolder(grant, tx)).map_err(|_|PlatformError::Unavailable)?;
        Ok(Pending(rx))
    }
    pub fn consume_sites_export_folder(&self, grant: FileGrantCapability) -> Result<Pending<Result<SitesExportFolder, PlatformError>>, PlatformError> {
        if !self.fence.admits() || grant.purpose != FilePurpose::SitesExportFolder || !self.scope.is_current(&grant.epoch) { return Err(PlatformError::Denied); }
        let (tx, rx) = self.scope.reply(&grant.epoch).ok_or(PlatformError::Denied)?;
        self.sender.as_ref().ok_or(PlatformError::Denied)?.try_send(Command::ConsumeSitesExportFolder(grant, tx)).map_err(|_|PlatformError::Unavailable)?;
        Ok(Pending(rx))
    }
    pub fn consume_code_export_folder(&self, grant: FileGrantCapability) -> Result<Pending<Result<CodeExportFolder, PlatformError>>, PlatformError> {
        if !self.fence.admits() || grant.purpose != FilePurpose::CodeExportFolder || !self.scope.is_current(&grant.epoch) { return Err(PlatformError::Denied); }
        let (tx, rx) = self.scope.reply(&grant.epoch).ok_or(PlatformError::Denied)?;
        self.sender.as_ref().ok_or(PlatformError::Denied)?.try_send(Command::ConsumeCodeExportFolder(grant, tx)).map_err(|_|PlatformError::Unavailable)?;
        Ok(Pending(rx))
    }
    pub fn consume_site_folder(&self, grant:FileGrantCapability)->Result<Pending<Result<SiteDirectory,PlatformError>>,PlatformError>{
        if !self.fence.admits() || grant.purpose!=FilePurpose::SiteFolder || !self.scope.is_current(&grant.epoch) {return Err(PlatformError::Denied);}
        let (tx,rx)=self.scope.reply(&grant.epoch).ok_or(PlatformError::Denied)?;
        self.sender.as_ref().ok_or(PlatformError::Denied)?.try_send(Command::ConsumeSiteFolder(grant,tx)).map_err(|_|PlatformError::Unavailable)?;
        Ok(Pending(rx))
    }
    pub fn consume_code_project_directory(&self, grant:FileGrantCapability)->Result<Pending<Result<ProjectDirectory,PlatformError>>,PlatformError>{
        if !self.fence.admits() || grant.purpose!=FilePurpose::ProjectOpen || !self.scope.is_current(&grant.epoch) {return Err(PlatformError::Denied);}
        let (tx,rx)=self.scope.reply(&grant.epoch).ok_or(PlatformError::Denied)?;
        self.sender.as_ref().ok_or(PlatformError::Denied)?.try_send(Command::ConsumeProject(grant,tx)).map_err(|_|PlatformError::Unavailable)?;
        Ok(Pending(rx))
    }
    /// Native document owner must advance this on navigation/replacement/visibility
    /// lifetime changes. Never accept an epoch value from a page. Unclaimed replies
    /// are reclaimed synchronously; the worker invalidates retained grants next turn.
    pub fn set_document_epoch(&mut self, epoch: u64) -> Result<(), PlatformError> {
        let changed = self.scope.epoch() != epoch;
        if self.scope.advance(epoch) {
            if changed && self.fence.pending() {
                self.lifetime.cancel_picker();
            }
            Ok(())
        } else {
            Err(PlatformError::Denied)
        }
    }
    pub fn revoke(&mut self) {
        self.fence.revoke();
        self.scope.revoke();
        self.lifetime.revoke();
        self.sender.take();
    }
    /// Nonblocking close poll. Active native dialogs must return before true.
    /// Never destroy/reuse the HWND while this returns false.
    pub fn poll_closed(&mut self) -> Result<bool, PlatformError> {
        if self.fence.admits() {
            return Ok(false);
        }
        if self
            .worker
            .as_ref()
            .is_some_and(|worker| !worker.is_finished())
        {
            return Ok(false);
        }
        if let Some(worker) = self.worker.take() {
            self.worker_panicked = worker.join().is_err();
        }
        if self.worker_panicked {
            Err(PlatformError::Unavailable)
        } else {
            Ok(true)
        }
    }
}
impl Drop for PlatformRuntime {
    fn drop(&mut self) {
        self.revoke();
    }
}

#[cfg(test)]
mod tests {
    #[::core::prelude::v1::test]
    fn picker_focus_return_requires_visible_active_unclaimed_window() {
        assert!(super::modal_may_restore_focus(true, true, true));
        assert!(!super::modal_may_restore_focus(false, true, true));
        assert!(!super::modal_may_restore_focus(true, false, true));
        assert!(!super::modal_may_restore_focus(true, true, false));
    }
    use super::*;

    #[test]
    fn refuses_missing_native_owner_and_non_wire_safe_generations() {
        for (hwnd, generation) in [(0, 1), (1, 0), (1, 9_007_199_254_740_992)] {
            assert!(matches!(
                PlatformRuntime::new(hwnd, generation, "fixture-owner".into()),
                Err(PlatformError::Denied)
            ));
        }
    }
    struct SelectedFile(std::path::PathBuf);
    impl WindowsBackend for SelectedFile {
        fn pick(
            &mut self,
            _: &NativeActionContext,
            _: &PlatformRequest,
        ) -> PlatformOutcome<std::path::PathBuf> {
            PlatformOutcome::Completed(self.0.clone())
        }
        fn clipboard_read(&mut self) -> PlatformOutcome<String> {
            PlatformOutcome::Denied
        }
        fn clipboard_write(&mut self, _: &str) -> PlatformOutcome<()> {
            PlatformOutcome::Denied
        }
        fn external_open(&mut self, _: &str) -> PlatformOutcome<()> {
            PlatformOutcome::Denied
        }
    }
    pub(crate) fn choose_site_directory(path:std::path::PathBuf)->(SiteDirectory,FileGrantCapability,impl Fn()){
        let owner=EpochOwner::default();
        assert!(owner.advance(1));
        let files=RetainedFiles::new();
        let grants=files.grant_store(||0);
        let mut service=PlatformService::new(1,PlatformWindows::new(SelectedFile(path),files.clone()),grants);
        let picked=service.request(NativeActionContext{generation:1,window_id:"site-folder-test".into(),action_id:"select".into()},
            PlatformRequest::PickOpen{purpose:FilePurpose::SiteFolder,filters:vec![]});
        let PlatformOutcome::Completed(RuntimeReply::FileGrant(grant))=bind_reply(picked,owner.token())else{panic!("Folder grant refused")};
        let dir=files.consume_site_folder(service.grants_mut(),"site-folder-test",&grant.id).unwrap();
        assert!(files.consume_site_folder(service.grants_mut(),"site-folder-test",&grant.id).is_err());
        (dir,grant,move || owner.revoke())
    }
    fn await_reply<T: Send + 'static>(reply: &ReplyReceiver<T>) -> T {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            match reply.poll() {
                Ok(Some(value)) => return value,
                Ok(None) if Instant::now() < deadline => std::thread::yield_now(),
                _ => panic!("worker reply did not arrive"),
            }
        }
    }
    #[test]
    fn current_picker_grant_survives_epoch_advance_during_receive_and_consumes_once() {
        let folder = std::env::temp_dir().join(format!(
            "muse-worker-epoch-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&folder).unwrap();
        let path = folder.join("synthetic.txt");
        std::fs::write(&path, b"epoch-bound fixture").unwrap();
        let scope = EpochOwner::default();
        let worker_scope = scope.clone();
        let (sender, receiver) = mpsc::sync_channel(8);
        let (arrived, paused) = mpsc::channel();
        let (resume, resumed) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            run_worker(
                1,
                SelectedFile(path),
                worker_scope,
                "fixture".into(),
                receiver,
                true,
                || {
                    let _ = arrived.send(());
                    let _ = resumed.recv_timeout(Duration::from_secs(5));
                },
            );
        });
        paused.recv_timeout(Duration::from_secs(5)).unwrap();
        // The real loop has reconciled epoch zero and is about to receive.
        assert!(scope.advance(1));
        let epoch = scope.token();
        let (tx, rx) = scope.reply(&epoch).unwrap();
        assert!(sender
            .send(Command::Request(
                epoch.clone(),
                NativeActionContext {
                    generation: 1,
                    window_id: "fixture".into(),
                    action_id: "pick-1".into(),
                },
                PlatformRequest::PickOpen {
                    purpose: FilePurpose::WorkImport,
                    filters: vec![]
                },
                tx
            ))
            .is_ok());
        resume.send(()).unwrap();
        let grant = match await_reply(&rx) {
            PlatformOutcome::Completed(RuntimeReply::FileGrant(grant)) => grant,
            _ => panic!("injected picker did not issue a grant"),
        };
        // Force next-iteration reconciliation before attempting consumption.
        paused.recv_timeout(Duration::from_secs(5)).unwrap();
        let (tx, rx) = scope.reply(&epoch).unwrap();
        assert!(sender
            .send(Command::Consume(grant.clone(), FilePurpose::WorkImport, tx))
            .is_ok());
        resume.send(()).unwrap();
        let first = await_reply(&rx);
        paused.recv_timeout(Duration::from_secs(5)).unwrap();
        let (tx, rx) = scope.reply(&epoch).unwrap();
        assert!(sender
            .send(Command::Consume(grant, FilePurpose::WorkImport, tx))
            .is_ok());
        resume.send(()).unwrap();
        let second = await_reply(&rx);
        scope.revoke();
        drop(sender);
        drop(resume);
        worker.join().unwrap();
        let first_ok = match first {
            Ok(mut file) => {
                use std::io::Read;
                let mut bytes = Vec::new();
                file.read_to_end(&mut bytes).unwrap();
                bytes == b"epoch-bound fixture"
            }
            Err(_) => false,
        };
        std::fs::remove_file(folder.join("synthetic.txt")).unwrap();
        std::fs::remove_dir(folder).unwrap();
        assert!(
            first_ok,
            "next iteration must not revoke a current-epoch picker grant"
        );
        assert!(
            matches!(second, Err(PlatformError::Denied)),
            "grant must remain one-use"
        );
    }
}

#[path="platform_chosen_input.rs"] pub(crate) mod chosen;

#[cfg(test)] pub(crate) use tests::choose_site_directory;
