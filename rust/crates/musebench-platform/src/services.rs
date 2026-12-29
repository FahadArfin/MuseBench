//! Closed native-only service boundary. This module grants neither profile leases
//! nor browser authority. Callers establish native action authority before entry.
use serde::{ser::SerializeMap, Deserialize, Serialize, Serializer};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
};

pub const MAX_TEXT_BYTES: usize = 1_048_576;
pub const WORK_MEDIA_SELECTION_LIMIT: usize = 32;
pub const CODE_DRAFT_IMAGE_LIMIT: usize = 4;
pub const CODE_DRAFT_IMAGE_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "webp"];
pub const WORK_SOURCE_EXTENSIONS: &[&str] = &["csv", "json", "md", "txt", "png", "jpg", "jpeg", "webp"];
pub const WORK_MEDIA_EXTENSIONS: &[&str] = &[
    "png", "jpg", "jpeg", "webp", "mp4", "mov", "webm", "mkv", "m4a", "mp3", "aac", "ogg", "wav",
];
pub const DOCUMENT_OFFICE_EXTENSIONS: &[&str] = &["pdf", "docx", "pptx"];
pub const DOCUMENT_TEXT_EXTENSIONS: &[&str] = &[
    "md", "markdown", "txt", "json", "csv", "tsv", "yaml", "yml", "xml", "tex", "log",
];
include!("html_resource_mime.rs");
pub const DOCUMENT_HTML_EXTENSIONS: &[&str] = &["html","htm"];
pub const DOCUMENT_IMAGE_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "webp", "gif", "svg", "avif"];
pub const DOCUMENT_CODE_EXTENSIONS: &[&str] = &["css","js","mjs","cjs","ts","mts","cts","tsx","jsx","rs"];
pub const DOCUMENT_TEXT_LIMIT: u64 = 2 * 1024 * 1024;
pub const DOCUMENT_SNAPSHOT_LIMIT: u64 = 100 * 1024 * 1024;
pub const DOCUMENT_SOURCE_EXCERPT: usize = 256 * 1024;

pub fn document_preview_filters() -> Vec<FileFilter> {
    [("PDF, Word and PowerPoint", DOCUMENT_OFFICE_EXTENSIONS),
     ("Markdown and text documents", DOCUMENT_TEXT_EXTENSIONS),
     ("HTML pages",DOCUMENT_HTML_EXTENSIONS), ("Images",DOCUMENT_IMAGE_EXTENSIONS),("Source code",DOCUMENT_CODE_EXTENSIONS)]
        .into_iter().map(|(name, exts)| FileFilter {
            name: name.into(), extensions: exts.iter().map(|ext| (*ext).to_owned()).collect()
        }).collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocumentPreviewKind { Binary, Markdown, Text, Html, Image }

pub fn document_preview_kind(extension: &str) -> Option<DocumentPreviewKind> {
    if DOCUMENT_OFFICE_EXTENSIONS.iter().any(|v| extension.eq_ignore_ascii_case(v)) {
        Some(DocumentPreviewKind::Binary)
    } else if DOCUMENT_IMAGE_EXTENSIONS.iter().any(|v|extension.eq_ignore_ascii_case(v)) {
        Some(DocumentPreviewKind::Image)
    } else if DOCUMENT_HTML_EXTENSIONS.iter().any(|v|extension.eq_ignore_ascii_case(v)) {
        Some(DocumentPreviewKind::Html)
    } else if ["md", "markdown"].iter().any(|v| extension.eq_ignore_ascii_case(v)) {
        Some(DocumentPreviewKind::Markdown)
    } else if DOCUMENT_TEXT_EXTENSIONS.iter().chain(DOCUMENT_CODE_EXTENSIONS).any(|v| extension.eq_ignore_ascii_case(v)) {
        Some(DocumentPreviewKind::Text)
    } else {
        None
    }
}
const MAX_GRANTS: usize = 256;
const MAX_ACTIONS: usize = 4096;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NativeActionContext {
    pub generation: u64,
    pub window_id: String,
    pub action_id: String,
}

/// This context is intentionally not convertible into NativeActionContext.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BrowserActionContext {
    pub generation: u64,
    pub view_id: String,
    pub navigation_epoch: u64,
    pub origin: String,
    pub user_gesture: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FilePurpose {
    WorkImport,
    WorkSources,
    WorkMedia,
    WorkExport,
    WorkRecoveryExport,
    WorkBackupCopy,
    ProjectRecoveryCopy,
    SpacesContentExport,
    SpacesContentImport,
    PersonalPinsImport,
    SiteImageImport,
    SiteFontImport,
    FinanceCsv,
    CodeImage,
    CodeDraftImages,
    CodeConversation,
    ProjectContext,
    DocumentPreview,
    DocumentCopy,
    MuseExecutable,
    GoalValidationNode,
    CodeTranscript,
    ImportedTranscript,
    CodeFilteredTranscript,
    CodeTerminalOutput,
    ProjectTextCopy,
    ProjectOpen,
    SiteFolder,
    PreferencesExportFolder,
    PersonalPinsExportFolder,
    WorkExportFolder,
    FinanceExportFolder,
    SitesExportFolder,
    CodeExportFolder,
    DownloadSave,
}

#[cfg(test)]
#[test]
fn personal_pins_import_accepts_only_json_open_requests() {
    let json = vec![FileFilter { name: "Pins".into(), extensions: vec!["json".into()] }];
    assert!(PlatformRequest::PickOpen { purpose: FilePurpose::PersonalPinsImport, filters: json.clone() }.valid());
    assert!(!PlatformRequest::PickSave { purpose: FilePurpose::PersonalPinsImport, suggested_name: "pins.json".into(), filters: json }.valid());
    assert!(!PlatformRequest::PickOpen { purpose: FilePurpose::PersonalPinsImport, filters: vec![] }.valid());
}

#[cfg(test)]
#[test]
fn project_recovery_save_is_a_separate_text_only_purpose() {
    let filters=vec![FileFilter{name:"Text".into(),extensions:vec!["txt".into()]}];
    let request=|purpose,name:&str,filters:Vec<FileFilter>|PlatformRequest::PickSave {purpose,suggested_name:name.into(),filters};
    assert!(request(FilePurpose::ProjectRecoveryCopy,"MuseBench-project-recovery.txt",filters.clone()).valid());
    assert!(!request(FilePurpose::ProjectRecoveryCopy,"other.txt",filters.clone()).valid());
    assert!(!request(FilePurpose::ProjectRecoveryCopy,"MuseBench-project-recovery.txt",vec![FileFilter{name:"Other".into(),extensions:vec!["bin".into()]}]).valid());
    assert!(!PlatformRequest::PickOpen {purpose:FilePurpose::ProjectRecoveryCopy,filters:filters.clone()}.valid());
    assert!(request(FilePurpose::ProjectTextCopy,"MuseBench-project-text.txt",vec![FileFilter{name:"Plain text (UTF-8)".into(),extensions:vec!["txt".into()]}]).valid());
}

#[cfg(test)]
#[test]
fn work_backup_save_has_its_own_fresh_output_purpose() {
    let filters=vec![FileFilter{name:"Backup".into(),extensions:vec!["bin".into()]}];
    let request=|purpose|PlatformRequest::PickSave {purpose,suggested_name:"MuseBench-recovered-export.bin".into(),filters:filters.clone()};
    assert!(request(FilePurpose::WorkBackupCopy).valid());
    assert!(!request(FilePurpose::WorkRecoveryExport).valid());
    assert!(!PlatformRequest::PickOpen {purpose:FilePurpose::WorkBackupCopy,filters}.valid());
}

#[cfg(test)]
#[test]
fn research_rtf_save_has_a_specific_suggested_name_and_filter() {
    let filters=vec![FileFilter{name:"Rich text".into(),extensions:vec!["rtf".into()]}];
    let request=|name:&str, filters:Vec<FileFilter>| PlatformRequest::PickSave { purpose:FilePurpose::WorkRecoveryExport,suggested_name:name.into(),filters };
    assert!(request("MuseBench-research-response.rtf",filters.clone()).valid());
    assert!(!request("other.rtf",filters.clone()).valid());
    assert!(!PlatformRequest::PickOpen { purpose:FilePurpose::WorkRecoveryExport,filters }.valid());
}

#[cfg(test)]
#[test]
fn imported_transcript_only_admits_matching_save_formats() {
    for extension in ["md", "zip"] {
        let filters=vec![FileFilter{name:"Export".into(),extensions:vec![extension.into()]}];
        let suggested_name=format!("MuseBench-imported-conversation.{extension}");
        assert!(PlatformRequest::PickSave{purpose:FilePurpose::ImportedTranscript,suggested_name,filters:filters.clone()}.valid());
        assert!(!PlatformRequest::PickOpen{purpose:FilePurpose::ImportedTranscript,filters}.valid());
    }
    assert!(!PlatformRequest::PickSave{purpose:FilePurpose::ImportedTranscript,suggested_name:"other.md".into(),filters:vec![FileFilter{name:"Export".into(),extensions:vec!["md".into()]}]}.valid());
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileFilter {
    pub name: String,
    pub extensions: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DictationCommand {
    Start,
    Stop,
    Cancel,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NotificationPreferences {
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum PlatformRequest {
    PickOpen {
        purpose: FilePurpose,
        filters: Vec<FileFilter>,
    },
    PickSave {
        purpose: FilePurpose,
        suggested_name: String,
        filters: Vec<FileFilter>,
    },
    ClipboardReadText {},
    ClipboardWriteText {
        text: String,
    },
    ExternalOpen {
        destination: String,
    },
    DownloadCancel {
        download_id: String,
    },
    Dictation {
        command: DictationCommand,
    },
    Notifications {
        preferences: NotificationPreferences,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum PlatformReply {
    WorkSourceGrants { grant_ids: Vec<String> },
    WorkMediaGrants { grant_ids: Vec<String> },
    CodeDraftImageGrants { grant_ids: Vec<String> },
    FileGrant {
        grant_id: String,
        purpose: FilePurpose,
    },
    Text {
        text: String,
    },
    Acknowledged,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum UnavailableReason {
    CapabilityMissing,
    CapabilityUnavailable,
    GrantUnavailable,
}

#[derive(Debug, PartialEq, Eq)]
pub enum PlatformOutcome<T> {
    Completed(T),
    Cancelled,
    Denied,
    Unavailable(UnavailableReason),
    Unknown(String),
}
impl<T: Serialize> Serialize for PlatformOutcome<T> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(None)?;
        match self {
            Self::Completed(value) => {
                map.serialize_entry("status", "completed")?;
                map.serialize_entry("value", value)?;
            }
            Self::Cancelled => map.serialize_entry("status", "cancelled")?,
            Self::Denied => map.serialize_entry("status", "denied")?,
            Self::Unavailable(reason) => {
                map.serialize_entry("status", "unavailable")?;
                map.serialize_entry("reason", reason)?;
            }
            Self::Unknown(id) => {
                map.serialize_entry("status", "unknown")?;
                map.serialize_entry("operationId", id)?;
            }
        }
        map.end()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlatformError {
    Denied,
    Unavailable,
}
impl std::fmt::Display for PlatformError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Denied => "denied",
            Self::Unavailable => "unavailable",
        })
    }
}
impl std::error::Error for PlatformError {}

/// Host-only path wrapper, deliberately neither Clone nor Serialize. An issue
/// does not validate/open a path: consumption must run the host validator again.
/// The actual host must retain validated file handles to prevent path-swap races.
pub struct OwnedFile {
    path: PathBuf,
}
impl OwnedFile {
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }
    pub fn path(&self) -> &Path {
        &self.path
    }
}
impl std::fmt::Debug for OwnedFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("OwnedFile([host-only])")
    }
}

#[derive(Debug)]
pub struct FileGrant {
    pub id: String,
    pub purpose: FilePurpose,
    pub owner_id: String,
    pub expires_at: u64,
    pub remaining_uses: u8,
}
struct StoredGrant {
    purpose: FilePurpose,
    owner_id: String,
    expires_at: u64,
    file: OwnedFile,
}
type FileValidator = dyn FnMut(&OwnedFile, FilePurpose) -> Result<(), PlatformError>;
pub struct FileGrantStore {
    grants: HashMap<String, StoredGrant>,
    now: Box<dyn Fn() -> u64>,
    validate: Box<FileValidator>,
}
impl FileGrantStore {
    pub fn new(
        now: impl Fn() -> u64 + 'static,
        validate: impl FnMut(&OwnedFile, FilePurpose) -> Result<(), PlatformError> + 'static,
    ) -> Self {
        Self {
            grants: HashMap::new(),
            now: Box::new(now),
            validate: Box::new(validate),
        }
    }
    pub fn issue(
        &mut self,
        owner_id: &str,
        purpose: FilePurpose,
        file: OwnedFile,
        ttl_ms: u64,
    ) -> Result<FileGrant, PlatformError> {
        if !identifier(owner_id) || ttl_ms == 0 || ttl_ms > 60_000 {
            return Err(PlatformError::Denied);
        }
        let now = (self.now)();
        let expires_at = now.checked_add(ttl_ms).ok_or(PlatformError::Denied)?;
        self.grants.retain(|_, grant| grant.expires_at > now);
        if self.grants.len() >= MAX_GRANTS {
            return Err(PlatformError::Unavailable);
        }
        let id = opaque_id()?;
        self.grants.insert(
            id.clone(),
            StoredGrant {
                purpose,
                owner_id: owner_id.into(),
                expires_at,
                file,
            },
        );
        Ok(FileGrant {
            id,
            purpose,
            owner_id: owner_id.into(),
            expires_at,
            remaining_uses: 1,
        })
    }
    pub fn consume(
        &mut self,
        owner_id: &str,
        grant_id: &str,
        purpose: FilePurpose,
    ) -> Result<OwnedFile, PlatformError> {
        let grant = self.grants.get(grant_id).ok_or(PlatformError::Denied)?;
        if grant.owner_id != owner_id || grant.purpose != purpose {
            return Err(PlatformError::Denied);
        }
        // Burn before host validation: failed filesystem checks never permit retry.
        let grant = self.grants.remove(grant_id).ok_or(PlatformError::Denied)?;
        if grant.expires_at <= (self.now)() {
            return Err(PlatformError::Denied);
        }
        (self.validate)(&grant.file, grant.purpose)?;
        Ok(grant.file)
    }
    pub fn revoke_owner(&mut self, owner_id: &str) {
        self.grants.retain(|_, grant| grant.owner_id != owner_id);
    }
}

/// A closed host reply; filesystem objects have no wire serializer.
#[derive(Debug)]
pub enum NativeReply {
    Picked(OwnedFile),
    WorkSources(Vec<OwnedFile>),
    WorkMedia(Vec<OwnedFile>),
    CodeDraftImages(Vec<OwnedFile>),
    Text(String),
    Acknowledged,
}
pub trait NativeCapabilities {
    fn request(
        &mut self,
        _context: &NativeActionContext,
        _request: &PlatformRequest,
    ) -> PlatformOutcome<NativeReply> {
        PlatformOutcome::Unavailable(UnavailableReason::CapabilityMissing)
    }
}
#[derive(Default)]
pub struct NoCapabilities;
impl NativeCapabilities for NoCapabilities {}

pub struct PlatformService<H: NativeCapabilities> {
    generation: u64,
    host: H,
    grants: FileGrantStore,
    actions: HashSet<(String, String)>,
}
impl<H: NativeCapabilities> PlatformService<H> {
    pub fn new(generation: u64, host: H, grants: FileGrantStore) -> Self {
        Self {
            generation,
            host,
            grants,
            actions: HashSet::new(),
        }
    }
    pub fn grants_mut(&mut self) -> &mut FileGrantStore {
        &mut self.grants
    }
    pub fn request(
        &mut self,
        context: NativeActionContext,
        request: PlatformRequest,
    ) -> PlatformOutcome<PlatformReply> {
        if self.generation == 0
            || self.generation > 9_007_199_254_740_991
            || context.generation != self.generation
            || !identifier(&context.window_id)
            || !identifier(&context.action_id)
            || !request.valid()
        {
            return PlatformOutcome::Denied;
        }
        let key = (context.window_id.clone(), context.action_id.clone());
        if self.actions.len() >= MAX_ACTIONS || !self.actions.insert(key) {
            return PlatformOutcome::Denied;
        }
        let operation_id = match opaque_id() {
            Ok(id) => id,
            Err(_) => {
                return PlatformOutcome::Unavailable(UnavailableReason::CapabilityUnavailable)
            }
        };
        match self.host.request(&context, &request) {
            PlatformOutcome::Completed(reply) => match (&request, reply) {
                (PlatformRequest::PickOpen { purpose: purpose @ FilePurpose::WorkSources, .. }, NativeReply::WorkSources(files))
                | (PlatformRequest::PickOpen { purpose: purpose @ FilePurpose::WorkMedia, .. }, NativeReply::WorkMedia(files))
                | (PlatformRequest::PickOpen { purpose: purpose @ FilePurpose::CodeDraftImages, .. }, NativeReply::CodeDraftImages(files)) => {
                    let limit = match purpose {
                        FilePurpose::CodeDraftImages => CODE_DRAFT_IMAGE_LIMIT,
                        FilePurpose::WorkMedia => WORK_MEDIA_SELECTION_LIMIT,
                        _ => 8,
                    };
                    if !(1..=limit).contains(&files.len()) {
                        return PlatformOutcome::Denied;
                    }
                    let mut grant_ids = Vec::with_capacity(files.len());
                    for file in files {
                        match self.grants.issue(&context.window_id, *purpose, file, 30_000) {
                            Ok(grant) => grant_ids.push(grant.id),
                            Err(_) => {
                                for id in grant_ids { self.grants.grants.remove(&id); }
                                return PlatformOutcome::Denied;
                            }
                        }
                    }
                    PlatformOutcome::Completed(match purpose {
                        FilePurpose::CodeDraftImages => PlatformReply::CodeDraftImageGrants { grant_ids },
                        FilePurpose::WorkMedia => PlatformReply::WorkMediaGrants { grant_ids },
                        _ => PlatformReply::WorkSourceGrants { grant_ids },
                    })
                }
                (PlatformRequest::PickOpen { purpose: FilePurpose::WorkSources | FilePurpose::WorkMedia | FilePurpose::CodeDraftImages, .. }, _) =>
                    PlatformOutcome::Denied,

                (
                    PlatformRequest::PickOpen { purpose, .. }
                    | PlatformRequest::PickSave { purpose, .. },
                    NativeReply::Picked(file),
                ) => {
                    match self
                        .grants
                        .issue(&context.window_id, *purpose, file, 30_000)
                    {
                        Ok(grant) => PlatformOutcome::Completed(PlatformReply::FileGrant {
                            grant_id: grant.id,
                            purpose: *purpose,
                        }),
                        Err(_) => PlatformOutcome::Unavailable(UnavailableReason::GrantUnavailable),
                    }
                }
                (PlatformRequest::ClipboardReadText {}, NativeReply::Text(text))
                    if bounded_text(&text, MAX_TEXT_BYTES) =>
                {
                    PlatformOutcome::Completed(PlatformReply::Text { text })
                }
                (
                    PlatformRequest::ClipboardWriteText { .. }
                    | PlatformRequest::ExternalOpen { .. }
                    | PlatformRequest::DownloadCancel { .. }
                    | PlatformRequest::Dictation { .. }
                    | PlatformRequest::Notifications { .. },
                    NativeReply::Acknowledged,
                ) => PlatformOutcome::Completed(PlatformReply::Acknowledged),
                _ => PlatformOutcome::Unknown(operation_id),
            },
            PlatformOutcome::Cancelled => PlatformOutcome::Cancelled,
            PlatformOutcome::Denied => PlatformOutcome::Denied,
            PlatformOutcome::Unavailable(reason) => PlatformOutcome::Unavailable(reason),
            // Never echo host operation strings (which may contain paths/secrets).
            PlatformOutcome::Unknown(_) => PlatformOutcome::Unknown(operation_id),
        }
    }
}

#[cfg(test)]
#[test]
fn work_source_picker_accepts_static_webp_filter_only_with_supported_extensions() {
    let request = |extensions: &[&str]| PlatformRequest::PickOpen {
        purpose: FilePurpose::WorkSources,
        filters: vec![FileFilter { name: "Work sources".into(),
            extensions: extensions.iter().map(|s| s.to_string()).collect() }],
    };
    assert!(request(WORK_SOURCE_EXTENSIONS).valid());
    assert!(request(&["csv", "json", "md", "txt"]).valid());
    assert!(request(&["csv", "json", "md", "txt", "png", "jpg", "jpeg"]).valid());
    assert!(!request(&["csv", "json", "md", "txt", "png", "jpg", "jpeg", "webp", "exe"]).valid());
}

#[cfg(test)]
#[test]
fn saved_native_image_picker_grants_are_bounded_single_use_and_purpose_bound() {
    struct Images(usize);
    impl NativeCapabilities for Images {
        fn request(&mut self, _: &NativeActionContext, _: &PlatformRequest) -> PlatformOutcome<NativeReply> {
            let files = (0..self.0).map(|i| OwnedFile::new(PathBuf::from(format!("{i}.png")))).collect();
            PlatformOutcome::Completed(NativeReply::CodeDraftImages(files))
        }
    }
    let purpose = FilePurpose::CodeDraftImages;
    let request = |extensions: &[&str]| PlatformRequest::PickOpen {
        purpose, filters: vec![FileFilter {
            name: "Draft images".into(),
            extensions: extensions.iter().map(|s| s.to_string()).collect(),
        }],
    };
    assert!(!request(&["png", "exe"]).valid());
    let owner = NativeActionContext {
        generation: 1, window_id: "draft".into(), action_id: "choose".into(),
    };
    let service = |n| PlatformService::new(1, Images(n), FileGrantStore::new(|| 0, |_, _| Ok(())));
    for n in [0, CODE_DRAFT_IMAGE_LIMIT + 1] {
        assert!(matches!(service(n).request(owner.clone(), request(CODE_DRAFT_IMAGE_EXTENSIONS)), PlatformOutcome::Denied));
    }
    let mut host = service(CODE_DRAFT_IMAGE_LIMIT);
    let PlatformOutcome::Completed(PlatformReply::CodeDraftImageGrants { grant_ids }) =
        host.request(owner, request(CODE_DRAFT_IMAGE_EXTENSIONS)) else { panic!("Expected image grants") };
    assert_eq!(grant_ids.len(), CODE_DRAFT_IMAGE_LIMIT);
    for id in grant_ids {
        assert!(host.grants_mut().consume("other", &id, purpose).is_err());
        assert!(host.grants_mut().consume("draft", &id, FilePurpose::CodeImage).is_err());
        assert!(host.grants_mut().consume("draft", &id, purpose).is_ok());
        assert!(host.grants_mut().consume("draft", &id, purpose).is_err());
    }
}

#[cfg(test)]
#[test]
fn personal_pins_folder_grant_is_owner_and_purpose_bound() {
    let mut grants = FileGrantStore::new(|| 0, |_, _| Ok(()));
    let grant = grants.issue("pins", FilePurpose::PersonalPinsExportFolder,
        OwnedFile::new(PathBuf::from("chosen-folder")), 1000).unwrap();
    assert!(grants.consume("other", &grant.id, FilePurpose::PersonalPinsExportFolder).is_err());
    assert!(grants.consume("pins", &grant.id, FilePurpose::PreferencesExportFolder).is_err());
    assert!(grants.consume("pins", &grant.id, FilePurpose::FinanceExportFolder).is_err());
    assert!(grants.consume("pins", &grant.id, FilePurpose::PersonalPinsExportFolder).is_ok());
    assert!(grants.consume("pins", &grant.id, FilePurpose::PersonalPinsExportFolder).is_err());
    assert!(!PlatformRequest::PickSave { purpose: FilePurpose::PersonalPinsExportFolder,
        suggested_name: "pins".into(), filters: vec![] }.valid());
}

#[cfg(test)]
#[test]
fn work_folder_grant_is_owner_and_purpose_bound() {
    let mut grants = FileGrantStore::new(|| 0, |_, _| Ok(()));
    let grant = grants.issue("work", FilePurpose::WorkExportFolder,
        OwnedFile::new(PathBuf::from("chosen-folder")), 1000).unwrap();
    assert!(grants.consume("other", &grant.id, FilePurpose::WorkExportFolder).is_err());
    assert!(grants.consume("work", &grant.id, FilePurpose::PreferencesExportFolder).is_err());
    assert!(grants.consume("work", &grant.id, FilePurpose::FinanceExportFolder).is_err());
    assert!(grants.consume("work", &grant.id, FilePurpose::WorkExportFolder).is_ok());
    assert!(grants.consume("work", &grant.id, FilePurpose::WorkExportFolder).is_err());
    assert!(!PlatformRequest::PickSave { purpose: FilePurpose::WorkExportFolder,
        suggested_name: "work".into(), filters: vec![] }.valid());
}

fn opaque_id() -> Result<String, PlatformError> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|_| PlatformError::Unavailable)?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}
fn identifier(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.:-".contains(&b))
}
fn bounded_text(value: &str, max: usize) -> bool {
    value.len() <= max && !value.contains('\0')
}
fn valid_filters(filters: &[FileFilter]) -> bool {
    filters.len() <= 16
        && filters.iter().all(|filter| {
            !filter.name.is_empty()
                && bounded_text(&filter.name, 80)
                && !filter.extensions.is_empty()
                && filter.extensions.len() <= 16
                && filter.extensions.iter().all(|e| {
                    !e.is_empty() && e.len() <= 16 && e.bytes().all(|b| b.is_ascii_alphanumeric())
                })
        })
}
fn valid_destination(value: &str) -> bool {
    if !bounded_text(value, 8192)
        || value
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || c == '\\')
    {
        return false;
    }
    let Some(rest) = value.strip_prefix("https://") else {
        return false;
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    !host.is_empty()
        && host.len() <= 253
        && host.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
}
impl PlatformRequest {
    pub fn valid(&self) -> bool {
        match self {
            Self::PickOpen { purpose: FilePurpose::CodeFilteredTranscript, .. } => false,
            Self::PickSave { purpose: FilePurpose::CodeFilteredTranscript, suggested_name, filters } =>
                suggested_name == "MuseBench-chat-filtered.md" && valid_filters(filters)
                    && matches!(filters.as_slice(), [filter] if filter.extensions.as_slice() == ["md"]),
            Self::PickOpen { purpose: FilePurpose::CodeTerminalOutput, .. } => false,
            Self::PickOpen { purpose: FilePurpose::ImportedTranscript, .. } => false,
            Self::PickOpen { purpose: FilePurpose::WorkBackupCopy, .. } => false,
            Self::PickOpen { purpose: FilePurpose::ProjectRecoveryCopy, .. } => false,
            Self::PickSave { purpose: FilePurpose::ProjectRecoveryCopy, suggested_name, filters } =>
                suggested_name == "MuseBench-project-recovery.txt" && valid_filters(filters)
                    && matches!(filters.as_slice(), [filter] if filter.extensions.as_slice()==["txt"]),
            Self::PickSave { purpose: FilePurpose::WorkBackupCopy, suggested_name, filters } =>
                suggested_name == "MuseBench-recovered-export.bin" && valid_filters(filters)
                    && matches!(filters.as_slice(), [filter] if filter.extensions.as_slice()==["bin"]),
            Self::PickSave { purpose: FilePurpose::ImportedTranscript, suggested_name, filters } =>
                valid_filters(filters) && matches!(filters.as_slice(), [f]
                    if f.extensions.as_slice() == ["md"] && suggested_name == "MuseBench-imported-conversation.md"
                    || f.extensions.as_slice() == ["zip"] && suggested_name == "MuseBench-imported-conversation.zip"),
            Self::PickSave { purpose: FilePurpose::CodeTerminalOutput, suggested_name, filters } =>
                suggested_name == "MuseBench-terminal-output.txt" && valid_filters(filters)
                    && matches!(filters.as_slice(), [filter] if filter.extensions.as_slice() == ["txt"]),
            Self::PickOpen { purpose: FilePurpose::ProjectTextCopy, .. } => false,
            Self::PickSave { purpose: FilePurpose::ProjectTextCopy, suggested_name, filters } =>
                suggested_name == "MuseBench-project-text.txt" && valid_filters(filters)
                    && matches!(filters.as_slice(), [filter] if filter.name == "Plain text (UTF-8)" && filter.extensions.as_slice() == ["txt"]),
            Self::PickOpen { purpose: FilePurpose::ProjectContext, filters } =>
                valid_filters(filters) && matches!(filters.as_slice(), [f] if f.extensions.as_slice() == ["txt","md"]),
            Self::PickSave { purpose: FilePurpose::ProjectContext, .. } => false,
            Self::PickOpen { purpose: FilePurpose::WorkSources, filters } =>
                valid_filters(filters) && matches!(filters.as_slice(), [f] if f.extensions.as_slice() == ["csv","json","md","txt"] || f.extensions.as_slice() == ["csv","json","md","txt","png","jpg","jpeg"] || f.extensions.as_slice() == WORK_SOURCE_EXTENSIONS),
            Self::PickOpen { purpose: FilePurpose::WorkMedia, filters } =>
                valid_filters(filters) && matches!(filters.as_slice(), [f] if f.extensions.as_slice() == WORK_MEDIA_EXTENSIONS),
            Self::PickOpen { purpose: FilePurpose::CodeDraftImages, filters } =>
                valid_filters(filters) && matches!(filters.as_slice(), [f] if f.extensions.as_slice() == CODE_DRAFT_IMAGE_EXTENSIONS),
            Self::PickSave { purpose: FilePurpose::WorkSources | FilePurpose::WorkMedia | FilePurpose::CodeDraftImages, .. } => false,
            Self::PickOpen { purpose: FilePurpose::DocumentPreview, filters } => {
                valid_filters(filters) && match filters.as_slice() {
                    [office] => office.extensions.as_slice() == DOCUMENT_OFFICE_EXTENSIONS,
                    [office,text,html,image,source]=>office.extensions.as_slice()==DOCUMENT_OFFICE_EXTENSIONS
                        && text.extensions.as_slice()==DOCUMENT_TEXT_EXTENSIONS && html.extensions.as_slice()==DOCUMENT_HTML_EXTENSIONS
                        && image.extensions.as_slice()==DOCUMENT_IMAGE_EXTENSIONS && source.extensions.as_slice()==DOCUMENT_CODE_EXTENSIONS,
                    [office, text, html, image] => (image.extensions.as_slice() == DOCUMENT_IMAGE_EXTENSIONS || image.extensions.as_slice()==["png","jpg","jpeg","webp","gif","svg"])
                        && html.extensions.as_slice() == DOCUMENT_HTML_EXTENSIONS
                        && office.extensions.as_slice() == DOCUMENT_OFFICE_EXTENSIONS
                        && text.extensions.as_slice() == DOCUMENT_TEXT_EXTENSIONS,
                    [office, text, html] => html.extensions.as_slice() == DOCUMENT_HTML_EXTENSIONS && office.extensions.as_slice() == DOCUMENT_OFFICE_EXTENSIONS && text.extensions.as_slice() == DOCUMENT_TEXT_EXTENSIONS,
                    [office, text] => office.extensions.as_slice() == DOCUMENT_OFFICE_EXTENSIONS
                        && text.extensions.as_slice() == DOCUMENT_TEXT_EXTENSIONS,
                    _ => false,
                }
            }
            Self::PickSave { purpose: FilePurpose::DocumentPreview, .. } => false,
            Self::PickOpen { purpose: FilePurpose::DocumentCopy | FilePurpose::WorkRecoveryExport | FilePurpose::SpacesContentExport,.. }=>false,
            Self::PickSave { purpose:FilePurpose::SiteFontImport,.. }=>false,
            Self::PickOpen { purpose:FilePurpose::SiteFontImport,filters }=>
                valid_filters(filters) && matches!(filters.as_slice(),[filter] if filter.extensions.as_slice()==["woff","woff2","ttf","otf"]),
            Self::PickSave { purpose:FilePurpose::SiteImageImport,.. }=>false,
            Self::PickOpen { purpose:FilePurpose::SiteImageImport,filters }=>
                valid_filters(filters) && matches!(filters.as_slice(),[filter] if filter.extensions.as_slice()==["png","jpg","jpeg","webp","gif"]),
            Self::PickSave { purpose:FilePurpose::SpacesContentImport | FilePurpose::PersonalPinsImport,.. }=>false,
            Self::PickOpen { purpose:FilePurpose::SpacesContentImport | FilePurpose::PersonalPinsImport,filters }=>
                valid_filters(filters) && matches!(filters.as_slice(),[filter] if filter.extensions.as_slice()==["json"]),
            Self::PickSave { purpose:FilePurpose::SpacesContentExport,suggested_name,filters }=>{
                bounded_text(suggested_name,255)
                    && !suggested_name.chars().any(|c|c.is_control() || "\\/:*?\"<>|".contains(c))
                    && suggested_name.strip_suffix(".json").is_some_and(|stem|!stem.trim().is_empty() && !stem.starts_with('.'))
                    && valid_filters(filters) && matches!(filters.as_slice(),[filter] if filter.extensions.as_slice()==["json"])
            }
            Self::PickSave { purpose:FilePurpose::WorkRecoveryExport,suggested_name,filters }=>{
                bounded_text(suggested_name,255) && !suggested_name.chars().any(|c|c.is_control() || "\\/:*?\"<>|".contains(c))
                    && valid_filters(filters) && suggested_name.rsplit_once('.').is_some_and(|(stem,ext)|
                        !stem.is_empty() && (matches!(ext,"docx"|"pptx"|"pdf"|"png"|"jpeg"|"webp"|"gif"|"mp4"|"srt"|"vtt")
                            || ext == "xlsx" && stem == "MuseBench-original-office"
                            || ext == "rtf" && stem == "MuseBench-research-response")
                        && matches!(filters.as_slice(),[filter] if filter.extensions.len()==1 && filter.extensions[0]==ext))
            }
            Self::PickSave { purpose:FilePurpose::DocumentCopy,suggested_name,filters }=>{
                bounded_text(suggested_name,255) && !suggested_name.chars().any(|c|c.is_control() || "\\/:*?\"<>|".contains(c))
                    && valid_filters(filters) && suggested_name.rsplit_once('.').is_some_and(|(stem,ext)|!stem.is_empty() && document_preview_kind(ext).is_some()
                        && matches!(filters.as_slice(),[filter] if filter.extensions.len()==1 && filter.extensions[0].eq_ignore_ascii_case(ext)))
            }
            Self::PickOpen { purpose: FilePurpose::MuseExecutable | FilePurpose::GoalValidationNode, filters } => {
                matches!(filters.as_slice(), [filter] if filter.extensions.as_slice() == ["exe"]) && valid_filters(filters)
            }
            Self::PickOpen { purpose: FilePurpose::SitesExportFolder | FilePurpose::CodeExportFolder, filters } => filters.is_empty(),
            Self::PickSave { purpose: FilePurpose::MuseExecutable | FilePurpose::GoalValidationNode | FilePurpose::SiteFolder | FilePurpose::PreferencesExportFolder | FilePurpose::PersonalPinsExportFolder | FilePurpose::WorkExportFolder | FilePurpose::FinanceExportFolder | FilePurpose::SitesExportFolder | FilePurpose::CodeExportFolder, .. } => false,
            Self::PickOpen { filters, .. } => valid_filters(filters),
            Self::PickSave {
                suggested_name,
                filters,
                ..
            } => {
                !suggested_name.is_empty()
                    && !matches!(suggested_name.as_str(), "." | "..")
                    && bounded_text(suggested_name, 255)
                    && !suggested_name.chars().any(|c| "\\/:*?\"<>|".contains(c))
                    && valid_filters(filters)
            }
            Self::ClipboardReadText {} | Self::Dictation { .. } | Self::Notifications { .. } => {
                true
            }
            Self::ClipboardWriteText { text } => bounded_text(text, MAX_TEXT_BYTES),
            Self::ExternalOpen { destination } => valid_destination(destination),
            Self::DownloadCancel { download_id } => identifier(download_id),
        }
    }
}

#[cfg(test)]
#[test]
fn site_image_gif_filter_remains_a_dedicated_read_only_grant() {
    let filters = vec![FileFilter { name: "Images".into(), extensions: ["png", "jpg", "jpeg", "webp", "gif"].into_iter().map(str::to_owned).collect() }];
    assert!(PlatformRequest::PickOpen { purpose: FilePurpose::SiteImageImport, filters: filters.clone() }.valid());
    assert!(!PlatformRequest::PickSave { purpose: FilePurpose::SiteImageImport, suggested_name: "image.gif".into(), filters: filters.clone() }.valid());
    assert!(!PlatformRequest::PickOpen { purpose: FilePurpose::SpacesContentImport, filters }.valid());
}

#[cfg(test)]
#[test]
fn site_font_picker_is_single_format_scoped_open_only() {
    let filters = vec![FileFilter { name:"Fonts".into(), extensions:vec!["woff".into(),"woff2".into(),"ttf".into(),"otf".into()] }];
    assert!(PlatformRequest::PickOpen { purpose:FilePurpose::SiteFontImport, filters:filters.clone() }.valid());
    assert!(!PlatformRequest::PickSave { purpose:FilePurpose::SiteFontImport, suggested_name:"font.woff".into(), filters:filters.clone() }.valid());
    let mut wrong=filters; wrong[0].extensions.push("txt".into());
    assert!(!PlatformRequest::PickOpen { purpose:FilePurpose::SiteFontImport, filters:wrong }.valid());
}
