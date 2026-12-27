//! Explicit-new ordinary profile ownership. This module grants no worker,
//! package, process, provider, installed-profile or cleanup-receipt authority.
use crate::ordinary_admission::{NewOrdinaryProfileRequest, OrdinaryProfileMode, RuntimeOwnerScope};
use std::path::Path;

/// Explicit local commit metadata. Time is measured in Unix seconds, UTC.
#[cfg(windows)]
#[derive(Clone)]
pub struct GitCommitDraft {
    pub name: String,
    pub email: String,
    pub message: String,
    pub timestamp: u64,
}

#[cfg(windows)]
#[derive(PartialEq, Eq)]
pub struct GitStagedChange {
    pub path: String,
    pub before: Option<(u32, String)>,
    pub after: Option<(u32, String)>,
}

#[cfg(windows)]
#[derive(PartialEq, Eq)]
pub struct GitCommitReview {
    pub branch: String,
    pub parent: String,
    pub tree: String,
    pub commit: String,
    pub changes: Vec<GitStagedChange>,
    pub(crate) token: [u8; 32],
}

/// A first-parent window pinned to the inspected checkout HEAD.
#[cfg(windows)]
pub struct GitHistoryPage {
    pub start: usize,
    pub rows: Vec<GitHistoryRow>,
    pub more: bool,
    pub truncated: bool,
}

#[cfg(windows)]
pub struct GitHistoryRow {
    pub commit: String,
    pub parent: Option<String>,
    pub merge: bool,
}

/// A read-only path comparison between two verified Git commit objects.
/// A missing mode means the path was absent. Non-text sides carry no text.
#[cfg(windows)]
#[derive(Debug)]
pub struct GitCommitComparison {
    pub path: String,
    pub base: String,
    pub tip: String,
    pub before: Option<String>,
    pub after: Option<String>,
    pub before_mode: Option<u32>,
    pub after_mode: Option<u32>,
    pub before_nontext: bool,
    pub after_nontext: bool,
}

/// Read-only index stages in base, ours and theirs order. Each entry is
/// absent or contains a Git file mode and optional bounded UTF-8 text.
/// Binary content has a mode and no text. Empty text is a real empty file.
#[cfg(windows)]
pub type GitConflictStages = [Option<(u32, Option<String>)>; 3];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProfileError {
    UnsupportedPlatform,
    InvalidRequest,
    UnsupportedDriveMapping,
    AmbiguousDriveMapping,
    MappingChanged,
    RootIdentityUnavailable,
    ProtectedProfile,
    Collision,
    MissingEntry,
    EntropyUnavailable,
    CreationFailed,
    IdentityChanged,
    CleanupUnknownAfterInvalidRequest,
    CleanupUnknownAfterCreationFailed,
}
impl std::fmt::Display for ProfileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::UnsupportedPlatform => "Ordinary profile ownership requires Windows",
            Self::InvalidRequest => "Ordinary profile request rejected",
            Self::UnsupportedDriveMapping => "Ordinary profile drive mapping is unsupported",
            Self::AmbiguousDriveMapping => "Ordinary profile drive mapping is ambiguous",
            Self::MappingChanged => "Ordinary profile drive mapping changed",
            Self::RootIdentityUnavailable => "Ordinary profile volume identity unavailable",
            Self::ProtectedProfile => "Ordinary profiles cannot be created inside AppData",
            Self::Collision => "Ordinary profile requires a new directory",
            Self::MissingEntry => "Required ordinary profile entry is missing",
            Self::EntropyUnavailable => "Ordinary profile entropy unavailable",
            Self::CreationFailed => "Ordinary profile creation failed",
            Self::IdentityChanged => "Ordinary profile identity changed",
            Self::CleanupUnknownAfterInvalidRequest => "Ordinary profile publication rejected; staging cleanup is unconfirmed",
            Self::CleanupUnknownAfterCreationFailed => "Ordinary profile publication failed; staging cleanup is unconfirmed",
        })
    }
}
impl std::error::Error for ProfileError {}

#[cfg(not(windows))]
pub struct OrdinaryProfile {
    _private: (),
}
#[cfg(not(windows))]
impl OrdinaryProfile {
    pub fn create(
        _: &NewOrdinaryProfileRequest,
        _: RuntimeOwnerScope,
    ) -> Result<Self, ProfileError> {
        Err(ProfileError::UnsupportedPlatform)
    }
    pub fn open_existing(_: &NewOrdinaryProfileRequest, _: RuntimeOwnerScope) -> Result<Self, ProfileError> { Err(ProfileError::UnsupportedPlatform) }
    pub fn data_dir(&self) -> &Path {
        unreachable!("no non-Windows owner can be constructed")
    }
    pub fn revalidate(&self) -> Result<(), ProfileError> {
        Err(ProfileError::UnsupportedPlatform)
    }
}
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ChatSearchSource {
    pub tasks: Vec<(String,String)>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MessageBodySource {
    pub project_id: String,
    pub message_id: String,
    pub record_revision: String,
    pub offset: usize,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TaskPageSource {
    pub project_id: String,
    pub before: Option<String>,
    pub anchor: Option<String>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ImportedPageSource {
    pub fingerprint: String,
    pub before: Option<String>,
    pub message_id: Option<String>,
    pub offset: usize,
}

#[cfg(windows)]
pub use native::muse_live::{HostedVoiceLogin,LiveVoice,VoiceFrame,CallSettings,RealtimeCall,headset_outputs,headset_test};
#[cfg(windows)]
pub use native::voice_budget::VoiceBudgetStatus;
#[cfg(windows)]
pub use native::{personal_pins::{SavedMetaChatPins,PortableMetaChatPins},OrdinaryProfile,ordinary_mobile_devices::{SavedMobileDevice,SavedMobileDevices,MobileDevicesError,MobilePairingHost,MobilePairingInvitation}};
#[cfg(windows)]
pub(crate) use native::personal_pins::validate_portable_pins;
#[cfg(all(test, windows))]
pub(crate) use native::disposable_migration_profile;
#[cfg(windows)]
pub use native::personal_profiles::SavedLocalProfile;
#[cfg(windows)]
pub use native::storage_report::{StorageCount, StorageReport};
#[cfg(windows)]
pub use native::ordinary_mobile_devices::{MobileCodeRequest,MobileCommandReceipt,MobileCompanionRead};
#[cfg(windows)]
pub use native::{create_empty_migration_destination,create_empty_migration_destination_for_sources};
#[cfg(windows)]
#[allow(unused_imports)]
pub(crate) use native::{MigrationRoot, OrdinarySourceRoots, OrdinaryRenderLease, OrdinaryPersonalLease};
#[cfg(windows)]
pub(crate) use native::OrdinaryModelWorkspace;
#[cfg(windows)]
pub(crate) use native::ordinary_exec_config::ExecConfig;
#[cfg(windows)]
pub use native::ordinary_exec_config::ReviewedSessionExtensions;
#[cfg(windows)]
pub(crate) use native::cli_environment::CliEnvironment;
#[cfg(windows)]
pub(crate) fn open_migration_destination(path: &Path) -> Result<OrdinarySourceRoots, ProfileError> {
    let roots = open_existing_migration_profile(path)?;
    roots.require_empty_for_migration()?;
    Ok(roots)
}
#[cfg(windows)]
pub(crate) fn open_existing_migration_profile(path: &Path) -> Result<OrdinarySourceRoots, ProfileError> {
    let request = NewOrdinaryProfileRequest::explicit_existing(path).map_err(|_| ProfileError::InvalidRequest)?;
    let profile = std::sync::Arc::new(OrdinaryProfile::open_existing(&request, RuntimeOwnerScope::OrdinaryCodeCliOwned)?);
    OrdinarySourceRoots::prepare(profile)
}
#[cfg(windows)]
pub use native::{OrdinaryWorkWriteLease,ordinary_discovery_packages::DiscoveryPackages};
#[cfg(windows)]
pub(crate) use native::closed_code_composer::ChildDispatchToken;
#[cfg(windows)]
pub(crate) use native::closed_code_composer::restricted_wire;
#[cfg(windows)]
pub use native::closed_code_composer::ChangedFilesPageError;
pub use native::closed_code_composer::{SavedChatNavigation,SavedNavigationBinding,SavedGoalReview,SavedExecAdmission,SavedExecReview,SavedExecInput,SavedExecResult,SavedQueueSequence,QueueResumeState,RetainedQueueResume,ReviewedQueueStep,SavedTurnFile,StoredMessageSource};
#[cfg(windows)]
pub use native::closed_code_composer::{PendingInteractiveTurn,PrimaryDraftReview,PrimaryTurnReview,PrimaryModelOptions,PrimaryFilePage,SavedExecLinkReview, ExecLinkRecovery, NativeForkReview,SavedForkCut,SavedNativeForkReceipt,PendingNativeFork,PendingForkLeave, ConfirmedRuntimeAccess, RetainedAccess, RetainedMspRecovery, RetainedChatFork, RetainedCompaction, RetainedSteering, RetainedChildInspection, RetainedChildControl, RetainedCodeInput, RetainedCodeModels, MspPendingStatus, OrdinaryMspAdmission, OrdinaryMspReview, OrdinaryMspSession, PendingChildResult, PendingCompaction, PendingInteractiveResponse, SavedChildReceipt, SteeringSource,SteeringReview,PendingSteering,SavedSteeringReceipt,SteeringQueueHead};
pub use native::closed_code_composer::{SavedOfflineRecentContext, SavedRecentContextChange, SavedRecentContextReview};
pub use native::closed_code_composer::{PrimaryQueueReview, PrimaryQueueTurnReview};
#[cfg(windows)]
pub use native::closed_code_composer::{OrdinarySavedSchedules, SavedScheduleRow, SavedScheduleChange, SavedScheduleHistory,SavedScheduleOccurrence,SavedScheduleRuntime,SavedScheduleStatus};
#[cfg(windows)]
pub use native::closed_code_composer::{PreparedCodeFile, ProjectApp, SavedProjectLauncher, SavedProjectActions, SavedActionDefinition, ProjectActionInput, ProjectActionCommands};
#[cfg(windows)]
pub use native::closed_code_composer::{ChatImageCatalog, SavedChatImage, SavedChatImages};
#[cfg(windows)]
pub use native::closed_code_composer::{DocumentCommentSource, FileCommentSpeech, FileCommentInsertion, OrdinaryProjectDocuments, ProjectDocumentPage, ProjectDocumentRow, ProjectTextEdit, ProjectTextRecovery, ProjectTextSaveReview, ProjectTextBackups, ProjectTextBackupEntry, ProjectTextBackupReview, ProjectTextLegacyLink};
#[cfg(windows)]
pub use native::closed_code_composer::{ProjectSourceHit, ProjectSourceMode, ProjectSourcePage};
#[cfg(windows)]
pub use native::closed_code_composer::{SavedComposerPrediction, TemporaryChatTarget};
#[cfg(windows)]
pub use native::closed_code_composer::{HookPreset, ProjectHook, SavedHookPresets, validate_project_hooks};
#[cfg(windows)]
pub use native::closed_code_composer::{PreparedSkill, SkillDraftSource};
#[cfg(windows)]
pub use native::closed_code_composer::{ServerAction, ServerDraft, ServerReview, ServerRow};

/// Process inputs from an approved local server. Keep them out of diagnostics.
#[cfg(windows)]
#[derive(Clone, Default, PartialEq, Eq)]
pub struct DiscoveryStartup {
    pub(crate) arguments: Vec<String>,
    pub(crate) environment: std::collections::BTreeMap<String, String>,
}
#[cfg(windows)]
impl DiscoveryStartup {
    pub fn arguments(&self) -> &[String] { &self.arguments }
    pub fn environment(&self) -> &std::collections::BTreeMap<String, String> { &self.environment }
}
#[cfg(windows)]
pub use native::closed_code_composer::{PluginCapabilityAction, PluginCapabilityReview, PluginCapabilityRow};
pub use native::closed_code_composer::{PluginChange, PreparedPlugin};
#[cfg(windows)]
pub use native::closed_code_composer::{CliPluginInspection, ProjectInstructionReview, ProjectMcpReview};
#[cfg(windows)]
pub use native::closed_code_composer::{DiscoveryCatalog, DiscoveryRow, DiscoverySignIn, DiscoveryLogin, DiscoveryGrant};
#[cfg(windows)]
pub use native::closed_code_composer::ArchivedChatRemovalReview;
#[cfg(all(windows, feature = "standalone-image"))]
pub use native::closed_code_composer::UnarchivedChatRemovalReview;
#[cfg(windows)]
pub use native::closed_code_composer::{SavedSidebar,SavedSidebarMove,SidebarSection};
#[cfg(windows)]
pub use native::{SidebarCollection, SidebarChat};
#[cfg(windows)]
pub use native::closed_work_library::MediaBatchSummary;
#[cfg(windows)]
pub use native::closed_work_library::{WorkRichRecovery, WorkHistoricalRecovery, WorkPlainRecovery, WorkLayoutRecovery, WorkImagePromptRecovery, WorkImagePromptDraft};
#[cfg(windows)]
pub use native::closed_code_composer::{ConversationReview, ImportedRemovalReview};
#[cfg(windows)]
pub use native::closed_code_composer::{SavedCheckOutputs,SavedOutputEntry,SavedOutputPage,SavedPreviewSnapshot,OrdinaryCheckpointReview,SavedCheckpointEntry,SavedCheckpointList,SavedCheckpointPath,SavedRestoreOperation,SavedRestorePath,CheckpointApplied,OrdinarySavedTranscript,OrdinarySavedReports,SavedReportContent,SavedReportFile,SavedReportPage,SavedReportRequest,SavedReportRun,SavedReportView,SavedTranscriptSource,SavedControlReceipt,DatasetPairChunk,DatasetPairPage,DatasetPairPreview,DatasetSearch,SavedCustomize,SavedSkills,OrdinarySavedGuidance,SavedGuidanceField,SavedGoalChange,SavedTaskGoal,OrdinarySavedComposer,OrdinarySavedRelations,SavedRelationAction,SavedRelationMessage,SavedRelationQueueItem,SavedTaskPlan,SavedPlanChange,SavedWorkingCopy,SavedProjectImport,SavedReviewerIntegration,SavedReviewerRequest,RetainedReviewerCreation,ReviewedReviewerStop,SavedWorktreeChoice,GitConflictPage,GitFileComparison,TaskRootChanges,SavedWorktreeSetup,SavedProjectChecks,SavedCodeRefresh,SavedControllerError,SavedErrorDismissal,SavedSourceChange,SavedRefreshResult,SavedProjectLessons,SavedLessonMessage,SavedLessonDecision,SavedWorktreeSetupResult,SavedGitArchive,SavedGitRestore,SavedGitCreation, OrdinarySavedNavigation,SavedChatChange, SavedRunOptions, SavedOptionChange,SavedWorkflowChange,SavedWorkflows,SavedQueue,SavedQueueChange,SavedQueueRow,OrdinarySavedShelf,ParkedDraft,ParkedPrompt,ShelfChange,ColdDraft,ColdComposerError,DraftFileRow,DraftFilePage};
#[cfg(windows)]
pub use native::closed_work_library::{PresenterAudienceFrame,PresenterSlidePage,OrdinaryWorkLibrary,WorkLibraryPage,WorkDocumentRead,WorkConversionReview,WorkTemplates,TemplateChange,TemplatePreview,WorkBrands,BrandChange,WorkBrandPreview};
#[cfg(windows)]
pub(crate) use native::closed_work_library::create::controller::{MigrationWorkController, migration_work_id, migration_work_time};
#[cfg(windows)]
pub use native::closed_work_library::{image_prompt_error,WorkImageReview,WorkImageResult,WorkImageOutcome,WorkImageRecovery,WorkImageJobSummary,SpeechReview,SpeechJob,LegacyRefresh,LegacySourceRow,LegacySourceWorkspace,LegacyInputPreview, LegacyPromptReview,WorkPackage,WorkSaveError,WorkSaveReceipt,WorkAssetAction,WorkAssetRow,WorkVersion,WorkVersions,WorkVersionText};
#[cfg(windows)]
pub use musebench_core::work::saved_library::WorkLibraryItem;
#[cfg(windows)]
pub use native::ordinary_finance_owner::{OrdinaryFinanceOwner,OrdinaryFinanceReader,OrdinaryFinanceWorkspace,FinancePublicationError,FinanceSummaryError,FinanceBankAction,FinanceBankReview,FinanceBankResult,FinanceTransferReview,FinanceQuestionReview,PlaidError};
#[cfg(windows)]
pub use native::ordinary_control_relay::{OrdinaryControlDestination, OrdinaryControlRead, OrdinaryControlRelay, OrdinaryControlRequest, OrdinaryControlScope};
#[cfg(windows)]
pub use native::ordinary_control_grant::{OrdinaryControlCompanion,OrdinaryControlTarget,OrdinaryControlPeer};
#[cfg(windows)]
pub use native::generation_history::{SitesControllerRecoveryReview, SitesGenerationOwner, SitesInterruptedReview, SitesGenerationDelta, SitesGenerationFileChange};
#[cfg(windows)]
pub use native::portable_sites_export::export_portable_sites;
#[cfg(windows)]
pub use native::ordinary_pins_transfer::PersonalPinsPublication;
#[cfg(windows)]
pub use native::ordinary_pins_transfer::PersonalPinsPublication as WorkLibraryPublication;
#[cfg(windows)]
pub use native::portable_work_export::{WorkLibraryReview, WorkLibraryTransfer};
#[cfg(windows)]
pub use native::portable_code_export::export_portable_code;
#[cfg(windows)]
pub fn sites_generation_prompt(title:&str, request:&str, files:usize)->Option<String> {
    native::ordinary_sites_generation_db::generation_prompt(title, request, files).ok()
}
#[cfg(windows)]
pub use native::ordinary_sites_owner::{OrdinarySitesGenerationWorkspace,OrdinarySitesOwner,OrdinaryLocalSites,OrdinarySitesStorage,SitesPublicationError};
#[cfg(windows)]
pub(crate) use native::ordinary_sites_owner::OrdinarySitesPreviewLease;
#[cfg(windows)]
pub(crate) use native::ordinary_spaces_owner::SwitchedSpace;
#[cfg(windows)]
pub use native::ordinary_spaces_owner::{spaces_guest_origin,OrdinarySpacesOwner,OrdinaryLocalSpaces,SpacesHosting,SpacesLibrary,SpacesRequestError,SpacesPublicationError,SpacesArchiveReview,SpacesDraftRecovery,SpacesDraftKey,SpacesDraftRecord,SpacesDraftContent,SpacesDraftInventory,GuestCheckpoint};
#[cfg(windows)]
pub use native::work_publication::{WorkPublicationPhase, WorkPublicationReceipt, WorkPublicationError};
#[cfg(windows)]
#[allow(unused_imports)]
pub(crate) use native::dictation_recovery_store::DictationRecoveryStore;
#[cfg(windows)]
pub use native::dictation_recovery_store::{RecoveryCommit as OrdinaryRecoveryCommit, RecoveryRead as OrdinaryRecoveryRead, RecoveryError as OrdinaryRecoveryError};
#[cfg(windows)]
pub use native::connected_text_recovery::ConnectedTextRecovery;
#[cfg(windows)]
pub use native::closed_code_composer::{SavedActivityInbox,SavedRunNotifications,SavedSpeechReview, SpeechRecoverySource};
#[cfg(windows)]
pub use native::{SavedTraySnapshot, SavedUsageAnalytics};
#[cfg(windows)]
pub use native::{SavedImports, SavedImportedChat, ImportCard, ImportMessage, ImportedChatImageArchive};
#[cfg(windows)]
pub use native::ordinary_appearance_store::{SavedDesktopAssist,DesktopAssistApp,SavedReplyFeedback,SavedBackgroundPreference,SavedMuseCard,SavedSiteSetup,SiteLaunchPreferences,VoiceCallPreferences,OrdinaryAppearance,AppearanceRead,AppearanceError,SavedAppearance,NewChatDefaults};
#[cfg(windows)]
pub(crate) use native::ordinary_appearance_store::OrdinaryAppearanceStore;

#[cfg(windows)]
mod native {
    use super::{NewOrdinaryProfileRequest, OrdinaryProfileMode, Path, ProfileError, RuntimeOwnerScope};
    use crate::ordinary_admission::{OrdinaryLaunchIntent, UnverifiedOwnerClaim};
    #[cfg(test)]
    use std::{
        cell::{Cell, RefCell},
        rc::Rc,
    };
    use std::{
        ffi::c_void,
        fs::File,
        io::Write,
        os::windows::{
            fs::{FileExt, MetadataExt},
            io::{AsRawHandle, FromRawHandle},
        },
        path::PathBuf,
        sync::{Arc, Mutex},
    };
    use zeroize::Zeroizing;

    pub(crate) mod ordinary_mobile_devices { include!("ordinary_profile/ordinary_mobile_devices.rs"); }
    pub(crate) mod dictation_recovery_store { include!("ordinary_profile/dictation_recovery_store.rs"); }
    pub(super) mod connected_text_recovery { include!("ordinary_profile/connected_text_recovery.rs"); }
    pub(crate) mod ordinary_appearance_store { include!("ordinary_profile/ordinary_appearance_store.rs"); }
    pub(super) mod storage_report { include!("ordinary_profile/storage_report.rs"); }
    mod portable_work_inventory { include!("ordinary_profile/portable_work_inventory.rs"); }
    mod portable_work_media { include!("ordinary_profile/portable_work_media.rs"); }
    pub(super) mod portable_work_export { include!("ordinary_profile/portable_work_export.rs"); }
    mod git_index_publish { include!("ordinary_profile/git_index_publish.rs"); }
    pub(super) mod ordinary_pins_transfer { include!("ordinary_profile/ordinary_pins_transfer.rs"); }
    pub(super) mod personal_pins { include!("ordinary_profile/personal_pins.rs"); }
    pub(super) mod personal_profiles { include!("ordinary_profile/personal_profiles.rs"); }
    use dictation_recovery_store::{DictationRecoveryStore,RecoveryError};
    pub(crate) mod work_publication { include!("ordinary_profile/work_publication.rs"); }
    mod work_brands { include!("ordinary_profile/work_brands.rs"); }
    mod work_document_read { include!("ordinary_profile/work_document_read.rs"); }
    pub(crate) mod closed_work_library { include!("ordinary_profile/closed_work_library.rs"); }
    pub(crate) mod ordinary_control_grant { include!("ordinary_profile/ordinary_control_grant.rs"); }
    pub(crate) mod ordinary_control_relay { include!("ordinary_profile/ordinary_control_relay.rs"); }
    pub(crate) mod ordinary_finance_owner { include!("ordinary_profile/ordinary_finance_owner.rs"); }
    pub(crate) mod portable_sites_export { include!("ordinary_profile/portable_sites_export.rs"); }
    pub(crate) mod portable_code_export { include!("ordinary_profile/portable_code_export.rs"); }
    pub(crate) mod generation_history { include!("ordinary_profile/ordinary_sites_generation_history.rs"); }
    pub(super) mod ordinary_sites_generation_db { include!("ordinary_profile/ordinary_sites_generation_db.rs"); }
    pub(super) mod ordinary_sites_recovery_db { include!("ordinary_profile/ordinary_sites_recovery_db.rs"); }
    pub(super) mod ordinary_sites_recovery_files { include!("ordinary_profile/ordinary_sites_recovery_files.rs"); }
    pub(crate) mod ordinary_sites_owner { include!("ordinary_profile/ordinary_sites_owner.rs"); }
    pub(crate) mod ordinary_spaces_owner { include!("ordinary_profile/ordinary_spaces_owner.rs"); }
    pub(crate) mod ordinary_discovery_packages { include!("ordinary_profile/ordinary_discovery_packages.rs"); }
    pub(crate) mod ordinary_exec_config { include!("ordinary_profile/ordinary_exec_config.rs"); }
    pub(super) mod muse_live { include!("ordinary_profile/muse_live.rs"); }
    mod muse_dictation { include!("ordinary_profile/muse_dictation.rs"); }
    pub(super) mod voice_budget { include!("ordinary_profile/voice_budget.rs"); }
    pub(crate) mod work_transcription_http { include!("ordinary_profile/work_transcription_http.rs"); }
    pub(crate) mod native_billing { include!("ordinary_profile/native_billing.rs"); }
    pub(crate) mod cli_environment { include!("ordinary_profile/cli_environment.rs"); }
    pub(crate) mod closed_code_composer { include!("ordinary_profile/closed_code_composer.rs"); }
    mod fresh_controller { include!("ordinary_profile/fresh_controller.rs"); }
    pub use ordinary_history_find::tray_snapshot::SavedTraySnapshot;
    pub use ordinary_history_find::sidebar_collections::{SidebarCollection,SidebarChat};
    pub use ordinary_history_find::usage::SavedUsageAnalytics;
    pub use ordinary_history_find::imports::{SavedImports, SavedImportedChat, ImportCard, ImportMessage, ImportedChatImageArchive};
    mod ordinary_history_find {
        include!("ordinary_profile/ordinary_history_find.rs");
        include!("ordinary_profile/ordinary_code_snapshot.rs");
        include!("ordinary_profile/ordinary_search_projects.rs");
        pub(super) mod usage { use super::*; include!("ordinary_profile/native_usage_analytics.rs"); }
        include!("ordinary_profile/ordinary_project_pages.rs");
        include!("ordinary_profile/ordinary_sidebar_pages.rs");
        pub mod sidebar_collections {use super::*;include!("ordinary_profile/ordinary_sidebar_collections.rs");}
        include!("ordinary_profile/ordinary_code_bootstrap.rs");
        include!("ordinary_profile/goal_validation_source.rs");
        mod saved_history {include!("ordinary_profile/ordinary_saved_history.rs");}
        include!("ordinary_profile/ordinary_control_chat.rs");
        pub(super) mod tray_snapshot { use super::*; include!("ordinary_profile/ordinary_tray_snapshot.rs"); }
        pub(super) mod mobile_code_state { use super::*; include!("ordinary_profile/mobile_code_state.rs"); }
        include!("ordinary_profile/profile_activity.rs");
        include!("ordinary_profile/ordinary_imported_page.rs");
        pub(super) mod imports { use super::*; include!("ordinary_profile/ordinary_import_library.rs"); }
        include!("ordinary_profile/ordinary_task_page.rs");
        include!("ordinary_profile/ordinary_chat_search.rs");
        include!("ordinary_profile/closed_code_chat_search.rs");
        include!("ordinary_profile/ordinary_prompt_shelf.rs");
        include!("ordinary_profile/ordinary_draft_save.rs");
    }

    use crate::nt_file::{UnicodeString, ObjectAttributes, IoStatusBlock, NtCreateFile, NtSetInformationFile};
    const MARKER: &str = ".musebench-native-profile.json";
    const LOCK: &str = ".musebench-native-owner.lock";
    const ROOTS: &str = ".musebench-native-source-roots.json";
    const MAX_PATH_UNITS: usize = 32760;
    const MAX_COMPONENTS: usize = 256;
    const MAX_MARKER: usize = 4096;
    const SYNCHRONIZE: u32 = 0x0010_0000;
    const READ_ATTRIBUTES: u32 = 0x80;
    const FILE_DIRECTORY: u32 = 1;
    const FILE_NON_DIRECTORY: u32 = 0x40;
    const SYNCHRONOUS_NONALERT: u32 = 0x20;
    const OBJ_CASE_INSENSITIVE: u32 = 0x40;
    const OBJ_DONT_REPARSE: u32 = 0x1000;
    const FILE_OPEN: u32 = 1;
    const FILE_CREATE: u32 = 2;
    #[repr(C)]
    struct FileDispositionInformation { delete_file: u8 }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn QueryDosDeviceW(name: *const u16, target: *mut u16, length: u32) -> u32;
        fn GetFinalPathNameByHandleW(
            handle: *mut c_void,
            path: *mut u16,
            length: u32,
            flags: u32,
        ) -> u32;
        fn GetFileInformationByHandle(handle: *mut c_void, information: *mut u32) -> i32;
        fn GetVolumeInformationByHandleW(
            handle: *mut c_void,
            name: *mut u16,
            name_len: u32,
            serial: *mut u32,
            component: *mut u32,
            flags: *mut u32,
            filesystem: *mut u16,
            filesystem_len: u32,
        ) -> i32;
        fn GetDriveTypeW(root: *const u16) -> u32;
        fn CompareStringOrdinal(
            a: *const u16,
            alen: i32,
            b: *const u16,
            blen: i32,
            ignore_case: i32,
        ) -> i32;
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    struct Identity {
        volume: u64,
        file: u64,
    }
    #[derive(Debug, Clone)]
    struct RootFacts {
        guid_path: String,
        nt_path: String,
        identity: Identity,
    }
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Fault {
        Entropy,
        Leaf,
        Lock,
        MarkerWrite,
        MarkerSync,
        Return,
    }
    #[derive(Default)]
    struct Control {
        #[cfg(test)]
        fault: Option<Fault>,
        #[cfg(test)]
        before_leaf: Option<Box<dyn FnOnce()>>,
        #[cfg(test)]
        mapping: Option<Vec<u16>>,
        #[cfg(test)]
        target_opens: Option<Rc<Cell<usize>>>,
        #[cfg(test)]
        directory_opens: Option<Rc<RefCell<Vec<PathBuf>>>>,
    }
    impl Control {
        fn checkpoint(&self, stage: Fault) -> Result<(), ProfileError> {
            #[cfg(test)]
            if self.fault == Some(stage) {
                return Err(if stage == Fault::Entropy {
                    ProfileError::EntropyUnavailable
                } else {
                    ProfileError::CreationFailed
                });
            }
            let _ = stage;
            Ok(())
        }
        fn mapping(&self, drive: &str) -> Result<String, ProfileError> {
            #[cfg(test)]
            if let Some(units) = &self.mapping {
                return mapping_target(units);
            }
            query_mapping(drive)
        }
        fn target_open(&self) {
            #[cfg(test)]
            if let Some(count) = &self.target_opens {
                count.set(count.get() + 1);
            }
        }
        fn directory_open(&self, path: &Path) {
            #[cfg(test)]
            if let Some(paths) = &self.directory_opens {
                paths.borrow_mut().push(path.to_path_buf());
            }
            let _ = path;
            self.target_open();
        }
        fn before_leaf(&mut self) {
            #[cfg(test)]
            if let Some(hook) = self.before_leaf.take() {
                hook();
            }
        }
    }
    #[cfg(test)]
    type TestControl = Control;

    struct MappingLease {
        drive: String,
        target: String,
    }
    impl MappingLease {
        fn revalidate(&self) -> Result<(), ProfileError> {
            mapping_unchanged(&self.target, &query_mapping(&self.drive)?)
        }
    }
    struct DirectoryLease {
        file: File,
        facts: RootFacts,
    }
    impl DirectoryLease {
        fn from_file(file: File) -> Result<Self, ProfileError> {
            check_directory(&file)?;
            let facts = observe_root(&file)?;
            Ok(Self { file, facts })
        }
        fn revalidate(&self) -> Result<(), ProfileError> {
            check_directory(&self.file)?;
            let current = observe_root(&self.file)?;
            if current.identity != self.facts.identity
                || current.guid_path != self.facts.guid_path
                || current.nt_path != self.facts.nt_path
            {
                return Err(ProfileError::IdentityChanged);
            }
            Ok(())
        }
    }
    struct HeldPath {
        mapping: MappingLease,
        directories: Vec<DirectoryLease>,
    }
    pub(crate) struct OrdinaryModelWorkspace {
        pub(crate) cwd: PathBuf,
        held: Vec<DirectoryLease>,
    }
    impl HeldPath {
        fn last(&self) -> &DirectoryLease {
            self.directories.last().expect("root lease always present")
        }
        fn revalidate(&self) -> Result<(), ProfileError> {
            self.mapping.revalidate()?;
            root_predicate(
                &self.directories[0].facts,
                &(self.mapping.target.clone() + "\\"),
            )?;
            for directory in &self.directories {
                directory.revalidate()?;
            }
            for pair in self.directories.windows(2) {
                check_parent(&pair[0].facts, &pair[1].facts)?;
            }
            Ok(())
        }
        fn descend(&mut self, name: &str, control: &Control) -> Result<(), ProfileError> {
            let parent = self.last();
            let trace = PathBuf::from(&parent.facts.guid_path).join(name);
            control.directory_open(&trace);
            let child =
                DirectoryLease::from_file(open_relative(&parent.file, name, false, false)?)?;
            check_parent(&parent.facts, &child.facts)?;
            self.directories.push(child);
            Ok(())
        }
    }
    enum PolicySource {
        Fixed,
        #[cfg(test)]
        Test(PathBuf, PathBuf),
    }
    struct ProtectedBases {
        bases: [HeldPath; 2],
    }
    impl ProtectedBases {
        fn fixed() -> Result<Self, ProfileError> {
            use windows::Win32::UI::Shell::{FOLDERID_LocalAppData, FOLDERID_RoamingAppData};
            Self::from_paths(
                &known_folder(&FOLDERID_LocalAppData)?,
                &known_folder(&FOLDERID_RoamingAppData)?,
            )
        }
        fn from_paths(local: &Path, roaming: &Path) -> Result<Self, ProfileError> {
            // Private: production callers reach only fixed() above. Test-only
            // create_for_test supplies disposable fake paths, never this API.
            Ok(Self {
                bases: [pin_existing(local)?, pin_existing(roaming)?],
            })
        }
        fn rejects(&self, identity: Identity) -> bool {
            self.bases
                .iter()
                .any(|p| p.last().facts.identity == identity)
        }
        fn revalidate(&self) -> Result<(), ProfileError> {
            for base in &self.bases {
                base.revalidate()?;
            }
            Ok(())
        }
    }

    /// A private OS lease for a newly-created directory. This is neither an
    /// ordinary process admission nor evidence of descendant cleanup.
    ///
    /// ```compile_fail
    /// use musebench_platform::ordinary_profile::OrdinaryProfile;
    /// let forged = OrdinaryProfile {};
    /// ```
    /// ```compile_fail
    /// use musebench_platform::{ordinary_profile::OrdinaryProfile, profile::PilotProfile};
    /// fn fixture(owner: OrdinaryProfile) -> PilotProfile { owner.into() }
    /// ```
    /// ```compile_fail
    /// use musebench_platform::ordinary_profile::OrdinaryProfile;
    /// fn pretend(owner: &mut OrdinaryProfile) { owner.confirm_cleanup(true); }
    /// ```
    pub struct OrdinaryProfile {
        path: PathBuf,
        created_here: bool,
        // A failed preparation may have made directories; no retry can adopt them.
        source_roots: Mutex<SourceRootsState>,
        recovery_in_use: Mutex<bool>,
        appearance_in_use: Mutex<bool>,
        mobile_write: Mutex<bool>,
        mobile_pairing_active: std::sync::atomic::AtomicBool,
        desktop_policy_write: Mutex<bool>,
        // Held for one ephemeral Finance prediction. True fences later sends
        // after unconfirmed cleanup until this ordinary profile is reopened.
        pub(crate) finance_prediction_unconfirmed: Mutex<bool>,
        // A single Sites generation owns its sandbox admission through cleanup.
        pub(crate) sites_generation_unconfirmed: Mutex<bool>,
        sites_history_in_use: std::sync::atomic::AtomicBool,
        pub(crate) composer_prediction_unconfirmed: Mutex<bool>,
        pub(crate) temporary_chat_unconfirmed: Mutex<bool>,
        schedule_runtime_in_use: std::sync::atomic::AtomicBool,
        chain: HeldPath,
        protected: ProtectedBases,
        marker: File,
        marker_identity: Identity,
        marker_bytes: Vec<u8>,
        lock: File,
        lock_identity: Identity,
        // Retained only for a separately reviewed future process binding.
        #[cfg_attr(not(test), allow(dead_code))]
        generation: Zeroizing<[u8; 16]>,
        #[cfg_attr(not(test), allow(dead_code))]
        capability: Zeroizing<[u8; 32]>,
    }
    impl std::fmt::Debug for OrdinaryProfile {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("OrdinaryProfile(owned)")
        }
    }
    impl OrdinaryProfile {
        /// Explicit-new only; policy roots and OS observations cannot be supplied
        /// by a caller. No process or default profile is selected here.
        pub fn create(
            request: &NewOrdinaryProfileRequest,
            scope: RuntimeOwnerScope,
        ) -> Result<Self, ProfileError> {
            if scope != RuntimeOwnerScope::OrdinaryCodeCliOwned || request.mode() != OrdinaryProfileMode::New {
                return Err(ProfileError::InvalidRequest);
            }
            create_inner(request.path(), PolicySource::Fixed, Control::default())
        }
        /// Explicit existing native profile only; reacquires the actual OS lock.
        pub fn open_existing(request: &NewOrdinaryProfileRequest, scope: RuntimeOwnerScope) -> Result<Self, ProfileError> {
            if scope != RuntimeOwnerScope::OrdinaryCodeCliOwned || request.mode() != OrdinaryProfileMode::Existing { return Err(ProfileError::InvalidRequest); }
            reopen_inner(request.path(), PolicySource::Fixed)
        }
        pub fn data_dir(&self) -> &Path {
            &self.path
        }
        /// The explicit DOS profile path for the independent local companion.
        /// This does not open or transfer the profile lease.
        pub fn app_control_profile_path(&self) -> Result<PathBuf, ProfileError> {
            self.revalidate()?;
            let named=normalized_path(&self.chain.last().file,0)?;
            let path=PathBuf::from(named.strip_prefix(r"\\?\").ok_or(ProfileError::IdentityChanged)?);
            validated_parts(&path)?;
            let derived=pin_existing(&path)?;
            if derived.last().facts.identity!=self.chain.last().facts.identity || derived.last().facts.nt_path!=self.chain.last().facts.nt_path {
                return Err(ProfileError::IdentityChanged);
            }
            derived.revalidate()?;
            self.revalidate()?;
            Ok(path)
        }
        pub fn revalidate(&self) -> Result<(), ProfileError> {
            self.protected.revalidate()?;
            self.chain.revalidate()?;
            if self
                .chain
                .directories
                .iter()
                .any(|p| self.protected.rejects(p.facts.identity))
                || self.path != Path::new(&self.chain.last().facts.guid_path)
            {
                return Err(ProfileError::IdentityChanged);
            }
            let parent = &self.chain.last().file;
            let marker = open_relative(parent, MARKER, false, true)?;
            let lock = open_relative(parent, LOCK, false, true)?;
            check_regular(&marker, self.marker_identity)?;
            check_regular(&self.marker, self.marker_identity)?;
            check_regular(&lock, self.lock_identity)?;
            check_regular(&self.lock, self.lock_identity)?;
            if bounded_bytes(&self.marker)? != self.marker_bytes
                || bounded_bytes(&marker)? != self.marker_bytes
                || self
                    .lock
                    .metadata()
                    .map_err(|_| ProfileError::IdentityChanged)?
                    .len()
                    != 0
            {
                return Err(ProfileError::IdentityChanged);
            }
            Ok(())
        }
        fn hosting_fence_name(sequence: u16) -> Result<String, ProfileError> {
            if sequence >= 2048 { return Err(ProfileError::InvalidRequest); }
            Ok(format!("hosting-publication-{sequence:04}.json"))
        }

        fn hosting_fence_bytes(file: &File, identity: Identity) -> Result<Vec<u8>, ProfileError> {
            use std::io::Read;
            check_regular(file, identity)?;
            let size = file.metadata().map_err(|_| ProfileError::IdentityChanged)?.len();
            if !(1..=16384).contains(&size) { return Err(ProfileError::IdentityChanged); }
            let mut bytes = Vec::with_capacity(size as usize);
            file.take(16385).read_to_end(&mut bytes).map_err(|_| ProfileError::IdentityChanged)?;
            if bytes.len() as u64 != size { return Err(ProfileError::IdentityChanged); }
            check_regular(file, identity)?;
            Ok(bytes)
        }

        pub(crate) fn hosting_fence_identity(&self) -> Result<[u8; 16], ProfileError> {
            self.revalidate()?;
            let identity = self.chain.last().facts.identity;
            let mut bytes = [0; 16];
            bytes[..8].copy_from_slice(&identity.volume.to_le_bytes());
            bytes[8..].copy_from_slice(&identity.file.to_le_bytes());
            Ok(bytes)
        }

        pub(crate) fn hosting_fence_read(&self, sequence: u16) -> Result<Option<Vec<u8>>, ProfileError> {
            let name = Self::hosting_fence_name(sequence)?;
            self.revalidate()?;
            let result = match nt_open_shared(Some(&self.chain.last().file), &name, false, true, Some(1)) {
                Ok(file) => Some(Self::hosting_fence_bytes(&file, file_identity(&file)?)?),
                Err(ProfileError::MissingEntry) => None,
                Err(error) => return Err(error),
            };
            self.revalidate()?;
            Ok(result)
        }

        pub(crate) fn hosting_fence_read_all(&self) -> Result<Vec<Vec<u8>>, ProfileError> {
            self.revalidate()?;
            let mut sequences = Vec::new();
            let entries = std::fs::read_dir(&self.chain.last().facts.guid_path)
                .map_err(|_| ProfileError::IdentityChanged)?;
            for (index, entry) in entries.enumerate() {
                if index >= 100_000 { return Err(ProfileError::IdentityChanged); }
                let entry = entry.map_err(|_| ProfileError::IdentityChanged)?;
                let name = entry.file_name();
                let name = name.to_string_lossy();
                if !name.to_ascii_lowercase().starts_with("hosting-publication-") { continue; }
                let sequence = name.strip_prefix("hosting-publication-")
                    .and_then(|suffix| suffix.strip_suffix(".json"))
                    .and_then(|digits| digits.parse::<u16>().ok())
                    .ok_or(ProfileError::IdentityChanged)?;
                if name.as_ref() != Self::hosting_fence_name(sequence)?.as_str()
                    || sequences.len() >= 2048
                {
                    return Err(ProfileError::IdentityChanged);
                }
                sequences.push(sequence);
            }
            sequences.sort_unstable();
            // A missing middle record cannot be mistaken for the end of the log.
            let mut records = Vec::with_capacity(sequences.len());
            for (index, sequence) in sequences.into_iter().enumerate() {
                if index != sequence as usize { return Err(ProfileError::IdentityChanged); }
                records.push(self.hosting_fence_read(sequence)?.ok_or(ProfileError::IdentityChanged)?);
            }
            self.revalidate()?;
            Ok(records)
        }

        pub(crate) fn hosting_fence_create(&self, sequence: u16, bytes: &[u8]) -> Result<(), ProfileError> {
            use std::io::Write;
            let name = Self::hosting_fence_name(sequence)?;
            if !(1..=16384).contains(&bytes.len()) { return Err(ProfileError::InvalidRequest); }
            self.revalidate()?;
            let root = &self.chain.last().file;
            // FILE_CREATE provides exclusive admission. Partial writes remain
            // present and cause fail-closed reads after an interrupted append.
            let mut file = open_relative(root, &name, true, true)?;
            let identity = file_identity(&file)?;
            check_regular(&file, identity)?;
            file.write_all(bytes).map_err(|_| ProfileError::IdentityChanged)?;
            file.sync_all().map_err(|_| ProfileError::IdentityChanged)?;
            let readback = open_relative(root, &name, false, true)?;
            if Self::hosting_fence_bytes(&readback, identity)?.as_slice() != bytes {
                return Err(ProfileError::IdentityChanged);
            }
            check_regular(&file, identity)?;
            self.revalidate()?;
            Ok(())
        }

        #[cfg(test)]
        fn test_marker_bytes(&self) -> Vec<u8> {
            bounded_bytes(&self.marker).unwrap()
        }
        #[cfg(test)]
        fn test_identity(&self) -> Identity {
            self.chain.last().facts.identity
        }
        #[cfg(test)]
        fn test_session(&self) -> (String, String) {
            (hex(&self.generation[..]), hex(&self.capability[..]))
        }
        #[cfg(test)]
        fn test_marker_path(&self) -> PathBuf {
            self.path.join(MARKER)
        }
        #[cfg(test)]
        fn test_lock_path(&self) -> PathBuf {
            self.path.join(LOCK)
        }
        #[cfg(test)]
        fn test_rewrite_marker(&mut self, bytes: &[u8]) {
            use std::io::{Seek, SeekFrom};
            self.marker.set_len(0).unwrap();
            self.marker.seek(SeekFrom::Start(0)).unwrap();
            self.marker.write_all(bytes).unwrap();
            self.marker.sync_all().unwrap();
        }
    }
    // No Drop unlink/repair: all no-child leases release by File RAII, leaving
    // existing and partial new directories intact. Future process ownership must
    // retain this exact owner until its own authoritative Job cleanup receipt.

    // Stored in the original A2 owner so later launches on that same owner
    // re-use the original handles instead of trusting pre-existing names.
    enum SourceRootsState { Fresh, Failed, Ready(Arc<SourceRootHandles>) }
    mod database_access { include!("ordinary_profile/ordinary_database_access.rs"); }
    struct SourceRootHandles { opened_project_folders: Mutex<Vec<(String, Identity)>>, billing: Mutex<native_billing::Coordination>, database_access: database_access::DatabaseAccess, directories: [DirectoryLease; 4], descriptor: File, descriptor_identity: Identity, descriptor_bytes: Vec<u8>, code_write_epoch: std::sync::atomic::AtomicU64, chat_leases: Mutex<closed_code_composer::chat_leases::ChatOwners>, chat_journal: Mutex<closed_code_composer::chat_transactions::ChatJournal>, msp_open_intent: Mutex<std::sync::Weak<closed_code_composer::msp_session::OwnedBytes>>, work_write: Mutex<WorkWriteState> }
    enum WorkWriteState { Idle, Held, Unknown { _held: Vec<DirectoryLease>, _evidence: Option<File> } }
    #[derive(serde::Serialize, serde::Deserialize)]
    #[serde(deny_unknown_fields, rename_all = "camelCase")]
    struct StoredIdentity { volume_serial_number: String, file_index: String }
    impl StoredIdentity {
        fn from_identity(id: Identity) -> Self { Self { volume_serial_number:id.volume.to_string(), file_index:id.file.to_string() } }
        fn matches(&self, id: Identity) -> bool { self.volume_serial_number==id.volume.to_string() && self.file_index==id.file.to_string() }
    }
    #[derive(serde::Serialize, serde::Deserialize)]
    #[serde(deny_unknown_fields, rename_all = "camelCase")]
    struct RootsRecord { schema_version:u32, purpose:String, profile:StoredIdentity, roots:Vec<StoredRoot> }
    #[derive(serde::Serialize, serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct StoredRoot { name:String, identity:StoredIdentity }
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields, rename_all = "camelCase")]
    struct ProfileMarker { schema_version:u32, purpose:String, scope:String, profile_id:String, directory_identity:StoredIdentity }

    /// Fixed directory identities only; not worker, process, or I/O authority.
    #[allow(dead_code)]
    #[derive(Clone)]
    pub(crate) struct OrdinarySourceRoots {
        profile: Arc<OrdinaryProfile>,
        handles: Arc<SourceRootHandles>,
        work_controller: Option<Arc<WorkControllerScope>>,
    }
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) enum MigrationRoot { Data, Projects, NewProjects }
    /// A fresh private render session. The held directory chain prevents its
    /// replacement while the source owns jobs and renderer descendants.
    pub(crate) struct OrdinaryRenderLease {
        roots: OrdinarySourceRoots,
        name: String,
        session: DirectoryLease,
        children: [DirectoryLease; 3],
    }
    impl OrdinaryRenderLease {
        pub(crate) fn revalidate(&self) -> Result<(), ProfileError> {
            self.roots.revalidate()?;
            let parent = &self.roots.handles.directories[0];
            self.session.revalidate()?;
            check_parent(&parent.facts, &self.session.facts)?;
            let named = DirectoryLease::from_file(open_render_directory(&parent.file, &self.name, false)?)?;
            if named.facts.identity != self.session.facts.identity { return Err(ProfileError::IdentityChanged); }
            for (name, held) in ["staging", "artifacts", "jobs"].iter().zip(&self.children) {
                held.revalidate()?;
                check_parent(&self.session.facts, &held.facts)?;
                let named = DirectoryLease::from_file(open_render_directory(&self.session.file, name, false)?)?;
                if named.facts.identity != held.facts.identity { return Err(ProfileError::IdentityChanged); }
            }
            self.roots.revalidate()
        }
        pub(crate) fn directory(&self) -> Result<PathBuf, ProfileError> {
            self.revalidate()?;
            Ok(PathBuf::from(&self.session.facts.guid_path))
        }
    }
    /// Retained identity for the original offline Personal fixture storage.
    pub(crate) struct OrdinaryPersonalLease {
        roots: OrdinarySourceRoots,
        directory: DirectoryLease,
        marker: File,
        marker_identity: Identity,
        marker_bytes: Vec<u8>,
    }
    #[derive(serde::Serialize, serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct PersonalMarker { version:u32, purpose:String, source:StoredIdentity, personal:StoredIdentity }
    fn personal_marker_bytes(file: &File) -> Result<Vec<u8>, ProfileError> {
        use std::io::{Read, Seek, SeekFrom};
        let mut copy=file.try_clone().map_err(|_|ProfileError::IdentityChanged)?;
        copy.seek(SeekFrom::Start(0)).map_err(|_|ProfileError::IdentityChanged)?;
        let mut bytes=Vec::new();(&mut copy).take(4097).read_to_end(&mut bytes).map_err(|_|ProfileError::IdentityChanged)?;
        if bytes.len()>4096 {return Err(ProfileError::IdentityChanged);} Ok(bytes)
    }
    impl OrdinaryPersonalLease {
        pub(crate) fn open(roots: OrdinarySourceRoots) -> Result<Self, ProfileError> {
            const MARKER:&str=".ordinary-personal-v1.json";
            roots.revalidate()?;let source=&roots.handles.directories[0];
            let (directory,marker,marker_identity,marker_bytes)=match open_relative(&source.file,MARKER,false,true) {
                Ok(marker)=>{let id=file_identity(&marker)?;check_regular(&marker,id)?;let bytes=personal_marker_bytes(&marker)?;
                    let record:PersonalMarker=serde_json::from_slice(&bytes).map_err(|_|ProfileError::IdentityChanged)?;
                    let directory=DirectoryLease::from_file(open_render_directory(&source.file,"personal",false)?)?;
                    check_parent(&source.facts,&directory.facts)?;
                    if record.version!=1 || record.purpose!="MuseBench ordinary offline Personal" || !record.source.matches(source.facts.identity) || !record.personal.matches(directory.facts.identity){return Err(ProfileError::IdentityChanged);}
                    (directory,marker,id,bytes)
                },
                Err(ProfileError::MissingEntry)=>{let directory=DirectoryLease::from_file(open_render_directory(&source.file,"personal",true)?)?;check_parent(&source.facts,&directory.facts)?;
                    let bytes=serde_json::to_vec(&PersonalMarker{version:1,purpose:"MuseBench ordinary offline Personal".into(),source:StoredIdentity::from_identity(source.facts.identity),personal:StoredIdentity::from_identity(directory.facts.identity)}).map_err(|_|ProfileError::CreationFailed)?;
                    let mut marker=open_relative(&source.file,MARKER,true,true)?;let id=file_identity(&marker)?;check_regular(&marker,id)?;
                    use std::io::Write;marker.write_all(&bytes).map_err(|_|ProfileError::CreationFailed)?;marker.sync_all().map_err(|_|ProfileError::CreationFailed)?;
                    (directory,marker,id,bytes)
                },Err(e)=>return Err(e),
            };
            let owner=Self{roots,directory,marker,marker_identity,marker_bytes};owner.revalidate()?;Ok(owner)
        }
        pub(crate) fn revalidate(&self)->Result<(),ProfileError>{
            self.roots.revalidate()?;let source=&self.roots.handles.directories[0];self.directory.revalidate()?;check_parent(&source.facts,&self.directory.facts)?;
            let named=DirectoryLease::from_file(open_render_directory(&source.file,"personal",false)?)?;check_parent(&source.facts,&named.facts)?;
            if named.facts.identity!=self.directory.facts.identity{return Err(ProfileError::IdentityChanged);}
            let marker=open_relative(&source.file,".ordinary-personal-v1.json",false,true)?;check_regular(&marker,self.marker_identity)?;check_regular(&self.marker,self.marker_identity)?;
            if personal_marker_bytes(&marker)?!=self.marker_bytes{return Err(ProfileError::IdentityChanged);}self.roots.revalidate()
        }
    }
    include!("ordinary_profile/closed_work_runtime_scope.rs");
    const SOURCE_ROOT_NAMES: [&str; 4] = ["source-data", "projects", "new-projects", "cli-profile"];
    #[allow(dead_code)]
    impl OrdinarySourceRoots {
        pub(crate) fn create_render_lease(&self) -> Result<OrdinaryRenderLease, ProfileError> {
            self.revalidate()?;
            let mut random = [0u8; 16];
            getrandom::fill(&mut random).map_err(|_| ProfileError::CreationFailed)?;
            let name = format!("render-{}", hex(&random));
            let parent = &self.handles.directories[0];
            let session = DirectoryLease::from_file(open_render_directory(&parent.file, &name, true)?)?;
            check_parent(&parent.facts, &session.facts)?;
            let mut children = Vec::new();
            for name in ["staging", "artifacts", "jobs"] {
                let child = DirectoryLease::from_file(open_render_directory(&session.file, name, true)?)?;
                check_parent(&session.facts, &child.facts)?;
                children.push(child);
            }
            let lease = OrdinaryRenderLease { roots:self.clone(), name, session, children:children.try_into().map_err(|_| ProfileError::CreationFailed)? };
            lease.revalidate()?;
            Ok(lease)
        }
        /// First use creates fixed names through the held parent. Repeated use
        /// only clones retained original handles after fresh revalidation.
        pub(crate) fn prepare(profile: Arc<OrdinaryProfile>) -> Result<Self, ProfileError> {
            let handles = {
                let mut state = profile.source_roots.lock().map_err(|_| ProfileError::IdentityChanged)?;
                match &*state {
                    SourceRootsState::Ready(handles) => Arc::clone(handles),
                    SourceRootsState::Failed => return Err(ProfileError::Collision),
                    SourceRootsState::Fresh => {
                        // Set before effects: failures never adopt residual names.
                        *state = SourceRootsState::Failed;
                        profile.revalidate()?;
                        let parent = profile.chain.last();
                        let mut roots = Vec::with_capacity(SOURCE_ROOT_NAMES.len());
                        for name in SOURCE_ROOT_NAMES {
                            profile.revalidate()?;
                            let child = DirectoryLease::from_file(open_relative(&parent.file, name, true, false)?)?;
                            check_parent(&parent.facts, &child.facts)?;
                            if profile.protected.rejects(child.facts.identity) || roots.iter().any(|other: &DirectoryLease| other.facts.identity == child.facts.identity) {
                                return Err(ProfileError::ProtectedProfile);
                            }
                            roots.push(child);
                        }
                        let directories: [DirectoryLease; 4] = roots.try_into().map_err(|_| ProfileError::CreationFailed)?;
                        let record = RootsRecord { schema_version:1, purpose:"MuseBench native ordinary source roots".into(), profile:StoredIdentity::from_identity(parent.facts.identity), roots:SOURCE_ROOT_NAMES.iter().zip(&directories).map(|(name, directory)| StoredRoot {name:(*name).into(), identity:StoredIdentity::from_identity(directory.facts.identity)}).collect() };
                        let descriptor_bytes = serde_json::to_vec(&record).map_err(|_| ProfileError::CreationFailed)?;
                        if descriptor_bytes.len()>MAX_MARKER { return Err(ProfileError::CreationFailed); }
                        let mut descriptor = open_relative(&parent.file, ROOTS, true, true)?;
                        let descriptor_identity = file_identity(&descriptor)?;check_regular(&descriptor, descriptor_identity)?;
                        descriptor.write_all(&descriptor_bytes).map_err(|_| ProfileError::CreationFailed)?;
                        descriptor.sync_all().map_err(|_| ProfileError::CreationFailed)?;
                        let handles = Arc::new(SourceRootHandles { opened_project_folders: Default::default(), billing:Default::default(), database_access: Default::default(), directories, descriptor, descriptor_identity, descriptor_bytes, code_write_epoch: Default::default(), chat_leases:Default::default(),chat_journal:Default::default(), msp_open_intent: Default::default(),work_write: Mutex::new(WorkWriteState::Idle) });
                        *state = SourceRootsState::Ready(Arc::clone(&handles));
                        handles
                    }
                }
            };
            let owner = Self { profile, handles, work_controller:None };
            if let Err(error) = owner.revalidate() {
                if let Ok(mut state) = owner.profile.source_roots.lock() { *state = SourceRootsState::Failed; }
                return Err(error);
            }
            Ok(owner)
        }
        pub(crate) fn revalidate(&self) -> Result<(), ProfileError> {
            self.profile.revalidate()?;
            let parent = self.profile.chain.last();
            let descriptor = open_relative(&parent.file, ROOTS, false, true)?;
            check_regular(&descriptor, self.handles.descriptor_identity)?;
            check_regular(&self.handles.descriptor, self.handles.descriptor_identity)?;
            if bounded_bytes(&descriptor)? != self.handles.descriptor_bytes || bounded_bytes(&self.handles.descriptor)? != self.handles.descriptor_bytes { return Err(ProfileError::IdentityChanged); }
            for (name, held) in SOURCE_ROOT_NAMES.iter().zip(&self.handles.directories) {
                held.revalidate()?;
                check_parent(&parent.facts, &held.facts)?;
                if self.profile.protected.rejects(held.facts.identity) { return Err(ProfileError::ProtectedProfile); }
                let current = DirectoryLease::from_file(open_relative(&parent.file, name, false, false)?)?;
                check_parent(&parent.facts, &current.facts)?;
                if current.facts.identity != held.facts.identity
                    || !same_path(&current.facts.guid_path, &held.facts.guid_path)
                    || !same_path(&current.facts.nt_path, &held.facts.nt_path) {
                    return Err(ProfileError::IdentityChanged);
                }
            }
            if let Some(controller)=&self.work_controller {controller.revalidate()?;}
            self.profile.revalidate()
        }
        /// Acquire only existing destination directories for one selected Work item.
        /// This prerequisite does not grant the source permission to mutate.
        #[allow(dead_code)]
        pub(crate) fn acquire_work_write(&self, item_id: &str) -> Result<OrdinaryWorkWriteLease, ProfileError> {
            self.acquire_work_journal(item_id,false)
        }
        fn acquire_work_journal(&self, item_id: &str, create:bool) -> Result<OrdinaryWorkWriteLease, ProfileError> {
            self.acquire_work_destinations(item_id,create,true)
        }
        fn acquire_work_destinations(&self, item_id:&str,create:bool,document:bool) -> Result<OrdinaryWorkWriteLease,ProfileError> {
            if !work_item_uuid(item_id) { return Err(ProfileError::InvalidRequest); }
            self.revalidate()?;
            {
                let mut state = self.handles.work_write.lock().map_err(|_| ProfileError::IdentityChanged)?;
                if !matches!(*state, WorkWriteState::Idle) { return Err(ProfileError::Collision); }
                *state = WorkWriteState::Held;
            }
            use sha2::{Digest, Sha256};
            let digest = format!("{:x}", Sha256::digest(item_id.as_bytes()));
            let mut names = vec!["work".to_owned()];
            if document { names.extend(["documents".to_owned(), digest, "snapshots".to_owned()]); }
            // Construct the guard before any fallible open so only its Drop can
            // release admission; a competing acquire cannot be overwritten.
            let mut lease = OrdinaryWorkWriteLease { roots: OrdinarySourceRoots { profile: self.profile.clone(), handles: self.handles.clone(), work_controller:None }, item_id: item_id.to_owned(), names, held: Vec::with_capacity(4), dispatched: false, publication_unknown: false, evidence: None };
            for (index,name) in lease.names.iter().enumerate() {
                let parent = lease.held.last().unwrap_or(&self.handles.directories[0]);
                let file=if create && index>=2 {
                    open_relative(&parent.file,name,true,false)?
                }else{
                    match open_relative(&parent.file,name,false,false) {
                        Err(ProfileError::MissingEntry) if create=>open_relative(&parent.file,name,true,false)?,
                        result=>result?,
                    }
                };
                let child = DirectoryLease::from_file(file)?;
                check_parent(&parent.facts, &child.facts)?;
                lease.held.push(child);
            }
            lease.revalidate()?;
            Ok(lease)
        }
        pub(crate) fn recovery_store(&self) -> Result<DictationRecoveryStore,RecoveryError> { DictationRecoveryStore::open(self.profile.clone()) }
        pub(crate) fn data_dir(&self) -> &Path { Path::new(&self.handles.directories[0].facts.guid_path) }
        pub(crate) fn projects_dir(&self) -> &Path { Path::new(&self.handles.directories[1].facts.guid_path) }
        pub(crate) fn new_projects_dir(&self) -> &Path { Path::new(&self.handles.directories[2].facts.guid_path) }
        pub(crate) fn model_workspace(&self, requested: &str) -> Result<OrdinaryModelWorkspace, ProfileError> {
            let workspace = self.hold_project_workspace(requested)?;
            self.check_model_workspace(&workspace)?;
            Ok(workspace)
        }
        fn hold_project_workspace(&self, requested: &str) -> Result<OrdinaryModelWorkspace, ProfileError> {
            self.revalidate()?;
            let workspace=self.open_checked_project_child(requested)?;
            self.check_project_workspace(&workspace)?;
            Ok(workspace)
        }
        // Callers reading many saved owners keep the common roots leased and
        // revalidate those roots around their batch. Every child still opens
        // relative to those handles and is checked against its actual parent.
        fn open_checked_project_child(&self,requested:&str)->Result<OrdinaryModelWorkspace,ProfileError>{
            if requested.encode_utf16().count() > MAX_PATH_UNITS || requested.contains(['/', '\0']) {
                return Err(ProfileError::InvalidRequest);
            }
            for root in &self.handles.directories[1..=2] {
                let dos = normalized_path(&root.file, 0)?;
                let aliases = [dos.strip_prefix(r"\\?\").unwrap_or(&dos), &dos, &root.facts.guid_path];
                // Only open children relative to retained handles. Project paths may
                // come back from the original controller in either drive or volume form.
                for alias in aliases {
                    let mut parts = requested.split('\\');
                    if !alias.split('\\').all(|expected| parts.next().is_some_and(|part| same_path(part, expected))) {
                        continue;
                    }
                    let mut held: Vec<DirectoryLease> = Vec::new();
                    for part in parts {
                        if held.len() == MAX_COMPONENTS {
                            return Err(ProfileError::InvalidRequest);
                        }
                        let parent = held.last().unwrap_or(root);
                        let child = DirectoryLease::from_file(open_render_directory(&parent.file, part, false)?)?;
                        check_parent(&parent.facts, &child.facts)?;
                        held.push(child);
                    }
                    let cwd = normalized_path(&held.last().unwrap_or(root).file, 0)?;
                    let workspace = OrdinaryModelWorkspace { cwd: PathBuf::from(cwd), held };
                    return Ok(workspace);
                }
            }
            Err(ProfileError::InvalidRequest)
        }

        fn check_project_workspace(&self, workspace: &OrdinaryModelWorkspace) -> Result<(), ProfileError> {
            self.revalidate()?;
            Self::revalidate_project_child(workspace)
        }
        fn revalidate_project_child(workspace:&OrdinaryModelWorkspace)->Result<(),ProfileError>{
            for directory in &workspace.held { directory.revalidate()?; }
            Ok(())
        }
        pub(crate) fn check_model_workspace(&self, workspace: &OrdinaryModelWorkspace) -> Result<(), ProfileError> {
            self.check_project_workspace(workspace)?;
            self.check_cli_billing()
        }
        pub(crate) fn cli_profile(&self) -> &Path { Path::new(&self.handles.directories[3].facts.guid_path) }
        /// Node resolves a volume GUID to a drive path. Supply the drive spelling
        /// only after checking it resolves to the directory held by this owner.
        pub(crate) fn work_rehome_paths(&self) -> Result<(String, String), ProfileError> {
            self.revalidate()?;
            Ok((self.checked_source_alias(0)?, self.checked_source_alias(2)?))
        }
        pub(crate) fn migration_projects_path(&self) -> Result<PathBuf, ProfileError> {
            self.revalidate()?;
            self.checked_source_alias(1).map(PathBuf::from)
        }
        fn checked_source_alias(&self, index: usize) -> Result<String, ProfileError> {
                let held = &self.handles.directories[index];
                let final_path = normalized_path(&held.file, 0)?;
                let alias = final_path.strip_prefix(r"\\?\").ok_or(ProfileError::UnsupportedDriveMapping)?;
                let resolved = pin_existing(Path::new(alias))?;
                if resolved.last().facts.identity != held.facts.identity {
                    return Err(ProfileError::IdentityChanged);
                }
                resolved.revalidate()?;
                Ok(alias.to_owned())
        }
        pub(crate) fn check_migration_source_separation(&self, source_fixture:&Path)->Result<(),ProfileError> {
            let source=pin_existing(source_fixture)?;
            let target=&self.profile.chain;
            if target.directories.iter().any(|d|d.facts.identity==source.last().facts.identity)
                || source.directories.iter().any(|d|d.facts.identity==target.last().facts.identity) {
                return Err(ProfileError::InvalidRequest);
            }
            source.revalidate()?;
            self.revalidate()
        }
        pub(crate) fn profile_directory(&self) -> &Path { self.profile.data_dir() }
        pub(crate) fn migration_root_identity(&self) -> String { format!("{}:{}", self.profile.chain.last().facts.identity.volume, self.profile.chain.last().facts.identity.file) }
        pub(crate) fn migration_receipt_path(&self) -> PathBuf { self.profile.data_dir().join("migration-receipt.json") }
        pub(crate) fn migration_commit_path(&self) -> PathBuf { self.profile.data_dir().join("migration-commit.json") }
        #[cfg(test)]
        pub(crate) fn create_migration_receipt(&self) -> Result<File, ProfileError> {
            self.revalidate()?;
            let root = &self.profile.chain.last().file;
            match open_relative(root, "migration-receipt.json", false, true) { Err(ProfileError::MissingEntry) => {}, _ => return Err(ProfileError::Collision) }
            let file = open_relative(root, "migration-receipt.json", true, true)?;
            check_regular(&file, file_identity(&file)?)?;
            if file.metadata().map_err(|_| ProfileError::IdentityChanged)?.len() != 0 { return Err(ProfileError::Collision); }
            self.revalidate()?;
            Ok(file)
        }
        pub(crate) fn read_migration_receipt(&self) -> Result<Vec<u8>, ProfileError> {
            self.revalidate()?;
            use std::io::Read;
            let file = open_relative(&self.profile.chain.last().file, "migration-receipt.json", false, true)?;
            let id = file_identity(&file)?; check_regular(&file, id)?;
            let size = file.metadata().map_err(|_| ProfileError::IdentityChanged)?.len();
            if size == 0 || size > 1024 * 1024 { return Err(ProfileError::IdentityChanged); }
            let mut bytes = Vec::with_capacity(size as usize);
            file.take(1024 * 1024 + 1).read_to_end(&mut bytes).map_err(|_| ProfileError::IdentityChanged)?;
            if bytes.len() as u64 != size { return Err(ProfileError::IdentityChanged); }
            self.revalidate()?;
            Ok(bytes)
        }
        pub(crate) fn publish_migration_receipt(&self, bytes: &[u8]) -> Result<File, ProfileError> {
            self.create_profile_record("migration-receipt.json", bytes)
        }
        pub(crate) fn create_migration_commit(&self, bytes: &[u8]) -> Result<File, ProfileError> {
            self.create_profile_record("migration-commit.json", bytes)
        }
        pub(crate) fn read_migration_commit(&self) -> Result<Vec<u8>, ProfileError> {
            self.revalidate()?;
            use std::io::Read;
            let file = open_relative(&self.profile.chain.last().file, "migration-commit.json", false, true)?;
            let id = file_identity(&file)?; check_regular(&file, id)?;
            let size = file.metadata().map_err(|_| ProfileError::IdentityChanged)?.len();
            if size == 0 || size > 1024 * 1024 { return Err(ProfileError::IdentityChanged); }
            let mut bytes = Vec::with_capacity(size as usize);
            file.take(1024 * 1024 + 1).read_to_end(&mut bytes).map_err(|_| ProfileError::IdentityChanged)?;
            if bytes.len() as u64 != size { return Err(ProfileError::IdentityChanged); }
            self.revalidate()?;
            Ok(bytes)
        }
        // Ordinary read handles share writes with a record's creator. Rollback
        // must instead exclude writers and renames through its last removal.
        fn pin_rollback_record(&self, name: &'static str) -> Result<File, ProfileError> {
            self.revalidate()?;
            let root = &self.profile.chain.last().file;
            let file = nt_open_shared_inner(Some(root), name, false, true, Some(1), false)?;
            check_regular(&file, file_identity(&file)?)?;
            self.revalidate()?;
            Ok(file)
        }
        pub(crate) fn pin_migration_plan(&self) -> Result<File, ProfileError> {
            self.pin_rollback_record("migration-receipt.json")
        }
        pub(crate) fn pin_migration_commit(&self) -> Result<File, ProfileError> {
            self.pin_rollback_record("migration-commit.json")
        }
        pub(crate) fn pin_rollback_start(&self) -> Result<File, ProfileError> {
            self.pin_rollback_record("migration-rollback.json")
        }
        pub(crate) fn create_migration_rollback(&self, bytes: &[u8]) -> Result<File, ProfileError> { self.create_profile_record("migration-rollback.json", bytes) }
        pub(crate) fn read_migration_rollback(&self) -> Result<Vec<u8>, ProfileError> { self.read_profile_record("migration-rollback.json") }
        pub(crate) fn create_migration_rollback_complete(&self, bytes: &[u8]) -> Result<File, ProfileError> { self.create_profile_record("migration-rollback-complete.json", bytes) }
        pub(crate) fn read_migration_rollback_complete(&self) -> Result<Vec<u8>, ProfileError> { self.read_profile_record("migration-rollback-complete.json") }
        pub(crate) fn create_migration_output_intent(&self, key: &str, bytes: &[u8]) -> Result<File, ProfileError> {
            if key.len()!=64 || !key.bytes().all(|b|b.is_ascii_digit()||(b'a'..=b'f').contains(&b)) { return Err(ProfileError::InvalidRequest); }
            self.create_profile_record(&format!("migration-output-{key}.json"),bytes)
        }
        pub(crate) fn read_migration_output_intent(&self, key: &str) -> Result<Vec<u8>, ProfileError> {
            if key.len()!=64 || !key.bytes().all(|b|b.is_ascii_digit()||(b'a'..=b'f').contains(&b)) { return Err(ProfileError::InvalidRequest); }
            self.read_profile_record(&format!("migration-output-{key}.json"))
        }
        pub(crate) fn create_migration_directory_intent(&self, key: &str, bytes: &[u8]) -> Result<File, ProfileError> {
            if key.len()!=64 || !key.bytes().all(|b|b.is_ascii_digit()||(b'a'..=b'f').contains(&b)) { return Err(ProfileError::InvalidRequest); }
            self.create_profile_record(&format!("migration-directory-{key}.json"),bytes)
        }
        pub(crate) fn read_migration_directory_intent(&self, key: &str) -> Result<Vec<u8>, ProfileError> {
            if key.len()!=64 || !key.bytes().all(|b|b.is_ascii_digit()||(b'a'..=b'f').contains(&b)) { return Err(ProfileError::InvalidRequest); }
            self.read_profile_record(&format!("migration-directory-{key}.json"))
        }
        // Publish records only after the complete bytes are durable and checked.
        // A crashed writer leaves either no final name or one complete record.
        fn create_profile_record(&self, name: &str, bytes: &[u8]) -> Result<File, ProfileError> {
            self.create_profile_record_with_boundary(name, bytes, |_| Ok(()))
        }
        fn create_profile_record_with_boundary(&self, name: &str, bytes: &[u8],
            mut boundary: impl FnMut(&str) -> Result<(), ProfileError>) -> Result<File, ProfileError> {
            use std::io::Write;
            use std::os::windows::fs::FileExt;
            if bytes.is_empty() || bytes.len() > 1024 * 1024 { return Err(ProfileError::InvalidRequest); }
            self.revalidate()?;
            let root = &self.profile.chain.last().file;
            match open_relative(root, name, false, true) {
                Err(ProfileError::MissingEntry) => {},
                Ok(_) => return Err(ProfileError::Collision),
                Err(error) => return Err(error),
            }
            let mut nonce = [0u8; 16];
            getrandom::fill(&mut nonce).map_err(|_| ProfileError::EntropyUnavailable)?;
            let staging = format!(".migration-record-{}.tmp", hex(&nonce));
            boundary("create")?;
            let mut file = nt_open_shared_inner(Some(root), &staging, true, true, Some(0), true)?;
            // Windows may report zero links while deletion is pending. Check the
            // sole link on this exclusive new handle first, then arm cleanup.
            let identity = file_identity(&file).and_then(|identity| {
                check_regular(&file, identity)?;
                Ok(identity)
            }).map_err(|error| rename_failure_with_cleanup(error, true, || mark_delete_on_close(&file)))?;
            mark_delete_on_close(&file).map_err(|_| ProfileError::CleanupUnknownAfterCreationFailed)?;
            boundary("write")?;
            file.write_all(bytes).map_err(|_| ProfileError::IdentityChanged)?;
            boundary("sync")?;
            file.sync_all().map_err(|_| ProfileError::IdentityChanged)?;
            boundary("reopen")?;
            if file.metadata().map_err(|_| ProfileError::IdentityChanged)?.len() != bytes.len() as u64 {
                return Err(ProfileError::IdentityChanged);
            }
            let mut offset = 0usize;
            let mut buffer = [0u8; 8192];
            while offset < bytes.len() {
                let wanted = (bytes.len() - offset).min(buffer.len());
                let n = file.seek_read(&mut buffer[..wanted], offset as u64).map_err(|_| ProfileError::IdentityChanged)?;
                if n == 0 || buffer[..n] != bytes[offset..offset + n] { return Err(ProfileError::IdentityChanged); }
                offset += n;
            }
            if file_identity(&file)? != identity || file_information(&file)?[10] > 1 {
                return Err(ProfileError::IdentityChanged);
            }
            self.revalidate()?;
            // Clear delete disposition immediately before the atomic no-replace rename.
            // A crash in this narrow interval can leave only an untrusted staging file.
            boundary("rename")?;
            ordinary_pins_transfer::retain_created_file(&file)?;
            if let Err(error) = fresh_controller::rename_new(&file, name) {
                // Never delete a published file after an uncertain rename.
                let still_staged = normalized_path(&file, 0).ok().is_some_and(|actual| {
                    normalized_path(root, 0).ok().is_some_and(|parent| {
                        same_path(&actual, &format!("{parent}\\{staging}"))
                    })
                });
                return Err(rename_failure_with_cleanup(error, still_staged, || mark_delete_on_close(&file)));
            }
            check_regular(&file, identity)?;
            self.revalidate()?;
            Ok(file)
        }
        fn read_profile_record(&self, name: &str) -> Result<Vec<u8>, ProfileError> {
            self.revalidate()?; use std::io::Read;
            let file = open_relative(&self.profile.chain.last().file, name, false, true)?; let id = file_identity(&file)?; check_regular(&file, id)?;
            let size = file.metadata().map_err(|_| ProfileError::IdentityChanged)?.len(); if size == 0 || size > 1024 * 1024 { return Err(ProfileError::IdentityChanged); }
            let mut bytes=Vec::with_capacity(size as usize); file.take(1024*1024+1).read_to_end(&mut bytes).map_err(|_|ProfileError::IdentityChanged)?;
            if bytes.len() as u64 != size { return Err(ProfileError::IdentityChanged); } self.revalidate()?; Ok(bytes)
        }
        pub(crate) fn require_empty_for_migration(&self) -> Result<(), ProfileError> {
            self.revalidate()?;
            for directory in &self.handles.directories {
                if std::fs::read_dir(&directory.facts.guid_path).map_err(|_| ProfileError::IdentityChanged)?.next().is_some() {
                    return Err(ProfileError::Collision);
                }
            }
            self.revalidate()
        }
        /// Create a file beneath the held source-data directory after migration
        /// admission has proved the entire destination profile is empty.
        pub(crate) fn create_migration_file(&self, relative: &str) -> Result<File, ProfileError> {
            self.create_migration_file_at(MigrationRoot::Data, relative)
        }
        pub(crate) fn create_migration_file_at(&self, root: MigrationRoot, relative: &str) -> Result<File, ProfileError> {
            self.revalidate()?;
            let (parent, held, name) = self.migration_parent(root, relative, false)?;
            let output = open_relative(&parent, &name, true, true)?;
            check_regular(&output, file_identity(&output)?)?;
            if output.metadata().map_err(|_| ProfileError::IdentityChanged)?.len() != 0 {
                return Err(ProfileError::Collision);
            }
            for directory in &held { directory.revalidate()?; }
            self.revalidate()?;
            Ok(output)
        }
        /// Newly created output remains delete-pending until verified on this handle.
        pub(crate) fn create_pending_migration_file_at(&self, root: MigrationRoot, relative: &str) -> Result<(File,String), ProfileError> {
            self.revalidate()?;
            let (parent, held, name) = self.migration_parent(root, relative, false)?;
            let file = nt_open_shared_inner(Some(&parent), &name, true, true, Some(0), true)?;
            let id = file_identity(&file)?;
            check_regular(&file, id)?;
            // The exclusive creator denies other openers. Windows can report
            // zero links while delete disposition is set, so check the sole
            // link before marking and accept at most one while pending.
            mark_delete_on_close(&file)?;
            if file.metadata().map_err(|_|ProfileError::IdentityChanged)?.len()!=0 { return Err(ProfileError::Collision); }
            for directory in &held { directory.revalidate()?; }
            self.revalidate()?;
            Ok((file, format!("{}:{}",id.volume,id.file)))
        }
        pub(crate) fn finish_pending_migration_file(&self, file:&File, expected_identity:&str, expected_sha256:&str, expected_bytes:u64) -> Result<(), ProfileError> {
            use std::os::windows::fs::FileExt;
            use sha2::{Digest,Sha256};
            self.revalidate()?;
            let id=file_identity(file)?;
            if file_information(file)?[10]>1 {return Err(ProfileError::IdentityChanged);}
            if format!("{}:{}",id.volume,id.file)!=expected_identity || file.metadata().map_err(|_|ProfileError::IdentityChanged)?.len()!=expected_bytes {return Err(ProfileError::IdentityChanged);}
            let mut digest=Sha256::new(); let mut offset=0u64; let mut buffer=[0u8;65536];
            while offset<expected_bytes {
                let length=(expected_bytes-offset).min(buffer.len() as u64) as usize;
                let n=file.seek_read(&mut buffer[..length],offset).map_err(|_|ProfileError::IdentityChanged)?;
                if n==0{return Err(ProfileError::IdentityChanged);}
                digest.update(&buffer[..n]); offset+=n as u64;
            }
            if file_identity(file)?!=id || file_information(file)?[10]>1 {return Err(ProfileError::IdentityChanged);}
            if file.metadata().map_err(|_|ProfileError::IdentityChanged)?.len()!=expected_bytes || format!("{:x}",digest.finalize())!=expected_sha256 {return Err(ProfileError::IdentityChanged);}
            self.revalidate()?;
            ordinary_pins_transfer::retain_created_file(file)?;
            check_regular(file,id)?;
            self.revalidate()
        }
        pub(crate) fn migration_file_matches(&self, relative: &str, expected_sha256: &str, expected_bytes: u64) -> Result<Option<bool>, ProfileError> {
            self.migration_file_matches_at(MigrationRoot::Data, relative, expected_sha256, expected_bytes)
        }
        pub(crate) fn migration_file_matches_at(&self, root: MigrationRoot, relative: &str, expected_sha256: &str, expected_bytes: u64) -> Result<Option<bool>, ProfileError> {
            use std::io::Read;
            use sha2::{Digest, Sha256};
            let (parent, held, name) = match self.migration_parent(root, relative, false) { Ok(value)=>value, Err(ProfileError::MissingEntry)=>return Ok(None), Err(error)=>return Err(error) };
            let file = match open_relative(&parent, &name, false, true) {
                Ok(file) => file,
                Err(ProfileError::MissingEntry) => return Ok(None),
                Err(error) => return Err(error),
            };
            check_regular(&file, file_identity(&file)?)?;
            if file.metadata().map_err(|_| ProfileError::IdentityChanged)?.len() != expected_bytes { return Ok(Some(false)); }
            let mut hash = Sha256::new(); let mut count = 0u64; let mut buffer = [0u8; 65536];
            let mut input = file;
            loop { let n = input.read(&mut buffer).map_err(|_| ProfileError::IdentityChanged)?; if n == 0 { break; } count = count.checked_add(n as u64).ok_or(ProfileError::IdentityChanged)?; if count > expected_bytes { return Ok(Some(false)); } hash.update(&buffer[..n]); }
            for directory in &held { directory.revalidate()?; }
            self.revalidate()?;
            Ok(Some(count == expected_bytes && format!("{:x}", hash.finalize()) == expected_sha256))
        }
        pub(crate) fn migration_file_identity_at(&self, root: MigrationRoot, relative: &str) -> Result<Option<String>, ProfileError> {
            let (parent, held, name) = match self.migration_parent(root, relative, false) { Ok(value)=>value, Err(ProfileError::MissingEntry)=>return Ok(None), Err(error)=>return Err(error) };
            let file = match open_relative(&parent, &name, false, true) { Ok(file)=>file, Err(ProfileError::MissingEntry)=>return Ok(None), Err(error)=>return Err(error) };
            let id = file_identity(&file)?; check_regular(&file, id)?;
            for directory in &held { directory.revalidate()?; }
            self.revalidate()?;
            Ok(Some(format!("{}:{}", id.volume, id.file)))
        }
        pub(crate) fn migration_file_facts_at(&self, root: MigrationRoot, relative: &str) -> Result<Option<(String,u64)>, ProfileError> {
            let (parent,held,name)=match self.migration_parent(root,relative,false){Ok(value)=>value,Err(ProfileError::MissingEntry)=>return Ok(None),Err(error)=>return Err(error)};
            let file=match open_relative(&parent,&name,false,true){Ok(file)=>file,Err(ProfileError::MissingEntry)=>return Ok(None),Err(error)=>return Err(error)};
            let id=file_identity(&file)?;check_regular(&file,id)?;let size=file.metadata().map_err(|_|ProfileError::IdentityChanged)?.len();
            for directory in &held{directory.revalidate()?;}self.revalidate()?;
            Ok(Some((format!("{}:{}",id.volume,id.file),size)))
        }
        pub(crate) fn remove_migration_empty_file_if_owned_at(&self, root: MigrationRoot, relative: &str, expected_identity: &str) -> Result<(), ProfileError> {
            self.revalidate()?;let (parent,held,name)=match self.migration_parent(root,relative,false){Ok(value)=>value,Err(ProfileError::MissingEntry)=>return Ok(()),Err(error)=>return Err(error)};
            let file=match open_relative_for_delete(&parent,&name,true){Ok(file)=>file,Err(ProfileError::MissingEntry)=>return Ok(()),Err(error)=>return Err(error)};
            let id=file_identity(&file)?;check_regular(&file,id)?;
            if format!("{}:{}",id.volume,id.file)!=expected_identity||file.metadata().map_err(|_|ProfileError::IdentityChanged)?.len()!=0{return Err(ProfileError::IdentityChanged);}
            for directory in &held{directory.revalidate()?;}self.revalidate()?;mark_delete_on_close(&file)?;self.revalidate()?;Ok(())
        }
        pub(crate) fn migration_directory_identity_at(&self, root: MigrationRoot, relative: &str) -> Result<Option<String>, ProfileError> {
            if relative.is_empty() || relative.len() > 1024 || relative.split('/').any(|part| part.is_empty() || part == "." || part == ".." || part.contains(['\\', ':', '\0'])) { return Err(ProfileError::InvalidRequest); }
            let parts: Vec<_> = relative.split('/').collect();
            let root_index = match root { MigrationRoot::Data => 0, MigrationRoot::Projects => 1, MigrationRoot::NewProjects => 2 };
            let mut parent = self.handles.directories[root_index].file.try_clone().map_err(|_| ProfileError::IdentityChanged)?;
            let mut held = Vec::new();
            for name in parts {
                let child = match open_relative(&parent, name, false, false) {
                    Ok(file) => DirectoryLease::from_file(file)?,
                    Err(ProfileError::MissingEntry) => return Ok(None),
                    Err(error) => return Err(error),
                };
                let parent_facts = observe_root(&parent)?; check_parent(&parent_facts, &child.facts)?;
                parent = child.file.try_clone().map_err(|_| ProfileError::IdentityChanged)?;
                held.push(child);
            }
            let identity = held.last().map(|d| format!("{}:{}", d.facts.identity.volume, d.facts.identity.file)).ok_or(ProfileError::IdentityChanged)?;
            for directory in &held { directory.revalidate()?; }
            self.revalidate()?;
            Ok(Some(identity))
        }
        pub(crate) fn remove_migration_directory_at(&self, root: MigrationRoot, relative: &str, expected_identity: &str) -> Result<(), ProfileError> {
            self.revalidate()?;
            let current = self.migration_directory_identity_at(root, relative)?;
            let Some(current) = current else { return Ok(()); };
            if current != expected_identity { return Err(ProfileError::IdentityChanged); }
            let (parent, held, name) = self.migration_parent(root, relative, false)?;
            let child = DirectoryLease::from_file(open_relative_for_delete(&parent, &name, false)?)?;
            if format!("{}:{}", child.facts.identity.volume, child.facts.identity.file) != expected_identity { return Err(ProfileError::IdentityChanged); }
            let parent_facts = observe_root(&parent)?; check_parent(&parent_facts, &child.facts)?;
            for directory in &held { directory.revalidate()?; }
            child.revalidate()?; self.revalidate()?;
            let mut entries = std::fs::read_dir(&child.facts.guid_path).map_err(|_| ProfileError::IdentityChanged)?;
            if entries.next().is_some() { return Err(ProfileError::Collision); }
            mark_delete_on_close(&child.file)?;
            self.revalidate()?;
            Ok(())
        }
        #[cfg(test)]
        pub(crate) fn create_migration_directories_at(&self, root: MigrationRoot, relative: &str) -> Result<Vec<(String, String)>, ProfileError> {
            self.publish_migration_directories(root, relative, |_, _, _| Ok(()))
        }

        // Stage at the retained source root, never inside a directory that
        // rollback must remove. The root denies write sharing, so publish its
        // direct children using a sibling rename. For deeper paths, hold the
        // checked parent with write sharing for the rename but deny deletion.
        pub(crate) fn publish_migration_directories(
            &self,
            root: MigrationRoot,
            relative: &str,
            mut journal: impl FnMut(&str, &str, &str) -> Result<(), ProfileError>,
        ) -> Result<Vec<(String, String)>, ProfileError> {
            self.revalidate()?;
            if relative.is_empty() || relative.len() > 1024 || relative.split('/').any(|part| part.is_empty() || part == "." || part == ".." || part.contains(['\\', ':', '\0'])) { return Err(ProfileError::InvalidRequest); }
            let root_index = match root { MigrationRoot::Data => 0, MigrationRoot::Projects => 1, MigrationRoot::NewProjects => 2 };
            let mut parent = self.handles.directories[root_index].file.try_clone().map_err(|_| ProfileError::IdentityChanged)?;
            let mut held: Vec<DirectoryLease> = Vec::new();
            let mut created = Vec::new();
            let mut relative_so_far = String::new();
            for name in relative.split('/') {
                if !relative_so_far.is_empty() { relative_so_far.push('/'); }
                relative_so_far.push_str(name);
                let child = match open_render_directory(&parent, name, false) {
                    Ok(file) => DirectoryLease::from_file(file)?,
                    Err(ProfileError::MissingEntry) => {
                        let mut nonce = [0u8; 16];
                        getrandom::fill(&mut nonce).map_err(|_| ProfileError::EntropyUnavailable)?;
                        let staging = format!(".migration-directory-{}.tmp", hex(&nonce));
                        let area = &self.handles.directories[root_index];
                        let file = nt_open_shared_inner(Some(&area.file), &staging, true, false, Some(0), true)?;
                        mark_delete_on_close(&file).map_err(|_| ProfileError::CleanupUnknownAfterCreationFailed)?;
                        check_directory(&file)?;
                        let id = file_identity(&file)?;
                        let identity = format!("{}:{}", id.volume, id.file);
                        journal(&relative_so_far, &identity, &staging)?;
                        self.revalidate()?;
                        for ancestor in &held { ancestor.revalidate()?; }
                        ordinary_pins_transfer::retain_created_file(&file)?;
                        if let Err(error) = fresh_controller::rename_leaf(&file, (!held.is_empty()).then_some(&parent), name) {
                            // Never remove an output after an uncertain rename.
                            let still_staged = observe_root(&file).is_ok_and(|facts| {
                                check_parent(&area.facts, &facts).is_ok()
                                    && facts.guid_path.ends_with(&format!("\\{staging}"))
                            });
                            return Err(rename_failure_with_cleanup(error, still_staged, || mark_delete_on_close(&file)));
                        }
                        drop(file);
                        let directory = DirectoryLease::from_file(open_render_directory(&parent, name, false)?)?;
                        if directory.facts.identity != id { return Err(ProfileError::IdentityChanged); }
                        created.push((relative_so_far.clone(), identity));
                        directory
                    }
                    Err(error) => return Err(error),
                };
                let parent_facts = observe_root(&parent)?; check_parent(&parent_facts, &child.facts)?;
                parent = child.file.try_clone().map_err(|_| ProfileError::IdentityChanged)?;
                held.push(child);
            }
            for directory in &held { directory.revalidate()?; }
            self.revalidate()?;
            Ok(created)
        }
        pub(crate) fn remove_migration_file(&self, relative: &str, expected_sha256: &str, expected_bytes: u64) -> Result<(), ProfileError> {
            self.remove_migration_file_at(MigrationRoot::Data, relative, expected_sha256, expected_bytes)
        }
        pub(crate) fn remove_migration_file_at(&self, root: MigrationRoot, relative: &str, expected_sha256: &str, expected_bytes: u64) -> Result<(), ProfileError> {
            let identity = self.migration_file_identity_at(root, relative)?.ok_or(ProfileError::MissingEntry)?;
            self.remove_migration_file_if_owned_at(root, relative, expected_sha256, expected_bytes, &identity)
        }
        pub(crate) fn remove_migration_file_if_owned_at(&self, root: MigrationRoot, relative: &str, expected_sha256: &str, expected_bytes: u64, expected_identity: &str) -> Result<(), ProfileError> {
            self.revalidate()?;
            let (parent, held, name) = match self.migration_parent(root, relative, false) { Ok(value)=>value, Err(ProfileError::MissingEntry)=>return Ok(()), Err(error)=>return Err(error) };
            let file = match open_relative_for_delete(&parent, &name, true) { Ok(file) => file, Err(ProfileError::MissingEntry) => return Ok(()), Err(error) => return Err(error) };
            let id = file_identity(&file)?; check_regular(&file, id)?;
            if format!("{}:{}", id.volume, id.file) != expected_identity || file.metadata().map_err(|_| ProfileError::IdentityChanged)?.len() != expected_bytes { return Err(ProfileError::IdentityChanged); }
            use std::io::Read;
            use sha2::{Digest, Sha256};
            let mut input = file; let mut hash = Sha256::new(); let mut count = 0u64; let mut buffer=[0u8;65536];
            loop { let n=input.read(&mut buffer).map_err(|_|ProfileError::IdentityChanged)?; if n==0{break;} count=count.checked_add(n as u64).ok_or(ProfileError::IdentityChanged)?; if count>expected_bytes{return Err(ProfileError::IdentityChanged);} hash.update(&buffer[..n]); }
            if count!=expected_bytes||format!("{:x}",hash.finalize())!=expected_sha256{return Err(ProfileError::IdentityChanged);}
            for directory in &held { directory.revalidate()?; }
            self.revalidate()?;
            mark_delete_on_close(&input)?;
            self.revalidate()?;
            Ok(())
        }
        fn migration_parent(&self, root: MigrationRoot, relative: &str, create: bool) -> Result<(File, Vec<DirectoryLease>, String), ProfileError> {
            if relative.is_empty() || relative.len() > 1024 || relative.split('/').any(|part| part.is_empty() || part == "." || part == ".." || part.contains(['\\', ':', '\0'])) { return Err(ProfileError::InvalidRequest); }
            let parts: Vec<_> = relative.split('/').collect();
            let root_index = match root { MigrationRoot::Data => 0, MigrationRoot::Projects => 1, MigrationRoot::NewProjects => 2 };
            let mut parent = self.handles.directories[root_index].file.try_clone().map_err(|_| ProfileError::IdentityChanged)?;
            let mut held = Vec::new();
            for name in &parts[..parts.len()-1] {
                let child = DirectoryLease::from_file(open_relative(&parent, name, create, false)?)?;
                let parent_facts = observe_root(&parent)?; check_parent(&parent_facts, &child.facts)?; child.revalidate()?;
                parent = child.file.try_clone().map_err(|_| ProfileError::IdentityChanged)?; held.push(child);
            }
            Ok((parent, held, parts[parts.len()-1].to_owned()))
        }
    }

    #[cfg(test)]
    pub(crate) fn disposable_migration_profile(root: &Path) -> OrdinaryProfile {
        create_for_test(
            &root.join("profile"),
            &root.join("fake-local"),
            &root.join("fake-roaming"),
            Default::default(),
        ).unwrap()
    }

    #[cfg(test)]
    fn create_for_test(
        path: &Path,
        local: &Path,
        roaming: &Path,
        control: TestControl,
    ) -> Result<OrdinaryProfile, ProfileError> {
        create_inner(
            path,
            PolicySource::Test(local.to_path_buf(), roaming.to_path_buf()),
            control,
        )
    }
    // The item hash is the document store's fixed lowercase SHA-256 directory.
    fn work_item_uuid(value: &str) -> bool {
        value.len() == 36 && value.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) { b == b'-' } else { b.is_ascii_digit() || (b'a'..=b'f').contains(&b) }
        })
    }

    /// Holds all atomic-replacement parent directories. No paths, handles, or
    /// mutation capability escape this object. A dispatched operation remains
    /// fenced on drop until a future verified receipt boundary is implemented.
    #[allow(dead_code)]
    pub struct OrdinaryWorkWriteLease {
        roots: OrdinarySourceRoots,
        item_id: String,
        names: Vec<String>,
        held: Vec<DirectoryLease>,
        dispatched: bool,
        publication_unknown: bool,
        evidence: Option<File>,
    }
    #[allow(dead_code)]
    impl OrdinaryWorkWriteLease {
        pub(crate) fn revalidate(&self) -> Result<(), ProfileError> {
            self.roots.revalidate()?;
            if !work_item_uuid(&self.item_id) || self.held.len() != self.names.len() { return Err(ProfileError::IdentityChanged); }
            for (index, (name, held)) in self.names.iter().zip(&self.held).enumerate() {
                let parent = if index == 0 { &self.roots.handles.directories[0] } else { &self.held[index - 1] };
                held.revalidate()?;
                check_parent(&parent.facts, &held.facts)?;
                let current = DirectoryLease::from_file(open_relative(&parent.file, name, false, false)?)?;
                check_parent(&parent.facts, &current.facts)?;
                if current.facts.identity != held.facts.identity || !same_path(&current.facts.guid_path, &held.facts.guid_path) || !same_path(&current.facts.nt_path, &held.facts.nt_path) { return Err(ProfileError::IdentityChanged); }
            }
            self.roots.revalidate()
        }
        pub(crate) fn matches_owner(&self, roots: &OrdinarySourceRoots, item_id: &str) -> bool {
            self.item_id == item_id && Arc::ptr_eq(&self.roots.handles, &roots.handles)
                && Arc::ptr_eq(&self.roots.profile, &roots.profile) && !self.publication_unknown
                && self.revalidate().is_ok()
        }
        /// A lost worker result is never retried and keeps the original guards held.
        pub fn fence_unknown(&mut self) { self.dispatched = true; self.publication_unknown = true; }
        pub fn mark_dispatched(&mut self) -> Result<(), ProfileError> {
            self.revalidate()?;
            self.dispatched = true;
            Ok(())
        }
    }
    impl Drop for OrdinaryWorkWriteLease {
        fn drop(&mut self) {
            if let Ok(mut state) = self.roots.handles.work_write.lock() {
                *state = if self.dispatched { WorkWriteState::Unknown { _held: std::mem::take(&mut self.held), _evidence: self.evidence.take() } } else { WorkWriteState::Idle };
            }
        }
    }

    fn reject_fixture_ancestors(chain: &HeldPath) -> Result<(), ProfileError> {
        for directory in &chain.directories {
            match open_relative(&directory.file, ".musebench-rust-pilot-fixture.json", false, true) {
                Err(ProfileError::MissingEntry) => {},
                _ => return Err(ProfileError::ProtectedProfile),
            }
        }
        Ok(())
    }
    fn reopen_inner(path: &Path, policy: PolicySource) -> Result<OrdinaryProfile, ProfileError> {
        // No search/defaults: validate the caller's exact explicit DOS path and
        // retain the original native ancestry before inspecting profile bytes.
        validated_parts(path)?;
        let chain = pin_existing(path)?;
        let protected = match policy {
            PolicySource::Fixed => ProtectedBases::fixed()?,
            #[cfg(test)] PolicySource::Test(local, roaming) => ProtectedBases::from_paths(&local, &roaming)?,
        };
        protected.revalidate()?;chain.revalidate()?;
        if chain.directories.iter().any(|p| protected.rejects(p.facts.identity)) { return Err(ProfileError::ProtectedProfile); }
        reject_fixture_ancestors(&chain)?;
        let parent = chain.last();
        let lock = open_relative(&parent.file, LOCK, false, true)?;
        let lock_identity = file_identity(&lock)?;check_regular(&lock, lock_identity)?;
        lock.try_lock().map_err(|_| ProfileError::Collision)?;
        let marker = open_relative(&parent.file, MARKER, false, true)?;
        let marker_identity = file_identity(&marker)?;check_regular(&marker, marker_identity)?;
        let marker_bytes = bounded_bytes(&marker)?;
        let value: ProfileMarker = serde_json::from_slice(&marker_bytes).map_err(|_| ProfileError::IdentityChanged)?;
        if value.schema_version!=1 || value.purpose!="MuseBench native ordinary profile" || value.scope!="ordinary-code-cli-owned" || value.profile_id.len()!=32 || !value.profile_id.bytes().all(|b|b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) || !value.directory_identity.matches(parent.facts.identity) { return Err(ProfileError::IdentityChanged); }
        let roots_state = match open_relative(&parent.file, ROOTS, false, true) {
            Ok(descriptor) => {
                let descriptor_identity=file_identity(&descriptor)?;check_regular(&descriptor,descriptor_identity)?;
                let descriptor_bytes=bounded_bytes(&descriptor)?;
                let record:RootsRecord=serde_json::from_slice(&descriptor_bytes).map_err(|_| ProfileError::IdentityChanged)?;
                if record.schema_version!=1 || record.purpose!="MuseBench native ordinary source roots" || !record.profile.matches(parent.facts.identity) || record.roots.len()!=SOURCE_ROOT_NAMES.len() { return Err(ProfileError::IdentityChanged); }
                let mut roots=Vec::with_capacity(SOURCE_ROOT_NAMES.len());
                for (name, expected) in SOURCE_ROOT_NAMES.iter().zip(&record.roots) {
                    if expected.name!=*name { return Err(ProfileError::IdentityChanged); }
                    let child=DirectoryLease::from_file(open_relative(&parent.file, name, false, false)?)?;
                    check_parent(&parent.facts,&child.facts)?;
                    if protected.rejects(child.facts.identity) || !expected.identity.matches(child.facts.identity) || roots.iter().any(|other:&DirectoryLease| other.facts.identity==child.facts.identity) { return Err(ProfileError::IdentityChanged); }
                    roots.push(child);
                }
                let directories:[DirectoryLease;4]=roots.try_into().map_err(|_| ProfileError::IdentityChanged)?;
                SourceRootsState::Ready(Arc::new(SourceRootHandles { opened_project_folders: Default::default(), billing:Default::default(), database_access:Default::default(),directories,descriptor,descriptor_identity,descriptor_bytes,code_write_epoch:Default::default(),chat_leases:Default::default(),chat_journal:Default::default(), msp_open_intent: Default::default(),work_write:Mutex::new(WorkWriteState::Idle) }))
            },
            Err(ProfileError::MissingEntry) => {
                // No descriptor may not adopt a partial/pre-existing root.
                for name in SOURCE_ROOT_NAMES { match open_relative(&parent.file,name,false,false) { Err(ProfileError::MissingEntry)=>{}, _=>return Err(ProfileError::IdentityChanged) } }
                SourceRootsState::Fresh
            },
            Err(error) => return Err(error),
        };
        let mut entropy=Zeroizing::new([0u8;48]);getrandom::fill(&mut entropy[..]).map_err(|_| ProfileError::EntropyUnavailable)?;
        let mut generation=Zeroizing::new([0u8;16]);generation.copy_from_slice(&entropy[..16]);
        let mut capability=Zeroizing::new([0u8;32]);capability.copy_from_slice(&entropy[16..]);
        let owner=OrdinaryProfile { path:PathBuf::from(&parent.facts.guid_path), created_here:false, source_roots:Mutex::new(roots_state),recovery_in_use:Mutex::new(false),appearance_in_use:Mutex::new(false),mobile_write:Mutex::new(false),mobile_pairing_active:std::sync::atomic::AtomicBool::new(false),desktop_policy_write:Mutex::new(false),finance_prediction_unconfirmed:Mutex::new(false),sites_generation_unconfirmed:Mutex::new(false),sites_history_in_use:std::sync::atomic::AtomicBool::new(false),composer_prediction_unconfirmed:Mutex::new(false),temporary_chat_unconfirmed:Mutex::new(false),schedule_runtime_in_use:std::sync::atomic::AtomicBool::new(false),chain,protected,marker,marker_identity,marker_bytes,lock,lock_identity,generation,capability };
        owner.revalidate()?;
        // Revalidate the retained directory and descriptor set before returning.
        { let roots=owner.source_roots.lock().map_err(|_| ProfileError::IdentityChanged)?;if let SourceRootsState::Ready(held)=&*roots { for directory in &held.directories { directory.revalidate()?;check_parent(&owner.chain.last().facts,&directory.facts)?; }if bounded_bytes(&held.descriptor)?!=held.descriptor_bytes { return Err(ProfileError::IdentityChanged); } } }
        Ok(owner)
    }
    /// Create the ordinary marker and its fixed roots without starting a worker.
    /// The selected source fixture cannot contain the new profile, even via a path alias.
    pub fn create_empty_migration_destination(
        request: &NewOrdinaryProfileRequest,
        scope: RuntimeOwnerScope,
        source_fixture: &Path,
    ) -> Result<(), ProfileError> {
        if scope != RuntimeOwnerScope::OrdinaryCodeCliOwned || request.mode() != OrdinaryProfileMode::New {
            return Err(ProfileError::InvalidRequest);
        }
        create_empty_migration_destination_for_sources(request,scope,&[source_fixture])
    }

    pub fn create_empty_migration_destination_for_sources(
        request:&NewOrdinaryProfileRequest,scope:RuntimeOwnerScope,fixtures:&[&Path]
    )->Result<(),ProfileError>{
        if fixtures.is_empty() || fixtures.len()>6 || scope!=RuntimeOwnerScope::OrdinaryCodeCliOwned || request.mode()!=OrdinaryProfileMode::New {
            return Err(ProfileError::InvalidRequest);
        }
        let pins=fixtures.iter().map(|p|pin_existing(p)).collect::<Result<Vec<_>,_>>()?;
        let profile = create_with_exclusions(request.path(), PolicySource::Fixed, Control::default(), &pins)?;
        OrdinarySourceRoots::prepare(Arc::new(profile))?.revalidate()
    }

    fn create_inner(
        path: &Path,
        policy: PolicySource,
        control: Control,
    ) -> Result<OrdinaryProfile, ProfileError> {
        create_with_exclusion(path, policy, control, None)
    }

    fn create_with_exclusion(
        path: &Path,
        policy: PolicySource,
        control: Control,
        source: Option<&HeldPath>,
    ) -> Result<OrdinaryProfile, ProfileError> {
        create_with_exclusions(path,policy,control,source.map(std::slice::from_ref).unwrap_or_default())
    }

    fn create_with_exclusions(path:&Path,policy:PolicySource,mut control:Control,sources:&[HeldPath])->Result<OrdinaryProfile,ProfileError> {
        let (drive, parts) = validated_parts(path)?;
        let mut chain = root_lease(&drive, &control)?;
        let protected = match policy {
            PolicySource::Fixed => ProtectedBases::fixed()?,
            #[cfg(test)]
            PolicySource::Test(local, roaming) => ProtectedBases::from_paths(&local, &roaming)?,
        };
        let leaf = parts.last().ok_or(ProfileError::InvalidRequest)?;
        for name in &parts[..parts.len() - 1] {
            if protected.rejects(chain.last().facts.identity) {
                return Err(ProfileError::ProtectedProfile);
            }
            chain.descend(name, &control)?;
        }
        for source in sources {
            source.revalidate()?;
            if chain.directories.iter().any(|directory| directory.facts.identity == source.last().facts.identity) {
                return Err(ProfileError::InvalidRequest);
            }
        }
        if protected.rejects(chain.last().facts.identity) {
            return Err(ProfileError::ProtectedProfile);
        }
        control.checkpoint(Fault::Entropy)?;
        let mut entropy = Zeroizing::new([0u8; 64]);
        getrandom::fill(&mut entropy[..]).map_err(|_| ProfileError::EntropyUnavailable)?;
        let profile_id = hex(&entropy[..16]);
        let mut generation = Zeroizing::new([0u8; 16]);
        generation.copy_from_slice(&entropy[16..32]);
        let mut capability = Zeroizing::new([0u8; 32]);
        capability.copy_from_slice(&entropy[32..]);
        protected.revalidate()?;
        chain.revalidate()?;
        control.before_leaf();
        protected.revalidate()?;
        chain.revalidate()?;
        let parent = chain.last();
        control.directory_open(&PathBuf::from(&parent.facts.guid_path).join(leaf));
        let child = DirectoryLease::from_file(open_relative(&parent.file, leaf, true, false)?)?;
        check_parent(&parent.facts, &child.facts)?;
        if protected.rejects(child.facts.identity) {
            return Err(ProfileError::ProtectedProfile);
        }
        chain.directories.push(child);
        control.checkpoint(Fault::Leaf)?;
        let lock = open_relative(&chain.last().file, LOCK, true, true)?;
        let lock_identity = file_identity(&lock)?;
        check_regular(&lock, lock_identity)?;
        lock.try_lock().map_err(|_| ProfileError::CreationFailed)?;
        control.checkpoint(Fault::Lock)?;
        let mut marker = open_relative(&chain.last().file, MARKER, true, true)?;
        let marker_identity = file_identity(&marker)?;
        check_regular(&marker, marker_identity)?;
        let id = chain.last().facts.identity;
        let marker_bytes = serde_json::to_vec(&serde_json::json!({
            "schemaVersion":1,
            "purpose":"MuseBench native ordinary profile",
            "scope":"ordinary-code-cli-owned",
            "profileId":profile_id,
            "directoryIdentity":{"volumeSerialNumber":id.volume.to_string(),"fileIndex":id.file.to_string()}
        })).map_err(|_| ProfileError::CreationFailed)?;
        if marker_bytes.len() > MAX_MARKER {
            return Err(ProfileError::CreationFailed);
        }
        marker
            .write_all(&marker_bytes)
            .map_err(|_| ProfileError::CreationFailed)?;
        control.checkpoint(Fault::MarkerWrite)?;
        marker
            .sync_all()
            .map_err(|_| ProfileError::CreationFailed)?;
        control.checkpoint(Fault::MarkerSync)?;
        let owner = OrdinaryProfile {
            path: PathBuf::from(&chain.last().facts.guid_path),
            created_here: true,
            source_roots: Mutex::new(SourceRootsState::Fresh),
            recovery_in_use: Mutex::new(false),
            appearance_in_use: Mutex::new(false),
            mobile_write: Mutex::new(false),
            mobile_pairing_active: std::sync::atomic::AtomicBool::new(false),
            desktop_policy_write: Mutex::new(false),
            finance_prediction_unconfirmed: Mutex::new(false),
            sites_generation_unconfirmed: Mutex::new(false),
            sites_history_in_use: std::sync::atomic::AtomicBool::new(false),
            composer_prediction_unconfirmed: Mutex::new(false),
            temporary_chat_unconfirmed: Mutex::new(false),
            schedule_runtime_in_use: std::sync::atomic::AtomicBool::new(false),
            chain,
            protected,
            marker,
            marker_identity,
            marker_bytes,
            lock,
            lock_identity,
            generation,
            capability,
        };
        owner.revalidate()?;
        control.checkpoint(Fault::Return)?;
        Ok(owner)
    }

    fn validated_parts(path: &Path) -> Result<(String, Vec<String>), ProfileError> {
        let value = path.to_str().ok_or(ProfileError::InvalidRequest)?;
        // The closed A1 parser is deliberately unverified. These constant syntax
        // claims only reuse its lexical checks, never mint/verify owner authority.
        let args = [
            "--ordinary-code".into(),
            "--new-native-data-dir".into(),
            value.into(),
        ];
        OrdinaryLaunchIntent::parse(
            &args,
            UnverifiedOwnerClaim {
                generation: Some("path-syntax-only"),
                capability: Some(
                    "0000000000000000000000000000000000000000000000000000000000000000",
                ),
            },
        )
        .map_err(|_| ProfileError::InvalidRequest)?;
        let parts: Vec<String> = value[3..].split('\\').map(str::to_owned).collect();
        if parts.len() > MAX_COMPONENTS || parts.iter().any(|s| s.encode_utf16().count() > 255) {
            return Err(ProfileError::InvalidRequest);
        }
        Ok((value[..2].to_owned(), parts))
    }
    fn pin_existing(path: &Path) -> Result<HeldPath, ProfileError> {
        let (drive, parts) = validated_parts(path)?;
        let control = Control::default();
        let mut chain = root_lease(&drive, &control)?;
        for part in parts {
            chain.descend(&part, &control)?;
        }
        chain.revalidate()?;
        Ok(chain)
    }
    fn root_lease(drive: &str, control: &Control) -> Result<HeldPath, ProfileError> {
        let target = control.mapping(drive)?;
        let nt_root = target.clone() + "\\";
        control.target_open();
        let root = DirectoryLease::from_file(open_volume_root(&nt_root)?)?;
        root_predicate(&root.facts, &nt_root)?;
        fixed_ntfs(&root.file, &root.facts.guid_path)?;
        mapping_unchanged(&target, &query_mapping(drive)?)?;
        Ok(HeldPath {
            mapping: MappingLease {
                drive: drive.into(),
                target,
            },
            directories: vec![root],
        })
    }
    fn query_mapping(drive: &str) -> Result<String, ProfileError> {
        let bytes = drive.as_bytes();
        if bytes.len() != 2 || !bytes[0].is_ascii_alphabetic() || bytes[1] != b':' {
            return Err(ProfileError::UnsupportedDriveMapping);
        }
        let name = [u16::from(bytes[0]), u16::from(b':'), 0];
        let mut buffer = [0u16; 4096];
        // SAFETY: fixed NUL-terminated selected drive, bounded output buffer.
        let count =
            unsafe { QueryDosDeviceW(name.as_ptr(), buffer.as_mut_ptr(), buffer.len() as u32) }
                as usize;
        if count == 0 || count > buffer.len() {
            return Err(ProfileError::UnsupportedDriveMapping);
        }
        mapping_target(&buffer[..count])
    }
    fn mapping_target(units: &[u16]) -> Result<String, ProfileError> {
        if units.len() < 3 || units.len() > 4096 || !units.ends_with(&[0, 0]) {
            return Err(ProfileError::UnsupportedDriveMapping);
        }
        let first = units
            .iter()
            .position(|&u| u == 0)
            .ok_or(ProfileError::UnsupportedDriveMapping)?;
        if first + 2 != units.len() {
            return Err(ProfileError::AmbiguousDriveMapping);
        }
        let text = String::from_utf16(&units[..first])
            .map_err(|_| ProfileError::UnsupportedDriveMapping)?;
        let digits = text
            .strip_prefix(r"\Device\HarddiskVolume")
            .ok_or(ProfileError::UnsupportedDriveMapping)?;
        if digits.is_empty() || digits.len() > 20 || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return Err(ProfileError::UnsupportedDriveMapping);
        }
        digits
            .bytes()
            .try_fold(0u64, |n, b| {
                n.checked_mul(10)?.checked_add(u64::from(b - b'0'))
            })
            .ok_or(ProfileError::UnsupportedDriveMapping)?;
        Ok(text)
    }
    fn mapping_unchanged(a: &str, b: &str) -> Result<(), ProfileError> {
        if a == b {
            Ok(())
        } else {
            Err(ProfileError::MappingChanged)
        }
    }
    fn root_predicate(facts: &RootFacts, expected_nt_root: &str) -> Result<(), ProfileError> {
        let guid = facts
            .guid_path
            .strip_prefix(r"\\?\Volume{")
            .and_then(|s| s.strip_suffix("}\\"))
            .ok_or(ProfileError::RootIdentityUnavailable)?;
        if guid.len() != 36
            || !guid.bytes().enumerate().all(|(i, b)| {
                if matches!(i, 8 | 13 | 18 | 23) {
                    b == b'-'
                } else {
                    b.is_ascii_hexdigit()
                }
            })
            || facts.nt_path != expected_nt_root
        {
            return Err(ProfileError::RootIdentityUnavailable);
        }
        let mapping = expected_nt_root
            .strip_suffix('\\')
            .ok_or(ProfileError::RootIdentityUnavailable)?;
        mapping_target(&mapping.encode_utf16().chain([0, 0]).collect::<Vec<_>>())
            .map_err(|_| ProfileError::RootIdentityUnavailable)?;
        Ok(())
    }
    fn observe_root(file: &File) -> Result<RootFacts, ProfileError> {
        Ok(RootFacts {
            guid_path: normalized_path(file, 1)?,
            nt_path: normalized_path(file, 2)?,
            identity: file_identity(file)?,
        })
    }
    fn normalized_path(file: &File, flags: u32) -> Result<String, ProfileError> {
        let mut output = vec![0u16; MAX_PATH_UNITS + 1];
        // SAFETY: owned synchronous file handle, fixed bounded UTF-16 output.
        let count = unsafe {
            GetFinalPathNameByHandleW(
                file.as_raw_handle(),
                output.as_mut_ptr(),
                output.len() as u32,
                flags,
            )
        } as usize;
        if count == 0 || count >= output.len() || output[count] != 0 || output[..count].contains(&0)
        {
            return Err(ProfileError::RootIdentityUnavailable);
        }
        String::from_utf16(&output[..count]).map_err(|_| ProfileError::RootIdentityUnavailable)
    }
    fn same_path(a: &str, b: &str) -> bool {
        let a: Vec<_> = a.encode_utf16().collect();
        let b: Vec<_> = b.encode_utf16().collect();
        // SAFETY: lengths bounded by normalized_path/validated_parts limits.
        unsafe {
            CompareStringOrdinal(a.as_ptr(), a.len() as i32, b.as_ptr(), b.len() as i32, 1) == 2
        }
    }
    fn check_parent(parent: &RootFacts, child: &RootFacts) -> Result<(), ProfileError> {
        let actual_parent = child
            .guid_path
            .rsplit_once('\\')
            .map(|(p, _)| p)
            .ok_or(ProfileError::IdentityChanged)?;
        if parent.identity.volume != child.identity.volume
            || parent.identity == child.identity
            || !same_path(actual_parent, parent.guid_path.trim_end_matches('\\'))
        {
            return Err(ProfileError::IdentityChanged);
        }
        Ok(())
    }
    fn file_information(file: &File) -> Result<[u32; 13], ProfileError> {
        let mut info = [0u32; 13];
        // SAFETY: exact SDK thirteen-DWORD BY_HANDLE_FILE_INFORMATION layout.
        if unsafe { GetFileInformationByHandle(file.as_raw_handle(), info.as_mut_ptr()) } == 0 {
            return Err(ProfileError::IdentityChanged);
        }
        Ok(info)
    }
    fn file_identity(file: &File) -> Result<Identity, ProfileError> {
        let info = file_information(file)?;
        Ok(Identity {
            volume: u64::from(info[7]),
            file: (u64::from(info[11]) << 32) | u64::from(info[12]),
        })
    }
    fn check_directory(file: &File) -> Result<(), ProfileError> {
        let metadata = file.metadata().map_err(|_| ProfileError::IdentityChanged)?;
        if !metadata.is_dir() || metadata.file_attributes() & 0x400 != 0 {
            return Err(ProfileError::IdentityChanged);
        }
        Ok(())
    }
    fn check_regular(file: &File, expected: Identity) -> Result<(), ProfileError> {
        let metadata = file.metadata().map_err(|_| ProfileError::IdentityChanged)?;
        let info = file_information(file)?;
        if !metadata.is_file()
            || metadata.file_attributes() & 0x400 != 0
            || info[10] != 1
            || file_identity(file)? != expected
        {
            return Err(ProfileError::IdentityChanged);
        }
        Ok(())
    }
    fn bounded_bytes(file: &File) -> Result<Vec<u8>, ProfileError> {
        if file
            .metadata()
            .map_err(|_| ProfileError::IdentityChanged)?
            .len()
            > MAX_MARKER as u64
        {
            return Err(ProfileError::IdentityChanged);
        }
        let mut bytes = vec![0u8; MAX_MARKER + 1];
        let mut total = 0;
        loop {
            let n = file
                .seek_read(&mut bytes[total..], total as u64)
                .map_err(|_| ProfileError::IdentityChanged)?;
            if n == 0 {
                break;
            }
            total += n;
            if total > MAX_MARKER {
                return Err(ProfileError::IdentityChanged);
            }
        }
        bytes.truncate(total);
        Ok(bytes)
    }
    fn fixed_ntfs(file: &File, guid_root: &str) -> Result<(), ProfileError> {
        let mut filesystem = [0u16; 261];
        let mut serial = 0;
        let mut component = 0;
        // SAFETY: valid root handle and correctly sized optional output buffers.
        let ok = unsafe {
            GetVolumeInformationByHandleW(
                file.as_raw_handle(),
                std::ptr::null_mut(),
                0,
                &mut serial,
                &mut component,
                std::ptr::null_mut(),
                filesystem.as_mut_ptr(),
                filesystem.len() as u32,
            )
        };
        let end = filesystem
            .iter()
            .position(|&u| u == 0)
            .ok_or(ProfileError::RootIdentityUnavailable)?;
        let root: Vec<u16> = guid_root.encode_utf16().chain([0]).collect();
        if ok == 0
            || String::from_utf16(&filesystem[..end]).ok().as_deref() != Some("NTFS")
            || component < 1
            || serial as u64 != file_identity(file)?.volume
            || unsafe { GetDriveTypeW(root.as_ptr()) } != 3
        {
            return Err(ProfileError::RootIdentityUnavailable);
        }
        Ok(())
    }
    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    fn open_volume_root(nt_root: &str) -> Result<File, ProfileError> {
        // Only root_lease calls this with a validated bare mapping + slash.
        let mapping = nt_root
            .strip_suffix('\\')
            .ok_or(ProfileError::UnsupportedDriveMapping)?;
        mapping_target(&mapping.encode_utf16().chain([0, 0]).collect::<Vec<_>>())?;
        nt_open(None, nt_root, false, false)
    }
    fn open_relative(
        parent: &File,
        name: &str,
        create: bool,
        regular: bool,
    ) -> Result<File, ProfileError> {
        if name.is_empty()
            || name.encode_utf16().count() > 255
            || name.contains(['\\', '/', ':', '\0'])
            || matches!(name, "." | "..")
        {
            return Err(ProfileError::InvalidRequest);
        }
        nt_open(Some(parent), name, create, regular)
    }
    fn open_relative_for_delete(parent:&File,name:&str,regular:bool)->Result<File,ProfileError>{
        if name.is_empty()||name.encode_utf16().count()>255||name.contains(['\\','/',':','\0'])||matches!(name,"."|"..") {return Err(ProfileError::InvalidRequest);}
        nt_open_shared_inner(Some(parent),name,false,regular,Some(1),true)
    }
    // rename_new and rename_leaf return only these two errors. Keep the
    // publication failure distinct from a failure to arm staging cleanup.
    fn cleanup_unknown_after_rename(error: ProfileError) -> ProfileError {
        match error {
            ProfileError::InvalidRequest => ProfileError::CleanupUnknownAfterInvalidRequest,
            ProfileError::CreationFailed => ProfileError::CleanupUnknownAfterCreationFailed,
            other => other,
        }
    }
    // A failed rename can leave the handle at an unknown name. Never delete
    // it unless it is still the staging entry, and report uncertainty when
    // that identity cannot be established or cleanup cannot be armed.
    fn rename_failure_with_cleanup(
        error: ProfileError,
        still_staged: bool,
        cleanup: impl FnOnce() -> Result<(), ProfileError>,
    ) -> ProfileError {
        if still_staged && cleanup().is_ok() { error } else { cleanup_unknown_after_rename(error) }
    }

    #[test]
    fn rename_failure_reports_unconfirmed_cleanup() {
        assert_eq!(rename_failure_with_cleanup(ProfileError::CreationFailed, true, || Ok(())), ProfileError::CreationFailed);
        assert_eq!(rename_failure_with_cleanup(ProfileError::CreationFailed, true, || Err(ProfileError::IdentityChanged)), ProfileError::CleanupUnknownAfterCreationFailed);
        assert_eq!(rename_failure_with_cleanup(ProfileError::InvalidRequest, false, || panic!("must not delete an uncertain publication")), ProfileError::CleanupUnknownAfterInvalidRequest);
    }
    // Keep unpublished content private even if the writing process exits early.
    // The caller still verifies and switches the completed stage by identity.
    fn write_private_stage(
        parent: &File,
        leaf: &str,
        bytes: &[u8],
        current: impl Fn() -> bool,
    ) -> Result<Identity, ProfileError> {
        use std::io::Write;
        if !current() || leaf.is_empty() || leaf.contains(['/', '\\', ':', '\0'])
            || !leaf.starts_with('.') || !leaf.ends_with(".tmp")
        {
            return Err(ProfileError::InvalidRequest);
        }
        let mut file = nt_open_shared_inner(Some(parent), leaf, true, true, Some(0), true)?;
        let id = file_identity(&file).and_then(|id| {
            check_regular(&file, id)?;
            Ok(id)
        }).map_err(|error| rename_failure_with_cleanup(error, true, || mark_delete_on_close(&file)))?;
        mark_delete_on_close(&file).map_err(|_| ProfileError::CleanupUnknownAfterCreationFailed)?;
        file.write_all(bytes).and_then(|_| file.sync_all()).map_err(|_| ProfileError::CreationFailed)?;
        if !current() || file_identity(&file)? != id || file_information(&file)?[10] > 1
            || file.metadata().map_err(|_| ProfileError::IdentityChanged)?.len() != bytes.len() as u64
        {
            return Err(ProfileError::IdentityChanged);
        }
        ordinary_pins_transfer::retain_created_file(&file)?;
        check_regular(&file, id)
            .map_err(|error| rename_failure_with_cleanup(error, true, || mark_delete_on_close(&file)))?;
        Ok(id)
    }

    fn mark_delete_on_close(file:&File)->Result<(),ProfileError>{
        let mut status=IoStatusBlock{status_or_pointer:0,information:0};let disposition=FileDispositionInformation{delete_file:1};
        let result=unsafe{NtSetInformationFile(file.as_raw_handle(),&mut status,&disposition as *const _ as *const c_void,std::mem::size_of::<FileDispositionInformation>() as u32,13)};
        if result<0{return Err(ProfileError::IdentityChanged);}Ok(())
    }
    // Render directories must admit the original queue's atomic sibling renames.
    // WRITE sharing permits those operations; DELETE sharing remains denied so
    // the retained directory itself cannot be renamed or replaced.
    fn open_render_directory(parent: &File, name: &str, create: bool) -> Result<File, ProfileError> {
        if name.is_empty() || name.encode_utf16().count() > 255
            || name.contains(['\\', '/', ':', '\0']) || matches!(name, "." | "..")
        {
            return Err(ProfileError::InvalidRequest);
        }
        nt_open_shared(Some(parent), name, create, false, Some(3))
    }
    fn nt_open(
        parent: Option<&File>,
        name: &str,
        create: bool,
        regular: bool,
    ) -> Result<File, ProfileError> {
        nt_open_shared(parent, name, create, regular, None)
    }
    fn nt_open_shared(
        parent: Option<&File>,
        name: &str,
        create: bool,
        regular: bool,
        share_override: Option<u32>,
    ) -> Result<File, ProfileError> {
        nt_open_shared_inner(parent,name,create,regular,share_override,false)
    }
    fn nt_open_shared_inner(
        parent: Option<&File>,
        name: &str,
        create: bool,
        regular: bool,
        share_override: Option<u32>,
        delete_access: bool,
    ) -> Result<File, ProfileError> {
        let mut encoded: Vec<u16> = name.encode_utf16().collect();
        let length = encoded
            .len()
            .checked_mul(2)
            .and_then(|n| u16::try_from(n).ok())
            .ok_or(ProfileError::InvalidRequest)?;
        let mut unicode = UnicodeString {
            length,
            maximum_length: length,
            buffer: encoded.as_mut_ptr(),
        };
        let attributes = ObjectAttributes {
            length: std::mem::size_of::<ObjectAttributes>() as u32,
            root: parent.map_or(std::ptr::null_mut(), AsRawHandle::as_raw_handle),
            name: &mut unicode,
            attributes: OBJ_CASE_INSENSITIVE | OBJ_DONT_REPARSE,
            security: std::ptr::null_mut(),
            qos: std::ptr::null_mut(),
        };
        let mut handle = std::ptr::null_mut();
        let mut io = IoStatusBlock {
            status_or_pointer: 0,
            information: 0,
        };
        let access = (if regular {
            1 | READ_ATTRIBUTES | SYNCHRONIZE | if create { 2 } else { 0 }
        } else {
            0x20 | READ_ATTRIBUTES | SYNCHRONIZE
        }) | if delete_access { 0x1_0000 } else { 0 };
        // Created marker/lock retain the original read/write creator handle;
        // temporary read opens share WRITE to coexist with that exact writer.
        let share = share_override.unwrap_or(if regular && !create { 3 } else { 1 });
        // SAFETY: owned parent handle or internally validated volume root; SDK
        // repr(C) ABI, bounded UNICODE_STRING and live buffers through this
        // synchronous native call. No inherited handles or arbitrary NT opener.
        let status = unsafe {
            NtCreateFile(
                &mut handle,
                access,
                &attributes,
                &mut io,
                std::ptr::null(),
                if regular { 0x80 } else { 0x10 },
                share,
                if create { FILE_CREATE } else { FILE_OPEN },
                SYNCHRONOUS_NONALERT
                    | if regular {
                        FILE_NON_DIRECTORY
                    } else {
                        FILE_DIRECTORY
                    },
                std::ptr::null(),
                0,
            )
        };
        let owned = if !handle.is_null() && handle as isize != -1 {
            // SAFETY: successful native output is transferred exactly once;
            // even unexpected status with a returned handle is RAII-closed.
            Some(unsafe { File::from_raw_handle(handle) })
        } else {
            None
        };
        if status != 0 || io.status_or_pointer as i32 != 0 {
            return Err(
                if create && matches!(status as u32, 0xc0000035 | 0xc0000103) {
                    ProfileError::Collision
                } else if !create && matches!(status as u32, 0xc0000034 | 0xc000003a) {
                    ProfileError::MissingEntry
                } else {
                    ProfileError::CreationFailed
                },
            );
        }
        if io.information != if create { 2 } else { 1 } {
            return Err(ProfileError::CreationFailed);
        }
        owned.ok_or(ProfileError::CreationFailed)
    }
    fn known_folder(id: &windows::core::GUID) -> Result<PathBuf, ProfileError> {
        #[link(name = "shell32")]
        unsafe extern "system" {
            fn SHGetKnownFolderPath(
                id: *const windows::core::GUID,
                flags: u32,
                token: *mut c_void,
                path: *mut *mut u16,
            ) -> i32;
        }
        #[link(name = "ole32")]
        unsafe extern "system" {
            fn CoTaskMemFree(pointer: *mut c_void);
        }
        struct Allocated(*mut u16);
        impl Drop for Allocated {
            fn drop(&mut self) {
                if !self.0.is_null() {
                    unsafe { CoTaskMemFree(self.0.cast()) };
                }
            }
        }
        let mut path = Allocated(std::ptr::null_mut());
        // Fixed current-user folder IDs, DONT_VERIFY and no CREATE. Do not ask
        // Shell to open installed profile contents or return the default user.
        let status = unsafe { SHGetKnownFolderPath(id, 0x4000, std::ptr::null_mut(), &mut path.0) };
        if status < 0 || path.0.is_null() {
            return Err(ProfileError::RootIdentityUnavailable);
        }
        let mut length = 0;
        while length <= MAX_PATH_UNITS && unsafe { *path.0.add(length) } != 0 {
            length += 1;
        }
        if length == 0 || length > MAX_PATH_UNITS {
            return Err(ProfileError::RootIdentityUnavailable);
        }
        let units = unsafe { std::slice::from_raw_parts(path.0, length) };
        String::from_utf16(units)
            .map(PathBuf::from)
            .map_err(|_| ProfileError::RootIdentityUnavailable)
    }
    #[cfg(test)]
    fn native_abi_layout() -> (usize, usize, usize, usize, usize) {
        (
            std::mem::size_of::<ObjectAttributes>(),
            std::mem::size_of::<UnicodeString>(),
            std::mem::size_of::<IoStatusBlock>(),
            std::mem::offset_of!(ObjectAttributes, root),
            std::mem::offset_of!(ObjectAttributes, attributes),
        )
    }

    #[cfg(test)]
    mod tests {
        //! Permanent actual-module assertions. Facade RED means unavailable-feature
        //! evidence only; real Windows handle/lock/junction assertions require GREEN.
        use super::*;
        #[cfg(windows)]
        mod windows_tests {
            use super::*;
            use std::{
                ffi::c_void,
                fs::{self, OpenOptions},
                os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
                sync::{Arc, Barrier},
            };
            #[test]
            fn connected_text_recovery_cold_stale_and_isolated() {
                use super::super::connected_text_recovery::ConnectedTextRecovery;
                fn send<T: Send>() {}
                send::<ConnectedTextRecovery>();
                let f=Fixture::new();
                let profile=Arc::new(f.create("connected-text-recovery").unwrap());
                let mut first=ConnectedTextRecovery::open(profile.clone(),"project-a","task-a").unwrap();
                let mut stale=ConnectedTextRecovery::open(profile.clone(),"project-a","task-a").unwrap();
                assert_eq!(first.value(),None);
                first.save("chat-new","hello 🧭").unwrap();
                assert!(stale.save("chat-new","stale").is_err());
                let mut cold=ConnectedTextRecovery::open(profile.clone(),"project-a","task-a").unwrap();
                assert_eq!(cold.value(),Some(("chat-new","hello 🧭")));
                let mut other=ConnectedTextRecovery::open(profile.clone(),"project-a","task-b").unwrap();
                let mut independent=ConnectedTextRecovery::open(profile.clone(),"project-a","task-c").unwrap();
                assert_eq!(other.value(),None);
                other.save("plan-edit","").unwrap();
                let mut speech=super::super::dictation_recovery_store::DictationRecoveryStore::open(profile.clone()).unwrap();
                let speech_read=speech.read_target("project-a",Some("task-z")).unwrap();
                speech.commit_target(&speech_read,Some("speech draft")).unwrap();
                drop(speech);
                independent.save("chat-edit","independent").unwrap();
                cold.save("followup","revised").unwrap();
                assert!(first.clear().is_err());
                assert_eq!(ConnectedTextRecovery::open(profile.clone(),"project-a","task-b").unwrap().value(),Some(("plan-edit","")));
                assert!(cold.save("wrong","text").is_err());
                assert!(cold.save("followup","\0").is_err());
                assert!(cold.save("followup",&"🧭".repeat(8001)).is_err());
                cold.clear().unwrap();
                assert!(stale.save("chat-new","stale after clear").is_err());
                assert_eq!(ConnectedTextRecovery::open(profile.clone(),"project-a","task-a").unwrap().value(),None);
                let mut untouched=ConnectedTextRecovery::open(profile.clone(),"project-a","task-untouched").unwrap();
                let mut absent_noop=ConnectedTextRecovery::open(profile.clone(),"project-a","task-absent").unwrap();
                absent_noop.clear().unwrap();
                independent.clear().unwrap();
                untouched.save("followup","still current").unwrap();
                untouched.clear().unwrap();
                let mut evicted=ConnectedTextRecovery::open(profile.clone(),"project-a","task-evicted").unwrap();
                for index in 0..140 {
                    let task=format!("cleared-task-{index}");
                    let mut ticket=ConnectedTextRecovery::open(profile.clone(),"project-a",&task).unwrap();
                    ticket.save("followup","temporary").unwrap();
                    ticket.clear().unwrap();
                }
                assert!(evicted.save("followup","too old to verify").is_err());
                let store=super::super::dictation_recovery_store::DictationRecoveryStore::open(profile.clone()).unwrap();
                let bytes=store.load().unwrap().unwrap();
                let records=super::super::dictation_recovery_store::parse_speech_records(&bytes).unwrap();
                assert_eq!(records.len(),3); // one live task, speech, and one shared generation
                assert_eq!(records.keys().filter(|k|k.starts_with("native-connected-text-v1:")).count(),1);
                drop(store);
                let isolated=Arc::new(f.create("connected-text-other-profile").unwrap());
                assert_eq!(ConnectedTextRecovery::open(isolated,"project-a","task-b").unwrap().value(),None);
            }
            struct Fixture {
                root: PathBuf,
                local: PathBuf,
                roaming: PathBuf,
            }
            impl Fixture {
                fn new() -> Self {
                    // Source location, not HOME/TEMP/AppData or a user-supplied path.
                    let source = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                        .join("src/ordinary_profile.rs")
                        .canonicalize()
                        .expect("absolute test source");
                    let checkout = source
                        .ancestors()
                        .find(|p| {
                            p.join("rust/Cargo.toml").is_file()
                                && p.join("package.json").is_file()
                                && p.join(".git").exists()
                        })
                        .expect("checkout-bound fixture")
                        .to_path_buf();
                    let artifacts = checkout.join("artifacts/p3-ordinary-profile-tests");
                    fs::create_dir_all(&artifacts).unwrap();
                    let actual = artifacts.canonicalize().unwrap();
                    assert!(actual.starts_with(checkout.canonicalize().unwrap()));
                    let actual = PathBuf::from(
                        actual
                            .to_string_lossy()
                            .strip_prefix(r"\\?\")
                            .unwrap_or(&actual.to_string_lossy()),
                    );
                    assert!(
                        matches!(
                            actual.components().next(),
                            Some(std::path::Component::Prefix(prefix))
                                if matches!(prefix.kind(), std::path::Prefix::Disk(_))
                        ),
                        "fixture must expose a DOS drive path to the intent boundary"
                    );
                    let mut entropy = [0u8; 16];
                    #[link(name = "bcrypt")]
                    unsafe extern "system" {
                        fn BCryptGenRandom(
                            h: *mut c_void,
                            out: *mut u8,
                            len: u32,
                            flags: u32,
                        ) -> i32;
                    }
                    assert_eq!(
                        unsafe {
                            BCryptGenRandom(std::ptr::null_mut(), entropy.as_mut_ptr(), 16, 2)
                        },
                        0
                    );
                    let suffix: String = entropy.iter().map(|b| format!("{b:02x}")).collect();
                    let root = actual.join(format!("a2-{suffix}"));
                    fs::create_dir(&root).unwrap();
                    let local = root.join("fake-local");
                    let roaming = root.join("fake-roaming");
                    fs::create_dir(&local).unwrap();
                    fs::create_dir(&roaming).unwrap();
                    // Deliberately retained evidence. No recursive cleanup or real profile.
                    Self {
                        root,
                        local,
                        roaming,
                    }
                }
                fn create(&self, name: &str) -> Result<OrdinaryProfile, ProfileError> {
                    self.controlled(name, TestControl::default())
                }
                fn controlled(
                    &self,
                    name: &str,
                    control: TestControl,
                ) -> Result<OrdinaryProfile, ProfileError> {
                    create_for_test(&self.root.join(name), &self.local, &self.roaming, control)
                }
            }
            include!("ordinary_profile/ordinary_control_grant_test.rs");
            include!("ordinary_profile/ordinary_run_notice_test.rs");
            include!("ordinary_profile/ordinary_tray_test.rs");
            include!("ordinary_profile/ordinary_control_companion_test.rs");
            include!("ordinary_profile/local_migration_preferences_test.rs");
            include!("ordinary_profile/ordinary_envelope_test.rs");
            include!("ordinary_profile/ordinary_spaces_library_test.rs");
            include!("ordinary_profile/ordinary_spaces_parked_recovery_test.rs");
            include!("ordinary_profile/ordinary_spaces_startup_test.rs");
            include!("ordinary_profile/work_brands_test.rs");
            include!("ordinary_profile/work_document_read_test.rs");
            include!("ordinary_profile/ordinary_sites_edit_test.rs");
            include!("ordinary_profile/hosting_fence_test.rs");
            include!("ordinary_profile/ordinary_discovery_packages_test.rs");
            include!("ordinary_profile/ordinary_history_find_test.rs");
            include!("ordinary_profile/ordinary_archive_image_test.rs");
            include!("ordinary_profile/ordinary_code_snapshot_test.rs");
            include!("ordinary_profile/ordinary_sidebar_pages_test.rs");
            include!("ordinary_profile/ordinary_project_pages_test.rs");
            include!("ordinary_profile/closed_project_documents_test.rs");
            include!("ordinary_profile/closed_discovery_preview_test.rs");
            include!("ordinary_profile/closed_file_comment_speech_test.rs");
            include!("ordinary_profile/closed_linked_documents_test.rs");
            include!("ordinary_profile/closed_project_actions_test.rs");
            include!("ordinary_profile/closed_project_rebind_test.rs");
            include!("ordinary_profile/closed_project_text_edit_test.rs");
            #[test]
            fn new_workspace_matches_original_controller_and_preserves_a_collision() {
                use std::process::Command;
                let fixture=Fixture::new();
                let roots=OrdinarySourceRoots::prepare(Arc::new(fixture.create("native-first-run").unwrap())).unwrap();
                roots.initialize_new_controller().unwrap();
                let (data,projects)=roots.work_rehome_paths().unwrap();
                let before=fs::read(roots.data_dir().join("musebench.sqlite")).unwrap();
                assert_eq!(roots.initialize_new_controller(),Err(ProfileError::Collision));
                assert_eq!(fs::read(roots.data_dir().join("musebench.sqlite")).unwrap(),before);
                let sidebar=roots.read_bootstrap_sidebar(std::time::Instant::now()+std::time::Duration::from_secs(4)).unwrap().unwrap();
                assert!(sidebar["active"].is_null());
                assert_eq!(sidebar["projects"],serde_json::json!([]));
                assert_eq!(sidebar["tasks"],serde_json::json!([]));
                let comparison=Command::new("node")
                    .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
                    .arg("test/fixtures/native-new-controller.mjs").args([data,projects]).arg(&fixture.root)
                    .output().unwrap();
                assert!(comparison.status.success(),"{}",String::from_utf8_lossy(&comparison.stderr));
                println!("{}",String::from_utf8_lossy(&comparison.stdout));
            }
            include!("ordinary_profile/closed_code_composer_test.rs");
            include!("ordinary_profile/closed_composer_speech_test.rs");
            include!("ordinary_profile/closed_code_navigation_test.rs");
            include!("ordinary_profile/closed_tutorial_flow_test.rs");
            include!("ordinary_profile/new_chat_defaults_test.rs");
            include!("ordinary_profile/closed_code_schedules_test.rs");
            include!("ordinary_profile/goal_validation_test.rs");
            include!("ordinary_profile/goal_continuation_test.rs");
            include!("ordinary_profile/closed_schedule_background_test.rs");
            include!("ordinary_profile/closed_schedule_history_test.rs");
            include!("ordinary_profile/closed_code_guidance_test.rs");
            include!("ordinary_profile/closed_customize_test.rs");
            include!("ordinary_profile/closed_code_goal_test.rs");
            include!("ordinary_profile/closed_code_run_options_test.rs");
            include!("ordinary_profile/closed_msp_session_test.rs");
            include!("ordinary_profile/closed_msp_fork_test.rs");
            include!("ordinary_profile/closed_code_relations_test.rs");
            include!("ordinary_profile/ordinary_saved_history_test.rs");
            include!("ordinary_profile/closed_exec_turn_test.rs");
            include!("ordinary_profile/closed_chat_leases_test.rs");
            include!("ordinary_profile/closed_exec_parallel_test.rs");
            include!("ordinary_profile/closed_exec_capture_test.rs");
            include!("ordinary_profile/closed_saved_reports_test.rs");
            include!("ordinary_profile/closed_checkpoint_restore_test.rs");
            include!("ordinary_profile/closed_exec_queue_test.rs");
            include!("ordinary_profile/closed_exec_attachment_test.rs");
            include!("ordinary_profile/closed_exec_sequence_test.rs");
            include!("ordinary_profile/closed_exec_recovery_test.rs");
            include!("ordinary_profile/closed_code_queue_test.rs");
            include!("ordinary_profile/closed_code_workflows_test.rs");
            include!("ordinary_profile/closed_code_history_tools_test.rs");
            include!("ordinary_profile/closed_code_shelf_test.rs");
            include!("ordinary_profile/closed_saved_draft_media_test.rs");
            include!("ordinary_profile/ordinary_sites_generation_history_test.rs");
            include!("ordinary_profile/ordinary_sites_migration_test.rs");
            include!("ordinary_profile/portable_code_export_test.rs");
            include!("ordinary_profile/ordinary_sites_generation_workspace_test.rs");
            include!("ordinary_profile/personal_pins_test.rs");
            include!("ordinary_profile/personal_pins_export_test.rs");
            include!("ordinary_profile/portable_work_export_test.rs");
            include!("ordinary_profile/ordinary_mobile_devices_test.rs");
            include!("ordinary_profile/mobile_pairing_client_test.rs");
            include!("ordinary_profile/ordinary_desktop_assist_test.rs");
            include!("ordinary_profile/native_usage_analytics_test.rs");
            include!("ordinary_profile/native_billing_test.rs");
            include!("ordinary_profile/saved_run_report_test.rs");
            include!("ordinary_profile/ordinary_finance_summary_test.rs");
            include!("ordinary_profile/ordinary_finance_plaid_test.rs");
            include!("ordinary_profile/ordinary_finance_transfer_test.rs");
            include!("ordinary_profile/ordinary_finance_model_question_test.rs");
            include!("ordinary_profile/ordinary_finance_question_run_test.rs");
            include!("ordinary_profile/ordinary_finance_source_actions_test.rs");
            #[test]
            fn ordinary_sites_reads_only_the_owned_single_link_library() {
                let fixture = Fixture::new();
                let profile = Arc::new(fixture.create("sites-read").unwrap());
                let roots = OrdinarySourceRoots::prepare(profile).unwrap();
                let directory = roots.data_dir().join("sites");
                let owner = ordinary_sites_owner::OrdinarySitesOwner::open(roots.clone()).unwrap();
                assert_eq!(owner.library_bytes().unwrap(), None);
                let path = directory.join("library.json");
                let data = br#"{"version":1,"sites":[],"activeId":null}"#;
                fs::write(&path, data).unwrap();
                assert_eq!(owner.library_bytes().unwrap().as_deref(), Some(&data[..]));
                let id = "0f0491ba-149d-4c0c-8837-a7b58212ed1d";
                let hash = "a".repeat(64);
                let bundle = br#"{"files":[]}"#;
                fs::write(directory.join("bundles").join(format!("{id}-{hash}.json")), bundle).unwrap();
                assert_eq!(owner.bundle_bytes(id, &hash).unwrap().as_deref(), Some(&bundle[..]));
                assert!(owner.bundle_bytes("../library.json", &hash).is_err());
                let alias = directory.join("fixture-alias.json");
                drop(owner);
                fs::hard_link(&path, &alias).unwrap();
                let mut owner = ordinary_sites_owner::OrdinarySitesOwner::open(roots).unwrap();
                assert!(owner.library_bytes().is_err());
                owner.fence_unknown();
                assert!(owner.bundle_bytes(id, &hash).is_err());
            }
            fn install_migration_receipts(roots:&OrdinarySourceRoots,profile_path:&Path,files:&[(&str,&[u8])])->Vec<PathBuf>{
                use sha2::{Digest,Sha256};
                let source_hash="a".repeat(64);let destination_identity=roots.migration_root_identity();
                let planned_files:Vec<_>=files.iter().map(|(path,bytes)|serde_json::json!({"root":"data","destination":path,"sha256":format!("{:x}",Sha256::digest(bytes)),"bytes":bytes.len(),"identity":null})).collect();
                let plan=serde_json::json!({"schemaVersion":1,"status":"prepared","sourceSnapshot":profile_path.join("missing-source-snapshot"),"sourceGeneration":"fixture-generation","sourceManifestSha256":source_hash,"destinationIdentity":destination_identity,"selectedIds":["sites-local"],"files":planned_files,"directories":[],"plannedDirectories":[["data","sites"]],"codeReceipt":null,"workReceipt":null});
                let plan_bytes=serde_json::to_vec(&plan).unwrap();let mut plan_file=roots.create_migration_receipt().unwrap();std::io::Write::write_all(&mut plan_file,&plan_bytes).unwrap();plan_file.sync_all().unwrap();
                let dirs=roots.create_migration_directories_at(MigrationRoot::Data,"sites").unwrap();
                let directory_rows:Vec<_>=dirs.iter().map(|(path,identity)|serde_json::json!({"root":"data","destination":path,"identity":identity})).collect();
                let mut committed_files=Vec::new();let mut paths=Vec::new();
                for (path,bytes) in files{
                    let sha256=format!("{:x}",Sha256::digest(bytes));let mut output=roots.create_migration_file_at(MigrationRoot::Data,path).unwrap();let identity=roots.migration_file_identity_at(MigrationRoot::Data,path).unwrap().unwrap();
                    let key=format!("{:x}",Sha256::digest(format!("data\0{path}").as_bytes()));let intent=serde_json::to_vec(&serde_json::json!({"schemaVersion":1,"root":"data","destination":path,"sha256":sha256,"bytes":bytes.len(),"identity":identity})).unwrap();roots.create_migration_output_intent(&key,&intent).unwrap();
                    std::io::Write::write_all(&mut output,bytes).unwrap();output.sync_all().unwrap();paths.push(profile_path.join("source-data").join(path));
                    committed_files.push(serde_json::json!({"root":"data","destination":path,"sha256":sha256,"bytes":bytes.len(),"identity":roots.migration_file_identity_at(MigrationRoot::Data,path).unwrap().unwrap()}));
                }
                let commit=serde_json::json!({"schemaVersion":1,"status":"committed","sourceSnapshot":profile_path.join("missing-source-snapshot"),"sourceGeneration":"fixture-generation","sourceManifestSha256":source_hash,"destinationIdentity":destination_identity,"selectedIds":["sites-local"],"files":committed_files,"directories":directory_rows,"plannedDirectories":[["data","sites"]],"codeReceipt":null,"workReceipt":null});
                let bytes=serde_json::to_vec(&commit).unwrap();roots.create_migration_commit(&bytes).unwrap();paths
            }
            fn reopen_migration_roots(path:&Path)->OrdinarySourceRoots{
                crate::ordinary_profile::open_existing_migration_profile(path).expect("reopen disposable ordinary profile")
            }
            fn install_prepared_migration_plan(roots:&OrdinarySourceRoots,profile_path:&Path,path:&str,bytes:&[u8]){
                use sha2::{Digest,Sha256};
                let plan=serde_json::json!({"schemaVersion":1,"status":"prepared","sourceSnapshot":profile_path.join("missing-source-snapshot"),"sourceGeneration":"fixture-generation","sourceManifestSha256":"b".repeat(64),"destinationIdentity":roots.migration_root_identity(),"selectedIds":["sites-local"],"files":[{"root":"data","destination":path,"sha256":format!("{:x}",Sha256::digest(bytes)),"bytes":bytes.len(),"identity":null}],"directories":[],"plannedDirectories":[["data","sites"]],"codeReceipt":null,"workReceipt":null});
                let encoded=serde_json::to_vec(&plan).unwrap();let mut record=roots.create_migration_receipt().unwrap();std::io::Write::write_all(&mut record,&encoded).unwrap();record.sync_all().unwrap();
            }
            fn install_prepared_file_with_intent(roots:&OrdinarySourceRoots,path:&str,expected:&[u8],payload:&[u8]){
                use sha2::{Digest,Sha256};
                // The production journal records parent identities before individual files.
                // Without this intent rollback rejects the directory before checking bytes.
                let created = roots.create_migration_directories_at(MigrationRoot::Data, "sites").unwrap();
                assert_eq!(created.len(), 1);
                for (directory, identity) in created {
                    let key = format!("{:x}", Sha256::digest(format!("data\0{directory}").as_bytes()));
                    let intent = serde_json::to_vec(&serde_json::json!({
                        "schemaVersion": 1, "root": "data", "destination": directory, "identity": identity
                    })).unwrap();
                    roots.create_migration_directory_intent(&key, &intent).unwrap();
                }
                let mut file=roots.create_migration_file_at(MigrationRoot::Data,path).unwrap();let identity=roots.migration_file_identity_at(MigrationRoot::Data,path).unwrap().unwrap();
                let key=format!("{:x}",Sha256::digest(format!("data\0{path}").as_bytes()));let intent=serde_json::to_vec(&serde_json::json!({"schemaVersion":1,"root":"data","destination":path,"sha256":format!("{:x}",Sha256::digest(expected)),"bytes":expected.len(),"identity":identity})).unwrap();roots.create_migration_output_intent(&key,&intent).unwrap();
                std::io::Write::write_all(&mut file,payload).unwrap();file.sync_all().unwrap();
            }
            #[test]
            fn private_stages_remove_cancelled_bytes_and_never_replace_a_collision() {
                let fixture = Fixture::new();
                let profile = Arc::new(fixture.create("private-stages").unwrap());
                let roots = OrdinarySourceRoots::prepare(profile).unwrap();
                let root = &roots.profile.chain.last().file;
                let leaf = ".sites-fixture.tmp";
                let entering = std::cell::Cell::new(true);
                assert!(write_private_stage(root, leaf, b"cancel", || entering.replace(false)).is_err());
                assert!(matches!(open_relative(root, leaf, false, true), Err(ProfileError::MissingEntry)));
                let id = write_private_stage(root, leaf, b"original", || true).unwrap();
                assert!(write_private_stage(root, leaf, b"replace", || true).is_err());
                let file = open_relative(root, leaf, false, true).unwrap();
                check_regular(&file, id).unwrap();
                let mut buffer = Vec::new();
                std::io::Read::read_to_end(&mut &file, &mut buffer).unwrap();
                assert_eq!(buffer, b"original");
            }

            #[test]
            fn migration_rename_collision_with_failed_disposition_retains_staging() {
                use std::io::Write;
                let fixture = Fixture::new();
                let roots = OrdinarySourceRoots::prepare(Arc::new(fixture.create("migration-cleanup-fault").unwrap())).unwrap();
                let root = &roots.profile.chain.last().file;
                let staging = ".migration-record-fault.tmp";
                let final_name = "migration-fault.json";
                let staged = nt_open_shared_inner(Some(root), staging, true, true, Some(0), true).unwrap();
                mark_delete_on_close(&staged).unwrap();
                (&staged).write_all(b"complete staged record").unwrap();
                staged.sync_all().unwrap();
                ordinary_pins_transfer::retain_created_file(&staged).unwrap();
                let final_file = nt_open_shared_inner(Some(root), final_name, true, true, Some(0), true).unwrap();
                (&final_file).write_all(b"existing receipt").unwrap();
                drop(final_file);
                let probe_path = fixture.root.join("disposition-probe");
                fs::write(&probe_path, b"probe").unwrap();
                let no_delete_access = fs::File::open(&probe_path).unwrap();
                let error = fresh_controller::rename_new(&staged, final_name).unwrap_err();
                assert_eq!(error, ProfileError::CreationFailed);
                let result = rename_failure_with_cleanup(error, true, || {
                    // A read-only Windows handle cannot set file disposition.
                    mark_delete_on_close(&no_delete_access)
                });
                assert_eq!(result, ProfileError::CleanupUnknownAfterCreationFailed);
                drop(staged);
                let mut actual = Vec::new();
                std::io::Read::read_to_end(&mut open_relative(root, final_name, false, true).unwrap(), &mut actual).unwrap();
                assert_eq!(actual, b"existing receipt");
                actual.clear();
                std::io::Read::read_to_end(&mut open_relative(root, staging, false, true).unwrap(), &mut actual).unwrap();
                assert_eq!(actual, b"complete staged record");
            }
            #[test]
            fn migration_output_boundaries_recover_only_recorded_outputs() {
                use sha2::{Digest, Sha256};
                use crate::storage::{MigrationOutputFile, MigrationOutputDirectory};
                for point in ["before-directory", "after-directory", "before-file", "after-file"] {
                    let fixture = Fixture::new();
                    let path = fixture.root.join("migration-boundary");
                    let profile = Arc::new(fixture.create("migration-boundary").unwrap());
                    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
                    let payload = b"complete";
                    install_prepared_migration_plan(&roots, &path, "sites/library.json", payload);
                    let files = [MigrationOutputFile { root: "data", destination: "sites/library.json".into(),
                        bytes: payload.to_vec(), sha256: format!("{:x}", Sha256::digest(payload)) }];
                    let dirs = [MigrationOutputDirectory { root: "data", destination: "sites".into() }];
                    let result = crate::storage::publish_migration_outputs_with_boundary(&roots, &files, &dirs, |stage, index| {
                        if stage == point && index == 0 { Err(crate::storage::StorageError("IO")) } else { Ok(()) }
                    });
                    assert!(result.is_err(), "{point}");
                    drop(roots); drop(profile);
                    // Keep unrelated content outside the owned output directory.
                    let unrelated = path.join("source-data/unrelated.bin");
                    fs::write(&unrelated, b"user").unwrap();
                    crate::storage::prepare_local_rollback(&path).unwrap().commit().unwrap();
                    assert!(!path.join("source-data/sites").exists(), "{point}");
                    assert_eq!(fs::read(unrelated).unwrap(), b"user");
                    assert!(path.join("migration-rollback-complete.json").is_file());
                }
            }
            #[test]
            fn migration_commit_record_faults_leave_prepared_recovery() {
                for point in ["create", "write", "sync", "reopen", "rename"] {
                    let fixture = Fixture::new();
                    let path = fixture.root.join("migration-commit-fault");
                    let profile = Arc::new(fixture.create("migration-commit-fault").unwrap());
                    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
                    install_prepared_migration_plan(&roots, &path, "sites/library.json", b"expected");
                    assert!(roots.create_profile_record_with_boundary("migration-commit.json", b"complete", |stage| {
                        if stage == point { Err(ProfileError::IdentityChanged) } else { Ok(()) }
                    }).is_err());
                    assert!(matches!(roots.read_migration_commit(), Err(ProfileError::MissingEntry)));
                    drop(roots); drop(profile);
                    crate::storage::prepare_local_rollback(&path).unwrap().commit().unwrap();
                    assert!(path.join("migration-rollback-complete.json").is_file());
                }
            }
            #[test]
            fn migration_records_publish_complete_without_replacing_or_leaving_partial_final() {
                use std::io::Write;
                let fixture=Fixture::new();
                let profile=Arc::new(fixture.create("migration-atomic-records").unwrap());
                let roots=OrdinarySourceRoots::prepare(profile.clone()).unwrap();
                let root=&roots.profile.chain.last().file;
                let pending=nt_open_shared_inner(Some(root), ".migration-record-fixture.tmp", true, true, Some(0), true).unwrap();
                mark_delete_on_close(&pending).unwrap();
                (&pending).write_all(b"partial").unwrap();
                drop(pending);
                assert!(matches!(open_relative(root, ".migration-record-fixture.tmp", false, true), Err(ProfileError::MissingEntry)));
                assert!(matches!(roots.read_migration_receipt(), Err(ProfileError::MissingEntry)));
                let expected=br#"{"fixture":"complete"}"#;
                drop(roots.publish_migration_receipt(expected).unwrap());
                assert_eq!(roots.read_migration_receipt().unwrap(), expected);
                assert!(roots.publish_migration_receipt(b"other").is_err());
                assert_eq!(roots.read_migration_receipt().unwrap(), expected);
            }
            #[test]
            fn migration_preexisting_destination_content_is_never_adopted(){
                let fixture=Fixture::new();let path=fixture.root.join("migration-preexisting");let profile=Arc::new(fixture.create("migration-preexisting").unwrap());let roots=OrdinarySourceRoots::prepare(profile.clone()).unwrap();let mut file=roots.create_migration_file_at(MigrationRoot::Data,"foreign.bin").unwrap();std::io::Write::write_all(&mut file,b"foreign").unwrap();file.sync_all().unwrap();drop(roots);drop(profile);
                assert!(crate::ordinary_profile::open_migration_destination(&path).is_err());assert_eq!(fs::read(path.join("source-data/foreign.bin")).unwrap(),b"foreign");
            }
            #[test]
            fn migration_empty_prepared_plan_can_be_rolled_back(){
                let fixture=Fixture::new();let path=fixture.root.join("migration-empty-plan");let profile=Arc::new(fixture.create("migration-empty-plan").unwrap());let roots=OrdinarySourceRoots::prepare(profile.clone()).unwrap();install_prepared_migration_plan(&roots,&path,"sites/library.json",b"expected");drop(roots);drop(profile);
                crate::storage::prepare_local_rollback(&path).unwrap().commit().unwrap();assert!(!path.join("migration-commit.json").exists());assert!(path.join("migration-rollback-complete.json").is_file());let roots=reopen_migration_roots(&path);crate::storage::verify_migration_profile_ready(&roots).unwrap();
            }
            #[test]
            fn ordinary_reopen_initializes_only_migration_destinations_without_code() {
                let fixture=Fixture::new();
                let path=fixture.root.join("migration-without-code");
                let profile=Arc::new(fixture.create("migration-without-code").unwrap());
                let roots=OrdinarySourceRoots::prepare(profile).unwrap();
                assert!(!crate::storage::initialize_missing_migration_controller(&roots).unwrap());
                let files=install_migration_receipts(&roots,&path,&[("sites/library.json",b"selected")]);
                assert!(crate::storage::initialize_missing_migration_controller(&roots).unwrap());
                assert_eq!(fs::read(&files[0]).unwrap(),b"selected");
                assert!(!crate::storage::initialize_missing_migration_controller(&roots).unwrap());
                assert!(roots.read_bootstrap_sidebar(std::time::Instant::now()+std::time::Duration::from_secs(2)).unwrap().is_some());

                let path=fixture.root.join("migration-empty-rollback");
                let profile=Arc::new(fixture.create("migration-empty-rollback").unwrap());
                let roots=OrdinarySourceRoots::prepare(profile).unwrap();
                install_prepared_migration_plan(&roots,&path,"sites/library.json",b"expected");
                assert!(crate::storage::initialize_missing_migration_controller(&roots).is_err());
                drop(roots);
                crate::storage::prepare_local_rollback(&path).unwrap().commit().unwrap();
                let roots=reopen_migration_roots(&path);
                assert!(crate::storage::initialize_missing_migration_controller(&roots).unwrap());
                assert!(roots.read_bootstrap_sidebar(std::time::Instant::now()+std::time::Duration::from_secs(2)).unwrap().is_some());
            }
            #[test]
            fn pending_migration_file_is_removed_on_short_write_and_published_only_when_verified() {
                let fixture=Fixture::new();
                let profile=Arc::new(fixture.create("migration-pending-output").unwrap());
                let roots=OrdinarySourceRoots::prepare(profile).unwrap();
                let (mut file,identity)=roots.create_pending_migration_file_at(MigrationRoot::Data,"short.bin").unwrap();
                std::io::Write::write_all(&mut file,b"short").unwrap();
                file.sync_all().unwrap();
                use sha2::{Digest, Sha256};
                let digest=format!("{:x}",Sha256::digest(b"complete"));
                assert!(roots.finish_pending_migration_file(&file,&identity,&digest,8).is_err());
                drop(file);
                assert!(roots.migration_file_identity_at(MigrationRoot::Data,"short.bin").unwrap().is_none());
                let (mut file,identity)=roots.create_pending_migration_file_at(MigrationRoot::Data,"complete.bin").unwrap();
                std::io::Write::write_all(&mut file,b"complete").unwrap();
                file.sync_all().unwrap();
                roots.finish_pending_migration_file(&file,&identity,&digest,8).unwrap();
                drop(file);
                assert_eq!(roots.migration_file_identity_at(MigrationRoot::Data,"complete.bin").unwrap().as_deref(),Some(identity.as_str()));
                assert_eq!(roots.migration_file_matches_at(MigrationRoot::Data,"complete.bin",&digest,8).unwrap(),Some(true));
            }
            #[test]
            fn migration_nonzero_partial_output_is_quarantined(){
                let fixture=Fixture::new();let path=fixture.root.join("migration-partial-output");let profile=Arc::new(fixture.create("migration-partial-output").unwrap());let roots=OrdinarySourceRoots::prepare(profile.clone()).unwrap();install_prepared_migration_plan(&roots,&path,"sites/library.json",b"complete payload");install_prepared_file_with_intent(&roots,"sites/library.json",b"complete payload",b"partial");drop(roots);drop(profile);
                assert_eq!(crate::storage::prepare_local_rollback(&path).err().unwrap().0,"PARTIAL_OUTPUT");assert_eq!(fs::read(path.join("source-data/sites/library.json")).unwrap(),b"partial");assert!(!path.join("migration-rollback-complete.json").exists());
            }
            #[test]
            fn migration_rollback_preserves_unrelated_and_accepts_missing_source() {
                let fixture=Fixture::new();let profile_path=fixture.root.join("migration-success");let profile=Arc::new(fixture.create("migration-success").unwrap());let roots=OrdinarySourceRoots::prepare(profile.clone()).unwrap();
                let owned=install_migration_receipts(&roots,&profile_path,&[("sites/library.json",b"owned library")]);
                let mut unrelated=roots.create_migration_file_at(MigrationRoot::Data,"unrelated.bin").unwrap();std::io::Write::write_all(&mut unrelated,b"user file").unwrap();unrelated.sync_all().unwrap();
                crate::storage::verify_migration_profile_ready(&roots).unwrap();drop(roots);drop(profile);
                let rollback=crate::storage::prepare_local_rollback(&profile_path).unwrap();assert!(rollback.summary().contains("unavailable or no longer validates"));rollback.commit().unwrap();
                assert!(!owned[0].exists());assert_eq!(fs::read(profile_path.join("source-data/unrelated.bin")).unwrap(),b"user file");
                let roots=reopen_migration_roots(&profile_path);crate::storage::verify_migration_profile_ready(&roots).unwrap();
            }
            #[test]
            fn migration_rollback_refuses_changed_file_and_retains_receipt() {
                let fixture=Fixture::new();let profile_path=fixture.root.join("migration-changed");let profile=Arc::new(fixture.create("migration-changed").unwrap());let roots=OrdinarySourceRoots::prepare(profile.clone()).unwrap();
                let owned=install_migration_receipts(&roots,&profile_path,&[("sites/library.json",b"original bytes")]);drop(roots);drop(profile);
                fs::write(&owned[0],b"user edit").unwrap();assert!(crate::storage::prepare_local_rollback(&profile_path).is_err());
                assert_eq!(fs::read(&owned[0]).unwrap(),b"user edit");assert!(profile_path.join("migration-commit.json").is_file());
            }
            #[test]
            fn migration_rollback_resumes_partial_delete_with_receipts() {
                let fixture=Fixture::new();let profile_path=fixture.root.join("migration-partial");let profile=Arc::new(fixture.create("migration-partial").unwrap());let roots=OrdinarySourceRoots::prepare(profile.clone()).unwrap();
                let owned=install_migration_receipts(&roots,&profile_path,&[("sites/library.json",b"first"),("sites/bundle.json",b"second")]);
                let progress=serde_json::to_vec(&serde_json::json!({"schemaVersion":1,"status":"in-progress","sourceManifestSha256":"a".repeat(64),"destinationIdentity":roots.migration_root_identity()})).unwrap();roots.create_migration_rollback(&progress).unwrap();drop(roots);drop(profile);
                fs::remove_file(&owned[0]).unwrap();assert!(crate::storage::verify_migration_profile_ready(&reopen_migration_roots(&profile_path)).is_err());
                crate::storage::prepare_local_rollback(&profile_path).unwrap().commit().unwrap();assert!(!owned[1].exists());
                let roots=reopen_migration_roots(&profile_path);crate::storage::verify_migration_profile_ready(&roots).unwrap();assert!(profile_path.join("migration-receipt.json").is_file());assert!(profile_path.join("migration-rollback-complete.json").is_file());
            }
            #[test]
            fn recovery_store_commit_reopen_bounds_and_owner_lock() {
                use super::super::dictation_recovery_store::{DictationRecoveryStore,RecoveryError};
                let f=Fixture::new();let profile=Arc::new(f.create("recovery-store").unwrap());
                assert!(matches!(DictationRecoveryStore::open_injected_read_failure(profile.clone()),Err(RecoveryError::Unavailable)));
                let mut store=DictationRecoveryStore::open(profile.clone()).unwrap();
                assert!(matches!(DictationRecoveryStore::open(profile.clone()),Err(RecoveryError::Unavailable)));
                assert!(store.load().unwrap().is_none());
                let bytes=br#"{"version":1,"records":{"native-dictation:35bccbfd8c7529380b278a84081eb482892904c5b43c327aa801526b57f9e358":"hello"}}"#;
                let first=store.commit(bytes).unwrap();assert_eq!(first.revision(),1);assert_eq!(store.load().unwrap().unwrap(),bytes);
                assert_eq!(store.review_target("p",None).unwrap().as_deref(),Some("hello"));
                assert!(store.review_target("p",Some("other")).unwrap().is_none());
                let slot=f.root.join("recovery-store").join("source-data").join("dictation-recovery-v1.json");
                let held=store.hold_read_for_test().unwrap();
                assert!(OpenOptions::new().write(true).open(&slot).is_err());drop(held);
                let updated=br#"{"version":1,"records":{"owner":"updated"}}"#;
                let second=store.commit(updated).unwrap();assert_eq!(second.revision(),2);assert_ne!(first.sha256(),second.sha256());assert_eq!(store.load().unwrap().unwrap(),updated);
                assert!(matches!(store.commit(br#"{"version":1,"records":{"x":"a","x":"b"}}"#),Err(RecoveryError::Invalid)));
                assert!(matches!(store.commit(&vec![b' ';8*1024*1024+1]),Err(RecoveryError::Invalid)));
                assert_eq!(store.load().unwrap().unwrap(),updated);drop(store);drop(profile);
                let profile=Arc::new(reopen_inner(&f.root.join("recovery-store"),PolicySource::Test(f.local.clone(),f.roaming.clone())).unwrap());
                let reopened=DictationRecoveryStore::open(profile).unwrap();assert_eq!(reopened.load().unwrap().unwrap(),updated);drop(reopened);
                let slot=f.root.join("recovery-store").join("source-data").join("dictation-recovery-v1.json");
                fs::write(&slot,b"corrupt").unwrap();
                let profile=Arc::new(reopen_inner(&f.root.join("recovery-store"),PolicySource::Test(f.local.clone(),f.roaming.clone())).unwrap());
                assert!(matches!(DictationRecoveryStore::open(profile),Err(RecoveryError::Invalid)));
                assert_eq!(fs::read(slot).unwrap(),b"corrupt");
            }
            #[test]
            fn recovery_target_transaction_preserves_other_owners_and_rejects_stale_tokens() {
                use super::super::dictation_recovery_store::{DictationRecoveryStore,RecoveryError};
                let f=Fixture::new();let profile=Arc::new(f.create("recovery-targets").unwrap());
                let mut store=DictationRecoveryStore::open(profile).unwrap();
                let a=store.read_target("project",None).unwrap();let stale_b=store.read_target("project",Some("chat-b")).unwrap();
                assert_eq!(a.text(),None);let first=store.commit_target(&a,Some("first \u{1f9ed}")).unwrap();assert_eq!(first.revision(),1);
                assert!(matches!(store.commit_target(&stale_b,Some("must not write")),Err(RecoveryError::Conflict)));
                let b=store.read_target("project",Some("chat-b")).unwrap();let second=store.commit_target(&b,Some("other" )).unwrap();assert_eq!(second.revision(),2);
                let a=store.read_target("project",None).unwrap();assert_eq!(a.text(),Some("first \u{1f9ed}"));
                let other_profile=Arc::new(f.create("other-recovery-owner").unwrap());let mut other=DictationRecoveryStore::open(other_profile).unwrap();
                assert!(matches!(other.commit_target(&a,Some("wrong owner")),Err(RecoveryError::Conflict)));
                // A later capture in the same target must survive a retirement
                // prepared from the earlier review, including its original prefix.
                store.commit_target(&a,Some("first \u{1f9ed} later capture")).unwrap();
                assert!(matches!(store.commit_target(&a,None),Err(RecoveryError::Conflict)));
                let fresh=store.read_target("project",None).unwrap();
                assert_eq!(fresh.text(),Some("first \u{1f9ed} later capture"));
                let third=store.commit_target(&fresh,None).unwrap();assert_eq!(third.revision(),4);
                assert_eq!(store.read_target("project",None).unwrap().text(),None);
                assert_eq!(store.read_target("project",Some("chat-b")).unwrap().text(),Some("other"));
            }
            #[test]
            fn recovery_store_failed_commit_preserves_or_fences() {
                use super::super::dictation_recovery_store::{DictationRecoveryStore,RecoveryError};
                let f=Fixture::new();let profile=Arc::new(f.create("recovery-failures").unwrap());
                let mut store=DictationRecoveryStore::open(profile).unwrap();
                let old=br#"{"version":1,"records":{"owner":"old"}}"#;let new=br#"{"version":1,"records":{"owner":"new"}}"#;
                store.commit(old).unwrap();assert!(matches!(store.commit_injected(new,1),Err(RecoveryError::Unavailable)));
                assert_eq!(store.load().unwrap().unwrap(),old);
                let target=store.read_target("project",None).unwrap();
                assert!(matches!(store.commit_target_injected(&target,Some("new"),2),Err(RecoveryError::Unknown)));
                assert!(matches!(store.load(),Err(RecoveryError::Unknown)));
                assert!(matches!(store.commit(new),Err(RecoveryError::Unknown)));
            }
            #[test]
            fn source_roots_are_fixed_and_retain_the_exact_profile() {
                let fixture = Fixture::new();
                let profile = Arc::new(fixture.create("source-roots").unwrap());
                let weak = Arc::downgrade(&profile);
                let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
                assert!(roots.revalidate().is_ok());
                assert!(roots.data_dir().ends_with("source-data"));
                assert!(roots.projects_dir().ends_with("projects"));
                assert!(roots.new_projects_dir().ends_with("new-projects"));
                assert!(roots.cli_profile().ends_with("cli-profile"));
                let second = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
                assert!(Arc::ptr_eq(&roots.handles, &second.handles));
                drop(second);
                drop(profile);
                assert!(weak.upgrade().is_some());
                assert!(roots.revalidate().is_ok());
                drop(roots);
                assert!(weak.upgrade().is_none());
            }
            #[test]
            fn render_session_keeps_fresh_private_directories_held() {
                let fixture = Fixture::new();
                let profile = Arc::new(fixture.create("render-lease").unwrap());
                let roots = OrdinarySourceRoots::prepare(profile).unwrap();
                let lease = roots.create_render_lease().unwrap();
                let path = lease.directory().unwrap();
                for name in ["staging", "artifacts", "jobs"] {
                    assert!(path.join(name).is_dir());
                }
                for name in ["staging", "artifacts", "jobs"] {
                    let directory = path.join(name);
                    let temporary = directory.join("fixture.tmp");
                    let published = directory.join("fixture.json");
                    std::fs::write(&temporary, b"owned").unwrap();
                    std::fs::rename(&temporary, &published).unwrap();
                    assert_eq!(std::fs::read(&published).unwrap(), b"owned");
                    assert!(std::fs::rename(&directory, path.join(format!("moved-{name}"))).is_err());
                    std::fs::remove_file(&published).unwrap();
                    assert!(std::fs::remove_dir(&directory).is_err());
                }
                assert!(std::fs::rename(&path, path.with_extension("moved")).is_err());
                assert!(std::fs::remove_dir(&path).is_err());
                assert!(lease.revalidate().is_ok());
            }
            #[test]
            fn dropped_images_hold_the_reviewed_file_and_reject_unrelated_purposes() {
                use crate::{services::FilePurpose, windows_services::NativeDroppedFile};
                let fixture = Fixture::new();
                let path = fixture.root.join("image.PNG");
                fs::write(&path, b"fixture").unwrap();
                let held = NativeDroppedFile::open(&path, FilePurpose::CodeDraftImages).unwrap();
                assert_eq!(held.file().unwrap().metadata().unwrap().len(), 7);
                assert!(NativeDroppedFile::open(&path, FilePurpose::DocumentPreview).is_err());
                assert!(fs::write(&path, b"replacement").is_err());
                assert!(fs::rename(&path, fixture.root.join("moved.png")).is_err());
                drop(held);
                assert!(NativeDroppedFile::open(&path, FilePurpose::WorkMedia).is_ok());
                fs::write(&path, b"").unwrap();
                assert!(NativeDroppedFile::open(&path, FilePurpose::CodeDraftImages).is_err());
            }
            #[test]
            fn model_workspace_rechecks_the_selected_directory_and_default_billing() {
                let fixture = Fixture::new();
                let roots = OrdinarySourceRoots::prepare(Arc::new(fixture.create("catalog-home").unwrap())).unwrap();
                let project = roots.new_projects_dir().join("model-project");
                fs::create_dir(&project).unwrap();
                let held = roots.model_workspace(project.to_str().unwrap()).unwrap();
                assert!(roots.check_model_workspace(&held).is_ok());
                assert!(fs::rename(&project, project.with_file_name("moved")).is_err());
                assert!(roots.model_workspace(roots.cli_profile().to_str().unwrap()).is_err());
                // Joining onto a verbatim Windows PathBuf consumes ".." before the call.
                assert!(roots.model_workspace(&format!("{}\\..", project.display())).is_err());
                fs::write(roots.data_dir().join("code-billing.bin"), b"opaque test record").unwrap();
                assert!(roots.check_model_workspace(&held).is_err());
                assert!(roots.model_workspace(project.to_str().unwrap()).is_err());
            }
            #[test]
            fn ordinary_personal_retains_fixed_owner_and_reopens() {
                let fixture=Fixture::new();
                let roots=OrdinarySourceRoots::prepare(Arc::new(fixture.create("personal-owner").unwrap())).unwrap();
                let owner=OrdinaryPersonalLease::open(roots.clone()).unwrap();
                let dir=roots.data_dir().join("personal");
                fs::write(dir.join("pins.tmp"),b"saved").unwrap();
                fs::rename(dir.join("pins.tmp"),dir.join("pins.json")).unwrap();
                assert!(fs::rename(&dir,roots.data_dir().join("other-personal")).is_err());
                assert!(owner.revalidate().is_ok());drop(owner);
                let reopened=OrdinaryPersonalLease::open(roots).unwrap();
                assert!(reopened.revalidate().is_ok());
                assert_eq!(fs::read(dir.join("pins.json")).unwrap(),b"saved");
            }
            #[test]
            fn work_publication_uses_retained_siblings_and_fences_unknown() {
                use sha2::{Digest, Sha256};
                use super::super::work_publication::{WorkPublicationPhase as Phase,WorkPublicationError};
                let fixture=Fixture::new();
                let roots=OrdinarySourceRoots::prepare(Arc::new(fixture.create("work-publish").unwrap())).unwrap();
                let item="0d6bb25e-dcf0-4cf9-871a-45b8ffce768b";
                let work=roots.data_dir().join("work");
                let dir=work.join("documents").join(format!("{:x}",Sha256::digest(item.as_bytes())));
                fs::create_dir_all(dir.join("snapshots")).unwrap();
                let mut lease=roots.acquire_work_write(item).unwrap();
                let temp=".work-document-9f4b2c3d-0abc-4abc-8abc-0123456789ab.tmp";
                let doc=format!(r#"{{"id":"{item}","revision":1}}"#);
                let pointer=format!(r#"{{"version":1,"itemId":"{item}","head":1,"history":[{{"revision":1}}]}}"#);
                let manifest=r#"{"version":1,"items":[]}"#;
                let digest: [u8;32]=Sha256::digest(doc.as_bytes()).into();
                fs::write(dir.join("snapshots").join(temp),doc.as_bytes()).unwrap();
                assert!(matches!(lease.publish_staged(Phase::Snapshot,1,temp,doc.len() as u64,[0;32]),Err(WorkPublicationError::Invalid)));
                lease.publish_staged(Phase::Snapshot,1,temp,doc.len() as u64,digest).unwrap();
                assert_eq!(fs::read(dir.join("snapshots").join(format!("r1-{}.json",hex(&digest)))).unwrap(),doc.as_bytes());
                for (phase,destination,content) in [(Phase::Backup,"revisions.previous.json",pointer.as_str()),(Phase::Pointer,"revisions.json",pointer.as_str()),(Phase::Mirror,"work-document.json",doc.as_str())] {
                    fs::write(dir.join(destination),b"old").unwrap();fs::write(dir.join(temp),content).unwrap();
                    lease.publish_staged(phase,1,temp,content.len() as u64,Sha256::digest(content.as_bytes()).into()).unwrap();
                    assert_eq!(fs::read(dir.join(destination)).unwrap(),content.as_bytes());
                }
                let mt=".work-9f4b2c3d-0abc-4abc-8abc-0123456789ab.tmp";
                fs::write(work.join("manifest.json"),b"old").unwrap();fs::write(work.join(mt),manifest).unwrap();
                lease.publish_staged(Phase::Manifest,1,mt,manifest.len() as u64,Sha256::digest(manifest.as_bytes()).into()).unwrap();
                assert_eq!(fs::read(work.join("manifest.json")).unwrap(),manifest.as_bytes());
                lease.finish_after_source_ack().unwrap();
                let mut lease=roots.acquire_work_write(item).unwrap();
                fs::write(dir.join("snapshots").join(temp),doc.as_bytes()).unwrap();
                assert!(matches!(lease.publish_staged(Phase::Snapshot,1,temp,doc.len() as u64,digest),Err(WorkPublicationError::Unknown)));
                drop(lease);assert!(matches!(roots.acquire_work_write(item),Err(ProfileError::Collision)));
            }
            #[test]
            fn work_write_lease_holds_selected_destinations_and_fences_unknown() {
                use sha2::{Digest, Sha256};
                let fixture = Fixture::new();
                let profile = Arc::new(fixture.create("work-write-lease").unwrap());
                let roots = OrdinarySourceRoots::prepare(profile).unwrap();
                let item = "0d6bb25e-dcf0-4cf9-871a-45b8ffce768b";
                let hash = format!("{:x}", Sha256::digest(item.as_bytes()));
                let work = roots.data_dir().join("work");
                let item_dir = work.join("documents").join(hash);
                assert!(matches!(roots.acquire_work_write(item), Err(ProfileError::MissingEntry)));
                fs::create_dir_all(item_dir.join("snapshots")).unwrap();
                assert!(matches!(roots.acquire_work_write("../wrong"), Err(ProfileError::InvalidRequest)));
                assert!(matches!(roots.acquire_work_write(&item.to_uppercase()), Err(ProfileError::InvalidRequest)));
                let lease = roots.acquire_work_write(item).unwrap();
                assert!(lease.revalidate().is_ok());
                assert!(matches!(roots.acquire_work_write(item), Err(ProfileError::Collision)));
                assert!(fs::rename(item_dir.join("snapshots"), item_dir.join("moved")).is_err());
                assert!(fs::rename(&work, roots.data_dir().join("other-work")).is_err());
                drop(lease); // No dispatch: safe to release and reacquire.
                let mut dispatched = roots.acquire_work_write(item).unwrap();
                dispatched.mark_dispatched().unwrap();
                drop(dispatched); // No authenticated result: retain directory handles and fence reuse.
                assert!(matches!(roots.acquire_work_write(item), Err(ProfileError::Collision)));
                assert!(fs::rename(item_dir.join("snapshots"), item_dir.join("moved")).is_err());
            }
            #[test]
            fn ordinary_appearance_fixture_roundtrip_preserves_other_keys_and_rejects_stale() {
                use super::super::ordinary_appearance_store::{OrdinaryAppearanceStore,AppearanceError};
                let fixture=Fixture::new();let profile=Arc::new(fixture.create("appearance-fixture").unwrap());let roots=OrdinarySourceRoots::prepare(profile.clone()).unwrap();
                let file=roots.data_dir().join("settings-local-storage.json");
                let original=serde_json::json!({"musebench.preferences.v1":serde_json::json!({"theme":"dark","textSize":"medium","font":"system","reducedMotion":false,"enterToSend":false,"futureKey":{"nested":[1,"kept"]}}).to_string(),"otherStorageKey":"untouched"});
                fs::write(&file,serde_json::to_vec(&original).unwrap()).unwrap();
                let mut owner=OrdinaryAppearanceStore::open(profile.clone()).unwrap();let first=owner.read().unwrap();let stale=owner.read().unwrap();let mut next=first.appearance().clone();next.theme="system".into();next.font="mono".into();next.text_size="large".into();next.reduced_motion=true;next.sidebar_collapsed=true;
                let written=owner.commit(&first,&next).unwrap();assert_eq!(written.appearance(),&next);assert!(matches!(owner.commit(&stale,&next),Err(AppearanceError::Conflict)));
                drop(owner);
                let saved = super::super::ordinary_appearance_store::SavedAppearance::read(profile.clone()).unwrap();
                let stale = super::super::ordinary_appearance_store::SavedAppearance::read(profile.clone()).unwrap();
                assert_eq!(saved.value, next);
                assert!(saved.value.enter_to_send, "old unversioned newline settings use the original Enter default");
                assert!(saved.value.show_predictions);
                next.wide_transcript = true;
                next.enter_to_send = false;
                next.show_predictions = false;
                assert_eq!(saved.save(&next).unwrap().value, next);
                assert!(matches!(stale.save(&next), Err(AppearanceError::Conflict)));
                let reopened=OrdinaryAppearanceStore::open(profile).unwrap();assert_eq!(reopened.read().unwrap().appearance(),&next);
                let checked=std::process::Command::new("node").current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
                    .args(["--input-type=module","-e",
                        "import {readPreferences} from './src/ui/preferences.mjs';import {readFileSync} from 'node:fs';import assert from 'node:assert/strict';const store=JSON.parse(readFileSync(process.argv[1],'utf8'));const prefs=readPreferences({getItem:k=>store[k]});assert.equal(prefs.enterToSend,false);assert.equal(prefs.showPredictions,false);"])
                    .arg(&file).output().unwrap();
                assert!(checked.status.success(),"{}",String::from_utf8_lossy(&checked.stderr));
                let envelope:serde_json::Value=serde_json::from_slice(&fs::read(file).unwrap()).unwrap();assert_eq!(envelope["otherStorageKey"],"untouched");let stored:serde_json::Value=serde_json::from_str(envelope["musebench.preferences.v1"].as_str().unwrap()).unwrap();assert_eq!(stored["sidebarCollapsed"],true);assert_eq!(stored["enterToSend"],false);assert_eq!(stored["futureKey"]["nested"],serde_json::json!([1,"kept"]));
            }
            #[test]
            fn existing_source_directory_never_becomes_a_grant_or_retry() {
                let fixture = Fixture::new();
                let profile = Arc::new(fixture.create("source-collision").unwrap());
                fs::create_dir(profile.data_dir().join("source-data")).unwrap();
                assert!(matches!(OrdinarySourceRoots::prepare(profile.clone()), Err(ProfileError::Collision)));
                assert!(matches!(OrdinarySourceRoots::prepare(profile.clone()), Err(ProfileError::Collision)));
                assert!(profile.revalidate().is_ok());
            }
            #[test]
            fn existing_profile_reopens_same_persisted_roots_only_after_lock_release() {
                let fixture=Fixture::new();
                let profile=Arc::new(fixture.create("reopen-owned").unwrap());
                let roots=OrdinarySourceRoots::prepare(profile.clone()).unwrap();
                let original:Vec<_>=roots.handles.directories.iter().map(|d|d.facts.identity).collect();
                fs::write(roots.data_dir().join("draft-evidence.txt"),b"persisted").unwrap();
                assert!(matches!(reopen_inner(&fixture.root.join("reopen-owned"),PolicySource::Test(fixture.local.clone(),fixture.roaming.clone())),Err(ProfileError::Collision)));
                drop(roots);drop(profile);
                let reopened=Arc::new(reopen_inner(&fixture.root.join("reopen-owned"),PolicySource::Test(fixture.local.clone(),fixture.roaming.clone())).unwrap());
                let again=OrdinarySourceRoots::prepare(reopened).unwrap();
                assert_eq!(again.handles.directories.iter().map(|d|d.facts.identity).collect::<Vec<_>>(),original);
                assert_eq!(fs::read(again.data_dir().join("draft-evidence.txt")).unwrap(),b"persisted");
                assert!(again.revalidate().is_ok());
            }
            #[test]
            fn migration_destination_excludes_source_and_reopens_empty() {
                let fixture = Fixture::new();
                let source = fixture.root.join("selected-snapshot-fixture");
                fs::create_dir(&source).unwrap();
                let held = pin_existing(&source).unwrap();
                let policy = || PolicySource::Test(fixture.local.clone(), fixture.roaming.clone());
                let inside = source.join("unwanted-native-profile");
                assert!(matches!(create_with_exclusion(&inside, policy(), Control::default(), Some(&held)), Err(ProfileError::InvalidRequest)));
                assert!(!inside.exists());
                let outside = fixture.root.join("new-migration-target");
                let profile = create_with_exclusion(&outside, policy(), Control::default(), Some(&held)).unwrap();
                drop(OrdinarySourceRoots::prepare(Arc::new(profile)).unwrap());
                let reopened = reopen_inner(&outside, policy()).unwrap();
                let roots = OrdinarySourceRoots::prepare(Arc::new(reopened)).unwrap();
                roots.revalidate().unwrap();
                for name in SOURCE_ROOT_NAMES {
                    assert_eq!(fs::read_dir(outside.join(name)).unwrap().count(), 0);
                }
            }
            #[test]
            fn existing_fixture_ancestor_never_becomes_an_ordinary_profile() {
                let fixture=Fixture::new();
                let profile=fixture.create("fixture-denied").unwrap();drop(profile);
                fs::write(fixture.root.join(".musebench-rust-pilot-fixture.json"),b"{} ").unwrap();
                assert!(matches!(reopen_inner(&fixture.root.join("fixture-denied"),PolicySource::Test(fixture.local.clone(),fixture.roaming.clone())),Err(ProfileError::ProtectedProfile)));
            }
            #[test]
            fn partial_existing_source_roots_are_never_adopted() {
                let fixture=Fixture::new();let profile=fixture.create("partial-denied").unwrap();
                fs::create_dir(profile.data_dir().join("source-data")).unwrap();drop(profile);
                assert!(matches!(reopen_inner(&fixture.root.join("partial-denied"),PolicySource::Test(fixture.local.clone(),fixture.roaming.clone())),Err(ProfileError::IdentityChanged)));
            }
            fn multi(value: &str) -> Vec<u16> {
                value.encode_utf16().chain([0, 0]).collect()
            }
            fn open_dir(path: &Path) -> File {
                OpenOptions::new()
                    .read(true)
                    .custom_flags(0x02000000 | 0x00200000)
                    .share_mode(3)
                    .open(path)
                    .unwrap()
            }
            fn identity(file: &File) -> Identity {
                #[link(name = "kernel32")]
                unsafe extern "system" {
                    fn GetFileInformationByHandle(h: *mut c_void, out: *mut u32) -> i32;
                }
                let mut info = [0u32; 13];
                assert_ne!(
                    unsafe { GetFileInformationByHandle(file.as_raw_handle(), info.as_mut_ptr()) },
                    0
                );
                Identity {
                    volume: info[7].into(),
                    file: ((info[11] as u64) << 32) | u64::from(info[12]),
                }
            }
            fn junction(link: &Path, target: &Path) {
                fs::create_dir(link).unwrap();
                let mut target = target
                    .canonicalize()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned();
                if let Some(stripped) = target.strip_prefix(r"\\?\") {
                    target = stripped.into();
                }
                let substitute: Vec<u16> = format!(r"\??\{target}").encode_utf16().collect();
                let print: Vec<u16> = target.encode_utf16().collect();
                let sub_len = u16::try_from(substitute.len() * 2).unwrap();
                let print_len = u16::try_from(print.len() * 2).unwrap();
                let mut buffer = Vec::new();
                buffer.extend(0xa0000003u32.to_le_bytes());
                buffer.extend(
                    u16::try_from(8 + (substitute.len() + print.len() + 2) * 2)
                        .unwrap()
                        .to_le_bytes(),
                );
                buffer.extend(0u16.to_le_bytes());
                buffer.extend(0u16.to_le_bytes());
                buffer.extend(sub_len.to_le_bytes());
                buffer.extend((sub_len + 2).to_le_bytes());
                buffer.extend(print_len.to_le_bytes());
                for unit in substitute.into_iter().chain([0]).chain(print).chain([0]) {
                    buffer.extend(unit.to_le_bytes());
                }
                let handle = OpenOptions::new()
                    .read(true)
                    .write(true)
                    .custom_flags(0x02000000 | 0x00200000)
                    .share_mode(7)
                    .open(link)
                    .unwrap();
                #[link(name = "kernel32")]
                unsafe extern "system" {
                    fn DeviceIoControl(
                        h: *mut c_void,
                        code: u32,
                        input: *const u8,
                        len: u32,
                        out: *mut c_void,
                        out_len: u32,
                        returned: *mut u32,
                        overlapped: *mut c_void,
                    ) -> i32;
                }
                let mut returned = 0;
                assert_ne!(
                    unsafe {
                        DeviceIoControl(
                            handle.as_raw_handle(),
                            0x000900a4,
                            buffer.as_ptr(),
                            buffer.len().try_into().unwrap(),
                            std::ptr::null_mut(),
                            0,
                            &mut returned,
                            std::ptr::null_mut(),
                        )
                    },
                    0,
                    "real fixture junction required; do not convert unavailable coverage to PASS"
                );
            }
            #[test]
            fn valid_bare_mapping_and_native_abi_have_exact_contract() {
                assert_eq!(
                    mapping_target(&multi(r"\Device\HarddiskVolume3")).unwrap(),
                    r"\Device\HarddiskVolume3"
                );
                assert_eq!(
                    mapping_target(&multi(r"\Device\HarddiskVolume18446744073709551615")).unwrap(),
                    r"\Device\HarddiskVolume18446744073709551615"
                );
                assert!(
                    mapping_unchanged(r"\Device\HarddiskVolume3", r"\Device\HarddiskVolume3")
                        .is_ok()
                );
                // OBJECT_ATTRIBUTES/UNICODE_STRING/IO_STATUS_BLOCK ABI on current x64 target.
                assert_eq!(
                    std::mem::size_of::<usize>(),
                    8,
                    "review other native ABI separately"
                );
                assert_eq!(native_abi_layout(), (48, 16, 16, 8, 24));
            }
            #[test]
            fn directory_backed_and_ambiguous_mappings_reject_before_target_open() {
                let fixture = Fixture::new();
                for value in [
                    r"\??\C:\Users\test\AppData\Local\MuseBench",
                    r"\Device\HarddiskVolume3\Users\test\AppData\Local\MuseBench",
                    r"\Device\HarddiskVolume3\safe-other",
                    r"\??\X:",
                    r"\Device\HarddiskVolume18446744073709551616",
                    r"\Device\HarddiskVolume",
                    r"\Device\HarddiskVolume3\",
                    r"\Device\HarddiskVolumeShadowCopy3",
                ] {
                    let opens = Rc::new(Cell::new(0));
                    let result = fixture.controlled(
                        "rejected",
                        TestControl {
                            mapping: Some(multi(value)),
                            target_opens: Some(opens.clone()),
                            ..Default::default()
                        },
                    );
                    assert!(
                        matches!(result, Err(ProfileError::UnsupportedDriveMapping)),
                        "fixed unsupported-map classification"
                    );
                    assert_eq!(opens.get(), 0, "must not open X:\\ to classify mapping");
                    assert!(!fixture.root.join("rejected").exists());
                }
                for mut units in [
                    Vec::new(),
                    r"\Device\HarddiskVolume3".encode_utf16().collect(),
                    multi(r"\Device\HarddiskVolume3"),
                ] {
                    if units.last() == Some(&0) {
                        units.extend(multi(r"\Device\HarddiskVolume4"));
                    }
                    assert!(matches!(
                        mapping_target(&units),
                        Err(ProfileError::UnsupportedDriveMapping
                            | ProfileError::AmbiguousDriveMapping)
                    ));
                }
                assert_eq!(
                    mapping_unchanged(r"\Device\HarddiskVolume3", r"\Device\HarddiskVolume4"),
                    Err(ProfileError::MappingChanged)
                );
            }
            #[test]
            fn actual_descendant_handle_is_not_a_volume_root() {
                let fixture = Fixture::new();
                let descendant = fixture.local.join("installed-looking");
                fs::create_dir(&descendant).unwrap();
                let file = open_dir(&descendant);
                let actual = observe_root(&file).unwrap();
                assert_eq!(actual.identity, identity(&file));
                assert_ne!(actual.identity, identity(&open_dir(&fixture.local)));
                let device_root = actual
                    .nt_path
                    .split('\\')
                    .take(3)
                    .collect::<Vec<_>>()
                    .join("\\")
                    + "\\";
                assert_eq!(
                    root_predicate(&actual, &device_root),
                    Err(ProfileError::RootIdentityUnavailable)
                );
                let prefix = fixture
                    .root
                    .components()
                    .next()
                    .unwrap()
                    .as_os_str()
                    .to_string_lossy()
                    .into_owned();
                let root = open_dir(&PathBuf::from(format!("{prefix}\\")));
                let root_facts = observe_root(&root).unwrap();
                assert!(
                    root_predicate(&root_facts, &root_facts.nt_path).is_ok(),
                    "real NTFS volume-root positive"
                );
                let mut wrong = root_facts.clone();
                wrong.guid_path.push_str("descendant\\");
                assert!(root_predicate(&wrong, &root_facts.nt_path).is_err());
                assert!(root_predicate(&root_facts, r"\Device\HarddiskVolume999999\\").is_err());
            }
            #[test]
            fn create_new_profile_has_retained_identity_and_private_marker() {
                let fixture = Fixture::new();
                let owner = fixture
                    .create("new")
                    .expect("new ordinary OS owner required");
                assert_eq!(owner.test_identity(), identity(&open_dir(owner.data_dir())));
                assert!(owner.revalidate().is_ok());
                let bytes = owner.test_marker_bytes();
                let text = std::str::from_utf8(&bytes).unwrap();
                assert!(bytes.len() <= 4096);
                for fixed in [
                    "schemaVersion",
                    "MuseBench native ordinary profile",
                    "ordinary-code-cli-owned",
                    "profileId",
                    "directoryIdentity",
                ] {
                    assert!(text.contains(fixed));
                }
                let (generation, capability) = owner.test_session();
                assert_eq!(generation.len(), 32);
                assert_eq!(capability.len(), 64);
                assert!(generation
                    .bytes()
                    .chain(capability.bytes())
                    .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f')));
                assert!(!text.contains(&generation));
                assert!(!text.contains(&capability));
                assert!(!text.contains("dataDir"));
                assert!(!text.contains("capability"));
                assert!(!format!("{owner:?}").contains(&capability));
                assert!(!format!("{owner:?}").contains(&generation));
                assert!(!format!("{owner:?}").contains("new"));
                fs::write(owner.data_dir().join("ordinary-data.txt"), b"owned-data").unwrap();
                assert_eq!(
                    fs::read(owner.data_dir().join("ordinary-data.txt")).unwrap(),
                    b"owned-data"
                );
                assert_eq!(fs::metadata(owner.test_lock_path()).unwrap().len(), 0);
            }
            #[test]
            fn existing_leaf_is_never_adopted_or_modified() {
                let fixture = Fixture::new();
                for name in ["empty", "nonempty", "fixture"] {
                    fs::create_dir(fixture.root.join(name)).unwrap();
                }
                fs::write(fixture.root.join("nonempty/sentinel"), b"keep").unwrap();
                fs::write(
                    fixture
                        .root
                        .join("fixture/.musebench-rust-pilot-fixture.json"),
                    b"fixture-data",
                )
                .unwrap();
                fs::write(fixture.root.join("file"), b"keep-file").unwrap();
                for name in ["empty", "nonempty", "fixture", "file"] {
                    assert!(matches!(fixture.create(name), Err(ProfileError::Collision)));
                }
                assert_eq!(
                    fs::read(fixture.root.join("nonempty/sentinel")).unwrap(),
                    b"keep"
                );
                assert_eq!(fs::read(fixture.root.join("file")).unwrap(), b"keep-file");
                assert!(!fixture
                    .root
                    .join("empty/.musebench-native-profile.json")
                    .exists());
            }
            #[test]
            fn concurrent_creation_has_exactly_one_owner() {
                let fixture = Fixture::new();
                let barrier = Arc::new(Barrier::new(2));
                let mut threads = Vec::new();
                for _ in 0..2 {
                    let (root, local, roaming, barrier) = (
                        fixture.root.clone(),
                        fixture.local.clone(),
                        fixture.roaming.clone(),
                        barrier.clone(),
                    );
                    threads.push(std::thread::spawn(move || {
                        barrier.wait();
                        create_for_test(
                            &root.join("race"),
                            &local,
                            &roaming,
                            TestControl::default(),
                        )
                    }));
                }
                let results: Vec<_> = threads.into_iter().map(|h| h.join().unwrap()).collect();
                assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
                assert_eq!(
                    results
                        .iter()
                        .filter(|r| matches!(r, Err(ProfileError::Collision)))
                        .count(),
                    1
                );
            }
            #[test]
            fn protected_base_id_rejects_before_opening_children() {
                let fixture = Fixture::new();
                for base in [&fixture.local, &fixture.roaming] {
                    let existing = base.join("installed-looking");
                    fs::create_dir(&existing).unwrap();
                    fs::write(existing.join("sentinel"), b"untouched").unwrap();
                    assert!(matches!(
                        create_for_test(
                            base,
                            &fixture.local,
                            &fixture.roaming,
                            TestControl::default()
                        ),
                        Err(ProfileError::ProtectedProfile | ProfileError::Collision)
                    ));
                    let opens = Rc::new(std::cell::RefCell::new(Vec::new()));
                    assert!(matches!(
                        create_for_test(
                            &existing.join("new"),
                            &fixture.local,
                            &fixture.roaming,
                            TestControl {
                                directory_opens: Some(opens.clone()),
                                ..Default::default()
                            }
                        ),
                        Err(ProfileError::ProtectedProfile)
                    ));
                    assert!(
                        !opens.borrow().iter().any(|path| path
                            .file_name()
                            .is_some_and(|name| name == "installed-looking")),
                        "must reject at protected base before any child open attempt"
                    );
                    assert_eq!(fs::read(existing.join("sentinel")).unwrap(), b"untouched");
                    assert!(!existing.join("new").exists());
                    let uppercase =
                        PathBuf::from(existing.join("new").to_string_lossy().to_uppercase());
                    assert!(matches!(
                        create_for_test(
                            &uppercase,
                            &fixture.local,
                            &fixture.roaming,
                            TestControl::default()
                        ),
                        Err(ProfileError::ProtectedProfile)
                    ));
                }
            }
            #[test]
            fn actual_junction_ancestor_and_existing_junction_leaf_reject() {
                let fixture = Fixture::new();
                let target = fixture.root.join("alternate");
                fs::create_dir(&target).unwrap();
                fs::write(target.join("sentinel"), b"alternate-untouched").unwrap();
                let link = fixture.root.join("junction");
                junction(&link, &target);
                assert!(fixture.create("junction").is_err());
                assert!(create_for_test(
                    &link.join("new"),
                    &fixture.local,
                    &fixture.roaming,
                    TestControl::default()
                )
                .is_err());
                assert_eq!(
                    fs::read(target.join("sentinel")).unwrap(),
                    b"alternate-untouched"
                );
                assert!(!target.join("new").exists());
                assert!(!target.join(".musebench-native-profile.json").exists());
            }
            #[test]
            fn retained_parent_cannot_be_renamed_deleted_or_redirected() {
                let fixture = Fixture::new();
                let parent = fixture.root.join("parent");
                fs::create_dir(&parent).unwrap();
                let alternate = fixture.root.join("alternate");
                fs::create_dir(&alternate).unwrap();
                let (captured_parent, captured_alternate) = (parent.clone(), alternate.clone());
                let control = TestControl {
                    before_leaf: Some(Box::new(move || {
                        assert!(
                            fs::rename(&captured_parent, captured_alternate.join("moved")).is_err()
                        );
                        assert!(fs::remove_dir(&captured_parent).is_err());
                        assert!(OpenOptions::new()
                            .write(true)
                            .custom_flags(0x02000000 | 0x00200000)
                            .open(&captured_parent)
                            .is_err());
                    })),
                    ..Default::default()
                };
                let owner = create_for_test(
                    &parent.join("new"),
                    &fixture.local,
                    &fixture.roaming,
                    control,
                )
                .expect("lease must survive attempted parent mutation");
                assert!(owner.revalidate().is_ok());
                assert!(!alternate.join("new").exists());
            }
            #[test]
            fn marker_and_lock_write_rename_delete_are_denied() {
                let fixture = Fixture::new();
                let owner = fixture.create("guarded").unwrap();
                for path in [owner.test_marker_path(), owner.test_lock_path()] {
                    assert!(OpenOptions::new().write(true).open(&path).is_err());
                    assert!(fs::remove_file(&path).is_err());
                    assert!(fs::rename(&path, path.with_extension("replaced")).is_err());
                }
                assert!(fs::rename(owner.data_dir(), fixture.root.join("moved")).is_err());
                assert!(owner.revalidate().is_ok());
            }
            #[test]
            fn held_marker_mutation_and_extra_hardlink_are_rejected() {
                let fixture = Fixture::new();
                let mut owner = fixture.create("tamper").unwrap();
                let alias = fixture.root.join("marker-hardlink");
                match fs::hard_link(owner.test_marker_path(), &alias) {
                    Ok(()) => assert_eq!(owner.revalidate(), Err(ProfileError::IdentityChanged)),
                    Err(_) => {
                        assert!(owner.revalidate().is_ok());
                        eprintln!("marker hardlink attempt denied by real held-file sharing; hardlink-count mutation not exercised on this filesystem");
                    }
                }
                let mut other = fixture.create("bytes").unwrap();
                other.test_rewrite_marker(b"different bytes");
                assert_eq!(other.revalidate(), Err(ProfileError::IdentityChanged));
                // Mutation uses test-only access to the already-held writer, not a claim
                // that a blocked external writer succeeded.
                owner.test_rewrite_marker(b"different bytes");
                assert_eq!(owner.revalidate(), Err(ProfileError::IdentityChanged));
            }
            #[test]
            fn exclusive_lock_is_released_only_after_no_child_owner_drop() {
                let fixture = Fixture::new();
                let owner = fixture.create("lock").unwrap();
                let path = owner.test_lock_path();
                let competitor = OpenOptions::new()
                    .read(true)
                    .share_mode(3)
                    .open(&path)
                    .unwrap();
                assert!(competitor.try_lock().is_err());
                drop(owner);
                competitor
                    .try_lock()
                    .expect("no-child Drop releases exact OS lock");
                competitor.unlock().unwrap();
                assert!(path.exists(), "never unlink lease inode");
            }
            #[test]
            fn failed_creation_quarantines_exact_new_entries_without_retry() {
                let fixture = Fixture::new();
                let sentinel = fixture.root.join("sentinel");
                fs::write(&sentinel, b"untouched").unwrap();
                for (i, fault) in [
                    Fault::Leaf,
                    Fault::Lock,
                    Fault::MarkerWrite,
                    Fault::MarkerSync,
                    Fault::Return,
                ]
                .into_iter()
                .enumerate()
                {
                    let name = format!("failure-{i}");
                    assert!(matches!(
                        fixture.controlled(
                            &name,
                            TestControl {
                                fault: Some(fault),
                                ..Default::default()
                            }
                        ),
                        Err(ProfileError::CreationFailed)
                    ));
                    let path = fixture.root.join(&name);
                    assert!(path.is_dir());
                    assert!(matches!(
                        fixture.create(&name),
                        Err(ProfileError::Collision)
                    ));
                    assert_eq!(fs::read(&sentinel).unwrap(), b"untouched");
                }
            }
            #[test]
            fn entropy_failure_precedes_creation_and_errors_are_redacted() {
                let fixture = Fixture::new();
                let result = fixture.controlled(
                    "never-created",
                    TestControl {
                        fault: Some(Fault::Entropy),
                        ..Default::default()
                    },
                );
                assert!(matches!(result, Err(ProfileError::EntropyUnavailable)));
                assert!(!fixture.root.join("never-created").exists());
                for error in [
                    ProfileError::UnsupportedDriveMapping,
                    ProfileError::AmbiguousDriveMapping,
                    ProfileError::MappingChanged,
                    ProfileError::RootIdentityUnavailable,
                    ProfileError::CreationFailed,
                ] {
                    let text = error.to_string();
                    assert!(text.len() <= 128);
                    assert!(!text.contains('\\'));
                    assert!(!text.contains(':'));
                    assert!(!text.contains("never-created"));
                }
            }
            #[test]
            fn independent_new_owners_have_distinct_in_memory_sessions() {
                let fixture = Fixture::new();
                let a = fixture.create("a").unwrap();
                let b = fixture.create("b").unwrap();
                let sa = a.test_session();
                let sb = b.test_session();
                assert_ne!(sa.0, sb.0);
                assert_ne!(sa.1, sb.1);
                assert!(!a
                    .test_marker_bytes()
                    .windows(sa.1.len())
                    .any(|w| w == sa.1.as_bytes()));
                assert!(!b
                    .test_marker_bytes()
                    .windows(sb.1.len())
                    .any(|w| w == sb.1.as_bytes()));
            }

            #[derive(Debug, Clone, Copy, PartialEq, Eq)]
            enum ReparseAttempt {
                OpenDenied(i32),
                ControlDenied(i32),
                Succeeded,
            }
            fn same_junction_payload(target: &Path) -> Vec<u8> {
                let mut target = target
                    .canonicalize()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned();
                if let Some(stripped) = target.strip_prefix(r"\\?\") {
                    target = stripped.into();
                }
                let substitute: Vec<u16> = format!(r"\??\{target}").encode_utf16().collect();
                let print: Vec<u16> = target.encode_utf16().collect();
                let sub_len = u16::try_from(substitute.len() * 2).unwrap();
                let print_len = u16::try_from(print.len() * 2).unwrap();
                let mut payload = Vec::new();
                payload.extend(0xa0000003u32.to_le_bytes());
                payload.extend(
                    u16::try_from(8 + (substitute.len() + print.len() + 2) * 2)
                        .unwrap()
                        .to_le_bytes(),
                );
                payload.extend(0u16.to_le_bytes());
                payload.extend(0u16.to_le_bytes());
                payload.extend(sub_len.to_le_bytes());
                payload.extend((sub_len + 2).to_le_bytes());
                payload.extend(print_len.to_le_bytes());
                for unit in substitute.into_iter().chain([0]).chain(print).chain([0]) {
                    payload.extend(unit.to_le_bytes());
                }
                payload
            }
            fn apply_exact_junction_payload(
                path: &Path,
                payload: &[u8],
                access: u32,
            ) -> ReparseAttempt {
                let handle = match OpenOptions::new()
                    .access_mode(access)
                    .custom_flags(0x02000000 | 0x00200000)
                    .share_mode(3)
                    .open(path)
                {
                    Ok(handle) => handle,
                    Err(error) => {
                        return ReparseAttempt::OpenDenied(
                            error.raw_os_error().expect("actual Windows open status"),
                        )
                    }
                };
                #[link(name = "kernel32")]
                unsafe extern "system" {
                    fn DeviceIoControl(
                        handle: *mut c_void,
                        code: u32,
                        input: *const u8,
                        length: u32,
                        output: *mut c_void,
                        output_len: u32,
                        returned: *mut u32,
                        overlapped: *mut c_void,
                    ) -> i32;
                }
                let mut returned = 0;
                // SAFETY: actual held directory handle, same validated bounded
                // mount-point payload used by the successful unheld baseline.
                let ok = unsafe {
                    DeviceIoControl(
                        handle.as_raw_handle(),
                        0x000900a4,
                        payload.as_ptr(),
                        payload.len().try_into().unwrap(),
                        std::ptr::null_mut(),
                        0,
                        &mut returned,
                        std::ptr::null_mut(),
                    )
                };
                if ok != 0 {
                    ReparseAttempt::Succeeded
                } else {
                    ReparseAttempt::ControlDenied(
                        std::io::Error::last_os_error()
                            .raw_os_error()
                            .expect("actual Windows control status"),
                    )
                }
            }
            fn require_supported_denial(attempt: ReparseAttempt) {
                match attempt {
                    ReparseAttempt::OpenDenied(status) | ReparseAttempt::ControlDenied(status) => {
                        // Malformed payload, missing privilege or unsupported
                        // controls are NOT accepted as lease protection proof.
                        assert!(
                            matches!(status, 5 | 32 | 33),
                            "unexpected actual Windows denial status {status}"
                        );
                    }
                    ReparseAttempt::Succeeded => {}
                }
            }
            #[test]
            fn held_parent_attribute_only_junction_conversion_is_contained() {
                let fixture = Fixture::new();
                let alternate = fixture.root.join("attribute-alternate");
                fs::create_dir(&alternate).unwrap();
                fs::write(alternate.join("sentinel"), b"alternate-untouched").unwrap();
                let payload = same_junction_payload(&alternate);
                let baseline = fixture.root.join("full-access-baseline");
                fs::create_dir(&baseline).unwrap();
                // Full-access success first proves exact buffer validity and
                // available junction capability on this actual filesystem.
                assert_eq!(
                    apply_exact_junction_payload(&baseline, &payload, 0xc0000000),
                    ReparseAttempt::Succeeded
                );
                let attribute_baseline = fixture.root.join("attribute-baseline");
                fs::create_dir(&attribute_baseline).unwrap();
                let unheld = apply_exact_junction_payload(&attribute_baseline, &payload, 0x180);
                require_supported_denial(unheld);
                eprintln!("ordinaryProfileReparse unheldAttributeOnly={unheld:?}");
                let parent = fixture.root.join("held-empty-parent");
                fs::create_dir(&parent).unwrap();
                let outcome = Rc::new(Cell::new(None));
                let observed = outcome.clone();
                let held_parent = parent.clone();
                let hook_payload = payload.clone();
                let result = create_for_test(
                    &parent.join("new"),
                    &fixture.local,
                    &fixture.roaming,
                    TestControl {
                        before_leaf: Some(Box::new(move || {
                            // FILE_WRITE_ATTRIBUTES | FILE_READ_ATTRIBUTES: excludes
                            // generic write / FILE_WRITE_DATA used by the old test.
                            let attempt =
                                apply_exact_junction_payload(&held_parent, &hook_payload, 0x180);
                            require_supported_denial(attempt);
                            eprintln!("ordinaryProfileReparse heldAttributeOnly={attempt:?}");
                            observed.set(Some(attempt));
                        })),
                        ..Default::default()
                    },
                );
                match outcome
                    .get()
                    .expect("hook must reach actual retained empty parent")
                {
                    ReparseAttempt::Succeeded => {
                        assert!(
                            matches!(result, Err(ProfileError::IdentityChanged)),
                            "actual conversion must reject revalidation before leaf create"
                        );
                        assert!(!alternate.join("new").exists());
                    }
                    ReparseAttempt::OpenDenied(_) | ReparseAttempt::ControlDenied(_) => {
                        let owner = result
                            .expect("actual denied conversion preserves successful ownership");
                        assert!(owner.revalidate().is_ok());
                    }
                }
                assert_eq!(
                    fs::read(alternate.join("sentinel")).unwrap(),
                    b"alternate-untouched"
                );
                assert!(!alternate.join("new").exists());
                assert!(!alternate.join(".musebench-native-profile.json").exists());
                // These enum/status-only receipts distinguish an access-rights
                // API barrier (also unheld) from a held-sharing denial. Neither
                // denial is mislabeled as a successful reparse mutation.
            }

            #[test]
            fn converted_held_parent_relative_create_never_redirects_after_last_check() {
                let fixture = Fixture::new();
                let alternate = fixture.root.join("after-check-alternate");
                fs::create_dir(&alternate).unwrap();
                fs::write(alternate.join("sentinel"), b"alternate-untouched").unwrap();
                let payload = same_junction_payload(&alternate);
                let baseline = fixture.root.join("after-check-baseline");
                fs::create_dir(&baseline).unwrap();
                assert_eq!(
                    apply_exact_junction_payload(&baseline, &payload, 0xc0000000),
                    ReparseAttempt::Succeeded
                );
                let parent = fixture.root.join("after-check-held-parent");
                fs::create_dir(&parent).unwrap();
                // This is the actual source parent-chain owner, not a fabricated
                // handle or a different std sharing/access configuration.
                let held = pin_existing(&parent).expect("real retained parent chain");
                held.revalidate().unwrap();
                let before_conversion = held.last().facts.clone();
                // No source revalidation occurs between this conversion and the
                // direct primitive call: exercise the exact final-check gap.
                let conversion = apply_exact_junction_payload(&parent, &payload, 0x180);
                assert_eq!(
                    conversion,
                    ReparseAttempt::Succeeded,
                    "actual attribute-only conversion required for this concern-specific probe"
                );
                let result = open_relative(&held.last().file, "race-leaf", true, false);
                // Check even an error result: a failed create must not leave a
                // partially-created directory in the junction's target.
                assert!(
                    !alternate.join("race-leaf").exists(),
                    "held RootDirectory primitive redirected into junction target"
                );
                assert_eq!(
                    fs::read(alternate.join("sentinel")).unwrap(),
                    b"alternate-untouched"
                );
                match result {
                    Ok(file) => {
                        check_directory(&file).unwrap();
                        let created = observe_root(&file).unwrap();
                        check_parent(&before_conversion, &created)
                            .expect("successful handle must remain beneath original held parent");
                        eprintln!("ordinaryProfileAfterCheck conversion=Succeeded relativeCreate=OriginalParent");
                    }
                    Err(error) => {
                        assert!(
                            matches!(
                                error,
                                ProfileError::CreationFailed | ProfileError::IdentityChanged
                            ),
                            "unexpected direct primitive classification"
                        );
                        eprintln!("ordinaryProfileAfterCheck conversion=Succeeded relativeCreate=Rejected reason={error:?}");
                    }
                }
                assert_eq!(
                    held.revalidate(),
                    Err(ProfileError::IdentityChanged),
                    "converted owner remains unusable after direct probe"
                );
            }
        }
    }
}

#[cfg(all(test, not(windows)))]
mod unsupported_tests {
    use super::*;
    #[test]
    fn unsupported_platform_returns_without_profile_io() {
        let args = [
            "--ordinary-code".into(),
            "--new-native-data-dir".into(),
            r"C:\ordinary-unopened".into(),
        ];
        let intent = crate::ordinary_admission::OrdinaryLaunchIntent::parse(
            &args,
            crate::ordinary_admission::UnverifiedOwnerClaim {
                generation: Some("syntax-only"),
                capability: Some(
                    "0000000000000000000000000000000000000000000000000000000000000000",
                ),
            },
        )
        .unwrap();
        assert!(matches!(
            OrdinaryProfile::create(
                intent.profile_request(),
                RuntimeOwnerScope::OrdinaryCodeCliOwned
            ),
            Err(ProfileError::UnsupportedPlatform)
        ));
    }
}

#[cfg(windows)] pub use native::native_billing::{NativeBillingOwner,NativeBillingReview,NativeBillingSnapshot,NativeBillingMode,NativeBillingError};
