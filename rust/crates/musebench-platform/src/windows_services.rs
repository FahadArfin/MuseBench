//! Native host-only Windows adapters. No page-facing paths or executable commands.
//!
//! Construct and run the entire service on its dedicated host STA worker. The
//! synchronous trait must not be called on GPUI's event loop. The native owner
//! must revoke WindowLifetime and retained grants before destroying its HWND.
use crate::services::*;
use std::{
    cell::RefCell,
    collections::HashMap,
    fs::{File, OpenOptions},
    path::{Component, Path, PathBuf},
    rc::Rc,
    time::{Duration, Instant},
};

const SPACES_CONTENT_IMPORT_BYTES:u64=8*1024*1024;

#[path = "windows_services/muse_executable.rs"]
mod muse_executable;
pub use muse_executable::{MuseSelectionError, VerifiedMuseExecutable};
#[path = "windows_services/goal_node.rs"]
mod goal_node;
pub use goal_node::VerifiedGoalNode;
pub(crate) use goal_node::HeldGoalInput;
#[path = "windows_services/native_dropped_file.rs"]
mod native_dropped_file;
pub use native_dropped_file::NativeDroppedFile;
#[cfg(windows)]
#[path = "windows_services/clipboard_image.rs"]
mod clipboard_image;
#[cfg(windows)]
pub use clipboard_image::{clipboard_media_kind, ClipboardMediaKind, read_clipboard_image_files, read_clipboard_image_png, read_clipboard_text_snapshot};

pub trait WindowsBackend {
    /// Provenance is supplied by the host, never by a deserialized page message.
    fn admits(&self, _: &NativeActionContext) -> bool {
        true
    }
    fn pick(
        &mut self,
        context: &NativeActionContext,
        request: &PlatformRequest,
    ) -> PlatformOutcome<PathBuf>;
    fn pick_work_sources(&mut self, _: &NativeActionContext, _: &PlatformRequest) -> PlatformOutcome<Vec<PathBuf>> {
        PlatformOutcome::Denied
    }
    fn pick_work_media(&mut self, _: &NativeActionContext, _: &PlatformRequest) -> PlatformOutcome<Vec<PathBuf>> {
        PlatformOutcome::Denied
    }
    fn pick_code_draft_images(&mut self, _: &NativeActionContext, _: &PlatformRequest) -> PlatformOutcome<Vec<PathBuf>> {
        PlatformOutcome::Denied
    }
    fn clipboard_read(&mut self) -> PlatformOutcome<String>;
    fn clipboard_write(&mut self, text: &str) -> PlatformOutcome<()>;
    fn external_open(&mut self, destination: &str) -> PlatformOutcome<()>;
}
pub struct PlatformWindows<B: WindowsBackend> {
    backend: B,
    files: RetainedFiles,
}
impl<B: WindowsBackend> PlatformWindows<B> {
    pub fn new(backend: B, files: RetainedFiles) -> Self {
        Self { backend, files }
    }
}
fn map_outcome<A, B>(
    outcome: PlatformOutcome<A>,
    f: impl FnOnce(A) -> PlatformOutcome<B>,
) -> PlatformOutcome<B> {
    match outcome {
        PlatformOutcome::Completed(value) => f(value),
        PlatformOutcome::Cancelled => PlatformOutcome::Cancelled,
        PlatformOutcome::Denied => PlatformOutcome::Denied,
        PlatformOutcome::Unavailable(reason) => PlatformOutcome::Unavailable(reason),
        PlatformOutcome::Unknown(_) => PlatformOutcome::Unknown("native-operation".into()),
    }
}
// File type drop-downs do not constrain names typed into the Windows dialog.
// Check the native result before retaining a handle or creating a destination.
fn matches_filter(path: &Path, filters: &[FileFilter]) -> bool {
    filters.is_empty() || path.extension().is_some_and(|extension| {
        filters.iter().flat_map(|f| &f.extensions)
            .any(|allowed| extension.eq_ignore_ascii_case(allowed.as_str()))
    })
}

impl<B: WindowsBackend> NativeCapabilities for PlatformWindows<B> {
    fn request(
        &mut self,
        context: &NativeActionContext,
        request: &PlatformRequest,
    ) -> PlatformOutcome<NativeReply> {
        if !request.valid() || !self.backend.admits(context) {
            return PlatformOutcome::Denied;
        }
        match request {
            PlatformRequest::PickOpen { purpose: purpose @ (FilePurpose::WorkSources | FilePurpose::WorkMedia | FilePurpose::CodeDraftImages), filters } => {
                let (result, limit) = match purpose {
                    FilePurpose::CodeDraftImages => (self.backend.pick_code_draft_images(context, request), CODE_DRAFT_IMAGE_LIMIT),
                    FilePurpose::WorkMedia => (self.backend.pick_work_media(context, request), WORK_MEDIA_SELECTION_LIMIT),
                    _ => (self.backend.pick_work_sources(context, request), 8),
                };
                if !self.backend.admits(context) { return PlatformOutcome::Denied; }
                map_outcome(result, |paths| {
                    if !(1..=limit).contains(&paths.len()) || !paths.iter().all(|p| matches_filter(p, filters)) {
                        return PlatformOutcome::Denied;
                    }
                    let mut files: Vec<OwnedFile> = Vec::with_capacity(paths.len());
                    for path in paths {
                        match self.files.retain(&context.window_id, *purpose, path, false) {
                            Ok(file) => files.push(file),
                            Err(_) => {
                                let mut retained = self.files.0.borrow_mut();
                                for file in files { retained.remove(file.path()); }
                                return PlatformOutcome::Denied;
                            }
                        }
                    }
                    if !self.backend.admits(context) {
                        let mut retained = self.files.0.borrow_mut();
                        for file in files { retained.remove(file.path()); }
                        return PlatformOutcome::Denied;
                    }
                    PlatformOutcome::Completed(match purpose {
                        FilePurpose::CodeDraftImages => NativeReply::CodeDraftImages(files),
                        FilePurpose::WorkMedia => NativeReply::WorkMedia(files),
                        _ => NativeReply::WorkSources(files),
                    })
                })
            }
            PlatformRequest::PickOpen { purpose, filters }
            | PlatformRequest::PickSave { purpose, filters, .. } => {
                let save = matches!(request, PlatformRequest::PickSave { .. });
                if save != matches!(purpose, FilePurpose::WorkExport | FilePurpose::WorkRecoveryExport | FilePurpose::WorkBackupCopy | FilePurpose::ProjectRecoveryCopy | FilePurpose::SpacesContentExport | FilePurpose::DownloadSave | FilePurpose::CodeTranscript | FilePurpose::ImportedTranscript | FilePurpose::CodeFilteredTranscript | FilePurpose::CodeTerminalOutput | FilePurpose::ProjectTextCopy | FilePurpose::DocumentCopy) {
                    return PlatformOutcome::Denied;
                }
                if matches!(purpose, FilePurpose::ProjectOpen | FilePurpose::SiteFolder
                    | FilePurpose::PreferencesExportFolder | FilePurpose::PersonalPinsExportFolder | FilePurpose::WorkExportFolder | FilePurpose::FinanceExportFolder | FilePurpose::SitesExportFolder | FilePurpose::CodeExportFolder)
                    && !filters.is_empty() {
                    return PlatformOutcome::Denied;
                }
                let result = self.backend.pick(context, request);
                if !self.backend.admits(context) {
                    return PlatformOutcome::Denied;
                }
                map_outcome(result, |path| {
                    if !matches_filter(&path, filters) {
                        return PlatformOutcome::Denied;
                    }
                    if let PlatformRequest::PickSave{purpose:FilePurpose::WorkRecoveryExport | FilePurpose::WorkBackupCopy | FilePurpose::ProjectRecoveryCopy | FilePurpose::SpacesContentExport | FilePurpose::DocumentCopy | FilePurpose::CodeTranscript | FilePurpose::ImportedTranscript | FilePurpose::CodeFilteredTranscript | FilePurpose::CodeTerminalOutput | FilePurpose::ProjectTextCopy,suggested_name,..}=request{
                        let expected=Path::new(suggested_name).extension();
                        if !path.extension().zip(expected).is_some_and(|(picked,wanted)|picked.eq_ignore_ascii_case(wanted)){
                            return PlatformOutcome::Denied;
                        }
                    }
                    match self.files.retain(&context.window_id, *purpose, path, save) {
                        Ok(file) if self.backend.admits(context) => PlatformOutcome::Completed(NativeReply::Picked(file)),
                        Ok(file) => {
                            self.files.0.borrow_mut().remove(file.path());
                            PlatformOutcome::Denied
                        }
                        Err(PlatformError::Denied) => PlatformOutcome::Denied,
                        Err(PlatformError::Unavailable) => unavailable(),
                    }
                })
            }
            PlatformRequest::ClipboardReadText {} => {
                map_outcome(self.backend.clipboard_read(), |text| {
                    if text.len() > MAX_TEXT_BYTES || text.contains('\0') {
                        PlatformOutcome::Denied
                    } else {
                        PlatformOutcome::Completed(NativeReply::Text(text))
                    }
                })
            }
            PlatformRequest::ClipboardWriteText { text } => {
                map_outcome(self.backend.clipboard_write(text), |_| {
                    PlatformOutcome::Completed(NativeReply::Acknowledged)
                })
            }
            PlatformRequest::ExternalOpen { destination } => {
                map_outcome(self.backend.external_open(destination), |_| {
                    PlatformOutcome::Completed(NativeReply::Acknowledged)
                })
            }
            _ => PlatformOutcome::Unavailable(UnavailableReason::CapabilityMissing),
        }
    }
}
fn unavailable<T>() -> PlatformOutcome<T> {
    PlatformOutcome::Unavailable(UnavailableReason::CapabilityUnavailable)
}

struct Retained {
    owner: String,
    purpose: FilePurpose,
    file: Option<File>,
    parents: Vec<(PathBuf, File)>,
    identity: Option<(u32, u64)>,
    expires: Instant,
}
/// Host-only handle authority, paired with exactly one FileGrantStore. It never
/// grants authority from arbitrary paths or returns a path for subsequent I/O.
#[derive(Clone, Default)]
pub struct RetainedFiles(Rc<RefCell<HashMap<PathBuf, Retained>>>);
#[cfg(all(test, windows))]
#[test]
fn project_recovery_copy_is_fresh_pending_and_purpose_bound() {
    use std::io::Write;
    let mut nonce=[0u8;16]; getrandom::fill(&mut nonce).unwrap();
    let dir=std::env::temp_dir().join(format!("mb-project-recovery-{:032x}",u128::from_le_bytes(nonce)));
    std::fs::create_dir(&dir).unwrap();
    let files=RetainedFiles::new(); let mut grants=files.grant_store(||1);
    let owner="project-recovery-fixture"; let purpose=FilePurpose::ProjectRecoveryCopy;
    let issue=|grants:&mut FileGrantStore,path:PathBuf| {
        let held=files.retain(owner,purpose,path,true).unwrap();
        grants.issue(owner,purpose,held,30_000).unwrap().id
    };
    let existing=dir.join("existing.txt"); std::fs::write(&existing,b"keep").unwrap();
    assert!(files.retain(owner,purpose,existing.clone(),true).is_err());
    assert!(files.retain(owner,purpose,dir.join("invalid.bin"),true).is_err());
    let partial=dir.join("partial.txt"); let id=issue(&mut grants,partial.clone());
    assert!(files.consume_file(&mut grants,owner,&id,purpose).is_err());
    let mut target=files.consume_project_recovery_copy(&mut grants,owner,&id).unwrap();
    target.file_mut().write_all(b"partial").unwrap(); drop(target);
    assert!(!partial.exists());
    let complete=dir.join("complete.txt"); let id=issue(&mut grants,complete.clone());
    let mut target=files.consume_project_recovery_copy(&mut grants,owner,&id).unwrap();
    target.file_mut().write_all(b"complete").unwrap(); target.file_mut().sync_all().unwrap(); target.publish().unwrap();
    assert_eq!(std::fs::read(&complete).unwrap(),b"complete");
    assert!(files.consume_project_recovery_copy(&mut grants,owner,&id).is_err());
    assert_eq!(std::fs::read(&existing).unwrap(),b"keep");
    drop(grants); drop(files);
    std::fs::remove_file(existing).unwrap(); std::fs::remove_file(complete).unwrap(); std::fs::remove_dir(dir).unwrap();
}
#[cfg(all(test, windows))]
#[test]
fn work_backup_copy_is_fresh_pending_and_purpose_bound() {
    use std::io::Write;
    let mut nonce=[0u8;16];getrandom::fill(&mut nonce).unwrap();
    let dir=std::env::temp_dir().join(format!("mb-work-backup-{:032x}",u128::from_le_bytes(nonce)));
    std::fs::create_dir(&dir).unwrap();
    let files=RetainedFiles::new();let mut grants=files.grant_store(||1);
    let owner="work-backup-fixture";let purpose=FilePurpose::WorkBackupCopy;
    let issue=|grants:&mut FileGrantStore,path:PathBuf| {
        let held=files.retain(owner,purpose,path,true).unwrap();
        grants.issue(owner,purpose,held,30_000).unwrap().id
    };
    let existing=dir.join("existing.bin");std::fs::write(&existing,b"keep").unwrap();
    assert!(files.retain(owner,purpose,existing.clone(),true).is_err());
    assert!(files.retain(owner,purpose,dir.join("invalid.docx"),true).is_err());
    let partial=dir.join("partial.bin");let id=issue(&mut grants,partial.clone());
    assert!(files.consume_file(&mut grants,owner,&id,purpose).is_err());
    let mut target=files.consume_work_backup_copy(&mut grants,owner,&id).unwrap();
    target.file_mut().write_all(b"partial").unwrap();drop(target);
    assert!(!partial.exists());
    let complete=dir.join("complete.bin");let id=issue(&mut grants,complete.clone());
    let mut target=files.consume_work_backup_copy(&mut grants,owner,&id).unwrap();
    target.file_mut().write_all(b"complete").unwrap();target.file_mut().sync_all().unwrap();target.publish().unwrap();
    assert_eq!(std::fs::read(&complete).unwrap(),b"complete");
    assert!(files.consume_work_backup_copy(&mut grants,owner,&id).is_err());
    assert_eq!(std::fs::read(&existing).unwrap(),b"keep");
    drop(grants);drop(files);
    std::fs::remove_file(existing).unwrap();std::fs::remove_file(complete).unwrap();std::fs::remove_dir(dir).unwrap();
}
#[cfg(all(test, windows))]
#[test]
fn imported_transcript_is_fresh_pending_and_purpose_bound() {
    use std::io::Write;
    let mut nonce=[0u8;16]; getrandom::fill(&mut nonce).unwrap();
    let dir=std::env::temp_dir().join(format!("mb-import-output-{:032x}",u128::from_le_bytes(nonce)));
    std::fs::create_dir(&dir).unwrap();
    let files=RetainedFiles::new(); let mut grants=files.grant_store(||1);
    let owner="imported-transcript-fixture"; let purpose=FilePurpose::ImportedTranscript;
    let issue=|grants:&mut FileGrantStore,path:PathBuf| {
        let held=files.retain(owner,purpose,path,true).unwrap();
        grants.issue(owner,purpose,held,30_000).unwrap().id
    };
    let existing=dir.join("existing.zip"); std::fs::write(&existing,b"keep").unwrap();
    assert!(files.retain(owner,purpose,existing.clone(),true).is_err());
    assert_eq!(std::fs::read(&existing).unwrap(),b"keep");
    assert!(files.retain(owner,purpose,dir.join("bad.txt"),true).is_err());
    let partial=dir.join("partial.zip"); let id=issue(&mut grants,partial.clone());
    assert!(files.consume_file(&mut grants,owner,&id,purpose).is_err());
    let mut target=files.consume_imported_transcript(&mut grants,owner,&id).unwrap();
    target.file_mut().write_all(b"partial").unwrap();
    drop(target);
    assert!(!partial.exists());
    let complete=dir.join("complete.md"); let id=issue(&mut grants,complete.clone());
    let mut target=files.consume_imported_transcript(&mut grants,owner,&id).unwrap();
    target.file_mut().write_all(b"complete").unwrap(); target.file_mut().sync_all().unwrap();
    target.publish().unwrap();
    assert_eq!(std::fs::read(&complete).unwrap(),b"complete");
    assert!(files.consume_imported_transcript(&mut grants,owner,&id).is_err());
    drop(grants); drop(files);
    std::fs::remove_file(existing).unwrap(); std::fs::remove_file(complete).unwrap(); std::fs::remove_dir(dir).unwrap();
}
#[cfg(all(test, windows))]
#[test]
fn project_text_copy_creates_only_a_fresh_purpose_bound_text_file() {
    use std::io::{Read, Seek, Write};
    let mut nonce=[0u8;16];
    getrandom::fill(&mut nonce).unwrap();
    let dir=std::env::temp_dir().join(format!("mb-project-copy-{:032x}",u128::from_le_bytes(nonce)));
    std::fs::create_dir(&dir).unwrap();
    let owner="project-text-copy";
    let purpose=FilePurpose::ProjectTextCopy;
    let request=PlatformRequest::PickSave {
        purpose,suggested_name:"MuseBench-project-text.txt".into(),
        filters:vec![crate::services::FileFilter{name:"Plain text (UTF-8)".into(),extensions:vec!["txt".into()]}],
    };
    assert!(request.valid());
    let files=RetainedFiles::new();
    let mut grants=files.grant_store(||1);
    let path=dir.join("new.txt");
    assert!(files.retain(owner,purpose,dir.join("wrong.md"),true).is_err());
    assert!(files.retain(owner,purpose,path.clone(),false).is_err());
    let issue=|grants:&mut FileGrantStore,path:PathBuf|{
        let held=files.retain(owner,purpose,path,true).unwrap();
        grants.issue(owner,purpose,held,30_000).unwrap().id
    };
    let cancelled=issue(&mut grants,path.clone());
    let mut pending=files.consume_file(&mut grants,owner,&cancelled,purpose).unwrap();
    pending.write_all(b"partial").unwrap();
    drop(pending);
    assert!(!path.try_exists().unwrap());
    let id=issue(&mut grants,path.clone());
    let mut file=files.consume_file(&mut grants,owner,&id,purpose).unwrap();
    file.write_all(b"draft\n").unwrap();
    file.sync_all().unwrap();
    file.rewind().unwrap();
    let mut actual=Vec::new();
    file.read_to_end(&mut actual).unwrap();
    assert_eq!(actual,b"draft\n");
    commit_terminal_output(file).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(),b"draft\n");
    assert!(files.consume_file(&mut grants,owner,&id,purpose).is_err());
    assert!(files.retain(owner,purpose,path.clone(),true).is_err());
    let conflict=dir.join("conflict.txt");
    let id=issue(&mut grants,conflict.clone());
    std::fs::write(&conflict,b"keep").unwrap();
    assert!(files.consume_file(&mut grants,owner,&id,purpose).is_err());
    assert_eq!(std::fs::read(&conflict).unwrap(),b"keep");
    let wrong=dir.join("other.txt");
    let id=issue(&mut grants,wrong.clone());
    assert!(files.consume_file(&mut grants,owner,&id,FilePurpose::CodeTerminalOutput).is_err());
    assert!(!wrong.exists());
    drop(grants);
    drop(files);
    std::fs::remove_file(path).unwrap();
    std::fs::remove_file(conflict).unwrap();
    std::fs::remove_dir(dir).unwrap();
}

#[cfg(all(test, windows))]
#[test]
fn site_image_grant_is_single_use_read_only_and_checks_extension() {
    use std::io::{Read, Write};
    let mut nonce = [0u8; 16];
    getrandom::fill(&mut nonce).unwrap();
    let dir = std::env::temp_dir().join(format!("mb-site-image-{:032x}", u128::from_le_bytes(nonce)));
    std::fs::create_dir(&dir).unwrap();
    let image = dir.join("image.png");
    let wrong = dir.join("image.txt");
    let gif = dir.join("image.GIF");
    std::fs::write(&gif, b"gif fixture").unwrap();
    std::fs::write(&image, b"fixture").unwrap();
    std::fs::write(&wrong, b"fixture").unwrap();
    let files = RetainedFiles::new();
    let now = std::rc::Rc::new(std::cell::Cell::new(1u64));
    let clock = now.clone();
    let mut grants = files.grant_store(move || clock.get());
    let purpose = FilePurpose::SiteImageImport;
    assert!(files.retain("site", purpose, wrong.clone(), false).is_err());
    assert!(files.retain("site", purpose, gif.clone(), true).is_err());
    let gif_held = files.retain("site", purpose, gif.clone(), false).unwrap();
    let gif_id = grants.issue("site", purpose, gif_held, 30_000).unwrap().id;
    let mut gif_file = files.consume_file(&mut grants, "site", &gif_id, purpose).unwrap();
    let mut gif_bytes = Vec::new();
    gif_file.read_to_end(&mut gif_bytes).unwrap();
    assert_eq!(gif_bytes, b"gif fixture");
    assert!(gif_file.write_all(b"changed").is_err());
    assert!(files.consume_file(&mut grants, "site", &gif_id, purpose).is_err());
    drop(gif_file);
    assert!(files.retain("site", purpose, image.clone(), true).is_err());
    let held = files.retain("site", purpose, image.clone(), false).unwrap();
    let id = grants.issue("site", purpose, held, 30_000).unwrap().id;
    assert!(files.consume_file(&mut grants, "other", &id, purpose).is_err());
    let mut file = files.consume_file(&mut grants, "site", &id, purpose).unwrap();
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).unwrap();
    assert_eq!(bytes, b"fixture");
    assert!(file.write_all(b"changed").is_err());
    assert!(files.consume_file(&mut grants, "site", &id, purpose).is_err());
    drop(file);
    let held = files.retain("site", purpose, image.clone(), false).unwrap();
    let expired = grants.issue("site", purpose, held, 2).unwrap().id;
    now.set(3);
    assert!(files.consume_file(&mut grants, "site", &expired, purpose).is_err());
    drop(grants); drop(files);
    assert_eq!(std::fs::read(&image).unwrap(), b"fixture");
    std::fs::remove_file(image).unwrap();
    std::fs::remove_file(gif).unwrap();
    std::fs::remove_file(wrong).unwrap();
    std::fs::remove_dir(dir).unwrap();
}

#[cfg(all(test, windows))]
#[test]
fn expired_grant_consumption_releases_expired_retained_handle() {
    let mut nonce=[0u8;16]; getrandom::fill(&mut nonce).unwrap();
    let path=std::env::temp_dir().join(format!("mb-expired-grant-{:032x}.png", u128::from_le_bytes(nonce)));
    std::fs::write(&path,b"synthetic").unwrap();
    let files=RetainedFiles::new();
    let now=std::rc::Rc::new(std::cell::Cell::new(1u64));
    let clock=now.clone();
    let mut grants=files.grant_store(move || clock.get());
    let held=files.retain("site",FilePurpose::SiteImageImport,path.clone(),false).unwrap();
    let id=grants.issue("site",FilePurpose::SiteImageImport,held,2).unwrap().id;
    files.0.borrow_mut().get_mut(&path).unwrap().expires=Instant::now()-Duration::from_secs(1);
    now.set(3);
    assert!(files.consume_file(&mut grants,"site",&id,FilePurpose::SiteImageImport).is_err());
    // Inspect directly: len() itself prunes and would hide a leak in this test.
    assert!(files.0.borrow().is_empty());
    drop(grants); drop(files);
    std::fs::remove_file(path).unwrap();
}

#[cfg(all(test, windows))]
#[test]
fn site_font_grant_is_bounded_read_only_and_single_use() {
    use std::io::{Read, Write};
    let mut nonce = [0u8; 16];
    getrandom::fill(&mut nonce).unwrap();
    let dir = std::env::temp_dir().join(format!("mb-site-font-{:032x}", u128::from_le_bytes(nonce)));
    std::fs::create_dir(&dir).unwrap();
    let font = dir.join("font.WOFF2");
    let wrong = dir.join("font.txt");
    let big = dir.join("big.ttf");
    std::fs::write(&font,b"fixture").unwrap();
    std::fs::write(&wrong,b"fixture").unwrap();
    std::fs::File::create(&big).unwrap().set_len(5 * 1024 * 1024 + 1).unwrap();
    let files = RetainedFiles::new();
    let mut grants = files.grant_store(|| 1);
    let purpose = FilePurpose::SiteFontImport;
    assert!(files.retain("site",purpose,wrong.clone(),false).is_err());
    assert!(files.retain("site",purpose,big.clone(),false).is_err());
    assert!(files.retain("site",purpose,font.clone(),true).is_err());
    let held = files.retain("site",purpose,font.clone(),false).unwrap();
    let id = grants.issue("site",purpose,held,30_000).unwrap().id;
    assert!(files.consume_file(&mut grants,"other",&id,purpose).is_err());
    let mut file = files.consume_file(&mut grants,"site",&id,purpose).unwrap();
    let mut data=Vec::new(); file.read_to_end(&mut data).unwrap();
    assert_eq!(data,b"fixture");
    assert!(file.write_all(b"changed").is_err());
    assert!(files.consume_file(&mut grants,"site",&id,purpose).is_err());
    drop(file); drop(grants); drop(files);
    std::fs::remove_file(font).unwrap(); std::fs::remove_file(wrong).unwrap();
    std::fs::remove_file(big).unwrap(); std::fs::remove_dir(dir).unwrap();
}

impl RetainedFiles {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn len(&self) -> usize {
        self.0
            .borrow_mut()
            .retain(|_, file| file.expires > Instant::now());
        self.0.borrow().len()
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    pub fn grant_store(&self, now: impl Fn() -> u64 + 'static) -> FileGrantStore {
        let retained = self.clone();
        FileGrantStore::new(now, move |owned, purpose| {
            retained.validate(owned.path(), purpose)
        })
    }
    pub fn revoke_owner(&self, grants: &mut FileGrantStore, owner: &str) {
        grants.revoke_owner(owner);
        self.0
            .borrow_mut()
            .retain(|_, retained| retained.owner != owner);
    }
    pub fn consume_file(
        &self,
        grants: &mut FileGrantStore,
        owner: &str,
        grant: &str,
        purpose: FilePurpose,
    ) -> Result<File, PlatformError> {
        if matches!(purpose, FilePurpose::DocumentCopy | FilePurpose::ImportedTranscript | FilePurpose::WorkBackupCopy | FilePurpose::ProjectRecoveryCopy) { return Err(PlatformError::Denied); }
        self.consume_file_inner(grants, owner, grant, purpose)
    }
    pub fn consume_document_copy(&self, grants: &mut FileGrantStore, owner: &str, grant: &str)
        -> Result<DocumentDestination, PlatformError> {
        let _ = self.len();
        let purpose = FilePurpose::DocumentCopy;
        let owned = grants.consume(owner, grant, purpose)?;
        let mut retained = self.0.borrow_mut().remove(owned.path()).ok_or(PlatformError::Denied)?;
        if retained.owner != owner || retained.purpose != purpose {
            return Err(PlatformError::Denied);
        }
        match retained.file.take() {
            Some(file) => Ok(DocumentDestination::Existing(file)),
            None => create_pending_output(owned.path(), purpose).map(DocumentDestination::Fresh),
        }
    }
    pub fn consume_imported_transcript(&self, grants: &mut FileGrantStore, owner: &str, grant: &str)
        -> Result<ImportedTranscriptDestination, PlatformError> {
        self.consume_file_inner(grants, owner, grant, FilePurpose::ImportedTranscript).map(ImportedTranscriptDestination)
    }
    pub fn consume_work_backup_copy(&self, grants: &mut FileGrantStore, owner: &str, grant: &str)
        -> Result<WorkBackupDestination, PlatformError> {
        self.consume_file_inner(grants, owner, grant, FilePurpose::WorkBackupCopy).map(WorkBackupDestination)
    }
    pub fn consume_project_recovery_copy(&self, grants:&mut FileGrantStore, owner:&str, grant:&str)
        -> Result<ProjectRecoveryDestination,PlatformError> {
        self.consume_file_inner(grants,owner,grant,FilePurpose::ProjectRecoveryCopy).map(ProjectRecoveryDestination)
    }
    fn consume_file_inner(
        &self, grants: &mut FileGrantStore, owner: &str, grant: &str, purpose: FilePurpose,
    ) -> Result<File, PlatformError> {
        if matches!(purpose,FilePurpose::MuseExecutable|FilePurpose::GoalValidationNode|FilePurpose::SiteFolder|FilePurpose::PreferencesExportFolder|FilePurpose::PersonalPinsExportFolder|FilePurpose::WorkExportFolder|FilePurpose::FinanceExportFolder|FilePurpose::SitesExportFolder | FilePurpose::CodeExportFolder) {
            return Err(PlatformError::Denied);
        }
        // A rejected expired grant never reaches the validation callback. Prune
        // expired retained handles before trying to consume it as well.
        let _ = self.len();
        let owned = grants.consume(owner, grant, purpose)?;
        let mut retained = self
            .0
            .borrow_mut()
            .remove(owned.path())
            .ok_or(PlatformError::Denied)?;
        if retained.owner != owner || retained.purpose != purpose {
            return Err(PlatformError::Denied);
        }
        if purpose == FilePurpose::WorkRecoveryExport {
            // Recovery and original Office copies grant only a fresh output.
            // Keep the selected ancestry pinned through creation and validate
            // the exact newly opened handle before transferring it.
            if retained.file.is_some() {
                return Err(PlatformError::Denied);
            }
            let file = open_file(owned.path(), true, true)?;
            validate_picker_file(&file, purpose, Some(owned.path()))?;
            return Ok(file);
        }
        if purpose==FilePurpose::SpacesContentExport {
            // The detached archive has only a fresh output authority. Keep the
            // selected ancestry pinned through CREATE_NEW and verify the held
            // destination is a regular, single-link, empty file.
            if retained.file.is_some() || !owned.path().extension().is_some_and(|ext|ext.eq_ignore_ascii_case("json")) {
                return Err(PlatformError::Denied);
            }
            let file=open_file(owned.path(),true,true)?;
            validate_picker_file(&file,purpose,Some(owned.path()))?;
            return Ok(file);
        }
        if purpose == FilePurpose::CodeFilteredTranscript {
            if retained.file.is_some() || !owned.path().extension().is_some_and(|ext| ext.eq_ignore_ascii_case("md")) {
                return Err(PlatformError::Denied);
            }
            let file=open_file(owned.path(),true,true)?;
            validate_picker_file(&file,purpose,Some(owned.path()))?;
            return Ok(file);
        }
        if purpose == FilePurpose::CodeTerminalOutput {
            if retained.file.is_some() || !owned.path().extension().is_some_and(|ext| ext.eq_ignore_ascii_case("txt")) {
                return Err(PlatformError::Denied);
            }
            return create_pending_output(owned.path(), purpose);
        }
        if purpose == FilePurpose::ProjectRecoveryCopy {
            if retained.file.is_some() || !owned.path().extension().is_some_and(|ext|ext.eq_ignore_ascii_case("txt")) {
                return Err(PlatformError::Denied);
            }
            return create_pending_output(owned.path(),purpose);
        }
        if purpose == FilePurpose::WorkBackupCopy {
            if retained.file.is_some() || !owned.path().extension().is_some_and(|ext|ext.eq_ignore_ascii_case("bin")) {
                return Err(PlatformError::Denied);
            }
            return create_pending_output(owned.path(), purpose);
        }
        if purpose == FilePurpose::ImportedTranscript {
            if retained.file.is_some() || !owned.path().extension().is_some_and(|ext|
                ext.eq_ignore_ascii_case("md") || ext.eq_ignore_ascii_case("zip")) {
                return Err(PlatformError::Denied);
            }
            return create_pending_output(owned.path(), purpose);
        }
        if purpose == FilePurpose::ProjectTextCopy {
            if retained.file.is_some() || !owned.path().extension().is_some_and(|ext| ext.eq_ignore_ascii_case("txt")) {
                return Err(PlatformError::Denied);
            }
            return create_pending_output(owned.path(), purpose);
        }
        if matches!(purpose, FilePurpose::SiteImageImport | FilePurpose::SiteFontImport) {
            let file = retained.file.take().ok_or(PlatformError::Denied)?;
            if Some(validate_picker_file(&file, purpose, Some(owned.path()))?) != retained.identity {
                return Err(PlatformError::Denied);
            }
            return Ok(file);
        }
        if matches!(purpose, FilePurpose::SpacesContentImport | FilePurpose::PersonalPinsImport) {
            // A read grant can never fall through to the fresh-save path.
            let file=retained.file.take().ok_or(PlatformError::Denied)?;
            if Some(validate_picker_file(&file,purpose,Some(owned.path()))?)!=retained.identity {
                return Err(PlatformError::Denied);
            }
            return Ok(file);
        }
        // This is the original selected handle. New save files are created with
        // CREATE_NEW only after grant validation, while all ancestors stay pinned.
        match retained.file.take() {
            Some(file) => Ok(file),
            None => open_file(owned.path(), true, true),
        }
    }
    /// Transfer the original selected directory and its pinned ancestry to the
    /// private project owner. A path alone never grants project authority.
    pub fn consume_project_directory(&self, grants: &mut FileGrantStore, owner: &str, grant: &str) -> Result<ProjectDirectory, PlatformError> {
        self.consume_directory(grants,owner,grant,FilePurpose::ProjectOpen)
    }
    pub fn consume_site_folder(&self, grants:&mut FileGrantStore, owner:&str, grant:&str)->Result<SiteDirectory,PlatformError>{
        self.consume_directory(grants,owner,grant,FilePurpose::SiteFolder).map(SiteDirectory)
    }
    pub fn consume_preferences_export_folder(&self, grants: &mut FileGrantStore, owner: &str, grant: &str) -> Result<PreferencesExportFolder, PlatformError> {
        self.consume_directory(grants, owner, grant, FilePurpose::PreferencesExportFolder).map(PreferencesExportFolder)
    }
    pub fn consume_personal_pins_export_folder(&self, grants: &mut FileGrantStore, owner: &str, grant: &str) -> Result<PersonalPinsExportFolder, PlatformError> {
        self.consume_directory(grants, owner, grant, FilePurpose::PersonalPinsExportFolder).map(PersonalPinsExportFolder)
    }
    pub fn consume_work_export_folder(&self, grants: &mut FileGrantStore, owner: &str, grant: &str) -> Result<WorkExportFolder, PlatformError> {
        self.consume_directory(grants, owner, grant, FilePurpose::WorkExportFolder).map(WorkExportFolder)
    }
    pub fn consume_finance_export_folder(&self, grants: &mut FileGrantStore, owner: &str, grant: &str) -> Result<FinanceExportFolder, PlatformError> {
        self.consume_directory(grants, owner, grant, FilePurpose::FinanceExportFolder).map(FinanceExportFolder)
    }
    pub fn consume_sites_export_folder(&self, grants: &mut FileGrantStore, owner: &str, grant: &str) -> Result<SitesExportFolder, PlatformError> {
        self.consume_directory(grants, owner, grant, FilePurpose::SitesExportFolder).map(SitesExportFolder)
    }
    pub fn consume_code_export_folder(&self, grants: &mut FileGrantStore, owner: &str, grant: &str) -> Result<CodeExportFolder, PlatformError> {
        self.consume_directory(grants, owner, grant, FilePurpose::CodeExportFolder).map(CodeExportFolder)
    }
    fn consume_directory(&self, grants:&mut FileGrantStore, owner:&str, grant:&str, purpose:FilePurpose)->Result<ProjectDirectory,PlatformError>{
        let _ = self.len();
        let owned=grants.consume(owner,grant,purpose)?;
        let mut retained=self.0.borrow_mut().remove(owned.path()).ok_or(PlatformError::Denied)?;
        if retained.owner!=owner || retained.purpose!=purpose {return Err(PlatformError::Denied);}
        let result=ProjectDirectory {path:owned.path().to_path_buf(),file:retained.file.take().ok_or(PlatformError::Denied)?,parents:retained.parents,identity:retained.identity.ok_or(PlatformError::Denied)?};
        result.revalidate()?;Ok(result)
    }
    fn retain(
        &self,
        owner: &str,
        purpose: FilePurpose,
        path: PathBuf,
        save: bool,
    ) -> Result<OwnedFile, PlatformError> {
        validate_path(&path)?;
        if matches!(purpose, FilePurpose::SiteImageImport | FilePurpose::SiteFontImport) && save { return Err(PlatformError::Denied); }
        if matches!(purpose, FilePurpose::SpacesContentImport | FilePurpose::PersonalPinsImport) {
            if save {return Err(PlatformError::Denied);}
            check_spaces_import_drive(&path)?;
        }
        if purpose == FilePurpose::MuseExecutable {
            muse_executable::check_picker_path(&path)?;
        }
        if purpose == FilePurpose::GoalValidationNode {
            muse_executable::check_picker_path(&path)?;
            if !path.file_name().is_some_and(|s|s.eq_ignore_ascii_case("node.exe")) { return Err(PlatformError::Denied); }
        }
        let mut entries = self.0.borrow_mut();
        entries.retain(|_, file| file.expires > Instant::now());
        if entries.len() >= 256 {
            return Err(PlatformError::Unavailable);
        }
        if entries.contains_key(&path) {
            return Err(PlatformError::Denied);
        }
        let parents = pin_parents_with_import_policy(&path,matches!(purpose, FilePurpose::SpacesContentImport | FilePurpose::PersonalPinsImport))?;
        if matches!(purpose, FilePurpose::SpacesContentImport | FilePurpose::PersonalPinsImport) {
            check_spaces_import_metadata(&path, purpose)?;
        }
        let exists = match std::fs::symlink_metadata(&path) {
            Ok(_) => true,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
            Err(_) => return Err(PlatformError::Denied),
        };
        if matches!(purpose,FilePurpose::WorkRecoveryExport | FilePurpose::WorkBackupCopy | FilePurpose::ProjectRecoveryCopy | FilePurpose::SpacesContentExport | FilePurpose::CodeFilteredTranscript | FilePurpose::CodeTerminalOutput | FilePurpose::ImportedTranscript | FilePurpose::ProjectTextCopy) && (exists || !save) {
            return Err(PlatformError::Denied);
        }
        if purpose==FilePurpose::SpacesContentExport && !path.extension().is_some_and(|ext|ext.eq_ignore_ascii_case("json")) {
            return Err(PlatformError::Denied);
        }
        if purpose == FilePurpose::CodeFilteredTranscript && !path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("md")) {
            return Err(PlatformError::Denied);
        }
        if purpose == FilePurpose::ProjectRecoveryCopy && !path.extension().is_some_and(|ext|ext.eq_ignore_ascii_case("txt")) { return Err(PlatformError::Denied); }
        if purpose == FilePurpose::WorkBackupCopy && !path.extension().is_some_and(|ext|ext.eq_ignore_ascii_case("bin")) { return Err(PlatformError::Denied); }
        if purpose == FilePurpose::ImportedTranscript && !path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("md") || ext.eq_ignore_ascii_case("zip")) { return Err(PlatformError::Denied); }
        if matches!(purpose, FilePurpose::CodeTerminalOutput | FilePurpose::ProjectTextCopy) && !path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("txt")) {
            return Err(PlatformError::Denied);
        }
        if !exists && !save {
            return Err(PlatformError::Denied);
        }
        let file = if exists {
            Some(if matches!(purpose, FilePurpose::SpacesContentImport | FilePurpose::PersonalPinsImport) {open_spaces_import(&path)?}
                else if matches!(purpose,FilePurpose::ProjectOpen | FilePurpose::SiteFolder | FilePurpose::PreferencesExportFolder | FilePurpose::PersonalPinsExportFolder | FilePurpose::WorkExportFolder | FilePurpose::FinanceExportFolder | FilePurpose::SitesExportFolder | FilePurpose::CodeExportFolder) { open_directory(&path)? } else { open_file(&path, save, false)? })
        } else {
            None
        };
        let identity = file
            .as_ref()
            .map(|file| validate_picker_file(file, purpose, Some(&path)))
            .transpose()?;
        entries.insert(
            path.clone(),
            Retained {
                owner: owner.into(),
                purpose,
                file,
                parents,
                identity,
                expires: Instant::now() + Duration::from_secs(30),
            },
        );
        Ok(OwnedFile::new(path))
    }
    fn validate(&self, path: &Path, purpose: FilePurpose) -> Result<(), PlatformError> {
        let entries = self.0.borrow();
        let selected = entries.get(path).ok_or(PlatformError::Denied)?;
        if selected.purpose != purpose || selected.expires <= Instant::now() {
            return Err(PlatformError::Denied);
        }
        if purpose == FilePurpose::WorkRecoveryExport && selected.file.is_some() {
            return Err(PlatformError::Denied);
        }
        if purpose==FilePurpose::SpacesContentExport && (selected.file.is_some()
            || !path.extension().is_some_and(|ext|ext.eq_ignore_ascii_case("json"))) {
            return Err(PlatformError::Denied);
        }
        if purpose == FilePurpose::CodeFilteredTranscript && (selected.file.is_some()
            || !path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("md"))) {
            return Err(PlatformError::Denied);
        }
        if purpose == FilePurpose::ProjectRecoveryCopy && (selected.file.is_some() || !path.extension().is_some_and(|ext|ext.eq_ignore_ascii_case("txt"))) { return Err(PlatformError::Denied); }
        if purpose == FilePurpose::WorkBackupCopy && (selected.file.is_some() || !path.extension().is_some_and(|ext|ext.eq_ignore_ascii_case("bin"))) { return Err(PlatformError::Denied); }
        if purpose == FilePurpose::ImportedTranscript && (selected.file.is_some() || !path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("md") || ext.eq_ignore_ascii_case("zip"))) { return Err(PlatformError::Denied); }
        if matches!(purpose, FilePurpose::CodeTerminalOutput | FilePurpose::ProjectTextCopy) && (selected.file.is_some()
            || !path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("txt"))) {
            return Err(PlatformError::Denied);
        }
        if matches!(purpose, FilePurpose::SpacesContentImport | FilePurpose::PersonalPinsImport) {
            if selected.file.is_none(){return Err(PlatformError::Denied);}
            check_spaces_import_drive(path)?;
        }
        for (path, file) in &selected.parents {
            check_parent(path, file)?;
            if matches!(purpose, FilePurpose::SpacesContentImport | FilePurpose::PersonalPinsImport) {check_spaces_import_handle_attributes(file)?;}
        }
        if matches!(purpose, FilePurpose::SpacesContentImport | FilePurpose::PersonalPinsImport) {check_spaces_import_metadata(path, purpose)?;}
        if let Some(file) = &selected.file {
            let identity = validate_picker_file(file, purpose, Some(path))?;
            if Some(identity) != selected.identity {
                return Err(PlatformError::Denied);
            }
            let current = open_attributes(path)?;
            if validate_picker_file(&current, purpose, Some(path))? != identity {
                return Err(PlatformError::Denied);
            }
        } else {
            let metadata=std::fs::symlink_metadata(path);
            if metadata.is_ok() || matches!(purpose, FilePurpose::WorkRecoveryExport | FilePurpose::WorkBackupCopy | FilePurpose::ProjectRecoveryCopy | FilePurpose::SpacesContentExport | FilePurpose::CodeFilteredTranscript | FilePurpose::CodeTerminalOutput | FilePurpose::ImportedTranscript | FilePurpose::ProjectTextCopy)
                && !matches!(metadata,Err(error) if error.kind()==std::io::ErrorKind::NotFound) {
                return Err(PlatformError::Denied);
            }
        }
        Ok(())
    }
}
/// Read-only, non-serializable authority for a selected local static site directory.
pub struct SiteDirectory(ProjectDirectory);

/// A chosen parent for a new portable preferences export. It grants no access to arbitrary files.
pub struct PreferencesExportFolder(ProjectDirectory);
impl PreferencesExportFolder {
    pub(crate) fn checked_parent(&self) -> Result<(&File, &Path), PlatformError> {
        self.0.revalidate()?;
        Ok((&self.0.file, &self.0.path))
    }
    #[cfg(test)]
    pub(crate) fn for_fixture(path: &Path) -> Result<Self, PlatformError> {
        ProjectDirectory::for_checkpoint_fixture(path).map(Self)
    }
}

/// A separately scoped parent for a new Personal pins export.
pub struct PersonalPinsExportFolder(ProjectDirectory);
impl PersonalPinsExportFolder {
    pub(crate) fn checked_parent(&self) -> Result<(&File, &Path), PlatformError> {
        self.0.revalidate()?;
        Ok((&self.0.file, &self.0.path))
    }
    #[cfg(test)]
    pub(crate) fn for_fixture(path: &Path) -> Result<Self, PlatformError> {
        ProjectDirectory::for_checkpoint_fixture(path).map(Self)
    }
}

/// A separately scoped parent for a new Work export.
pub struct WorkExportFolder(ProjectDirectory);
impl WorkExportFolder {
    pub(crate) fn checked_parent(&self) -> Result<(&File, &Path), PlatformError> {
        self.0.revalidate()?;
        Ok((&self.0.file, &self.0.path))
    }
    #[cfg(test)]
    pub(crate) fn for_fixture(path: &Path) -> Result<Self, PlatformError> {
        ProjectDirectory::for_checkpoint_fixture(path).map(Self)
    }
}

/// A separately scoped choice for a fresh Finance transfer destination.
pub struct FinanceExportFolder(ProjectDirectory);
impl FinanceExportFolder {
    pub(crate) fn checked_parent(&self) -> Result<(&File, &Path), PlatformError> {
        self.0.revalidate()?;
        Ok((&self.0.file, &self.0.path))
    }
    #[cfg(test)]
    pub(crate) fn for_fixture(path: &Path) -> Result<Self, PlatformError> {
        ProjectDirectory::for_checkpoint_fixture(path).map(Self)
    }
}
/// A separately scoped choice of parent folder for a fresh static site export.
pub struct SitesExportFolder(ProjectDirectory);
impl SitesExportFolder {
    pub(crate) fn checked_parent(&self) -> Result<(&File, &Path), PlatformError> {
        self.0.revalidate()?;
        Ok((&self.0.file, &self.0.path))
    }
    #[cfg(test)]
    pub(crate) fn for_fixture(path: &Path) -> Result<Self, PlatformError> {
        ProjectDirectory::for_checkpoint_fixture(path).map(Self)
    }
}
/// A separately scoped choice of parent folder for a fresh Code library export.
pub struct CodeExportFolder(ProjectDirectory);
impl CodeExportFolder {
    pub(crate) fn checked_parent(&self) -> Result<(&File, &Path), PlatformError> {
        self.0.revalidate()?;
        Ok((&self.0.file, &self.0.path))
    }
    #[cfg(test)]
    pub(crate) fn for_fixture(path: &Path) -> Result<Self, PlatformError> {
        ProjectDirectory::for_checkpoint_fixture(path).map(Self)
    }
}
#[cfg(windows)]
mod site_directory { include!("windows_services/site_directory.rs"); }
#[cfg(not(windows))]
impl SiteDirectory {
    pub fn revalidate(&self)->Result<(),PlatformError>{Err(PlatformError::Unavailable)}
    pub fn collect(&self,_:Instant,_:impl Fn()->bool,_:impl Fn(&str,bool)->bool)->Result<(String,Vec<(String,Vec<u8>)>),PlatformError>{Err(PlatformError::Unavailable)}
}
/// Owned native project selection. The original handle and ancestor pins stay
/// live across the source mutation and are not serializable.
pub struct ProjectDirectory {path:PathBuf,file:File,parents:Vec<(PathBuf,File)>,identity:(u32,u64)}
impl ProjectDirectory {
    #[cfg(test)]
    pub(crate) fn for_checkpoint_fixture(path:&Path)->Result<Self,PlatformError>{
        let scope=Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../artifacts/p3-ordinary-profile-tests").canonicalize().map_err(|_|PlatformError::Denied)?;
        let target=path.canonicalize().map_err(|_|PlatformError::Denied)?;
        if !target.starts_with(&scope) || target==scope {return Err(PlatformError::Denied);}
        Self::open_fixture_directory(path)
    }

    #[cfg(all(test, feature = "standalone-image"))]
    pub(crate) fn for_import_fixture(path: &Path) -> Result<Self, PlatformError> {
        let Some(base) = std::env::var_os("MUSEBENCH_PROJECT_IMPORT_FIXTURE_BASE") else {
            return Self::for_checkpoint_fixture(path);
        };
        let base = PathBuf::from(base);
        let name = path.file_name().and_then(|s| s.to_str()).ok_or(PlatformError::Denied)?;
        let nonce = name.strip_prefix("import-source-")
            .or_else(|| name.strip_prefix("text-edit-source-"))
            .ok_or(PlatformError::Denied)?;
        if !base.is_absolute() || path.parent() != Some(base.as_path())
            || nonce.len() != 32 || !nonce.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err(PlatformError::Denied);
        }
        let scope = base.canonicalize().map_err(|_| PlatformError::Denied)?;
        if path.canonicalize().map_err(|_| PlatformError::Denied)? != scope.join(name) {
            return Err(PlatformError::Denied);
        }
        Self::open_fixture_directory(path)
    }

    #[cfg(test)]
    fn open_fixture_directory(path: &Path) -> Result<Self, PlatformError> {
        let file=open_directory(path)?;let identity=validate_file(&file,FilePurpose::ProjectOpen)?;
        let directory=Self{path:path.to_path_buf(),file,parents:pin_parents(path)?,identity};directory.revalidate()?;Ok(directory)
    }

    pub fn revalidate(&self)->Result<(),PlatformError>{
        for (path,file) in &self.parents {check_parent(path,file)?;}
        if validate_file(&self.file,FilePurpose::ProjectOpen)?!=self.identity || validate_file(&open_attributes(&self.path)?,FilePurpose::ProjectOpen)?!=self.identity {return Err(PlatformError::Denied);}
        Ok(())
    }
    pub fn source_path(&self)->Result<&Path,PlatformError>{self.revalidate()?;Ok(&self.path)}
    pub fn identity(&self)->(u32,u64){self.identity}
}
fn validate_path(path: &Path) -> Result<(), PlatformError> {
    if !path.is_absolute() {
        return Err(PlatformError::Denied);
    }
    for component in path.components() {
        match component {
            Component::ParentDir | Component::CurDir => return Err(PlatformError::Denied),
            Component::Normal(name) => {
                let text = name.to_str().ok_or(PlatformError::Denied)?;
                let stem = text
                    .split('.')
                    .next()
                    .unwrap_or_default()
                    .to_ascii_uppercase();
                if text.contains(':')
                    || text.ends_with([' ', '.'])
                    || matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
                    || (stem.starts_with("COM") || stem.starts_with("LPT"))
                        && stem.len() == 4
                        && stem.as_bytes()[3].is_ascii_digit()
                {
                    return Err(PlatformError::Denied);
                }
            }
            #[cfg(windows)]
            Component::Prefix(prefix)
                if !matches!(
                    prefix.kind(),
                    std::path::Prefix::Disk(_) | std::path::Prefix::VerbatimDisk(_)
                ) =>
            {
                return Err(PlatformError::Denied)
            }
            _ => {}
        }
    }
    Ok(())
}
#[cfg(windows)]
fn options(directory: bool) -> OpenOptions {
    use std::os::windows::fs::OpenOptionsExt;
    use windows::Win32::Storage::FileSystem::*;
    let mut options = OpenOptions::new();
    options.read(true).share_mode(FILE_SHARE_READ.0);
    options.custom_flags(
        FILE_FLAG_OPEN_REPARSE_POINT.0
            | if directory {
                FILE_FLAG_BACKUP_SEMANTICS.0
            } else {
                0
            },
    );
    options
}
#[cfg(not(windows))]
fn options(_: bool) -> OpenOptions {
    let mut options = OpenOptions::new();
    options.read(true);
    options
}
fn open_directory(path:&Path)->Result<File,PlatformError>{
    if !cfg!(windows) {return Err(PlatformError::Unavailable);}
    let mut opts=options(true);
    #[cfg(windows)] {use std::os::windows::fs::OpenOptionsExt;use windows::Win32::Storage::FileSystem::*;opts.access_mode(FILE_READ_ATTRIBUTES.0).share_mode(FILE_SHARE_READ.0|FILE_SHARE_WRITE.0);}
    opts.open(path).map_err(|_|PlatformError::Denied)
}
fn open_file(path: &Path, write: bool, create: bool) -> Result<File, PlatformError> {
    // Non-Windows deployments fail closed: this adapter's race guarantees are Windows-specific.
    if !cfg!(windows) {
        return Err(PlatformError::Unavailable);
    }
    options(false)
        .write(write)
        .create_new(create)
        .open(path)
        .map_err(|_| PlatformError::Denied)
}

// A terminal export remains exclusive and delete-pending until the UI wins
// its cancellation/publication gate and explicitly commits this same handle.
#[cfg(windows)]
fn terminal_disposition(file: &File, delete: bool) -> Result<(), PlatformError> {
    use std::{ffi::c_void, os::windows::io::AsRawHandle};
    #[link(name = "kernel32")]
    unsafe extern "system" { fn SetFileInformationByHandle(handle: *mut c_void, class: i32, info: *const c_void, size: u32) -> i32; }
    let value: i32 = i32::from(delete);
    if unsafe { SetFileInformationByHandle(file.as_raw_handle(), 4, (&value as *const i32).cast(), 4) } == 0 {
        return Err(PlatformError::Denied);
    }
    Ok(())
}

#[cfg(windows)]
fn create_pending_output(path: &Path, purpose: FilePurpose) -> Result<File, PlatformError> {
    use std::os::windows::fs::OpenOptionsExt;
    let mut opts = options(false);
    // GENERIC_READ | GENERIC_WRITE | DELETE. Exclusive sharing keeps the
    // exact fresh handle private through the publication decision.
    opts.write(true).access_mode(0x8000_0000 | 0x4000_0000 | 0x0001_0000).share_mode(0).create_new(true);
    let file = opts.open(path).map_err(|_| PlatformError::Denied)?;
    if let Err(error) = validate_picker_file(&file, purpose, Some(path)) {
        // CREATE_NEW already made an empty file. Try to dispose that exact
        // exclusive handle on validation failure; never unlink by path.
        terminal_disposition(&file, true)?;
        return Err(error);
    }
    terminal_disposition(&file, true)?;
    Ok(file)
}
#[cfg(not(windows))]
fn create_pending_output(_: &Path, _: FilePurpose) -> Result<File, PlatformError> { Err(PlatformError::Unavailable) }

#[cfg(all(test, windows))]
#[test]
fn rejected_pending_output_removes_its_new_empty_file() {
    let mut random = [0u8; 16];
    getrandom::fill(&mut random).unwrap();
    let suffix: String = random.iter().map(|byte| format!("{byte:02x}")).collect();
    let path = std::env::temp_dir().join(format!("musebench-pending-validation-{suffix}.txt"));
    // The image purpose rejects a .txt destination after CREATE_NEW.
    assert!(create_pending_output(&path, FilePurpose::SiteImageImport).is_err());
    assert!(!path.exists());
}

#[cfg(all(test, windows))]
#[test]
fn fresh_document_copy_survives_only_after_publication() {
    use std::io::Write;
    const CHILD: &str = "MUSEBENCH_TEST_DOCUMENT_EXIT";
    let path_for = |id: &str| {
        assert!(id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()));
        std::env::temp_dir().join(format!("musebench-document-{id}.txt"))
    };
    if let Ok(id) = std::env::var(CHILD) {
        let mut file = create_pending_output(&path_for(&id), FilePurpose::DocumentCopy).unwrap();
        file.write_all(b"unfinished").unwrap();
        file.sync_all().unwrap();
        // No Rust destructors: Windows must discard the pending handle itself.
        std::process::exit(43);
    }
    let mut random = [0u8; 16];
    getrandom::fill(&mut random).unwrap();
    let id: String = random.iter().map(|byte| format!("{byte:02x}")).collect();
    let path = path_for(&id);
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "windows_services::fresh_document_copy_survives_only_after_publication"])
        .env(CHILD, &id).status().unwrap();
    assert_eq!(status.code(), Some(43));
    assert!(!path.try_exists().unwrap());
    let mut file = create_pending_output(&path, FilePurpose::DocumentCopy).unwrap();
    file.write_all(b"complete").unwrap();
    file.sync_all().unwrap();
    commit_terminal_output(file).unwrap();
    assert!(create_pending_output(&path, FilePurpose::DocumentCopy).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), b"complete");
    std::fs::remove_file(path).unwrap();
}

/// A fresh imported-chat output which remains delete-pending until published.
/// Its only constructor is the matching, single-use native save grant.
pub struct ImportedTranscriptDestination(File);

/// Only the fresh, exclusively created handle has a pending delete disposition.
/// Existing destinations must use the separate recovery-backed replacement path.
pub enum DocumentDestination {
    Fresh(File),
    Existing(File),
}
impl ImportedTranscriptDestination {
    pub(crate) fn file_mut(&mut self) -> &mut File { &mut self.0 }
    pub(crate) fn publish(self) -> Result<(), PlatformError> { commit_terminal_output(self.0) }
}

/// A fresh Work backup copy remains delete-pending until verified publication.
pub struct WorkBackupDestination(File);
impl WorkBackupDestination {
    pub(crate) fn file_mut(&mut self) -> &mut File { &mut self.0 }
    pub(crate) fn publish(self) -> Result<(), PlatformError> { commit_terminal_output(self.0) }
    #[cfg(all(test,windows))]
    pub(crate) fn for_fixture(path:&Path)->Result<Self,PlatformError> {
        create_pending_output(path, FilePurpose::WorkBackupCopy).map(Self)
    }
}

/// A fresh project recovery output remains delete-pending until verified publication.
pub struct ProjectRecoveryDestination(File);
impl ProjectRecoveryDestination {
    pub(crate) fn file_mut(&mut self) -> &mut File { &mut self.0 }
    pub(crate) fn publish(self) -> Result<(), PlatformError> { commit_terminal_output(self.0) }
    #[cfg(all(test,windows))]
    pub(crate) fn for_fixture(path:&Path)->Result<Self,PlatformError> {
        create_pending_output(path,FilePurpose::ProjectRecoveryCopy).map(Self)
    }
}

/// Publish a fully written terminal output through the exact pending handle.
/// The caller must synchronize this decision with cancellation and flush first.
#[cfg(windows)]
pub fn commit_terminal_output(file: File) -> Result<(), PlatformError> {
    use std::{ffi::c_void, os::windows::io::AsRawHandle};
    #[repr(C)]
    struct Standard { allocation: i64, length: i64, links: u32, pending: u8, directory: u8 }
    #[link(name = "kernel32")]
    unsafe extern "system" { fn GetFileInformationByHandleEx(handle: *mut c_void, class: i32, info: *mut c_void, size: u32) -> i32; }
    let mut info = Standard { allocation: 0, length: 0, links: 0, pending: 0, directory: 0 };
    if unsafe { GetFileInformationByHandleEx(file.as_raw_handle(), 1, (&mut info as *mut Standard).cast(), std::mem::size_of::<Standard>() as u32) } == 0
        || info.pending == 0 || info.directory != 0 || info.links > 1 { return Err(PlatformError::Denied); }
    terminal_disposition(&file, false)
}
#[cfg(not(windows))]
pub fn commit_terminal_output(_: File) -> Result<(), PlatformError> { Err(PlatformError::Unavailable) }

fn check_spaces_import_drive(path:&Path)->Result<(),PlatformError> {
    if !path.extension().is_some_and(|ext|ext.eq_ignore_ascii_case("json")) {
        return Err(PlatformError::Denied);
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows::{core::PCWSTR,Win32::Storage::FileSystem::GetDriveTypeW};
        let root=path.ancestors().last().ok_or(PlatformError::Denied)?;
        let wide:Vec<_>=root.as_os_str().encode_wide().chain(Some(0)).collect();
        // Removable, fixed, optical and RAM devices are local. Reject mapped
        // remote drives, unknown devices and roots that no longer exist.
        if matches!(unsafe{GetDriveTypeW(PCWSTR(wide.as_ptr()))},2|3|5|6){return Ok(());}
    }
    Err(PlatformError::Denied)
}

#[cfg(windows)]
fn spaces_import_unavailable_attributes(attributes:u32)->bool {
    use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_REPARSE_POINT,FILE_ATTRIBUTE_OFFLINE,
        FILE_ATTRIBUTE_RECALL_ON_OPEN,FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS};
    attributes&(FILE_ATTRIBUTE_REPARSE_POINT.0|FILE_ATTRIBUTE_OFFLINE.0
        |FILE_ATTRIBUTE_RECALL_ON_OPEN.0|FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS.0)!=0
}

fn reviewed_json_import_limit(purpose: FilePurpose) -> u64 {
    if purpose == FilePurpose::PersonalPinsImport { 2_000_000 } else { SPACES_CONTENT_IMPORT_BYTES }
}

#[cfg(test)]
#[test]
fn personal_pins_import_has_its_own_byte_limit() {
    assert_eq!(reviewed_json_import_limit(FilePurpose::PersonalPinsImport), 2_000_000);
    assert_eq!(reviewed_json_import_limit(FilePurpose::SpacesContentImport), SPACES_CONTENT_IMPORT_BYTES);
}

fn check_spaces_import_metadata(path:&Path, purpose:FilePurpose)->Result<(),PlatformError> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        let metadata=std::fs::symlink_metadata(path).map_err(|_|PlatformError::Denied)?;
        if metadata.is_file() && !metadata.file_type().is_symlink()
            && metadata.len()<=reviewed_json_import_limit(purpose)
            && !spaces_import_unavailable_attributes(metadata.file_attributes()) {
            return Ok(());
        }
    }
    #[cfg(not(windows))]
    let _=(path,purpose);
    Err(PlatformError::Denied)
}

fn check_spaces_import_handle_attributes(file:&File)->Result<(),PlatformError> {
    #[cfg(windows)]
    {
        if !spaces_import_unavailable_attributes(information(file)?.dwFileAttributes){return Ok(());}
    }
    #[cfg(not(windows))]
    let _=file;
    Err(PlatformError::Denied)
}

fn open_spaces_import(path:&Path)->Result<File,PlatformError> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows::Win32::Storage::FileSystem::{FILE_FLAG_OPEN_NO_RECALL,FILE_FLAG_OPEN_REPARSE_POINT};
        // Keep the existing read-only/share-read handle policy; explicitly
        // avoid materializing a remote or offline placeholder on open.
        return options(false).custom_flags(FILE_FLAG_OPEN_NO_RECALL.0|FILE_FLAG_OPEN_REPARSE_POINT.0)
            .open(path).map_err(|_|PlatformError::Denied);
    }
    #[cfg(not(windows))]
    {let _=path;Err(PlatformError::Unavailable)}
}
fn open_attributes(path: &Path) -> Result<File, PlatformError> {
    let mut opts = options(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows::Win32::Storage::FileSystem::*;
        opts.access_mode(FILE_READ_ATTRIBUTES.0)
            .share_mode(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0 | FILE_SHARE_DELETE.0);
    }
    opts.open(path).map_err(|_| PlatformError::Denied)
}
fn pin_parents(path: &Path) -> Result<Vec<(PathBuf, File)>, PlatformError> {
    pin_parents_with_import_policy(path,false)
}
fn pin_parents_with_import_policy(path:&Path,spaces_import:bool)->Result<Vec<(PathBuf,File)>,PlatformError> {
    let ancestors: Vec<_> = path
        .parent()
        .ok_or(PlatformError::Denied)?
        .ancestors()
        .collect();
    let mut pins = Vec::new();
    for parent in ancestors.into_iter().rev() {
        let mut opts = options(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::{MetadataExt,OpenOptionsExt};
            use windows::Win32::Storage::FileSystem::*;
            if spaces_import {
                let metadata=std::fs::symlink_metadata(parent).map_err(|_|PlatformError::Denied)?;
                if !metadata.is_dir() || spaces_import_unavailable_attributes(metadata.file_attributes()) {
                    return Err(PlatformError::Denied);
                }
                opts.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0|FILE_FLAG_BACKUP_SEMANTICS.0|FILE_FLAG_OPEN_NO_RECALL.0);
            }
            opts.access_mode(FILE_READ_ATTRIBUTES.0)
                .share_mode(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0);
        }
        let file = opts.open(parent).map_err(|_| PlatformError::Denied)?;
        check_parent(parent, &file)?;
        if spaces_import {check_spaces_import_handle_attributes(&file)?;}
        pins.push((parent.to_path_buf(), file));
    }
    Ok(pins)
}
fn check_parent(path: &Path, file: &File) -> Result<(), PlatformError> {
    let meta = std::fs::symlink_metadata(path).map_err(|_| PlatformError::Denied)?;
    if !meta.is_dir() || meta.file_type().is_symlink() {
        return Err(PlatformError::Denied);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
            return Err(PlatformError::Denied);
        }
        let held = information(file)?;
        let current = information(&open_attributes(path)?)?;
        if held.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0
            || file_identity(&held) != file_identity(&current)
        {
            return Err(PlatformError::Denied);
        }
    }
    #[cfg(not(windows))]
    let _ = file;
    Ok(())
}
fn validate_file(file: &File, purpose: FilePurpose) -> Result<(u32, u64), PlatformError> {
    validate_picker_file(file, purpose, None)
}
fn validate_picker_file(
    file: &File,
    purpose: FilePurpose,
    selected: Option<&Path>,
) -> Result<(u32, u64), PlatformError> {
    let meta = file.metadata().map_err(|_| PlatformError::Denied)?;
    let max_size = if purpose == FilePurpose::SiteFontImport {
        if !selected.and_then(Path::extension).is_some_and(|ext|
            ["woff", "woff2", "ttf", "otf"].iter().any(|allowed| ext.eq_ignore_ascii_case(allowed))) {
            return Err(PlatformError::Denied);
        }
        5 * 1024 * 1024
    } else if purpose == FilePurpose::SiteImageImport {
        if !selected.and_then(Path::extension).is_some_and(|ext|
            ["png", "jpg", "jpeg", "webp", "gif"].iter().any(|allowed| ext.eq_ignore_ascii_case(allowed))) {
            return Err(PlatformError::Denied);
        }
        5 * 1024 * 1024
    } else if matches!(purpose, FilePurpose::SpacesContentImport | FilePurpose::PersonalPinsImport) {
        if !selected.and_then(Path::extension).is_some_and(|ext|ext.eq_ignore_ascii_case("json")) {
            return Err(PlatformError::Denied);
        }
        check_spaces_import_handle_attributes(file)?;
        reviewed_json_import_limit(purpose)
    } else if matches!(purpose, FilePurpose::WorkRecoveryExport | FilePurpose::WorkBackupCopy | FilePurpose::ProjectRecoveryCopy | FilePurpose::SpacesContentExport | FilePurpose::CodeFilteredTranscript | FilePurpose::CodeTerminalOutput | FilePurpose::ImportedTranscript | FilePurpose::ProjectTextCopy) {
        0
    } else if purpose == FilePurpose::MuseExecutable {
        muse_executable::candidate(meta.len())?.bytes
    } else if purpose == FilePurpose::GoalValidationNode {
        128 * 1024 * 1024
    } else if purpose == FilePurpose::CodeDraftImages {
        8 * 1024 * 1024
    } else if purpose == FilePurpose::DocumentPreview {
        100 * 1024 * 1024
    } else if purpose == FilePurpose::FinanceCsv {
        16 * 1024 * 1024
    } else if matches!(purpose, FilePurpose::WorkImport | FilePurpose::WorkMedia)
        && selected.and_then(Path::extension).is_some_and(|ext| {
            ext.eq_ignore_ascii_case("mp4") || ext.eq_ignore_ascii_case("mov")
        })
    {
        // Only a retained Work movie may use the streaming limit. Other
        // callers also use WorkImport for ordinary, bounded read handles.
        musebench_core::work::limits::MAX_ASSET_BYTES
    } else {
        256 * 1024 * 1024
    };
    if if matches!(purpose,FilePurpose::ProjectOpen | FilePurpose::SiteFolder | FilePurpose::PreferencesExportFolder | FilePurpose::PersonalPinsExportFolder | FilePurpose::WorkExportFolder | FilePurpose::FinanceExportFolder | FilePurpose::SitesExportFolder | FilePurpose::CodeExportFolder) { !meta.is_dir() } else { !meta.is_file() || meta.len() > max_size } {
        return Err(PlatformError::Denied);
    }
    #[cfg(windows)]
    {
        use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
        let info = information(file)?;
        if info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 || (!matches!(purpose,FilePurpose::ProjectOpen | FilePurpose::SiteFolder | FilePurpose::PreferencesExportFolder | FilePurpose::PersonalPinsExportFolder | FilePurpose::WorkExportFolder | FilePurpose::FinanceExportFolder | FilePurpose::SitesExportFolder | FilePurpose::CodeExportFolder) && info.nNumberOfLinks != 1) {
            return Err(PlatformError::Denied);
        }
        Ok(file_identity(&info))
    }
    #[cfg(not(windows))]
    {
        Err(PlatformError::Unavailable)
    }
}
#[cfg(windows)]
fn information(
    file: &File,
) -> Result<windows::Win32::Storage::FileSystem::BY_HANDLE_FILE_INFORMATION, PlatformError> {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::{
        Foundation::HANDLE,
        Storage::FileSystem::{GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION},
    };
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info) }
        .map_err(|_| PlatformError::Denied)?;
    Ok(info)
}
#[cfg(windows)]
fn file_identity(
    info: &windows::Win32::Storage::FileSystem::BY_HANDLE_FILE_INFORMATION,
) -> (u32, u64) {
    (
        info.dwVolumeSerialNumber,
        (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow),
    )
}

#[cfg(windows)]
pub use system::{SystemWindowsBackend, WindowLifetime};
/// The original Personal menu opens the selected provider destination in
/// the user's default browser. Only an ordinary window with a live profile can
/// issue this action. No address or account material comes from a document.
#[cfg(windows)]
pub fn open_personal_destination(
    profile: &crate::ordinary_profile::OrdinaryProfile,
    destination: musebench_core::personal::PersonalDestination,
) -> PlatformOutcome<()> {
    dispatch_personal_destination(profile, destination, |target| {
        system::open_in_browser(None, target)
    })
}
#[cfg(windows)]
pub(crate) fn dispatch_personal_destination(
    profile: &crate::ordinary_profile::OrdinaryProfile,
    destination: musebench_core::personal::PersonalDestination,
    open: impl FnOnce(&'static str) -> PlatformOutcome<()>,
) -> PlatformOutcome<()> {
    if profile.revalidate().is_err() {
        return PlatformOutcome::Denied;
    }
    open(destination.target())
}
#[cfg(windows)]
mod system {
    use super::*;
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Arc, LazyLock, Mutex,
    };
    use windows::{
        core::{Interface, PCWSTR},
        Win32::{
            Foundation::{HANDLE, HGLOBAL, HWND},
            System::{Com::*, DataExchange::*, Memory::*},
            UI::{Shell::*, WindowsAndMessaging::*},
        },
    };
    const UNICODE_TEXT: u32 = 13;

    // Each surface owns a separate service STA. Windows disables the physical
    // owner during Show, but an accessibility invocation can still reach it.
    static OPEN_PICKERS: LazyLock<Mutex<std::collections::HashSet<usize>>> =
        LazyLock::new(|| Mutex::new(std::collections::HashSet::new()));

    struct WindowPicker(usize);
    impl WindowPicker {
        fn acquire(owner: usize) -> Option<Self> {
            let mut owners = OPEN_PICKERS.try_lock().ok()?;
            if !owners.insert(owner) { return None; }
            Some(Self(owner))
        }
    }
    impl Drop for WindowPicker {
        fn drop(&mut self) {
            // The registry guard only protects HashSet operations. Drop must
            // remove the owner even under contention to allow the next dialog.
            let mut owners = OPEN_PICKERS.lock().unwrap_or_else(|e| e.into_inner());
            owners.remove(&self.0);
        }
    }

    #[test]
    fn file_picker_serializes_surfaces_for_the_same_window() {
        let first = WindowPicker::acquire(1001).unwrap();
        assert!(WindowPicker::acquire(1001).is_none());
        let other = WindowPicker::acquire(1002).unwrap();
        drop(first);
        assert!(WindowPicker::acquire(1001).is_some());
        drop(other);
    }
    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(Some(0)).collect()
    }
    pub(super) fn open_in_browser(owner: Option<HWND>, destination: &str) -> PlatformOutcome<()> {
        let destination = wide(destination);
        let verb = wide("open");
        let result = unsafe {
            ShellExecuteW(
                owner,
                PCWSTR(verb.as_ptr()),
                PCWSTR(destination.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                SW_SHOWNORMAL,
            )
        };
        if result.0 as isize > 32 {
            PlatformOutcome::Completed(())
        } else {
            unavailable()
        }
    }
    #[derive(Default)]
    struct PickerIntent {
        action: Mutex<Option<String>>,
        cancelled: AtomicBool,
    }
    impl PickerIntent {
        fn track(&self, action: &str) -> Result<(), PlatformError> {
            let mut current = self.action.try_lock().map_err(|_| PlatformError::Denied)?;
            *current = Some(action.to_owned());
            self.cancelled.store(false, Ordering::Release);
            Ok(())
        }
        fn cancel(&self) {
            self.cancelled.store(true, Ordering::Release);
        }
        fn matches(&self, action: &str) -> bool {
            self.action.try_lock().is_ok_and(|current| {
                !self.cancelled.load(Ordering::Acquire)
                    && current.as_deref().is_none_or(|id| id == action)
            })
        }
    }
    #[test]
    fn picker_cancellation_does_not_wait_for_action_guard() {
        let intent = PickerIntent::default();
        intent.track("first").unwrap();
        let guard = intent.action.lock().unwrap();
        assert!(!intent.matches("first"));
        assert!(intent.track("second").is_err());
        intent.cancel();
        drop(guard);
        assert!(!intent.matches("first"));
        intent.track("second").unwrap();
        assert!(intent.matches("second"));
        assert!(!intent.matches("first"));
    }
    #[derive(Clone)]
    pub struct WindowLifetime {
        live: Arc<AtomicBool>,
        hwnd: usize,
        owner_thread: u32,
        picker: Arc<PickerIntent>,
    }
    impl WindowLifetime {
        pub fn revoke(&self) {
            self.live.store(false, Ordering::Release);
        }
        pub fn same_owner(&self, other: &Self) -> bool {
            Arc::ptr_eq(&self.live, &other.live)
        }
        pub fn owns_window(&self, hwnd: usize) -> bool {
            let mut pid = 0;
            let window = HWND(hwnd as *mut _);
            self.live.load(Ordering::Acquire) && self.hwnd == hwnd
                && unsafe { IsWindow(Some(window)).as_bool()
                    && GetWindowThreadProcessId(window, Some(&mut pid)) == self.owner_thread }
                && pid == std::process::id()
        }
        /// Called by the UI before enqueueing a modal. A later epoch may
        /// cancel it even before the worker enters the Windows modal loop.
        pub fn track_picker(&self, action: &str) -> Result<(), PlatformError> {
            if action.is_empty() || !self.owns_window(self.hwnd) { return Err(PlatformError::Denied); }
            self.picker.track(action)
        }
        pub fn cancel_picker(&self) {
            // Cancellation must not wait for the modal STA's action guard.
            self.picker.cancel();
        }
        fn current_picker(&self, action: &str) -> bool {
            self.owns_window(self.hwnd)
                && self.picker.matches(action)
        }
    }
    // IFileDialog is apartment-bound. Close exactly this dialog on the STA
    // that owns Show, and never post keys or window messages to another app.
    struct RunningPicker {
        timer: usize,
        dialog: IFileDialog,
        lifetime: WindowLifetime,
        action: String,
    }
    thread_local! {
        static RUNNING_PICKER: RefCell<Option<RunningPicker>> = const { RefCell::new(None) };
    }
    unsafe extern "system" fn cancel_stale_picker(_: HWND, _: u32, timer: usize, _: u32) {
        let dialog = RUNNING_PICKER.with(|slot| {
            let active = slot.try_borrow().ok()?;
            let picker = active.as_ref()?;
            (picker.timer == timer && !picker.lifetime.current_picker(&picker.action))
                .then(|| picker.dialog.clone())
        });
        if let Some(dialog) = dialog {
            let _ = unsafe { dialog.Close(windows::core::HRESULT::from_win32(
                windows::Win32::Foundation::ERROR_CANCELLED.0,
            )) };
        }
    }
    struct PickerTimer(usize);
    impl PickerTimer {
        fn start(dialog: &IFileDialog, lifetime: &WindowLifetime, action: &str) -> windows::core::Result<Self> {
            if !lifetime.current_picker(action) || RUNNING_PICKER.with(|slot| slot.borrow().is_some()) {
                return Err(windows::core::Error::from_hresult(windows::core::HRESULT::from_win32(
                    windows::Win32::Foundation::ERROR_CANCELLED.0,
                )));
            }
            let timer = unsafe { SetTimer(None, 0, 100, Some(cancel_stale_picker)) };
            if timer == 0 { return Err(windows::core::Error::from_win32()); }
            RUNNING_PICKER.with(|slot| slot.replace(Some(RunningPicker {
                timer, dialog: dialog.clone(), lifetime: lifetime.clone(), action: action.to_owned(),
            })));
            Ok(Self(timer))
        }
    }
    impl Drop for PickerTimer {
        fn drop(&mut self) {
            let _ = unsafe { KillTimer(None, self.0) };
            RUNNING_PICKER.with(|slot| slot.take());
        }
    }
    pub struct SystemWindowsBackend {
        hwnd: usize,
        generation: u64,
        owner: String,
        lifetime: WindowLifetime,
    }
    impl SystemWindowsBackend {
        pub fn new(hwnd: usize, generation: u64, owner: String) -> Result<Self, PlatformError> {
            if hwnd == 0 || generation == 0 || owner.is_empty() {
                return Err(PlatformError::Denied);
            }
            let mut pid = 0;
            let thread = unsafe { GetWindowThreadProcessId(HWND(hwnd as *mut _), Some(&mut pid)) };
            if thread == 0 || pid != std::process::id() {
                return Err(PlatformError::Denied);
            }
            Ok(Self {
                hwnd,
                generation,
                owner,
                lifetime: WindowLifetime {
                    live: Arc::new(AtomicBool::new(true)), hwnd, owner_thread: thread,
                    picker: Arc::new(PickerIntent::default()),
                },
            })
        }
        pub fn lifetime(&self) -> WindowLifetime {
            self.lifetime.clone()
        }
        fn hwnd(&self) -> HWND {
            HWND(self.hwnd as *mut _)
        }
        fn live(&self) -> bool {
            self.lifetime.owns_window(self.hwnd)
        }
        fn dialog(&self, context: &NativeActionContext, request: &PlatformRequest) -> PlatformOutcome<Vec<PathBuf>> {
            let Some(_picker) = WindowPicker::acquire(self.hwnd) else {
                return PlatformOutcome::Denied;
            };
            let init = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
            if init.is_err() {
                return unavailable();
            }
            struct ComScope;
            impl Drop for ComScope {
                fn drop(&mut self) {
                    unsafe {
                        CoUninitialize();
                    }
                }
            }
            let _com = ComScope;
            let result = unsafe { self.show_dialog(request, &context.action_id) };
            if !self.lifetime.current_picker(&context.action_id) {
                return PlatformOutcome::Denied;
            }
            // The UI owner restores saved focus only for the same live modal
            // and document epoch. The worker must not steal foreground focus.
            match result {
                Ok(path) => PlatformOutcome::Completed(path),
                Err(error) if error.code().0 as u32 == 0x800704c7 => PlatformOutcome::Cancelled,
                Err(_) => unavailable(),
            }
        }
        unsafe fn show_dialog(&self, request: &PlatformRequest, action: &str) -> windows::core::Result<Vec<PathBuf>> {
            let (dialog, filters, save): (IFileDialog, _, bool) = match request {
                PlatformRequest::PickOpen { filters, .. } => (
                    unsafe {
                        CoCreateInstance::<_, IFileOpenDialog>(
                            &FileOpenDialog,
                            None,
                            CLSCTX_INPROC_SERVER,
                        )?
                    }
                    .cast()?,
                    filters,
                    false,
                ),
                PlatformRequest::PickSave {
                    filters,
                    suggested_name,
                    ..
                } => {
                    let dialog: IFileSaveDialog =
                        unsafe { CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER)? };
                    unsafe {
                        dialog.SetFileName(PCWSTR(wide(suggested_name).as_ptr()))?;
                    }
                    (dialog.cast()?, filters, true)
                }
                _ => {
                    return Err(windows::core::Error::from_hresult(windows::core::HRESULT(
                        0x80070057u32 as i32,
                    )))
                }
            };
            let directory=matches!(request,PlatformRequest::PickOpen {purpose:FilePurpose::ProjectOpen | FilePurpose::SiteFolder | FilePurpose::PreferencesExportFolder | FilePurpose::PersonalPinsExportFolder | FilePurpose::WorkExportFolder | FilePurpose::FinanceExportFolder | FilePurpose::SitesExportFolder | FilePurpose::CodeExportFolder,..});
            match request {
                PlatformRequest::PickOpen { purpose: FilePurpose::WorkMedia, .. } =>
                    unsafe { dialog.SetTitle(windows::core::w!("Import media"))?; },
                PlatformRequest::PickOpen { purpose: FilePurpose::WorkImport, filters }
                    if matches!(filters.as_slice(), [f] if f.extensions.as_slice() == WORK_MEDIA_EXTENSIONS) =>
                    unsafe { dialog.SetTitle(windows::core::w!("Relink managed asset"))?; },
                PlatformRequest::PickOpen { purpose: FilePurpose::CodeDraftImages, .. } =>
                    unsafe { dialog.SetTitle(windows::core::w!("Attach images to this draft"))?; },
                PlatformRequest::PickOpen { purpose: FilePurpose::CodeImage, .. } =>
                    unsafe { dialog.SetTitle(windows::core::w!("Attach an image to this chat"))?; },
                PlatformRequest::PickSave { purpose: FilePurpose::WorkRecoveryExport, suggested_name, .. }
                    if suggested_name.starts_with("MuseBench-captions.") =>
                    unsafe { dialog.SetTitle(windows::core::w!("Save captions to a new file"))?; },
                PlatformRequest::PickSave { purpose: FilePurpose::WorkRecoveryExport, suggested_name, .. }
                    if suggested_name.starts_with("MuseBench-output.") =>
                    unsafe { dialog.SetTitle(windows::core::w!("Save a copy of the verified output"))?; },
                PlatformRequest::PickSave { purpose: FilePurpose::WorkRecoveryExport, suggested_name, .. }
                    if suggested_name.starts_with("MuseBench-original-office.") =>
                    unsafe { dialog.SetTitle(windows::core::w!("Save original Office file to a new file"))?; },
                PlatformRequest::PickSave { purpose: FilePurpose::WorkRecoveryExport, .. } =>
                    unsafe { dialog.SetTitle(windows::core::w!("Export saved revision to a new file"))?; },
                PlatformRequest::PickSave { purpose: FilePurpose::SpacesContentExport, .. } =>
                    unsafe { dialog.SetTitle(windows::core::w!("Save detached Spaces content archive"))?; },
                PlatformRequest::PickOpen { purpose: FilePurpose::SiteFontImport, .. } =>
                    unsafe { dialog.SetTitle(windows::core::w!("Choose a local font for the site"))?; },
                PlatformRequest::PickOpen { purpose: FilePurpose::SiteImageImport, .. } =>
                    unsafe { dialog.SetTitle(windows::core::w!("Choose a local image for the site"))?; },
                PlatformRequest::PickOpen { purpose: FilePurpose::SpacesContentImport, .. } =>
                    unsafe { dialog.SetTitle(windows::core::w!("Open detached Spaces content archive"))?; },
                PlatformRequest::PickOpen { purpose: FilePurpose::PersonalPinsImport, .. } =>
                    unsafe { dialog.SetTitle(windows::core::w!("Choose Personal pins JSON"))?; },
                PlatformRequest::PickSave { purpose: FilePurpose::CodeFilteredTranscript, .. } =>
                    unsafe { dialog.SetTitle(windows::core::w!("Save filtered chat Markdown to a new file"))?; },
                PlatformRequest::PickSave { purpose: FilePurpose::ImportedTranscript, .. } =>
                    unsafe { dialog.SetTitle(windows::core::w!("Save imported conversation to a new file"))?; },
                PlatformRequest::PickSave { purpose: FilePurpose::CodeTerminalOutput, .. } =>
                    unsafe { dialog.SetTitle(windows::core::w!("Save reviewed terminal output to a new text file"))?; },
                PlatformRequest::PickSave { purpose: FilePurpose::ProjectTextCopy, .. } =>
                    unsafe { dialog.SetTitle(windows::core::w!("Save project text to a new file"))?; },
                PlatformRequest::PickSave { purpose: FilePurpose::CodeTranscript, .. } =>
                    unsafe { dialog.SetTitle(windows::core::w!("Export chat"))?; },
                PlatformRequest::PickOpen { purpose: FilePurpose::PreferencesExportFolder, .. } =>
                    unsafe { dialog.SetTitle(windows::core::w!("Choose where to export local desktop preferences"))?; },
                PlatformRequest::PickOpen { purpose: FilePurpose::PersonalPinsExportFolder, .. } =>
                    unsafe { dialog.SetTitle(windows::core::w!("Choose where to export Personal pins"))?; },
                PlatformRequest::PickOpen { purpose: FilePurpose::WorkExportFolder, .. } =>
                    unsafe { dialog.SetTitle(windows::core::w!("Choose where to export Work"))?; },
                PlatformRequest::PickOpen { purpose: FilePurpose::FinanceExportFolder, .. } =>
                    unsafe { dialog.SetTitle(windows::core::w!("Choose where to export Finance data"))?; },
                PlatformRequest::PickOpen { purpose: FilePurpose::SitesExportFolder, .. } =>
                    unsafe { dialog.SetTitle(windows::core::w!("Choose where to export the site"))?; },
                PlatformRequest::PickOpen { purpose: FilePurpose::CodeExportFolder, .. } =>
                    unsafe { dialog.SetTitle(windows::core::w!("Choose where to export the Code library"))?; },
                PlatformRequest::PickOpen { purpose: FilePurpose::SiteFolder, .. } =>
                    unsafe {dialog.SetTitle(windows::core::w!("Choose a built static site folder"))?;},
                PlatformRequest::PickSave {purpose:FilePurpose::DocumentCopy,..} =>
                    unsafe { dialog.SetTitle(windows::core::w!("Save the original previewed file"))?; },
                PlatformRequest::PickOpen { purpose: FilePurpose::DocumentPreview, .. } =>
                    unsafe { dialog.SetTitle(windows::core::w!("Open a document for preview"))?; },
                PlatformRequest::PickOpen { purpose: FilePurpose::FinanceCsv, .. } =>
                    unsafe { dialog.SetTitle(windows::core::w!("Choose a Finance CSV"))?; },
                PlatformRequest::PickOpen { purpose: FilePurpose::MuseExecutable, .. } =>
                    unsafe { dialog.SetTitle(windows::core::w!("Choose the Muse CLI executable"))?; },
                PlatformRequest::PickOpen { purpose: FilePurpose::GoalValidationNode, .. } =>
                    unsafe { dialog.SetTitle(windows::core::w!("Choose the trusted Node executable"))?; },
                PlatformRequest::PickOpen {purpose:FilePurpose::ProjectContext,..} =>
                    unsafe { dialog.SetTitle(windows::core::w!("Attach a project context file"))?; },
                PlatformRequest::PickOpen { purpose: FilePurpose::CodeConversation, .. } =>
                    unsafe { dialog.SetTitle(windows::core::w!("Choose a conversation export"))?; },
                _ => {}
            }
            let multiple = match request {
                PlatformRequest::PickOpen { purpose: FilePurpose::CodeDraftImages, .. } => Some(CODE_DRAFT_IMAGE_LIMIT as u32),
                PlatformRequest::PickOpen { purpose: FilePurpose::WorkSources, .. } => Some(8),
                PlatformRequest::PickOpen { purpose: FilePurpose::WorkMedia, .. } => Some(WORK_MEDIA_SELECTION_LIMIT as u32),
                _ => None,
            };
            let mut opts = FOS_FORCEFILESYSTEM
                | FOS_PATHMUSTEXIST
                | FOS_NOCHANGEDIR
                | FOS_NODEREFERENCELINKS
                | FOS_DONTADDTORECENT;
            opts |= if multiple.is_some() {
                FOS_FILEMUSTEXIST | FOS_ALLOWMULTISELECT
            } else if save {
                FOS_OVERWRITEPROMPT
            } else if directory {
                FOS_PICKFOLDERS
            } else {
                FOS_FILEMUSTEXIST
            };
            if save && !filters.is_empty() {
                opts |= FOS_STRICTFILETYPES;
            }
            unsafe {
                dialog.SetOptions(opts)?;
            }
            let names: Vec<_> = filters.iter().map(|filter| wide(&filter.name)).collect();
            let patterns: Vec<_> = filters
                .iter()
                .map(|filter| {
                    wide(
                        &filter
                            .extensions
                            .iter()
                            .map(|e| format!("*.{e}"))
                            .collect::<Vec<_>>()
                            .join(";"),
                    )
                })
                .collect();
            let specs: Vec<_> = names
                .iter()
                .zip(&patterns)
                .map(|(name, pattern)| Common::COMDLG_FILTERSPEC {
                    pszName: PCWSTR(name.as_ptr()),
                    pszSpec: PCWSTR(pattern.as_ptr()),
                })
                .collect();
            if !specs.is_empty() {
                unsafe {
                    dialog.SetFileTypes(&specs)?;
                    dialog.SetFileTypeIndex(1)?;
                }
            }
            if let PlatformRequest::PickSave { suggested_name, .. } = request {
                if let Some((_, ext)) = suggested_name.rsplit_once('.') {
                    if filters.iter().flat_map(|f| &f.extensions).any(|e| e.eq_ignore_ascii_case(ext)) {
                        unsafe { dialog.SetDefaultExtension(PCWSTR(wide(ext).as_ptr()))?; }
                    }
                }
            }
            let timer = PickerTimer::start(&dialog, &self.lifetime, action)?;
            unsafe { dialog.Show(Some(self.hwnd()))?; }
            drop(timer);
            let items = if let Some(limit) = multiple {
                let items = unsafe { dialog.cast::<IFileOpenDialog>()?.GetResults()? };
                let count = unsafe { items.GetCount()? };
                if !(1..=limit).contains(&count) {
                    return Err(windows::core::Error::from_hresult(windows::core::HRESULT(0x80070057u32 as i32)));
                }
                (0..count).map(|index| unsafe { items.GetItemAt(index) }).collect::<windows::core::Result<Vec<_>>>()?
            } else {
                vec![unsafe { dialog.GetResult()? }]
            };
            items.into_iter().map(|item| {
                let selected = unsafe { item.GetDisplayName(SIGDN_FILESYSPATH)? };
                let path = unsafe { selected.to_string() };
                unsafe { CoTaskMemFree(Some(selected.0.cast())) };
                Ok(PathBuf::from(path?))
            }).collect()

        }
    }
    // A writer owns the movable block until SetClipboardData succeeds.
    // A reader borrows the system's block and must only unlock it.
    struct PendingClipboardText(HGLOBAL);

    impl Drop for PendingClipboardText {
        fn drop(&mut self) {
            // SAFETY: we never construct this guard for a borrowed clipboard handle.
            unsafe { let _ = windows::Win32::Foundation::GlobalFree(Some(self.0)); }
        }
    }

    struct GlobalUnlockGuard(HGLOBAL);

    impl GlobalUnlockGuard {
        fn release_for_transfer(self) -> bool {
            use windows::Win32::Foundation::{ERROR_SUCCESS, GetLastError, SetLastError};
            // The generated Result wrapper treats both zero outcomes as errors.
            // Keep the raw BOOL so we can distinguish a final unlock from a
            // remaining lock or an actual failure before emptying the clipboard.
            #[link(name = "kernel32")]
            unsafe extern "system" {
                #[link_name = "GlobalUnlock"]
                fn unlock_raw(memory: HGLOBAL) -> i32;
            }
            // SAFETY: this guard represents one successful lock on an owned
            // allocation, kept live by PendingClipboardText until transfer.
            unsafe {
                SetLastError(ERROR_SUCCESS);
                let remaining = unlock_raw(self.0) != 0;
                let released = !remaining && GetLastError() == ERROR_SUCCESS;
                if released || remaining {
                    // Our lock was consumed. Never decrement another owner's lock.
                    std::mem::forget(self);
                }
                released
            }
        }
    }

    #[test]
    fn clipboard_unlock_requires_the_final_lock_without_touching_the_clipboard() {
        // SAFETY: a disposable local block is owned until both locks are released.
        unsafe {
            let block = PendingClipboardText(GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, 32).unwrap());
            assert!(!GlobalLock(block.0).is_null());
            let first = GlobalUnlockGuard(block.0);
            assert!(!GlobalLock(block.0).is_null());
            assert!(!GlobalUnlockGuard(block.0).release_for_transfer());
            assert!(first.release_for_transfer());
        }
    }

    impl Drop for GlobalUnlockGuard {
        fn drop(&mut self) {
            // SAFETY: paired with a successful GlobalLock in this scope.
            unsafe { let _ = GlobalUnlock(self.0); }
        }
    }

    fn clipboard_text(units: &[u16]) -> Option<String> {
        let end = units.iter().position(|unit| *unit == 0)?;
        let text = String::from_utf16(&units[..end]).ok()?;
        (text.len() <= MAX_TEXT_BYTES).then_some(text)
    }

    #[test]
    fn clipboard_text_requires_terminated_bounded_utf16() {
        assert_eq!(clipboard_text(&[65, 0, 66]).as_deref(), Some("A"));
        assert_eq!(clipboard_text(&[0xd83d, 0xde00, 0]).as_deref(), Some("😀"));
        assert!(clipboard_text(&[65]).is_none());
        assert!(clipboard_text(&[0xd800, 0]).is_none());
        let mut oversized = vec![0x800; MAX_TEXT_BYTES / 3 + 1];
        oversized.push(0);
        assert!(clipboard_text(&oversized).is_none());
    }

    struct ClipboardScope;
    impl Drop for ClipboardScope {
        fn drop(&mut self) {
            unsafe {
                let _ = CloseClipboard();
            }
        }
    }
    impl WindowsBackend for SystemWindowsBackend {
        fn admits(&self, context: &NativeActionContext) -> bool {
            self.live()
                && context.generation == self.generation
                && context.window_id == self.owner
                && !context.action_id.is_empty()
        }
        fn pick(
            &mut self,
            context: &NativeActionContext,
            request: &PlatformRequest,
        ) -> PlatformOutcome<PathBuf> {
            if !self.admits(context) || !request.valid()
                || matches!(request, PlatformRequest::PickOpen { purpose: FilePurpose::WorkSources | FilePurpose::WorkMedia | FilePurpose::CodeDraftImages, .. })
            {
                return PlatformOutcome::Denied;
            }
            map_outcome(self.dialog(context, request), |mut results| match results.len() {
                1 => PlatformOutcome::Completed(results.remove(0)),
                _ => PlatformOutcome::Denied,
            })
        }
        fn pick_work_sources(&mut self, context: &NativeActionContext, request: &PlatformRequest) -> PlatformOutcome<Vec<PathBuf>> {
            if !self.admits(context) || !request.valid() || !matches!(request, PlatformRequest::PickOpen { purpose: FilePurpose::WorkSources, .. }) {
                return PlatformOutcome::Denied;
            }
            self.dialog(context, request)
        }
        fn pick_code_draft_images(&mut self, context: &NativeActionContext, request: &PlatformRequest) -> PlatformOutcome<Vec<PathBuf>> {
            if !self.admits(context) || !request.valid() || !matches!(request, PlatformRequest::PickOpen { purpose: FilePurpose::CodeDraftImages, .. }) {
                return PlatformOutcome::Denied;
            }
            self.dialog(context, request)
        }
        fn pick_work_media(&mut self, context: &NativeActionContext, request: &PlatformRequest) -> PlatformOutcome<Vec<PathBuf>> {
            if !self.admits(context) || !request.valid() || !matches!(request, PlatformRequest::PickOpen { purpose: FilePurpose::WorkMedia, .. }) {
                return PlatformOutcome::Denied;
            }
            self.dialog(context, request)
        }
        fn clipboard_read(&mut self) -> PlatformOutcome<String> {
            if !self.live() {
                return PlatformOutcome::Denied;
            }
            unsafe {
                if OpenClipboard(Some(self.hwnd())).is_err() {
                    return unavailable();
                }
                let _scope = ClipboardScope;
                if IsClipboardFormatAvailable(UNICODE_TEXT).is_err() {
                    return PlatformOutcome::Completed(String::new());
                }
                let Ok(handle) = GetClipboardData(UNICODE_TEXT) else {
                    return unavailable();
                };
                let global = HGLOBAL(handle.0);
                let size = GlobalSize(global);
                if size == 0 || size > (MAX_TEXT_BYTES + 1) * 2 || !size.is_multiple_of(2) {
                    return PlatformOutcome::Denied;
                }
                let ptr = GlobalLock(global);
                if ptr.is_null() {
                    return unavailable();
                }
                let _lock = GlobalUnlockGuard(global);
                // SAFETY: GlobalLock returned an aligned non-null pointer to this
                // even-sized allocation. The lock drops before ClipboardScope.
                let units = std::slice::from_raw_parts(ptr.cast::<u16>(), size / 2);
                match clipboard_text(units) {
                    Some(text) => PlatformOutcome::Completed(text),
                    _ => PlatformOutcome::Denied,
                }
            }
        }
        fn clipboard_write(&mut self, text: &str) -> PlatformOutcome<()> {
            if !self.live() || text.len() > MAX_TEXT_BYTES || text.contains('\0') {
                return PlatformOutcome::Denied;
            }
            unsafe {
                let units = wide(text);
                // Zero any allocation padding visible to other clipboard clients.
                let Ok(memory) = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, std::mem::size_of_val(units.as_slice())) else {
                    return unavailable();
                };
                let pending = PendingClipboardText(memory);
                {
                    let pointer = GlobalLock(memory);
                    if pointer.is_null() {
                        return unavailable();
                    }
                    let lock = GlobalUnlockGuard(memory);
                    // SAFETY: the new allocation is disjoint from units and has
                    // room for every code unit including the final terminator.
                    std::ptr::copy_nonoverlapping(units.as_ptr(), pointer.cast::<u16>(), units.len());
                    if !lock.release_for_transfer() {
                        return unavailable();
                    }
                }
                if OpenClipboard(Some(self.hwnd())).is_err() {
                    return unavailable();
                }
                let _scope = ClipboardScope;
                if !self.live() {
                    return PlatformOutcome::Denied;
                }
                if EmptyClipboard().is_err() {
                    return unavailable();
                }
                if SetClipboardData(UNICODE_TEXT, Some(HANDLE(memory.0))).is_err() {
                    return PlatformOutcome::Unknown("clipboard-write".into());
                }
                // Ownership now belongs to Windows, even if closing fails.
                std::mem::forget(pending);
                PlatformOutcome::Completed(())
            }
        }
        fn external_open(&mut self, destination: &str) -> PlatformOutcome<()> {
            if !self.live()
                || !(PlatformRequest::ExternalOpen {
                    destination: destination.into(),
                })
                .valid()
            {
                return PlatformOutcome::Denied;
            }
            open_in_browser(Some(self.hwnd()), destination)
        }
    }
}

#[cfg(windows)]
pub mod checkpoint_file;
#[cfg(not(windows))]
pub mod checkpoint_file {
    use super::ProjectDirectory;
    #[derive(Debug)] pub enum CheckpointWriteError { Rejected, Unknown }
    pub struct CheckpointFileWrite;
    impl CheckpointFileWrite {
        pub fn prepare(_:ProjectDirectory,_:&str,_:[u8;32],_:[u8;32],_:Vec<u8>)->Result<Self,CheckpointWriteError>{Err(CheckpointWriteError::Rejected)}
        pub fn publish_after_pending(&mut self)->Result<(),CheckpointWriteError>{Err(CheckpointWriteError::Rejected)}
    }
}

#[cfg(all(test, windows))]
mod terminal_output_tests;
