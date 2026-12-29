//! Private Windows Job-helper transport. No shell, PID discovery or process-name kills.
//! The capability record is never logged and survives any unconfirmed cleanup.
mod owned_job;
#[cfg(windows)] pub(crate) use broker_bootstrap::muse_version_job::isolated_environment_for_home;
#[cfg(windows)] pub(crate) use broker_bootstrap::muse_version_job::interactive_msp_job::InteractiveTurnOwner;
#[cfg(windows)] pub use broker_bootstrap::muse_version_job::interactive_msp_job::{
    ChatImageAction, ChatImageRequest, DesktopReadAction, DesktopReadRequest, DiscoveryAction, DiscoveryRequest,
};
#[cfg(all(windows, not(feature = "standalone-image")))] mod private_source_job;
#[cfg(windows)] pub(crate) use broker_bootstrap::muse_version_job::discovery_stdio::list_reviewed_source;
#[cfg(windows)] mod interactive_discovery;
#[cfg(windows)] pub(crate) mod discovery_https;
#[cfg(windows)] pub(crate) mod discovery_oauth_flow;
#[cfg(windows)] pub(crate) mod discovery_auth_identity;
#[cfg(windows)] pub(crate) mod discovery_oauth_callback;
#[cfg(windows)] pub(crate) mod discovery_remote;
#[cfg(windows)] pub use interactive_discovery::DiscoverySource;
#[cfg(windows)] mod work_rehome;
#[cfg(windows)] pub use work_rehome::WorkRehomeRuntime;
#[cfg(windows)] pub(crate) use work_rehome::{WorkRehomeBatch,WorkRehomeItem};
#[cfg(windows)] mod ordinary_worker;
#[cfg(windows)] pub use ordinary_worker::TemporaryChatSession;
#[cfg(windows)] pub use broker_bootstrap::muse_version_job::NativeAccountLoginProgress;
#[cfg(all(windows,test))] pub(crate) use broker_bootstrap::muse_version_job::assert_native_billing_provider_scope;
#[cfg(all(windows,test))] pub(crate) use broker_bootstrap::muse_version_job::interactive_msp_job::assert_billing_child_fixture;
#[cfg(all(windows,test))] pub(crate) use broker_bootstrap::muse_version_job::interactive_msp_job::{with_inert_interactive,with_inert_interactive_guarded};
#[cfg(windows)] pub use broker_bootstrap::muse_version_job::interactive_msp_job::{InteractiveMspSession,InteractiveTurnReceipt,InteractiveTurnUpdate,InteractiveResumedUpdate,InteractiveRetryView,InteractiveContextUsage,ReviewedInteractiveFork,InteractiveForkCreated,InteractiveForkRelease,InteractiveCompaction,InteractiveSteeringReceipt,InteractiveMspOpened,InteractiveMspEvent,InteractiveOpenAdmission,InteractiveOpenError,InteractiveReadResult,InteractiveReadStatus,InteractiveChildAction,ChildControlInput,WorkflowChildReview,InteractivePendingView,ReviewedInteractiveRequest,InteractivePendingReceipt,InputAnswer,PendingRequest,PendingRequestBody,PendingResponseAction,ReviewedInteractiveChild,InteractiveClose};
#[cfg(windows)] pub use ordinary_worker::{SavedToolActivityError, OrdinaryWorker, OrdinaryEditorResources, OrdinaryRenderResources, OrdinaryPersonalResources, OrdinarySitesPackage, OrdinarySitesPreviewResources};
#[cfg(windows)] pub use ordinary_worker::{ExecReadiness,SavedRestrictedConnection,SavedScheduleProcess,RestrictedTurnOwner,SavedTurnError,SavedTurnProgress,SavedCliCheck,SavedCliDiagnostic,SavedMspReview};
#[cfg(windows)] pub use broker_bootstrap::muse_version_job::{RestrictedTurnMode,RestrictedTurnRequest,RestrictedTurnEvent,RestrictedTurnOutcome,RestrictedTurnFault};
#[cfg(windows)]
mod pending_broker;
#[cfg(windows)]
mod broker_bootstrap;
#[cfg(windows)] pub(crate) use broker_bootstrap::{check_host_identity,check_host_has_exited};
#[cfg(windows)] pub(crate) use broker_bootstrap::muse_version_job::managed_git_job::{LocalGitStep,LocalGitLocation,run_local_git};
#[cfg(windows)]
#[path = "process/goal_validation.rs"]
mod goal_validation;
#[cfg(windows)]
#[allow(dead_code)]
mod reviewed_pseudoconsole;
#[cfg(windows)]
mod managed_terminal_input;
#[cfg(windows)]
pub use managed_terminal_input::{ManagedTerminalInput, TerminalInputProgress};
/// Maximum combined stdout and stderr retained from one reviewed direct Node command.
#[cfg(windows)]
pub const MANAGED_COMMAND_OUTPUT_BYTES: usize = 128 * 1024;
#[cfg(windows)]
pub use goal_validation::{GoalValidationReview, GoalCheckOutcome, GoalCheckStatus};
#[cfg(windows)]
mod vite_preview;
#[cfg(windows)]
pub use vite_preview::VitePreviewReview;
#[cfg(windows)]
pub use broker_bootstrap::muse_version_job::ViteProcess;
#[cfg(windows)] #[path="process/ordinary_goal_continuation.rs"] mod goal_continuation;
#[cfg(windows)] pub use goal_continuation::{ReviewedGoalEndpoint,SavedGoalContinuation,SavedGoalOutcome};
#[cfg(windows)] pub use broker_bootstrap::muse_version_job::{CatalogIo,MspCapabilityReceipt,NativeAccountReceipt,NativeAccountState,NativeAllowance,AllowanceWindow};
#[cfg(windows)]
mod measurement_bootstrap;
#[cfg(windows)]
pub use measurement_bootstrap::Ready as MeasurementReady;
#[cfg(windows)]
mod measurement_owner_adapter;
#[cfg(windows)]
mod measurement_broker_bridge;
#[cfg(windows)]
mod broker_bootstrap_lines;
#[cfg(windows)] mod broker_pipe;
#[cfg(windows)] mod broker_transport;
use crate::profile::PilotProfile;
use base64::{engine::general_purpose::STANDARD, Engine};
#[cfg(test)]
use owned_job::{decode_output, discard_diagnostic, read_outer, StdinControl, Wire};
use owned_job::{write_control, write_stdin_part, RawJob};
use serde::Serialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, OpenOptions},
    io::{Read, Write},
    path::{Component, Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
    sync::{
        mpsc::{self, Receiver, SyncSender},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};
use zeroize::Zeroize;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcessError {
    Rejected,
    ProfileInsideRepository,
    GoalValidation(GoalValidationFailure),
    MigrationRecoveryRequired,
    ProjectCheckRecoveryRequired,
    Disconnected,
    CleanupUnknown,
}
/// Reasons a reviewed goal check could not acquire or retain its inputs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GoalValidationFailure {
    Deadline,
    SelectionChanged,
    DeclarationMissing,
    DeclarationChanged,
    InvalidDeclaration,
    Workspace(crate::ordinary_profile::ProfileError),
    Declaration(crate::ordinary_profile::ProfileError),
    Environment(crate::ordinary_profile::ProfileError),
    Input(crate::services::PlatformError),
    InvalidPackage,
    InputsChanged,
    Executable(crate::services::PlatformError),
    Busy,
}
impl std::fmt::Display for GoalValidationFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Deadline => f.write_str("Goal validation deadline expired"),
            Self::SelectionChanged => f.write_str("Goal validation selection changed"),
            Self::DeclarationMissing => f.write_str("Reviewed goal declaration is unavailable"),
            Self::DeclarationChanged => f.write_str("Reviewed goal declaration changed"),
            Self::InvalidDeclaration => f.write_str("Goal validation declaration is invalid"),
            Self::Workspace(e) => write!(f, "Goal validation workspace unavailable: {e}"),
            Self::Declaration(e) => write!(f, "Goal validation declaration unavailable: {e}"),
            Self::Environment(e) => write!(f, "Goal validation environment unavailable: {e}"),
            Self::Input(e) => write!(f, "Goal validation input unavailable: {e}"),
            Self::InvalidPackage => f.write_str("Goal validation package is invalid"),
            Self::InputsChanged => f.write_str("Goal validation inputs changed"),
            Self::Executable(e) => write!(f, "Reviewed Node executable unavailable: {e}"),
            Self::Busy => f.write_str("Goal validation is already running"),
        }
    }
}
impl std::fmt::Display for ProcessError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let Self::GoalValidation(reason) = self {
            return write!(f, "{reason}");
        }
        f.write_str(match self {
            Self::GoalValidation(_) => unreachable!(),
            Self::Rejected => "Owned host launch rejected",
            Self::ProfileInsideRepository => "Muse Code needs a profile outside the project repository.",
            Self::MigrationRecoveryRequired => "This profile has an incomplete migration. Reopen the profile chooser and review its migration rollback.",
            Self::ProjectCheckRecoveryRequired => "The previous project check could not be reconciled. Close any other process using this profile and reopen it to retry.",
            Self::Disconnected => "Owned host disconnected",
            Self::CleanupUnknown => "Owned host cleanup unknown; replacement fenced",
        })
    }
}
impl std::error::Error for ProcessError {}

pub struct HostLaunch {
    pub node_exe: PathBuf,
    pub helper_exe: PathBuf,
    pub working_dir: PathBuf,
    pub host_script: PathBuf,
    pub generation: String,
    pub timeout: Option<Duration>,
}
#[derive(Debug, Clone)]
pub struct ContinuationLaunch {
    pub plan: PathBuf,
    pub plan_sha256: String,
    pub source_sha256: String,
}
#[derive(Debug, Clone)]
pub struct CleanupReceipt {
    pub root_exit: Option<u32>,
    pub helper_exit: i32,
    pub active_processes: u32,
    pub reason: String,
}
#[derive(Debug, Clone, Copy)]
pub enum CleanupFailureStage {
    ReplacementFenced,
    CachedAbnormal,
    HelperWait,
    TerminalUnconfirmed,
    OuterOrExitMismatch,
    NonnormalReceipt,
    ReleaseRecords,
    Deadline,
}
#[derive(Debug, Clone, Copy)]
pub enum RecordReleaseStage {
    ProfileRevalidation,
    ParentPath,
    ParentRead,
    ParentIdentity,
    ChildExists,
    ChildPath,
    ChildRead,
    ChildIdentity,
    RecordedPidNotDead,
    ChildUnlink,
    ParentUnlink,
}
/// Fixed, non-sensitive observations of the first cleanup refusal. This never
/// participates in a cleanup decision; desktop tests may log it before abort.
#[derive(Debug, Clone, Copy)]
pub struct CleanupFailureDiagnostic {
    pub stage: CleanupFailureStage,
    pub original_error: ProcessError,
    pub eof: bool,
    pub failed: bool,
    pub replacement_fenced: bool,
    pub cleanup_cached: bool,
    pub root_exit: Option<u32>,
    pub terminal_confirmed: Option<bool>,
    pub terminal_active: Option<u32>,
    pub terminal_reason: Option<&'static str>,
    pub helper_exit: Option<i32>,
    pub record_release_stage: Option<RecordReleaseStage>,
    pub raw_os_error: Option<i32>,
}
enum FixtureLaunch<'a> {
    #[cfg(all(test, windows))]
    RootIdentity(Option<crate::artifact::TestPackagedAuthority>),
    CodeReadback,
    None,
    LoadedHistory,
    Protocol2,
    Protocol2Control,
    Protocol2ControlRuntime,
    Protocol2FinancePreparation,
    #[cfg(windows)]
    Protocol2FinancePreparationV3,
    Protocol2Continuation(&'a ContinuationLaunch),
    Streaming,
    Benchmark(&'a Path),
}

/// Retain the original OS profile lease after our first owner effect until a
/// complete OwnedHost takes responsibility. Unknown pre-spawn outcomes never
/// unlink records, repair paths or fabricate a process cleanup receipt.
struct PartialLaunchLease {
    profile: Arc<PilotProfile>,
    armed: bool,
}
impl Drop for PartialLaunchLease {
    fn drop(&mut self) {
        if self.armed {
            // The same Arc allocation owns the actual OS lock. Deliberately
            // retain it until native parent exit, matching OwnedHost unknown Drop.
            std::mem::forget(self.profile.clone());
        }
    }
}

enum HostTransport {
    Direct(RawJob),
    // Keep the broker's line buffer off every direct and completed host.
    #[cfg(windows)] Broker(Box<broker_transport::BrokerTransport>),
    #[cfg(windows)] Finished(owned_job::EventState),
}
impl HostTransport {
    fn state(&self) -> &owned_job::EventState {
        match self {
            Self::Direct(v) => &v.state,
            #[cfg(windows)] Self::Broker(v) => &v.state,
            #[cfg(windows)] Self::Finished(v) => v,
        }
    }

    fn direct_mut(&mut self) -> Result<&mut RawJob, ProcessError> {
        match self {
            Self::Direct(job) => Ok(job),
            #[cfg(windows)]
            Self::Broker(_) | Self::Finished(_) => Err(ProcessError::CleanupUnknown),
        }
    }
}

#[cfg(all(test, windows))]
#[test]
fn finished_transport_rejects_direct_access_and_retains_evidence() {
    let mut state = owned_job::EventState::new();
    state.root_exit = Some(7);
    let mut transport = HostTransport::Finished(state);
    assert!(matches!(transport.direct_mut(), Err(ProcessError::CleanupUnknown)));
    assert_eq!(transport.state().root_exit, Some(7));
}

pub struct OwnedHost {
    // Holding the Arc retains the OS lease throughout process cleanup.
    profile: Arc<PilotProfile>,
    generation: String,
    capability: String,
    transport: HostTransport,
    cleanup: Option<CleanupReceipt>,
    cleanup_failure: Option<CleanupFailureDiagnostic>,
    replacement_fenced: bool,
}
impl OwnedHost {
    /// Launch the fixed packaged measurement worker with its validated package
    /// guards and the original pre-launch monotonic startup time. A failed
    /// launch retains any ownership whose cleanup could not be confirmed.
    #[cfg(windows)]
    pub fn launch_measurement(
        profile: Arc<PilotProfile>,
        validation: crate::artifact::LaunchValidation,
        generation: String,
        started: Instant,
    ) -> Result<Self, ProcessError> {
        let authority = crate::artifact::mint_packaged_measurement_authority(validation)
            .map_err(|_| ProcessError::Rejected)?;
        broker_bootstrap::launch_measurement_at(profile, authority, generation, started)
            .map_err(|_pending| ProcessError::CleanupUnknown)
    }

    /// Complete the fixed measurement exchange on this exact retained owner.
    /// Failure wipes the input and permanently fences replacement of the owner.
    #[cfg(windows)]
    pub fn exchange_measurement(&mut self, raw: &mut [u8]) -> Result<MeasurementReady, ProcessError> {
        let deadline = match &self.transport {
            HostTransport::Broker(transport) => transport.started.checked_add(Duration::from_secs(60)),
            _ => None,
        };
        match deadline {
            Some(deadline) => measurement_broker_bridge::exchange(self, raw, deadline),
            None => { raw.zeroize(); self.replacement_fenced = true; Err(ProcessError::CleanupUnknown) }
        }
    }

    /// Inspect the original retained job helper process; this is not Node identity.
    pub fn retained_helper_is_running(&mut self) -> Result<bool, ProcessError> {
        match &mut self.transport {
            HostTransport::Direct(v) => v.helper.try_wait().map(|status| status.is_none()).map_err(|_| ProcessError::CleanupUnknown),
            #[cfg(windows)] HostTransport::Broker(v) => v.pending.helper_running(),
            #[cfg(windows)] HostTransport::Finished(_) => Ok(false),
        }
    }
    #[cfg(all(test, windows))]
    fn test_package(&self) -> Option<&crate::artifact::TestPackagedAuthority> {
        let HostTransport::Direct(job) = &self.transport else { return None };
        job.test_package.as_ref()
    }
    #[cfg(all(test, windows))]
    fn test_packaged_helper_identity(&self) -> Option<(u32, u64)> {
        self.test_package()?.held_helper_identity()
    }
    #[cfg(all(test, windows))]
    fn test_packaged_helper_handle(&self) -> Option<usize> {
        self.test_package()?.held_helper_handle()
    }
    // Only the marked fixture's exact sealed paths can enter the test handoff.
    // The original authority moves into the real Job owner before pipe setup.
    #[cfg(all(test, windows))]
    fn launch_packaged_identity_for_test(
        profile: Arc<PilotProfile>,
        launch: HostLaunch,
        authority: crate::artifact::TestPackagedAuthority,
    ) -> Result<Self, ProcessError> {
        let root = authority.package().directory();
        if launch.working_dir != root
            || launch.helper_exe != root.join("native/bin/MuseBenchJob.exe")
            || launch.node_exe != root.join("runtime/node.exe")
            || launch.host_script != root.join("src/compat/rust-host.mjs")
        {
            return Err(ProcessError::Rejected);
        }
        Self::launch_plan(profile, launch, FixtureLaunch::RootIdentity(Some(authority)))
    }
    /// Only the fixed packaged headless Code reader, with a freshly held OS lease.
    pub fn launch_code_readback_fixture(
        profile: Arc<PilotProfile>,
        launch: HostLaunch,
        request_sha256: &str,
    ) -> Result<Self, ProcessError> {
        if launch.node_exe != launch.working_dir.join("runtime/node.exe")
            || launch.helper_exe != launch.working_dir.join("native/bin/MuseBenchJob.exe")
            || launch.host_script != launch.working_dir.join("src/compat/rust-host.mjs")
        {
            return Err(ProcessError::Rejected);
        }
        let bytes = profile
            .read_code_readback_request()
            .map_err(|_| ProcessError::Rejected)?;
        let value: Value = serde_json::from_slice(&bytes).map_err(|_| ProcessError::Rejected)?;
        if format!("{:x}", Sha256::digest(&bytes)) != request_sha256
            || value["schemaVersion"] != 1
            || value["scope"] != "native-code-fresh-readback"
            || !matches!(
                value["route"].as_str(),
                Some("original-foundation" | "current-continuation")
            )
            || value["generation"] != launch.generation
            || value["profile"] != normal_path(&profile.data_dir)
            || value["fixtureRoot"] != normal_path(&profile.fixture_root)
        {
            return Err(ProcessError::Rejected);
        }
        Self::launch_plan(profile, launch, FixtureLaunch::CodeReadback)
    }
    pub fn launch(profile: Arc<PilotProfile>, launch: HostLaunch) -> Result<Self, ProcessError> {
        Self::launch_plan(profile, launch, FixtureLaunch::None)
    }
    /// Explicit opt-in to the one frozen, validated code corpus/stream fixture.
    /// No arbitrary CLI argument or generic execution endpoint is exposed.
    pub fn launch_code_fixture(
        profile: Arc<PilotProfile>,
        launch: HostLaunch,
    ) -> Result<Self, ProcessError> {
        Self::launch_plan(profile, launch, FixtureLaunch::LoadedHistory)
    }
    pub fn launch_code_stream_fixture(
        profile: Arc<PilotProfile>,
        launch: HostLaunch,
    ) -> Result<Self, ProcessError> {
        Self::launch_plan(profile, launch, FixtureLaunch::Streaming)
    }
    /// Launch the same owned fixture controller with the explicit v2 Code contract.
    /// V1 launch methods retain their original protocol and workload selection.
    pub fn launch_protocol2_fixture(
        profile: Arc<PilotProfile>,
        launch: HostLaunch,
    ) -> Result<Self, ProcessError> {
        Self::launch_plan(profile, launch, FixtureLaunch::Protocol2)
    }
    pub fn launch_protocol2_finance_preparation_fixture(
        profile: Arc<PilotProfile>,
        launch: HostLaunch,
    ) -> Result<Self, ProcessError> {
        Self::launch_plan(profile, launch, FixtureLaunch::Protocol2FinancePreparation)
    }
    /// Private V3 preparation: retain the helper-offered original Node identity.
    /// Admission of the V3 plan and phase is the caller's responsibility.
    #[cfg(windows)]
    pub fn launch_protocol2_finance_preparation_v3_fixture(
        profile: Arc<PilotProfile>, launch: HostLaunch,
    ) -> Result<Self, ProcessError> {
        Self::launch_plan(profile, launch, FixtureLaunch::Protocol2FinancePreparationV3)
    }
    /// Revalidate the retained original child handle; a PID alone is not authority.
    #[cfg(windows)]
    pub fn preparation_v3_retained_child_identity(&self) -> Result<(u32, u64), ProcessError> {
        if self.cleanup.is_some() || self.replacement_fenced { return Err(ProcessError::Disconnected); }
        match &self.transport {
            HostTransport::Direct(job) => job.identity_snapshot(),
            _ => Err(ProcessError::Disconnected),
        }
    }
    /// The desktop has already validated this exact plan. Bind its current
    /// guarded bytes/profile/source again before constructing the child.
    pub fn launch_protocol2_continuation_fixture(
        profile: Arc<PilotProfile>,
        launch: HostLaunch,
        binding: &ContinuationLaunch,
    ) -> Result<Self, ProcessError> {
        let canonical = fs::canonicalize(&binding.plan).map_err(|_| ProcessError::Rejected)?;
        if canonical != profile.data_dir.join("benchmark-plan.json") {
            return Err(ProcessError::Rejected);
        }
        let bytes = profile
            .read_benchmark_plan(&binding.plan)
            .map_err(|_| ProcessError::Rejected)?;
        let plan: Value = serde_json::from_slice(&bytes).map_err(|_| ProcessError::Rejected)?;
        if bytes.len() > 16384
            || format!("{:x}", Sha256::digest(&bytes)) != binding.plan_sha256
            || plan["schemaVersion"] != 2
            || plan["scope"] != "current-continuation"
            || plan["target"] != "native"
            || plan["providers"] != false
            || plan["sourceSha256"] != binding.source_sha256
            || binding.source_sha256.len() != 64
            || !binding
                .source_sha256
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(ProcessError::Rejected);
        }
        Self::launch_plan(
            profile,
            launch,
            FixtureLaunch::Protocol2Continuation(binding),
        )
    }
    /// Explicit continuation fixture mode. The private HTTP listener delegates
    /// only through the same authenticated native semantic owner and pipe.
    pub fn launch_protocol2_control_fixture(
        profile: Arc<PilotProfile>,
        launch: HostLaunch,
    ) -> Result<Self, ProcessError> {
        Self::launch_plan(profile, launch, FixtureLaunch::Protocol2Control)
    }
    /// Closed synthetic runtime, selected only by this fixed fixture launcher.
    /// The inherited-pipe protocol cannot select a provider or executable.
    pub fn launch_protocol2_control_runtime_fixture(
        profile: Arc<PilotProfile>,
        launch: HostLaunch,
    ) -> Result<Self, ProcessError> {
        Self::launch_plan(profile, launch, FixtureLaunch::Protocol2ControlRuntime)
    }
    /// Caller validates the fixed plan schema; platform independently confines
    /// the bounded plan file and generation, and the host validates it again.
    pub fn launch_code_benchmark(
        profile: Arc<PilotProfile>,
        launch: HostLaunch,
        path: &Path,
    ) -> Result<Self, ProcessError> {
        let bytes = profile
            .read_benchmark_plan(path)
            .map_err(|_| ProcessError::Rejected)?;
        let plan: Value = serde_json::from_slice(&bytes).map_err(|_| ProcessError::Rejected)?;
        if plan["generation"] != launch.generation {
            return Err(ProcessError::Rejected);
        }
        Self::launch_plan(profile, launch, FixtureLaunch::Benchmark(path))
    }
    fn launch_plan(
        profile: Arc<PilotProfile>,
        launch: HostLaunch,
        fixture: FixtureLaunch<'_>,
    ) -> Result<Self, ProcessError> {
        if !cfg!(windows)
            || !identifier(&launch.generation)
            || launch
                .timeout
                .is_some_and(|t| t.is_zero() || t > Duration::from_secs(3600))
        {
            return Err(ProcessError::Rejected);
        }
        for path in [
            &launch.node_exe,
            &launch.helper_exe,
            &launch.host_script,
            &launch.working_dir,
        ] {
            checked_path(path)?;
        }
        // Official Windows x64 Node 22.14.0, verified against the official archive
        // by Task6. This pilot never falls back to a system runtime.
        let mut node = fs::File::open(&launch.node_exe).map_err(|_| ProcessError::Rejected)?;
        if node.metadata().map_err(|_| ProcessError::Rejected)?.len() > 256 * 1024 * 1024 {
            return Err(ProcessError::Rejected);
        }
        let mut hash = Sha256::new();
        let mut buf = [0u8; 65536];
        loop {
            let n = node.read(&mut buf).map_err(|_| ProcessError::Rejected)?;
            if n == 0 {
                break;
            }
            hash.update(&buf[..n]);
        }
        if format!("{:x}", hash.finalize())
            != "33b1bc1a8aca11fd5a4f2699e51019c63c0af30cf437701d07af69be7706771b"
        {
            return Err(ProcessError::Rejected);
        }
        profile
            .revalidate_owned_paths()
            .map_err(|_| ProcessError::Rejected)?;
        let parent_file = profile.data_dir.join(".rust-profile-owner.json");
        if profile
            .data_dir
            .join(".rust-host-owner.json")
            .try_exists()
            .map_err(|_| ProcessError::Rejected)?
        {
            return Err(ProcessError::Rejected);
        }
        let mut token = [0u8; 32];
        getrandom::fill(&mut token).map_err(|_| ProcessError::Rejected)?;
        let capability = token.iter().map(|b| format!("{b:02x}")).collect::<String>();
        let record = json!({"schemaVersion":1,"capability":capability,"generation":launch.generation,"dataDir":normal_path(&profile.data_dir),"pid":std::process::id()});
        let record_bytes = record.to_string();
        let mut command = Command::new(normal_path(&launch.helper_exe));
        command.arg("--duplex");
        #[cfg(all(test, windows))]
        if matches!(fixture, FixtureLaunch::RootIdentity(_)) {
            command.arg("--root-handle-v1");
        }
        #[cfg(windows)]
        if matches!(fixture, FixtureLaunch::Protocol2FinancePreparationV3) {
            command.arg("--root-handle-v1");
        }
        if let Some(timeout) = launch.timeout {
            command.args(["--timeout-ms", &timeout.as_millis().to_string()]);
        }
        command
            .arg("--run")
            .arg(normal_path(&launch.node_exe))
            .arg(normal_path(&launch.working_dir))
            .arg("--")
            .arg(normal_path(&launch.host_script))
            .arg("--fixture-root")
            .arg(normal_path(&profile.fixture_root))
            .arg("--data-dir")
            .arg(normal_path(&profile.data_dir))
            .arg("--generation")
            .arg(&launch.generation)
            .current_dir(normal_path(&launch.working_dir))
            .env_clear();
        if matches!(
            fixture,
            FixtureLaunch::LoadedHistory
                | FixtureLaunch::Streaming
                | FixtureLaunch::Benchmark(_)
                | FixtureLaunch::Protocol2Continuation(_)
        ) {
            command.args(["--fixture-plan", "code-history-streams-v1"]);
        }
        match fixture {
            FixtureLaunch::CodeReadback => {
                command.args(["--code-readback", "native-headless-v1"]);
            }
            FixtureLaunch::Protocol2Continuation(binding) => {
                command
                    .args([
                        "--protocol",
                        "2",
                        "--native-control",
                        "fixture",
                        "--fixture-workload",
                        "loaded-history",
                    ])
                    .arg("--continuation-plan")
                    .arg(normal_path(&binding.plan))
                    .arg("--continuation-plan-sha256")
                    .arg(&binding.plan_sha256)
                    .arg("--continuation-source-sha256")
                    .arg(&binding.source_sha256);
            }
            FixtureLaunch::Protocol2 => {
                command.args(["--protocol", "2"]);
            }
            FixtureLaunch::Protocol2FinancePreparation => {
                command.args([
                    "--protocol",
                    "2",
                    "--finance-preparation",
                    "native-headless-v1",
                ]);
            }
            #[cfg(windows)]
            FixtureLaunch::Protocol2FinancePreparationV3 => {
                command.args(["--protocol", "2", "--finance-preparation", "native-headless-v3"]);
            }
            FixtureLaunch::Protocol2Control => {
                command.args(["--protocol", "2", "--native-control", "fixture"]);
            }
            FixtureLaunch::Protocol2ControlRuntime => {
                command.args([
                    "--protocol",
                    "2",
                    "--native-control",
                    "fixture",
                    "--code-runtime-fixture",
                    "closed-v1",
                ]);
            }
            FixtureLaunch::Streaming => {
                command.args(["--fixture-workload", "streaming"]);
            }
            FixtureLaunch::Benchmark(path) => {
                command.arg("--benchmark-plan").arg(normal_path(path));
            }
            _ => {}
        }
        for key in [
            "SystemRoot",
            "WINDIR",
            "TEMP",
            "TMP",
            "PATH",
            "PATHEXT",
            "COMSPEC",
        ] {
            if let Some(value) = std::env::var_os(key) {
                command.env(key, value);
            }
        }
        if std::env::var("MUSEBENCH_NATIVE_WORK_PDF").as_deref() == Ok("1") {
            command.env("MUSEBENCH_NATIVE_WORK_PDF", "1");
        }
        command
            .env("MUSEBENCH_RUST_OWNER_CAPABILITY", &capability)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x08000000);
        }
        // Allocate all transport preparation before creating our owner record.
        let (tx, events) = mpsc::sync_channel(1024);
        let mut partial = PartialLaunchLease {
            profile: profile.clone(),
            armed: false,
        };
        let mut parent = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&parent_file)
            .map_err(|_| ProcessError::Rejected)?;
        // Successful create-new is the first owner effect; arm before any hook or I/O.
        partial.armed = true;
        #[cfg(all(test, windows))]
        launch_guard_tests::checkpoint(launch_guard_tests::Fault::AfterParentCreate)?;
        #[cfg(all(test, windows))]
        launch_guard_tests::panic_checkpoint(launch_guard_tests::Fault::PanicAfterParentCreate);
        #[cfg(all(test, windows))]
        launch_guard_tests::partial_write(&mut parent).map_err(|_| ProcessError::CleanupUnknown)?;
        if parent
            .write_all(record_bytes.as_bytes())
            .and_then(|_| {
                #[cfg(all(test, windows))]
                launch_guard_tests::io_checkpoint(launch_guard_tests::Fault::ParentSync)?;
                parent.sync_all()
            })
            .is_err()
        {
            return Err(ProcessError::CleanupUnknown);
        }
        drop(parent);
        let revalidated = profile.revalidate_owned_paths();
        #[cfg(all(test, windows))]
        let revalidated = revalidated.and_then(|_| launch_guard_tests::revalidation_checkpoint());
        revalidated.map_err(|_| ProcessError::CleanupUnknown)?;
        #[cfg(windows)]
        let identity_deadline = Instant::now() + Duration::from_secs(8);
        let transport = match RawJob::spawn(&mut command, events) {
            Ok(transport) => transport,
            // Our record already exists. Unknown ownership retains the original
            // lease; a failed spawn does not authorize unchecked path rollback.
            Err(_) => return Err(ProcessError::CleanupUnknown),
        };
        // Only infallible field transfers/Arc cloning occur after Child returns.
        // Own that exact Child before any pipe, pump, checkpoint or fallible work.
        #[cfg(all(test, windows))]
        let (transport, fixture) = {
            let mut transport = transport;
            let mut fixture = fixture;
            if let FixtureLaunch::RootIdentity(package) = &mut fixture {
                transport.test_package = package.take();
            }
            (transport, fixture)
        };
        let mut host = Self {
            profile: partial.profile.clone(),
            generation: launch.generation,
            capability,
            transport: HostTransport::Direct(transport),
            cleanup: None,
            cleanup_failure: None,
            replacement_fenced: false,
        };
        // The complete real owner now retains the same original lease. During
        // incomplete setup its sticky failed flag prevents receipt-based release.
        partial.armed = false;
        drop(partial);
        drop(profile);
        #[cfg(all(test, windows))]
        launch_guard_tests::checkpoint(launch_guard_tests::Fault::AfterHelperSpawn)?;
        #[cfg(all(test, windows))]
        launch_guard_tests::panic_checkpoint(launch_guard_tests::Fault::PanicAfterHelperSpawn);
        let job = host.transport.direct_mut()?;
        #[cfg(all(test, windows))]
        if matches!(fixture, FixtureLaunch::RootIdentity(_)) {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                job.setup_identity(tx)?;
                launch_guard_tests::checkpoint(launch_guard_tests::Fault::BeforeReady)?;
                job
                    .establish_identity(identity_deadline, &host.profile)
            }));
            match result {
                Ok(Ok(())) => {}
                Ok(Err(error)) => {
                    if job
                        .identity_writer_unjoined
                        .load(std::sync::atomic::Ordering::Acquire)
                    {
                        launch_guard_tests::record_leaked_helper(
                            std::os::windows::io::AsRawHandle::as_raw_handle(
                                &job.helper,
                            ),
                        );
                        launch_guard_tests::retain_unjoined_owner(host);
                    } else {
                        // Startup failed: close the pipe before Drop, which must
                        // not perform a synchronous stop write on a stalled helper.
                        job.input.take();
                    }
                    return Err(error);
                }
                Err(panic) => {
                    if job
                        .identity_writer_unjoined
                        .load(std::sync::atomic::Ordering::Acquire)
                    {
                        launch_guard_tests::record_leaked_helper(
                            std::os::windows::io::AsRawHandle::as_raw_handle(
                                &job.helper,
                            ),
                        );
                        launch_guard_tests::retain_unjoined_owner(host);
                    } else {
                        job.input.take();
                    }
                    std::panic::resume_unwind(panic);
                }
            }
            job.failed = false;
            return Ok(host);
        }
        #[cfg(windows)]
        if matches!(fixture, FixtureLaunch::Protocol2FinancePreparationV3) {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                job.setup_identity(tx)?;
                job.establish_identity_with(identity_deadline, ||
                    host.profile.revalidate_owned_paths().map_err(|_| ProcessError::CleanupUnknown))
            }));
            match result {
                Ok(Ok(())) => {},
                Ok(Err(error)) => {
                    if job.identity_writer_unjoined.load(std::sync::atomic::Ordering::Acquire) {
                        std::mem::forget(host);
                    } else { job.input.take(); }
                    return Err(error);
                },
                Err(panic) => {
                    if job.identity_writer_unjoined.load(std::sync::atomic::Ordering::Acquire) {
                        std::mem::forget(host);
                    } else { job.input.take(); }
                    std::panic::resume_unwind(panic);
                },
            }
            job.failed = false;
            return Ok(host);
        }
        job.setup(tx)?;
        #[cfg(all(test, windows))]
        launch_guard_tests::checkpoint(launch_guard_tests::Fault::BeforeReady)?;
        job.failed = false;
        let deadline = Instant::now() + Duration::from_secs(8);
        while job.root_pid.is_none() {
            if job
                .consume(deadline.saturating_duration_since(Instant::now()))?
                .is_some()
                || Instant::now() >= deadline
            {
                job.failed = true;
                return Err(ProcessError::CleanupUnknown);
            }
            if job.eof || job.terminal.is_some() {
                return Err(ProcessError::Disconnected);
            }
        }
        Ok(host)
    }
    #[cfg(all(test, windows))]
    fn launch_root_identity_fixture_for_test(
        profile: Arc<PilotProfile>,
        launch: HostLaunch,
    ) -> Result<Self, ProcessError> {
        Self::launch_plan(profile, launch, FixtureLaunch::RootIdentity(None))
    }
    // Tests-first seam only. A numeric PID or a freshly opened process handle
    // does not establish that it is the helper's exact retained Job root.
    #[cfg(all(test, windows))]
    fn retained_root_identity_for_test(&self) -> Result<(u32, u64), ProcessError> {
        if self.cleanup.is_some() || self.replacement_fenced {
            return Err(ProcessError::Disconnected);
        }
        match &self.transport {
            HostTransport::Direct(v) => v.identity_snapshot(),
            HostTransport::Broker(v) => Ok((v.state.root_pid.ok_or(ProcessError::CleanupUnknown)?, v.root_created)),
            HostTransport::Finished(_) => Err(ProcessError::Disconnected),
        }
    }
    #[cfg(all(test, windows))]
    fn assert_retained_root_identity_for_test(
        &self,
        pid: u32,
        created_filetime: u64,
    ) -> Result<(), ProcessError> {
        if self.retained_root_identity_for_test()? == (pid, created_filetime) {
            Ok(())
        } else {
            Err(ProcessError::Disconnected)
        }
    }
    pub fn generation(&self) -> &str {
        &self.generation
    }
    pub fn root_pid(&self) -> Option<u32> {
        self.transport.state().root_pid
    }
    pub fn cleanup_confirmed(&self) -> bool {
        self.cleanup.is_some()
    }
    /// Process cleanup does not authorize replacement after an unknown outcome.
    /// This opt-in fence is irreversible for the lifetime of the owning process.
    pub fn replacement_fenced(&self) -> bool {
        self.replacement_fenced
    }
    pub fn cleanup_failure_diagnostic(&self) -> Option<CleanupFailureDiagnostic> {
        self.cleanup_failure
    }
    fn record_cleanup_failure(
        &mut self,
        stage: CleanupFailureStage,
        original_error: ProcessError,
        helper_exit: Option<i32>,
        record_release_stage: Option<RecordReleaseStage>,
        raw_os_error: Option<i32>,
    ) {
        if self.cleanup_failure.is_none() {
            let state = self.transport.state();
            let terminal_reason =
                state
                    .terminal
                    .as_ref()
                    .map(|(_, _, reason)| match reason.as_str() {
                        "rootExit" => "rootExit",
                        "stop" => "stop",
                        "timeout" => "timeout",
                        "ownerEof" => "ownerEof",
                        "cleanupUnconfirmed" => "cleanupUnconfirmed",
                        "pipeDrainUnconfirmed" => "pipeDrainUnconfirmed",
                        "outputDrainUnconfirmed" => "outputDrainUnconfirmed",
                        "outputBackpressure" => "outputBackpressure",
                        "outputClosed" => "outputClosed",
                        "helperError" => "helperError",
                        _ => "other",
                    });
            self.cleanup_failure = Some(CleanupFailureDiagnostic {
                stage,
                original_error,
                eof: state.eof,
                failed: state.failed,
                replacement_fenced: self.replacement_fenced,
                cleanup_cached: self.cleanup.is_some(),
                root_exit: state.root_exit,
                terminal_confirmed: state.terminal.as_ref().map(|entry| entry.0),
                terminal_active: state.terminal.as_ref().map(|entry| entry.1),
                terminal_reason,
                helper_exit,
                record_release_stage,
                raw_os_error,
            });
        }
    }
    /// Bounded chunks, paced below the helper's eight-chunk input queue. A stalled
    /// child trips the helper's own queue fence; partial writes are never retried.
    pub fn write_frame(&mut self, frame: &[u8]) -> Result<(), ProcessError> {
        #[cfg(windows)]
        if let HostTransport::Broker(transport) = &mut self.transport {
            if self.cleanup.is_some() { return Err(ProcessError::Disconnected); }
            return transport.write(frame, Instant::now() + Duration::from_secs(8));
        }
        let job = self.transport.direct_mut().map_err(|_| ProcessError::Disconnected)?;
        if job.failed || self.cleanup.is_some() || frame.len() > 1024 * 1024 + 4 {
            return Err(ProcessError::Disconnected);
        }
        for part in frame.chunks(8192) {
            let input = job
                .input
                .as_mut()
                .ok_or(ProcessError::Disconnected)?;
            write_stdin_part(input, part)?;
            thread::sleep(Duration::from_millis(10));
        }
        Ok(())
    }
    fn control(&mut self, value: impl Serialize) -> Result<(), ProcessError> {
        #[cfg(windows)]
        if let HostTransport::Broker(transport) = &mut self.transport {
            return transport.control(&value, Instant::now() + Duration::from_secs(8));
        }
        let job = self.transport.direct_mut().map_err(|_| ProcessError::Disconnected)?;
        let input = job
            .input
            .as_mut()
            .ok_or(ProcessError::Disconnected)?;
        write_control(input, &value)
    }
    /// Returns only decoded worker stdout. Outer receipts can never be forged by it.
    pub fn read_stdout(&mut self, timeout: Duration) -> Result<Option<Vec<u8>>, ProcessError> {
        let deadline = Instant::now().checked_add(timeout).ok_or(ProcessError::Rejected)?;
        #[cfg(windows)]
        if let HostTransport::Broker(transport) = &mut self.transport { return transport.read_until(deadline); }
        let job = self.transport.direct_mut().map_err(|_| ProcessError::Disconnected)?;
        loop {
            if job.failed {
                return Err(ProcessError::Disconnected);
            }
            if let Some(bytes) = job
                .consume(deadline.saturating_duration_since(Instant::now()))?
            {
                return Ok(Some(bytes.into_inner()));
            }
            if job.eof || job.terminal.is_some() {
                return Err(ProcessError::Disconnected);
            }
            if Instant::now() >= deadline {
                return Ok(None);
            }
        }
    }
    pub fn stop(&mut self) -> Result<CleanupReceipt, ProcessError> {
        if let Some(receipt) = &self.cleanup {
            return Ok(receipt.clone());
        }
        let _ = self.control(json!({"action":"stop"}));
        self.confirm_exit(Duration::from_secs(8))
    }
    /// Stop only this owned job while retaining its records and OS profile lease.
    /// The returned receipt proves process cleanup, never a normal shutdown or
    /// permission to replace a host whose persistence outcome is unknown.
    pub fn stop_fenced(&mut self) -> Result<CleanupReceipt, ProcessError> {
        if self.cleanup.is_some() && !self.replacement_fenced {
            // Ordinary cleanup already released ownership. It cannot be restored
            // by fencing this stale handle after another host may have launched.
            return Err(ProcessError::Rejected);
        }
        self.replacement_fenced = true;
        self.stop()
    }
    /// Release ownership only after a zero-exit normal shutdown. Missing or
    /// abnormal cleanup retains the failure fence, even if the owned job is empty.
    /// Existing callers that accept forced cleanup keep using confirm_exit().
    pub fn confirm_normal_exit(
        &mut self,
        timeout: Duration,
    ) -> Result<CleanupReceipt, ProcessError> {
        if self.replacement_fenced {
            self.record_cleanup_failure(
                CleanupFailureStage::ReplacementFenced,
                ProcessError::CleanupUnknown,
                None,
                None,
                None,
            );
            return Err(ProcessError::CleanupUnknown);
        }
        if let Some(receipt) = &self.cleanup {
            return if normal_exit(receipt) {
                Ok(receipt.clone())
            } else {
                // A prior ordinary forced cleanup already released its records.
                let helper_exit = Some(receipt.helper_exit);
                self.record_cleanup_failure(
                    CleanupFailureStage::CachedAbnormal,
                    ProcessError::Rejected,
                    helper_exit,
                    None,
                    None,
                );
                Err(ProcessError::Rejected)
            };
        }
        let result = self.confirm_exit_policy(timeout, true);
        if result.is_err() {
            self.replacement_fenced = true;
        }
        result
    }
    pub fn confirm_exit(&mut self, timeout: Duration) -> Result<CleanupReceipt, ProcessError> {
        self.confirm_exit_policy(timeout, false)
    }
    fn confirm_exit_policy(
        &mut self,
        timeout: Duration,
        require_normal: bool,
    ) -> Result<CleanupReceipt, ProcessError> {
        if let Some(receipt) = &self.cleanup {
            return Ok(receipt.clone());
        }
        let deadline = Instant::now().checked_add(timeout).ok_or(ProcessError::Rejected)?;
        #[cfg(windows)]
        if let HostTransport::Broker(transport) = &mut self.transport {
            let receipt = match transport.confirm_exit(timeout) {
                Ok(receipt) => receipt,
                Err(error) => {
                    self.replacement_fenced = true;
                    self.record_cleanup_failure(CleanupFailureStage::TerminalUnconfirmed, ProcessError::CleanupUnknown, None, None, None);
                    return Err(error);
                }
            };
            if require_normal && !normal_exit(&receipt) {
                self.replacement_fenced = true;
                self.record_cleanup_failure(CleanupFailureStage::NonnormalReceipt, ProcessError::CleanupUnknown, Some(receipt.helper_exit), None, None);
                self.cleanup = Some(receipt);
                return Err(ProcessError::CleanupUnknown);
            }
            if !self.replacement_fenced {
                self.release_records(Some(receipt.helper_exit))?;
                let state = self.transport.state().clone();
                let previous = std::mem::replace(&mut self.transport, HostTransport::Finished(state));
                if let HostTransport::Broker(transport) = previous {
                    if let Err(transport) = (*transport).release_after_records() {
                        self.transport = HostTransport::Broker(Box::new(transport));
                        self.replacement_fenced = true;
                        return Err(ProcessError::CleanupUnknown);
                    }
                } else {
                    self.transport = previous;
                    self.replacement_fenced = true;
                    return Err(ProcessError::CleanupUnknown);
                }
            }
            self.cleanup = Some(receipt.clone());
            return Ok(receipt);
        }
        loop {
            let job = self.transport.direct_mut()?;
            // Drain all terminal frames before observing actual helper exit.
            if !job.eof {
                let _ = job.consume(Duration::from_millis(10));
            }
            let exit = match job.try_wait() {
                Ok(exit) => exit,
                Err(error) => {
                    self.record_cleanup_failure(
                        CleanupFailureStage::HelperWait,
                        ProcessError::CleanupUnknown,
                        None,
                        None,
                        error.raw_os_error(),
                    );
                    return Err(ProcessError::CleanupUnknown);
                }
            };
            let helper_exit = exit.as_ref().and_then(|exit| exit.code());
            if let Some(exit) = exit {
                if job.eof {
                    if job
                        .helper_stderr
                        .take()
                        .is_some_and(|thread| !thread.join().unwrap_or(false))
                    {
                        job.failed = true;
                    }
                    let Some((true, 0, reason)) = job.terminal.clone() else {
                        self.record_cleanup_failure(
                            CleanupFailureStage::TerminalUnconfirmed,
                            ProcessError::CleanupUnknown,
                            helper_exit,
                            None,
                            None,
                        );
                        return Err(ProcessError::CleanupUnknown);
                    };
                    let expected = match reason.as_str() {
                        "rootExit" => job.root_exit.map(|v| v as i32),
                        "stop" | "timeout" | "ownerEof" => Some(130),
                        _ => None,
                    };
                    if expected.is_none()
                        || job.failed
                        || expected != exit.code()
                        || job.root_exit.is_none()
                    {
                        self.record_cleanup_failure(
                            CleanupFailureStage::OuterOrExitMismatch,
                            ProcessError::CleanupUnknown,
                            helper_exit,
                            None,
                            None,
                        );
                        return Err(ProcessError::CleanupUnknown);
                    }
                    let receipt = CleanupReceipt {
                        root_exit: job.root_exit,
                        helper_exit: helper_exit.ok_or(ProcessError::CleanupUnknown)?,
                        active_processes: 0,
                        reason,
                    };
                    if require_normal && !normal_exit(&receipt) {
                        self.record_cleanup_failure(
                            CleanupFailureStage::NonnormalReceipt,
                            ProcessError::CleanupUnknown,
                            helper_exit,
                            None,
                            None,
                        );
                        self.replacement_fenced = true;
                        self.transport.direct_mut()?.input.take();
                        self.cleanup = Some(receipt);
                        return Err(ProcessError::CleanupUnknown);
                    }
                    if !self.replacement_fenced {
                        self.release_records(helper_exit)?;
                    }
                    self.transport.direct_mut()?.input.take();
                    self.cleanup = Some(receipt.clone());
                    return Ok(receipt);
                }
            }
            if Instant::now() >= deadline {
                self.record_cleanup_failure(
                    CleanupFailureStage::Deadline,
                    ProcessError::CleanupUnknown,
                    helper_exit,
                    None,
                    None,
                );
                self.transport.direct_mut()?.failed = true;
                return Err(ProcessError::CleanupUnknown);
            }
        }
    }
    fn recorded_root_is_dead(&self) -> bool {
        match &self.transport {
            HostTransport::Direct(v) => v.root_pid.is_some_and(recorded_pid_is_dead),
            #[cfg(windows)] HostTransport::Broker(v) => v.pending.verify_quiescent(&v.root).is_ok(),
            #[cfg(windows)] HostTransport::Finished(_) => true,
        }
    }
    fn release_records(&mut self, helper_exit: Option<i32>) -> Result<(), ProcessError> {
        let mut stage = RecordReleaseStage::ProfileRevalidation;
        let mut raw_os_error = None;
        let result = (|| {
            self.profile
                .revalidate_owned_paths()
                .map_err(|_| ProcessError::CleanupUnknown)?;
            let parent_file = self.profile.data_dir.join(".rust-profile-owner.json");
            stage = RecordReleaseStage::ParentPath;
            checked_path(&parent_file).map_err(|_| ProcessError::CleanupUnknown)?;
            stage = RecordReleaseStage::ParentRead;
            let parent = bounded_json(&parent_file)?;
            stage = RecordReleaseStage::ParentIdentity;
            if parent["schemaVersion"] != 1
                || parent["capability"] != self.capability
                || parent["generation"] != self.generation
                || parent["pid"] != std::process::id()
                || parent["dataDir"] != normal_path(&self.profile.data_dir)
            {
                return Err(ProcessError::CleanupUnknown);
            }
            let owner = self.profile.data_dir.join(".rust-host-owner.json");
            stage = RecordReleaseStage::ChildExists;
            if owner.try_exists().map_err(|error| {
                raw_os_error = error.raw_os_error();
                ProcessError::CleanupUnknown
            })? {
                stage = RecordReleaseStage::ChildPath;
                checked_path(&owner).map_err(|_| ProcessError::CleanupUnknown)?;
                stage = RecordReleaseStage::ChildRead;
                let child = bounded_json(&owner)?;
                stage = RecordReleaseStage::ChildIdentity;
                if child["schemaVersion"] != 1
                    || child["generation"] != self.generation
                    || child["pid"].as_u64() != self.root_pid().map(u64::from)
                    || child["dataDir"] != normal_path(&self.profile.data_dir)
                {
                    return Err(ProcessError::CleanupUnknown);
                }
                stage = RecordReleaseStage::RecordedPidNotDead;
                if !self.recorded_root_is_dead() {
                    return Err(ProcessError::CleanupUnknown);
                }
                stage = RecordReleaseStage::ChildUnlink;
                fs::remove_file(owner).map_err(|error| {
                    raw_os_error = error.raw_os_error();
                    ProcessError::CleanupUnknown
                })?;
            }
            stage = RecordReleaseStage::ParentUnlink;
            fs::remove_file(parent_file).map_err(|error| {
                raw_os_error = error.raw_os_error();
                ProcessError::CleanupUnknown
            })
        })();
        if let Err(error) = &result {
            self.record_cleanup_failure(
                CleanupFailureStage::ReleaseRecords,
                *error,
                helper_exit,
                Some(stage),
                raw_os_error,
            );
        }
        result
    }
}
impl Drop for OwnedHost {
    fn drop(&mut self) {
        if self.cleanup.is_none() {
            // A broken receipt must never authorize replacement. Sidecars remain.
            let _ = self.stop();
            if let HostTransport::Direct(transport) = &mut self.transport { transport.input.take(); }
        }
        if self.replacement_fenced || self.cleanup.is_none() {
            // Retain the actual OS lease until process exit, including after a
            // valid forced-cleanup receipt. Sidecars alone are not an OS lease.
            std::mem::forget(self.profile.clone());
        }
    }
}
fn normal_exit(receipt: &CleanupReceipt) -> bool {
    receipt.reason == "rootExit" && receipt.root_exit == Some(0) && receipt.helper_exit == 0
}
fn bounded_json(path: &Path) -> Result<Value, ProcessError> {
    let mut data = Vec::new();
    fs::File::open(path)
        .map_err(|_| ProcessError::CleanupUnknown)?
        .take(4097)
        .read_to_end(&mut data)
        .map_err(|_| ProcessError::CleanupUnknown)?;
    if data.len() > 4096 {
        return Err(ProcessError::CleanupUnknown);
    }
    serde_json::from_slice(&data).map_err(|_| ProcessError::CleanupUnknown)
}
pub fn normal_path(path: &Path) -> String {
    let text = path.to_string_lossy();
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        return format!(r"\\{rest}");
    }
    text.strip_prefix(r"\\?\").unwrap_or(&text).to_string()
}
#[cfg(test)]
mod path_normalization_tests {
    use super::*;
    #[cfg(windows)]
    #[test]
    fn extended_unc_preserves_server_identity() {
        assert_eq!(normal_path(Path::new(r"\\?\UNC\server\share\file")), r"\\server\share\file");
        assert_eq!(normal_path(Path::new(r"\\?\C:\folder\file")), r"C:\folder\file");
        assert_eq!(normal_path(Path::new(r"\\server\share\file")), r"\\server\share\file");
    }
}

fn identifier(s: &str) -> bool {
    !s.is_empty() && s.encode_utf16().count() <= 200 && !s.chars().any(|c| c <= '\u{1f}')
}
pub fn checked_path(path: &Path) -> Result<(), ProcessError> {
    if !path.is_absolute() {
        return Err(ProcessError::Rejected);
    }
    let mut current = PathBuf::new();
    for part in path.components() {
        if matches!(part, Component::ParentDir | Component::CurDir) {
            return Err(ProcessError::Rejected);
        }
        current.push(part);
        if matches!(part, Component::Prefix(_)) {
            continue;
        }
        let metadata = fs::symlink_metadata(&current).map_err(|_| ProcessError::Rejected)?;
        #[cfg(windows)]
        let link = {
            use std::os::windows::fs::MetadataExt;
            metadata.file_attributes() & 0x400 != 0
        };
        #[cfg(not(windows))]
        let link = metadata.file_type().is_symlink();
        if link {
            return Err(ProcessError::Rejected);
        }
    }
    Ok(())
}

// Empty-job/root-exit proves the owned root died. Refuse stale-record removal if
// its numeric PID was already reused or cannot independently be observed dead.
#[cfg(windows)]
fn recorded_pid_is_dead(pid: u32) -> bool {
    use std::ffi::c_void;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut c_void;
        fn WaitForSingleObject(handle: *mut c_void, timeout: u32) -> u32;
        fn CloseHandle(handle: *mut c_void) -> i32;
        fn GetLastError() -> u32;
    }
    // SAFETY: querying only SYNCHRONIZE access; every opened handle is closed.
    unsafe {
        let handle = OpenProcess(0x00100000, 0, pid);
        if handle.is_null() {
            return GetLastError() == 87;
        }
        let dead = WaitForSingleObject(handle, 0) == 0;
        CloseHandle(handle);
        dead
    }
}
#[cfg(not(windows))]
fn recorded_pid_is_dead(_: u32) -> bool {
    false
}

#[cfg(test)]
mod sensitive_transport_tests {
    use super::*;
    use std::cell::RefCell;

    thread_local! {
        static WIPES: RefCell<Vec<(usize, bool)>> = const { RefCell::new(Vec::new()) };
    }
    pub(super) fn observe_wipe(bytes: &[u8]) {
        WIPES.with(|events| {
            events
                .borrow_mut()
                .push((bytes.len(), bytes.iter().all(|b| *b == 0)))
        });
    }
    fn reset() {
        WIPES.with(|events| events.borrow_mut().clear());
    }
    fn assert_wiped_at_least(len: usize) {
        WIPES.with(|events| {
            let events = events.borrow();
            assert!(
                events.iter().any(|(n, zero)| *n >= len && *zero),
                "missing wipe of {len} bytes: {events:?}"
            );
            assert!(events.iter().all(|(_, zero)| *zero));
        });
    }
    fn assert_wiped_exactly(len: usize) {
        WIPES.with(|events| {
            assert!(
                events.borrow().contains(&(len, true)),
                "missing {len}-byte wipe"
            )
        });
    }

    #[test]
    fn sensitive_queued_base64_is_wiped_without_consumption() {
        reset();
        let (tx, rx) = mpsc::sync_channel(1);
        tx.try_send(Wire::Event(json!({"kind":"stdout","data":"dGVzdA=="})))
            .unwrap_or_else(|_| panic!("queue full"));
        drop(rx);
        assert_wiped_exactly(8);
    }

    #[test]
    fn sensitive_decode_keeps_returned_bytes_and_wipes_canonical_and_rejected_copies() {
        reset();
        assert_eq!(decode_output("dGVzdA==").unwrap(), b"test");
        assert_wiped_exactly(8);
        // The decoded output belongs to the caller and is not wiped early.
        WIPES.with(|events| assert!(!events.borrow().contains(&(4, true))));
        reset();
        assert!(decode_output("dGVzdA==!!!!").is_err());
        assert_wiped_at_least(4);
        reset();
        let oversized = STANDARD.encode(vec![b'x'; 8193]);
        assert!(decode_output(&oversized).is_err());
        assert_wiped_at_least(8193);
    }

    #[test]
    fn sensitive_outgoing_base64_is_wiped_after_writer_failure() {
        struct Broken;
        impl Write for Broken {
            fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
                Err(std::io::ErrorKind::BrokenPipe.into())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        reset();
        assert!(write_stdin_part(&mut Broken, b"test").is_err());
        assert_wiped_exactly(8);
    }

    #[test]
    fn sensitive_diagnostic_chunk_is_wiped_on_read_success_and_error() {
        reset();
        assert!(!discard_diagnostic(b"x".as_slice()));
        assert_wiped_exactly(1);
        struct ErrorAfterFill;
        impl Read for ErrorAfterFill {
            fn read(&mut self, bytes: &mut [u8]) -> std::io::Result<usize> {
                bytes[0] = b'x';
                Err(std::io::ErrorKind::Other.into())
            }
        }
        reset();
        assert!(!discard_diagnostic(ErrorAfterFill));
        assert_wiped_exactly(1);
    }

    #[test]
    fn sensitive_reader_wipes_line_and_chunks_including_error_and_queue_disconnect() {
        let line = b"{\"kind\":\"stdout\",\"data\":\"dGVzdA==\"}\n";
        for disconnected in [false, true] {
            reset();
            let (tx, rx) = mpsc::sync_channel(8);
            if disconnected {
                drop(rx);
                read_outer(line.as_slice(), tx);
            } else {
                read_outer(line.as_slice(), tx);
                match &rx.recv().unwrap() {
                    Wire::Event(value) => assert_eq!(value["data"], "dGVzdA=="),
                    _ => panic!("missing event"),
                }
            }
            assert_wiped_at_least(line.len());
        }
        struct PartialError(bool);
        impl Read for PartialError {
            fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
                if self.0 {
                    buffer[..4].copy_from_slice(b"test");
                    return Err(std::io::ErrorKind::Other.into());
                }
                self.0 = true;
                buffer[..4].copy_from_slice(b"test");
                Ok(4)
            }
        }
        for input in [b"{\"data\":\"test\"}".to_vec(), vec![b'x'; 16385]] {
            reset();
            let (tx, _rx) = mpsc::sync_channel(8);
            read_outer(input.as_slice(), tx);
            assert_wiped_at_least(input.len().min(16385));
        }
        reset();
        let (tx, _rx) = mpsc::sync_channel(8);
        read_outer(PartialError(false), tx);
        assert_wiped_at_least(4);
    }

    #[test]
    fn sensitive_control_wipes_serialized_body_after_write_newline_and_flush_errors() {
        struct FailAt {
            stage: usize,
            calls: usize,
        }
        impl Write for FailAt {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                self.calls += 1;
                if self.calls == self.stage {
                    return Err(std::io::ErrorKind::BrokenPipe.into());
                }
                Ok(bytes.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                if self.stage == 3 {
                    Err(std::io::ErrorKind::BrokenPipe.into())
                } else {
                    Ok(())
                }
            }
        }
        for stage in [1, 2, 3] {
            reset();
            let mut writer = FailAt { stage, calls: 0 };
            assert_eq!(
                write_control(&mut writer, &json!({"action":"stdin","data":"dGVzdA=="})),
                Err(ProcessError::Disconnected)
            );
            assert_wiped_at_least(36);
        }
        reset();
        let mut writer = Vec::new();
        write_control(
            &mut writer,
            &StdinControl {
                action: "stdin",
                data: "dGVzdA==",
            },
        )
        .unwrap();
        assert_eq!(writer, b"{\"action\":\"stdin\",\"data\":\"dGVzdA==\"}\n");
        assert_wiped_at_least(36);
    }
}

#[cfg(all(test, windows))]
#[path = "process/launch_guard_tests.rs"]
mod launch_guard_tests;

#[cfg(windows)] pub(crate) use broker_bootstrap::muse_version_job::skill_inventory;
#[cfg(windows)] pub(crate) use broker_bootstrap::muse_version_job::configured_mcp_auth;
#[cfg(windows)] pub(crate) use broker_bootstrap::muse_version_job::skill_changes;
#[cfg(windows)] pub(crate) use broker_bootstrap::muse_version_job::plugin_cli::{
    plugin_decide, plugin_inventory, plugin_list, plugin_manage, PluginOperation,
};

#[cfg(all(windows,debug_assertions,feature="private-window-tests"))]
#[doc(hidden)]
pub use broker_bootstrap::muse_version_job::interactive_msp_job::{with_fixture_pending_msp,with_fixture_primary_msp,with_fixture_project_msp};
