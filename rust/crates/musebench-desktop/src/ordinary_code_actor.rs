//! Finite C0 ordinary Code owner. This lane never manufactures fixture capabilities.
#[path = "ordinary_finance_columns.rs"]
mod finance_columns;
pub use finance_columns::FinanceColumns;
#[path="ordinary_finance_mapping_fields.rs"] pub(crate) mod finance_mapping_fields;
#[path="ordinary_project_open_actor.rs"] mod project_open;
#[path="ordinary_checkpoint_actor.rs"] mod checkpoint_restore;
pub(crate) use checkpoint_restore::{CheckpointRestore,CheckpointTicket};
pub(crate) use project_open::ProjectOpen;
use musebench_bridge::{encode_frame, FrameDecoder, HostError};
use musebench_core::ordinary_code_protocol::*;
use musebench_platform::{process::{CleanupReceipt, OrdinaryWorker}, ordinary_profile::{OrdinaryRecoveryRead, OrdinaryRecoveryError, OrdinaryAppearance, AppearanceRead, AppearanceError}};
use serde_json::{json, Value};
use std::{collections::VecDeque, sync::mpsc::{self, Receiver, SyncSender, TrySendError}, thread, time::{Duration, Instant}};
use zeroize::Zeroizing;

#[path="ordinary_finance_actor.rs"]
mod ordinary_finance;
pub use ordinary_finance::FinanceTicket;
pub(crate) use ordinary_finance::FilePreview;
#[path="ordinary_project_declarations_actor.rs"] mod project_declarations;
pub use project_declarations::{DeclarationRead,DeclarationPage,DeclarationTicket};
#[path="ordinary_schedules_actor.rs"] mod schedules;
pub use schedules::{ScheduleRead,SchedulePage,ScheduleTicket};
#[path="ordinary_draft_image_actor.rs"] mod draft_image;
pub use draft_image::{DraftImageRead,DraftImageTicket};
#[path="ordinary_draft_image_upload_actor.rs"] mod draft_image_upload;
pub(crate) use draft_image_upload::{DraftImageAttachOutcome,DraftImageAttachTicket};
#[path="ordinary_draft_attachment_actor.rs"] mod draft_attachment;
pub(crate) use draft_attachment::{DraftAttachmentKind,DraftAttachmentRemoval,DraftAttachmentTicket};
#[path="ordinary_draft_file_actor.rs"] mod draft_file;
pub(crate) use draft_file::{DraftFileAction,DraftFileBinding,DraftFileOutcome,DraftFilePage,DraftFileRow,DraftFileTicket,PAGE_SIZE as DRAFT_FILE_PAGE_SIZE};
#[path="ordinary_transcript_actor.rs"] mod transcript;
pub(crate) use transcript::TranscriptTicket;
#[path="ordinary_office_import_actor.rs"] mod office_import;
pub(crate) use office_import::{OfficeImportAction,OfficeImportTicket};
#[path="ordinary_conversation_import_actor.rs"] mod conversation_import;
pub(crate) use conversation_import::{ImportAction,ImportMessage,ImportTicket};
#[path="ordinary_imported_actor.rs"] mod imported_history;
#[path="ordinary_history_actor.rs"] mod history_reader;
#[path="ordinary_model_catalog_actor.rs"] mod model_catalog;
#[path="ordinary_interactive_probe.rs"] mod interactive_probe;
#[path="ordinary_exec_actor.rs"] mod exec_runtime;
#[path="ordinary_exec_plan_actor.rs"] mod exec_plan;
use exec_runtime::Authority;
pub(crate) use exec_plan::{ComposerTurn, ReviewedQueuePlan};
pub use imported_history::{ImportedRead,ImportedPage,ImportedTicket,ImportedMessage};
#[path="ordinary_finance_example_actor.rs"] mod finance_example;
pub use finance_example::{FinanceExample,FinanceExampleTicket};
#[path="ordinary_sites_actor.rs"] mod ordinary_sites;
pub(crate) use ordinary_sites::{profile_site_list, LocalSitesActor, SitesHostingBundleTicket, valid_metadata as valid_site_metadata};
pub use ordinary_sites::{SitesTicket, SitesPreviewTicket, PreparedSitesPreview};
#[path="ordinary_spaces_actor.rs"] mod ordinary_spaces;
pub use ordinary_spaces::SpacesTicket;
pub(crate) use ordinary_spaces::native_error as native_spaces_error;
#[path="ordinary_speech_actor.rs"]
mod speech;
#[path="ordinary_work_rename_actor.rs"]
mod work_rename;
#[path="ordinary_office_export_actor.rs"]
mod ordinary_office_export;
pub use ordinary_office_export::{OfficeExportTicket, OfficeExportResult};
#[path="ordinary_render_actor.rs"] mod ordinary_render;
pub use ordinary_render::{RenderTicket, OrdinaryRenderUpdate};
#[path="ordinary_editor_actor.rs"]
mod ordinary_editor;
pub use work_rename::WorkRenameTicket;
pub use work_rename::{WorkCreateTicket,WorkCreateResult};
pub use speech::{SpeechBinding,SpeechMethod,SpeechNotice,SpeechTicket};
const TIMEOUT: Duration = Duration::from_secs(8);
const MAX_QUEUE: usize = 32;
pub enum OrdinaryEvent { Invalidation(OrdinaryCodeInvalidation), WorkReady(WorkPage), Stopped { process_cleanup_confirmed: bool } }
#[derive(Clone,serde::Deserialize)]
#[serde(rename_all="camelCase",deny_unknown_fields)]
pub struct WorkItemSummary { pub id:String, pub title:String, pub team:String, pub kind:String, pub created_at:String, pub updated_at:String, pub demo:bool, pub document_version:Option<u64>, pub document_revision:Option<u64> }
#[derive(Clone)]
pub struct WorkPage { pub revision:musebench_core::protocol::Revision, pub items:Vec<WorkItemSummary>, pub next_cursor:Option<String> }
#[derive(Clone,Debug,Default,PartialEq,Eq)]
pub struct WorkQuery { pub query:String, pub kind:Option<String> }
impl WorkQuery {
    fn valid(&self)->bool { self.query.encode_utf16().count()<=500 && !self.query.contains('\0') && self.kind.as_deref().is_none_or(|kind|matches!(kind,"design"|"image"|"slides"|"document"|"video"|"motion"|"dashboard")) }
    fn params(&self,cursor:Option<(String,musebench_core::protocol::Revision)>)->Result<Value,HostError>{
        if !self.valid(){return Err(HostError::Rejected);}let mut value=json!({"pageSize":50});
        if !self.query.is_empty(){value["query"]=json!(self.query);}if let Some(kind)=&self.kind{value["kind"]=json!(kind);}
        if let Some((cursor,revision))=cursor{value["cursor"]=json!(cursor);value["revision"]=serde_json::to_value(revision).map_err(|_|HostError::Rejected)?;}Ok(value)
    }
}
#[derive(Clone,serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TemplateItem {pub id:String,pub title:String,pub description:String,pub category:String,pub kind:String,pub builtin:bool,pub favorite:bool,pub layout:Option<String>}
#[derive(Clone,serde::Deserialize)]
#[serde(rename_all="camelCase",deny_unknown_fields)]
pub struct TemplatePage {pub revision:String,pub items:Vec<TemplateItem>,pub next_cursor:Option<String>}
pub struct TemplateTicket(Receiver<Result<Option<TemplatePage>,HostError>>);
impl TemplateTicket {pub fn poll(&self)->Option<Result<Option<TemplatePage>,HostError>>{match self.0.try_recv(){Ok(v)=>Some(v),Err(mpsc::TryRecvError::Empty)=>None,Err(_)=>Some(Err(HostError::UnknownOutcome))}}}
#[path="ordinary_work_brands_actor.rs"]
mod work_brands;
#[path="ordinary_work_document_actor.rs"]
mod work_document;
pub use musebench_core::work::brands::{BrandKit, BrandPage};
use musebench_core::work::brands::BrandBrowse;
pub struct BrandTicket(Receiver<Result<Option<BrandPage>,HostError>>);
impl BrandTicket {pub fn poll(&self)->Option<Result<Option<BrandPage>,HostError>>{match self.0.try_recv(){Ok(v)=>Some(v),Err(mpsc::TryRecvError::Empty)=>None,Err(_)=>Some(Err(HostError::UnknownOutcome))}}}
#[derive(Clone,serde::Deserialize)]
#[serde(rename_all="camelCase",deny_unknown_fields)]
pub struct SavedJob {pub id:String,pub title:String,pub format:String,pub state:String,pub revision:Option<u64>,pub created_at:Option<String>,pub updated_at:Option<String>,pub remote:bool,pub uncertain:bool,pub diagnostics:musebench_core::work_protocol::WorkJobDiagnostics,pub stage_inspection_available:bool}
#[derive(Clone,serde::Deserialize)]
#[serde(rename_all="camelCase",deny_unknown_fields)]
pub struct SavedJobPage {pub revision:String,pub items:Vec<SavedJob>,pub next_cursor:Option<String>}
pub struct SavedJobTicket(Receiver<Result<Option<SavedJobPage>,HostError>>);
impl SavedJobTicket {pub fn poll(&self)->Option<Result<Option<SavedJobPage>,HostError>>{match self.0.try_recv(){Ok(v)=>Some(v),Err(mpsc::TryRecvError::Empty)=>None,Err(_)=>Some(Err(HostError::UnknownOutcome))}}}
#[derive(Clone,serde::Deserialize)]
#[serde(rename_all="camelCase",deny_unknown_fields)]
pub struct SavedAsset {pub name:String,pub media_type:String,pub bytes:u64,pub provenance:String,#[serde(default)] pub preview_id:Option<String>}
#[derive(Clone,serde::Deserialize)]
#[serde(rename_all="camelCase",deny_unknown_fields)]
pub struct SavedAssetPage {pub item_id:String,pub library_revision:musebench_core::protocol::Revision,pub document_revision:u64,pub query:String,pub items:Vec<SavedAsset>,pub next_cursor:Option<String>}
pub struct SavedRaster {pub item_id:String,pub library_revision:musebench_core::protocol::Revision,pub document_revision:u64,pub preview_id:String,pub media_type:String,pub bytes:Vec<u8>}
pub struct SavedRasterTicket(Receiver<Result<Option<SavedRaster>,HostError>>);
impl SavedRasterTicket {pub fn poll(&self)->Option<Result<Option<SavedRaster>,HostError>>{match self.0.try_recv(){Ok(v)=>Some(v),Err(mpsc::TryRecvError::Empty)=>None,Err(_)=>Some(Err(HostError::UnknownOutcome))}}}
pub struct SavedAssetTicket(Receiver<Result<Option<SavedAssetPage>,HostError>>);
impl SavedAssetTicket {pub fn poll(&self)->Option<Result<Option<SavedAssetPage>,HostError>>{match self.0.try_recv(){Ok(v)=>Some(v),Err(mpsc::TryRecvError::Empty)=>None,Err(_)=>Some(Err(HostError::UnknownOutcome))}}}
pub struct WorkTicket(Receiver<Result<Option<WorkPage>,HostError>>);
impl WorkTicket {pub fn poll(&self)->Option<Result<Option<WorkPage>,HostError>>{match self.0.try_recv(){Ok(value)=>Some(value),Err(mpsc::TryRecvError::Empty)=>None,Err(_)=>Some(Err(HostError::UnknownOutcome))}}}
#[derive(Clone,serde::Deserialize)]
#[serde(rename_all="camelCase",deny_unknown_fields)]
pub struct EditableParagraph { pub block_id:String, pub text:String, pub position:u64 }
#[derive(Clone,serde::Deserialize)]
#[serde(rename_all="camelCase",deny_unknown_fields)]
pub struct WorkPreview { #[serde(default)] pub slide_mode:Option<String>, #[serde(default)] pub toggle_slide_mode_cursor:Option<String>, #[serde(default)] pub slide_id:Option<String>, #[serde(default)] pub slide_index:Option<u64>, #[serde(default)] pub slide_total:Option<u64>, #[serde(default)] pub previous_slide_cursor:Option<String>, #[serde(default)] pub next_slide_cursor:Option<String>, #[serde(default)] pub editable_paragraphs:Vec<EditableParagraph>, #[serde(default)] pub previous_paragraph_cursor:Option<String>, #[serde(default)] pub next_paragraph_cursor:Option<String>, pub item_id:String, pub library_revision:musebench_core::protocol::Revision, pub document_revision:Option<u64>, pub text:Option<String>, pub notice:String, #[serde(default)] pub page_index:Option<u64>, #[serde(default)] pub previous_cursor:Option<String>, #[serde(default)] pub next_cursor:Option<String> }
pub struct WorkPreviewTicket(Receiver<Result<Option<WorkPreview>,HostError>>);
impl WorkPreviewTicket {pub fn poll(&self)->Option<Result<Option<WorkPreview>,HostError>>{match self.0.try_recv(){Ok(value)=>Some(value),Err(mpsc::TryRecvError::Empty)=>None,Err(_)=>Some(Err(HostError::UnknownOutcome))}}}
pub struct AppearanceTicket(Receiver<Result<OrdinaryAppearance,AppearanceError>>);
impl AppearanceTicket {pub fn poll(&self)->Option<Result<OrdinaryAppearance,AppearanceError>>{match self.0.try_recv(){Ok(v)=>Some(v),Err(mpsc::TryRecvError::Empty)=>None,Err(_)=>Some(Err(AppearanceError::Unknown))}}}
#[derive(Clone,Debug,serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FinancePreviewRow { pub date:String, pub description:String, pub category:String, pub flow:String, pub amount:String, pub currency:String }
#[derive(Clone,Debug,serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FinancePreview { pub ok:bool, #[serde(default)] pub count:Option<usize>, #[serde(default)] pub rows:Vec<FinancePreviewRow>, #[serde(default)] pub message:Option<String> }
pub struct FinancePreviewTicket(Receiver<Result<Option<FinancePreview>,HostError>>);
impl FinancePreviewTicket {pub fn poll(&self)->Option<Result<Option<FinancePreview>,HostError>>{match self.0.try_recv(){Ok(value)=>Some(value),Err(mpsc::TryRecvError::Empty)=>None,Err(_)=>Some(Err(HostError::UnknownOutcome))}}}
#[path="ordinary_personal_actor.rs"] mod ordinary_personal;
pub use ordinary_personal::PersonalResourcesTicket;

enum Command { InteractiveProbe(interactive_probe::Request,SyncSender<Result<musebench_platform::process::MspCapabilityReceipt,HostError>>), QueuedPlan(ReviewedQueuePlan,std::sync::Arc<std::sync::atomic::AtomicBool>,SyncSender<Result<OrdinaryCodeResponse,HostError>>), ComposerTurn(ComposerTurn,OrdinaryCodeMessageSendParams,std::sync::Arc<std::sync::atomic::AtomicBool>,SyncSender<Result<OrdinaryCodeResponse,HostError>>), ExecConnect(exec_runtime::Connect,SyncSender<Result<OrdinaryCodeResponse,HostError>>), ExecDisconnect(OrdinaryCodeRuntimeDisconnectParams,SyncSender<Result<OrdinaryCodeResponse,HostError>>), ModelCatalog(model_catalog::CatalogRequest, SyncSender<Result<OrdinaryCodeResponse, HostError>>), MuseVersion(std::sync::Arc<musebench_platform::windows_services::VerifiedMuseExecutable>,String,SyncSender<Result<bool,HostError>>), PreviewInspect(OrdinaryCodeOperation,crate::preview_viewer::PreviewWitness,String,SyncSender<Result<OrdinaryCodeResponse,HostError>>), ProjectDeclarations(DeclarationRead,SyncSender<Result<Option<DeclarationPage>,HostError>>), CheckpointRestore(CheckpointRestore,SyncSender<Result<Value,HostError>>), FinanceFile(FilePreview,SyncSender<Result<Value,HostError>>), OfficeImport(OfficeImportAction,SyncSender<Result<Value,HostError>>), Transcript(String,String,String,SyncSender<Result<Zeroizing<Vec<u8>>,HostError>>), ProjectOpen(ProjectOpen,SyncSender<Result<OrdinaryCodeResponse,HostError>>), AnnotateDraftImage(DraftFileBinding,usize,String,String,u32,u32,Vec<u8>,Vec<musebench_core::code_protocol::CodeDraftSaveParamsImagesItemAnnotationMarksItem>,SyncSender<Result<DraftImageAttachOutcome,HostError>>), ConversationImport(ImportAction,SyncSender<Result<Value,HostError>>), AttachDraftImage(DraftFileBinding,std::fs::File,crate::platform_runtime::FileGrantCapability,SyncSender<Result<DraftImageAttachOutcome,HostError>>), DraftFiles(DraftFileBinding,DraftFileAction,SyncSender<Result<DraftFileOutcome,HostError>>), RemoveDraftAttachment(DraftAttachmentRemoval,SyncSender<Result<(),HostError>>), DraftImage(DraftImageRead,std::sync::Arc<std::sync::atomic::AtomicBool>,SyncSender<Result<Option<std::sync::Arc<gpui_kit::RenderImage>>,HostError>>), SchedulesRead(ScheduleRead,SyncSender<Result<Option<SchedulePage>,HostError>>), ImportedRead(ImportedRead,SyncSender<Result<Option<ImportedPage>,HostError>>), FinanceExample(SyncSender<Result<Option<FinanceExample>,HostError>>), PersonalResources(SyncSender<Result<std::sync::Arc<musebench_platform::process::OrdinaryPersonalResources>,HostError>>), PersonalOpen(crate::personal_service::PersonalServiceEndpoint), Render(ordinary_render::Request,SyncSender<Result<OrdinaryRenderUpdate,HostError>>), Spaces(Value,SyncSender<Result<Value,HostError>>), Sites(Value,SyncSender<Result<Value,HostError>>), SitesPreview(String,String,String,SyncSender<Result<PreparedSitesPreview,HostError>>), OfficeExport(String,musebench_core::protocol::Revision,u64,String,SyncSender<OfficeExportResult>), Finance(Value,SyncSender<Result<Value,HostError>>), EditorResources(SyncSender<Result<musebench_platform::process::OrdinaryEditorResources,HostError>>), EditorOpen(ordinary_editor::EditorLane), AssetPreview(String,musebench_core::protocol::Revision,u64,String,SyncSender<Result<Option<SavedRaster>,HostError>>), FinancePreview(String,String,bool,Option<FinanceColumns>,SyncSender<Result<Option<FinancePreview>,HostError>>), WorkCreate(work_rename::CreateRequest,SyncSender<Result<work_rename::WorkCreateResult,HostError>>), WorkRename(work_rename::RenameRequest,SyncSender<Result<(),HostError>>), AppearanceRead(SyncSender<Result<OrdinaryAppearance,AppearanceError>>), AppearanceWrite(OrdinaryAppearance,SyncSender<Result<OrdinaryAppearance,AppearanceError>>), Jobs(Value,SyncSender<Result<Option<SavedJobPage>,HostError>>), Assets(String,musebench_core::protocol::Revision,u64,String,Option<String>,SyncSender<Result<Option<SavedAssetPage>,HostError>>), Brands(Value,SyncSender<Result<Option<BrandPage>,HostError>>), Templates(Value,SyncSender<Result<Option<TemplatePage>,HostError>>), WorkOpen(String,musebench_core::protocol::Revision,Option<u64>,Option<String>,Option<String>,SyncSender<Result<Option<WorkPreview>,HostError>>), Work(WorkQuery,Option<(String,musebench_core::protocol::Revision)>,SyncSender<Result<Option<WorkPage>,HostError>>), Call(OrdinaryCodeOperation, Option<OrdinaryCodeShelf>, SyncSender<Result<OrdinaryCodeResponse,HostError>>), Recovery(Target, SyncSender<Result<OrdinaryRecoveryRead,HostError>>), Retire(OrdinaryRecoveryRead, SyncSender<Result<(),OrdinaryRecoveryError>>), Close(SyncSender<Result<CleanupReceipt,HostError>>) }
pub struct OrdinaryTicket(Receiver<Result<OrdinaryCodeResponse,HostError>>);
impl OrdinaryTicket { pub fn poll(&self) -> Option<Result<OrdinaryCodeResponse,HostError>> { match self.0.try_recv(){Ok(v)=>Some(v),Err(mpsc::TryRecvError::Empty)=>None,Err(mpsc::TryRecvError::Disconnected)=>Some(Err(HostError::UnknownOutcome))} } }
pub struct RecoveryTicket(Receiver<Result<OrdinaryRecoveryRead,HostError>>);
impl RecoveryTicket { pub fn poll(&self)->Option<Result<OrdinaryRecoveryRead,HostError>>{match self.0.try_recv(){Ok(v)=>Some(v),Err(mpsc::TryRecvError::Empty)=>None,Err(mpsc::TryRecvError::Disconnected)=>Some(Err(HostError::UnknownOutcome))}} }
pub struct RetirementTicket(Receiver<Result<(),OrdinaryRecoveryError>>);
impl RetirementTicket {pub fn poll(&self)->Option<Result<(),OrdinaryRecoveryError>>{match self.0.try_recv(){Ok(v)=>Some(v),Err(mpsc::TryRecvError::Empty)=>None,Err(_)=>Some(Err(OrdinaryRecoveryError::Unknown))}}}
pub struct OrdinaryClose(Receiver<Result<CleanupReceipt,HostError>>);
impl OrdinaryClose { pub fn poll(&self) -> Option<Result<CleanupReceipt,HostError>> { match self.0.try_recv(){Ok(v)=>Some(v),Err(mpsc::TryRecvError::Empty)=>None,Err(mpsc::TryRecvError::Disconnected)=>Some(Err(HostError::UnknownOutcome))} } }
pub struct EditorResourcesTicket(Receiver<Result<musebench_platform::process::OrdinaryEditorResources,HostError>>);
impl EditorResourcesTicket { pub fn poll(&self)->Option<Result<musebench_platform::process::OrdinaryEditorResources,HostError>> {match self.0.try_recv(){Ok(value)=>Some(value),Err(mpsc::TryRecvError::Empty)=>None,Err(_)=>Some(Err(HostError::UnknownOutcome))}} }
pub struct OrdinaryCodeActor { tx: SyncSender<Command>, events: Receiver<OrdinaryEvent>, stopped: Receiver<bool>, stopped_delivered: std::cell::Cell<bool>, speech_tx:SyncSender<speech::SpeechCommand>, speech_notices:speech::Notices, speech_enabled:bool, generation:String, personal_busy:std::sync::Arc<std::sync::atomic::AtomicBool>, editor_busy:std::sync::Arc<std::sync::atomic::AtomicBool> }
impl OrdinaryCodeActor {
    pub(crate) fn check_muse_version(&self, image:std::sync::Arc<musebench_platform::windows_services::VerifiedMuseExecutable>, selection:String)->Result<Receiver<Result<bool,HostError>>,HostError>{
        if !image.is_current_for(&selection){return Err(HostError::Stale);}
        let (reply,ticket)=mpsc::sync_channel(1);
        self.tx.try_send(Command::MuseVersion(image,selection,reply)).map_err(|_|HostError::Rejected)?;
        Ok(ticket)
    }

    /// Takes the actual authenticated source worker; the thread owns it until normal drain.
    pub fn adopt(worker: OrdinaryWorker) -> Result<Self, HostError> {
        let (tx,rx)=mpsc::sync_channel(MAX_QUEUE); let (events_tx,events)=mpsc::sync_channel(MAX_QUEUE); let (stopped_tx,stopped)=mpsc::sync_channel(1);
        let generation=worker.generation().to_owned();let editor_busy=std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let speech_enabled=worker.speech_available();let(speech_tx,speech_rx)=mpsc::sync_channel(8);let speech_notices=std::sync::Arc::new(std::sync::Mutex::new(None));let notices=speech_notices.clone();
        thread::Builder::new().name("ordinary-code-owner".into()).spawn(move || run(worker,rx,events_tx,stopped_tx,speech::SpeechLane::new(speech_rx,notices,speech_enabled))).map_err(|_|HostError::UnknownOutcome)?;
        Ok(Self { tx, events, stopped, stopped_delivered: std::cell::Cell::new(false), speech_tx, speech_notices, speech_enabled, generation, personal_busy:std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)), editor_busy })
    }
    pub fn editor_resources(&self)->Result<EditorResourcesTicket,HostError> {
        let(tx,rx)=mpsc::sync_channel(1);self.tx.try_send(Command::EditorResources(tx)).map_err(|_|HostError::Rejected)?;Ok(EditorResourcesTicket(rx))
    }
    pub fn editor_channel(&self,item_id:String,library_revision:musebench_core::protocol::Revision,document_revision:u64,editable:bool,kind:&'static str)->Result<crate::editor_service::EditorServiceHandle,HostError> {
        use std::sync::atomic::Ordering;
        if !musebench_core::protocol::valid_identifier(&item_id) || document_revision>9_007_199_254_740_991 || !matches!(kind,"document"|"slides"|"design"|"image"|"motion"|"video") || (!editable && kind!="document") {return Err(HostError::Rejected);}
        if self.editor_busy.compare_exchange(false,true,Ordering::AcqRel,Ordering::Acquire).is_err(){return Err(HostError::Rejected);}
        let(handle,endpoint)=crate::editor_service::channel_with_budget(self.generation.clone(),crate::shared_budget::SharedBudget::new());
        let owner=ordinary_editor::EditorLane::new(endpoint,item_id,library_revision,document_revision,editable,kind,self.editor_busy.clone());
        self.tx.try_send(Command::EditorOpen(owner)).map_err(|_|HostError::Rejected)?;Ok(handle)
    }
    pub fn finance_preview(&self,text:String,currency:String,positive_income:bool)->Result<FinancePreviewTicket,HostError>{
        self.finance_preview_columns(text,currency,positive_income,None)
    }
    pub fn finance_preview_columns(&self,text:String,currency:String,positive_income:bool,columns:Option<FinanceColumns>)->Result<FinancePreviewTicket,HostError>{
        if text.len()>65536||currency.len()>3||columns.as_ref().is_some_and(|v|!v.valid()){return Err(HostError::Rejected);}
        let (tx,rx)=mpsc::sync_channel(1);self.tx.try_send(Command::FinancePreview(text,currency,positive_income,columns,tx)).map_err(|_|HostError::Rejected)?;Ok(FinancePreviewTicket(rx))
    }
    pub fn work_page(&self, query:WorkQuery,cursor:Option<(String,musebench_core::protocol::Revision)>) -> Result<WorkTicket,HostError> {
        if !query.valid(){return Err(HostError::Rejected);}let (tx,rx)=mpsc::sync_channel(1);self.tx.try_send(Command::Work(query,cursor,tx)).map_err(|_|HostError::Rejected)?;Ok(WorkTicket(rx))
    }
    pub fn asset_preview(&self,id:String,revision:musebench_core::protocol::Revision,document_revision:u64,preview_id:String)->Result<SavedRasterTicket,HostError>{
        if !musebench_core::protocol::valid_identifier(&preview_id){return Err(HostError::Rejected);}let (tx,rx)=mpsc::sync_channel(1);self.tx.try_send(Command::AssetPreview(id,revision,document_revision,preview_id,tx)).map_err(|_|HostError::Rejected)?;Ok(SavedRasterTicket(rx))
    }
    pub fn assets(&self,id:String,revision:musebench_core::protocol::Revision,document_revision:u64,query:String,cursor:Option<String>)->Result<SavedAssetTicket,HostError>{
        if query.encode_utf16().count()>200||query.contains('\0'){return Err(HostError::Rejected);}let (tx,rx)=mpsc::sync_channel(1);self.tx.try_send(Command::Assets(id,revision,document_revision,query,cursor,tx)).map_err(|_|HostError::Rejected)?;Ok(SavedAssetTicket(rx))
    }
    pub fn jobs(&self,params:Value)->Result<SavedJobTicket,HostError>{let (tx,rx)=mpsc::sync_channel(1);self.tx.try_send(Command::Jobs(params,tx)).map_err(|_|HostError::Rejected)?;Ok(SavedJobTicket(rx))}
    pub fn brands(&self,params:Value)->Result<BrandTicket,HostError>{let (tx,rx)=mpsc::sync_channel(1);self.tx.try_send(Command::Brands(params,tx)).map_err(|_|HostError::Rejected)?;Ok(BrandTicket(rx))}
    pub fn templates(&self,params:Value)->Result<TemplateTicket,HostError>{let (tx,rx)=mpsc::sync_channel(1);self.tx.try_send(Command::Templates(params,tx)).map_err(|_|HostError::Rejected)?;Ok(TemplateTicket(rx))}
    pub fn work_open(&self,id:String,revision:musebench_core::protocol::Revision,document_revision:Option<u64>,cursor:Option<String>,paragraph_cursor:Option<String>)->Result<WorkPreviewTicket,HostError>{
        let (tx,rx)=mpsc::sync_channel(1);self.tx.try_send(Command::WorkOpen(id,revision,document_revision,cursor,paragraph_cursor,tx)).map_err(|_|HostError::Rejected)?;Ok(WorkPreviewTicket(rx))
    }
    pub fn read_appearance(&self)->Result<AppearanceTicket,HostError>{let(tx,rx)=mpsc::sync_channel(1);self.tx.try_send(Command::AppearanceRead(tx)).map_err(|_|HostError::Rejected)?;Ok(AppearanceTicket(rx))}
    pub fn save_appearance(&self,next:OrdinaryAppearance)->Result<AppearanceTicket,HostError>{let(tx,rx)=mpsc::sync_channel(1);self.tx.try_send(Command::AppearanceWrite(next,tx)).map_err(|_|HostError::Rejected)?;Ok(AppearanceTicket(rx))}
    /// Finite ordinary lane; no fixture operations, runtime/provider invocation or external folder grant.
    pub fn submit(&self, operation: OrdinaryCodeOperation) -> Result<OrdinaryTicket,HostError> {
        let journal_send = matches!(&operation, OrdinaryCodeOperation::CodeMessageSend(p)
            if p.target.task_id.is_some() && !p.text.trim().is_empty()
                && matches!(p.mode, Some(OrdinaryCodeMessageSendParamsMode::V0))
                && p.files.as_ref().is_some_and(Vec::is_empty)
                && p.images.as_ref().is_some_and(Vec::is_empty)
                && p.annotations.as_ref().is_some_and(Vec::is_empty));
        if !journal_send && !matches!(operation, OrdinaryCodeOperation::CodeDiscoveryInspect(_) | OrdinaryCodeOperation::CodeOutputRead(_) | OrdinaryCodeOperation::CodeErrorClear(_) | OrdinaryCodeOperation::CodeTaskDelete(_) | OrdinaryCodeOperation::CodeActivityRead(_) | OrdinaryCodeOperation::CodeActivityMark(_) | OrdinaryCodeOperation::CodeDraftTransfer(_) | OrdinaryCodeOperation::CodeContextHandoff(_) | OrdinaryCodeOperation::CodeContextRecentPrepare(_) | OrdinaryCodeOperation::CodeContextRecentStage(_) | OrdinaryCodeOperation::CodeContextRecentRemove(_) | OrdinaryCodeOperation::CodeContextRecentPreference(_) | OrdinaryCodeOperation::CodeContextInspect(_) | OrdinaryCodeOperation::CodeSourceNavigate(_) | OrdinaryCodeOperation::CodeLessonPropose(_) | OrdinaryCodeOperation::CodeLessonDecide(_) | OrdinaryCodeOperation::CodeRefresh(_) | OrdinaryCodeOperation::CodeValidationSave(_) | OrdinaryCodeOperation::CodeReviewCheckpoint(_) | OrdinaryCodeOperation::CodeReviewFilePage(_) | OrdinaryCodeOperation::CodeReviewDiff(_) | OrdinaryCodeOperation::CodeSidebarMove(_) | OrdinaryCodeOperation::CodeWorkflowSave(_) | OrdinaryCodeOperation::CodeWorkflowDelete(_) | OrdinaryCodeOperation::CodeWorkflowQueue(_) | OrdinaryCodeOperation::CodeChatFork(_) | OrdinaryCodeOperation::CodeSessionRecover(_) | OrdinaryCodeOperation::CodeChatSide(_) | OrdinaryCodeOperation::CodeQueueSide(_) | OrdinaryCodeOperation::CodeReviewRun(_) | OrdinaryCodeOperation::CodeReviewFile(_) | OrdinaryCodeOperation::CodeReviewFeedback(_) | OrdinaryCodeOperation::CodeReviewMark(_) | OrdinaryCodeOperation::CodeReviewerIntegrate(_) | OrdinaryCodeOperation::CodeQueueAdd(_) | OrdinaryCodeOperation::CodeQueueEnabled(_) | OrdinaryCodeOperation::CodeQueueMove(_) | OrdinaryCodeOperation::CodeQueueBeginEdit(_) | OrdinaryCodeOperation::CodeQueueEdit(_) | OrdinaryCodeOperation::CodeQueueRemove(_) | OrdinaryCodeOperation::CodeQueuePause(_) | OrdinaryCodeOperation::CodeSnapshot(_) | OrdinaryCodeOperation::CodeProjectsPage(_) | OrdinaryCodeOperation::CodeTasksPage(_) | OrdinaryCodeOperation::CodeTaskRead(_) | OrdinaryCodeOperation::HistoryRead(_) | OrdinaryCodeOperation::MessageTextRead(_) | OrdinaryCodeOperation::StateAck(_) | OrdinaryCodeOperation::CodeProjectSelect(_) | OrdinaryCodeOperation::CodeTaskSelect(_) | OrdinaryCodeOperation::CodeProjectCreate(_) | OrdinaryCodeOperation::CodeTaskCreate(_) | OrdinaryCodeOperation::CodeTaskRename(_) | OrdinaryCodeOperation::CodeTaskFlags(_) | OrdinaryCodeOperation::CodeInstructionsSet(_) | OrdinaryCodeOperation::CodePlanApprove(_) | OrdinaryCodeOperation::CodePlanUpdate(_) | OrdinaryCodeOperation::CodeMemoriesSet(_) | OrdinaryCodeOperation::CodeDraftSave(_) | OrdinaryCodeOperation::CodePromptsRead(_) | OrdinaryCodeOperation::CodeHistoryFind(_) | OrdinaryCodeOperation::CodeChatsSearch(_) | OrdinaryCodeOperation::CodeWorktreesRead(_) | OrdinaryCodeOperation::CodeWorktreeCreate(_) | OrdinaryCodeOperation::CodeWorktreeArchive(_) | OrdinaryCodeOperation::CodeWorktreeRecover(_) | OrdinaryCodeOperation::CodeWorktreeOpen(_) | OrdinaryCodeOperation::CodeWorktreeRestore(_) | OrdinaryCodeOperation::CodeImportRemove(_) | OrdinaryCodeOperation::CodeActionsRead(_) | OrdinaryCodeOperation::CodeActionsSave(_) | OrdinaryCodeOperation::CodeRuntimeOptions(_) | OrdinaryCodeOperation::CodeGoalSet(_) | OrdinaryCodeOperation::CodeGoalPause(_)) && !ordinary_execution_permitted(operation.method()) { return Err(HostError::Rejected); }
        if matches!(operation,OrdinaryCodeOperation::CodeTaskRename(_)|OrdinaryCodeOperation::CodeTaskFlags(_)) {
            let value=serde_json::to_value(&operation).map_err(|_|HostError::Rejected)?;
            if !selected_chat_request(operation.method(), &value["params"]) {return Err(HostError::Rejected);}
        }
        let size=Zeroizing::new(serde_json::to_vec(&operation).map_err(|_|HostError::Rejected)?);
        if size.len()>65536{return Err(HostError::Rejected);}
        let (tx,rx)=mpsc::sync_channel(1);
        self.tx.try_send(Command::Call(operation,None,tx)).map_err(|e|match e {TrySendError::Full(_)=>HostError::Rejected,TrySendError::Disconnected(_)=>HostError::UnknownOutcome})?;
        Ok(OrdinaryTicket(rx))
    }
    pub(crate) fn submit_preview_inspect(&self,operation:OrdinaryCodeOperation,witness:crate::preview_viewer::PreviewWitness)->Result<OrdinaryTicket,HostError>{
        let OrdinaryCodeOperation::CodePreviewInspect(params)=&operation else{return Err(HostError::Rejected)};
        let Some(lease)=params.viewer_lease_id.as_ref() else{return Err(HostError::Rejected)};
        if !witness.valid_for(lease){return Err(HostError::Rejected)}
        let lease=lease.clone();let size=Zeroizing::new(serde_json::to_vec(&operation).map_err(|_|HostError::Rejected)?);
        if size.len()>65536{return Err(HostError::Rejected)}
        let(tx,rx)=mpsc::sync_channel(1);self.tx.try_send(Command::PreviewInspect(operation,witness,lease,tx)).map_err(|e|match e{TrySendError::Full(_)=>HostError::Rejected,TrySendError::Disconnected(_)=>HostError::UnknownOutcome})?;Ok(OrdinaryTicket(rx))
    }
    pub(crate) fn submit_prompt(&self,operation:OrdinaryCodeOperation,shelf:OrdinaryCodeShelf)->Result<OrdinaryTicket,HostError>{
        if !matches!(operation,OrdinaryCodeOperation::CodePromptsPark(_)|OrdinaryCodeOperation::CodePromptsRestore(_)|OrdinaryCodeOperation::CodePromptsRemove(_)){return Err(HostError::Rejected);}
        let size=Zeroizing::new(serde_json::to_vec(&operation).map_err(|_|HostError::Rejected)?);if size.len()>65536{return Err(HostError::Rejected);}
        let(tx,rx)=mpsc::sync_channel(1);self.tx.try_send(Command::Call(operation,Some(shelf),tx)).map_err(|e|match e{TrySendError::Full(_)=>HostError::Rejected,TrySendError::Disconnected(_)=>HostError::UnknownOutcome})?;Ok(OrdinaryTicket(rx))
    }
    pub fn review_recovery(&self,target:Target)->Result<RecoveryTicket,HostError>{let(tx,rx)=mpsc::sync_channel(1);self.tx.try_send(Command::Recovery(target,tx)).map_err(|_|HostError::Rejected)?;Ok(RecoveryTicket(rx))}
    pub(crate) fn retire_recovery(&self,read:OrdinaryRecoveryRead)->Result<RetirementTicket,HostError>{let(tx,rx)=mpsc::sync_channel(1);self.tx.try_send(Command::Retire(read,tx)).map_err(|e|match e{TrySendError::Full(_)=>HostError::Rejected,TrySendError::Disconnected(_)=>HostError::UnknownOutcome})?;Ok(RetirementTicket(rx))}
    pub fn take_event(&self) -> Option<OrdinaryEvent> {
        take_owner_event(&self.events,&self.stopped,&self.stopped_delivered)
    }
    pub fn close(&self) -> Result<OrdinaryClose,HostError> {
        let (tx,rx)=mpsc::sync_channel(1);self.tx.try_send(Command::Close(tx)).map_err(|_|HostError::UnknownOutcome)?;Ok(OrdinaryClose(rx))
    }
}
// A full notification queue retains the startup page for the next owner poll.
// The owner never waits for the UI to drain it.
fn deliver_work_ready(events:&SyncSender<OrdinaryEvent>, pending:&mut Option<WorkPage>)->Result<(),HostError> {
    let Some(page)=pending.take() else { return Ok(()); };
    match events.try_send(OrdinaryEvent::WorkReady(page)) {
        Ok(())=>Ok(()),
        Err(TrySendError::Full(OrdinaryEvent::WorkReady(page)))=>{*pending=Some(page);Ok(())},
        Err(_)=>Err(HostError::UnknownOutcome),
    }
}
fn take_owner_event(events:&Receiver<OrdinaryEvent>,stopped:&Receiver<bool>,delivered:&std::cell::Cell<bool>)->Option<OrdinaryEvent> {
    if let Ok(event)=events.try_recv() { return Some(event); }
    if delivered.get() { return None; }
    let confirmed=match stopped.try_recv() {
        Ok(confirmed)=>confirmed,
        Err(mpsc::TryRecvError::Empty)=>return None,
        Err(mpsc::TryRecvError::Disconnected)=>false,
    };
    delivered.set(true);
    Some(OrdinaryEvent::Stopped { process_cleanup_confirmed: confirmed })
}
// Terminal diagnostics use only closed source-defined labels. Never format a
// request, response, error, owner ID, filename or user-authored value here.
#[derive(Default)]
struct ActorDiagnostic { command:&'static str, stage:&'static str, method:Option<OrdinaryCodeMethod>, frame:&'static str }
fn diagnostic_frame(value:&Value)->&'static str {
    match value.get("kind").and_then(Value::as_str) {
        None=>"invalidation-or-missing-kind",
        Some("response")=>"ordinary-response",
        Some("ordinary-work-response")=>"work-response",
        Some("ordinary-imported-response")=>"imported-response",
        Some("ordinary-schedules-response")=>"schedules-response",
        Some("ordinary-draft-attachment-response")=>"draft-attachment-response",
        Some("ordinary-draft-files-response")=>"draft-files-response",
        Some("ordinary-draft-image-upload-response")=>"draft-image-upload-response",
        Some("personal.native.response"|"personal.view.request")=>"personal-frame",
        Some(_)=>"other-kind",
    }
}
struct Lane { personal_pins:ordinary_personal::PinAuthority, exec_sessions: exec_runtime::Sessions, brand_browse:BrandBrowse, history_bodies: history_reader::IssuedBodies, spaces_library:ordinary_spaces::SpacesLibrary, sites_read:ordinary_sites::SitesReadBinding, checkpoint_quarantine:Option<checkpoint_restore::CheckpointQuarantine>, held_project:project_open::HeldProject, diagnostic:ActorDiagnostic, personal:Option<crate::personal_service::PersonalServiceEndpoint>, personal_resources:Option<std::sync::Arc<musebench_platform::process::OrdinaryPersonalResources>>, render:Option<ordinary_render::RenderState>, worker: OrdinaryWorker, decoder: FrameDecoder, queued: VecDeque<Value>, generation: String, sequence:u64, last_revision: Option<musebench_core::protocol::Revision>, events:SyncSender<OrdinaryEvent>, speech:speech::SpeechLane, shutting_down:bool, late_work:Option<(String,bool)>, pending_work_ready:Option<WorkPage> }
impl Lane {
    fn handle_late_work(&mut self,value:&Value)->Result<bool,HostError> {
        let Some((id,probe))=self.late_work.as_ref() else{return Ok(false);};
        if value["kind"]!="ordinary-work-response" || value["requestId"]!=*id{return Ok(false);}
        let probe=*probe;let page=if probe{decode_work_page(value,id,&self.generation)?}else{if value["protocol"]!=1||value["generation"]!=self.generation{return Err(HostError::UnknownOutcome);}None};self.late_work=None;
        if probe && !self.shutting_down {if let Some(page)=page {self.pending_work_ready=Some(page);deliver_work_ready(&self.events,&mut self.pending_work_ready)?;}}
        Ok(true)
    }
    fn receive(&mut self, deadline:Instant) -> Result<Value,HostError> {
        loop {
            self.diagnostic.stage="receive.speech-pump";self.pump_speech()?; self.diagnostic.stage="receive.personal-pump";self.pump_personal()?;
            if let Some(value)=self.queued.pop_front(){
                self.diagnostic.frame=diagnostic_frame(&value);self.diagnostic.stage="receive.speech-frame";if self.speech_frame(&value)?{continue;}
                self.diagnostic.stage="receive.personal-frame";if self.personal_frame(&value)?{continue;}
                self.diagnostic.stage="receive.late-work";if self.handle_late_work(&value)? {continue;}
                self.diagnostic.stage="receive.frame-kind";if value.get("kind").is_some() { return Ok(value); }
                self.diagnostic.stage="receive.invalidation-decode";let event:OrdinaryCodeInvalidation=serde_json::from_value(value).map_err(|_|HostError::UnknownOutcome)?;
                self.diagnostic.stage="receive.invalidation-order";if self.last_revision.is_some_and(|revision|event.revision < revision) {return Err(HostError::UnknownOutcome);}
                self.history_bodies.clear();self.last_revision=Some(event.revision);
                self.diagnostic.stage="receive.invalidation-delivery";self.events.try_send(OrdinaryEvent::Invalidation(event)).map_err(|_|HostError::UnknownOutcome)?;
                continue;
            }
            self.diagnostic.stage="receive.deadline";if Instant::now()>=deadline{return Err(HostError::UnknownOutcome);}
            self.diagnostic.stage="receive.stdout";if let Some(bytes)=self.worker.read_stdout(deadline.saturating_duration_since(Instant::now()).min(Duration::from_millis(25))).map_err(|_|HostError::UnknownOutcome)? {
                self.diagnostic.stage="receive.frame-decode";let bytes=Zeroizing::new(bytes); let frames=self.decoder.push(&bytes).map_err(|_|HostError::UnknownOutcome)?;
                self.diagnostic.stage="receive.queue-bound";if self.queued.len().saturating_add(frames.len())>MAX_QUEUE{return Err(HostError::UnknownOutcome);}self.queued.extend(frames);
            }
        }
    }
    fn idle(&mut self)->Result<(),HostError>{
        self.worker.finance_expire_import();
        self.diagnostic.stage="idle.speech-pump";self.pump_speech()?; self.diagnostic.stage="idle.personal-pump";self.pump_personal()?;
        self.diagnostic.stage="idle.stdout";if let Some(bytes)=self.worker.read_stdout(Duration::from_millis(1)).map_err(|_|HostError::UnknownOutcome)? {
            self.diagnostic.stage="idle.frame-decode";let bytes=Zeroizing::new(bytes); let frames=self.decoder.push(&bytes).map_err(|_|HostError::UnknownOutcome)?;
            self.diagnostic.stage="idle.queue-bound";if self.queued.len().saturating_add(frames.len())>MAX_QUEUE{return Err(HostError::UnknownOutcome);}self.queued.extend(frames);
        }
        while let Some(value)=self.queued.pop_front() {
            self.diagnostic.frame=diagnostic_frame(&value);self.diagnostic.stage="idle.speech-frame";if self.speech_frame(&value)?{continue;}
                self.diagnostic.stage="idle.personal-frame";if self.personal_frame(&value)?{continue;}
            self.diagnostic.stage="idle.late-work";if self.handle_late_work(&value)? {continue;}
            self.diagnostic.stage="idle.frame-kind";if value.get("kind").is_some(){return Err(HostError::UnknownOutcome);}
            self.diagnostic.stage="idle.invalidation-decode";let event:OrdinaryCodeInvalidation=serde_json::from_value(value).map_err(|_|HostError::UnknownOutcome)?;
            self.diagnostic.stage="idle.invalidation-order";if self.last_revision.is_some_and(|revision|event.revision < revision){return Err(HostError::UnknownOutcome);}
            self.history_bodies.clear();self.last_revision=Some(event.revision);self.diagnostic.stage="idle.invalidation-delivery";self.events.try_send(OrdinaryEvent::Invalidation(event)).map_err(|_|HostError::UnknownOutcome)?;
        }
        Ok(())
    }
    fn hydrate(&mut self,raw:Value,deadline:Instant)->Result<OrdinaryCodeResponse,HostError>{
        let before=self.last_revision;
        self.diagnostic.stage="hydrate.initialize";let mut document=musebench_core::model::CodeContentDocument::new(self.generation.clone(),raw).map_err(|_|HostError::UnknownOutcome)?;
        let mut count=0usize;
        while let Some(reference)=document.next_reference() {
            self.diagnostic.stage="hydrate.reference-count";count=count.checked_add(1).ok_or(HostError::UnknownOutcome)?; if count>4096{return Err(HostError::UnknownOutcome);}
            let operation=OrdinaryCodeOperation::MessageTextRead(OrdinaryMessageTextReadParams{body_ref:reference.body_ref.clone(),cursor:document.cursor()});
            let response=self.call(operation,deadline,None)?;
            self.diagnostic.stage="hydrate.invalidation-fence";if self.last_revision!=before {return Err(HostError::UnknownOutcome);}
            self.diagnostic.stage="hydrate.chunk-kind";let Some(OrdinaryCodeResult::MessageTextRead(OrdinaryCodeData::Inline(OrdinaryCodeTextChunk::Content(chunk))))=response.result else{return Err(HostError::UnknownOutcome);};
            // The shared assembler validates reference, hash identity, UTF-16 offsets and size.
            self.diagnostic.stage="hydrate.chunk-decode";let chunk=serde_json::from_value::<musebench_core::code_protocol::CodeContentChunk>(serde_json::to_value(chunk).map_err(|_|HostError::UnknownOutcome)?).map_err(|_|HostError::UnknownOutcome)?;
            self.diagnostic.stage="hydrate.chunk-apply";document.apply(&self.generation,chunk).map_err(|_|HostError::UnknownOutcome)?;
        }
        self.diagnostic.stage="hydrate.response-decode";OrdinaryCodeResponse::from_value(document.into_value()).map_err(|_|HostError::UnknownOutcome)
    }
    fn finance_preview(&mut self,text:String,currency:String,positive_income:bool,columns:Option<FinanceColumns>,deadline:Instant)->Result<Option<FinancePreview>,HostError>{
        if self.late_work.is_some(){return Ok(None);}self.sequence=self.sequence.checked_add(1).ok_or(HostError::UnknownOutcome)?;
        let request_id=format!("ordinary-work-{}",self.sequence);
        let mut params=json!({"operation":"finance-preview","text":text,"currency":currency,"positive":if positive_income{"income"}else{"expense"}});
        if let Some(columns)=columns {params["columns"]=serde_json::to_value(columns).map_err(|_|HostError::Rejected)?;}
        let frame=Zeroizing::new(encode_frame(&json!({"protocol":1,"kind":"ordinary-work-request","generation":self.generation,"requestId":request_id,"params":params}))?);
        self.worker.write_frame(&frame,deadline).map_err(|_|HostError::UnknownOutcome)?;
        let raw=match self.receive(deadline){Ok(value)=>value,Err(_) if Instant::now()>=deadline=>{self.late_work=Some((request_id,false));return Ok(None);},Err(error)=>return Err(error)};
        if raw["protocol"]!=1||raw["kind"]!="ordinary-work-response"||raw["generation"]!=self.generation||raw["requestId"]!=request_id{return Err(HostError::UnknownOutcome);}
        if raw.as_object().is_none_or(|o|o.len()!=5)||raw.get("error").is_some(){return Ok(None);}
        let Ok(result)=serde_json::from_value::<FinancePreview>(raw["result"].clone())else{return Ok(None);};
        if result.rows.len()>30||result.count.is_some_and(|n|n>10000)||result.message.as_ref().is_some_and(|s|s.len()>1000)||result.rows.iter().any(|r|r.date.len()>32||r.description.len()>800||r.category.len()>400||r.amount.len()>128||r.currency.len()!=3||!matches!(r.flow.as_str(),"expense"|"income"|"refund"|"transfer")){return Ok(None);}
        if result.ok && (result.count.is_none()||result.message.is_some()||result.rows.len()!=result.count.unwrap_or(0).min(30)) || !result.ok && (result.count.is_some()||!result.rows.is_empty()||result.message.is_none()){return Ok(None);}Ok(Some(result))
    }
    fn work_page(&mut self, query:WorkQuery,cursor:Option<(String,musebench_core::protocol::Revision)>, probe:bool,deadline:Instant)->Result<Option<WorkPage>,HostError>{
        self.diagnostic.stage="work.sequence";self.sequence=self.sequence.checked_add(1).ok_or(HostError::UnknownOutcome)?;
        let request_id=format!("ordinary-work-{}",self.sequence);
        if self.late_work.is_some(){return Ok(None);}
        self.diagnostic.stage="work.query";let params=query.params(cursor)?;
        self.diagnostic.stage="work.encode";let frame=Zeroizing::new(encode_frame(&json!({"protocol":1,"kind":"ordinary-work-request","generation":self.generation,"requestId":request_id,"params":params}))?);
        self.diagnostic.stage="work.write";self.worker.write_frame(&frame,deadline).map_err(|_|HostError::UnknownOutcome)?;
        let raw=match self.receive(deadline){Ok(value)=>value,Err(_) if Instant::now()>=deadline=>{self.late_work=Some((request_id,probe));return Ok(None);},Err(error)=>return Err(error)};
        self.diagnostic.stage="work.response-validation";decode_work_page(&raw,&request_id,&self.generation)
    }
    fn asset_preview(&mut self,id:String,revision:musebench_core::protocol::Revision,document_revision:u64,preview_id:String,deadline:Instant)->Result<Option<SavedRaster>,HostError>{
        use base64::{engine::general_purpose::STANDARD,Engine};use sha2::{Digest,Sha256};
        if self.late_work.is_some(){return Ok(None);}self.sequence=self.sequence.checked_add(1).ok_or(HostError::UnknownOutcome)?;let request_id=format!("ordinary-work-{}",self.sequence);
        let params=json!({"operation":"asset-preview","itemId":id,"libraryRevision":revision,"documentRevision":document_revision,"previewId":preview_id});
        let frame=Zeroizing::new(encode_frame(&json!({"protocol":1,"kind":"ordinary-work-request","generation":self.generation,"requestId":request_id,"params":params}))?);self.worker.write_frame(&frame,deadline).map_err(|_|HostError::UnknownOutcome)?;
        let raw=match self.receive(deadline){Ok(v)=>v,Err(_) if Instant::now()>=deadline=>{self.late_work=Some((request_id,false));return Ok(None);},Err(e)=>return Err(e)};
        if raw["protocol"]!=1||raw["kind"]!="ordinary-work-response"||raw["generation"]!=self.generation||raw["requestId"]!=request_id{return Err(HostError::UnknownOutcome);}
        let result=&raw["result"];if raw.as_object().is_none_or(|o|o.len()!=5)||raw.get("error").is_some()||result.as_object().is_none_or(|o|o.len()!=10)||result["itemId"]!=id||result["libraryRevision"]!=revision.0.to_string()||result["documentRevision"]!=document_revision||result["previewId"]!=preview_id{return Ok(None);}
        let Some(media)=result["mediaType"].as_str() else{return Ok(None);};let format=match media{"image/png"=>image::ImageFormat::Png,"image/jpeg"=>image::ImageFormat::Jpeg,"image/webp"=>image::ImageFormat::WebP,_=>return Ok(None)};
        let Some(encoded)=result["data"].as_str().filter(|s|s.len()<=700_000) else{return Ok(None);};let Ok(bytes)=STANDARD.decode(encoded) else{return Ok(None);};
        if bytes.len()>512*1024||result["bytes"].as_u64()!=Some(bytes.len() as u64)||format!("{:x}",Sha256::digest(&bytes))!=result["sha256"].as_str().unwrap_or("")||image::guess_format(&bytes).ok()!=Some(format){return Ok(None);}
        let Some((width,height))=crate::code_context::image_annotation_editor::preview_dimensions(&bytes,format) else{return Ok(None);};if result["width"].as_u64()!=Some(width as u64)||result["height"].as_u64()!=Some(height as u64){return Ok(None);}
        Ok(Some(SavedRaster{item_id:id,library_revision:revision,document_revision,preview_id,media_type:media.into(),bytes}))
    }
    fn assets(&mut self,id:String,revision:musebench_core::protocol::Revision,document_revision:u64,query:String,cursor:Option<String>,deadline:Instant)->Result<Option<SavedAssetPage>,HostError>{
        if self.late_work.is_some(){return Ok(None);}self.sequence=self.sequence.checked_add(1).ok_or(HostError::UnknownOutcome)?;let request_id=format!("ordinary-work-{}",self.sequence);
        let mut params=json!({"operation":"assets","itemId":id,"libraryRevision":revision,"documentRevision":document_revision,"query":query});if let Some(cursor)=cursor{params["cursor"]=json!(cursor);}
        let frame=Zeroizing::new(encode_frame(&json!({"protocol":1,"kind":"ordinary-work-request","generation":self.generation,"requestId":request_id,"params":params}))?);self.worker.write_frame(&frame,deadline).map_err(|_|HostError::UnknownOutcome)?;
        let raw=match self.receive(deadline){Ok(v)=>v,Err(_) if Instant::now()>=deadline=>{self.late_work=Some((request_id,false));return Ok(None);},Err(e)=>return Err(e)};
        if raw["protocol"]!=1||raw["kind"]!="ordinary-work-response"||raw["generation"]!=self.generation||raw["requestId"]!=request_id{return Err(HostError::UnknownOutcome);}
        if raw.as_object().is_none_or(|o|o.len()!=5)||raw.get("error").is_some(){return Ok(None);}let Ok(page)=serde_json::from_value::<SavedAssetPage>(raw["result"].clone())else{return Ok(None);};
        if page.item_id!=id||page.library_revision!=revision||page.document_revision!=document_revision||page.query!=query||page.items.len()>25||page.next_cursor.as_ref().is_some_and(|v|v.is_empty()||v.len()>100)||page.items.iter().any(|item|item.name.is_empty()||item.name.encode_utf16().count()>255||item.name.contains(['/', '\\'])||item.preview_id.as_ref().is_some_and(|v|!musebench_core::protocol::valid_identifier(v))||item.media_type.len()>128||!matches!(item.provenance.as_str(),"import"|"generated"|"converted"|"template")){return Ok(None);}Ok(Some(page))
    }
    fn jobs(&mut self,params:Value,deadline:Instant)->Result<Option<SavedJobPage>,HostError>{
        if self.late_work.is_some(){return Ok(None);}self.sequence=self.sequence.checked_add(1).ok_or(HostError::UnknownOutcome)?;let request_id=format!("ordinary-work-{}",self.sequence);
        let requested_revision=params.get("revision").and_then(Value::as_str).map(str::to_owned);
        let frame=Zeroizing::new(encode_frame(&json!({"protocol":1,"kind":"ordinary-work-request","generation":self.generation,"requestId":request_id,"params":params}))?);self.worker.write_frame(&frame,deadline).map_err(|_|HostError::UnknownOutcome)?;
        let raw=match self.receive(deadline){Ok(v)=>v,Err(_) if Instant::now()>=deadline=>{self.late_work=Some((request_id,false));return Ok(None);},Err(e)=>return Err(e)};
        if raw["protocol"]!=1||raw["kind"]!="ordinary-work-response"||raw["generation"]!=self.generation||raw["requestId"]!=request_id{return Err(HostError::UnknownOutcome);}
        if raw.as_object().is_none_or(|o|o.len()!=5)||raw.get("error").is_some(){return Ok(None);}let Ok(page)=serde_json::from_value::<SavedJobPage>(raw["result"].clone())else{return Ok(None);};
        let mut ids=std::collections::BTreeSet::new();if page.revision.len()!=64||!page.revision.bytes().all(|b|b.is_ascii_hexdigit())||requested_revision.as_ref().is_some_and(|v|v!=&page.revision)||page.items.len()>20||page.next_cursor.as_ref().is_some_and(|v|v.is_empty()||v.len()>100)||page.items.iter().any(|job|!musebench_core::protocol::valid_identifier(&job.id)||!ids.insert(job.id.clone())||job.title.is_empty()||job.title.encode_utf16().count()>240||!matches!(job.state.as_str(),"queued"|"running"|"cancelling"|"completed"|"failed"|"cancelled"|"interrupted")||!matches!(job.format.as_str(),"png"|"jpg"|"jpeg"|"webp"|"svg"|"pdf"|"pptx"|"docx"|"mp4"|"gif"|"srt"|"vtt"|"html"|"json"|"md"|"csv"|"zip")||job.created_at.as_ref().is_some_and(|v|v.len()>40)||job.updated_at.as_ref().is_some_and(|v|v.len()>40)){return Ok(None);}Ok(Some(page))
    }
    fn templates(&mut self,params:Value,deadline:Instant)->Result<Option<TemplatePage>,HostError>{
        if self.late_work.is_some(){return Ok(None);}self.sequence=self.sequence.checked_add(1).ok_or(HostError::UnknownOutcome)?;let request_id=format!("ordinary-work-{}",self.sequence);
        let frame=Zeroizing::new(encode_frame(&json!({"protocol":1,"kind":"ordinary-work-request","generation":self.generation,"requestId":request_id,"params":params}))?);self.worker.write_frame(&frame,deadline).map_err(|_|HostError::UnknownOutcome)?;
        let raw=match self.receive(deadline){Ok(v)=>v,Err(_) if Instant::now()>=deadline=>{self.late_work=Some((request_id,false));return Ok(None);},Err(e)=>return Err(e)};
        if raw["protocol"]!=1||raw["kind"]!="ordinary-work-response"||raw["generation"]!=self.generation||raw["requestId"]!=request_id{return Err(HostError::UnknownOutcome);}
        if raw.as_object().is_none_or(|o|o.len()!=5)||raw.get("error").is_some(){return Ok(None);}let Ok(page)=serde_json::from_value::<TemplatePage>(raw["result"].clone())else{return Ok(None);};
        let mut ids=std::collections::BTreeSet::new();if page.revision.len()!=64||!page.revision.bytes().all(|b|b.is_ascii_hexdigit())||page.items.len()>25||page.next_cursor.as_ref().is_some_and(|v|v.is_empty()||v.len()>100)||page.items.iter().any(|v|!musebench_core::protocol::valid_identifier(&v.id)||!ids.insert(v.id.clone())||v.title.encode_utf16().count()>200||v.description.encode_utf16().count()>500||v.category.encode_utf16().count()>200||v.kind.len()>32||v.layout.as_ref().is_some_and(|s|params["id"]!=v.id||s.len()>512||s.chars().any(char::is_control))){return Ok(None);}Ok(Some(page))
    }
    fn work_open(&mut self,id:String,revision:musebench_core::protocol::Revision,document_revision:Option<u64>,cursor:Option<String>,paragraph_cursor:Option<String>,deadline:Instant)->Result<Option<WorkPreview>,HostError>{
        if self.late_work.is_some(){return Ok(None);}
        let mut params=json!({"operation":"open-native","itemId":id,"libraryRevision":revision,"documentRevision":document_revision});if let Some(cursor)=cursor.as_ref(){if cursor.is_empty()||cursor.len()>100{return Err(HostError::Rejected);}params["cursor"]=json!(cursor);}if let Some(cursor)=paragraph_cursor.as_ref(){if cursor.is_empty()||cursor.len()>100||params.get("cursor").is_some(){return Err(HostError::Rejected);}params["paragraphCursor"]=json!(cursor);}
        let Some(result)=self.selected_work_preview(params,&id,revision,document_revision,deadline)? else{return Ok(None)};
        let Ok(preview)=serde_json::from_value::<WorkPreview>(result) else{return Ok(None)};
        if preview.editable_paragraphs.len()>10||preview.editable_paragraphs.iter().any(|p|!musebench_core::protocol::valid_identifier(&p.block_id)||p.text.len()>4000||p.position==0||p.position>5000||p.text.chars().any(|c|c.is_control()))||preview.previous_paragraph_cursor.as_ref().is_some_and(|c|c.is_empty()||c.len()>100)||preview.next_paragraph_cursor.as_ref().is_some_and(|c|c.is_empty()||c.len()>100)||preview.item_id!=id||preview.library_revision!=revision||preview.document_revision!=document_revision||preview.text.as_ref().is_some_and(|text|text.len()>50000)||preview.notice.len()>300||preview.page_index.is_some_and(|n|n==0||n>1024)||preview.previous_cursor.as_ref().is_some_and(|c|c.is_empty()||c.len()>100)||preview.next_cursor.as_ref().is_some_and(|c|c.is_empty()||c.len()>100)||cursor.is_some()&&preview.page_index.is_none()&&preview.slide_index.is_none()||preview.page_index.is_none()&&(preview.previous_cursor.is_some()||preview.next_cursor.is_some())||match (preview.slide_id.as_ref(),preview.slide_index,preview.slide_total) { (None,None,None)=>preview.slide_mode.is_some()||preview.toggle_slide_mode_cursor.is_some()||preview.previous_slide_cursor.is_some()||preview.next_slide_cursor.is_some(), (Some(id),Some(index),Some(total))=>!matches!(preview.slide_mode.as_deref(),Some("content"|"notes"))||preview.toggle_slide_mode_cursor.as_ref().is_none_or(|c|c.is_empty()||c.len()>100)||id.is_empty()||id.len()>512||id.chars().any(|c|c.is_control())||total==0||total>500||index==0||index>total||preview.previous_slide_cursor.is_some()!=(index>1)||preview.next_slide_cursor.is_some()!=(index<total)||preview.previous_slide_cursor.as_ref().is_some_and(|c|c.is_empty()||c.len()>100)||preview.next_slide_cursor.as_ref().is_some_and(|c|c.is_empty()||c.len()>100), _=>true }{return Ok(None);}
        Ok(Some(preview))
    }
    fn call(&mut self,operation:OrdinaryCodeOperation,deadline:Instant,reviewed:Option<&OrdinaryCodeShelf>)->Result<OrdinaryCodeResponse,HostError>{
        self.call_owned(operation, deadline, reviewed, Authority::Standard)
    }
    fn call_owned(&mut self, operation:OrdinaryCodeOperation, deadline:Instant, reviewed:Option<&OrdinaryCodeShelf>,
        authority:Authority<'_>)->Result<OrdinaryCodeResponse,HostError>{
        let private_kind=authority.wrapper(operation.method())?;
        self.diagnostic.method=Some(operation.method());self.diagnostic.stage="call.sequence";self.sequence=self.sequence.checked_add(1).ok_or(HostError::UnknownOutcome)?;
        self.diagnostic.stage="call.request-build";let request=OrdinaryCodeRequest::new(self.generation.clone(),format!("ordinary-{}",self.sequence),operation).map_err(|_|HostError::Rejected)?;
        self.diagnostic.stage="call.request-scope";request.validate_for_scope(&self.generation,ORDINARY_CODE_SCOPE).map_err(|_|HostError::Rejected)?;
        self.diagnostic.stage="call.encode";
        let native_reader=private_kind.or_else(|| self.history_reader_kind(&request));
        let frame = Zeroizing::new(if let Some(kind)=native_reader {
            encode_frame(&json!({"kind":kind,"request":request}))?
        } else { encode_frame(&request)? });
        self.diagnostic.stage="call.write";self.worker.write_frame(&frame,deadline).map_err(|_|HostError::UnknownOutcome)?;
        let raw=self.receive(deadline)?;
        let mut catalog=None;
        let mut exec=None;
        let raw=match authority {
            Authority::QueuedPlan(cancel,head)=>{let (frame,value)=self.finish_plan(&request,cancel,raw,deadline,Some(head),ComposerTurn::Plan)?;exec=value;frame},
            Authority::Composer(cancel,kind)=>{let (frame,value)=self.finish_plan(&request,cancel,raw,deadline,None,kind)?;exec=value;frame},
            Authority::Standard=>self.finish_history_read(&request,native_reader,raw,deadline)?,
            Authority::Catalog(image)=>{let (frame,value)=self.finish_catalog_read(&request,image,raw,deadline)?;catalog=value;frame},
            owner=>{let (frame,value)=self.finish_exec_read(&request,owner,raw,deadline)?;exec=value;frame},
        };
        self.diagnostic.stage="call.response-decode";let original=OrdinaryCodeResponse::from_value(raw.clone()).map_err(|_|HostError::UnknownOutcome)?;
        self.diagnostic.stage="call.response-scope";original.validate_for_scope(&self.generation,ORDINARY_CODE_SCOPE).map_err(|_|HostError::UnknownOutcome)?;
        self.diagnostic.stage="call.response-correlation";if original.request_id!=request.request_id || original.method!=request.operation.method() {return Err(HostError::UnknownOutcome);}
        let mut response=if !matches!(request.operation.method(), OrdinaryCodeMethod::MessageTextRead | OrdinaryCodeMethod::CodeImportPrepare | OrdinaryCodeMethod::CodeImportConfirm) && original.error.is_none() {
            self.hydrate(raw,deadline)?
        } else { original };
        self.diagnostic.stage="call.response-binding";if !bound(&request,&response,reviewed,catalog.as_ref(),exec.as_ref()) {return Err(HostError::UnknownOutcome);}
        self.diagnostic.stage="call.mutation-outcome";if response.result.as_ref().and_then(|v|v.mutation_identity()).is_some_and(|v|matches!(v.outcome,OrdinaryCodeOutcome::Unknown)){return Err(HostError::UnknownOutcome);}
        self.exec_sessions.commit(&self.worker,exec,&response)?;
        self.exec_sessions.check_status(&self.worker,&request,&mut response)?;
        self.remember_message_bodies(&request,&response);
        self.diagnostic.stage="call.complete";Ok(response)
    }
}
fn decode_work_page(raw:&Value,request_id:&str,generation:&str)->Result<Option<WorkPage>,HostError> {
    let object=raw.as_object().ok_or(HostError::UnknownOutcome)?;
    if raw["protocol"]!=1 || raw["kind"]!="ordinary-work-response" || raw["generation"]!=generation || raw["requestId"]!=request_id {return Err(HostError::UnknownOutcome);}
    if object.len()!=5 || raw.get("error").is_some() {return Ok(None);}
    let Ok(page)=serde_json::from_value::<musebench_core::work_protocol::WorkLibraryPage>(raw["result"].clone()) else{return Ok(None);};
    if page.items.len()>50 || page.next_cursor.as_ref().is_some_and(|cursor|cursor.is_empty()||cursor.len()>4096){return Ok(None);}
    let mut items=Vec::with_capacity(page.items.len());let mut ids=std::collections::BTreeSet::new();
    for value in page.items {let Ok(item)=serde_json::from_value::<WorkItemSummary>(value) else{return Ok(None);};
        if !musebench_core::protocol::valid_identifier(&item.id)||!ids.insert(item.id.clone())||item.title.encode_utf16().count()>240||item.kind.len()>32||item.team.len()>32||item.created_at.len()>100||item.updated_at.len()>100 {return Ok(None);}items.push(item);}
    Ok(Some(WorkPage {revision:page.revision,items,next_cursor:page.next_cursor}))
}
// C0 checks correlation on the original typed request and refuses opaque data
// where the desktop has not yet hydrated and rebound the referenced body.
fn search_row_owner_matches(row: &Value) -> bool {
    let Some(id) = row["id"].as_str().filter(|s| musebench_core::protocol::valid_identifier(s)) else { return false };
    if row["imported"].is_object() {
        // The original imported-chat store uses an empty project ID.
        return id.strip_prefix("import:").is_some_and(musebench_core::protocol::valid_identifier)
            && row["projectId"].as_str() == Some("");
    }
    row["projectId"].as_str().is_none_or(musebench_core::protocol::valid_identifier)
}

#[cfg(test)]
#[test]
fn imported_search_row_has_no_native_project_owner() {
    let mut row=json!({"id":"import:sample","projectId":"","imported":{"format":"chatgpt"}});
    assert!(search_row_owner_matches(&row));
    row["projectId"]=json!("native-project");
    assert!(!search_row_owner_matches(&row));
    row["imported"]=Value::Null;
    assert!(search_row_owner_matches(&row));
    row["projectId"]=json!("");
    assert!(!search_row_owner_matches(&row));
}

fn discovery_source_bound(row: &OrdinaryCodeDiscoverySource) -> bool {
    if row.eligible || row.auth_eligible == Some(true) || row.auth_binding_revision.is_some()
        || row.auth.status.is_some() || row.auth.reason.is_some() {
        return false;
    }
    if row.id == format!("global:{}", row.name) {
        return true;
    }
    let Some((plugin, source)) = row.id.strip_prefix("plugin:").and_then(|id| id.split_once(':')) else {
        return false;
    };
    let safe = |s: &str| !s.is_empty() && s.len() <= 100 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b));
    safe(plugin) && safe(source) && (row.name == format!("{plugin} / {source}")
        || source == "unknown" && row.name == format!("{plugin} / Unknown MCP declaration"))
}

#[cfg(test)]
#[test]
fn discovery_source_binding_accepts_absent_auth_and_rejects_reported_auth() {
    let raw = json!({"id":"global:sample","name":"sample","revision":"1","eligible":false,"auth":{}});
    let mut row: OrdinaryCodeDiscoverySource = serde_json::from_value(raw).unwrap();
    assert!(discovery_source_bound(&row));
    row.auth.status = Some("connected".into());
    assert!(!discovery_source_bound(&row));
    row.auth.status = None;
    row.auth.reason = Some("account selected".into());
    assert!(!discovery_source_bound(&row));
}

fn bound(request:&OrdinaryCodeRequest,response:&OrdinaryCodeResponse,reviewed:Option<&OrdinaryCodeShelf>,catalog:Option<&Value>,exec:Option<&exec_runtime::Transition>)->bool {
    if response.error.is_some(){return true;}
    let Ok(r)=serde_json::to_value(response) else{return false;}; let Ok(q)=serde_json::to_value(request) else{return false;};
    let result=&r["result"];let p=&q["params"];
    if let Some(identity)=response.result.as_ref().and_then(|v|v.mutation_identity()) {
        if identity.operation_id!=request.request_id || identity.method!=request.operation.method(){return false;}
        let target=if matches!(request.operation.method(),OrdinaryCodeMethod::CodePromptsPark|OrdinaryCodeMethod::CodePromptsRestore|OrdinaryCodeMethod::CodePromptsRemove){json!({"projectId":p["projectId"],"taskId":p["taskId"]})}else{p.get("target").or_else(||p.get("owner")).cloned().unwrap_or(Value::Null)};
        if serde_json::to_value(identity.target).ok()!=Some(target){return false;}
        match identity.outcome {OrdinaryCodeOutcome::Applied if !identity.has_value||identity.has_error=>return false, OrdinaryCodeOutcome::Rejected|OrdinaryCodeOutcome::Unknown if identity.has_value||!identity.has_error=>return false,_=>{}}
        if matches!(identity.outcome,OrdinaryCodeOutcome::Applied){let v=&result["value"]; if v["kind"]=="contentRef" {return false;} return match request.operation.method(){OrdinaryCodeMethod::CodeRuntimeConnect|OrdinaryCodeMethod::CodeRuntimeDisconnect=>exec_runtime::bound(response,exec),OrdinaryCodeMethod::CodeRuntimeModels=>model_catalog::catalog_receipt_matches(response,catalog),OrdinaryCodeMethod::CodeQueueSend=>matches!(exec,Some(exec_runtime::Transition::Plan(proof)) if proof.binds(response)),OrdinaryCodeMethod::CodeMessageSend if p["mode"]=="plan"=>matches!(exec,Some(exec_runtime::Transition::Plan(proof)) if proof.binds(response)),
        OrdinaryCodeMethod::CodeMessageSend=>v["acceptance"]=="local-journal" && v["taskId"]==p["target"]["taskId"] && v["messageId"].as_str().is_some_and(musebench_core::protocol::valid_identifier) && v["runId"].is_null() && v["receiptId"].is_null(),OrdinaryCodeMethod::CodeImageImport=>p["name"].as_str().is_some_and(|name|v["name"]==String::from_utf16_lossy(&name.encode_utf16().take(160).collect::<Vec<_>>()))&&v["id"].as_str().is_some_and(|s|s.len()==64&&s.bytes().all(|b|b.is_ascii_hexdigit()))&&matches!(v["mime"].as_str(),Some("image/png"|"image/webp"|"image/jpeg"))&&v["bytes"].as_u64().is_some_and(|bytes|(1..=8*1024*1024).contains(&bytes))&&v["annotation"].is_null(),OrdinaryCodeMethod::CodeImportPrepare|OrdinaryCodeMethod::CodeImportConfirm|OrdinaryCodeMethod::CodeImportDiscard=>conversation_import::mutation_result_bound(request,response),OrdinaryCodeMethod::CodeCheckRun|OrdinaryCodeMethod::CodeValidationRun|OrdinaryCodeMethod::CodeCheckCancel|OrdinaryCodeMethod::CodeWorkStop|OrdinaryCodeMethod::CodePreviewStart|OrdinaryCodeMethod::CodePreviewStop|OrdinaryCodeMethod::CodePreviewInspect|OrdinaryCodeMethod::CodeReviewAccept|OrdinaryCodeMethod::CodeActionsRun|OrdinaryCodeMethod::CodeWorktreeSetup|OrdinaryCodeMethod::CodeActionsSave|OrdinaryCodeMethod::CodeRuntimeOptions|OrdinaryCodeMethod::CodeGoalSet|OrdinaryCodeMethod::CodeGoalPause=>ordinary_execution_postimage(request.operation.method(),p,v),OrdinaryCodeMethod::CodeErrorClear=>v["cleared"]==true,OrdinaryCodeMethod::CodeTaskDelete=>v["taskId"]==p["id"]&&p["id"]==p["target"]["taskId"]&&v["deleted"]==true,OrdinaryCodeMethod::CodeActivityMark=>v["ids"]==p["ids"]&&v["read"]==p["read"],OrdinaryCodeMethod::CodeDraftTransfer=>v["draft"]["text"]==p["expected"]["text"]&&v["draft"]["mode"]==p["expected"]["mode"]&&v["draft"]["files"]==p["expected"]["files"]&&v["draft"]["images"]==p["expected"]["images"]&&v["draft"]["annotations"]==p["expected"]["annotations"], OrdinaryCodeMethod::CodeContextHandoff=>v["sourceTaskId"]==p["sourceTaskId"]&&v["targetTaskId"]==p["targetTaskId"]&&v["requestId"]==p["id"]&&v["queuedId"].as_str().is_some_and(musebench_core::protocol::valid_identifier), OrdinaryCodeMethod::CodeContextRecentPrepare=>v["taskId"]==p["taskId"]&&v["prepared"]["taskId"]==p["taskId"]&&v["prepared"]["projectId"]==p["projectId"]&&v["prepared"]["count"]==p["count"], OrdinaryCodeMethod::CodeContextRecentStage=>v["taskId"]==p["taskId"]&&v["digest"]==p["digest"], OrdinaryCodeMethod::CodeContextRecentRemove=>v["taskId"]==p["taskId"]&&v["stagedDigest"].is_null(), OrdinaryCodeMethod::CodeContextRecentPreference=>v["taskId"]==p["taskId"]&&v["enabled"]==p["enabled"], OrdinaryCodeMethod::CodeLessonPropose=>v["projectId"]==p["projectId"]&&v["lessonId"].as_str().is_some_and(musebench_core::protocol::valid_identifier)&&v["status"]=="proposed",OrdinaryCodeMethod::CodeLessonDecide=>v["projectId"]==p["projectId"]&&v["lessonId"]==p["id"]&&v["status"]==match p["decision"].as_str(){Some("accept")=>"accepted",Some("reject")=>"rejected",Some("revoke")=>"revoked",_=>return false},OrdinaryCodeMethod::CodeChatSide|OrdinaryCodeMethod::CodeQueueSide=>side_chat_postimage(p,v), OrdinaryCodeMethod::CodeChatFork=>linked_chat_postimage(p,v,"fork"), OrdinaryCodeMethod::CodeSessionRecover=>p["choice"]=="fresh"&&v["choice"]=="fresh"&&v["taskId"]==p["target"]["taskId"]&&v["sessionId"].is_null(), OrdinaryCodeMethod::CodeWorkflowSave=>v["workflowId"]==p["workflow"]["id"], OrdinaryCodeMethod::CodeWorkflowDelete=>v["workflowId"]==p["id"]&&v["deleted"]==true, OrdinaryCodeMethod::CodeWorkflowQueue=>v["taskId"]==p["target"]["taskId"]&&v["taskId"]==p["taskId"]&&v["workflowId"]==p["workflowId"]&&v["requestId"]==p["id"]&&v["digest"].as_str().is_some_and(|h|h.len()==64&&h.bytes().all(|b|b.is_ascii_digit()||(b'a'..=b'f').contains(&b)))&&v["queuedIds"].as_array().is_some_and(|ids|!ids.is_empty()&&ids.len()<=4&&ids.iter().all(|id|id.as_str().is_some_and(musebench_core::protocol::valid_identifier))), OrdinaryCodeMethod::CodeValidationSave=>v["projectId"]==p["projectId"]&&v["scripts"]==p["scripts"], OrdinaryCodeMethod::CodeRefresh=>if p["target"]["taskId"].is_string(){v["taskId"]==p["target"]["taskId"]&&v["revision"].is_string()}else{v["projectId"]==p["target"]["projectId"]}, OrdinaryCodeMethod::CodeSidebarMove=>v["id"]==p["id"]&&v["kind"]==p["kind"]&&v["section"]==p["section"]&&(p["kind"]!="chat"||v["projectId"]==p["projectId"]), OrdinaryCodeMethod::CodeProjectOpen=>v["projectId"].as_str().is_some_and(musebench_core::protocol::valid_identifier), OrdinaryCodeMethod::CodeReviewerIntegrate=>v["reviewerTaskId"]==p["taskId"]&&v["taskId"].as_str().is_some_and(musebench_core::protocol::valid_identifier)&&v["sourceRevision"].as_str().is_some_and(|v|!v.is_empty()), OrdinaryCodeMethod::CodeReviewMark=>v["taskId"]==p["taskId"]&&v["runId"]==p["runId"]&&v["revision"]==p["revision"]&&v["path"]==p["path"]&&v["reviewed"]==p["reviewed"], OrdinaryCodeMethod::CodeImportRemove=>v["id"]==p["id"] && v["removed"]==true, OrdinaryCodeMethod::CodeWorktreeCreate|OrdinaryCodeMethod::CodeWorktreeRecover=>p["projectId"]==p["target"]["projectId"]&&v["branch"]==p["branch"]&&v["status"]=="ready"&&v["worktreeId"].as_str().is_some_and(musebench_core::protocol::valid_identifier)&&v["projectId"].as_str().is_some_and(musebench_core::protocol::valid_identifier), OrdinaryCodeMethod::CodeWorktreeArchive=>p["projectId"]==p["target"]["projectId"]&&v["projectId"]==p["projectId"]&&v["worktreeId"]==p["id"]&&v["status"]=="archived", OrdinaryCodeMethod::CodeWorktreeRestore=>p["projectId"]==p["target"]["projectId"] && v["projectId"]==p["projectId"] && v["worktreeId"]==p["id"] && v["status"]=="ready" && v["branch"].as_str().is_some_and(|branch|!branch.is_empty()), OrdinaryCodeMethod::CodeWorktreeOpen=>p["projectId"]==p["target"]["projectId"] && v["worktreeId"]==p["id"] && v["projectId"].as_str().is_some_and(musebench_core::protocol::valid_identifier) && v["branch"].as_str().is_some_and(|branch|!branch.is_empty()), OrdinaryCodeMethod::CodeProjectSelect=>v["projectId"]==p["id"], OrdinaryCodeMethod::CodeTaskSelect=>v["taskId"]==p["id"] && p.get("searchProjectId").is_none_or(|project|v["projectId"]==*project), OrdinaryCodeMethod::CodeProjectCreate=>v["projectId"].as_str().is_some_and(musebench_core::protocol::valid_identifier), OrdinaryCodeMethod::CodeTaskCreate=>v["projectId"]==p["target"]["projectId"] && v["taskId"].as_str().is_some_and(musebench_core::protocol::valid_identifier) && v["taskId"]!=p["target"]["taskId"], OrdinaryCodeMethod::CodeTaskRename|OrdinaryCodeMethod::CodeTaskFlags=>selected_chat_postimage(request.operation.method(),p,v), OrdinaryCodeMethod::CodeInstructionsSet=>p["projectId"]==p["target"]["projectId"] && v["projectId"]==p["projectId"] && v["text"]==p["text"], OrdinaryCodeMethod::CodePlanApprove=>v["taskId"]==p["target"]["taskId"] && v["approved"]==true && v["revision"].is_string(), OrdinaryCodeMethod::CodePlanUpdate=>v["taskId"]==p["target"]["taskId"] && v["plan"]==p["plan"] && v["criteria"]==p["criteria"] && v["approved"]==false, OrdinaryCodeMethod::CodeMemoriesSet=>v["text"]==p["text"], OrdinaryCodeMethod::CodeQueueAdd|OrdinaryCodeMethod::CodeQueueEnabled|OrdinaryCodeMethod::CodeQueueMove|OrdinaryCodeMethod::CodeQueueBeginEdit|OrdinaryCodeMethod::CodeQueueEdit|OrdinaryCodeMethod::CodeQueueRemove|OrdinaryCodeMethod::CodeQueuePause=>queue_postimage(request.operation.method(),p,v), OrdinaryCodeMethod::CodeDraftSave=>v["owner"]==p["owner"] && draft_matches(&v["draft"],p), OrdinaryCodeMethod::CodePromptsPark|OrdinaryCodeMethod::CodePromptsRestore|OrdinaryCodeMethod::CodePromptsRemove=>reviewed.is_some_and(|before|prompt_postimage(request.operation.method(),p,v,before)), _=>false};}
        return true;
    }
    match request.operation.method(){
        OrdinaryCodeMethod::Hello|OrdinaryCodeMethod::Shutdown|OrdinaryCodeMethod::CodeSnapshot|OrdinaryCodeMethod::CodeProjectsPage=>true,
        OrdinaryCodeMethod::CodeActivityRead=>result["items"].as_array().is_some_and(|rows|rows.iter().all(|r|r["id"].as_str().is_some_and(musebench_core::protocol::valid_identifier)&&r["taskId"].as_str().is_some_and(musebench_core::protocol::valid_identifier))),
        OrdinaryCodeMethod::CodeTasksPage=>result["items"].as_array().is_some_and(|items|items.iter().all(|row|row["kind"]!="contentRef" && (p.get("projectId").is_none()||row["projectId"]==p["projectId"]) && (p["includeArchived"]==true||row["archived"]!=true))),
        OrdinaryCodeMethod::CodeTaskRead=>result["target"]==p["target"]&&result["section"]==p["section"],
        OrdinaryCodeMethod::CodeReviewFilePage=>result["path"]==p["path"]&&result["revision"]==p["revision"],
        OrdinaryCodeMethod::CodeReviewDiff=>result["path"]==p["path"]&&result["beforeHash"]==p["beforeHash"]&&result["afterHash"]==p["afterHash"],
        OrdinaryCodeMethod::CodeContextInspect=>source_context_bound(p,&result),
        OrdinaryCodeMethod::CodeDiscoveryInspect => {
            matches!((&request.operation, &response.result),
                (OrdinaryCodeOperation::CodeDiscoveryInspect(input), Some(OrdinaryCodeResult::CodeDiscoveryInspect(OrdinaryCodeData::Inline(catalog))))
                    if catalog.owner_id == input.task_id && matches!(&catalog.rows, OrdinaryCodeData::Inline(rows) if rows.len() <= 100 && rows.iter().all(discovery_source_bound)))
        }
        OrdinaryCodeMethod::CodeSourceNavigate=>source_navigation_bound(p,&result),
        OrdinaryCodeMethod::CodeOutputRead=>captured_output_bound(p,&result),
        OrdinaryCodeMethod::CodeReviewCheckpoint=>result["revision"].is_string()&&result["files"].as_array().is_some_and(|files|files.iter().all(|file|file["checkpointId"]==p["id"]&&file["revision"]==result["revision"])),
        OrdinaryCodeMethod::CodeReviewRun=>result["taskId"]==p["taskId"]&&result["runId"]==p["runId"],
        OrdinaryCodeMethod::CodeReviewFile=>result["taskId"]==p["taskId"]&&result["scope"]==p["scope"]&&result["runId"]==p["runId"],
        OrdinaryCodeMethod::CodeReviewFeedback=>result["taskId"]==p["taskId"]&&result["runId"]==p["runId"]&&result["revision"]==p["revision"]&&result["path"]==p["path"]&&result["text"].as_str().is_some_and(|text|!text.is_empty()&&text.encode_utf16().count()<=6000),
        OrdinaryCodeMethod::StateAck=>result["acknowledgedRevision"]==p["revision"],
        OrdinaryCodeMethod::CodePromptsRead=>result["kind"]!="contentRef",
        OrdinaryCodeMethod::CodeHistoryFind => history_find_bound(result, p),
        OrdinaryCodeMethod::CodeChatsSearch => result["items"].as_array().is_some_and(|rows|rows.len()<=100 && rows.iter().all(search_row_owner_matches)),
        OrdinaryCodeMethod::CodeWorktreesRead => result["items"].as_array().is_some_and(|rows|rows.len()<=100 && rows.iter().all(|row|row["id"].as_str().is_some_and(musebench_core::protocol::valid_identifier))),
        OrdinaryCodeMethod::CodeImageRead => result["kind"]=="imageChunk"
            && result["imageId"]==p["image"]["id"] && result["mime"]==p["image"]["mime"]
            && result["totalBytes"]==p["image"]["bytes"]
            && result["base64"].as_str().is_some_and(|s| !s.is_empty() && s.len()<=65_536usize.div_ceil(3)*4)
            && result["hash"].as_str().is_some_and(|s| s.len()==64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            && (result["nextCursor"].is_null() || result["nextCursor"].as_str().is_some_and(|s| !s.is_empty() && s.len()<=4096 && Some(s)!=p["cursor"].as_str())),
        OrdinaryCodeMethod::CodeImportRead | OrdinaryCodeMethod::CodeImportSearch => conversation_import::preview_result_bound(request, response),
        OrdinaryCodeMethod::HistoryRead=>result["messages"].is_array(),
        OrdinaryCodeMethod::MessageTextRead=>if p["bodyRef"].as_str().is_some_and(|s|s.starts_with("code-content:")){result["kind"]=="contentChunk"&&result["bodyRef"]==p["bodyRef"]}else{result["text"].is_string()&&result["recordRevision"].is_string()},
        // Content references and history ownership require their dedicated binding.
        _=>false,
    }
}
// The ordinary lane accepts exactly one flag on the selected chat.
fn selected_chat_request(method:OrdinaryCodeMethod,p:&Value)->bool {
    let Some(id)=p["id"].as_str() else{return false;};
    if !musebench_core::protocol::valid_identifier(id)||p["target"]["taskId"]!=id{return false;}
    match method {
        OrdinaryCodeMethod::CodeTaskRename=>p["title"].as_str().is_some_and(|title|!title.is_empty()&&title.trim_matches(js_space)==title&&title.encode_utf16().count()<=100),
        OrdinaryCodeMethod::CodeTaskFlags=>(p["pinned"].is_boolean()&&p.get("archived").is_none())||(p["archived"].is_boolean()&&p.get("pinned").is_none()),
        _=>false,
    }
}
fn js_space(c:char)->bool { matches!(c,'\u{0009}'..='\u{000d}'|'\u{0020}'|'\u{00a0}'|'\u{1680}'|'\u{2000}'..='\u{200a}'|'\u{2028}'|'\u{2029}'|'\u{202f}'|'\u{205f}'|'\u{3000}'|'\u{feff}') }
fn source_context_bound(p:&Value,v:&Value)->bool {
    if p.get("annotations").is_some() {
        let Some(files)=p["files"].as_array() else{return false;};
        let Some(rows)=v["attachments"].as_array() else{return false;};
        let Some(prompt)=v["prompt"].as_str() else{return false;};
        let Some(text)=p["text"].as_str() else{return false;};
        return p["annotations"].is_array() && files.len()<=8 && rows.len()==files.len()
            && files.iter().all(|file|rows.iter().filter(|row|row["path"]==file["path"]&&row["hash"]==file["hash"]&&row["text"].is_string()).count()==1)
            && prompt.encode_utf16().count()<=64000 && v["characters"].as_u64()==Some(prompt.encode_utf16().count() as u64)
            && prompt.contains(&format!("Current request:\n{text}"));
    }
    p["text"]==""&&p["files"].as_array().is_some_and(|files|files.len()==1&&v["attachments"].as_array().is_some_and(|rows|rows.len()==1&&rows[0]["path"]==files[0]["path"]&&rows[0]["hash"]==files[0]["hash"]&&rows[0]["text"].as_str().is_some_and(|t|t.len()<=12000)))
}
fn source_navigation_bound(p:&Value,v:&Value)->bool {
    ["path","operation","line","column"].iter().all(|k|v[*k]==p[*k])
        &&v["snapshot"].as_str().is_some_and(|h|h.len()==64&&h.bytes().all(|b|b.is_ascii_digit()||(b'a'..=b'f').contains(&b)))
        &&v["scope"]["config"]=="fixed-no-project-config"&&v["scope"]["standardLibrary"]==false
        &&v["engine"].as_str().is_some_and(|s|s.starts_with("typescript-"))
}
fn captured_output_bound(p:&Value,v:&Value)->bool {
    let Some(items)=v["items"].as_array()else{return false;};if items.len()>32{return false;}
    if p.get("id").is_none(){return v["selected"].is_null();}
    let selected=&v["selected"];let Some(text)=selected["text"].as_str()else{return false;};
    let(Some(offset),Some(length))=(selected["offset"].as_u64(),selected["length"].as_u64())else{return false;};
    selected["id"]==p["id"]&&text.len()<=8192&&length<=1048576&&offset.checked_add(text.encode_utf16().count()as u64).is_some_and(|end|end<=length)
        &&items.iter().any(|row|["id","label","status","received","length","captureTruncated","sourceTruncated"].iter().all(|k|row[*k]==selected[*k]))
        &&(selected["match"].is_null()||p["query"].as_str().is_some_and(|q|!q.is_empty())&&selected["match"]["offset"].as_u64().zip(selected["match"]["length"].as_u64()).is_some_and(|(start,len)|len>0&&start>=offset&&start.checked_add(len).is_some_and(|end|end<=offset+text.encode_utf16().count()as u64)))
}
fn side_chat_postimage(p:&Value,v:&Value)->bool { linked_chat_postimage(p,v,"side") }
fn linked_chat_postimage(p:&Value,v:&Value,relation:&str)->bool {
    p["target"]["taskId"]==p["taskId"] && v["projectId"]==p["target"]["projectId"]
        && v["sourceTaskId"]==p["taskId"] && v["relation"]==relation
        && v["taskId"].as_str().is_some_and(musebench_core::protocol::valid_identifier)
        && v["taskId"]!=p["taskId"]
}
fn queue_postimage(method:OrdinaryCodeMethod,p:&Value,v:&Value)->bool {
    if p["target"]["taskId"].as_str().is_none()||v["taskId"]!=p["target"]["taskId"] {return false;}
    if method==OrdinaryCodeMethod::CodeQueuePause {return v["paused"]==true;}
    if method==OrdinaryCodeMethod::CodeQueueEnabled {return p["taskId"]==p["target"]["taskId"]&&v["enabled"]==p["enabled"];}
    if method==OrdinaryCodeMethod::CodeQueueAdd {return v["queuedId"].as_str().is_some_and(musebench_core::protocol::valid_identifier)&&v["revision"]==0&&p["text"].as_str().is_some_and(|t|!t.trim().is_empty())&&["files","images","annotations","runOptions"].iter().all(|k|p.get(*k).is_none());}
    if p["taskId"]!=p["target"]["taskId"]||v["queuedId"]!=p["id"] {return false;}
    match method {
        OrdinaryCodeMethod::CodeQueueMove=>v["beforeId"]==p["beforeId"],
        OrdinaryCodeMethod::CodeQueueBeginEdit=>v["paused"]==true&&p["expectedRevision"].as_u64().is_some(),
        OrdinaryCodeMethod::CodeQueueRemove=>v["removed"]==true&&p["expectedRevision"].as_u64().is_some(),
        OrdinaryCodeMethod::CodeQueueEdit=>p["expectedRevision"].as_u64().is_some_and(|r|r<9007199254740991&&v["revision"].as_u64()==Some(r+1))&&p.get("annotations").is_none(),
        _=>false,
    }
}
fn ordinary_execution_permitted(method:OrdinaryCodeMethod)->bool {
    matches!(method,OrdinaryCodeMethod::CodeCheckRun|OrdinaryCodeMethod::CodeValidationRun|OrdinaryCodeMethod::CodeCheckCancel|OrdinaryCodeMethod::CodeWorkStop|OrdinaryCodeMethod::CodePreviewStart|OrdinaryCodeMethod::CodePreviewStop|OrdinaryCodeMethod::CodeReviewAccept|OrdinaryCodeMethod::CodeActionsRun|OrdinaryCodeMethod::CodeWorktreeSetup)
}
// Bind only fields the original controller actually places in each applied receipt.
// The envelope has already bound the original request, target and method.
fn ordinary_execution_postimage(method:OrdinaryCodeMethod,p:&Value,v:&Value)->bool {
    let task=p["target"]["taskId"].as_str().filter(|s|musebench_core::protocol::valid_identifier(s));
    let project=p["target"]["projectId"].as_str().filter(|s|musebench_core::protocol::valid_identifier(s));
    let (Some(task),Some(project))=(task,project) else{return false};
    let matching_task=||v["taskId"].as_str()==Some(task);
    let check_id=||v["checkId"].as_str().is_some_and(musebench_core::protocol::valid_identifier);
    let revision=||v["revision"].as_str().is_some_and(|s|!s.is_empty()&&s.len()<=4096);
    let check_status=||matches!(v["status"].as_str(),Some("running"|"passed"|"failed"|"cancelled"));
    match method {
        OrdinaryCodeMethod::CodeCheckRun=>matching_task()&&check_id()&&revision()&&check_status()&&p["script"].as_str().is_some_and(|s|!s.is_empty()),
        OrdinaryCodeMethod::CodeValidationRun=>matching_task()&&check_id()&&revision()&&v["status"]=="running",
        OrdinaryCodeMethod::CodeWorkStop => matching_task() && p["taskId"].as_str()==Some(task)
            && p["id"].as_str().is_some_and(|id|id.starts_with("check:") && id.len()>6)
            && p["controlId"].as_str().is_some_and(|id|id.len()==64 && id.bytes().all(|b|b.is_ascii_hexdigit()))
            && v["id"]==p["id"] && v["controlId"]==p["controlId"] && v["stopped"]==true,
        OrdinaryCodeMethod::CodeCheckCancel=>matching_task()&&check_id()&&v["status"]=="cancelled",
        OrdinaryCodeMethod::CodePreviewStart=>matching_task()&&v["script"]==p["script"]&&p["script"].as_str().is_some_and(|s|!s.is_empty())&&matches!(v["status"].as_str(),Some("starting"|"running")),
        OrdinaryCodeMethod::CodePreviewStop=>matching_task()&&v["stopped"]==true,
        OrdinaryCodeMethod::CodePreviewInspect=>matching_task()&&v["revision"]==p["revision"]&&revision()&&v["inspected"]==true,
        OrdinaryCodeMethod::CodeReviewAccept=>matching_task()&&v["revision"]==p["revision"]&&revision()&&v["checkpointId"].as_str().is_some_and(musebench_core::protocol::valid_identifier),
        OrdinaryCodeMethod::CodeActionsRun=>matching_task()&&p["projectId"].as_str()==Some(project)&&p["taskId"].as_str()==Some(task)&&check_id()&&v["actionId"]==p["actionId"]&&v["definitionRevision"]==p["revision"]&&p["revision"].as_str().is_some_and(|s|!s.is_empty())&&check_status(),
        OrdinaryCodeMethod::CodeWorktreeSetup=>matching_task()&&p["projectId"].as_str()==Some(project)&&p["script"].as_str().is_some_and(|s|!s.is_empty())&&check_id()&&revision()&&check_status(),
        OrdinaryCodeMethod::CodeActionsSave=>p["projectId"].as_str()==Some(project)&&p["taskId"].as_str()==Some(task)&&v["actionId"]==p["definition"]["id"]&&v["actionId"].as_str().is_some_and(musebench_core::protocol::valid_identifier)&&revision(),
        OrdinaryCodeMethod::CodeRuntimeOptions=>matching_task()&&p["runOptions"].as_object().is_some_and(|options|!options.is_empty()&&options.iter().all(|(key,value)|v["runOptions"].get(key)==Some(value))),
        OrdinaryCodeMethod::CodeGoalSet=>matching_task()&&p["objective"].as_str().is_some_and(|objective|v["objective"]==objective.trim())&&v["status"]==p["status"],
        OrdinaryCodeMethod::CodeGoalPause=>matching_task()&&v["armed"]==false,
        _=>false,
    }
}
fn selected_chat_postimage(method:OrdinaryCodeMethod,p:&Value,v:&Value)->bool {
    if !selected_chat_request(method,p)||v["taskId"]!=p["id"]{return false;}
    match method {
        OrdinaryCodeMethod::CodeTaskRename=>v["title"]==p["title"],
        OrdinaryCodeMethod::CodeTaskFlags=>if p["archived"].is_boolean(){v["archived"]==p["archived"]&&v["pinned"]==false}else{v["pinned"]==p["pinned"]&&v["archived"]==false},
        _=>false,
    }
}
// Compare exact reviewed payloads and opaque handles, independent of row order.
fn prompt_postimage(
    method: OrdinaryCodeMethod,
    p: &Value,
    after: &Value,
    before: &OrdinaryCodeShelf,
) -> bool {
    let Ok(before) = serde_json::to_value(before) else {
        return false;
    };
    let (Ok(old_revision), Ok(new_revision)) = (
        serde_json::from_value::<musebench_core::protocol::Revision>(
            before["draftRevision"].clone(),
        ),
        serde_json::from_value::<musebench_core::protocol::Revision>(
            after["draftRevision"].clone(),
        ),
    ) else {
        return false;
    };
    if new_revision < old_revision {
        return false;
    }
    let (Some(old), Some(new)) = (before["entries"].as_array(), after["entries"].as_array()) else {
        return false;
    };
    if old.len() > 20 || new.len() > 20 {
        return false;
    }
    let mut old_map = std::collections::BTreeMap::new();
    let mut new_map = std::collections::BTreeMap::new();
    for (rows, map) in [(old, &mut old_map), (new, &mut new_map)] {
        for row in rows {
            let Some(id) = row["id"]
                .as_str()
                .filter(|id| musebench_core::protocol::valid_identifier(id))
            else {
                return false;
            };
            if map.insert(id.to_owned(), row["draft"].clone()).is_some() {
                return false;
            }
        }
    }
    let selected = p["id"].as_str();
    let old_draft = &before["draft"];
    if method != OrdinaryCodeMethod::CodePromptsRemove
        && !same_prompt_draft(old_draft, &p["expected"])
    {
        return false;
    }
    let selected_draft = selected.and_then(|id| old_map.get(id)).cloned();
    match method {
        OrdinaryCodeMethod::CodePromptsPark => {
            if old_draft.is_null()
                || !after["draft"].is_null()
                || new_map.len() != old_map.len() + 1
            {
                return false;
            }
            old_map
                .iter()
                .all(|(id, draft)| new_map.get(id) == Some(draft))
                && new_map
                    .iter()
                    .filter(|(id, draft)| {
                        !old_map.contains_key(*id) && same_prompt_draft(draft, old_draft)
                    })
                    .count()
                    == 1
        }
        OrdinaryCodeMethod::CodePromptsRemove | OrdinaryCodeMethod::CodePromptsRestore => {
            let (Some(id), Some(selected_draft)) = (selected, selected_draft) else {
                return false;
            };
            if new_map.contains_key(id)
                || !old_map
                    .iter()
                    .filter(|(key, _)| key.as_str() != id)
                    .all(|(key, value)| new_map.get(key) == Some(value))
            {
                return false;
            }
            if method == OrdinaryCodeMethod::CodePromptsRemove {
                return same_prompt_draft(&after["draft"], old_draft)
                    && new_map.len() + 1 == old_map.len();
            }
            if !same_prompt_draft(&after["draft"], &selected_draft) {
                return false;
            }
            if old_draft.is_null() {
                new_map.len() + 1 == old_map.len()
            } else {
                new_map.len() == old_map.len()
                    && new_map
                        .iter()
                        .filter(|(key, draft)| {
                            !old_map.contains_key(*key) && same_prompt_draft(draft, old_draft)
                        })
                        .count()
                        == 1
            }
        }
        _ => false,
    }
}
fn same_prompt_draft(a: &Value, b: &Value) -> bool {
    fn payload(value: &Value) -> Option<Value> {
        if value.is_null() {
            return Some(json!({"text":"","mode":"chat","files":[],"images":[],"annotations":[]}));
        }
        let text = value["text"].as_str()?;
        let mode = value["mode"].as_str()?;
        let files = value["files"].as_array()?;
        let images = value["images"].as_array()?;
        let annotations = if value["annotations"].is_null() {
            vec![]
        } else {
            value["annotations"].as_array()?.clone()
        };
        Some(
            json!({"text":text,"mode":if text.is_empty()&&files.is_empty()&&images.is_empty()&&annotations.is_empty(){"chat"}else{mode},"files":files,"images":images,"annotations":annotations}),
        )
    }
    payload(a).zip(payload(b)).is_some_and(|(a, b)| a == b)
}
// Validate match coordinates against the returned excerpt in UTF-16 units.
fn history_find_bound(result: &Value, params: &Value) -> bool {
    let Some(query) = params["query"].as_str().filter(|s| !s.is_empty()) else {
        return false;
    };
    let Some(hit) = result.get("hit") else {
        return false;
    };
    if hit.is_null() {
        return result["coverage"].is_string() && result["wrapped"].is_boolean();
    }
    let (Some(offset), Some(start), Some(length), Some(excerpt)) = (
        hit["offset"].as_u64(),
        hit["excerptOffset"].as_u64(),
        hit["length"].as_u64(),
        hit["excerpt"].as_str(),
    ) else {
        return false;
    };
    let Some(relative) = offset
        .checked_sub(start)
        .and_then(|v| usize::try_from(v).ok())
    else {
        return false;
    };
    let Some(length) = usize::try_from(length).ok() else {
        return false;
    };
    hit["messageId"]
        .as_str()
        .is_some_and(musebench_core::protocol::valid_identifier)
        && matches!(hit["role"].as_str(), Some("user" | "assistant"))
        && musebench_core::history_find::LiteralQuery::new(query)
            .is_some_and(|q| q.matches_span(excerpt, relative, length))
        && result["coverage"].is_string()
        && result["wrapped"].is_boolean()
}
fn draft_matches(actual:&Value, params:&Value)->bool {
    if params["textOnly"]==true {
        if actual.is_null() {return params["text"]=="";}
        let Ok(draft)=serde_json::from_value::<OrdinaryCodeDraft>(actual.clone()) else{return false;};
        let Ok(value)=serde_json::to_value(draft) else{return false;};
        let Some(text)=params["text"].as_str() else{return false;};
        let visible=&value["text"];
        let text_matches=if visible.is_string(){visible==text}else{
            use sha2::{Digest,Sha256};
            visible["kind"]=="contentRef" && visible["encoding"]=="utf8" && visible["bytes"].as_u64()==Some(text.len() as u64) && visible["characters"].as_u64()==Some(text.encode_utf16().count() as u64) && visible["hash"]==format!("{:x}",Sha256::digest(text.as_bytes()))
        };
        return text_matches && value["mode"]==params["mode"];
    }
    if actual.is_null() { return params["text"]=="" && ["files","images","annotations"].iter().all(|key|params[*key].as_array().is_some_and(Vec::is_empty)); }
    let expected=json!({"text":params["text"],"mode":params["mode"],"files":params["files"],"images":params["images"],"annotations":params["annotations"]});
    let Ok(expected)=serde_json::from_value::<OrdinaryCodeDraft>(expected) else{return false;};
    let Ok(mut normalized)=serde_json::to_value(expected) else{return false;};
    let mut actual=actual.clone();
    if let Some(v)=normalized.as_object_mut(){v.remove("updatedAt");}else{return false;}
    if let Some(v)=actual.as_object_mut(){v.remove("updatedAt");}else{return false;}
    actual==normalized
}
fn run(worker:OrdinaryWorker,rx:Receiver<Command>,events:SyncSender<OrdinaryEvent>,stopped:SyncSender<bool>,speech:speech::SpeechLane){
    let generation=worker.generation().to_owned();let mut lane=Lane{personal_pins:Default::default(),exec_sessions:Default::default(),brand_browse:BrandBrowse::default(),history_bodies:Default::default(),spaces_library:ordinary_spaces::SpacesLibrary::Cold,sites_read:ordinary_sites::SitesReadBinding::default(),checkpoint_quarantine:None,held_project:None,diagnostic:ActorDiagnostic::default(),personal:None,personal_resources:None,render:None,worker,decoder:FrameDecoder::default(),queued:VecDeque::new(),generation,sequence:0,last_revision:None,events,speech,shutting_down:false,late_work:None,pending_work_ready:None};
    run_source(&mut lane,rx);
    eprintln!("ordinary-actor-terminal: command={} stage={} method={} frame={} request_sequence={} queued_frames={} late_work={} shutdown_requested={}",lane.diagnostic.command,lane.diagnostic.stage,lane.diagnostic.method.map(|method|method.as_str()).unwrap_or("none"),lane.diagnostic.frame,lane.sequence,lane.queued.len(),lane.late_work.is_some(),lane.shutting_down);
    if let Some(endpoint)=lane.personal.as_ref(){if !endpoint.is_retired(){endpoint.close();}}
    // This separate terminal channel cannot be crowded out by invalidations.
    // Even unknown source writes must retain a live path to exact Job cleanup.
    let result=lane.worker.stop_fenced(Instant::now()+TIMEOUT);
    if result.is_ok(){lane.held_project=None;lane.checkpoint_quarantine=None;}else if let Some(held)=lane.held_project.take(){std::mem::forget(held);}
    eprintln!("ordinary-stopped: process_cleanup={} persistence=not-attested-by-cleanup",result.is_ok());
    let _=stopped.try_send(result.is_ok());
    // One bounded quarantine remains on the dedicated owner thread while the
    // exact child Job is not yet attested stopped. No restore can be retried.
    while lane.checkpoint_quarantine.is_some() {
        if lane.worker.stop_fenced(Instant::now()+Duration::from_secs(2)).is_ok(){lane.checkpoint_quarantine=None;break;}
        std::thread::sleep(Duration::from_secs(1));
    }
}
fn run_source(lane:&mut Lane,rx:Receiver<Command>){
    lane.diagnostic.command="hello";lane.diagnostic.stage="hello.expected-result";
    let hello=OrdinaryCodeOperation::Hello(OrdinaryHelloParams{capabilities:vec![OrdinaryHelloParamsCapabilitiesItem::V0]});
    if !matches!(lane.call(hello,Instant::now()+TIMEOUT,None), Ok(OrdinaryCodeResponse { result:Some(OrdinaryCodeResult::Hello(_)), error:None, .. })){return;}
    let mut office_owner:Option<office_import::OfficeImportOwner>=None;let mut import_owner:Option<conversation_import::ImportOwner>=None;let mut appearance_read:Option<AppearanceRead>=None;let mut work_probe=true;let mut editor:Option<ordinary_editor::EditorLane>=None;
    loop {
        lane.diagnostic.command="background";lane.diagnostic.method=None;lane.diagnostic.frame="none";lane.diagnostic.stage="background.personal-pump";
        if deliver_work_ready(&lane.events,&mut lane.pending_work_ready).is_err(){break;}
        if lane.pump_personal().is_err(){break;}
        if let Some(owner)=editor.as_mut(){lane.diagnostic.stage="background.editor-poll";if owner.poll(lane).is_err(){break;}if owner.retired(){editor=None;}}
        let command=match rx.recv_timeout(Duration::from_millis(25)){Ok(command)=>command,Err(mpsc::RecvTimeoutError::Timeout)=>{if lane.idle().is_err(){break;}if work_probe {work_probe=false;lane.diagnostic.command="work-probe";match lane.work_page(WorkQuery::default(),None,true,Instant::now()+Duration::from_secs(2)){Ok(Some(page))=>{lane.pending_work_ready=Some(page);if deliver_work_ready(&lane.events,&mut lane.pending_work_ready).is_err(){break;}},Ok(None)=>{},Err(_)=>break,}}continue;},Err(mpsc::RecvTimeoutError::Disconnected)=>{lane.diagnostic.stage="commands.disconnected";break}};
        lane.diagnostic.command=match &command{Command::Call(..)=>"code-call",Command::ImportedRead(..)=>"imported-read",Command::SchedulesRead(..)=>"schedules-read",Command::RemoveDraftAttachment(..)=>"draft-attachment-remove",Command::Work(..)=>"work-read",Command::WorkOpen(..)=>"work-open",Command::Close(..)=>"close",Command::AppearanceRead(..)=>"appearance-read",_=>"other-owned-command"};
        lane.diagnostic.stage="command.enter";lane.diagnostic.method=None;lane.diagnostic.frame="none";
        match command{
        Command::Transcript(project,task,selection,reply)=>{let result=lane.read_transcript(project,task,selection);let unknown=matches!(result,Err(HostError::UnknownOutcome));let _=reply.try_send(result);if unknown{break;}},
        Command::CheckpointRestore(value,reply)=>{work_probe=false;let result=lane.restore_checkpoint(value,Instant::now()+Duration::from_secs(180));let unknown=matches!(result,Err(HostError::UnknownOutcome));let _=reply.try_send(result);if unknown{break;}},
        Command::ProjectOpen(value,reply)=>{work_probe=false;let mut held=lane.held_project.take();let result=lane.project_open(value,&mut held,Instant::now()+TIMEOUT);lane.held_project=held;let unknown=matches!(result,Err(HostError::UnknownOutcome));let _=reply.try_send(result);if unknown{break;}},
        Command::OfficeImport(action,reply)=>{work_probe=false;let result=lane.office_import(action,&mut office_owner,Instant::now()+Duration::from_secs(120));let failed=matches!(result,Err(HostError::UnknownOutcome));let _=reply.try_send(result);if failed{break;}},
        Command::ConversationImport(action,reply)=>{work_probe=false;let result=lane.conversation_import(action,&mut import_owner,Instant::now()+Duration::from_secs(60));let unknown=matches!(result,Err(HostError::UnknownOutcome)) || result.as_ref().is_ok_and(|value| value["cleanupConfirmed"]==false);if result.is_err(){import_owner=None;}let _=reply.try_send(result);if unknown{break;}},
        Command::PersonalResources(reply)=>{let result=lane.personal_resources();let failed=matches!(result,Err(HostError::UnknownOutcome));let _=reply.try_send(result);if failed{break;}},
        Command::PersonalOpen(endpoint)=>{if lane.personal_resources.is_none() || lane.personal.is_some(){endpoint.close();break;}lane.personal=Some(endpoint);},
        Command::QueuedPlan(head,cancel,reply)=>{
            let result=lane.call_owned(head.operation(),Instant::now()+Duration::from_secs(47*60),None,Authority::QueuedPlan(&cancel,&head));
            let unknown=matches!(result,Err(HostError::UnknownOutcome));let _=reply.try_send(result);if unknown{break;}
        },
        Command::ComposerTurn(kind,params,cancel,reply)=>{
            let result=lane.call_owned(OrdinaryCodeOperation::CodeMessageSend(params),Instant::now()+Duration::from_secs(47*60),None,Authority::Composer(&cancel,kind));
            let unknown=matches!(result,Err(HostError::UnknownOutcome));let _=reply.try_send(result);if unknown{break;}
        },
        Command::ExecConnect(value,reply)=>{
            let result=lane.call_owned(OrdinaryCodeOperation::CodeRuntimeConnect(value.params),Instant::now()+Duration::from_secs(50),None,Authority::Connect(value.image));
            let unknown=matches!(result,Err(HostError::UnknownOutcome));let _=reply.try_send(result);if unknown{break;}
        },
        Command::ExecDisconnect(params,reply)=>{
            let result=lane.call_owned(OrdinaryCodeOperation::CodeRuntimeDisconnect(params),Instant::now()+TIMEOUT,None,Authority::Disconnect);
            let unknown=matches!(result,Err(HostError::UnknownOutcome));let _=reply.try_send(result);if unknown{break;}
        },
        Command::ModelCatalog(value,reply)=>{
            let result=lane.call_owned(OrdinaryCodeOperation::CodeRuntimeModels(value.params),Instant::now()+Duration::from_secs(18),None,Authority::Catalog(&value.image));
            let unknown=matches!(result,Err(HostError::UnknownOutcome));
            let _=reply.try_send(result);
            if unknown{break;}
        },
        Command::InteractiveProbe(request,reply)=>{
            let result=lane.probe_interactive_host(request);
            let unknown=matches!(result,Err(HostError::UnknownOutcome));
            let _=reply.try_send(result);
            if unknown{break;}
        }
        Command::MuseVersion(image,selection,reply)=>{
            use musebench_platform::process::ProcessError;
            let checked=lane.worker.check_muse_version(&image,&selection,Instant::now()+Duration::from_secs(5))
                .map_err(|e|match e{ProcessError::CleanupUnknown|ProcessError::Disconnected=>HostError::UnknownOutcome,_=>HostError::Rejected});
            let unknown=matches!(checked,Err(HostError::UnknownOutcome));
            let _=reply.try_send(checked);
            if unknown{break;}
        },
        Command::Spaces(params,reply)=>{work_probe=false;let result=lane.spaces(params,Instant::now()+Duration::from_secs(30));let unknown=matches!(result,Err(HostError::UnknownOutcome));let _=reply.try_send(result);if unknown{break;}},
        Command::Sites(params,reply)=>{work_probe=false;let result=lane.sites(params,Instant::now()+Duration::from_secs(30));let unknown=matches!(result,Err(HostError::UnknownOutcome));let _=reply.try_send(result);if unknown{break;}},
        Command::SitesPreview(item,revision,draft_hash,reply)=>{work_probe=false;let result=lane.sites_preview_prepare(item,revision,draft_hash,Instant::now()+Duration::from_secs(110));let unknown=matches!(result,Err(HostError::UnknownOutcome));let _=reply.try_send(result);if unknown{break;}},
        Command::FinanceFile(request,reply)=>{work_probe=false;let result=lane.finance_file_preview(request);let unknown=matches!(result,Err(HostError::UnknownOutcome));let _=reply.try_send(result);if unknown{break;}},
        Command::Finance(params,reply)=>{work_probe=false;let result=lane.finance(params,Instant::now()+Duration::from_secs(30));let unknown=matches!(result,Err(HostError::UnknownOutcome));let _=reply.try_send(result);if unknown{break;}},
        Command::EditorResources(reply)=>{let result=lane.worker.editor_resources().map_err(|_|HostError::Rejected);let _=reply.try_send(result);},
        Command::Render(request,reply)=>{work_probe=false;let result=lane.render_request(request);let unknown=matches!(result,Err(HostError::UnknownOutcome));let _=reply.try_send(result);if unknown{break;}},
        Command::EditorOpen(owner)=>{if editor.is_some(){break;}work_probe=false;editor=Some(owner);},
        Command::Assets(id,revision,document_revision,query,cursor,reply)=>{work_probe=false;let result=lane.assets(id,revision,document_revision,query,cursor,Instant::now()+TIMEOUT);let failed=result.is_err();let _=reply.try_send(result);if failed{break;}},
        Command::AppearanceRead(reply)=>{let result=lane.worker.read_appearance().map(|read|{let value=read.appearance().clone();appearance_read=Some(read);value});let _=reply.try_send(result);},
        Command::AppearanceWrite(next,reply)=>{let result=match appearance_read.take(){Some(read)=>lane.worker.save_appearance(&read,&next).map(|updated|{let value=updated.appearance().clone();appearance_read=Some(updated);value}),None=>Err(AppearanceError::Unavailable)};let unknown=matches!(result,Err(AppearanceError::Unknown));let _=reply.try_send(result);if unknown{break;}},
        Command::Jobs(params,reply)=>{work_probe=false;let result=lane.jobs(params,Instant::now()+TIMEOUT);let failed=result.is_err();let _=reply.try_send(result);if failed{break;}},
        Command::Brands(params,reply)=>{work_probe=false;let result=lane.brands(params,Instant::now()+TIMEOUT);let failed=result.is_err();let _=reply.try_send(result);if failed{break;}},
        Command::Templates(params,reply)=>{work_probe=false;let result=lane.templates(params,Instant::now()+TIMEOUT);let failed=result.is_err();let _=reply.try_send(result);if failed{break;}},
        Command::WorkCreate(request,reply)=>{
            work_probe=false;let result=lane.create_work_document(request,Instant::now()+Duration::from_secs(30));let unknown=matches!(result,Err(HostError::UnknownOutcome));let _=reply.try_send(result);if unknown{break;}
        }
        Command::WorkRename(request, reply) => {
            work_probe = false;
            let result = lane.rename_work_document(request, Instant::now() + Duration::from_secs(20));
            let unknown = matches!(result, Err(HostError::UnknownOutcome));
            let _ = reply.try_send(result);
            if unknown { break; }
        }
        Command::OfficeExport(id,revision,document_revision,format,reply)=>{let result=lane.office_export(id,revision,document_revision,format);let failed=matches!(&result,OfficeExportResult::Failed{unknown:true,..});let _=reply.try_send(result);if failed{break;}},
        Command::WorkOpen(id,revision,document_revision,cursor,paragraph_cursor,reply)=>{work_probe=false;let result=lane.work_open(id,revision,document_revision,cursor,paragraph_cursor,Instant::now()+TIMEOUT);let failed=result.is_err();let _=reply.try_send(result);if failed{break;}},
        Command::AssetPreview(id,revision,document_revision,preview_id,reply)=>{let result=lane.asset_preview(id,revision,document_revision,preview_id,Instant::now()+TIMEOUT);let failed=result.is_err();let _=reply.try_send(result);if failed{break;}},
        Command::ProjectDeclarations(request,reply)=>{let result=lane.project_declarations(request,Instant::now()+TIMEOUT);let failed=result.is_err();let _=reply.try_send(result);if failed{break;}},
        Command::SchedulesRead(request,reply)=>{let result=lane.read_schedules(request,Instant::now()+TIMEOUT);let failed=result.is_err();let _=reply.try_send(result);if failed{break;}},
        Command::AttachDraftImage(binding,file,grant,reply)=>{
            let result=lane.import_draft_image(binding,file,grant,Instant::now()+Duration::from_secs(65));
            let unknown=matches!(result,Err(HostError::UnknownOutcome));
            let _=reply.try_send(result);
            if unknown{break;}
        }
        Command::DraftFiles(binding,action,reply)=>{
            let result=lane.draft_files(binding,action,Instant::now()+Duration::from_secs(55));
            let unknown=matches!(result,Err(HostError::UnknownOutcome));
            let _=reply.try_send(result);
            if unknown{break;}
        }
        Command::RemoveDraftAttachment(removal,reply)=>{
            let result=lane.remove_draft_attachment(removal,Instant::now()+TIMEOUT);
            let unknown=matches!(result,Err(HostError::UnknownOutcome));
            let _=reply.try_send(result);
            if unknown{break;}
        }
        Command::DraftImage(read,cancelled,reply)=>{let result=lane.read_draft_image(read,&cancelled,Instant::now()+Duration::from_secs(20));let failed=result.is_err();let _=reply.try_send(result);if failed{break;}}
        Command::AnnotateDraftImage(binding,index,id,name,width,height,pixels,marks,reply)=>{let result=lane.annotate_draft_image(binding,index,id,name,width,height,pixels,marks,Instant::now()+TIMEOUT);let failed=matches!(result,Err(HostError::UnknownOutcome));let _=reply.try_send(result);if failed{break;}},
        Command::ImportedRead(request,reply)=>{let result=lane.read_imported(request,Instant::now()+TIMEOUT);let failed=result.is_err();let _=reply.try_send(result);if failed{break;}},
        Command::FinanceExample(reply)=>{let result=lane.finance_example(Instant::now()+TIMEOUT);let failed=result.is_err();let _=reply.try_send(result);if failed{break;}},
        Command::FinancePreview(text,currency,positive_income,columns,reply)=>{let result=lane.finance_preview(text,currency,positive_income,columns,Instant::now()+TIMEOUT);let failed=result.is_err();let _=reply.try_send(result);if failed{break;}},
        Command::Work(query,cursor,reply)=>{work_probe=false;let result=lane.work_page(query,cursor,false,Instant::now()+TIMEOUT);let failed=result.is_err();let _=reply.try_send(result);if failed{break;}},
        Command::PreviewInspect(operation,witness,lease,reply)=>{
            if !witness.valid_for(&lease){let _=reply.try_send(Err(HostError::Rejected));continue;}
            let result=lane.call(operation,Instant::now()+TIMEOUT,None);
            let result=if result.is_ok()&&!witness.valid_for(&lease){Err(HostError::UnknownOutcome)}else{result};
            let failed=result.is_err();let _=reply.try_send(result);if failed{break;}
        },
        Command::Call(operation,reviewed,reply)=>{let timeout=if matches!(operation,OrdinaryCodeOperation::CodeWorktreeCreate(_)|OrdinaryCodeOperation::CodeWorktreeArchive(_)|OrdinaryCodeOperation::CodeWorktreeRecover(_)){Duration::from_secs(120)}else{TIMEOUT};let result=lane.call(operation,Instant::now()+timeout,reviewed.as_ref());let failed=result.is_err();let _=reply.try_send(result);if failed{break;}},
        Command::Recovery(target,reply)=>{let result=lane.worker.read_recovery_transaction(&target.project_id,target.task_id.as_deref()).map_err(|_|HostError::Rejected);let _=reply.try_send(result);},
        Command::Retire(read,reply)=>{let result=lane.worker.commit_recovery_transaction(&read,None).map(|_|());let _=reply.try_send(result);},
        Command::Close(reply)=>{
            lane.diagnostic.stage="close.personal-owner";if lane.personal.as_ref().is_some_and(|endpoint|!endpoint.is_retired()){let _=reply.try_send(Err(HostError::UnknownOutcome));break;}
            lane.diagnostic.stage="close.editor-owner";if editor.as_ref().is_some_and(|owner|owner.has_source() || !owner.retired()){let _=reply.try_send(Err(HostError::UnknownOutcome));break;}
            lane.diagnostic.stage="close.render-owner";if lane.render.is_some() && lane.render_close().is_err(){let _=reply.try_send(Err(HostError::UnknownOutcome));break;}
            lane.diagnostic.stage="close.preconditions";lane.shutting_down=true;
            let result=(||{let response=lane.call(OrdinaryCodeOperation::Shutdown(OrdinaryShutdownParams{reason:None}),Instant::now()+TIMEOUT,None)?;
                lane.diagnostic.stage="close.persistence-ack";match response.result {Some(OrdinaryCodeResult::Shutdown(OrdinaryCodeData::Inline(receipt))) if receipt.persistence_drained&&receipt.termination=="owner-must-confirm"=>{},_=>return Err(HostError::UnknownOutcome)}
                lane.diagnostic.stage="close.frame-drain";if !lane.queued.is_empty()||lane.decoder.finish().is_err(){return Err(HostError::UnknownOutcome);}
                lane.diagnostic.stage="close.worker-finish";lane.worker.finish(Instant::now()+TIMEOUT).map_err(|_|HostError::UnknownOutcome)
            })();let _=reply.try_send(result);break;
        }
    }}
}

#[cfg(test)]
mod ordinary_workflow_binding_tests {
    use super::*;
    #[test]
    fn ordinary_execution_receipts_bind_selected_owner_and_source_fields() {
        use OrdinaryCodeMethod::*;
        let p=json!({"target":{"projectId":"p","taskId":"t"},"projectId":"p","taskId":"t","script":"test","actionId":"a","revision":"source-revision","definition":{"id":"a"},"runOptions":{"budget":"standard","approval":"ask"},"objective":"goal","status":"paused"});
        let rows=vec![
            (CodeCheckRun,json!({"taskId":"t","checkId":"c","revision":"source-revision","status":"running"})),
            (CodeValidationRun,json!({"taskId":"t","checkId":"c","revision":"source-revision","status":"running"})),
            (CodeCheckCancel,json!({"taskId":"t","checkId":"c","status":"cancelled"})),
            (CodePreviewStart,json!({"taskId":"t","script":"test","status":"starting"})),
            (CodePreviewStop,json!({"taskId":"t","stopped":true})),
            (CodePreviewInspect,json!({"taskId":"t","revision":"source-revision","inspected":true})),
            (CodeReviewAccept,json!({"taskId":"t","revision":"source-revision","checkpointId":"cp"})),
            (CodeActionsRun,json!({"taskId":"t","checkId":"c","actionId":"a","definitionRevision":"source-revision","status":"running"})),
            (CodeWorktreeSetup,json!({"taskId":"t","checkId":"c","revision":"source-revision","status":"running"})),
            (CodeActionsSave,json!({"actionId":"a","revision":"new-revision"})),
            (CodeRuntimeOptions,json!({"taskId":"t","runOptions":{"budget":"standard","approval":"ask","reasoning":"high"}})),
            (CodeGoalSet,json!({"taskId":"t","objective":"goal","status":"paused"})),
            (CodeGoalPause,json!({"taskId":"t","armed":false})),
        ];
        for (method,value) in rows {
            assert!(ordinary_execution_postimage(method,&p,&value),"{method:?}");
            let mut foreign=p.clone();foreign["target"]["projectId"]=json!(null);
            assert!(!ordinary_execution_postimage(method,&foreign,&value),"{method:?}");
            if method!=CodeActionsSave {let mut foreign=value.clone();foreign["taskId"]=json!("other");assert!(!ordinary_execution_postimage(method,&p,&foreign),"{method:?}");}
        }
        for method in [CodeCheckRun,CodeValidationRun,CodeCheckCancel,CodePreviewStart,CodePreviewStop,CodeReviewAccept,CodeActionsRun,CodeWorktreeSetup] {assert!(ordinary_execution_permitted(method));}
        assert!(!ordinary_execution_permitted(CodePreviewInspect));
        assert!(!ordinary_execution_permitted(CodeReviewerCreate));
        assert!(!ordinary_execution_postimage(CodePreviewStart,&p,&json!({"taskId":"t","script":"other","status":"running"})));
        assert!(!ordinary_execution_postimage(CodePreviewInspect,&p,&json!({"taskId":"t","revision":"stale","inspected":true})));
        assert!(!ordinary_execution_postimage(CodeReviewAccept,&p,&json!({"taskId":"t","revision":"stale","checkpointId":"cp"})));
        assert!(!ordinary_execution_postimage(CodeActionsRun,&p,&json!({"taskId":"t","checkId":"c","actionId":"a","definitionRevision":"stale","status":"running"})));
        assert!(!ordinary_execution_postimage(CodeActionsSave,&p,&json!({"actionId":"other","revision":"new-revision"})));
        assert!(!ordinary_execution_postimage(CodeRuntimeOptions,&p,&json!({"taskId":"t","runOptions":{"budget":"deep","approval":"ask"}})));
        assert!(!ordinary_execution_postimage(CodeGoalSet,&p,&json!({"taskId":"t","objective":"other","status":"paused"})));
        assert!(!ordinary_execution_postimage(CodeGoalPause,&p,&json!({"taskId":"t","armed":true})));
        assert!(!ordinary_execution_postimage(CodeCheckCancel,&p,&json!({"taskId":"t","checkId":"","status":"cancelled"})));
    }

    #[test]
    fn native_journal_and_local_check_stop_reach_the_actor_queue() {
        let (tx, commands) = mpsc::sync_channel(2);
        let actor = OrdinaryCodeActor {
            tx, events: mpsc::sync_channel(1).1, stopped: mpsc::sync_channel(1).1,
            stopped_delivered: Default::default(), speech_tx: mpsc::sync_channel(1).0,
            speech_notices: Default::default(), speech_enabled: false, generation: "native".into(),
            personal_busy: Default::default(), editor_busy: Default::default(),
        };
        let target = json!({"projectId":"project","taskId":"task"});
        let expected = json!({"selection":"current"});
        let mut send = json!({"method":"code.message.send","params":{
            "target":target,"expected":expected,"mode":"chat","text":"Journal entry",
            "files":[],"images":[],"annotations":[]
        }});
        let stop = json!({"method":"code.work.stop","params":{
            "target":target,"expected":expected,"taskId":"task","id":"check","controlId":"control"
        }});
        for (value, method) in [(send.clone(), OrdinaryCodeMethod::CodeMessageSend), (stop, OrdinaryCodeMethod::CodeWorkStop)] {
            let operation = serde_json::from_value(value).unwrap();
            let _ticket = actor.submit(operation).expect("the normal submit path must accept the composer action");
            assert!(matches!(commands.try_recv(), Ok(Command::Call(op, None, _)) if op.method()==method));
        }
        send["params"]["mode"] = json!("plan");
        assert!(actor.submit(serde_json::from_value(send).unwrap()).is_err());
        assert!(commands.try_recv().is_err());
    }

    #[test]
    fn ordinary_execution_receipt_envelope_rejects_foreign_identity() {
        let request:OrdinaryCodeRequest=serde_json::from_value(json!({"protocol":2,"generation":"g","kind":"request","requestId":"op","method":"code.check.run","params":{"target":{"projectId":"p","taskId":"t"},"expected":{"selection":"s"},"script":"test"}})).unwrap();
        let mut raw=json!({"protocol":2,"generation":"g","kind":"response","requestId":"op","method":"code.check.run","result":{"operationId":"op","method":"code.check.run","target":{"projectId":"p","taskId":"t"},"stateRevision":"1","outcome":"applied","value":{"taskId":"t","checkId":"check","revision":"rev","status":"running"}}});
        assert!(bound(&request,&OrdinaryCodeResponse::from_value(raw.clone()).unwrap(),None,None,None));
        raw["result"]["operationId"]=json!("other");assert!(!bound(&request,&OrdinaryCodeResponse::from_value(raw.clone()).unwrap(),None,None,None));
        raw["result"]["operationId"]=json!("op");raw["result"]["target"]["projectId"]=json!("other");assert!(!bound(&request,&OrdinaryCodeResponse::from_value(raw.clone()).unwrap(),None,None,None));
        raw["result"]["target"]["projectId"]=json!("p");raw["result"]["value"]["taskId"]=json!("other");assert!(!bound(&request,&OrdinaryCodeResponse::from_value(raw).unwrap(),None,None,None));
    }
    #[test]
    fn captured_output_page_requires_selected_id_index_metadata_and_bounded_original_match(){
        let params=json!({"taskId":"t","id":"o","offset":0,"query":"é"});
        let summary=json!({"id":"o","label":"Saved output","status":"completed","received":4,"length":4,"captureTruncated":false,"sourceTruncated":true});
        let mut selected=summary.clone();selected["offset"]=json!(0);selected["text"]=json!("🧭éx");selected["match"]=json!({"offset":2,"length":1});let mut page=json!({"items":[summary],"selected":selected});
        assert!(captured_output_bound(&params,&page));page["selected"]["id"]=json!("foreign");assert!(!captured_output_bound(&params,&page));page["selected"]["id"]=json!("o");page["selected"]["match"]["offset"]=json!(4);assert!(!captured_output_bound(&params,&page));
    }

    #[test]
    fn local_side_chat_receipt_binds_source_project_relation_and_distinct_child() {
        let p=json!({"target":{"projectId":"p","taskId":"parent"},"taskId":"parent"});
        let value=json!({"projectId":"p","taskId":"child","sourceTaskId":"parent","relation":"side"});
        assert!(side_chat_postimage(&p,&value));
        let mut fork=value.clone();fork["relation"]=json!("fork");
        assert!(linked_chat_postimage(&p,&fork,"fork"));
        assert!(!linked_chat_postimage(&p,&value,"fork"));
        fork["taskId"]=json!("parent");assert!(!linked_chat_postimage(&p,&fork,"fork"));
        for (field,wrong) in [("projectId","foreign"),("taskId","parent"),("sourceTaskId","other"),("relation","fork")] {
            let mut altered=value.clone();altered[field]=json!(wrong);assert!(!side_chat_postimage(&p,&altered));
        }
    }
    #[test]
    fn terminal_frame_diagnostic_uses_only_closed_labels() {
        assert_eq!(diagnostic_frame(&json!({"kind":"response","text":"PRIVATE DRAFT"})),"ordinary-response");
        assert_eq!(diagnostic_frame(&json!({"kind":"ordinary-imported-response","id":"PRIVATE OWNER"})),"imported-response");
        assert_eq!(diagnostic_frame(&json!({"kind":"PRIVATE PATH OR ERROR","payload":"SECRET"})),"other-kind");
        assert_eq!(diagnostic_frame(&json!({"revision":"1","changedTaskIds":["PRIVATE"]})),"invalidation-or-missing-kind");
    }

    #[test]
    fn work_library_response_requires_original_request_and_bounded_items() {
        let mut response=json!({"protocol":1,"kind":"ordinary-work-response","generation":"g","requestId":"r","result":{"revision":"5","items":[{"id":"item","title":"Saved","team":"marketing","kind":"document","createdAt":"2026-01-01","updatedAt":"2026-01-02","demo":false,"documentVersion":2,"documentRevision":3}],"nextCursor":null}});
        let page=decode_work_page(&response,"r","g").unwrap().unwrap();assert_eq!(page.revision.0,5);assert_eq!(page.items[0].title,"Saved");assert_eq!(page.items[0].document_revision,Some(3));
        assert!(decode_work_page(&response,"other","g").is_err());
        response["result"]["items"][0]["title"]=json!("x".repeat(241));assert!(decode_work_page(&response,"r","g").unwrap().is_none());
        response["result"]=Value::Null;assert!(decode_work_page(&response,"r","g").unwrap().is_none());
    }
    #[test]
    fn selected_chat_postimage_is_exact_for_pin_and_archive() {
        let rename=json!({"target":{"projectId":"p","taskId":"t"},"id":"t","title":"Tea"});
        assert!(selected_chat_postimage(OrdinaryCodeMethod::CodeTaskRename,&rename,&json!({"taskId":"t","title":"Tea"})));
        assert!(!selected_chat_postimage(OrdinaryCodeMethod::CodeTaskRename,&rename,&json!({"taskId":"other","title":"Tea"})));
        assert!(!selected_chat_postimage(OrdinaryCodeMethod::CodeTaskRename,&rename,&json!({"taskId":"t","title":"Other"})));
        let mut flags=json!({"target":{"projectId":"p","taskId":"t"},"id":"t","pinned":true});
        assert!(selected_chat_postimage(OrdinaryCodeMethod::CodeTaskFlags,&flags,&json!({"taskId":"t","pinned":true,"archived":false})));
        assert!(!selected_chat_postimage(OrdinaryCodeMethod::CodeTaskFlags,&flags,&json!({"taskId":"t","pinned":true,"archived":true})));
        assert!(!selected_chat_postimage(OrdinaryCodeMethod::CodeTaskFlags,&flags,&json!({"taskId":"t","pinned":false,"archived":false})));
        flags["id"]=json!("other");assert!(!selected_chat_postimage(OrdinaryCodeMethod::CodeTaskFlags,&flags,&json!({"taskId":"other","pinned":true,"archived":false})));
        flags["id"]=json!("t");flags["archived"]=json!(false);assert!(!selected_chat_postimage(OrdinaryCodeMethod::CodeTaskFlags,&flags,&json!({"taskId":"t","pinned":true,"archived":false})));
        let archive=json!({"target":{"projectId":"p","taskId":"t"},"id":"t","archived":true});
        assert!(selected_chat_postimage(OrdinaryCodeMethod::CodeTaskFlags,&archive,&json!({"taskId":"t","pinned":false,"archived":true})));
        assert!(!selected_chat_postimage(OrdinaryCodeMethod::CodeTaskFlags,&archive,&json!({"taskId":"t","pinned":true,"archived":true})));
        let restore=json!({"target":{"projectId":"p","taskId":"t"},"id":"t","archived":false});
        assert!(selected_chat_postimage(OrdinaryCodeMethod::CodeTaskFlags,&restore,&json!({"taskId":"t","pinned":false,"archived":false})));
    }
    #[test]
    fn selected_chat_receipt_binds_operation_owner_and_postimage() {
        let request:OrdinaryCodeRequest=serde_json::from_value(json!({"protocol":2,"generation":"g","kind":"request","requestId":"op","method":"code.task.rename","params":{"target":{"projectId":"p","taskId":"t"},"expected":{"selection":"s"},"id":"t","title":"Tea"}})).unwrap();
        let mut raw=json!({"protocol":2,"generation":"g","kind":"response","requestId":"op","method":"code.task.rename","result":{"operationId":"op","method":"code.task.rename","target":{"projectId":"p","taskId":"t"},"stateRevision":"1","outcome":"applied","value":{"taskId":"t","title":"Tea"}}});
        let response=OrdinaryCodeResponse::from_value(raw.clone()).unwrap();assert!(bound(&request,&response,None,None,None));
        raw["result"]["operationId"]=json!("other");assert!(!bound(&request,&OrdinaryCodeResponse::from_value(raw.clone()).unwrap(),None,None,None));
        raw["result"]["operationId"]=json!("op");raw["result"]["target"]["taskId"]=json!("other");assert!(!bound(&request,&OrdinaryCodeResponse::from_value(raw.clone()).unwrap(),None,None,None));
        raw["result"]["target"]["taskId"]=json!("t");raw["result"]["value"]["title"]=json!("Other");assert!(!bound(&request,&OrdinaryCodeResponse::from_value(raw).unwrap(),None,None,None));
    }
    #[test]
    fn worktree_open_receipt_binds_selected_owner_and_requested_tree() {
        let request:OrdinaryCodeRequest=serde_json::from_value(json!({"protocol":2,"generation":"g","kind":"request","requestId":"op","method":"code.worktree.open","params":{"target":{"projectId":"p","taskId":null},"expected":{"selection":"s"},"projectId":"p","id":"tree"}})).unwrap();
        let mut raw=json!({"protocol":2,"generation":"g","kind":"response","requestId":"op","method":"code.worktree.open","result":{"operationId":"op","method":"code.worktree.open","target":{"projectId":"p","taskId":null},"stateRevision":"1","outcome":"applied","value":{"projectId":"new-project","worktreeId":"tree","branch":"branch"}}});
        assert!(bound(&request,&OrdinaryCodeResponse::from_value(raw.clone()).unwrap(),None,None,None));
        raw["result"]["value"]["worktreeId"]=json!("other");
        assert!(!bound(&request,&OrdinaryCodeResponse::from_value(raw).unwrap(),None,None,None));
    }
    #[test]
    fn history_find_checks_utf16_match_and_excerpt_identity() {
        let params = json!({"query":"foo"});
        let mut result = json!({"coverage":"app-received","wrapped":false,"hit":{"messageId":"m1","role":"user","offset":2,"length":3,"excerptOffset":0,"excerpt":"🧭FOO"}});
        assert!(history_find_bound(&result, &params));
        result["hit"]["offset"] = json!(1);
        assert!(!history_find_bound(&result, &params));
    }
    #[test]
    fn prompt_restore_requires_exact_reviewed_payload_and_new_handle() {
        let old = json!({"text":"old","mode":"chat","files":[],"images":[],"annotations":[]});
        let selected =
            json!({"text":"saved","mode":"plan","files":[],"images":[],"annotations":[]});
        let before:OrdinaryCodeShelf=serde_json::from_value(json!({"draft":old,"draftRevision":"4","entries":[{"id":"review-old","draft":selected}]})).unwrap();
        let params = json!({"id":"review-old","expected":{"text":"old","mode":"chat","files":[],"images":[],"annotations":[]}});
        let mut after = json!({"draft":{"text":"saved","mode":"plan","files":[],"images":[],"annotations":[]},"draftRevision":"5","entries":[{"id":"review-new","draft":{"text":"old","mode":"chat","files":[],"images":[],"annotations":[]}}]});
        assert!(prompt_postimage(
            OrdinaryCodeMethod::CodePromptsRestore,
            &params,
            &after,
            &before
        ));
        after["entries"][0]["id"] = json!("review-old");
        assert!(!prompt_postimage(
            OrdinaryCodeMethod::CodePromptsRestore,
            &params,
            &after,
            &before
        ));
        after["entries"][0]["id"] = json!("review-new");
        after["draft"]["text"] = json!("other");
        assert!(!prompt_postimage(
            OrdinaryCodeMethod::CodePromptsRestore,
            &params,
            &after,
            &before
        ));
    }
}

#[cfg(test)]
mod stopped_owner_tests {
    use super::*;
    #[test]
    fn startup_work_page_retries_after_queue_drains() {
        let (tx,rx)=mpsc::sync_channel(1);
        let page=||WorkPage{revision:musebench_core::protocol::Revision(1),items:vec![],next_cursor:None};
        assert!(tx.try_send(OrdinaryEvent::WorkReady(page())).is_ok());
        let mut pending=Some(page());
        deliver_work_ready(&tx,&mut pending).unwrap();
        assert!(pending.is_some());
        rx.try_recv().unwrap();
        deliver_work_ready(&tx,&mut pending).unwrap();
        assert!(pending.is_none());
        assert!(matches!(rx.try_recv(),Ok(OrdinaryEvent::WorkReady(_))));
        drop(rx);
        pending=Some(page());
        assert!(deliver_work_ready(&tx,&mut pending).is_err());
    }
    #[::core::prelude::v1::test]
    fn full_event_queue_does_not_lose_terminal_cleanup() {
        let(tx,events)=mpsc::sync_channel(MAX_QUEUE);
        let(done,stopped)=mpsc::sync_channel(1);
        let delivered=std::cell::Cell::new(false);
        for _ in 0..MAX_QUEUE { assert!(tx.try_send(OrdinaryEvent::WorkReady(WorkPage{revision:musebench_core::protocol::Revision(1),items:vec![],next_cursor:None})).is_ok()); }
        done.try_send(true).unwrap();
        for _ in 0..MAX_QUEUE { assert!(matches!(take_owner_event(&events,&stopped,&delivered),Some(OrdinaryEvent::WorkReady(_)))); }
        assert!(matches!(take_owner_event(&events,&stopped,&delivered),Some(OrdinaryEvent::Stopped{process_cleanup_confirmed:true})));
        assert!(take_owner_event(&events,&stopped,&delivered).is_none());
    }
    #[test]
    fn dropped_terminal_sender_reports_unknown_exactly_once() {
        let(_tx,events)=mpsc::sync_channel(1);
        let(done,stopped)=mpsc::sync_channel(1);
        let delivered=std::cell::Cell::new(false);
        drop(done);
        assert!(matches!(take_owner_event(&events,&stopped,&delivered),Some(OrdinaryEvent::Stopped{process_cleanup_confirmed:false})));
        assert!(take_owner_event(&events,&stopped,&delivered).is_none());
    }
    #[test]
    fn empty_or_disconnected_event_lane_does_not_invent_cleanup() {
        let(tx,events)=mpsc::sync_channel(1);
        let(done,stopped)=mpsc::sync_channel(1);
        let delivered=std::cell::Cell::new(false);
        assert!(take_owner_event(&events,&stopped,&delivered).is_none());
        drop(tx);
        assert!(take_owner_event(&events,&stopped,&delivered).is_none());
        done.try_send(false).unwrap();
        assert!(matches!(take_owner_event(&events,&stopped,&delivered),Some(OrdinaryEvent::Stopped{process_cleanup_confirmed:false})));
    }
}

#[cfg(test)]
mod local_queue_receipt_tests {
    use super::{queue_postimage,OrdinaryCodeMethod};
    use serde_json::json;
    #[test]
    fn saved_queue_receipt_rejects_foreign_owner_row_and_nonincremented_revision() {
        let mut p=json!({"target":{"projectId":"p","taskId":"t"},"taskId":"t","id":"q","expectedRevision":2,"beforeId":null});
        let good=json!({"taskId":"t","queuedId":"q","revision":3});
        assert!(queue_postimage(OrdinaryCodeMethod::CodeQueueEdit,&p,&good));
        assert!(!queue_postimage(OrdinaryCodeMethod::CodeQueueEdit,&p,&json!({"taskId":"t","queuedId":"q","revision":2})));
        assert!(!queue_postimage(OrdinaryCodeMethod::CodeQueueEdit,&p,&json!({"taskId":"other","queuedId":"q","revision":3})));
        assert!(!queue_postimage(OrdinaryCodeMethod::CodeQueueEdit,&p,&json!({"taskId":"t","queuedId":"other","revision":3})));
        p["annotations"]=json!([]);assert!(!queue_postimage(OrdinaryCodeMethod::CodeQueueEdit,&p,&good));p.as_object_mut().unwrap().remove("annotations");
        assert!(queue_postimage(OrdinaryCodeMethod::CodeQueueRemove,&p,&json!({"taskId":"t","queuedId":"q","removed":true})));
        p.as_object_mut().unwrap().remove("expectedRevision");assert!(!queue_postimage(OrdinaryCodeMethod::CodeQueueRemove,&p,&json!({"taskId":"t","queuedId":"q","removed":true})));
        assert!(queue_postimage(OrdinaryCodeMethod::CodeQueueMove,&p,&json!({"taskId":"t","queuedId":"q","beforeId":null})));
        assert!(!queue_postimage(OrdinaryCodeMethod::CodeQueueMove,&p,&json!({"taskId":"t","queuedId":"q","beforeId":"other"})));
        assert!(queue_postimage(OrdinaryCodeMethod::CodeQueuePause,&p,&json!({"taskId":"t","paused":true})));
    }
}
