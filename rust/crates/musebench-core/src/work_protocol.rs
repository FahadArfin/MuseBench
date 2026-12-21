//! Closed Work service wire DTOs. Document payloads remain source-domain JSON;
//! persistence, document validation and revision allocation belong to Work services.
use crate::protocol::Revision;
use crate::work::limits::MAX_DOCUMENT_BYTES;
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const WORK_CHUNK_BYTES: usize = 64 * 1024;
pub const WORK_INLINE_BYTES: usize = 128 * 1024;
pub const WORK_METHODS: &[&str] = &[
    "work.library.read",
    "work.document.read",
    "work.document.readChunk",
    "work.document.commit",
    "work.document.transfer.begin",
    "work.document.transfer.chunk",
    "work.document.transfer.commit",
    "work.document.transfer.cancel",
    "work.item.command",
    "work.templates.command",
    "work.assets.command",
    "work.brands.command",
    "work.jobs.command",
];
const MAX_SAFE_REVISION: u64 = 9_007_199_254_740_991;

/// Closed historical summaries only. These fields never assert that staged
/// bytes exist, are absent, were cleaned up, or can be recovered/published.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum WorkJobSourceReason {
    NotRecorded,
    RecordedOther,
    UserCancelled,
    ShutdownInterrupted,
    PreviousAppStopped,
    RenderUnknown,
    RuntimeUnavailable,
    SourceChanged,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum WorkJobPrivateOutput {
    NotInspected,
    Present,
    MatchesRecorded,
    Changed,
    Absent,
    Unavailable,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WorkJobDiagnostics {
    pub source_reason: WorkJobSourceReason,
    pub uncertainty_recorded: bool,
    pub persistence_unconfirmed: bool,
    pub private_output: WorkJobPrivateOutput,
}
impl WorkJobDiagnostics {
    pub fn summary(&self) -> String {
        let reason = match self.source_reason {
            WorkJobSourceReason::NotRecorded => "No source failure reason was saved.",
            WorkJobSourceReason::RecordedOther => "The source saved a reason that cannot be safely displayed here.",
            WorkJobSourceReason::UserCancelled => "Saved source reason: cancelled by user.",
            WorkJobSourceReason::ShutdownInterrupted => "Saved source reason: app shutdown interrupted the job.",
            WorkJobSourceReason::PreviousAppStopped => "Saved source reason: the previous app stopped before the job finished.",
            WorkJobSourceReason::RenderUnknown => "Saved source reason: the renderer outcome was unknown; private output required review.",
            WorkJobSourceReason::RuntimeUnavailable => "Saved source reason: the retained export tools were unavailable.",
            WorkJobSourceReason::SourceChanged => "Saved source reason: the frozen source revision changed.",
        };
        let output = match self.private_output {
            WorkJobPrivateOutput::NotInspected => "Private staged output has not been inspected. Bytes may remain; no recovery is available here.",
            WorkJobPrivateOutput::Present => "Last inspection found a file at the bound private output. Completion is unverified; recovery and publication are unavailable here.",
            WorkJobPrivateOutput::MatchesRecorded => "Last inspection matched the bound private output to its saved staged receipt. The original job outcome is unchanged; recovery and publication are unavailable here.",
            WorkJobPrivateOutput::Changed => "Last inspection found output bytes that differ from the saved staged receipt. Recovery and publication are unavailable here.",
            WorkJobPrivateOutput::Absent => "Last inspection found no file at the bound private output. Other private files were not inspected.",
            WorkJobPrivateOutput::Unavailable => "Private output inspection was unavailable or its owner changed. No absence or completion was established.",
        };
        format!("{reason} {}{} {output}",
            if self.uncertainty_recorded { "The source recorded an uncertain outcome." } else { "No uncertain outcome was recorded; the current outcome is unverified." },
            if self.persistence_unconfirmed { " Saving job status was reported unconfirmed." } else { "" })
    }
}
fn identity(s: &str) -> bool {
    !s.is_empty() && s.encode_utf16().count() <= 256 && !s.contains('\0')
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum WorkRole {
    Native,
    Editor,
    Worker,
}

/// Host API only. This is never accepted as a page transport request.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WorkOwnerGrant {
    pub owner_id: String,
    pub role: WorkRole,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub item_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revision: Option<u64>,
    pub methods: Vec<String>,
    pub commands: Vec<String>,
}
impl WorkOwnerGrant {
    pub fn validate(&self) -> Result<(), &'static str> {
        if !identity(&self.owner_id)
            || self.owner_id.encode_utf16().count() > 128
            || self
                .methods
                .iter()
                .any(|m| !WORK_METHODS.contains(&m.as_str()))
        {
            return Err("invalid Work owner or method");
        }
        if self.role != WorkRole::Native && !self.item_id.as_ref().is_some_and(|id| identity(id)) {
            return Err("item grant required");
        }
        if self.revision.is_some_and(|r| r > MAX_SAFE_REVISION)
            || self.role == WorkRole::Worker && self.revision.is_none()
        {
            return Err("worker needs frozen revision");
        }
        let editor_methods = [
            "work.document.read",
            "work.document.readChunk",
            "work.document.commit",
            "work.document.transfer.begin",
            "work.document.transfer.chunk",
            "work.document.transfer.commit",
            "work.document.transfer.cancel",
            "work.item.command",
            "work.assets.command",
            "work.jobs.command",
        ];
        let editor_commands = [
            "versions",
            "checkpoint",
            "restore",
            "sources",
            "mediaDerivative",
            "mediaDerivatives",
            "propose",
            "proposals",
            "applyProposal",
            "discardProposal",
            "stopProposal",
            "assets",
            "exportCapabilities",
            "export",
            "present",
            "presenterSlide",
            "closePresenter",
        ];
        if self.role == WorkRole::Editor
            && (self
                .methods
                .iter()
                .any(|m| !editor_methods.contains(&m.as_str()))
                || self
                    .commands
                    .iter()
                    .any(|c| !editor_commands.contains(&c.as_str())))
        {
            return Err("editor grant exceeds item scope");
        }
        if self.role == WorkRole::Worker
            && (!self.commands.is_empty()
                || self.methods.iter().any(|m| {
                    !["work.document.read", "work.document.readChunk"].contains(&m.as_str())
                }))
        {
            return Err("worker grant is read only");
        }
        if self
            .commands
            .iter()
            .any(|c| !WORK_COMMANDS.contains(&c.as_str()))
        {
            return Err("unknown Work command grant");
        }
        Ok(())
    }
}
pub const WORK_COMMANDS: &[&str] = &[
    "create",
    "select",
    "rename",
    "duplicate",
    "versions",
    "checkpoint",
    "restore",
    "conversionReport",
    "convertLegacy",
    "convert",
    "convertArtifact",
    "packageExport",
    "packageImport",
    "importOffice",
    "sources",
    "importSources",
    "mediaDerivative",
    "mediaDerivatives",
    "propose",
    "proposals",
    "applyProposal",
    "discardProposal",
    "stopProposal",
    "templates",
    "assets",
    "importAssets",
    "renameAsset",
    "removeAsset",
    "relinkAsset",
    "brands",
    "jobs",
    "cancelJob",
    "retryJob",
    "openJob",
    "exportCapabilities",
    "export",
    "present",
    "presenterSlide",
    "closePresenter",
];

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WorkContext {
    pub generation: String,
    pub owner_id: String,
    pub role: WorkRole,
    pub capability: String,
    pub request_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub item_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revision: Option<u64>,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WorkLibraryRead {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub library_view: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revision: Option<Revision>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub page_size: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub query: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<WorkKind>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sort: Option<WorkSort>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WorkSort {
    Updated,
    Title,
    Created,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WorkKind {
    Design,
    Image,
    Slides,
    Document,
    Video,
    Motion,
    Dashboard,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WorkDocumentRead {
    pub item_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revision: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inline_budget: Option<usize>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WorkHandle {
    pub handle: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WorkReadChunkRequest {
    pub handle: String,
    pub cursor: usize,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WorkTransferChunk {
    pub handle: String,
    pub cursor: usize,
    pub text: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WorkOrigin {
    User,
    Muse,
    Import,
    Restore,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
pub enum WorkOperation {
    Rename { title: String },
    ReplaceData { data: Value },
    ReplaceAssets { assets: Vec<Value> },
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WorkDocumentCommit {
    pub item_id: String,
    pub expected_revision: u64,
    pub operations: Vec<WorkOperation>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub origin: Option<WorkOrigin>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WorkTransferBegin {
    pub item_id: String,
    pub expected_revision: u64,
    pub total_bytes: usize,
    pub sha256: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub origin: Option<WorkOrigin>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum WorkItemCommand {
    Create {
        kind: WorkKind,
        #[serde(skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        team: Option<String>,
    },
    Select {
        item_id: String,
    },
    Rename {
        item_id: String,
        expected_revision: u64,
        title: String,
    },
    Duplicate {
        item_id: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        title: Option<String>,
    },
    Versions {
        item_id: String,
    },
    Checkpoint {
        item_id: String,
        name: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        revision: Option<u64>,
    },
    Restore {
        item_id: String,
        revision: u64,
        expected_revision: u64,
    },
    ConversionReport {
        item_id: String,
    },
    ConvertLegacy {
        item_id: String,
    },
    Convert {
        item_id: String,
        target_kind: WorkKind,
        #[serde(skip_serializing_if = "Option::is_none")]
        options: Option<Value>,
        #[serde(skip_serializing_if = "Option::is_none")]
        selection: Option<Value>,
        #[serde(skip_serializing_if = "Option::is_none")]
        preview: Option<bool>,
    },
    ConvertArtifact {
        item_id: String,
        target_kind: WorkKind,
        selection: Value,
    },
    PackageExport {
        item_id: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        revision: Option<u64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        include_history: Option<bool>,
    },
    PackageImport {},
    ImportOffice {
        #[serde(skip_serializing_if = "Option::is_none")]
        kind: Option<WorkKind>,
        #[serde(skip_serializing_if = "Option::is_none")]
        item_id: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        review_token: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        accept: Option<bool>,
        #[serde(skip_serializing_if = "Option::is_none")]
        reference: Option<bool>,
    },
    Sources {
        item_id: String,
    },
    ImportSources {
        item_id: String,
    },
    MediaDerivative {
        item_id: String,
        asset_id: String,
        kind: WorkDerivativeKind,
    },
    MediaDerivatives {
        item_id: String,
        asset_id: String,
    },
    Propose {
        item_id: String,
        revision: u64,
        selection: Value,
        instruction: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        source_ids: Option<Vec<String>>,
    },
    Proposals {
        item_id: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        proposal_id: Option<String>,
    },
    ApplyProposal {
        item_id: String,
        proposal_id: String,
        expected_revision: u64,
    },
    DiscardProposal {
        item_id: String,
        proposal_id: String,
    },
    StopProposal {
        item_id: String,
        proposal_id: String,
    },
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WorkDerivativeKind {
    Thumbnail,
    Proxy,
    Waveform,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WorkTemplateAction {
    List,
    Save,
    Favorite,
    Remove,
    Create,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum WorkTemplateCommand {
    Templates {
        #[serde(skip_serializing_if = "Option::is_none")]
        action: Option<WorkTemplateAction>,
        #[serde(skip_serializing_if = "Option::is_none")]
        item_id: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        template_id: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        favorite: Option<bool>,
        #[serde(skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        category: Option<String>,
    },
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WorkAssetAction {
    List,
    Favorite,
    Use,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum WorkAssetCommand {
    Assets {
        item_id: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        action: Option<WorkAssetAction>,
        #[serde(skip_serializing_if = "Option::is_none")]
        asset_id: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        favorite: Option<bool>,
    },
    ImportAssets {
        item_id: String,
    },
    RenameAsset {
        item_id: String,
        asset_id: String,
        name: String,
    },
    RemoveAsset {
        item_id: String,
        asset_id: String,
    },
    RelinkAsset {
        item_id: String,
        asset_id: String,
    },
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WorkBrandAction {
    List,
    Save,
    Remove,
    Prepare,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum WorkBrandCommand {
    Brands {
        #[serde(skip_serializing_if = "Option::is_none")]
        action: Option<WorkBrandAction>,
        #[serde(skip_serializing_if = "Option::is_none")]
        item_id: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        brand_id: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        kit: Option<Value>,
    },
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WorkExportFormat {
    Png,
    Jpeg,
    Jpg,
    Webp,
    Pdf,
    Json,
    Pptx,
    Docx,
    Mp4,
    Gif,
    Srt,
    Vtt,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum WorkJobCommand {
    Jobs {
        #[serde(skip_serializing_if = "Option::is_none")]
        item_id: Option<String>,
    },
    CancelJob {
        item_id: String,
        job_id: String,
    },
    RetryJob {
        item_id: String,
        job_id: String,
    },
    OpenJob {
        item_id: String,
        job_id: String,
    },
    ExportCapabilities {
        item_id: String,
    },
    Export {
        item_id: String,
        revision: u64,
        format: WorkExportFormat,
        #[serde(skip_serializing_if = "Option::is_none")]
        settings: Option<Value>,
    },
    Present {
        item_id: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        slide_index: Option<u32>,
        #[serde(skip_serializing_if = "Option::is_none")]
        display_id: Option<Value>,
    },
    PresenterSlide {
        item_id: String,
        index: u32,
    },
    ClosePresenter {
        item_id: String,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "method", content = "params", deny_unknown_fields)]
pub enum WorkRequest {
    #[serde(rename = "work.library.read")]
    LibraryRead(WorkLibraryRead),
    #[serde(rename = "work.document.read")]
    DocumentRead(WorkDocumentRead),
    #[serde(rename = "work.document.readChunk")]
    DocumentReadChunk(WorkReadChunkRequest),
    #[serde(rename = "work.document.commit")]
    DocumentCommit(WorkDocumentCommit),
    #[serde(rename = "work.document.transfer.begin")]
    TransferBegin(WorkTransferBegin),
    #[serde(rename = "work.document.transfer.chunk")]
    TransferChunk(WorkTransferChunk),
    #[serde(rename = "work.document.transfer.commit")]
    TransferCommit(WorkHandle),
    #[serde(rename = "work.document.transfer.cancel")]
    TransferCancel(WorkHandle),
    #[serde(rename = "work.item.command")]
    ItemCommand(WorkItemCommand),
    #[serde(rename = "work.templates.command")]
    TemplatesCommand(WorkTemplateCommand),
    #[serde(rename = "work.assets.command")]
    AssetsCommand(WorkAssetCommand),
    #[serde(rename = "work.brands.command")]
    BrandsCommand(WorkBrandCommand),
    #[serde(rename = "work.jobs.command")]
    JobsCommand(WorkJobCommand),
}
impl WorkRequest {
    pub fn validate(&self) -> Result<(), &'static str> {
        let value = serde_json::to_value(self).map_err(|_| "Work wire serialization failed")?;
        let params = &value["params"];
        if serde_json::to_vec(params)
            .map_err(|_| "Work serialization failed")?
            .len()
            > WORK_INLINE_BYTES
        {
            return Err("inline Work request exceeds budget");
        }
        // Domain content validation stays in the existing Work implementation.
        for key in [
            "itemId",
            "handle",
            "jobId",
            "templateId",
            "assetId",
            "brandId",
            "reviewToken",
        ] {
            if params
                .get(key)
                .is_some_and(|v| !v.as_str().is_some_and(identity))
            {
                return Err("invalid Work identity");
            }
        }
        for key in ["revision", "expectedRevision"] {
            if !matches!(self, Self::LibraryRead(_))
                && params
                    .get(key)
                    .is_some_and(|v| !v.as_u64().is_some_and(|v| v <= MAX_SAFE_REVISION))
            {
                return Err("invalid source document revision");
            }
        }
        match self {
            Self::LibraryRead(p)
                if p.page_size.is_some_and(|s| s == 0 || s > 100)
                    || p.library_view.as_ref().is_some_and(|view| view.is_empty() || view.len() > 64
                        || !view.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')))
                    || p.query
                        .as_ref()
                        .is_some_and(|s| s.encode_utf16().count() > 500) =>
            {
                Err("invalid Work page bounds")
            }
            Self::DocumentRead(p)
                if p.inline_budget
                    .is_some_and(|n| n == 0 || n > WORK_INLINE_BYTES) =>
            {
                Err("invalid inline budget")
            }
            Self::TransferBegin(p)
                if p.total_bytes == 0
                    || p.total_bytes > MAX_DOCUMENT_BYTES
                    || p.sha256.len() != 64
                    || !p
                        .sha256
                        .bytes()
                        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) =>
            {
                Err("invalid staged size or hash")
            }
            Self::TransferChunk(p) if p.text.is_empty() || p.text.len() > WORK_CHUNK_BYTES => {
                Err("invalid staged chunk size")
            }
            Self::DocumentCommit(p) if p.operations.is_empty() || p.operations.len() > 100 => {
                Err("invalid operation count")
            }
            _ => Ok(()),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WorkLibraryPage {
    pub revision: Revision,
    pub items: Vec<Value>,
    pub next_cursor: Option<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WorkSnapshotHandle {
    pub handle: String,
    pub total_bytes: usize,
    pub sha256: String,
    pub revision: Option<u64>,
    pub recovered: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WorkReadChunk {
    pub text: String,
    pub next_cursor: Option<usize>,
    pub revision: Option<u64>,
}
impl WorkReadChunk {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.text.len() > WORK_CHUNK_BYTES
            || self.revision.is_some_and(|r| r > MAX_SAFE_REVISION)
        {
            Err("Work chunk exceeds wire bounds")
        } else {
            Ok(())
        }
    }
}
