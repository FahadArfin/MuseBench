use super::*;
#[path="closed_chat_leases.rs"]
pub(super) mod chat_leases;
#[path="closed_chat_transactions.rs"]
pub(super) mod chat_transactions;
pub use chat_transactions::{SavedChatNavigation,SavedNavigationBinding};
mod run_notifications {include!("closed_run_notifications.rs");}
pub use run_notifications::{SavedActivityInbox, SavedRunNotifications};
use rusqlite::{Connection, OpenFlags, OptionalExtension, TransactionBehavior, params};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
mod billing_idle { include!("closed_billing_idle.rs"); }
pub(super) use billing_idle::reserve_billing_idle;
#[path = "closed_hook_presets.rs"]
mod hook_presets;
pub use hook_presets::{HookPreset, ProjectHook, SavedHookPresets, validate_project_hooks};

mod prompt_media { include!("closed_code_media_prompt.rs"); }
pub(super) mod recent_context { include!("closed_recent_context.rs"); }
pub use msp_session::{SavedOfflineRecentContext, SavedRecentContextChange, SavedRecentContextReview};
pub use msp_session::{PrimaryQueueReview, PrimaryQueueTurnReview};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColdComposerError {
    Unsupported,
    Stale,
    Unknown,
}
/// Safe reasons for an incomplete changed-file discovery request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChangedFilesPageError {
    Stale,
    Unsupported,
    ScanLimit,
    Unknown,
}
impl From<ColdComposerError> for ChangedFilesPageError {
    fn from(error: ColdComposerError) -> Self {
        match error {
            ColdComposerError::Stale => Self::Stale,
            ColdComposerError::Unsupported => Self::Unsupported,
            ColdComposerError::Unknown => Self::Unknown,
        }
    }
}
impl From<ProfileError> for ChangedFilesPageError {
    fn from(error: ProfileError) -> Self { ColdComposerError::from(error).into() }
}
impl ChangedFilesPageError {
    pub(crate) fn with_deadline(self, deadline: std::time::Instant) -> Self {
        if self == Self::Unsupported && std::time::Instant::now() >= deadline {
            Self::ScanLimit
        } else { self }
    }
}
impl From<ChangedFilesPageError> for ColdComposerError {
    fn from(error: ChangedFilesPageError) -> Self {
        match error {
            ChangedFilesPageError::Stale => Self::Stale,
            ChangedFilesPageError::Unsupported | ChangedFilesPageError::ScanLimit => Self::Unsupported,
            ChangedFilesPageError::Unknown => Self::Unknown,
        }
    }
}
use ColdComposerError::{Stale, Unknown, Unsupported};
type Result<T> = std::result::Result<T, ColdComposerError>;
impl From<rusqlite::Error> for ColdComposerError {
    fn from(_: rusqlite::Error) -> Self {
        Unsupported
    }
}
impl From<ProfileError> for ColdComposerError {
    fn from(_: ProfileError) -> Self {
        Stale
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColdDraft {
    pub text: String,
    pub mode: String,
    pub attachments: bool,
    pub supports_file_turn: bool,
    pub journal_available: bool,
    pub journal_supported: bool,
    pub prediction: Option<(String, &'static str)>,
}
#[derive(Debug, PartialEq, Eq)]
struct Basis {
    app: [u8; 32],
    task: [u8; 32],
    controls: Option<(String, String)>,
    project_root: String,
    raw: Option<String>,
    view: ColdDraft,
}
pub struct OrdinarySavedComposer {
    roots: OrdinarySourceRoots,
    project: String,
    task: String,
    file: Identity,
    stamp: DatabaseStamp,
    epoch: u64,
    workspace: OrdinaryModelWorkspace,
    basis: Basis,
    poisoned: bool,
}
const DRAFT_LIMIT: i64 = 512 * 1024;
const MEMBERS_LIMIT: i64 = 16 * 1024 * 1024;
fn valid_id(s: &str) -> bool {
    !s.is_empty() && s.encode_utf16().count() <= 200 && !s.contains([':', '\0'])
}
fn current_schema(db: &Connection) -> Result<()> {
    let version: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    let application: i64 = db.query_row("PRAGMA application_id", [], |r| r.get(0))?;
    if version != 0 || application != 0 {
        return Err(Unsupported);
    }
    // Qualify the complete schema, including triggers, table-generated indexes
    // and their DDL. Never initialize or upgrade the database from this owner.
    let mut all = BTreeSet::new();
    let mut stmt = db.prepare("SELECT type,name,tbl_name,sql FROM sqlite_schema LIMIT 256")?;
    let mut rows = stmt.query([])?;
    let mut count = 0;
    while let Some(row) = rows.next()? {
        count += 1;
        if count >= 256 {
            return Err(Unsupported);
        }
        let name: String = row.get(1)?;
        let table: String = row.get(2)?;
        match row.get::<_, Option<String>>(3)? {
            Some(sql) if crate::storage::SUPPORTED_DDL.contains(&sql.as_str()) => {
                all.insert(sql);
            }
            None if row.get::<_, String>(0)? == "index"
                && name.starts_with(&format!("sqlite_autoindex_{table}_")) => {}
            _ => return Err(Unsupported),
        }
    }
    if crate::storage::SUPPORTED_DDL
        .iter()
        .any(|sql| !all.contains(*sql))
    {
        return Err(Unsupported);
    }
    Ok(())
}
fn read_basis(db: &Connection, project: &str, task: &str) -> Result<Basis> {
    current_schema(db)?;
    let (app,record,root,options):(String,String,String,Option<String>)=db.query_row(
        "SELECT a.json,t.json,json_extract(p.json,'$.root'),
                CASE WHEN json_type(t.json,'$.runOptions')='object' THEN json_extract(t.json,'$.runOptions') END
         FROM app a JOIN tasks t ON t.id=?1 JOIN projects p ON p.id=?2
         WHERE a.id=1 AND t.id=json_extract(t.json,'$.id') AND p.id=json_extract(p.json,'$.id')
           AND p.id=json_extract(t.json,'$.projectId') AND coalesce(json_type(t.json,'$.archived'),'false')='false'
           AND length(CAST(a.json AS BLOB))<=?3 AND length(CAST(t.json AS BLOB))<=?3
           AND 1=(SELECT count(*) FROM json_each(a.json,'$.projects') s
                  WHERE json_extract(s.value,'$.id')=p.id AND json_extract(s.value,'$.root')=json_extract(p.json,'$.root'))
           AND 1=(SELECT count(*) FROM json_each(a.json,'$.tasks') s
                  WHERE json_extract(s.value,'$.id')=t.id AND json_extract(s.value,'$.projectId')=p.id
                    AND json_type(s.value,'$.archived')='false')",
        params![task,project,MEMBERS_LIMIT],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?))
    ).optional()?.ok_or(Unsupported)?;
    let raw:Option<Option<String>>=db.query_row(
        "SELECT CASE WHEN length(CAST(json AS BLOB))<=?2 THEN json END FROM code_drafts WHERE draft_key=?1",
        params![format!("{project}:{task}"),DRAFT_LIMIT],|r|r.get(0)
    ).optional()?;
    let raw = match raw {
        Some(None) => return Err(Unsupported),
        Some(row) => row,
        None => None,
    };
    let draft: Value = raw
        .as_deref()
        .map(serde_json::from_str)
        .transpose()
        .map_err(|_| Unsupported)?
        .unwrap_or(json!({"text":"","mode":"chat"}));
    let text = draft["text"]
        .as_str()
        .filter(|s| s.encode_utf16().count() <= 16000 && !s.contains('\0'))
        .ok_or(Unsupported)?
        .to_owned();
    let mode = draft
        .get("mode")
        .map_or(Some("chat"), Value::as_str)
        .filter(|s| matches!(*s, "plan" | "chat"))
        .ok_or(Unsupported)?
        .to_owned();
    let mut attachments = false;
    for key in ["files", "images", "annotations"] {
        if let Some(value) = draft.get(key) {
            attachments |= !value.as_array().ok_or(Unsupported)?.is_empty();
        }
    }
    let journal_allowed = journal::eligible(db, &app, &record, project, task)?;
    let known_draft = draft.as_object().is_some_and(|o| {
        o.keys().all(|k| {
            matches!(
                k.as_str(),
                "text" | "mode" | "files" | "images" | "annotations" | "updatedAt"
            )
        })
    });
    let journal_supported = journal_allowed && known_draft && !attachments && mode == "chat";
    let supports_file_turn = ["images", "annotations"].iter().all(|key|
        draft.get(key).is_none_or(|v| v.as_array().is_some_and(Vec::is_empty)))
        && draft_files::references(&draft).is_ok();
    let view = ColdDraft {
        journal_available: journal_supported && !musebench_core::composer_prediction::blank(&text),
        journal_supported,
        prediction: if supports_file_turn && mode == "chat" { saved_prediction(db, &app, &record, project, task)? } else { None },
        text,
        mode,
        attachments,
        supports_file_turn,
    };
    Ok(Basis {
        app: Sha256::digest(app.as_bytes()).into(),
        task: Sha256::digest(record.as_bytes()).into(),
        controls: options.as_deref().and_then(SavedRunOptions::composer_controls),
        project_root: root,
        raw,
        view,
    })
}
fn clean(roots: &OrdinarySourceRoots) -> Result<()> {
    roots.revalidate()?;
    crate::storage::verify_migration_profile_ready(roots).map_err(|_| Unsupported)?;
    let dir = roots.controller_directory();
    for name in [
        "musebench.sqlite-wal",
        "musebench.sqlite-shm",
        "musebench.sqlite-journal",
    ] {
        if !matches!(
            open_relative(dir, name, false, true),
            Err(ProfileError::MissingEntry)
        ) {
            return Err(Unsupported);
        }
    }
    Ok(())
}
fn database_file(roots: &OrdinarySourceRoots, share: u32) -> Result<File> {
    let file = nt_open_shared(
        Some(roots.controller_directory()),
        "musebench.sqlite",
        false,
        true,
        Some(share),
    )?;
    check_regular(&file, file_identity(&file)?)?;
    let mut header = [0u8; 20];
    if file.seek_read(&mut header, 0).map_err(|_| Unsupported)? != 20
        || &header[..16] != b"SQLite format 3\0"
        || header[18..20] != [2, 2]
    {
        return Err(Unsupported);
    }
    Ok(file)
}
#[derive(Clone, PartialEq, Eq)]
struct DatabaseStamp {
    counter: [u8; 4],
    modified: u64,
    bytes: u64,
}
fn database_stamp(file: &File) -> Result<DatabaseStamp> {
    let mut counter = [0u8; 4];
    if file.seek_read(&mut counter, 24).map_err(|_| Unsupported)? != 4 {
        return Err(Unsupported);
    }
    let metadata = file.metadata().map_err(|_| Unsupported)?;
    Ok(DatabaseStamp {
        counter,
        modified: metadata.last_write_time(),
        bytes: metadata.len(),
    })
}
fn read_closed(
    roots: &OrdinarySourceRoots,
    project: &str,
    task: &str,
    deadline: Instant,
) -> Result<(Identity, DatabaseStamp, u64, Basis)> {
    read_closed_db(roots,deadline,|db|read_basis(db,project,task))

}
impl OrdinarySavedComposer {
    pub fn open(
        profile: Arc<OrdinaryProfile>,
        project: &str,
        task: &str,
        deadline: Instant,
    ) -> Result<Self> {
        if !valid_id(project) || !valid_id(task) {
            return Err(Unsupported);
        }
        let roots = OrdinarySourceRoots::prepare(profile)?;
        let (file, stamp, epoch, basis) = read_closed(&roots, project, task, deadline)?;
        let workspace = roots.hold_project_workspace(&basis.project_root)?;
        Ok(Self {
            roots,
            project: project.into(),
            task: task.into(),
            file,
            stamp,
            epoch,
            workspace,
            basis,
            poisoned: false,
        })
    }
    pub fn chat_controls(&self) -> Option<&(String, String)> {
        self.basis.controls.as_ref()
    }

    // Keep the edit bound to the exact task shown in the composer. The normal
    // navigation transaction rechecks the stamp and digest again at commit.
    pub fn change_chat_control(
        &self, profile: Arc<OrdinaryProfile>, change: SavedOptionChange, deadline: Instant,
    ) -> Result<Self> {
        if self.poisoned || !matches!(change, SavedOptionChange::Reasoning(_) | SavedOptionChange::Approval(_)
            | SavedOptionChange::ProviderDefault { .. }) {
            return Err(Unsupported);
        }
        let review = OrdinarySavedNavigation::review_run_options(profile.clone(), &self.project, &self.task, deadline)?;
        if !review.matches_composer(self.basis.task) { return Err(Stale); }
        OrdinarySavedNavigation::change_run_option(profile.clone(), review, change, deadline)?;
        Self::open(profile, &self.project, &self.task, deadline).map_err(|_| Unknown)
    }

    pub fn view(&self) -> &ColdDraft {
        &self.basis.view
    }
    pub fn save_text(&mut self, text: &str, mode: &str, deadline: Instant) -> Result<()> {
        if text.encode_utf16().count() > 16000
            || text.contains('\0')
            || !matches!(mode, "chat" | "plan")
        {
            return Err(Unsupported);
        }
        self.write(deadline, |db, basis, project, task| write_saved_text(db, basis, project, task, text, mode))
    }
    /// Consume the displayed message in the same transaction as its draft update.
    pub fn submit_journal(&mut self, text: &str, deadline: Instant) -> Result<()> {
        if text.encode_utf16().take(16001).count() > 16000 || text.contains('\0')
            || musebench_core::composer_prediction::blank(text) {
            return Err(Unsupported);
        }
        self.write(deadline, |db, basis, project, task| {
            if !basis.view.journal_supported { return Err(Unsupported); }
            if basis.view.text == text { return journal::append(db, basis, project, task); }
            write_saved_text(db, basis, project, task, text, "chat")?;
            let saved = read_basis(db, project, task)?;
            journal::append(db, &saved, project, task)
        })
    }
    pub fn append_journal(&mut self, deadline: Instant) -> Result<()> {
        self.write(deadline, journal::append)
    }
    fn write(
        &mut self,
        deadline: Instant,
        edit: impl FnOnce(&Connection, &Basis, &str, &str) -> Result<()>,
    ) -> Result<()> {
        self.write_fenced(deadline, edit, || Ok(()))
    }
    fn write_fenced(
        &mut self,
        deadline: Instant,
        edit: impl FnOnce(&Connection, &Basis, &str, &str) -> Result<()>,
        check: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        if self.poisoned {
            return Err(Unknown);
        }
        self.roots.check_project_workspace(&self.workspace)?;
        let committed=commit_closed(&self.roots,self.file,&self.stamp,self.epoch,deadline,|db|{
            let before=read_basis(db,&self.project,&self.task)?;
            if before!=self.basis{return Err(Stale);}
            edit(db,&before,&self.project,&self.task)?;
            read_basis(db,&self.project,&self.task)
        },||{check()?;Ok(self.roots.check_project_workspace(&self.workspace)?)});
        if matches!(committed, Err(Unknown)){self.poisoned=true;}
        let (after,next_epoch)=committed?;
        self.poisoned=true;
        let (id, stamp, epoch, actual) =
            read_closed(&self.roots, &self.project, &self.task, deadline).map_err(|_| Unknown)?;
        if epoch != next_epoch
            || id != self.file
            || actual != after
            || self.roots.check_project_workspace(&self.workspace).is_err()
        {
            return Err(Unknown);
        }
        self.stamp = stamp;
        self.epoch = epoch;
        self.basis = actual;
        self.poisoned = false;
        Ok(())
    }
}
fn write_saved_text(db: &Connection, basis: &Basis, project: &str, task: &str, text: &str, mode: &str) -> Result<()> {
    let key = format!("{project}:{task}");
    let raw = basis.raw.as_deref().unwrap_or(r#"{"text":"","mode":"chat","files":[],"images":[],"annotations":[]}"#);
    let known: bool = db.query_row("SELECT NOT EXISTS(SELECT 1 FROM json_each(?1) WHERE key NOT IN ('text','mode','files','images','annotations','updatedAt'))", [raw], |r| r.get(0))?;
    if text.is_empty() && !basis.view.attachments && known {
        db.execute("DELETE FROM code_drafts WHERE draft_key=?", [&key])?;
    } else {
        // json_set retains the original attachments and unknown field values.
        let next: String = db.query_row("SELECT json_set(?1,'$.text',?2,'$.mode',?3,'$.updatedAt',strftime('%Y-%m-%dT%H:%M:%fZ','now'))", params![raw,text,mode], |r| r.get(0))?;
        if next.len() > DRAFT_LIMIT as usize { return Err(Unsupported); }
        db.execute("INSERT INTO code_drafts(draft_key,json) VALUES(?,?) ON CONFLICT(draft_key) DO UPDATE SET json=excluded.json", params![key,next])?;
    }
    Ok(())
}
include!("closed_code_prediction.rs");
include!("closed_code_model_prediction.rs");
include!("closed_immutable_blobs.rs");
mod draft_files { include!("closed_draft_files.rs"); }
pub use draft_files::{DraftFilePage, DraftFileRow};
#[path="project_apps.rs"] mod project_apps;
pub use project_apps::{PreparedCodeFile, ProjectApp, SavedProjectLauncher};
#[path="closed_project_actions.rs"] mod project_actions;
pub use project_actions::{SavedProjectActions, SavedActionDefinition, ProjectActionInput, ProjectActionCommands};
#[path="closed_project_documents.rs"] mod project_documents;
pub use project_documents::{ChatImageCatalog, SavedChatImage, SavedChatImages};
pub use project_documents::{DocumentCommentSource, FileCommentSpeech, FileCommentInsertion, OrdinaryProjectDocuments, ProjectDocumentPage, ProjectDocumentRow, ProjectTextEdit, ProjectTextRecovery, ProjectTextSaveReview, ProjectTextBackups, ProjectTextBackupEntry, ProjectTextBackupReview, ProjectTextLegacyLink};
pub use project_documents::{ProjectSourceHit, ProjectSourceMode, ProjectSourcePage};
mod diff_counts { include!("closed_diff_counts.rs"); }
type SourceFence=Arc<dyn Fn(Instant)->Result<()>+Send+Sync>;
mod journal {
    include!("closed_code_journal.rs");
}
mod schedules { include!("closed_code_schedules.rs"); }
pub use schedules::{OrdinarySavedSchedules, SavedScheduleRow, SavedScheduleChange, SavedScheduleHistory,SavedScheduleOccurrence,SavedScheduleRuntime,SavedScheduleStatus};

include!("closed_code_transaction.rs");
pub(crate) mod restricted_wire {include!("closed_restricted_wire.rs");}
#[path = "closed_exec_turn.rs"]
mod exec_turn;
#[cfg(test)]
pub(super) fn fixture_staged_status(roots:&OrdinarySourceRoots,location:&str,deadline:Instant)->Result<Option<bool>> {
    exec_turn::ReviewedCheckout::inspect_index(roots,location,deadline).map(|(_,staged,_,_)|staged)
}
pub use exec_turn::TemporaryChatTarget;
pub use exec_turn::checkpoints::{SavedPreviewSnapshot,OrdinaryCheckpointReview,SavedCheckpointEntry,SavedCheckpointList,SavedCheckpointPath,SavedRestoreOperation,SavedRestorePath,CheckpointApplied};
pub use exec_turn::{SavedGoalReview,SavedExecAdmission,SavedExecReview,SavedExecInput,SavedExecResult,SavedQueueSequence,QueueResumeState,RetainedQueueResume,ReviewedQueueStep,SavedTurnFile,StoredMessageSource};
pub(crate) mod msp_session { include!("closed_msp_session.rs"); }
pub(crate) use msp_session::ChildDispatchToken;
pub use msp_session::{PendingInteractiveTurn,PrimaryDraftReview,PrimaryTurnReview,PrimaryModelOptions,PrimaryFilePage,SavedExecLinkReview, ExecLinkRecovery, NativeForkReview,SavedForkCut,SavedNativeForkReceipt,PendingNativeFork,PendingForkLeave, ConfirmedRuntimeAccess, RetainedAccess, RetainedMspRecovery, RetainedChatFork, RetainedCompaction, RetainedSteering, RetainedChildInspection, RetainedChildControl, RetainedCodeInput, RetainedCodeModels, MspPendingStatus, OrdinaryMspAdmission, OrdinaryMspReview, OrdinaryMspSession, PendingChildResult, PendingCompaction, PendingInteractiveResponse, SavedChildReceipt, SteeringSource,SteeringReview,PendingSteering,SavedSteeringReceipt,SteeringQueueHead};
mod history_tools { include!("closed_code_history_tools.rs"); }
pub(super) mod import_images { include!("closed_import_images.rs"); }
mod conversation_review { include!("closed_conversation_review.rs"); }
pub use conversation_review::ConversationReview;
mod import_removal { include!("closed_import_removal.rs"); }
pub use import_removal::ImportedRemovalReview;
mod check_outputs { include!("closed_check_outputs.rs"); }
pub use check_outputs::{SavedCheckOutputs,SavedOutputEntry,SavedOutputPage};
mod reports { include!("closed_saved_reports.rs"); }
pub use reports::{OrdinarySavedReports,SavedReportContent,SavedReportFile,SavedReportPage,SavedReportRequest,SavedReportRun,SavedReportView};
pub use history_tools::{OrdinarySavedTranscript,SavedTranscriptSource,SavedControlReceipt,DatasetPairChunk,DatasetPairPage,DatasetPairPreview,DatasetSearch};
mod guidance { include!("closed_code_guidance.rs"); }
pub use guidance::{OrdinarySavedGuidance,SavedCustomize,SavedSkills, SavedGuidanceField};
pub use guidance::CliPluginInspection;
pub use guidance::ProjectInstructionReview;
pub use guidance::ProjectMcpReview;
pub use guidance::{DiscoveryCatalog, DiscoveryRow, DiscoverySignIn, DiscoveryLogin, DiscoveryGrant};
pub(in crate::ordinary_profile::native) use guidance::ProjectMcp;
pub use guidance::{ServerAction, ServerDraft, ServerReview, ServerRow};
pub use guidance::{PluginCapabilityAction, PluginCapabilityReview, PluginCapabilityRow};
pub use guidance::{PluginChange, PreparedPlugin};
pub(in crate::ordinary_profile::native) use guidance::{PluginInventory, SessionDecisions};
pub use guidance::{PreparedSkill, SkillDraftSource};
mod navigation { include!("closed_code_navigation.rs"); }
pub use navigation::ArchivedChatRemovalReview;
#[cfg(feature = "standalone-image")]
pub use navigation::UnarchivedChatRemovalReview;
pub use navigation::{SavedSidebar,SavedSidebarMove,SidebarSection};
pub use navigation::{OrdinarySavedRelations,SavedRelationAction,SavedRelationMessage,SavedRelationQueueItem,SavedTaskPlan,SavedPlanChange,SavedWorkingCopy,SavedProjectImport,SavedReviewerIntegration,SavedReviewerRequest,RetainedReviewerCreation,ReviewedReviewerStop,SavedWorktreeChoice,GitConflictPage,GitFileComparison,TaskRootChanges,SavedWorktreeSetup,SavedProjectChecks,SavedCodeRefresh,SavedControllerError,SavedErrorDismissal,SavedSourceChange,SavedRefreshResult,SavedProjectLessons,SavedLessonMessage,SavedLessonDecision,SavedWorktreeSetupResult,SavedGitArchive,SavedGitRestore,SavedGitCreation, OrdinarySavedNavigation, SavedChatChange, SavedRunOptions, SavedOptionChange, SavedGoalChange, SavedTaskGoal, SavedWorkflowChange, SavedWorkflows, SavedQueue, SavedQueueChange, SavedQueueRow, OrdinarySavedShelf, ParkedDraft, ParkedPrompt, ShelfChange};

pub(super) fn valid_history_media(field:&str,rows:&Value)->bool {
    let mut message=json!({});
    message[field]=rows.clone();
    navigation::check_fork_media(&message).is_ok()
}

mod voice { include!("closed_composer_speech.rs"); }
pub use voice::{SavedSpeechReview,SpeechRecoverySource};

mod managed_checkout { include!("closed_managed_checkout.rs"); }

mod project_check_record { include!("closed_project_check_record.rs"); }
