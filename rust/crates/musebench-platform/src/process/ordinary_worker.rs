//! Fixed ordinary source worker: original package, profile, root and Job stay owned together.
use super::{owned_job::RawJob, *};
/// A stale selection/revision is distinguished only when the saved read verified it.
#[derive(Debug)]
pub enum SavedToolActivityError { Stale, Read(ProcessError) }
fn classify_saved_activity(value: Result<Option<Option<Value>>, crate::ordinary_profile::ProfileError>) -> Result<Option<Value>, SavedToolActivityError> {
    match value { Ok(Some(Some(page))) => Ok(Some(page)), Ok(Some(None)) => Err(SavedToolActivityError::Stale),
        Ok(None) => Ok(None), Err(_) => Err(SavedToolActivityError::Read(ProcessError::Rejected)) }
}

use crate::{artifact::ValidatedOrdinaryCodeInputs, ordinary_profile::{DictationRecoveryStore, OrdinaryAppearanceStore, OrdinaryAppearance, AppearanceRead, AppearanceError, OrdinaryProfile, OrdinarySourceRoots, OrdinaryRecoveryRead, OrdinaryRecoveryCommit, OrdinaryRecoveryError}};
#[cfg(not(feature = "standalone-image"))]
use super::private_source_job::{fixed_source_command, checked_helper_path, FixedSourceEntry};
#[path="ordinary_account_read.rs"]
mod ordinary_account_read;
#[path="saved_muse_cli.rs"]
mod saved_muse_cli;
#[path="ordinary_interactive_msp.rs"]
mod ordinary_interactive_msp;
pub use saved_muse_cli::{SavedCliCheck, SavedCliDiagnostic,SavedMspReview};
#[path="ordinary_msp_read.rs"]
mod ordinary_msp_read;
#[path="ordinary_exec_readiness.rs"]
mod ordinary_exec_readiness;
pub use ordinary_exec_readiness::{ExecReadiness,RestrictedTurnOwner};
pub(in crate::process) use ordinary_exec_readiness::TurnLifetime;
#[path="ordinary_saved_turn.rs"] mod ordinary_saved_turn;
#[path="ordinary_work_send.rs"] mod ordinary_work_send;
#[path="ordinary_composer_prediction.rs"] mod ordinary_composer_prediction;
#[path="ordinary_temporary_chat.rs"] mod ordinary_temporary_chat;
pub use ordinary_temporary_chat::TemporaryChatSession;
#[path="ordinary_finance_question_run.rs"] mod ordinary_finance_question_run;
#[path="ordinary_sites_generation_run.rs"] mod ordinary_sites_generation_run;
#[path="ordinary_schedule_process.rs"] mod ordinary_schedule_process;
pub use ordinary_schedule_process::SavedScheduleProcess;
#[path = "ordinary_saved_access.rs"]
mod ordinary_saved_access;
pub use ordinary_saved_access::SavedRestrictedConnection;
pub use ordinary_saved_turn::{SavedTurnError,SavedTurnProgress};

#[cfg(not(feature = "standalone-image"))]
fn path_text(path: &Path) -> Result<&str, ProcessError> { path.to_str().ok_or(ProcessError::CleanupUnknown) }
// Fixed startup labels only. No payloads, capabilities, paths or process IDs.
#[cfg(not(feature = "standalone-image"))]
struct StartupDiagnostic { started: Instant, phase: &'static str, complete: bool }
#[cfg(not(feature = "standalone-image"))]
impl Drop for StartupDiagnostic { fn drop(&mut self) { if !self.complete { eprintln!("ordinary-startup: phase={} elapsed_ms={}",self.phase,self.started.elapsed().as_millis()); } } }


// Derived only from the native owners retained by this worker. A missing owner
// removes that single admission; it never manufactures a source capability.
#[cfg(any(test, not(feature = "standalone-image")))]
fn ordinary_features(finance:bool,sites:bool,spaces:bool)->Value {
    json!({"workMutation":true,"finance":finance,"sites":sites,"spaces":spaces,"modelCatalog":true,"execSession":true,"execPlan":true,"queuedPlan":true,"execChat":true})
}
#[cfg(test)]
mod feature_tests {
    use super::ordinary_features;
    #[test] fn mixed_owners_are_independent() {
        let v=ordinary_features(false,true,true);
        assert_eq!(v,serde_json::json!({"workMutation":true,"finance":false,"sites":true,"spaces":true,"modelCatalog":true,"execSession":true,"execPlan":true,"queuedPlan":true,"execChat":true}));
        assert_eq!(ordinary_features(true,false,true)["spaces"],true);
        assert_eq!(ordinary_features(true,true,false)["sites"],true);
    }
}

/// No public constructor accepts a process id, marker, arbitrary program or channel.
pub struct OrdinaryWorker {
    roots: Option<OrdinarySourceRoots>,
    recovery: Option<DictationRecoveryStore>,
    appearance: Option<OrdinaryAppearanceStore>,
    finance: Option<crate::ordinary_profile::OrdinaryFinanceOwner>,
    finance_delegated: bool,
    sites: Option<crate::ordinary_profile::OrdinarySitesOwner>,
    spaces: Option<crate::ordinary_profile::OrdinarySpacesOwner>,
    package: Option<Arc<ValidatedOrdinaryCodeInputs>>,
    job: Option<RawJob>,
    generation: String,
    root: (u32, u64),
    closed: bool,
    failed: bool,
}
/// Retains the original profile roots and the exact validated package inventory.
/// It carries no source grant; the original worker/channel must remain alive.
pub struct OrdinaryEditorResources { roots: OrdinarySourceRoots, package: Arc<ValidatedOrdinaryCodeInputs>, generation:String }
/// Both layouts bind preview lifetime to the validated native executable inventory.
pub enum OrdinarySitesPackage {
    Full(Arc<ValidatedOrdinaryCodeInputs>),
    Native(Arc<crate::artifact::ValidatedNativeOnlyPackage>),
}
/// The original Sites and bundle directories remain pinned while the browser is open.
pub struct OrdinarySitesPreviewResources {
    roots: OrdinarySourceRoots,
    _package: OrdinarySitesPackage,
    generation: String,
    lease: crate::ordinary_profile::OrdinarySitesPreviewLease,
}
impl OrdinarySitesPreviewResources {
    pub fn for_local(
        source: &crate::ordinary_profile::OrdinaryLocalSites,
        item: &str,
        hash: &str,
        package: OrdinarySitesPackage,
        generation: String,
    ) -> Result<Self, ProcessError> {
        let (roots, lease) = source.preview_parts(item, hash).map_err(|_| ProcessError::Rejected)?;
        Ok(Self { roots, lease, generation, _package: package })
    }
    pub fn is_live(&self) -> bool { self.lease.is_live() }
    pub fn revocation_token(&self) -> std::sync::Weak<()> { self.lease.revocation_token() }
    pub fn generation(&self) -> &str { &self.generation }
    pub fn revalidate(&self) -> Result<(), ProcessError> {
        self.lease.revalidate().map_err(|_| ProcessError::Rejected)
    }
    pub(crate) fn verify_hosting_version(&self,profile:&crate::ordinary_profile::OrdinaryProfile,item:&str,revision:&str,
        version:&str,hash:&str,files:&std::collections::BTreeMap<String,Vec<u8>>)->Result<(),ProcessError> {
        self.lease.verify_hosting_version(profile,item,revision,version,hash,files).map_err(|_|ProcessError::Rejected)
    }
    pub fn source_data_directory(&self) -> Result<PathBuf, ProcessError> {
        self.revalidate()?;
        let data = std::fs::canonicalize(self.roots.data_dir()).map_err(|_| ProcessError::Rejected)?;
        self.revalidate()?;
        Ok(data)
    }
}
/// The held package and original source roots travel together. This is a
/// prerequisite for a future owned render service, not a render capability.
pub struct WorkExportSpool {
    pub file: std::fs::File,
    destination: PathBuf,
    roots: OrdinarySourceRoots,
}
impl WorkExportSpool {
    /// Reserve the generated output only after its source has confirmed transfer.
    pub fn open_destination(&self) -> Result<(std::fs::File, PathBuf), ProcessError> {
        use std::os::windows::fs::OpenOptionsExt;
        self.roots.revalidate().map_err(|_| ProcessError::Rejected)?;
        let output = std::fs::OpenOptions::new().read(true).write(true).create_new(true)
            .custom_flags(0x00200000).share_mode(0).open(&self.destination)
            .map_err(|_| ProcessError::Rejected)?;
        self.roots.revalidate().map_err(|_| ProcessError::CleanupUnknown)?;
        Ok((output, self.destination.clone()))
    }
}

/// Profile and fixed Personal directory retained for one offline Personal view owner.
pub struct OrdinaryPersonalResources { roots: OrdinarySourceRoots, package: Arc<ValidatedOrdinaryCodeInputs>, generation:String, lease: crate::ordinary_profile::OrdinaryPersonalLease }
impl OrdinaryPersonalResources {
    pub fn read_pin_rows(&self,owner:&str)->Result<serde_json::Value,ProcessError>{
        self.revalidate()?;self.lease.read_pin_rows(owner).map_err(|_|ProcessError::Rejected)
    }
    pub fn set_chat_pin(&self,owner:&str,basis:&str,row:&serde_json::Value,id:&str,pinned:bool)->Result<(),ProcessError>{
        self.revalidate()?;self.lease.set_pin(owner,basis,row,id,pinned).map_err(|e|if e.uncertain{ProcessError::CleanupUnknown}else{ProcessError::Rejected})
    }
    pub fn generation(&self)->&str { &self.generation }
    pub fn revalidate(&self)->Result<(),ProcessError>{ self.roots.revalidate().map_err(|_|ProcessError::Rejected)?;self.lease.revalidate().map_err(|_|ProcessError::Rejected)?;let _=&self.package;Ok(()) }
    pub fn source_data_directory(&self)->Result<PathBuf,ProcessError>{self.revalidate()?;let p=std::fs::canonicalize(self.roots.data_dir()).map_err(|_|ProcessError::Rejected)?;self.revalidate()?;Ok(p)}
}
pub struct OrdinaryRenderResources { roots: OrdinarySourceRoots, package: Arc<ValidatedOrdinaryCodeInputs>, generation:String, lease: crate::ordinary_profile::OrdinaryRenderLease }
impl OrdinaryRenderResources {
    pub fn generation(&self) -> &str { &self.generation }
    pub fn revalidate(&self) -> Result<(), ProcessError> {
        self.roots.revalidate().map_err(|_| ProcessError::Rejected)?;
        self.lease.revalidate().map_err(|_| ProcessError::Rejected)?;
        if !self.package.has_retained_media_runtime() { return Err(ProcessError::Rejected); }
        Ok(())
    }
    pub fn package_directory(&self) -> Result<&Path, ProcessError> {
        self.revalidate()?;
        Ok(self.package.directory())
    }
    pub fn session_directory(&self) -> Result<PathBuf, ProcessError> {
        self.revalidate()?;
        self.lease.directory().map_err(|_| ProcessError::Rejected)
    }
}
impl OrdinaryEditorResources {
    pub fn generation(&self)->&str {&self.generation}
    pub fn revalidate(&self)->Result<(),ProcessError>{self.roots.revalidate().map_err(|_|ProcessError::Rejected)}
    pub fn source_data_directory(&self)->Result<PathBuf,ProcessError>{self.revalidate()?;let path=std::fs::canonicalize(self.roots.data_dir()).map_err(|_|ProcessError::Rejected)?;self.revalidate()?;Ok(path)}
    pub fn bundle_directory(&self)->Result<PathBuf,ProcessError>{self.revalidate()?;Ok(self.package.directory().join("dist-editor"))}
}
impl OrdinaryWorker {
    /// Only a live ordinary worker can retain this package/profile pair.
    /// Media qualification, a managed writer and child cleanup remain separate.
    pub fn render_resources(&self) -> Result<OrdinaryRenderResources, ProcessError> {
        if self.failed || self.closed { return Err(ProcessError::CleanupUnknown); }
        let roots = self.roots.as_ref().ok_or(ProcessError::CleanupUnknown)?;
        roots.revalidate().map_err(|_| ProcessError::Rejected)?;
        let package = self.package.as_ref().ok_or(ProcessError::CleanupUnknown)?;
        if !package.has_retained_media_runtime() { return Err(ProcessError::Rejected); }
        let lease = roots.create_render_lease().map_err(|_| ProcessError::Rejected)?;
        Ok(OrdinaryRenderResources { roots: roots.clone(), package: package.clone(), generation: self.generation.clone(), lease })
    }
    /// Retains the ordinary owner and fixed offline Personal storage, without a new worker.
    pub fn personal_resources(&self)->Result<OrdinaryPersonalResources,ProcessError>{
        if self.failed||self.closed{return Err(ProcessError::CleanupUnknown);}
        let roots=self.roots.as_ref().ok_or(ProcessError::CleanupUnknown)?.clone();
        let lease=crate::ordinary_profile::OrdinaryPersonalLease::open(roots.clone()).map_err(|_|ProcessError::Rejected)?;
        Ok(OrdinaryPersonalResources{roots,package:self.package.as_ref().ok_or(ProcessError::CleanupUnknown)?.clone(),generation:self.generation.clone(),lease})
    }
    /// Obtained only from the original live worker, never from a path or marker.
    pub fn sites_preview_resources(&self) -> Result<OrdinarySitesPreviewResources, ProcessError> {
        let lease = self.read_sites(|owner| owner.preview_lease())?;
        self.preview_resources_with(lease)
    }
    pub fn selected_sites_preview_resources(&self, item: &str, hash: &str) -> Result<OrdinarySitesPreviewResources, ProcessError> {
        let lease = self.read_sites(|owner| owner.selected_preview_lease(item, hash))?;
        self.preview_resources_with(lease)
    }
    fn preview_resources_with(&self, lease: crate::ordinary_profile::OrdinarySitesPreviewLease) -> Result<OrdinarySitesPreviewResources, ProcessError> {
        Ok(OrdinarySitesPreviewResources {
            roots: self.roots.as_ref().ok_or(ProcessError::CleanupUnknown)?.clone(),
            _package: OrdinarySitesPackage::Full(self.package.as_ref().ok_or(ProcessError::CleanupUnknown)?.clone()),
            generation: self.generation.clone(),
            lease,
        })
    }
    pub fn editor_resources(&self)->Result<OrdinaryEditorResources,ProcessError>{
        if self.failed||self.closed{return Err(ProcessError::CleanupUnknown);}
        let roots=self.roots.as_ref().ok_or(ProcessError::CleanupUnknown)?;roots.revalidate().map_err(|_|ProcessError::Rejected)?;
        Ok(OrdinaryEditorResources{roots:roots.clone(),package:self.package.as_ref().ok_or(ProcessError::CleanupUnknown)?.clone(),generation:self.generation.clone()})
    }
    /// Creates only fresh generated names under the original marked source root.
    /// The spool is private and delete-on-close; the output is never overwritten.
    pub fn create_work_export_files(&self, format: &str) -> Result<(std::fs::File, std::fs::File, PathBuf), ProcessError> {
        let spool = self.prepare_work_export(format)?;
        let (output, path) = spool.open_destination()?;
        Ok((output, spool.file, path))
    }
    pub fn prepare_work_export(&self, format: &str) -> Result<WorkExportSpool, ProcessError> {
        use std::os::windows::fs::OpenOptionsExt;
        if self.failed || self.closed || !matches!(format, "docx" | "pptx" | "png" | "jpeg" | "webp" | "srt" | "vtt" | "mp4" | "gif" | "pdf") { return Err(ProcessError::Rejected); }
        let roots = self.roots.as_ref().ok_or(ProcessError::CleanupUnknown)?;
        roots.revalidate().map_err(|_| ProcessError::Rejected)?;
        let directory = std::fs::canonicalize(roots.data_dir()).map_err(|_| ProcessError::Rejected)?;
        let mut entropy=[0u8;16];getrandom::fill(&mut entropy).map_err(|_|ProcessError::Rejected)?;
        let nonce: String=entropy.iter().map(|b|format!("{b:02x}")).collect();
        let spool_path=directory.join(format!(".native-work-export-{nonce}.tmp"));
        let output_path=directory.join(format!("MuseBench-export-{nonce}.{format}"));
        let spool=std::fs::OpenOptions::new().read(true).write(true).create_new(true)
            .custom_flags(0x04000000 | 0x00000100 | 0x00200000).share_mode(0).open(&spool_path).map_err(|_|ProcessError::Rejected)?;
        roots.revalidate().map_err(|_|ProcessError::Rejected)?;
        Ok(WorkExportSpool { file: spool, destination: output_path, roots: roots.clone() })
    }
    pub fn verify_work_export_owner(&self) -> Result<(), ProcessError> {
        if self.failed || self.closed { return Err(ProcessError::CleanupUnknown); }
        self.roots.as_ref().ok_or(ProcessError::CleanupUnknown)?.revalidate().map_err(|_|ProcessError::CleanupUnknown)
    }
    pub fn work_brand_snapshot(&self) -> Result<musebench_core::work::brands::BrandSnapshot, ProcessError> {
        self.work_brand_snapshot_until(std::time::Instant::now() + std::time::Duration::from_secs(30))
    }
    pub fn work_brand_snapshot_until(&self, deadline: std::time::Instant) -> Result<musebench_core::work::brands::BrandSnapshot, ProcessError> {
        if self.failed || self.closed { return Err(ProcessError::Rejected); }
        self.roots.as_ref().ok_or(ProcessError::CleanupUnknown)?.brand_snapshot_until(deadline).map_err(|error| match error {
            crate::ordinary_profile::ProfileError::IdentityChanged => ProcessError::CleanupUnknown,
            _ => ProcessError::Rejected,
        })
    }
    pub fn saved_document_page(&self,id:&str,revision:u64,hash:&str,size:u64,text_page:usize,paragraph_page:usize)
        ->Result<Option<musebench_core::work::document_preview::DocumentPage>,ProcessError> {
        if self.failed||self.closed{return Err(ProcessError::Rejected);}
        self.roots.as_ref().ok_or(ProcessError::CleanupUnknown)?
            .saved_document_page(id,revision,hash,size,text_page,paragraph_page).map_err(|_|ProcessError::Rejected)
    }
    pub fn create_timeline_media_spool(&self) -> Result<std::fs::File,ProcessError> {
        use std::os::windows::fs::OpenOptionsExt;
        if self.failed||self.closed{return Err(ProcessError::CleanupUnknown);}
        let roots=self.roots.as_ref().ok_or(ProcessError::CleanupUnknown)?;roots.revalidate().map_err(|_|ProcessError::Rejected)?;
        let mut nonce=[0u8;16];getrandom::fill(&mut nonce).map_err(|_|ProcessError::Rejected)?;
        let name:String=nonce.iter().map(|b|format!("{b:02x}")).collect();
        let file=std::fs::OpenOptions::new().read(true).write(true).create_new(true).custom_flags(0x04000000|0x00000100|0x00200000).share_mode(0).open(roots.data_dir().join(format!(".native-timeline-{name}.tmp"))).map_err(|_|ProcessError::Rejected)?;
        roots.revalidate().map_err(|_|ProcessError::Rejected)?;Ok(file)
    }
    /// Create the fixed worker against the actual disposable A2 owner and retained package.
    /// A post-spawn failure retains this entire owner through parent process exit.
    #[cfg(not(feature = "standalone-image"))]
    pub fn launch(profile: Arc<OrdinaryProfile>, package: ValidatedOrdinaryCodeInputs, generation: String) -> Result<Self, ProcessError> {
        Self::launch_shared(profile, Arc::new(package), generation)
    }
    fn bootstrap_roots(profile:Arc<OrdinaryProfile>)->Result<OrdinarySourceRoots,ProcessError>{
        let roots=OrdinarySourceRoots::prepare(profile).map_err(|_|ProcessError::Rejected)?;
        crate::storage::verify_migration_profile_ready(&roots).map_err(|_|ProcessError::MigrationRecoveryRequired)?;
        Ok(roots)
    }
    /// Persisted display data only. Live action grants are negotiated with the worker.
    pub fn initialize_new_workspace(profile:Arc<OrdinaryProfile>)->Result<(),ProcessError>{
        Self::bootstrap_roots(profile)?.initialize_new_controller().map_err(|_|ProcessError::Rejected)
    }
    /// Keep the exact verified directory handles through initial publication
    /// and readback. A new controller cannot require migration fallback.
    #[cfg(all(windows, feature = "standalone-image"))]
    pub fn initialize_and_read_sidebar(profile: Arc<OrdinaryProfile>, budget: Duration) -> Result<Option<Value>, ProcessError> {
        let roots = Self::bootstrap_roots(profile)?;
        roots.initialize_new_controller().map_err(|_| ProcessError::Rejected)?;
        crate::storage::verify_migration_profile_ready(&roots)
            .map_err(|_| ProcessError::MigrationRecoveryRequired)?;
        roots.open_sidebar_with_check_recovery(Instant::now() + budget)
    }
    /// Only ordinary startup may initialize a controller for a migrated, previously
    /// empty destination. Repeated sidebar reads remain read-only.
    pub fn open_bootstrap_sidebar(profile:Arc<OrdinaryProfile>,deadline:Instant)->Result<Option<Value>,ProcessError>{
        let roots=Self::bootstrap_roots(profile)?;
        let sidebar=roots.open_sidebar_with_check_recovery(deadline)?;
        if sidebar.is_some() || !crate::storage::initialize_missing_migration_controller(&roots)
            .map_err(|_|ProcessError::MigrationRecoveryRequired)? {
            return Ok(sidebar);
        }
        roots.read_bootstrap_sidebar(deadline).map_err(|_|ProcessError::Rejected)
    }
    pub fn read_bootstrap_sidebar(profile:Arc<OrdinaryProfile>,deadline:Instant)->Result<Option<Value>,ProcessError>{
        Self::bootstrap_roots(profile)?.read_bootstrap_sidebar(deadline).map_err(|_|ProcessError::Rejected)
    }
    pub fn read_saved_command_result(profile:Arc<OrdinaryProfile>,project:&str,task:&str,record:usize,page:usize,revision:Option<&str>,deadline:Instant)->Result<Option<Value>,ProcessError>{
        Self::bootstrap_roots(profile)?.saved_command_result(project,task,record,page,revision,deadline).map_err(|_|ProcessError::Rejected)
    }
    pub fn read_saved_run_report(profile:Arc<OrdinaryProfile>,project:&str,task:&str,deadline:Instant)->Result<Option<Value>,ProcessError>{
        Self::bootstrap_roots(profile)?.saved_run_report(project,task,deadline).map_err(|_|ProcessError::Rejected)
    }
    pub fn read_saved_tool_activity(profile:Arc<OrdinaryProfile>,project:&str,task:&str,offset:usize,revision:Option<&str>,deadline:Instant)->Result<Option<Value>,SavedToolActivityError>{
        let roots = Self::bootstrap_roots(profile).map_err(SavedToolActivityError::Read)?;
        classify_saved_activity(roots.saved_tool_activity_status(project,task,offset,revision,deadline))
    }
    pub fn read_profile_activity(
        profile: Arc<OrdinaryProfile>, deadline: Instant,
    ) -> Result<Option<Value>, ProcessError> {
        Self::bootstrap_roots(profile)?.read_profile_activity(deadline).map_err(|_| ProcessError::Rejected)
    }
    pub fn read_project_overview(
        profile: Arc<OrdinaryProfile>, project: &str, archived: bool, start: usize,
        revision: Option<&str>, deadline: Instant,
    ) -> Result<Option<Value>, ProcessError> {
        Self::bootstrap_roots(profile)?.read_project_overview(project, archived, start, revision, deadline)
            .map_err(|_| ProcessError::Rejected)
    }
    pub fn read_saved_task_text(
        profile: Arc<OrdinaryProfile>, project: &str, task: &str, updated: &str, field: &str,
        criterion_index: Option<usize>, offset: usize, expected: Option<&str>, deadline: Instant,
    ) -> Result<Option<Value>, ProcessError> {
        Self::bootstrap_roots(profile)?.read_saved_task_text(
            project, task, updated, field, criterion_index, offset, expected, deadline,
        ).map_err(|_| ProcessError::Rejected)
    }
    pub fn read_saved_task_details(
        profile: Arc<OrdinaryProfile>, project: &str, task: &str, updated: &str, section: &str,
        start: usize, revision: Option<&str>, deadline: Instant,
    ) -> Result<Option<Value>, ProcessError> {
        Self::bootstrap_roots(profile)?.read_saved_task_details(
            project, task, updated, section, start, revision, deadline,
        ).map_err(|_| ProcessError::Rejected)
    }
    pub fn read_code_destinations(
        profile: Arc<OrdinaryProfile>, query: &str, offset: usize, revision: Option<&str>, deadline: Instant,
    ) -> Result<Option<Value>, ProcessError> {
        Self::bootstrap_roots(profile)?.read_code_destinations(query, offset, revision, deadline)
            .map_err(|_| ProcessError::Rejected)
    }
    pub fn read_bootstrap_project_page(profile:Arc<OrdinaryProfile>,anchor:Option<&str>,offset:usize,revision:Option<&str>,deadline:Instant)->Result<Option<Value>,ProcessError>{
        Self::bootstrap_roots(profile)?.read_bootstrap_project_page(anchor,offset,revision,deadline).map_err(|_|ProcessError::Rejected)
    }
    pub fn read_bootstrap_task_page(profile:Arc<OrdinaryProfile>,project:&str,anchor:Option<&str>,offset:usize,revision:Option<&str>,deadline:Instant)->Result<Option<Value>,ProcessError>{
        Self::bootstrap_roots(profile)?.read_bootstrap_task_page(project,anchor,offset,revision,deadline).map_err(|_|ProcessError::Rejected)
    }
    pub fn read_bootstrap_project_tasks(profile:Arc<OrdinaryProfile>,project_id:&str,deadline:Instant)->Result<Option<Value>,ProcessError>{
        Self::bootstrap_roots(profile)?.read_bootstrap_project_tasks(project_id,deadline).map_err(|_|ProcessError::Rejected)
    }
    pub fn search_chat_page(profile:Arc<OrdinaryProfile>,query:&str,archived:bool,project:Option<&str>,
        exact:Option<&str>,start:usize,revision:Option<&str>,pinned_only:bool,deadline:Instant)->Result<Option<Value>,ProcessError>{
        Self::bootstrap_roots(profile)?.search_chat_page(query,archived,project,exact,start,revision,pinned_only,deadline)
            .map_err(|_|ProcessError::Rejected)
    }
    pub fn search_bootstrap_project_chats(profile:Arc<OrdinaryProfile>,query:&str,archived:bool,deadline:Instant)->Result<Option<Value>,ProcessError>{
        Self::bootstrap_roots(profile)?.search_bootstrap_project_chats(query,archived,deadline).map_err(|_|ProcessError::Rejected)
    }
    pub fn read_bootstrap_search_hit(profile:Arc<OrdinaryProfile>,task_id:&str,message:&str,deadline:Instant)->Result<Option<Value>,ProcessError>{
        Self::bootstrap_roots(profile)?.read_bootstrap_history_page(task_id,Some(message),true,deadline).map_err(|_|ProcessError::Rejected)
    }
    pub fn read_bootstrap_history(profile:Arc<OrdinaryProfile>,task_id:&str,before:Option<&str>,deadline:Instant)->Result<Option<Value>,ProcessError>{
        Self::bootstrap_roots(profile)?.read_bootstrap_history(task_id,before,deadline).map_err(|_|ProcessError::Rejected)
    }
    pub fn read_bootstrap_history_after(profile:Arc<OrdinaryProfile>,task:&str,after:&str,deadline:Instant)->Result<Option<Value>,ProcessError>{
        Self::bootstrap_roots(profile)?.read_bootstrap_history_after(task,after,deadline).map_err(|_|ProcessError::Rejected)
    }
    /// Read-only selection across history pages. The retained role and body
    /// revision must still match the row in the active project and task.
    pub fn search_saved_prompts(profile:Arc<OrdinaryProfile>,project:&str,task:&str,query:&str,
        index:usize,expected_source:Option<&str>,deadline:Instant)->Result<Option<Value>,ProcessError>{
        Self::bootstrap_roots(profile)?.search_saved_prompts(project,task,query,index,expected_source,deadline)
            .map_err(|_|ProcessError::Rejected)
    }
    pub fn read_complete_saved_message(profile:Arc<OrdinaryProfile>,project:&str,task:&str,id:&str,revision:&str,role:&str,deadline:Instant)->Result<Option<String>,ProcessError>{
        Self::bootstrap_roots(profile)?.read_complete_saved_message(project,task,id,revision,role,deadline).map_err(|_|ProcessError::Rejected)
    }
    pub fn read_complete_saved_reply(profile:Arc<OrdinaryProfile>,project:&str,task:&str,id:&str,revision:&str,deadline:Instant)->Result<Option<String>,ProcessError>{
        Self::bootstrap_roots(profile)?.read_complete_saved_reply(project,task,id,revision,deadline).map_err(|_|ProcessError::Rejected)
    }
    pub fn read_bootstrap_history_part(profile:Arc<OrdinaryProfile>,task:&str,message:&str,revision:&str,offset:usize,deadline:Instant)->Result<Option<Value>,ProcessError>{
        Self::bootstrap_roots(profile)?.read_bootstrap_history_part(task,message,revision,offset,deadline).map_err(|_|ProcessError::Rejected)
    }
    #[cfg(not(feature = "standalone-image"))]
    pub fn launch_shared(profile: Arc<OrdinaryProfile>, package: Arc<ValidatedOrdinaryCodeInputs>, generation: String) -> Result<Self, ProcessError> {
        if generation.is_empty() || generation.len() > 128 || !generation.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_') { return Err(ProcessError::Rejected); }
        let started = Instant::now();
        let mut diagnostic=StartupDiagnostic{started,phase:"source-roots",complete:false};
        let deadline = started.checked_add(Duration::from_secs(8)).ok_or(ProcessError::Rejected)?;
        let roots = OrdinarySourceRoots::prepare(profile.clone()).map_err(|_| ProcessError::Rejected)?;
        roots.revalidate().map_err(|_| ProcessError::Rejected)?;
        // A crashed or partially rolled-back import must be recovered before
        // any ordinary owner can open SQLite or initialize another store.
        crate::storage::verify_migration_profile_ready(&roots)
            .map_err(|_| ProcessError::MigrationRecoveryRequired)?;
        // Corrupt or unavailable recovery does not disable the Code owner.
        let recovery = roots.recovery_store().ok();
        let appearance = OrdinaryAppearanceStore::open(profile).ok();
        let finance = crate::ordinary_profile::OrdinaryFinanceOwner::open(roots.clone()).ok();
        let sites = crate::ordinary_profile::OrdinarySitesOwner::open(roots.clone()).ok();
        let spaces = crate::ordinary_profile::OrdinarySpacesOwner::open(roots.clone()).ok();
        diagnostic.phase="package-paths";
        let (mut command, helper_cli) = fixed_source_command(&package, FixedSourceEntry::OrdinaryCode)?;
        let (tx, events) = mpsc::sync_channel(1024);
        roots.revalidate().map_err(|_| ProcessError::Rejected)?;
        if Instant::now() >= deadline { return Err(ProcessError::Rejected); }
        diagnostic.phase="helper-spawn";
        let job = RawJob::spawn(&mut command, events).map_err(|_| ProcessError::Rejected)?;
        let mut owner = Self { roots: Some(roots), recovery, appearance, finance, finance_delegated:false, sites, spaces, package: Some(package), job: Some(job), generation, root: (0, 0), closed: false, failed: true };
        let roots = owner.roots.as_ref().ok_or(ProcessError::CleanupUnknown)?;
        let job = owner.job.as_mut().ok_or(ProcessError::CleanupUnknown)?;
        diagnostic.phase="helper-streams";
        job.setup_identity(tx)?;
        diagnostic.phase="root-handoff";
        job.establish_identity_with(deadline, || roots.revalidate().map_err(|_| ProcessError::CleanupUnknown))?;
        diagnostic.phase="root-snapshot";
        job.failed = false;
        owner.root = job.identity_snapshot()?;
        diagnostic.phase="bootstrap-encode";
        let mut nonce_bytes = zeroize::Zeroizing::new([0u8; 32]);
        getrandom::fill(&mut *nonce_bytes).map_err(|_| ProcessError::CleanupUnknown)?;
        let nonce = zeroize::Zeroizing::new(nonce_bytes.iter().map(|b| format!("{b:02x}")).collect::<String>());
        let mut bootstrap_value=json!({
            "kind":"ordinary.bootstrap", "version":12, "features":ordinary_features(owner.finance.as_ref().is_some_and(|v|v.revalidate().is_ok()),owner.sites.as_ref().is_some_and(|v|v.revalidate().is_ok()),owner.spaces.as_ref().is_some_and(|v|v.revalidate().is_ok())), "nonce":&*nonce, "generation":&owner.generation,
            "dataDir":path_text(roots.data_dir())?, "projectsDir":path_text(roots.projects_dir())?,
            "newProjectsDir":path_text(roots.new_projects_dir())?, "profile":path_text(roots.cli_profile())?,
            "helperPath":&helper_cli
        });
        if let Some(speech)=owner.package.as_ref().and_then(|p|p.speech_helper()) {
            bootstrap_value["speechHelperPath"]=json!(checked_helper_path(speech)?);
            bootstrap_value["nativePid"]=json!(std::process::id());
        }
        let bootstrap=zeroize::Zeroizing::new(serde_json::to_vec(&bootstrap_value).map_err(|_|ProcessError::CleanupUnknown)?);
        if bootstrap.len() > 8192 { return Err(ProcessError::CleanupUnknown); }
        let mut frame = zeroize::Zeroizing::new(Vec::with_capacity(bootstrap.len()+4));
        frame.extend_from_slice(&(bootstrap.len() as u32).to_le_bytes()); frame.extend_from_slice(&bootstrap);
        // Source initialization has a separate fixed budget from original owner start.
        let source_deadline = started.checked_add(Duration::from_secs(60)).ok_or(ProcessError::CleanupUnknown)?;
        diagnostic.phase="bootstrap-send";
        job.write_owned_frame(&frame, source_deadline)?;
        diagnostic.phase="source-ready-read";
        let mut reply = zeroize::Zeroizing::new(Vec::new());
        loop {
            if Instant::now() >= source_deadline { return Err(ProcessError::CleanupUnknown); }
            if let Some(bytes) = job.consume_ordinary_startup(source_deadline.saturating_duration_since(Instant::now()))? {
                if reply.len().saturating_add(bytes.0.len()) > 1028 { return Err(ProcessError::CleanupUnknown); }
                reply.extend_from_slice(&bytes.0);
                if reply.len() >= 4 {
                    let n = u32::from_le_bytes(reply[..4].try_into().map_err(|_| ProcessError::CleanupUnknown)?) as usize;
                    if n == 0 || n > 1024 || reply.len() > n + 4 { return Err(ProcessError::CleanupUnknown); }
                    if reply.len() == n + 4 { break; }
                }
            }
            if job.eof || job.terminal.is_some() { return Err(ProcessError::CleanupUnknown); }
        }
        diagnostic.phase="source-ready-validate";
        let value: Value = serde_json::from_slice(&reply[4..]).map_err(|_| ProcessError::CleanupUnknown)?;
        let expected = json!({"kind":"ordinary.ready", "version":1, "nonce":&*nonce, "generation":&owner.generation, "pid":owner.root.0});
        if value != expected { return Err(ProcessError::CleanupUnknown); }
        diagnostic.phase="source-ready-root-snapshot";
        if job.identity_snapshot()? != owner.root { return Err(ProcessError::CleanupUnknown); }
        diagnostic.phase="source-ready-roots";
        if roots.revalidate().is_err() { return Err(ProcessError::CleanupUnknown); }
        diagnostic.phase="source-ready-deadline";
        if Instant::now() >= source_deadline { return Err(ProcessError::CleanupUnknown); }
        owner.failed = false;
        diagnostic.complete=true;
        Ok(owner)
    }
    pub fn spaces_available(&self)->bool { !self.failed && !self.closed && self.spaces.as_ref().is_some_and(|v|v.revalidate().is_ok()) }
    fn with_history_reader(&self, read: impl FnOnce(&OrdinarySourceRoots)->Result<Option<Value>,crate::ordinary_profile::ProfileError>)
        -> Result<Option<Value>,ProcessError> {
        let job=self.job.as_ref().ok_or(ProcessError::Disconnected)?;
        if self.failed || self.closed || job.identity_snapshot()?!=self.root {return Err(ProcessError::Disconnected);}
        let result=read(self.roots.as_ref().ok_or(ProcessError::Rejected)?).map_err(|_|ProcessError::Rejected)?;
        if job.identity_snapshot()?!=self.root {return Err(ProcessError::Disconnected);}
        Ok(result)
    }
    pub fn discovery_packages(&self, deadline: Instant)
        -> Result<(Value,crate::ordinary_profile::DiscoveryPackages),ProcessError> {
        let job = self.job.as_ref().ok_or(ProcessError::Disconnected)?;
        if self.failed || self.closed || job.identity_snapshot()? != self.root {
            return Err(ProcessError::Disconnected);
        }
        let snapshot = self.roots.as_ref().ok_or(ProcessError::Rejected)?
            .discovery_packages(deadline).map_err(|_| ProcessError::Rejected)?;
        if job.identity_snapshot()? != self.root { return Err(ProcessError::Disconnected); }
        Ok(snapshot)
    }
    pub fn find_history(&self, input: &musebench_core::ordinary_code_protocol::OrdinaryCodeHistoryFindParams, deadline: Instant)
        -> Result<Option<Value>, ProcessError> {
        self.with_history_reader(|roots|roots.find_history(input, deadline))
    }
    pub fn read_imported_page(&self, id: &str, source: &crate::ordinary_profile::ImportedPageSource, deadline: Instant)
        -> Result<Option<Value>, ProcessError> {
        self.with_history_reader(|roots|roots.read_imported_page(id, source, deadline))
    }
    pub fn read_task_page(&self, input: &musebench_core::ordinary_code_protocol::OrdinaryHistoryReadParams, source: &crate::ordinary_profile::TaskPageSource, deadline: Instant)
        -> Result<Option<Value>, ProcessError> {
        self.with_history_reader(|roots|roots.read_task_page(input, source, deadline))
    }
    pub fn prepare_draft(&self, input: &musebench_core::ordinary_code_protocol::OrdinaryCodeDraftSaveParams, source: &Value, deadline: Instant)
        -> Result<Option<Value>, ProcessError> {
        self.with_history_reader(|roots|roots.prepare_draft(input, source, deadline))
    }
    pub fn read_code_snapshot(&self,scope:&Value,deadline:Instant)->Result<Option<Value>,ProcessError>{
        self.with_history_reader(|roots|roots.read_code_snapshot(scope,deadline))
    }
    pub fn selected_probe_root(&self,project:&str,task:&str,deadline:Instant)->Result<Option<String>,ProcessError>{
        if self.failed || self.closed {return Err(ProcessError::Disconnected);}
        self.roots.as_ref().ok_or(ProcessError::Disconnected)?.selected_probe_root(project,task,deadline).map_err(|_|ProcessError::Rejected)
    }
    pub fn read_prompt_shelf(&self,input:&musebench_core::ordinary_code_protocol::OrdinaryCodePromptsReadParams,deadline:Instant)
        ->Result<Option<Value>,ProcessError>{
        self.with_history_reader(|roots|roots.read_prompt_shelf(input,deadline))
    }
    pub fn search_saved_chats(&self,input:&musebench_core::ordinary_code_protocol::OrdinaryCodeChatsSearchParams,
        source:&crate::ordinary_profile::ChatSearchSource,deadline:Instant)->Result<Option<Value>,ProcessError>{
        self.with_history_reader(|roots|roots.search_saved_chats(input,source,deadline))
    }
    pub fn read_message_body(&self, task: &str, source: &crate::ordinary_profile::MessageBodySource, deadline: Instant)
        -> Result<Option<Value>, ProcessError> {
        self.with_history_reader(|roots|roots.read_message_body(task, source, deadline))
    }
    pub fn read_selected_model_catalog<T>(
        &self, image: &crate::windows_services::VerifiedMuseExecutable, selection: &str,
        project: &str, deadline: Instant,
        exchange: impl FnOnce(&mut CatalogIo<'_>) -> Result<T, ProcessError>,
    ) -> Result<T, ProcessError> {
        if self.closed || self.failed { return Err(ProcessError::Disconnected); }
        let job = self.job.as_ref().ok_or(ProcessError::Disconnected)?;
        let roots = self.roots.as_ref().ok_or(ProcessError::Disconnected)?;
        let workspace = roots.model_workspace(project).map_err(|_| ProcessError::Rejected)?;
        let revalidate = || job.identity_snapshot().ok() == Some(self.root)
            && roots.check_model_workspace(&workspace).is_ok();
        if !revalidate() { return Err(ProcessError::Rejected); }
        image.checked_application_path(selection).map_err(|_| ProcessError::Rejected)?;
        let profile = roots.cli_environment().map_err(|_| ProcessError::Rejected)?;
        let checked = std::cell::Cell::new(Instant::now());
        let current = || {
            if checked.get().elapsed() < Duration::from_millis(75) { return true; }
            if !revalidate() { return false; }
            checked.set(Instant::now());
            true
        };
        let catalog = broker_bootstrap::muse_version_job::catalog(
            image, selection, &profile, &workspace.cwd, deadline, current, exchange,
        )?;
        if job.identity_snapshot()? != self.root { return Err(ProcessError::Disconnected); }
        if !revalidate() || !image.is_current_for(selection) { return Err(ProcessError::Rejected); }
        Ok(catalog)
    }

    pub fn check_muse_version(&self, executable:&crate::windows_services::VerifiedMuseExecutable,selection:&str,deadline:Instant)->Result<bool,ProcessError>{
        if self.failed || self.closed {return Err(ProcessError::Disconnected);}
        let job=self.job.as_ref().ok_or(ProcessError::Disconnected)?;
        let roots=self.roots.as_ref().ok_or(ProcessError::Disconnected)?;
        if job.identity_snapshot()?!=self.root {return Err(ProcessError::Disconnected);}
        executable.checked_application_path(selection).map_err(|_|ProcessError::Rejected)?;
        let dir=roots.cli_environment().map_err(|_|ProcessError::Rejected)?;
        let checked=broker_bootstrap::muse_version_job::check(executable,selection,&dir,deadline)?;
        if job.identity_snapshot()?!=self.root || roots.revalidate().is_err(){return Err(ProcessError::Disconnected);}
        Ok(checked)
    }
    pub fn spaces_cold_library(&self) -> Result<Option<(String, Value)>, ProcessError> {
        self.read_spaces(|owner|owner.cold_library())
    }
    pub fn spaces_cold_view(&self, expected:&str, page:Option<&str>, offset:usize, serial:u64, deadline:Instant) -> Result<Option<(String,Value)>,ProcessError> {
        self.read_spaces(|owner|owner.cold_view(expected,page,offset,serial,deadline))
    }
    pub fn spaces_edit_cold_note(&self, membership:&str, database:&str, state:&Value, params:&Value, deadline:Instant) -> Result<(String,Value),crate::ordinary_profile::SpacesPublicationError> {
        use crate::ordinary_profile::SpacesPublicationError::{Rejected,Unknown};
        if self.failed || self.closed {return Err(Unknown);}
        let job=self.job.as_ref().ok_or(Unknown)?;
        if job.identity_snapshot().map_err(|_|Unknown)?!=self.root {return Err(Unknown);}
        let next=self.spaces.as_ref().ok_or(Rejected)?.edit_cold_note(membership,database,state,params,deadline)?;
        if job.identity_snapshot().map_err(|_|Unknown)?!=self.root {return Err(Unknown);}
        Ok(next)
    }
    pub(crate) fn spaces_switch_local(
        &mut self, membership: &str, review: Option<(&str, &Value)>, target: &str,
        serial: u64, deadline: Instant,
    ) -> Result<Option<crate::ordinary_profile::SwitchedSpace>, crate::ordinary_profile::SpacesPublicationError> {
        use crate::ordinary_profile::SpacesPublicationError::{Rejected, Unknown};
        if self.failed || self.closed { return Err(Unknown); }
        let job = self.job.as_ref().ok_or(Unknown)?;
        if job.identity_snapshot().map_err(|_| Unknown)? != self.root { return Err(Unknown); }
        let changed = self.spaces.as_mut().ok_or(Rejected)?.switch_local(membership, review, target, serial, deadline)?;
        if job.identity_snapshot().map_err(|_| Unknown)? != self.root { return Err(Unknown); }
        Ok(changed)
    }
    fn read_spaces<T>(&self, read: impl FnOnce(&crate::ordinary_profile::OrdinarySpacesOwner)->Result<Option<T>,crate::ordinary_profile::ProfileError>) -> Result<Option<T>, ProcessError> {
        if self.failed || self.closed { return Err(ProcessError::Disconnected); }
        let job = self.job.as_ref().ok_or(ProcessError::Disconnected)?;
        if job.identity_snapshot()? != self.root { return Err(ProcessError::Disconnected); }
        let result = read(self.spaces.as_ref().ok_or(ProcessError::Rejected)?).map_err(|_| ProcessError::Rejected)?;
        if job.identity_snapshot()? != self.root { return Err(ProcessError::Disconnected); }
        Ok(result)
    }
    pub fn spaces_prepare_database(&mut self)->Result<(),ProcessError>{if !self.spaces_available(){return Err(ProcessError::Rejected);}self.spaces.as_mut().ok_or(ProcessError::Rejected)?.prepare_database().map_err(|_|ProcessError::Rejected)}
    pub fn spaces_publish(&mut self,phase:&str,temp:&str,destination:&str,bytes:u64,expected:Option<[u8;32]>,sha256:[u8;32])->Result<(),crate::ordinary_profile::SpacesPublicationError>{if self.failed||self.closed{return Err(crate::ordinary_profile::SpacesPublicationError::Unknown);}self.spaces.as_mut().ok_or(crate::ordinary_profile::SpacesPublicationError::Rejected)?.publish(phase,temp,destination,bytes,expected,sha256)}
    pub fn spaces_fence_unknown(&mut self){if let Some(spaces)=self.spaces.as_mut(){spaces.fence_unknown();}self.failed=true;}
    pub fn sites_available(&self)->bool { !self.failed && !self.closed && self.sites.as_ref().is_some_and(|v|v.revalidate().is_ok()) }
    pub fn sites_library(&self) -> Result<Option<Vec<u8>>, ProcessError> {
        self.read_sites(|owner| owner.library_bytes())
    }
    pub fn sites_cold_selection_available(&self) -> Result<bool, ProcessError> {
        self.read_sites(|owner| owner.cold_selection_available())
    }
    pub fn sites_bundle(&self, item: &str, hash: &str) -> Result<Option<Vec<u8>>, ProcessError> {
        self.read_sites(|owner| owner.bundle_bytes(item, hash))
    }
    fn read_sites<T>(&self, read: impl FnOnce(&crate::ordinary_profile::OrdinarySitesOwner) -> Result<T, crate::ordinary_profile::ProfileError>) -> Result<T, ProcessError> {
        if self.failed || self.closed {
            return Err(ProcessError::Disconnected);
        }
        let job = self.job.as_ref().ok_or(ProcessError::Disconnected)?;
        if job.identity_snapshot()? != self.root {
            return Err(ProcessError::Disconnected);
        }
        let bytes = read(self.sites.as_ref().ok_or(ProcessError::Rejected)?).map_err(|_| ProcessError::Rejected)?;
        if job.identity_snapshot()? != self.root {
            return Err(ProcessError::Disconnected);
        }
        Ok(bytes)
    }

    pub fn sites_create_site(&mut self,item:&str,hash:&str,revision:Option<[u8;32]>,bundle:&[u8],library:&[u8])->Result<(),crate::ordinary_profile::SitesPublicationError>{
        self.write_sites(|owner|owner.create_site(item,hash,revision,bundle,library))
    }

    pub fn sites_save_edit(&mut self,item:&str,old:&str,old_bytes:[u8;32],revision:[u8;32],new:&str,bundle:&[u8],library:&[u8])->Result<[u8;32],crate::ordinary_profile::SitesPublicationError>{
        self.write_sites(|owner|owner.save_edit(item,old,old_bytes,revision,new,bundle,library))
    }

    fn write_sites<T>(&mut self, write:impl FnOnce(&mut crate::ordinary_profile::OrdinarySitesOwner)->Result<T,crate::ordinary_profile::SitesPublicationError>)->Result<T,crate::ordinary_profile::SitesPublicationError>{
        use crate::ordinary_profile::SitesPublicationError::{Rejected,Unknown};
        if self.failed || self.closed || self.job.as_ref().and_then(|job|job.identity_snapshot().ok()).as_ref()!=Some(&self.root){return Err(Rejected);}
        let value=write(self.sites.as_mut().ok_or(Rejected)?)?;
        if self.job.as_ref().and_then(|job|job.identity_snapshot().ok()).as_ref()!=Some(&self.root){self.sites_fence_unknown();return Err(Unknown);}
        Ok(value)
    }

    pub fn sites_publish(&mut self,phase:&str,temp:&str,destination:&str,bytes:u64,expected:Option<[u8;32]>,sha256:[u8;32])->Result<(),crate::ordinary_profile::SitesPublicationError> {
        if self.failed||self.closed{return Err(crate::ordinary_profile::SitesPublicationError::Unknown);}
        self.sites.as_mut().ok_or(crate::ordinary_profile::SitesPublicationError::Rejected)?.publish(phase,temp,destination,bytes,expected,sha256)
    }
    pub fn sites_fence_unknown(&mut self){if let Some(sites)=self.sites.as_mut(){sites.fence_unknown();}self.failed=true;}
    pub fn finance_available(&self)->bool { !self.failed && !self.closed && self.finance.as_ref().is_some_and(|v|v.revalidate().is_ok()) }
    pub fn finance_direct(&mut self,p:&Value,file:Option<&str>,at:&str)->Result<Option<Value>,crate::ordinary_profile::FinancePublicationError>{
        use crate::ordinary_profile::FinancePublicationError::{Rejected,Unknown};
        if self.finance_delegated {return Ok(None);}
        let job=self.job.as_ref().ok_or(Rejected)?;
        if self.closed || self.failed || self.package.is_none() || job.identity_snapshot().ok()!=Some(self.root){return Err(Rejected);}
        let owner=self.finance.as_mut().ok_or(Rejected)?;
        owner.revalidate().map_err(|_|Rejected)?;
        let result=if matches!(p["operation"].as_str(),Some("preview"|"filePreview"|"commit")){owner.direct_csv(p,file,at)?}else{owner.direct(p,at.get(..10).ok_or(Rejected)?)?};
        if job.identity_snapshot().ok()!=Some(self.root) || owner.revalidate().is_err() {
            if matches!(p["operation"].as_str(),Some("commit"|"budgetSet"|"removeSource"|"clearLocal")) && result.is_some(){owner.fence_unknown();self.failed=true;return Err(Unknown);}
            return Err(Rejected);
        }
        Ok(result)
    }
    // Once a compatibility request is sent, its original service owns all
    // warm semantic checks until shutdown. Its first open must take our basis.
    pub fn finance_source_needs_basis(&self)->bool{
        !self.finance_delegated && self.finance.as_ref().is_some_and(|owner|owner.has_cold_basis())
    }
    pub fn finance_source_reviewed(&self)->bool{
        self.finance_source_needs_basis() && self.finance.as_ref().is_some_and(|owner|owner.has_source_review())
    }
    pub fn finance_import_handoff(&mut self)->Option<Value>{
        if !self.finance_source_needs_basis(){return None;}
        self.finance.as_mut()?.direct_import_handoff()
    }
    pub fn finance_source_started(&mut self){self.finance_delegated=true;}
    pub fn finance_summary(&self, params: &Value, digest: Option<[u8; 32]>, today: &str, digits: u8) -> Result<Value, crate::ordinary_profile::FinanceSummaryError> {
        use crate::ordinary_profile::FinanceSummaryError as E;
        if self.failed || self.closed { return Err(E::Unknown); }
        self.finance.as_ref().ok_or(E::StorageUnavailable)?.summary(params, digest, today, digits)
    }
    pub fn finance_transaction_page(&mut self, params: &Value, expected: Option<[u8; 32]>, order: Option<&str>) -> Result<Value, crate::ordinary_profile::FinancePublicationError> {
        use crate::ordinary_profile::FinancePublicationError::{Rejected, Unknown};
        if self.failed || self.closed {return Err(Unknown);}
        self.finance.as_mut().ok_or(Rejected)?.transaction_page(params, expected, order)
    }
    pub fn finance_budget(&mut self, params:&Value, expected:Option<[u8;32]>, digits:u8)->Result<Value,crate::ordinary_profile::FinancePublicationError> {
        use crate::ordinary_profile::FinancePublicationError::{Rejected,Unknown};
        if self.failed || self.closed {return Err(Unknown);}
        self.finance.as_mut().ok_or(Rejected)?.set_budget(params,expected,digits)
    }
    pub fn finance_fence_unknown(&mut self){if let Some(finance)=self.finance.as_mut(){finance.fence_unknown();}self.failed=true;}
    pub fn finance_remember_import(&mut self,proof:Value)->Result<(),crate::ordinary_profile::FinancePublicationError>{
        use crate::ordinary_profile::FinancePublicationError::{Rejected,Unknown};
        if self.failed||self.closed{return Err(Unknown);}
        self.finance.as_mut().ok_or(Rejected)?.remember_import(proof)
    }
    pub fn finance_forget_import(&mut self){if let Some(owner)=self.finance.as_mut(){owner.forget_import();}}
    pub fn finance_expire_import(&mut self){if let Some(owner)=self.finance.as_mut(){owner.expire_import();}}
    pub fn finance_cold_state(&mut self, expected:Option<Option<[u8;32]>>)->Result<Value,crate::ordinary_profile::FinancePublicationError>{
        use crate::ordinary_profile::FinancePublicationError::{Rejected,Unknown};
        if self.failed||self.closed{return Err(Unknown);}
        self.finance.as_mut().ok_or(Rejected)?.cold_state(expected)
    }
    pub fn finance_cold_insights(&mut self, params:&Value,expected:Option<Option<[u8;32]>>,today:&str,digits:u8)->Result<Value,crate::ordinary_profile::FinancePublicationError>{
        use crate::ordinary_profile::FinancePublicationError::{Rejected,Unknown};
        if self.failed||self.closed{return Err(Unknown);}
        self.finance.as_mut().ok_or(Rejected)?.cold_insights(params,expected,today,digits)
    }
    pub fn finance_cold_activity(&mut self, params:&Value, expected:Option<Option<[u8;32]>>, native_order:bool)->Result<Value,crate::ordinary_profile::FinancePublicationError>{
        use crate::ordinary_profile::FinancePublicationError::{Rejected,Unknown};
        if self.failed||self.closed{return Err(Unknown);}
        self.finance.as_mut().ok_or(Rejected)?.cold_activity(params,expected,native_order)
    }
    pub fn finance_take_cold_basis(&mut self, expected:Option<[u8;32]>)->Result<(),crate::ordinary_profile::FinancePublicationError>{
        use crate::ordinary_profile::FinancePublicationError::{Rejected,Unknown};
        if self.failed||self.closed{return Err(Unknown);}
        self.finance.as_mut().ok_or(Rejected)?.take_cold_basis(expected)
    }
    pub fn finance_preview_import(&mut self, text:&str, options:&Value, revision:u64, expected:Option<[u8;32]>, digits:u8)->Result<Value,crate::ordinary_profile::FinancePublicationError>{
        use crate::ordinary_profile::FinancePublicationError::{Rejected,Unknown};
        if self.failed||self.closed{return Err(Unknown);}
        self.finance.as_mut().ok_or(Rejected)?.preview_import(text,options,revision,expected,digits)
    }
    pub fn finance_commit_import(&mut self,p:&Value,expected:Option<[u8;32]>,bytes:&[u8],at:&str)->Result<Value,crate::ordinary_profile::FinancePublicationError>{
        use crate::ordinary_profile::FinancePublicationError::{Rejected,Unknown};
        if self.failed||self.closed{return Err(Unknown);}
        self.finance.as_mut().ok_or(Rejected)?.commit_import(p,expected,bytes,at)
    }
    pub fn finance_remove_local(&mut self,params:&Value,expected:Option<[u8;32]>)->Result<Value,crate::ordinary_profile::FinancePublicationError>{
        use crate::ordinary_profile::FinancePublicationError::{Rejected,Unknown};
        if self.failed||self.closed{return Err(Unknown);}
        self.finance.as_mut().ok_or(Rejected)?.remove_local(params,expected)
    }
    /// Bind a Work write to this original worker's retained profile and item.
    pub fn acquire_work_write(&self, item_id: &str) -> Result<crate::ordinary_profile::OrdinaryWorkWriteLease, ProcessError> {
        if self.failed || self.closed { return Err(ProcessError::CleanupUnknown); }
        self.roots.as_ref().ok_or(ProcessError::CleanupUnknown)?.acquire_work_write(item_id).map_err(|_| ProcessError::Rejected)
    }
    /// Check the exact original owner and selected item before each phase.
    pub fn owns_work_write(&self, lease: &crate::ordinary_profile::OrdinaryWorkWriteLease, item_id: &str) -> bool {
        !self.failed && !self.closed && self.roots.as_ref().is_some_and(|roots| lease.matches_owner(roots, item_id))
    }
    pub fn verify_work_source(&mut self, lease: &crate::ordinary_profile::OrdinaryWorkWriteLease, item_id: &str) -> Result<(), ProcessError> {
        if !self.owns_work_write(lease, item_id)
            || self.job.as_mut().ok_or(ProcessError::CleanupUnknown)?.identity_snapshot()? != self.root
        {
            return Err(ProcessError::CleanupUnknown);
        }
        Ok(())
    }
    /// Review only; the fixed source owner derives its own key from this target.
    pub fn review_recovery(&mut self, project: &str, task: Option<&str>) -> Result<Option<String>, ProcessError> {
        if self.failed || self.closed { return Err(ProcessError::CleanupUnknown); }
        self.recovery.as_mut().ok_or(ProcessError::Rejected)?.review_target(project,task).map_err(|_|ProcessError::Rejected)
    }
    /// Read one target with a native, owner-bound compare token; no path or key is accepted.
    pub fn read_recovery_transaction(&mut self,project:&str,task:Option<&str>)->Result<OrdinaryRecoveryRead,OrdinaryRecoveryError>{
        if self.failed||self.closed{return Err(OrdinaryRecoveryError::Unavailable);}
        self.recovery.as_mut().ok_or(OrdinaryRecoveryError::Unavailable)?.read_target(project,task)
    }
    /// Commit only the exact target observed by this same retained store.
    /// A post-rename unknown fences the worker and retains the original Job/profile.
    pub fn commit_recovery_transaction(&mut self,read:&OrdinaryRecoveryRead,text:Option<&str>)->Result<OrdinaryRecoveryCommit,OrdinaryRecoveryError>{
        if self.failed||self.closed{return Err(OrdinaryRecoveryError::Unavailable);}
        let result=self.recovery.as_mut().ok_or(OrdinaryRecoveryError::Unavailable)?.commit_target(read,text);
        if matches!(result,Err(OrdinaryRecoveryError::Unknown)){self.failed=true;}
        result
    }
    pub fn read_appearance(&self)->Result<AppearanceRead,AppearanceError>{
        if self.failed||self.closed{return Err(AppearanceError::Unavailable);}self.appearance.as_ref().ok_or(AppearanceError::Unavailable)?.read()
    }
    pub fn save_appearance(&mut self,read:&AppearanceRead,next:&OrdinaryAppearance)->Result<AppearanceRead,AppearanceError>{
        if self.failed||self.closed{return Err(AppearanceError::Unavailable);}let result=self.appearance.as_mut().ok_or(AppearanceError::Unavailable)?.commit(read,next);if matches!(result,Err(AppearanceError::Unknown)){self.failed=true;}result
    }
    pub fn speech_available(&self)->bool{self.package.as_ref().is_some_and(|p|p.speech_helper().is_some())&&self.recovery.is_some()}
    pub fn generation(&self) -> &str { &self.generation }
    pub fn root_pid(&self) -> u32 { self.root.0 }
    pub fn write_frame(&mut self, frame: &[u8], deadline: Instant) -> Result<(), ProcessError> {
        if self.failed || self.closed || self.roots.as_ref().ok_or(ProcessError::CleanupUnknown)?.revalidate().is_err() { self.failed=true; return Err(ProcessError::CleanupUnknown); }
        let job = self.job.as_mut().ok_or(ProcessError::CleanupUnknown)?;
        if job.identity_snapshot()? != self.root || job.write_owned_frame(frame, deadline).is_err() { self.failed=true; return Err(ProcessError::CleanupUnknown); }
        Ok(())
    }
    pub fn read_stdout(&mut self, timeout: Duration) -> Result<Option<Vec<u8>>, ProcessError> {
        if self.failed || self.closed { return Err(ProcessError::CleanupUnknown); }
        let job = self.job.as_mut().ok_or(ProcessError::CleanupUnknown)?;
        match job.consume(timeout) {
            Ok(Some(bytes)) => Ok(Some(bytes.into_inner())),
            Ok(None) if !job.eof && job.terminal.is_none() => Ok(None),
            _ => { self.failed=true; Err(ProcessError::CleanupUnknown) }
        }
    }
    /// Stop the exact owned supervisor after a source failure. This is process
    /// cleanup only: `closed` stays false and Drop retains all original fences.
    /// Closing our pipe invokes the reviewed helper ownerEof path without a
    /// potentially blocking write into a failed source's control queue.
    pub fn stop_fenced(&mut self, deadline: Instant) -> Result<CleanupReceipt, ProcessError> {
        if self.closed { return Ok(CleanupReceipt { root_exit:Some(0), helper_exit:0, active_processes:0, reason:"rootExit".into() }); }
        self.failed = true;
        let job = self.job.as_mut().ok_or(ProcessError::CleanupUnknown)?;
        drop(job.input.take());
        loop {
            if Instant::now() >= deadline { return Err(ProcessError::CleanupUnknown); }
            if !job.eof {
                // Continue draining even after a rejected outer frame, preserving
                // its sticky failure. Sensitive source bytes are wiped on drop.
                let _ = job.consume(deadline.saturating_duration_since(Instant::now()).min(Duration::from_millis(10)));
            }
            let exit = job.try_wait().map_err(|_|ProcessError::CleanupUnknown)?;
            if job.eof && exit.is_some() && job.helper_stderr.as_ref().is_none_or(|task|task.is_finished()) {
                let stderr_clean = job.helper_stderr.take().is_none_or(|task|task.join().unwrap_or(false));
                if Instant::now() >= deadline || job.root_pid != Some(self.root.0)
                    || job.identity_writer_unjoined.load(std::sync::atomic::Ordering::Acquire) { return Err(ProcessError::CleanupUnknown); }
                return job.fenced_cleanup_receipt(exit.and_then(|value|value.code()),stderr_clean).ok_or(ProcessError::CleanupUnknown);
            }
            if job.eof { thread::sleep(Duration::from_millis(10)); }
        }
    }
    /// Call after the original source shutdown has drained; no forced exit counts as success.
    pub fn finish(&mut self, deadline: Instant) -> Result<CleanupReceipt, ProcessError> {
        if self.failed || self.closed { return Err(ProcessError::CleanupUnknown); }
        let job = self.job.as_mut().ok_or(ProcessError::CleanupUnknown)?;
        loop {
            if Instant::now() >= deadline { self.failed=true; return Err(ProcessError::CleanupUnknown); }
            if job.consume(deadline.saturating_duration_since(Instant::now()).min(Duration::from_millis(25)))?.is_some() { self.failed=true; return Err(ProcessError::CleanupUnknown); }
            if let Some(exit) = job.try_wait().map_err(|_| ProcessError::CleanupUnknown)? {
                if job.eof {
                    if let Some(thread) = job.helper_stderr.take() { if !thread.join().unwrap_or(false) { self.failed=true; return Err(ProcessError::CleanupUnknown); } }
                    if job.root_exit != Some(0) || exit.code()!=Some(0) || job.terminal.as_ref().is_none_or(|(ok,count,reason)| !ok || *count != 0 || reason != "rootExit") || self.roots.as_ref().ok_or(ProcessError::CleanupUnknown)?.revalidate().is_err() { self.failed=true; return Err(ProcessError::CleanupUnknown); }
                    self.sites.take();
                    self.closed=true;
                    return Ok(CleanupReceipt { root_exit:Some(0), helper_exit:0, active_processes:0, reason:"rootExit".into() });
                }
            }
        }
    }
}
impl Drop for OrdinaryWorker {
    fn drop(&mut self) {
        if !self.closed {
            if let Some(recovery)=self.recovery.take() { std::mem::forget(recovery); }
            if let Some(appearance)=self.appearance.take() { std::mem::forget(appearance); }
            if let Some(job)=self.job.take() { std::mem::forget(job); }
            if let Some(roots)=self.roots.take() { std::mem::forget(roots); }
            if let Some(package)=self.package.take() { std::mem::forget(package); }
        }
    }
}

#[cfg(test)]
mod saved_tool_activity_result_tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn only_verified_selection_or_revision_mismatch_is_stale() {
        assert!(matches!(classify_saved_activity(Ok(Some(None))), Err(SavedToolActivityError::Stale)));
        assert!(matches!(classify_saved_activity(Err(crate::ordinary_profile::ProfileError::IdentityChanged)), Err(SavedToolActivityError::Read(_))));
        assert!(matches!(classify_saved_activity(Ok(None)), Ok(None)));
        assert!(matches!(classify_saved_activity(Ok(Some(Some(serde_json::json!({}))))), Ok(Some(_))));
    }
}
