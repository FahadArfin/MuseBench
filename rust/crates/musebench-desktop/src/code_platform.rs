//! Native Code retained-file consumer. No paths or raw file bytes in product DTOs.
//! Postimage pending shared-module and serialized Cargo lease.
#[path = "annotation_raster.rs"]
pub(crate) mod annotation_raster;
use crate::{
    native_file_io::{upload_generated_png, upload_held_file, FileIoError, FileIoReceipt},
    native_file_name::import_file_name,
    native_file_service::NativeFileHandle,
    platform_runtime::FileGrantCapability,
};
use musebench_core::code_protocol::Target;
use musebench_platform::services::{FileFilter, FilePurpose};
use serde_json::{json, Value};
use std::{
    fs::File,
    io::{Read, Seek},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread::{self, JoinHandle},
};

#[derive(Clone, Debug)]
pub struct CodeActionBinding {
    pub generation: String,
    pub window_id: String,
    pub view_id: String,
    pub document_epoch: u64,
    pub target: Target,
    pub selection: String,
    pub draft_revision: u64,
    /// Local native editing state, including an un-emitted textarea change.
    /// Deliberately absent from source wire registration.
    pub payload_fingerprint: String,
    pub action_id: String,
}
impl CodeActionBinding {
    pub fn matches(&self, other: &Self) -> bool {
        self.generation == other.generation
            && self.window_id == other.window_id
            && self.view_id == other.view_id
            && self.document_epoch == other.document_epoch
            && self.target.project_id == other.target.project_id
            && self.target.task_id == other.target.task_id
            && self.selection == other.selection
            && self.draft_revision == other.draft_revision
            && self.payload_fingerprint == other.payload_fingerprint
            && self.action_id == other.action_id
    }
    pub fn registration(&self) -> Result<Value, FileIoError> {
        let id = |s: &str| {
            !s.is_empty()
                && s.len() <= 128
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        };
        if !id(&self.generation)
            || !id(&self.window_id)
            || !id(&self.view_id)
            || !id(&self.target.project_id)
            || self.target.task_id.as_ref().is_some_and(|s| !id(s))
            || !id(&self.action_id)
            || self.document_epoch > 9_007_199_254_740_991
            || self.selection.is_empty()
            || self.selection.len() > 4096
            || self.payload_fingerprint.len() != 64
            || !self
                .payload_fingerprint
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(FileIoError::Rejected);
        }
        Ok(
            json!({"domain":"code","windowId":self.window_id,"viewId":self.view_id,
            "documentEpoch":self.document_epoch,"target":self.target,"selection":self.selection,
            "draftRevision":self.draft_revision.to_string(),"actionId":self.action_id}),
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CodeAssetKind {
    Image,
    Conversation,
}
impl CodeAssetKind {
    pub fn source_purpose(self) -> &'static str {
        match self {
            Self::Image => "codeImage",
            Self::Conversation => "codeConversation",
        }
    }
    pub fn platform_purpose(self) -> FilePurpose {
        match self {
            Self::Image => FilePurpose::CodeImage,
            Self::Conversation => FilePurpose::CodeConversation,
        }
    }
    pub fn max_bytes(self) -> u64 {
        match self {
            Self::Image => 8 * 1024 * 1024,
            Self::Conversation => 128 * 1024 * 1024,
        }
    }
    pub fn filters(self) -> Vec<FileFilter> {
        let (name, extensions) = match self {
            Self::Image => (
                "PNG, JPEG or WebP image",
                vec!["png", "jpg", "jpeg", "webp"],
            ),
            Self::Conversation => ("Conversation export", vec!["json", "zip", "md", "txt"]),
        };
        vec![FileFilter {
            name: name.into(),
            extensions: extensions.into_iter().map(str::to_owned).collect(),
        }]
    }
}

#[derive(Clone)]
pub struct CodeAssetGrant {
    pub binding: CodeActionBinding,
    pub kind: CodeAssetKind,
    pub capability: String,
    pub name: String,
    pub generated_receipt: Option<(String, u64)>,
    native_grant: Option<FileGrantCapability>,
    generated_live: Option<Arc<AtomicBool>>,
}
impl CodeAssetGrant {
    pub fn native_current(&self) -> bool {
        self.native_grant
            .as_ref()
            .is_some_and(FileGrantCapability::is_current)
            || self
                .generated_live
                .as_ref()
                .is_some_and(|live| live.load(Ordering::Acquire))
    }
}
// A valid file can still return a short read. Fill the bounded prefix before
// deciding whether an image signature is present.
fn read_image_prefix(reader: &mut impl Read, size: u64, header: &mut [u8; 12]) -> Result<usize, FileIoError> {
    let length = size.min(header.len() as u64) as usize;
    reader.read_exact(&mut header[..length]).map_err(|_| FileIoError::Unavailable)?;
    Ok(length)
}

pub(crate) fn inspect_file(file: &mut File, kind: CodeAssetKind) -> Result<String, FileIoError> {
    let metadata = file.metadata().map_err(|_| FileIoError::Unavailable)?;
    if !metadata.is_file() || metadata.len() == 0 || metadata.len() > kind.max_bytes() {
        return Err(FileIoError::Rejected);
    }
    // Shared Windows helper derives only a bounded basename from this ORIGINAL
    // held handle. It erases parent-path UTF16 and never reopens selected paths.
    let name = import_file_name(file, kind.source_purpose())?;
    if kind == CodeAssetKind::Image {
        let mut header = [0u8; 12];
        file.rewind().map_err(|_| FileIoError::Unavailable)?;
        let length = read_image_prefix(file, metadata.len(), &mut header)?;
        file.rewind().map_err(|_| FileIoError::Unavailable)?;
        let extension = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
        let valid = match extension.as_str() {
            "png" => length >= 8 && header[..8] == [137, 80, 78, 71, 13, 10, 26, 10],
            "jpg" | "jpeg" => length >= 3 && header[..3] == [255, 216, 255],
            "webp" => length >= 12 && &header[..4] == b"RIFF" && &header[8..12] == b"WEBP",
            _ => false,
        };
        header.fill(0);
        if !valid {
            return Err(FileIoError::Rejected);
        }
    }
    Ok(name)
}

pub struct CodeUploadTask {
    binding: CodeActionBinding,
    cancelled: Arc<AtomicBool>,
    worker: Option<JoinHandle<Result<CodeAssetGrant, FileIoError>>>,
}
impl CodeUploadTask {
    pub fn start(
        mut file: File,
        host: NativeFileHandle,
        binding: CodeActionBinding,
        kind: CodeAssetKind,
        current: Arc<AtomicBool>,
        native_grant: FileGrantCapability,
    ) -> Result<Self, FileIoError> {
        if !native_grant.is_current()
            || native_grant.document_epoch() != binding.document_epoch
            || native_grant.purpose() != kind.platform_purpose()
        {
            return Err(FileIoError::Rejected);
        }
        let registration = binding.registration()?;
        let captured = binding.clone();
        let receipt_grant = native_grant.clone();
        let cancelled = Arc::new(AtomicBool::new(false));
        let stop = cancelled.clone();
        let worker = thread::Builder::new()
            .name("code-held-file-import".into())
            .spawn(move || {
                let live: Arc<dyn Fn() -> bool + Send + Sync> =
                    Arc::new(move || current.load(Ordering::Acquire) && native_grant.is_current());
                if !live() || stop.load(Ordering::Acquire) {
                    return Err(FileIoError::Cancelled);
                }
                let name = inspect_file(&mut file, kind)?;
                host.register(registration)?;
                let result = upload_held_file(
                    &mut file,
                    &host,
                    kind.source_purpose(),
                    name.clone(),
                    &live,
                    &stop,
                );
                match result {
                    Ok(FileIoReceipt::Imported { grant })
                        if live() && !stop.load(Ordering::Acquire) =>
                    {
                        Ok(CodeAssetGrant {
                            binding: captured,
                            kind,
                            capability: grant,
                            name,
                            generated_receipt: None,
                            native_grant: Some(receipt_grant),
                            generated_live: None,
                        })
                    }
                    Err(FileIoError::Unknown) => Err(FileIoError::Unknown),
                    other => {
                        // No Code source mutation has been dispatched by this file
                        // worker. Known pre-dispatch failure can revoke its staging.
                        host.revoke()?;
                        match other {
                            Err(error) => Err(error),
                            _ => Err(FileIoError::Cancelled),
                        }
                    }
                }
            })
            .map_err(|_| FileIoError::Unavailable)?;
        Ok(Self {
            binding,
            cancelled,
            worker: Some(worker),
        })
    }
    pub fn binding(&self) -> &CodeActionBinding {
        &self.binding
    }
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
    }
    pub fn poll(&mut self) -> Option<Result<CodeAssetGrant, FileIoError>> {
        if !self.worker.as_ref()?.is_finished() {
            return None;
        }
        Some(
            self.worker
                .take()
                .unwrap()
                .join()
                .unwrap_or(Err(FileIoError::Unknown)),
        )
    }
    #[cfg(test)]
    pub fn joined(&self) -> bool {
        self.worker.is_none()
    }
}
impl Drop for CodeUploadTask {
    fn drop(&mut self) {
        self.cancel();
    }
}

/// A generated image belongs to the same private Code action owner as a
/// selected file, but carries no fabricated operating-system file grant.
pub struct CodeGeneratedUploadTask {
    binding: CodeActionBinding,
    cancelled: Arc<AtomicBool>,
    worker: Option<JoinHandle<Result<CodeAssetGrant, FileIoError>>>,
}
impl CodeGeneratedUploadTask {
    pub fn start(
        width: u32,
        height: u32,
        bytes: Vec<u8>,
        marks: Vec<musebench_core::code_protocol::CodeDraftSaveParamsImagesItemAnnotationMarksItem>,
        host: NativeFileHandle,
        binding: CodeActionBinding,
        current: Arc<AtomicBool>,
    ) -> Result<Self, FileIoError> {
        let registration = binding.registration()?;
        let captured = binding.clone();
        let cancelled = Arc::new(AtomicBool::new(false));
        let stop = cancelled.clone();
        let worker = thread::Builder::new()
            .name("code-generated-image-import".into())
            .spawn(move || {
                let bytes = zeroize::Zeroizing::new(bytes);
                let observed = current.clone();
                let live: Arc<dyn Fn() -> bool + Send + Sync> =
                    Arc::new(move || observed.load(Ordering::Acquire));
                if !live() || stop.load(Ordering::Acquire) {
                    return Err(FileIoError::Cancelled);
                }
                let png = annotation_raster::composite_png(width, height, &bytes, &marks)
                    .map_err(|_| FileIoError::Rejected)?;
                let png = zeroize::Zeroizing::new(png);
                use sha2::{Digest, Sha256};
                let expected = (format!("{:x}", Sha256::digest(&*png)), png.len() as u64);
                if !live() || stop.load(Ordering::Acquire) {
                    return Err(FileIoError::Cancelled);
                }
                host.register(registration)?;
                let name = "annotated.png".to_owned();
                let result = upload_generated_png(&png, &host, name.clone(), &live, &stop);
                match result {
                    Ok(FileIoReceipt::Imported { grant })
                        if live() && !stop.load(Ordering::Acquire) =>
                    {
                        Ok(CodeAssetGrant {
                            binding: captured,
                            kind: CodeAssetKind::Image,
                            capability: grant,
                            name,
                            generated_receipt: Some(expected),
                            native_grant: None,
                            generated_live: Some(current),
                        })
                    }
                    Err(FileIoError::Unknown) => Err(FileIoError::Unknown),
                    other => {
                        host.revoke()?;
                        match other {
                            Err(error) => Err(error),
                            _ => Err(FileIoError::Cancelled),
                        }
                    }
                }
            })
            .map_err(|_| FileIoError::Unavailable)?;
        Ok(Self {
            binding,
            cancelled,
            worker: Some(worker),
        })
    }
    pub fn binding(&self) -> &CodeActionBinding {
        &self.binding
    }
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
    }
    pub fn poll(&mut self) -> Option<Result<CodeAssetGrant, FileIoError>> {
        if !self.worker.as_ref()?.is_finished() {
            return None;
        }
        Some(
            self.worker
                .take()
                .unwrap()
                .join()
                .unwrap_or(Err(FileIoError::Unknown)),
        )
    }
}
impl Drop for CodeGeneratedUploadTask {
    fn drop(&mut self) {
        self.cancel();
    }
}

pub struct CodeRevokeTask(Option<JoinHandle<Result<(), FileIoError>>>);
impl CodeRevokeTask {
    pub fn start(host: NativeFileHandle) -> Result<Self, FileIoError> {
        let worker = thread::Builder::new()
            .name("code-file-revoke".into())
            .spawn(move || host.revoke())
            .map_err(|_| FileIoError::Unavailable)?;
        Ok(Self(Some(worker)))
    }
    pub fn poll(&mut self) -> Option<Result<(), FileIoError>> {
        if !self.0.as_ref()?.is_finished() {
            return None;
        }
        Some(
            self.0
                .take()
                .unwrap()
                .join()
                .unwrap_or(Err(FileIoError::Unknown)),
        )
    }
}

#[cfg(test)]
#[path = "code_platform_tests.rs"]
mod tests;
