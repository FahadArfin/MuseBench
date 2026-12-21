//! Owned trusted-editor child. All COM, GPUI and controller lifetimes stay on the UI thread.
#[cfg(target_os = "windows")]
#[path = "editor_media_stream.rs"]
mod editor_media_stream;
#[cfg(target_os = "windows")]
#[path = "editor_browser_termination.rs"]
mod browser_termination;
#[cfg(target_os = "windows")]
#[path = "editor_browser_termination_windows.rs"]
mod browser_termination_windows;
#[cfg(target_os = "windows")]
#[path = "editor_close_deadline.rs"]
mod close_deadline;
#[path = "editor_close_diagnostic.rs"]
mod close_diagnostic;
#[cfg(target_os = "windows")]
#[path = "editor_close_observation.rs"]
mod close_observation;
#[cfg_attr(test, allow(unused_imports))]
pub(crate) use close_diagnostic::CloseFailureLog;
#[path = "editor_initialization.rs"]
pub(crate) mod initialization;
#[cfg_attr(test, allow(unused_imports))]
pub(crate) use initialization::CleanupState as EditorInitializationCleanup;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
    sync::Arc,
};

const EDITOR_ORIGIN: &str = "https://musebench-editor.localhost";
pub(crate) const ORDINARY_EDIT_METHODS: &[&str] = &[
    "work.document.read", "work.document.readChunk", "work.document.commit",
    "work.document.transfer.begin", "work.document.transfer.chunk", "work.document.transfer.commit", "work.document.transfer.cancel",
    "editor.dirty.changed", "editor.selection.changed", "editor.flush.completed",
    "editor.draft.begin", "editor.draft.chunk", "editor.draft.finish", "editor.draft.cancel", "editor.draft.list", "editor.draft.readChunk",
];

const CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; font-src 'self'; img-src 'self' musebench-work-asset: blob:; media-src musebench-work-asset: blob:; connect-src 'none'; frame-src 'none'; worker-src 'none'; object-src 'none'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'";
/// This is the actual native callback acceptance seam, before either UI queue.
/// The payload itself is owned only by the globally reserved admission token.
pub struct AdmittedEditorRequest {
    source: musebench_core::editor::EditorSource,
    request_id: String,
    method: String,
    admission: crate::editor_service::EditorAdmission,
}
impl AdmittedEditorRequest {
    pub fn admit(
        service: &crate::editor_service::EditorServiceHandle,
        source: musebench_core::editor::EditorSource,
        request: Box<musebench_core::editor::EditorRequest>,
    ) -> Result<Self, crate::editor_service::EditorServiceError> {
        let request_id = request.request_id.clone();
        let method = request.method.clone();
        let admission = service.admit_callback(&source, request)?;
        Ok(Self {
            source,
            request_id,
            method,
            admission,
        })
    }
    pub fn dispatch(
        self,
        service: &crate::editor_service::EditorServiceHandle,
    ) -> Result<crate::editor_service::EditorTicket, crate::editor_service::EditorServiceError>
    {
        service.submit_admitted(self.admission)
    }
}
pub struct EditorResource {
    pub mime: &'static str,
    pub bytes: Vec<u8>,
}
pub struct EditorBundle {
    resources: BTreeMap<String, EditorResource>,
}

#[cfg(any(target_os = "windows", test))]
fn ordinary_asset_signature(mime: &str, bytes: &[u8]) -> bool {
    match mime {
        "image/png" | "image/jpeg" | "image/webp" => {
            let format = match mime {
                "image/png" => image::ImageFormat::Png,
                "image/jpeg" => image::ImageFormat::Jpeg,
                _ => image::ImageFormat::WebP,
            };
            image::guess_format(bytes).ok() == Some(format)
                && crate::code_context::image_annotation_editor::preview_dimensions(bytes, format)
                    .is_some()
        }
        "video/mp4" => bytes.len() >= 12 && &bytes[4..8] == b"ftyp",
        "video/webm" => bytes.starts_with(&[0x1a, 0x45, 0xdf, 0xa3]),
        "audio/wav" => bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WAVE",
        "audio/ogg" => bytes.starts_with(b"OggS"),
        "audio/mpeg" => {
            bytes.starts_with(b"ID3")
                || bytes.len() >= 2 && bytes[0] == 0xff && bytes[1] & 0xe0 == 0xe0
        }
        _ => false,
    }
}

#[cfg(any(target_os = "windows", test))]
pub(crate) fn ordinary_media_signature(mime:&str,bytes:&[u8])->bool {
    matches!(mime,"video/mp4"|"video/webm"|"audio/wav"|"audio/ogg"|"audio/mpeg") && ordinary_asset_signature(mime,bytes)
}

#[cfg(any(target_os = "windows", test))]
use crate::ordinary_http_range::{ordinary_range, OrdinaryRange};

/// Validate only source-owned, revision-bound originals before exposing their
/// bytes at the fixed editor origin. The map belongs to one native view.
#[cfg(any(target_os = "windows", test))]
fn ordinary_editor_assets(
    value: &Value,
    source: &musebench_core::editor::EditorSource,
    item_id: &str,
    revision: u64,
    allow_media: bool,
) -> Result<(BTreeMap<String, EditorResource>, Value), String> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    use sha2::{Digest, Sha256};
    let object = value
        .as_object()
        .filter(|object| object.len() == 6)
        .ok_or("invalid asset result")?;
    if object.get("generation") != Some(&json!(source.generation))
        || object.get("viewId") != Some(&json!(source.view_id))
        || object.get("navigationEpoch") != Some(&json!(source.navigation_epoch))
        || object.get("itemId") != Some(&json!(item_id))
        || object.get("documentRevision") != Some(&json!(revision))
    {
        return Err("stale asset owner".into());
    }
    let images = object
        .get("images")
        .and_then(Value::as_array)
        .filter(|images| images.len() <= 16)
        .ok_or("invalid asset list")?;
    let mut seen = BTreeSet::new();
    let mut resources = BTreeMap::new();
    let mut mapping = Vec::new();
    let mut total = 0usize;
    for image in images {
        let fields = image
            .as_object()
            .filter(|fields| fields.len() == 5)
            .ok_or("invalid asset")?;
        let id = fields
            .get("assetId")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty() && id.encode_utf16().count() <= 128)
            .ok_or("invalid asset identity")?;
        if !seen.insert(id.to_owned()) {
            return Err("duplicate asset".into());
        }
        let hash = fields
            .get("sha256")
            .and_then(Value::as_str)
            .filter(|v| {
                v.len() == 64
                    && v.bytes()
                        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            })
            .ok_or("invalid asset hash")?;
        let mime = match fields.get("mediaType").and_then(Value::as_str) {
            Some("image/png") => "image/png",
            Some("image/jpeg") => "image/jpeg",
            Some("image/webp") => "image/webp",
            Some("video/mp4") if allow_media => "video/mp4",
            Some("video/webm") if allow_media => "video/webm",
            Some("audio/wav") if allow_media => "audio/wav",
            Some("audio/ogg") if allow_media => "audio/ogg",
            Some("audio/mpeg") if allow_media => "audio/mpeg",
            _ => return Err("unsupported asset type".into()),
        };
        let encoded = fields
            .get("data")
            .and_then(Value::as_str)
            .filter(|v| v.len() <= 700_000)
            .ok_or("invalid asset bytes")?;
        let bytes = STANDARD
            .decode(encoded)
            .map_err(|_| "invalid asset encoding")?;
        total = total
            .checked_add(bytes.len())
            .filter(|n| *n <= 512 * 1024)
            .ok_or("asset byte budget")?;
        if fields.get("bytes").and_then(Value::as_u64) != Some(bytes.len() as u64)
            || STANDARD.encode(&bytes) != encoded
            || format!("{:x}", Sha256::digest(&bytes)) != hash
            || !ordinary_asset_signature(mime, &bytes)
        {
            return Err("asset content mismatch".into());
        }
        let url = format!("{EDITOR_ORIGIN}/ordinary-assets/{hash}");
        if let Some(existing) = resources.get(&url) {
            let existing: &EditorResource = existing;
            if existing.mime != mime || existing.bytes != bytes {
                return Err("asset identity conflict".into());
            }
        } else {
            resources.insert(url.clone(), EditorResource { mime, bytes });
        }
        mapping.push(json!({"assetId":id,"url":url}));
    }
    Ok((
        resources,
        json!({"type":"editor.assets","generation":source.generation,"viewId":source.view_id,"navigationEpoch":source.navigation_epoch,"itemId":item_id,"documentRevision":revision,"assets":mapping}),
    ))
}
#[cfg(test)]
mod ordinary_editor_assets_tests {
    use super::*;
    use base64::{Engine, engine::general_purpose::STANDARD};
    use sha2::{Digest, Sha256};

    #[test]
    fn bounded_original_media_and_exact_byte_ranges() {
        let source = musebench_core::editor::EditorSource {
            generation: "generation".into(),
            view_id: "view".into(),
            navigation_epoch: 1,
            url: musebench_core::editor::EDITOR_DOCUMENT_URL.into(),
            top_frame: true,
        };
        let bytes = b"RIFFxxxxWAVEsample";
        let hash = format!("{:x}", Sha256::digest(bytes));
        let value = json!({"generation":"generation","viewId":"view","navigationEpoch":1,"itemId":"item","documentRevision":7,"images":[{"assetId":"audio","mediaType":"audio/wav","sha256":hash,"bytes":bytes.len(),"data":STANDARD.encode(bytes)}]});
        assert!(ordinary_editor_assets(&value, &source, "item", 7, false).is_err());
        assert!(ordinary_editor_assets(&value, &source, "item", 7, true).is_ok());
        let mut bad = value.clone();
        bad["images"][0]["mediaType"] = json!("video/mp4");
        assert!(ordinary_editor_assets(&bad, &source, "item", 7, true).is_err());
        assert_eq!(ordinary_range(None, 10), OrdinaryRange::Full);
        assert_eq!(
            ordinary_range(Some("bytes=2-5"), 10),
            OrdinaryRange::Partial(2, 5)
        );
        assert_eq!(
            ordinary_range(Some("bytes=8-"), 10),
            OrdinaryRange::Partial(8, 9)
        );
        assert_eq!(
            ordinary_range(Some("bytes=-3"), 10),
            OrdinaryRange::Partial(7, 9)
        );
        assert_eq!(
            ordinary_range(Some("bytes=10-"), 10),
            OrdinaryRange::Unsatisfiable
        );
        assert_eq!(
            ordinary_range(Some("bytes=0-2,4-5"), 10),
            OrdinaryRange::Unsatisfiable
        );
        assert_eq!(
            ordinary_range(Some("bytes=-0"), 10),
            OrdinaryRange::Unsatisfiable
        );
    }

    #[test]
    fn original_image_is_scoped_and_mismatches_are_rejected() {
        let bytes = STANDARD.decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+/aZkAAAAASUVORK5CYII=").unwrap();
        let hash = format!("{:x}", Sha256::digest(&bytes));
        let source = musebench_core::editor::EditorSource {
            generation: "generation".into(),
            view_id: "view".into(),
            navigation_epoch: 1,
            url: musebench_core::editor::EDITOR_DOCUMENT_URL.into(),
            top_frame: true,
        };
        let value = json!({"generation":"generation","viewId":"view","navigationEpoch":1,
            "itemId":"item","documentRevision":7,"images":[{"assetId":"asset-1",
            "mediaType":"image/png","sha256":hash,"bytes":bytes.len(),"data":STANDARD.encode(&bytes)}]});
        let (map, event) = ordinary_editor_assets(&value, &source, "item", 7, false).unwrap();
        assert_eq!(map.len(), 1);
        assert_eq!(event["assets"][0]["assetId"], "asset-1");
        assert!(ordinary_editor_assets(&value, &source, "other", 7, false).is_err());
        assert!(ordinary_editor_assets(&value, &source, "item", 8, false).is_err());
        let mut bad = value.clone();
        bad["images"][0]["sha256"] = json!("0".repeat(64));
        assert!(ordinary_editor_assets(&bad, &source, "item", 7, false).is_err());
        let mut duplicate = value.clone();
        duplicate["images"]
            .as_array_mut()
            .unwrap()
            .push(value["images"][0].clone());
        assert!(ordinary_editor_assets(&duplicate, &source, "item", 7, false).is_err());
    }
}
/// Original host proof can arrive before the page's flush-completed reply. Hold
/// it while those already-dispatched replies settle; never turn queue admission,
/// an expired ticket or a newer document into a successful close.
#[derive(Default)]
pub struct EditorCloseProof {
    proof: Option<(u64, u64)>,
}
impl EditorCloseProof {
    pub fn record(&mut self, value: &Value) -> Result<(), String> {
        let valid = value.as_object().is_some_and(|o| {
            o.len() == 3
                && ["status", "editSequence", "revision"]
                    .iter()
                    .all(|k| o.contains_key(*k))
        }) && value["status"] == "confirmed"
            && value["editSequence"]
                .as_u64()
                .is_some_and(|n| n <= 9_007_199_254_740_991)
            && value["revision"]
                .as_u64()
                .is_some_and(|n| n <= 9_007_199_254_740_991);
        if !valid || self.proof.is_some() {
            return Err(
                "Editor close did not receive its original confirmed persistence proof.".into(),
            );
        }
        self.proof = Some((
            value["editSequence"].as_u64().expect("validated sequence"),
            value["revision"].as_u64().expect("validated revision"),
        ));
        Ok(())
    }
    pub fn ready(
        &self,
        last_revision: Option<u64>,
        pending_page: usize,
        queued_page: usize,
    ) -> Result<bool, String> {
        let Some((_, revision)) = self.proof else {
            return Ok(false);
        };
        if pending_page > 0 || queued_page > 0 {
            return Ok(false);
        }
        if last_revision != Some(revision) {
            return Err("Editor document changed after its persistence proof.".into());
        }
        Ok(true)
    }
    pub fn verify_lifecycle(&self, state: &Value) -> Result<(), String> {
        let Some((sequence, revision)) = self.proof else {
            return Err("No original editor close proof.".into());
        };
        if state["editSequence"].as_u64() != Some(sequence)
            || state["savedSequence"].as_u64() != Some(sequence)
            || state["savedRevision"].as_u64() != Some(revision)
            || state["dirty"] != false
            || state["outcomeUnknown"] != false
            || state["pendingMutations"] != 0
            || state["pendingTransfers"] != 0
            || state["pendingDrafts"] != 0
            || state["flushState"] != "idle"
        {
            return Err(
                "Editor lifecycle advanced or became unsettled after its persistence proof.".into(),
            );
        }
        Ok(())
    }
}
fn resource_path(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 256
        && value.split('/').all(|part| {
            !part.is_empty()
                && part != "."
                && part != ".."
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-' || b == b'.')
        })
}
fn mime(path: &str) -> Option<&'static str> {
    Some(match path.rsplit('.').next()? {
        "html" => "text/html; charset=utf-8",
        "js" => "text/javascript",
        "css" => "text/css",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "svg" => "image/svg+xml",
        "webp" => "image/webp",
        "woff2" => "font/woff2",
        _ => return None,
    })
}
impl EditorBundle {
    /// Run on the caller's bounded IO worker. Snapshot checked resources before
    /// native construction, so no page-provided path or UI-thread file read exists.
    pub fn load(directory: &Path) -> Result<Arc<Self>, String> {
        let root = directory.canonicalize().map_err(|e| e.to_string())?;
        if root.file_name().and_then(|s| s.to_str()) != Some("dist-editor") {
            return Err("trusted editor requires the bundled dist-editor directory".into());
        }
        let manifest_path = root.join(".vite/manifest.json");
        if fs::metadata(&manifest_path)
            .map_err(|e| e.to_string())?
            .len()
            > 1024 * 1024
        {
            return Err("editor manifest exceeds budget".into());
        }
        let manifest: Value =
            serde_json::from_slice(&fs::read(&manifest_path).map_err(|e| e.to_string())?)
                .map_err(|e| e.to_string())?;
        let entries = manifest
            .as_object()
            .filter(|m| !m.is_empty() && m.len() <= 256)
            .ok_or("invalid editor manifest")?;
        if entries
            .get("index.html")
            .and_then(|e| e["isEntry"].as_bool())
            != Some(true)
        {
            return Err("editor manifest lacks its fixed entry".into());
        }
        let mut files = BTreeSet::from(["index.html".to_owned()]);
        for entry in entries.values() {
            let file = entry["file"]
                .as_str()
                .ok_or("editor manifest lacks a resource")?;
            files.insert(file.to_owned());
            for key in ["css", "assets"] {
                if let Some(list) = entry.get(key) {
                    for resource in list.as_array().ok_or("invalid editor resource list")? {
                        files.insert(
                            resource
                                .as_str()
                                .ok_or("invalid editor resource path")?
                                .into(),
                        );
                    }
                }
            }
            for key in ["imports", "dynamicImports"] {
                if let Some(list) = entry.get(key) {
                    for import in list.as_array().ok_or("invalid editor import list")? {
                        if !import.as_str().is_some_and(|s| entries.contains_key(s)) {
                            return Err("editor import absent from checked manifest".into());
                        }
                    }
                }
            }
        }
        if files.len() > 512 {
            return Err("editor resource count exceeds budget".into());
        }
        let mut resources = BTreeMap::new();
        let mut total = 0usize;
        for name in files {
            if !resource_path(&name) || name.starts_with('.') {
                return Err("editor resource path is not canonical".into());
            }
            let content_type = mime(&name).ok_or("editor resource type denied")?;
            let file = root.join(&name);
            let canonical = file.canonicalize().map_err(|e| e.to_string())?;
            if canonical != file || !canonical.starts_with(&root) {
                return Err("editor bundle resource escapes its fixed directory".into());
            }
            let metadata = fs::symlink_metadata(&file).map_err(|e| e.to_string())?;
            if !metadata.is_file() || metadata.len() > 16 * 1024 * 1024 {
                return Err("editor bundle resource is not a bounded regular file".into());
            }
            #[cfg(target_os = "windows")]
            {
                use std::os::windows::fs::MetadataExt;
                if metadata.file_attributes() & 0x400 != 0 {
                    return Err("editor resource reparse point denied".into());
                }
            }
            let bytes = fs::read(&file).map_err(|e| e.to_string())?;
            total = total
                .checked_add(bytes.len())
                .ok_or("editor bundle budget exceeded")?;
            if total > 32 * 1024 * 1024 {
                return Err("editor bundle budget exceeded".into());
            }
            resources.insert(
                name,
                EditorResource {
                    mime: content_type,
                    bytes,
                },
            );
        }
        Ok(Arc::new(Self { resources }))
    }
    pub fn resource(&self, url: &str) -> Option<&EditorResource> {
        let path = url.strip_prefix(EDITOR_ORIGIN)?.strip_prefix('/')?;
        if !resource_path(path) {
            return None;
        }
        self.resources.get(path)
    }
}
pub struct EditorAssetTransport {
    pub origin: String,
    pub secret: String,
}
impl EditorAssetTransport {
    pub fn validate(origin: &str, header: &str, secret: &str) -> Result<Self, String> {
        let port = origin
            .strip_prefix("http://127.0.0.1:")
            .and_then(|p| p.parse::<u16>().ok())
            .filter(|p| *p > 0);
        if header != "x-musebench-editor-view"
            || port.is_none()
            || origin != format!("http://127.0.0.1:{}", port.unwrap_or(0))
            || secret.len() != 43
            || !secret
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        {
            return Err("invalid native editor asset transport".into());
        }
        Ok(Self {
            origin: origin.into(),
            secret: secret.into(),
        })
    }
    pub fn allows(&self, url: &str, method: &str) -> bool {
        if url.len() > 2048 || !matches!(method, "GET" | "HEAD" | "OPTIONS") {
            return false;
        }
        let Some(path) = url
            .strip_prefix(&self.origin)
            .and_then(|s| s.strip_prefix("/asset/"))
        else {
            return false;
        };
        let path = path.split_once('?').map_or(path, |p| p.0);
        let parts: Vec<_> = path.split('/').collect();
        parts.len() == 2
            && parts.iter().all(|s| {
                !s.is_empty()
                    && s.len() <= 128
                    && s.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
            })
            && !url.contains('#')
    }
    fn csp(&self) -> String {
        CSP.replace("img-src 'self'", &format!("img-src {} 'self'", self.origin))
            .replace("media-src ", &format!("media-src {} ", self.origin))
    }
}

#[cfg(any(target_os = "windows", test))]
#[derive(Default)]
struct ContinuationCallbackLease {
    sequence: u64,
    active: Option<ContinuationCallbackReservation>,
    unknown: bool,
}
#[cfg(any(target_os = "windows", test))]
struct ContinuationCallbackReservation {
    sequence: u64,
    view_id: String,
    epoch: u64,
    deadline_ms: u64,
    admitted: bool,
}
#[cfg(any(target_os = "windows", test))]
impl ContinuationCallbackLease {
    const TIMEOUT_MS: u64 = 15_000;
    fn pending(&self) -> bool {
        self.active.is_some()
    }
    fn can_close(&self) -> bool {
        !self.unknown && !self.pending()
    }
    fn reserve(&mut self, view_id: &str, epoch: u64, now_ms: u64) -> Result<u64, &'static str> {
        if self.unknown || self.active.is_some() {
            return Err("fixed callback pending or unknown; never replay");
        }
        if view_id.is_empty() || view_id.len() > 128 || epoch == 0 {
            return Err("invalid fixed callback scope");
        }
        self.sequence = self
            .sequence
            .checked_add(1)
            .ok_or("fixed callback identity exhausted")?;
        self.active = Some(ContinuationCallbackReservation {
            sequence: self.sequence,
            view_id: view_id.into(),
            epoch,
            deadline_ms: now_ms
                .checked_add(Self::TIMEOUT_MS)
                .ok_or("fixed callback deadline overflow")?,
            admitted: false,
        });
        Ok(self.sequence)
    }
    fn admitted(&mut self, sequence: u64) -> Result<(), &'static str> {
        let value = self
            .active
            .as_mut()
            .ok_or("fixed callback reservation absent")?;
        if value.sequence != sequence || value.admitted || self.unknown {
            return Err("fixed callback admission is stale");
        }
        value.admitted = true;
        Ok(())
    }
    fn admission_failed(&mut self, sequence: u64) -> Result<(), &'static str> {
        let value = self
            .active
            .as_ref()
            .ok_or("fixed callback reservation absent")?;
        if value.sequence != sequence || value.admitted || self.unknown {
            return Err("cannot release admitted or unknown callback");
        }
        self.active = None;
        Ok(())
    }
    fn expire(&mut self, now_ms: u64) -> bool {
        if self.unknown {
            return true;
        }
        if self
            .active
            .as_ref()
            .is_some_and(|value| value.admitted && now_ms >= value.deadline_ms)
        {
            self.unknown = true;
            return true;
        }
        false
    }
    fn accept(
        &mut self,
        sequence: u64,
        view_id: &str,
        epoch: u64,
        now_ms: u64,
    ) -> Result<(), &'static str> {
        if self.expire(now_ms) {
            return Err("fixed callback outcome unknown; late completion cannot clear it");
        }
        if self.active.as_ref().is_none_or(|value| {
            !value.admitted
                || value.sequence != sequence
                || value.view_id != view_id
                || value.epoch != epoch
        }) {
            self.unknown = true;
            return Err("fixed callback ownership is stale or foreign");
        }
        self.active = None;
        Ok(())
    }
    fn mark_unknown(&mut self) {
        self.unknown = true;
    }
}
#[cfg(test)]
mod continuation_callback_lease_tests {
    use super::ContinuationCallbackLease;
    #[test]
    fn immediate_admission_failure_releases_only_unadmitted_reservation() {
        let mut lease = ContinuationCallbackLease::default();
        let first = lease.reserve("view", 1, 10).unwrap();
        lease.admission_failed(first).unwrap();
        assert!(lease.can_close());
        assert!(!lease.pending());
        let next = lease.reserve("view", 1, 11).unwrap();
        assert_ne!(first, next);
        lease.admitted(next).unwrap();
        assert!(lease.admission_failed(next).is_err());
        assert!(!lease.can_close());
    }
    #[test]
    fn withheld_callback_expires_to_unknown_and_late_callback_never_allows_clean_close() {
        let mut lease = ContinuationCallbackLease::default();
        let id = lease.reserve("view", 7, 0).unwrap();
        lease.admitted(id).unwrap();
        assert!(!lease.expire(14_999));
        assert!(lease.expire(15_000));
        assert!(lease.pending(), "an admitted callback is still outstanding");
        assert!(!lease.can_close());
        assert!(lease.accept(id, "view", 7, 15_001).is_err());
        assert!(lease.pending());
        assert!(lease.reserve("view", 7, 15_002).is_err());
        assert!(!lease.can_close());
    }
    #[test]
    fn exact_completion_consumes_once_and_foreign_view_epoch_or_sequence_is_unknown() {
        let mut good = ContinuationCallbackLease::default();
        let id = good.reserve("view", 7, 0).unwrap();
        good.admitted(id).unwrap();
        good.accept(id, "view", 7, 1).unwrap();
        assert!(good.can_close());
        for (view, epoch, offset) in [("foreign", 7, 0), ("view", 8, 0), ("view", 7, 1)] {
            let mut lease = ContinuationCallbackLease::default();
            let id = lease.reserve("view", 7, 0).unwrap();
            lease.admitted(id).unwrap();
            assert!(lease.accept(id + offset, view, epoch, 1).is_err());
            assert!(!lease.can_close());
            assert!(lease.pending());
            assert!(lease.reserve("view", 7, 2).is_err());
        }
    }
    #[test]
    fn a_late_callback_after_unadmitted_failure_does_not_complete_a_new_reservation() {
        let mut lease = ContinuationCallbackLease::default();
        let old = lease.reserve("view", 1, 0).unwrap();
        lease.admission_failed(old).unwrap();
        let current = lease.reserve("view", 1, 1).unwrap();
        lease.admitted(current).unwrap();
        assert!(lease.accept(old, "view", 1, 2).is_err());
        assert!(!lease.can_close());
        assert!(lease.pending());
    }
}

/// Monotonic identities for the literal private fixture adapter. A settled
/// result stays available to polling; the same identity never becomes a new action.
#[derive(Default)]
struct GoldenCallbackIdentity {
    current: Option<(u64, String)>,
    completed: Option<Value>,
}
impl GoldenCallbackIdentity {
    fn bind(&mut self, id: u64, operation: &str, pending: bool) -> Result<bool, &'static str> {
        if id == 0
            || !matches!(
                operation,
                "edit" | "undo" | "redo" | "save" | "sub-debounce-edit" | "observe"
            )
        {
            return Err("Golden callback operation or identity is not finite.");
        }
        if self.current.is_none() && pending {
            return Err("A different callback already owns this editor.");
        }
        if let Some((current, old_operation)) = &self.current {
            if *current == id && old_operation == operation {
                return Ok(false);
            }
            if id <= *current || pending || self.completed.is_none() {
                return Err("Golden callback identity is stale or its predecessor is unsettled.");
            }
        }
        self.current = Some((id, operation.into()));
        self.completed = None;
        Ok(true)
    }
}
#[cfg(test)]
mod golden_callback_identity_tests {
    use super::*;
    #[test]
    fn same_action_polls_but_never_reserves_a_second_mutation_identity() {
        let mut identity = GoldenCallbackIdentity::default();
        assert!(identity.bind(1, "edit", false).unwrap());
        assert!(!identity.bind(1, "edit", true).unwrap());
        assert!(identity.bind(1, "save", false).is_err());
        assert!(identity.bind(2, "save", false).is_err());
        identity.completed = Some(json!({"status":"callback-observed"}));
        assert!(!identity.bind(1, "edit", false).unwrap());
        assert!(identity.bind(2, "save", true).is_err());
        assert!(identity.bind(2, "save", false).unwrap());
        assert!(identity.bind(1, "edit", false).is_err());
        assert!(identity.bind(3, "arbitrary-script", false).is_err());
    }
}

#[cfg(target_os = "windows")]
mod native {
    use super::*;
    mod storage {
        include!("browser_storage.rs");
    }
    use super::initialization::{
        CleanupState, InitializationCleanup, InitializationPoll, InitializationTask,
    };
    use crate::editor_service::{
        CallbackSource, EditorEvent as ServiceEvent, EditorOperation, EditorServiceError,
        EditorServiceHandle,
    };
    use crate::editor_view::{EditorEvent, NativeEditorBridge};
    use gpui_kit::{App, AppContext, Entity, Window};
    use musebench_core::editor::{
        EditorCapability, EditorSource, EDITOR_DOCUMENT_URL, EDITOR_METHODS,
    };
    use musebench_platform::{profile::PilotProfile,process::OrdinaryEditorResources};
    use raw_window_handle::{HandleError, HasWindowHandle, RawWindowHandle, WindowHandle};
    use sha2::{Digest, Sha256};
    use std::time::Instant;
    use std::{
        cell::{Cell, RefCell},
        collections::VecDeque,
        path::PathBuf,
        rc::Rc,
        sync::atomic::{AtomicU64, Ordering},
    };
    use webview2_com::{
        take_pwstr, DownloadStartingEventHandler, Microsoft::Web::WebView2::Win32::*,
        NavigationStartingEventHandler, PermissionRequestedEventHandler,
        WebResourceRequestedEventHandler,
    };
    use windows::{
        core::{w, Interface, BOOL, HSTRING, PWSTR},
        Win32::{Foundation::HWND, System::Com::IStream, UI::Shell::SHCreateMemStream},
    };
    use wry::{WebViewBuilderExtWindows, WebViewExtWindows, WebViewInitializationLease};
    type Error = Box<dyn std::error::Error>;

    enum EditorOwner { Fixture(Arc<PilotProfile>), Ordinary(Arc<OrdinaryEditorResources>, bool, &'static str) }
    impl EditorOwner {
        fn revalidate(&self)->Result<(),String>{match self {Self::Fixture(profile)=>profile.revalidate_owned_paths().map_err(|e|e.to_string()),Self::Ordinary(resources,_,_)=>resources.revalidate().map_err(|e|e.to_string())}}
        fn read_only(&self)->bool {matches!(self,Self::Ordinary(_, false, _))}
        fn ordinary(&self)->bool {matches!(self,Self::Ordinary(..))}
        fn ordinary_kind(&self)->Option<&'static str> { match self {Self::Ordinary(_,_,kind)=>Some(*kind),_=>None} }
    }
    pub struct TrustedEditorSpec {
        profile: EditorOwner,
        bundle: Arc<EditorBundle>,
        storage: storage::PreparedStorage,
        runtime_path: PathBuf,
        generation: String,
        view_id: String,
        item_id: String,
    }
    impl TrustedEditorSpec {
        pub fn prepare(
            profile: Arc<PilotProfile>,
            generation: String,
            view_id: String,
            item_id: String,
            bundle_dir: &Path,
        ) -> Result<Self, String> {
            let cap = EditorCapability {
                generation: generation.clone(),
                view_id: view_id.clone(),
                navigation_epoch: 1,
                item_id: item_id.clone(),
                methods: vec![],
                commands: vec![],
                token: "a".repeat(43),
            };
            cap.validate().map_err(str::to_owned)?;
            profile
                .revalidate_owned_paths()
                .map_err(|e| e.to_string())?;
            let partition = format!("trusted-editor-{:x}", Sha256::digest(view_id.as_bytes()));
            let partition = &partition[..47];
            let storage = storage::PreparedStorage::prepare(&profile.data_dir, partition)
                .map_err(|e| e.to_string())?;
            let runtime_path = PathBuf::from(
                storage
                    .partition
                    .to_str()
                    .ok_or("editor partition is not Unicode")?
                    .strip_prefix(r"\\?\")
                    .unwrap_or(
                        storage
                            .partition
                            .to_str()
                            .ok_or("editor partition is not Unicode")?,
                    ),
            );
            if runtime_path.canonicalize().map_err(|e| e.to_string())? != storage.partition {
                return Err("editor runtime partition identity changed".into());
            }
            let bundle = EditorBundle::load(bundle_dir)?;
            Ok(Self {
                profile: EditorOwner::Fixture(profile),
                bundle,
                storage,
                runtime_path,
                generation,
                view_id,
                item_id,
            })
        }
        /// The resource proof comes only from the original live ordinary worker.
        /// Its package and profile guards outlive initialization and native close.
        pub fn prepare_ordinary(resources:OrdinaryEditorResources,view_id:String,item_id:String,editable:bool,kind:&'static str)->Result<Self,String>{
            if !matches!(kind,"document"|"slides"|"design"|"image"|"motion"|"video") || (!editable && kind!="document") {return Err("ordinary editor kind unavailable".into());}
            let generation=resources.generation().to_owned();
            let cap=EditorCapability{generation:generation.clone(),view_id:view_id.clone(),navigation_epoch:1,item_id:item_id.clone(),methods:vec![],commands:vec![],token:"a".repeat(43)};
            cap.validate().map_err(str::to_owned)?;
            resources.revalidate().map_err(|e|e.to_string())?;
            let data=resources.source_data_directory().map_err(|e|e.to_string())?;
            let partition=format!("trusted-editor-{:x}",Sha256::digest(view_id.as_bytes()));
            let storage=storage::PreparedStorage::prepare(&data,&partition[..47]).map_err(|e|e.to_string())?;
            let runtime_path=storage.partition.clone();
            if runtime_path.canonicalize().map_err(|e|e.to_string())?!=storage.partition{return Err("editor runtime partition identity changed".into());}
            let bundle=EditorBundle::load(&resources.bundle_directory().map_err(|e|e.to_string())?)?;
            resources.revalidate().map_err(|e|e.to_string())?;
            Ok(Self{profile:EditorOwner::Ordinary(Arc::new(resources),editable,kind),bundle,storage,runtime_path,generation,view_id,item_id})
        }
    }
    // This handle wrapper is private to an attached WorkDestination. The real
    // parent lifetime is its existing shell owner gate: close/detach cannot remove
    // that entity or the GPUI HWND while initialization cleanup is unsettled.
    // A copied HWND or WindowHandle alone does not provide this guarantee.
    struct EditorParentHandle {
        raw: RawWindowHandle,
        _foreground: Rc<()>,
    }
    impl HasWindowHandle for EditorParentHandle {
        fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
            // SAFETY: created only from the live parent on its foreground thread;
            // WorkDestination blocks shell removal until the actual lease settles.
            Ok(unsafe { WindowHandle::borrow_raw(self.raw) })
        }
    }
    impl InitializationCleanup for WebViewInitializationLease {
        fn cancel(&self) {
            WebViewInitializationLease::cancel(self);
        }
        fn cleanup_state(&self) -> CleanupState {
            let state = self.snapshot();
            if state.locally_settled {
                CleanupState::Settled
            } else if state.abandoned_callbacks > 0
                || state.controller_close_hresult.is_some_and(|code| code < 0)
                || state.child_destroy_hresult.is_some_and(|code| code < 0)
            {
                CleanupState::Unknown
            } else {
                CleanupState::Pending
            }
        }
    }
    struct PreparedEditorNative {
        // Struct-field drop order admits browser cleanup before the raw view is
        // dropped on scheduler timeout/cancel or an unconsumed ready result.
        cancellation: AdoptionCancellation,
        raw: wry::WebView,
        context: wry::WebContext,
        spec: Rc<TrustedEditorSpec>,
        service: EditorServiceHandle,
        evidence: Arc<NativeEvidence>,
    }
    struct AdoptionCancellation {
        lease: WebViewInitializationLease,
        browser: super::browser_termination_windows::EditorBrowserTermination,
        armed: bool,
    }
    impl Drop for AdoptionCancellation {
        fn drop(&mut self) {
            if self.armed {
                self.browser.begin_close();
                self.lease.cancel();
            }
        }
    }
    pub(crate) enum EditorInitializationPoll {
        Pending,
        Ready(Box<OwnedEditorRuntime>),
        Failed,
        TimedOut,
        Cancelled,
        Finished,
    }
    pub(crate) struct EditorInitialization {
        task: InitializationTask<PreparedEditorNative, Error, WebViewInitializationLease>,
        lease: WebViewInitializationLease,
        browser: super::browser_termination_windows::EditorBrowserTermination,
        started: Instant,
        parent: RawWindowHandle,
        failure: Option<Error>,
    }
    impl EditorInitialization {
        /// Begin once from the retained destination's foreground poll. Native
        /// callbacks and all future polls remain on that same GPUI STA.
        pub fn begin(
            spec: TrustedEditorSpec,
            service: EditorServiceHandle,
            window: &Window,
        ) -> Result<Self, Error> {
            if spec.generation != service.generation() {
                return Err("editor generation differs from shared host".into());
            }
            spec.profile.revalidate().map_err(|e| -> Error {e.into()})?;
            let parent = HasWindowHandle::window_handle(window)?.as_raw();
            if !matches!(parent, RawWindowHandle::Win32(_)) {
                return Err("editor parent must be a Windows window".into());
            }
            let spec = Rc::new(spec);
            // Callback-owned clones retain the original profile/storage guards,
            // including after future cancellation. No alternate path is selected.
            let lease = WebViewInitializationLease::new(spec.clone());
            let native_lease = lease.clone();
            let browser =
                super::browser_termination_windows::EditorBrowserTermination::new(spec.clone());
            let native_browser = browser.clone();
            let parent_handle = EditorParentHandle {
                raw: parent,
                _foreground: Rc::new(()),
            };
            let future = async move {
                native_browser.native_started();
                let mut context = wry::WebContext::new(Some(spec.runtime_path.clone()));
                let evidence = Arc::new(NativeEvidence::default());
                let popup_evidence = evidence.clone();
                let builder = wry::WebViewBuilder::new_with_web_context(&mut context)
                    .with_initialization_lease(native_lease.clone())
                    .with_visible(false)
                    .with_focused(false)
                    .with_devtools(false)
                    .with_clipboard(false)
                    .with_navigation_handler(|url| url == EDITOR_DOCUMENT_URL)
                    .with_new_window_req_handler(move |_, _| {
                        increment(&popup_evidence.popup_denied);
                        wry::NewWindowResponse::Deny
                    })
                    .with_download_started_handler(|_, _| false);
                let raw = builder.build_as_child_async(&parent_handle).await?;
                if let Err(error) = native_browser.arm(&raw) {
                    native_browser.begin_close();
                    native_lease.cancel();
                    drop(raw);
                    return Err(error);
                }
                Ok(PreparedEditorNative {
                    cancellation: AdoptionCancellation {
                        lease: native_lease.clone(),
                        browser: native_browser.clone(),
                        armed: true,
                    },
                    raw,
                    context,
                    spec,
                    service,
                    evidence,
                })
            };
            Ok(Self {
                task: InitializationTask::new(future, lease.clone()),
                lease,
                browser,
                started: Instant::now(),
                parent,
                failure: None,
            })
        }
        pub fn cancel(&mut self) {
            self.browser.begin_close();
            self.task.cancel();
        }
        pub fn cleanup_state(&self) -> CleanupState {
            self.browser.poll(self.task.close_state())
        }
        fn failure_hresult(&self) -> Option<i32> {
            let error = self.failure.as_ref()?;
            if let Some(error) = error.downcast_ref::<windows::core::Error>() {
                return Some(error.code().0);
            }
            match error.downcast_ref::<wry::Error>() {
                Some(wry::Error::WebView2Error(webview2_com::Error::WindowsError(error))) => {
                    Some(error.code().0)
                }
                _ => None,
            }
        }
        pub fn snapshot(&self) -> Value {
            let state = self.lease.snapshot();
            json!({"state":format!("{:?}",self.task.state()),"nativePhase":format!("{:?}",state.phase),"cancelled":state.cancelled,"pendingCallbacks":state.pending_callbacks,"abandonedCallbacks":state.abandoned_callbacks,"controllerOwners":state.controller_owners,"futureDropped":state.future_dropped,"readyTransferred":state.ready_transferred,"lastHresult":state.last_hresult,"returnedHresult":self.failure_hresult(),"returnedError":self.failure.is_some(),"controllerCloseHresult":state.controller_close_hresult,"childDestroyHresult":state.child_destroy_hresult,"locallySettled":state.locally_settled,"browserTermination":self.browser.snapshot()})
        }
        pub fn poll(
            &mut self,
            closing: bool,
            window: &mut Window,
            cx: &mut App,
        ) -> EditorInitializationPoll {
            let started = self.started;
            if closing {
                self.browser.begin_close();
            }
            match self.task.poll(
                || u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
                closing,
            ) {
                InitializationPoll::Pending => EditorInitializationPoll::Pending,
                InitializationPoll::Finished => EditorInitializationPoll::Finished,
                InitializationPoll::Cancelled => {
                    self.browser.begin_close();
                    EditorInitializationPoll::Cancelled
                }
                InitializationPoll::TimedOut => {
                    self.browser.begin_close();
                    EditorInitializationPoll::TimedOut
                }
                InitializationPoll::Failed(error) => {
                    self.browser.begin_close();
                    self.failure = Some(error);
                    EditorInitializationPoll::Failed
                }
                InitializationPoll::Ready(prepared) => {
                    if HasWindowHandle::window_handle(window)
                        .map(|h| h.as_raw())
                        .ok()
                        != Some(self.parent)
                    {
                        self.task.reject_ready();
                        self.browser.begin_close();
                        drop(prepared);
                        return EditorInitializationPoll::Failed;
                    }
                    match OwnedEditorRuntime::adopt(
                        prepared,
                        self.lease.clone(),
                        self.browser.clone(),
                        window,
                        cx,
                    ) {
                        Ok(runtime) => EditorInitializationPoll::Ready(Box::new(runtime)),
                        Err(error) => {
                            self.task.reject_ready();
                            self.failure = Some(error);
                            EditorInitializationPoll::Failed
                        }
                    }
                }
            }
        }
    }
    struct ResourcePolicy {
        transport: Option<EditorAssetTransport>,
        ordinary_assets: BTreeMap<String, EditorResource>,
        ordinary_media: Option<crate::editor_service::EditorMedia>,
        csp: String,
    }
    impl ResourcePolicy {
        fn clear_ordinary(&mut self){self.ordinary_assets.clear();if let Some(media)=self.ordinary_media.take(){media.revoked.store(true,Ordering::Release);}}
    }
    #[derive(Default)]
    struct NativeEvidence {
        resource_denied: AtomicU64,
        frame_denied: AtomicU64,
        popup_denied: AtomicU64,
        download_denied: AtomicU64,
        permission_denied: AtomicU64,
        bridge_denied: AtomicU64,
        bundled_responses: AtomicU64,
        requests: AtomicU64,
        replies: AtomicU64,
    }
    fn increment(value: &AtomicU64) {
        let _ = value.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
            Some(n.saturating_add(1))
        });
    }
    struct NativeGuards {
        native: ICoreWebView2,
        resource: i64,
        frame: i64,
        permission: i64,
        download: i64,
    }
    impl NativeGuards {
        fn install(
            native: &ICoreWebView2,
            environment: ICoreWebView2Environment,
            bundle: Arc<EditorBundle>,
            policy: Rc<RefCell<Option<ResourcePolicy>>>,
            evidence: Arc<NativeEvidence>,
        ) -> windows::core::Result<Self> {
            unsafe {
                native
                    .cast::<ICoreWebView2_22>()?
                    .AddWebResourceRequestedFilterWithRequestSourceKinds(
                        w!("*"),
                        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
                        COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_ALL,
                    )?;
                let mut resource = 0;
                let resource_evidence = evidence.clone();
                native.add_WebResourceRequested(&WebResourceRequestedEventHandler::create(Box::new(move|_,args|{
                    let Some(args)=args else{return Ok(())};let request=args.Request()?;
                    let mut uri=PWSTR::null();request.Uri(&mut uri)?;let url=take_pwstr(uri);
                    let mut method=PWSTR::null();request.Method(&mut method)?;let method=take_pwstr(method);
                    let policy=policy.borrow();
                    if let Some(policy)=policy.as_ref(){
                        if method=="GET" {if let Some(resource)=bundle.resource(&url){
                            let stream=SHCreateMemStream(Some(&resource.bytes)).ok_or_else(windows::core::Error::from_win32)?;
                            let headers=format!("Content-Type: {}\r\nContent-Security-Policy: {}\r\nX-Content-Type-Options: nosniff\r\nCache-Control: no-store\r\n",resource.mime,policy.csp);
                            let response=environment.CreateWebResourceResponse(&stream,200,w!("OK"),&HSTRING::from(headers))?;args.SetResponse(&response)?;increment(&resource_evidence.bundled_responses);return Ok(())
                        }}
                        if method=="GET" || method=="HEAD" {if let Some(resource)=policy.ordinary_assets.get(&url){
                            let headers=request.Headers()?;let mut present=BOOL::default();headers.Contains(w!("Range"),&mut present)?;
                            let range=if present.as_bool(){let mut value=PWSTR::null();headers.GetHeader(w!("Range"),&mut value)?;Some(take_pwstr(value))}else{None};
                            let length=resource.bytes.len();let selected=super::ordinary_range(range.as_deref(),length);
                            let (status,reason,start,end,content_range)=match selected {
                                super::OrdinaryRange::Full=>(200,w!("OK"),0,length,None),
                                super::OrdinaryRange::Partial(first,last)=>(206,w!("Partial Content"),first,last+1,Some(format!("Content-Range: bytes {first}-{last}/{length}\r\n"))),
                                super::OrdinaryRange::Unsatisfiable=>(416,w!("Range Not Satisfiable"),0,0,Some(format!("Content-Range: bytes */{length}\r\n"))),
                            };
                            let headers=format!("Content-Type: {}\r\nContent-Length: {}\r\nAccept-Ranges: bytes\r\n{}X-Content-Type-Options: nosniff\r\nCache-Control: no-store\r\n",resource.mime,end-start,content_range.unwrap_or_default());
                            if method=="HEAD" || status==416 {
                                let response=environment.CreateWebResourceResponse(None::<&IStream>,status,reason,&HSTRING::from(headers))?;args.SetResponse(&response)?;
                            } else {
                                let stream=SHCreateMemStream(Some(&resource.bytes[start..end])).ok_or_else(windows::core::Error::from_win32)?;
                                let response=environment.CreateWebResourceResponse(&stream,status,reason,&HSTRING::from(headers))?;args.SetResponse(&response)?;
                            }
                            return Ok(())
                        }}
                        if method=="GET" || method=="HEAD" {if let Some(media)=policy.ordinary_media.as_ref().filter(|media|url==format!("{EDITOR_ORIGIN}/ordinary-assets/{}",media.hash) && !media.revoked.load(Ordering::Acquire)) {
                            let headers=request.Headers()?;let mut present=BOOL::default();headers.Contains(w!("Range"),&mut present)?;
                            let range=if present.as_bool(){let mut value=PWSTR::null();headers.GetHeader(w!("Range"),&mut value)?;Some(take_pwstr(value))}else{None};
                            let length=media.bytes as usize;let (status,reason,start,end,content_range)=match super::ordinary_range(range.as_deref(),length){
                                super::OrdinaryRange::Full=>(200,w!("OK"),0,length,None),
                                super::OrdinaryRange::Partial(first,last)=>(206,w!("Partial Content"),first,last+1,Some(format!("Content-Range: bytes {first}-{last}/{length}\r\n"))),
                                super::OrdinaryRange::Unsatisfiable=>(416,w!("Range Not Satisfiable"),0,0,Some(format!("Content-Range: bytes */{length}\r\n"))),
                            };
                            let headers=format!("Content-Type: {}\r\nContent-Length: {}\r\nAccept-Ranges: bytes\r\n{}X-Content-Type-Options: nosniff\r\nCache-Control: no-store\r\n",media.mime,end-start,content_range.unwrap_or_default());
                            if method=="HEAD"||status==416 {let response=environment.CreateWebResourceResponse(None::<&IStream>,status,reason,&HSTRING::from(headers))?;args.SetResponse(&response)?;}
                            else {let stream=super::editor_media_stream::make(media.file.clone(),start as u64,(end-start) as u64,media.revoked.clone(),media.used.clone());let response=environment.CreateWebResourceResponse(&stream,status,reason,&HSTRING::from(headers))?;args.SetResponse(&response)?;}
                            return Ok(())
                        }}
                        if policy.transport.as_ref().is_some_and(|transport|transport.allows(&url,&method)){return Ok(())}
                    }
                    increment(&resource_evidence.resource_denied);let response=environment.CreateWebResourceResponse(None::<&IStream>,403,w!("Editor resource denied"),w!("Content-Type: text/plain\r\nCache-Control: no-store\r\n"))?;args.SetResponse(&response)?;Ok(())
                })),&mut resource)?;
                let mut frame = 0;
                let frame_evidence = evidence.clone();
                native.add_FrameNavigationStarting(
                    &NavigationStartingEventHandler::create(Box::new(move |_, args| {
                        if let Some(args) = args {
                            increment(&frame_evidence.frame_denied);
                            args.SetCancel(true)?
                        }
                        Ok(())
                    })),
                    &mut frame,
                )?;
                let mut permission = 0;
                let permission_evidence = evidence.clone();
                native.add_PermissionRequested(
                    &PermissionRequestedEventHandler::create(Box::new(move |_, args| {
                        if let Some(args) = args {
                            increment(&permission_evidence.permission_denied);
                            args.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY)?;
                            args.cast::<ICoreWebView2PermissionRequestedEventArgs3>()?
                                .SetSavesInProfile(false)?
                        }
                        Ok(())
                    })),
                    &mut permission,
                )?;
                let mut download = 0;
                let download_evidence = evidence;
                native.cast::<ICoreWebView2_4>()?.add_DownloadStarting(
                    &DownloadStartingEventHandler::create(Box::new(move |_, args| {
                        if let Some(args) = args {
                            increment(&download_evidence.download_denied);
                            args.SetCancel(true)?;
                            args.SetHandled(true)?
                        }
                        Ok(())
                    })),
                    &mut download,
                )?;
                Ok(Self {
                    native: native.clone(),
                    resource,
                    frame,
                    permission,
                    download,
                })
            }
        }
    }
    impl Drop for NativeGuards {
        fn drop(&mut self) {
            unsafe {
                let _ = self.native.remove_WebResourceRequested(self.resource);
                let _ = self.native.remove_FrameNavigationStarting(self.frame);
                let _ = self.native.remove_PermissionRequested(self.permission);
                if let Ok(view) = self.native.cast::<ICoreWebView2_4>() {
                    let _ = view.remove_DownloadStarting(self.download);
                }
                let _ = self.native.cast::<ICoreWebView2_22>().and_then(|v| {
                    v.RemoveWebResourceRequestedFilterWithRequestSourceKinds(
                        w!("*"),
                        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
                        COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_ALL,
                    )
                });
            }
        }
    }

    enum Pending {
        Register,
        Request {
            source: EditorSource,
            request_id: String,
            method: String,
        },
        Assets {
            source: EditorSource,
            revision: u64,
        },
        FlushBegin,
        FlushAwait,
        CloseState,
        Revoke,
    }
    enum RuntimeEvent {
        Ready { navigation_epoch: u64 },
        Revoked { navigation_epoch: u64 },
        Request(Box<AdmittedEditorRequest>),
        Denied,
    }
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub enum EditorCloseState {
        Open,
        Pending,
        Confirmed,
        Blocked(String),
    }
    /// No WebViewHandle or controller escapes. The parent may render the entity,
    /// but deterministic controller Close still runs here on the UI thread.
    #[derive(Default)]
    struct ContinuationProbe {
        lease: ContinuationCallbackLease,
        action: Option<crate::continuation_workloads::surfaces::Action>,
        value: Option<Result<Value, String>>,
        value_sequence: Option<u64>,
    }
    impl ContinuationProbe {
        // Called only while closing an already failed measurement. This consumes
        // the exact settled callback without producing evidence or restarting work.
        fn drain_failed_focus(&mut self, focus: &mut Option<MeasurementFocusCallback>) {
            let Some(active) = focus.as_ref() else {
                return;
            };
            if self.lease.unknown || self.lease.pending() {
                return;
            }
            if self.value_sequence != Some(active.callback_sequence)
                || !matches!(self.value.as_ref(), Some(Ok(_)))
            {
                self.lease.mark_unknown();
                return;
            }
            self.value_sequence = None;
            self.value = None;
            *focus = None;
        }
    }
    struct ContinuationProbeReceipt {
        sequence: u64,
        view_id: String,
        epoch: u64,
        value: Result<Value, String>,
    }
    // Tests-first owner seam. It cannot mint source evidence or start a real
    // observer until the reviewed mutation implementation replaces this facade.
    #[allow(dead_code)]
    struct EditorMutationObserverGate {
        action: String,
        source: EditorSource,
        callback_sequence: u64,
    }
    #[allow(dead_code)]
    impl EditorMutationObserverGate {
        fn start(
            action: &str,
            source: EditorSource,
            command: &crate::continuation_measurement_editor_proof::EditorCommandProof,
        ) -> Result<Self, String> {
            if action.is_empty()
                || command.action_id != action
                || command.callback_sequence == 0
                || !source.top_frame
                || source.navigation_epoch == 0
                || source.url != EDITOR_DOCUMENT_URL
            {
                return Err("editor mutation command/source mismatch".into());
            }
            Ok(Self {
                action: action.into(),
                source,
                callback_sequence: command.callback_sequence,
            })
        }
        fn finish(self, action: &str, current: &EditorSource) -> Result<(), String> {
            if self.action != action
                || self.callback_sequence == 0
                || self.source.generation != current.generation
                || self.source.view_id != current.view_id
                || self.source.navigation_epoch != current.navigation_epoch
                || self.source.url != current.url
                || !current.top_frame
            {
                return Err("editor mutation observer stale".into());
            }
            Ok(())
        }
    }
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(crate) enum MeasurementFailureCloseStatus {
        Pending,
        Unknown,
        Ready,
    }
    pub(crate) enum MeasurementMutationTrigger {
        Baseline,
        Input(crate::continuation_measurement_editor_proof::EditorInputPermit),
        Command(crate::continuation_measurement_editor_proof::EditorCommandProof),
    }
    pub(crate) enum MeasurementMutationResult {
        Baseline(crate::continuation_measurement_editor_proof::EditorMutationProof),
        Complete(crate::continuation_measurement_editor_proof::EditorCompletionProof),
    }
    struct MeasurementMutationObserver {
        observer: crate::native_work_golden_observer::NativeGoldenObserver,
        source: EditorSource,
        phase: crate::continuation_measurement_ledger::ReceiptBinding,
        action: crate::continuation_measurement_contract::MeasurementAction,
        trigger: MeasurementMutationTrigger,
        gate: Option<EditorMutationObserverGate>,
        snapshot: Option<crate::native_work_golden_observer::GoldenSnapshot>,
    }
    // Tests-first seam for fresh, action-bound child state. The current caller
    // has only a cached callback; the actual fresh-query implementation follows RED.
    fn measurement_child_focus_check(
        action: &str,
        view: &str,
        epoch: u64,
        input_serial: u64,
        stage: &str,
        fresh: Option<&Value>,
    ) -> Result<(), String> {
        let value = fresh.ok_or("fresh child callback absent")?;
        if !matches!(stage, "L1" | "L2" | "handoff")
            || value["actionId"] != action
            || value["viewId"] != view
            || value["epoch"] != epoch
            || value["inputSerial"] != input_serial
            || value["currentElement"] != true
            || value["focused"] != true
            || value["visible"] != true
            || value["editable"] != true
        {
            return Err("editor child focus or identity changed".into());
        }
        Ok(())
    }
    #[derive(Clone, Copy)]
    enum MeasurementSlotConsumer {
        Measurement,
        Legacy,
        Golden,
    }
    // Preserve the focus callback slot until its exact paint-bound query settles.
    // Tests-first: pending trusted callbacks must be bound to dispatch paint.
    fn measurement_trusted_command_paint_check(started: u64, current: u64, trusted: bool) -> Result<bool, String> {
        if started == current { return Ok(true); }
        if trusted { return Err("trusted command callback paint changed".into()); }
        Ok(false)
    }
    fn measurement_focus_paint_matches(started: u64, current: u64) -> bool {
        started > 0 && started == current
    }
    fn measurement_slot_available(
        focus_owns_slot: bool,
        _consumer: MeasurementSlotConsumer,
    ) -> bool {
        !focus_owns_slot
    }
    fn measurement_failed_retirable(
        failed: bool,
        callback_settled: bool,
        source_settled: bool,
        unknown: bool,
    ) -> bool {
        failed && callback_settled && source_settled && !unknown
    }
    fn note_measurement_dispatch_failure(failed: &mut bool) {
        *failed = true;
    }
    struct MeasurementFocusCallback {
        action_id: String,
        view_id: String,
        epoch: u64,
        input_serial: u64,
        stage: &'static str,
        callback_sequence: u64,
        paint_serial: u64,
    }
    struct MeasurementOpenObserver {
        observer: crate::native_work_golden_observer::NativeGoldenObserver,
        source: EditorSource,
        phase: crate::continuation_measurement_ledger::ReceiptBinding,
        action_id: String,
        source_id: String,
    }
    pub struct OwnedEditorRuntime {
        entity: Option<Entity<gpui_webview::WebView>>,
        controller: Option<ICoreWebView2Controller>,
        bridge: Option<NativeEditorBridge>,
        guards: Option<NativeGuards>,
        _context: wry::WebContext,
        spec: Rc<TrustedEditorSpec>,
        service: EditorServiceHandle,
        initialization_lease: WebViewInitializationLease,
        browser: super::browser_termination_windows::EditorBrowserTermination,
        native_teardown_started: bool,
        pending: BTreeMap<u64, Pending>,
        events: Rc<RefCell<VecDeque<RuntimeEvent>>>,
        overflow: Rc<Cell<bool>>,
        queued: VecDeque<Box<AdmittedEditorRequest>>,
        resources: Rc<RefCell<Option<ResourcePolicy>>>,
        binding: Option<Value>,
        capability: Option<EditorCapability>,
        bound: bool,
        revoked: bool,
        revoke_queued: bool,
        revoke_confirmed: bool,
        last_revision: Option<u64>,
        close: EditorCloseState,
        close_deadline: Option<super::close_deadline::CloseDeadline>,
        close_proof: EditorCloseProof,
        golden_closed_lifecycle: Option<Value>,
        golden_observer_pump: Option<crate::native_work_golden_observer::GoldenObserverPump>,
        measurement_open: Option<MeasurementOpenObserver>,
        measurement_mutation: Option<MeasurementMutationObserver>,
        measurement_probe_action: Option<String>,
        measurement_probe_completed: bool,
        measurement_trusted_probe_paint: Option<(u64, bool, u64)>,
        measurement_input_value: Option<Value>,
        measurement_input_after_paint: Option<u64>,
        measurement_focus: Option<MeasurementFocusCallback>,
        measurement_failed: bool,
        measurement_open_serial: u64,
        measurement_paint_serial: u64,
        measurement_paint: Option<(EditorSource, u64)>,
        browser_pid: u32,
        parent_hwnd: isize,
        evidence: Arc<NativeEvidence>,
        continuation: ContinuationProbe,
        continuation_tx: std::sync::mpsc::SyncSender<ContinuationProbeReceipt>,
        continuation_rx: std::sync::mpsc::Receiver<ContinuationProbeReceipt>,
        continuation_failed: Arc<std::sync::atomic::AtomicBool>,
        continuation_clock: std::time::Instant,
        golden_callback: GoldenCallbackIdentity,
    }
    impl OwnedEditorRuntime {
        fn adopt(
            prepared: PreparedEditorNative,
            initialization_lease: WebViewInitializationLease,
            browser: super::browser_termination_windows::EditorBrowserTermination,
            window: &mut Window,
            cx: &mut App,
        ) -> Result<Self, Error> {
            let PreparedEditorNative {
                raw,
                context,
                spec,
                service,
                evidence,
                cancellation: adoption,
            } = prepared;
            // The prepared cancellation guard is bound last, so it also covers
            // the first validation return before either raw owner is destroyed.
            if spec.generation != service.generation() {
                return Err("editor generation differs from shared host".into());
            }
            let view = gpui_webview::WebView::new(raw, window, cx);
            // Move this same guard after the wrapper binding so subsequent
            // fallible setup cancels before either raw owner is destroyed.
            let mut adoption = adoption;
            view.set_visible(false)?;
            // Finite hidden viewport permits load before the first GPUI layout.
            view.set_bounds(wry::Rect {
                position: wry::dpi::LogicalPosition::new(0., 0.).into(),
                size: wry::dpi::LogicalSize::new(900., 600.).into(),
            })?;
            let native = view.raw().webview();
            let controller = view.raw().controller();
            let (continuation_tx, continuation_rx) = std::sync::mpsc::sync_channel(1);
            let events = Rc::new(RefCell::new(VecDeque::new()));
            let overflow = Rc::new(Cell::new(false));
            let queue = events.clone();
            let overflowed = overflow.clone();
            let callback_service = service.clone();
            let bridge = NativeEditorBridge::install(
                &native,
                spec.generation.clone(),
                spec.view_id.clone(),
                move |event| {
                    let mut queue = queue.borrow_mut();
                    if queue.len() >= 64 {
                        overflowed.set(true)
                    } else {
                        let event = match event {
                            EditorEvent::Ready { navigation_epoch } => {
                                RuntimeEvent::Ready { navigation_epoch }
                            }
                            EditorEvent::Revoked { navigation_epoch } => {
                                RuntimeEvent::Revoked { navigation_epoch }
                            }
                            EditorEvent::Denied => RuntimeEvent::Denied,
                            EditorEvent::Request { source, request } => {
                                match AdmittedEditorRequest::admit(
                                    &callback_service,
                                    source,
                                    request,
                                ) {
                                    Ok(admitted) => RuntimeEvent::Request(Box::new(admitted)),
                                    Err(_) => {
                                        overflowed.set(true);
                                        return;
                                    }
                                }
                            }
                        };
                        queue.push_back(event)
                    }
                },
            )?;
            let resources = Rc::new(RefCell::new(None));
            let guards = NativeGuards::install(
                &native,
                view.raw().environment(),
                spec.bundle.clone(),
                resources.clone(),
                evidence.clone(),
            )?;
            let mut browser_pid = 0;
            let mut hwnd = HWND::default();
            unsafe {
                native.BrowserProcessId(&mut browser_pid)?;
                controller.ParentWindow(&mut hwnd)?;
            }
            if browser_pid != browser.browser_pid() {
                return Err("editor browser identity changed before registration".into());
            }
            let ticket = service.submit(EditorOperation::Register {
                view_id: spec.view_id.clone(),
                navigation_epoch: 1,
                item_id: spec.item_id.clone(),
                methods: if spec.profile.read_only() {vec!["work.document.read".into(),"work.document.readChunk".into()]} else if spec.profile.ordinary() {super::ORDINARY_EDIT_METHODS.iter().map(|s| (*s).into()).collect()} else {EDITOR_METHODS.iter().map(|s| (*s).into()).collect()},
                commands: vec![],
            })?;
            let entity = cx.new(|_| view);
            adoption.armed = false;
            Ok(Self {
                entity: Some(entity),
                controller: Some(controller),
                bridge: Some(bridge),
                guards: Some(guards),
                _context: context,
                spec,
                service,
                initialization_lease,
                browser,
                native_teardown_started: false,
                pending: BTreeMap::from([(ticket.id, Pending::Register)]),
                events,
                overflow,
                queued: VecDeque::new(),
                resources,
                binding: None,
                capability: None,
                bound: false,
                revoked: false,
                revoke_queued: false,
                revoke_confirmed: false,
                last_revision: None,
                close: EditorCloseState::Open,
                close_deadline: None,
                close_proof: EditorCloseProof::default(),
                golden_closed_lifecycle: None,
                golden_observer_pump: None,
                measurement_open: None,
                measurement_mutation: None,
                measurement_probe_action: None,
                measurement_probe_completed: false,
                measurement_trusted_probe_paint: None,
                measurement_input_value: None,
                measurement_input_after_paint: None,
                measurement_focus: None,
                measurement_failed: false,
                measurement_open_serial: 0,
                measurement_paint_serial: 0,
                measurement_paint: None,
                browser_pid,
                parent_hwnd: hwnd.0 as isize,
                evidence,
                continuation: ContinuationProbe::default(),
                continuation_tx,
                continuation_rx,
                continuation_failed: Arc::new(std::sync::atomic::AtomicBool::new(false)),
                continuation_clock: std::time::Instant::now(),
                golden_callback: GoldenCallbackIdentity::default(),
            })
        }
        pub fn entity(&self) -> Option<Entity<gpui_webview::WebView>> {
            self.entity.clone()
        }
        fn source(&self) -> Option<EditorSource> {
            self.bridge.as_ref()?.current_source()
        }
        fn current(&self, source: &EditorSource) -> bool {
            self.source().is_some_and(|now| {
                now.generation == source.generation
                    && now.view_id == source.view_id
                    && now.navigation_epoch == source.navigation_epoch
                    && now.url == source.url
                    && source.top_frame
            })
        }
        pub(crate) fn golden_binding(
            &self,
        ) -> Result<crate::native_work_golden::ViewBinding, String> {
            if !crate::native_work_golden::enabled()
                || crate::native_work_golden::planned_item().as_deref()
                    != Some(self.spec.item_id.as_str())
                || !self.bound
                || self.revoked
                || !matches!(self.close, EditorCloseState::Open)
            {
                return Err("Golden editor owner is unavailable.".into());
            }
            let source = self
                .source()
                .ok_or("Golden editor source is unavailable.")?;
            Ok(crate::native_work_golden::ViewBinding {
                generation: source.generation,
                view_id: source.view_id,
                epoch: source.navigation_epoch,
                item_id: self.spec.item_id.clone(),
            })
        }
        pub(crate) fn golden_observer(
            &mut self,
        ) -> Result<crate::native_work_golden_observer::NativeGoldenObserver, String> {
            self.golden_binding()?;
            self.owned_source_observer()
        }
        fn owned_source_observer(
            &mut self,
        ) -> Result<crate::native_work_golden_observer::NativeGoldenObserver, String> {
            if !self.bound || self.revoked || !matches!(self.close, EditorCloseState::Open) {
                return Err("editor owner unavailable".into());
            }
            if !self
                .last_revision
                .is_some_and(|revision| revision <= 9_007_199_254_740_991)
            {
                return Err("Golden initial UI document read has not settled.".into());
            }
            if self
                .golden_observer_pump
                .as_ref()
                .is_some_and(|pump| !pump.settled())
            {
                return Err("Golden observer is pending or unknown.".into());
            }
            let source = self
                .source()
                .ok_or("Golden editor source is unavailable.")?;
            let capability = self
                .capability
                .as_ref()
                .ok_or("Golden editor grant is unavailable.")?;
            if capability.generation != source.generation
                || capability.view_id != source.view_id
                || capability.navigation_epoch != source.navigation_epoch
                || capability.item_id != self.spec.item_id
            {
                return Err("Golden editor grant is stale.".into());
            }
            let kind = self
                .binding
                .as_ref()
                .and_then(|binding| binding["kind"].as_str())
                .ok_or("Golden editor family is unavailable.")?;
            let observer = crate::native_work_golden_observer::NativeGoldenObserver::new(
                self.service.clone(),
                source,
                self.spec.item_id.clone(),
                kind.into(),
                capability.token.clone(),
            )?;
            self.golden_observer_pump = Some(observer.pump());
            Ok(observer)
        }
        pub(crate) fn measurement_current_kind(&self) -> Option<&str> {
            self.binding.as_ref()?.get("kind")?.as_str()
        }
        pub(crate) fn measurement_current_paint(&self) -> Option<(EditorSource, u64)> {
            if !self.bound || self.revoked || !matches!(self.close, EditorCloseState::Open) || self.snapshot()["nativeVisible"] != true { return None; }
            let (source, serial) = self.measurement_paint.as_ref()?;
            self.current(source).then(|| (source.clone(), *serial))
        }
        pub(crate) fn invalidate_measurement_paint(&mut self) {
            self.measurement_paint = None;
        }
        pub(crate) fn record_measurement_paint(&mut self) {
            self.measurement_paint = None;
            if let Some(source) = self.source() {
                if self.current(&source) {
                    if let Some(serial) = self.measurement_paint_serial.checked_add(1) {
                        self.measurement_paint_serial = serial;
                        self.measurement_paint = Some((source, serial));
                    }
                }
            }
        }
        pub(crate) fn fail_measurement_dispatch(&mut self) {
            note_measurement_dispatch_failure(&mut self.measurement_failed);
        }
        pub(crate) fn measurement_failure_close_status(
            &mut self,
            cx: &App,
        ) -> MeasurementFailureCloseStatus {
            use self::MeasurementFailureCloseStatus as Status;
            if !self.measurement_failed {
                return Status::Unknown;
            }
            self.poll_continuation(cx);
            if self.continuation.lease.unknown {
                return Status::Unknown;
            }
            if self.continuation.lease.pending() {
                return Status::Pending;
            }
            if self.measurement_focus.is_some() {
                self.continuation
                    .drain_failed_focus(&mut self.measurement_focus);
                if self.continuation.lease.unknown {
                    return Status::Unknown;
                }
                if self.measurement_focus.is_some() {
                    return Status::Pending;
                }
            }
            if self.continuation.value.is_some() || self.continuation.value_sequence.is_some() {
                self.continuation.lease.mark_unknown();
                return Status::Unknown;
            }
            if self
                .golden_observer_pump
                .as_ref()
                .is_some_and(|pump| pump.unknown())
            {
                return Status::Unknown;
            }
            if let Some(pending) = self.measurement_open.as_mut() {
                match pending.observer.drain_after_failure() {
                    Ok(false) => return Status::Pending,
                    Err(_) => return Status::Unknown,
                    Ok(true) => {
                        self.measurement_open = None;
                    }
                }
            }
            if let Some(pending) = self.measurement_mutation.as_mut() {
                match pending.observer.drain_after_failure() {
                    Ok(false) => return Status::Pending,
                    Err(_) => return Status::Unknown,
                    Ok(true) => {
                        self.measurement_mutation = None;
                    }
                }
            }
            if self
                .golden_observer_pump
                .as_ref()
                .is_some_and(|pump| !pump.settled())
            {
                return Status::Pending;
            }
            Status::Ready
        }
        pub(crate) fn start_measurement_mutation_observer(
            &mut self,
            action: crate::continuation_measurement_contract::MeasurementAction,
            phase: crate::continuation_measurement_ledger::ReceiptBinding,
            trigger: MeasurementMutationTrigger,
        ) -> Result<(), String> {
            use crate::continuation_measurement_contract::MeasurementOperation as Op;
            if self.measurement_failed
                || self.measurement_mutation.is_some()
                || self.measurement_open.is_some()
                || self.continuation.lease.pending()
                || !self.continuation.lease.can_close()
            {
                return Err("editor owner unsettled".into());
            }
            if !matches!(
                &action.operation,
                Op::EditorTitle(_) | Op::EditorUndo | Op::EditorRedo | Op::EditorSave
            ) {
                return Err("editor mutation action denied".into());
            }
            let source = self.source().ok_or("editor source unavailable")?;
            match &trigger {
                MeasurementMutationTrigger::Baseline => {}
                MeasurementMutationTrigger::Input(permit)
                    if matches!(&action.operation, Op::EditorTitle(_))
                        && permit.action_id == action.id
                        && permit.input_serial > 0 => {}
                MeasurementMutationTrigger::Command(command)
                    if matches!(
                        &action.operation,
                        Op::EditorUndo | Op::EditorRedo | Op::EditorSave
                    ) && command.action_id == action.id
                        && command.callback_sequence > 0 => {}
                _ => return Err("editor mutation trigger mismatched".into()),
            }
            if !self.current(&source)
                || self.snapshot()["nativeVisible"] != true
                || !self
                    .measurement_paint
                    .as_ref()
                    .is_some_and(|(paint, _)| self.current(paint))
            {
                return Err("editor mutation owner not visible".into());
            }
            let gate = match &trigger {
                MeasurementMutationTrigger::Command(command) => Some(
                    EditorMutationObserverGate::start(&action.id, source.clone(), command)?,
                ),
                _ => None,
            };
            let mut observer = self.owned_source_observer()?;
            // Trigger is consumed into this exact wrapper before actual source start.
            observer.start()?;
            self.measurement_mutation = Some(MeasurementMutationObserver {
                observer,
                source,
                phase,
                action,
                trigger,
                gate,
                snapshot: None,
            });
            Ok(())
        }
        pub(crate) fn poll_measurement_mutation_observer(
            &mut self,
            window: &mut Window,
            cx: &App,
        ) -> Result<Option<MeasurementMutationResult>, String> {
            if self.measurement_failed {
                return Err("editor measurement already failed".into());
            }
            let result = self.poll_measurement_mutation_observer_inner(window, cx);
            if result.is_err() {
                self.measurement_failed = true;
            }
            result
        }
        fn poll_measurement_mutation_observer_inner(
            &mut self,
            window: &mut Window,
            cx: &App,
        ) -> Result<Option<MeasurementMutationResult>, String> {
            use crate::continuation_measurement_editor_proof::{
                EditorCompletionProof, EditorMutationFacts, EditorMutationJoin, EditorMutationProof,
            };
            let pending = self
                .measurement_mutation
                .as_mut()
                .ok_or("editor observation absent")?;
            if pending.snapshot.is_none() {
                let Some(snapshot) = pending.observer.poll()? else {
                    return Ok(None);
                };
                pending.snapshot = Some(snapshot);
            }
            let focus = match &pending.trigger {
                MeasurementMutationTrigger::Input(permit) => Some((
                    pending.action.id.clone(),
                    permit.input_serial,
                    permit.layout_epoch,
                )),
                _ => None,
            };
            if let Some((action, serial, input_layout)) = focus {
                let current_layout = self
                    .measurement_paint
                    .as_ref()
                    .filter(|(paint, _)| self.current(paint))
                    .map(|(_, n)| *n)
                    .ok_or("editor paint unavailable")?;
                if current_layout <= input_layout {
                    return Ok(None);
                }
                let Some(fresh) = self.poll_measurement_child_focus(&action, serial, "L2", cx)?
                else {
                    return Ok(None);
                };
                let lifecycle = &self
                    .measurement_mutation
                    .as_ref()
                    .and_then(|p| p.snapshot.as_ref())
                    .ok_or("editor source snapshot absent")?
                    .lifecycle;
                if fresh["editSequence"] != lifecycle["editSequence"]
                    || fresh["revision"] != lifecycle["savedRevision"]
                {
                    return Err("editor source state changed before L2".into());
                }
                if !window.is_window_active() {
                    return Err("editor window focus changed".into());
                }
            }
            let mut pending = self
                .measurement_mutation
                .take()
                .expect("completed observer");
            let snapshot = pending.snapshot.take().expect("stable source snapshot");
            if !self.current(&pending.source)
                || !self.bound
                || self.revoked
                || !matches!(self.close, EditorCloseState::Open)
                || snapshot.generation != pending.source.generation
                || snapshot.view_id != pending.source.view_id
                || snapshot.navigation_epoch != pending.source.navigation_epoch
                || snapshot.item_id != self.spec.item_id
                || snapshot.document_sha256
                    != crate::native_work_golden::document_hash(&snapshot.document)?
            {
                return Err("editor observation stale".into());
            }
            let paint_serial = self
                .measurement_paint
                .as_ref()
                .filter(|(paint, _)| self.current(paint))
                .map(|(_, serial)| *serial)
                .ok_or("editor paint unavailable")?;
            if self.snapshot()["nativeVisible"] != true {
                return Err("editor hidden".into());
            }
            if let Some(gate) = pending.gate {
                gate.finish(&pending.action.id, &pending.source)?;
            }
            let l = &snapshot.lifecycle;
            let natural = |key: &str| {
                l[key]
                    .as_u64()
                    .ok_or_else(|| format!("editor lifecycle {key} absent"))
            };
            let saved_revision = natural("savedRevision")?;
            if snapshot.document["revision"].as_u64() != Some(saved_revision) {
                return Err("editor saved revision differs".into());
            }
            self.measurement_open_serial = self
                .measurement_open_serial
                .checked_add(1)
                .ok_or("editor observer identity exhausted")?;
            let join = match &pending.trigger {
                MeasurementMutationTrigger::Baseline => EditorMutationJoin::Baseline,
                MeasurementMutationTrigger::Input(p) => EditorMutationJoin::Input {
                    input_serial: p.input_serial,
                    observation_id: p.observation_id.clone(),
                    observation_sequence: p.observation_sequence,
                },
                MeasurementMutationTrigger::Command(c) => EditorMutationJoin::Command {
                    operation: pending.action.operation.clone(),
                    callback_sequence: c.callback_sequence,
                },
            };
            let facts = crate::continuation_measurement_editor_proof::EditorOpenFacts {
                phase: pending.phase,
                action_id: pending.action.id,
                item_id: snapshot.item_id.clone(),
                view: crate::continuation_measurement_ledger::ViewIdentity {
                    id: snapshot.view_id,
                    epoch: snapshot.navigation_epoch,
                },
                source_id: snapshot.item_id,
                observer_serial: self.measurement_open_serial,
                paint_serial,
                saved_revision,
                edit_sequence: natural("editSequence")?,
                saved_sequence: natural("savedSequence")?,
                title: snapshot.document["title"]
                    .as_str()
                    .ok_or("editor title absent")?
                    .into(),
                document_sha256: snapshot.document_sha256,
                content_sha256: snapshot.content_sha256,
                snapshot_source: snapshot.snapshot_source.into(),
                dirty: l["dirty"].as_bool().ok_or("editor dirty absent")?,
                outcome_unknown: l["outcomeUnknown"]
                    .as_bool()
                    .ok_or("editor unknown absent")?,
                pending_mutations: natural("pendingMutations")?,
                pending_transfers: natural("pendingTransfers")?,
                pending_drafts: natural("pendingDrafts")?,
                pending_asset_streams: natural("pendingAssetStreams")?,
                flush_state: l["flushState"]
                    .as_str()
                    .ok_or("editor flush absent")?
                    .into(),
            };
            let non_title_sha256 = crate::native_work_golden::document_hash(
                &json!({"id":snapshot.document["id"], "kind":snapshot.document["kind"], "data":snapshot.document["data"], "assets":snapshot.document["assets"]}),
            )?;
            let proof = EditorMutationProof::mint(EditorMutationFacts {
                snapshot: facts,
                join,
                retained_sequence: l["retainedSequence"].as_u64(),
                non_title_sha256: Some(non_title_sha256),
            });
            Ok(Some(match pending.trigger {
                MeasurementMutationTrigger::Baseline => MeasurementMutationResult::Baseline(proof),
                MeasurementMutationTrigger::Input(p) => {
                    MeasurementMutationResult::Complete(EditorCompletionProof::input(proof, p))
                }
                MeasurementMutationTrigger::Command(c) => {
                    MeasurementMutationResult::Complete(EditorCompletionProof::command(proof, c))
                }
            }))
        }
        pub(crate) fn start_measurement_open(
            &mut self,
            action: &crate::continuation_measurement_contract::MeasurementAction,
            phase: crate::continuation_measurement_ledger::ReceiptBinding,
        ) -> Result<(), String> {
            use crate::continuation_measurement_contract::{valid_text, MeasurementOperation};
            if action.operation != MeasurementOperation::EditorOpen
                || self.measurement_open.is_some()
                || self.measurement_mutation.is_some()
                || !valid_text(&action.id)
            {
                return Err("editor open action unavailable".into());
            }
            let source = self.source().ok_or("editor source unavailable")?;
            if !self.current(&source) {
                return Err("editor source stale".into());
            }
            if !self
                .measurement_paint
                .as_ref()
                .is_some_and(|(paint, _)| self.current(paint))
                || self.snapshot()["nativeVisible"] != true
            {
                return Err("editor paint unavailable".into());
            }
            let source_id = self.spec.item_id.clone();
            if !valid_text(&source_id) {
                return Err("editor source identity unavailable".into());
            }
            let mut observer = self.owned_source_observer()?;
            observer.start()?;
            self.measurement_open = Some(MeasurementOpenObserver {
                observer,
                source,
                phase,
                action_id: action.id.clone(),
                source_id,
            });
            Ok(())
        }
        pub(crate) fn poll_measurement_open(
            &mut self,
        ) -> Result<Option<crate::continuation_measurement_editor_proof::EditorOpenProof>, String>
        {
            let pending = self
                .measurement_open
                .as_mut()
                .ok_or("editor open observation absent")?;
            let Some(snapshot) = pending.observer.poll()? else {
                return Ok(None);
            };
            let pending = self.measurement_open.take().expect("completed observer");
            if !self.current(&pending.source)
                || !self.bound
                || self.revoked
                || !matches!(self.close, EditorCloseState::Open)
                || snapshot.generation != pending.source.generation
                || snapshot.view_id != pending.source.view_id
                || snapshot.navigation_epoch != pending.source.navigation_epoch
                || snapshot.item_id != self.spec.item_id
                || self.measurement_current_kind().is_none()
                || snapshot.document["kind"].as_str() != self.measurement_current_kind()
                || snapshot.document_sha256
                    != crate::native_work_golden::document_hash(&snapshot.document)?
            {
                return Err("editor source observation stale".into());
            }
            let l = &snapshot.lifecycle;
            let natural = |key: &str| {
                l[key]
                    .as_u64()
                    .ok_or_else(|| format!("editor lifecycle {key} absent"))
            };
            let saved_revision = natural("savedRevision")?;
            if snapshot.document["revision"].as_u64() != Some(saved_revision) {
                return Err("editor saved revision differs".into());
            }
            self.measurement_open_serial = self
                .measurement_open_serial
                .checked_add(1)
                .ok_or("editor observer identity exhausted")?;
            let paint_serial = self
                .measurement_paint
                .as_ref()
                .filter(|(paint, _)| self.current(paint))
                .map(|(_, serial)| *serial)
                .ok_or("editor paint unavailable")?;
            if self.snapshot()["nativeVisible"] != true {
                return Err("editor hidden".into());
            }
            let facts = crate::continuation_measurement_editor_proof::EditorOpenFacts {
                phase: pending.phase,
                action_id: pending.action_id,
                item_id: snapshot.item_id,
                view: crate::continuation_measurement_ledger::ViewIdentity {
                    id: snapshot.view_id,
                    epoch: snapshot.navigation_epoch,
                },
                source_id: pending.source_id,
                observer_serial: self.measurement_open_serial,
                paint_serial,
                saved_revision,
                edit_sequence: natural("editSequence")?,
                saved_sequence: natural("savedSequence")?,
                title: snapshot.document["title"]
                    .as_str()
                    .ok_or("editor title absent")?
                    .into(),
                document_sha256: snapshot.document_sha256,
                content_sha256: snapshot.content_sha256,
                snapshot_source: snapshot.snapshot_source.into(),
                dirty: l["dirty"].as_bool().ok_or("editor dirty absent")?,
                outcome_unknown: l["outcomeUnknown"]
                    .as_bool()
                    .ok_or("editor unknown absent")?,
                pending_mutations: natural("pendingMutations")?,
                pending_transfers: natural("pendingTransfers")?,
                pending_drafts: natural("pendingDrafts")?,
                pending_asset_streams: natural("pendingAssetStreams")?,
                flush_state: l["flushState"]
                    .as_str()
                    .ok_or("editor flush absent")?
                    .into(),
            };
            Ok(Some(
                crate::continuation_measurement_editor_proof::EditorOpenProof::mint(facts),
            ))
        }
        /// This is the actual post-flush lifecycle receipt, retained before revoke.
        /// No pre-close observation is promoted into a persistence result.
        pub(crate) fn golden_closed_lifecycle(&self) -> Option<Value> {
            (crate::native_work_golden::enabled() && self.close == EditorCloseState::Confirmed)
                .then(|| self.golden_closed_lifecycle.clone())
                .flatten()
        }
        pub(crate) fn golden_probe(
            &mut self,
            request_id: u64,
            operation: &str,
            cx: &App,
        ) -> Result<Option<Value>, String> {
            if !measurement_slot_available(
                self.measurement_focus.is_some(),
                MeasurementSlotConsumer::Golden,
            ) {
                return Ok(None);
            }
            self.poll_continuation(cx);
            let binding = self.golden_binding()?;
            if self.continuation.action.is_some() {
                return Err("A different fixed callback registry already owns this editor.".into());
            }
            let script_binding = crate::native_work_golden::callback_binding(
                request_id,
                operation,
                &binding.generation,
                &binding.view_id,
                binding.epoch,
                &binding.item_id,
            )?;
            if self.golden_callback.bind(
                request_id,
                operation,
                self.continuation.lease.pending(),
            )? {
                self.continuation.value = None;
            }
            if let Some(value) = &self.golden_callback.completed {
                return Ok(Some(value.clone()));
            }
            if self.continuation.lease.pending() {
                return Ok(None);
            }
            if !self.continuation.lease.can_close()
                || self
                    .golden_observer_pump
                    .as_ref()
                    .is_some_and(|pump| !pump.settled())
            {
                return Err("Golden callback outcome is unknown; never replay.".into());
            }
            if let Some(result) = self.continuation.value.take() {
                let value = result?;
                if value["viewId"] != binding.view_id
                    || value["epoch"] != binding.epoch
                    || value["actionId"] != format!("golden-{request_id}")
                    || value["physicalInput"] != false
                    || value["inputMethod"] != "native-owned-synthetic-callbacks"
                    || !matches!(
                        value["status"].as_str(),
                        Some("pending" | "callback-observed")
                    )
                {
                    self.continuation.lease.mark_unknown();
                    self.fence(
                        "Golden callback returned invalid or rejected source state; never replay.",
                        cx,
                    );
                    return Err("Golden callback result is invalid or rejected.".into());
                }
                if value["status"] == "callback-observed" {
                    self.golden_callback.completed = Some(value.clone());
                    return Ok(Some(value));
                }
            }
            if self.snapshot()["nativeVisible"] != true {
                return Ok(None);
            }
            let view = self
                .entity
                .as_ref()
                .ok_or("Golden editor view is closed.")?;
            let now = self
                .continuation_clock
                .elapsed()
                .as_millis()
                .min(u64::MAX as u128) as u64;
            let sequence = self
                .continuation
                .lease
                .reserve(&binding.view_id, binding.epoch, now)
                .map_err(str::to_owned)?;
            let script = include_str!("native_work_golden.js")
                .replace("__MUSEBENCH_GOLDEN_BINDING__", &script_binding.to_string());
            let callback = self.continuation_tx.clone();
            let failed = self.continuation_failed.clone();
            let callback_view = binding.view_id;
            let callback_epoch = binding.epoch;
            let admitted = view
                .read(cx)
                .raw()
                .evaluate_script_with_callback(&script, move |raw| {
                    let value = if raw.len() > 64 * 1024 {
                        Err("Golden callback exceeds its bound.".into())
                    } else {
                        serde_json::from_str(&raw)
                            .map_err(|_| "Golden callback is invalid JSON.".into())
                    };
                    if callback
                        .try_send(ContinuationProbeReceipt {
                            sequence,
                            view_id: callback_view.clone(),
                            epoch: callback_epoch,
                            value,
                        })
                        .is_err()
                    {
                        failed.store(true, Ordering::Relaxed);
                    }
                });
            if admitted.is_err() {
                if self.continuation.lease.admission_failed(sequence).is_err() {
                    self.continuation.lease.mark_unknown();
                    self.fence("Golden callback admission outcome unknown.", cx);
                }
                return Err("Golden callback was not admitted.".into());
            }
            if self.continuation.lease.admitted(sequence).is_err() {
                self.continuation.lease.mark_unknown();
                self.fence("Golden callback admission identity changed.", cx);
                return Err("Golden callback admission identity changed.".into());
            }
            Ok(None)
        }
        fn poll_continuation(&mut self, cx: &App) {
            let now = self
                .continuation_clock
                .elapsed()
                .as_millis()
                .min(u64::MAX as u128) as u64;
            if self.continuation.lease.expire(now) {
                self.fence("Fixed editor callback outcome unknown after its deadline; owner remains retained.",cx);
                return;
            }
            while let Ok(receipt) = self.continuation_rx.try_recv() {
                let current = self.source().is_some_and(|source| {
                    source.view_id == receipt.view_id && source.navigation_epoch == receipt.epoch
                });
                if !current
                    || self
                        .continuation
                        .lease
                        .accept(receipt.sequence, &receipt.view_id, receipt.epoch, now)
                        .is_err()
                {
                    self.continuation.lease.mark_unknown();
                    self.fence("Fixed editor callback ownership is stale or unknown.", cx);
                    return;
                }
                if receipt.value.is_err() {
                    self.continuation.lease.mark_unknown();
                    self.fence("Fixed editor callback result is invalid; never replay.", cx);
                    return;
                }
                self.continuation.value_sequence = Some(receipt.sequence);
                self.continuation.value = Some(receipt.value);
            }
            if self.continuation_failed.swap(false, Ordering::Relaxed) {
                self.continuation.lease.mark_unknown();
                self.fence("Fixed editor callback capacity exhausted.", cx);
            }
        }
        fn poll_measurement_child_focus(
            &mut self,
            action: &str,
            input_serial: u64,
            stage: &'static str,
            cx: &App,
        ) -> Result<Option<Value>, String> {
            let result = self.poll_measurement_child_focus_inner(action, input_serial, stage, cx);
            if result.is_err() {
                self.measurement_failed = true;
            }
            result
        }
        fn poll_measurement_child_focus_inner(
            &mut self,
            action: &str,
            input_serial: u64,
            stage: &'static str,
            cx: &App,
        ) -> Result<Option<Value>, String> {
            self.poll_continuation(cx);
            let source = self.source().ok_or("editor source absent")?;
            if !self.current(&source)
                || self.snapshot()["nativeVisible"] != true
                || self.continuation.lease.unknown
            {
                return Err("editor focus owner unavailable".into());
            }
            if let Some(active) = &self.measurement_focus {
                if active.action_id != action
                    || active.view_id != source.view_id
                    || active.epoch != source.navigation_epoch
                    || active.input_serial != input_serial
                    || active.stage != stage
                {
                    self.continuation.lease.mark_unknown();
                    return Err("editor focus callback scope changed".into());
                }
                if self.continuation.lease.pending() {
                    return Ok(None);
                }
                let active = self.measurement_focus.take().expect("focus callback");
                let Some(sequence) = self.continuation.value_sequence.take() else {
                    self.continuation.lease.mark_unknown();
                    return Err("focus callback identity absent".into());
                };
                let Some(value) = self.continuation.value.take() else {
                    self.continuation.lease.mark_unknown();
                    return Err("focus callback result absent".into());
                };
                if sequence != active.callback_sequence {
                    self.continuation.lease.mark_unknown();
                    return Err("focus callback identity changed".into());
                }
                let value = value?;
                let current_paint = self
                    .measurement_paint
                    .as_ref()
                    .filter(|(paint, _)| self.current(paint))
                    .map(|(_, n)| *n)
                    .ok_or("editor paint absent")?;
                if !measurement_focus_paint_matches(active.paint_serial, current_paint) {
                    return Ok(None);
                }
                measurement_child_focus_check(
                    action,
                    &source.view_id,
                    source.navigation_epoch,
                    input_serial,
                    stage,
                    Some(&value),
                )?;
                return Ok(Some(value));
            }
            if self.continuation.lease.pending() || self.continuation.value.is_some() {
                return Err("editor callback already owned".into());
            }
            let paint_serial = self
                .measurement_paint
                .as_ref()
                .filter(|(paint, _)| self.current(paint))
                .map(|(_, n)| *n)
                .ok_or("editor paint absent")?;
            let view = self.entity.as_ref().ok_or("editor view absent")?;
            let now = self
                .continuation_clock
                .elapsed()
                .as_millis()
                .min(u64::MAX as u128) as u64;
            let sequence = self
                .continuation
                .lease
                .reserve(&source.view_id, source.navigation_epoch, now)
                .map_err(str::to_owned)?;
            let binding = json!({"verify":true,"actionId":action,"viewId":source.view_id,"epoch":source.navigation_epoch,"inputSerial":input_serial,"kind":self.binding.as_ref().and_then(|x|x["kind"].as_str())});
            let script = include_str!("continuation_measurement_editor.js")
                .replace("__BINDING__", &binding.to_string());
            let tx = self.continuation_tx.clone();
            let failed = self.continuation_failed.clone();
            let callback_view = source.view_id.clone();
            let callback_epoch = source.navigation_epoch;
            let admitted = view
                .read(cx)
                .raw()
                .evaluate_script_with_callback(&script, move |raw| {
                    let value = if raw.len() > 64 * 1024 {
                        Err("focus callback exceeds bound".into())
                    } else {
                        serde_json::from_str(&raw).map_err(|_| "focus callback invalid".into())
                    };
                    if tx
                        .try_send(ContinuationProbeReceipt {
                            sequence,
                            view_id: callback_view.clone(),
                            epoch: callback_epoch,
                            value,
                        })
                        .is_err()
                    {
                        failed.store(true, Ordering::Relaxed);
                    }
                });
            if admitted.is_err() {
                if self.continuation.lease.admission_failed(sequence).is_err() {
                    self.continuation.lease.mark_unknown();
                }
                return Err("focus callback not admitted".into());
            }
            self.continuation
                .lease
                .admitted(sequence)
                .map_err(str::to_owned)?;
            self.measurement_focus = Some(MeasurementFocusCallback {
                action_id: action.into(),
                view_id: source.view_id,
                epoch: source.navigation_epoch,
                input_serial,
                stage,
                callback_sequence: sequence,
                paint_serial,
            });
            Ok(None)
        }
        // Drain any previously admitted ordinary probe before reserving the
        // same callback slot for a fresh, paint-bound child focus check.
        pub(crate) fn measurement_editor_handoff_focus(
            &mut self,
            action: &crate::continuation_measurement_contract::MeasurementAction,
            revision: u64,
            edit_sequence: u64,
            input_serial: u64,
            cx: &App,
        ) -> Result<bool, String> {
            self.poll_continuation(cx);
            if self.measurement_focus.is_none() {
                if self.continuation.lease.pending() { return Ok(false); }
                if self.continuation.value.is_some() {
                    let Some((value, _)) = self.measurement_editor_probe(action, revision, edit_sequence, input_serial, cx)? else { return Ok(false); };
                    if value.get("update").is_some_and(|v| v.is_object()) {
                        self.measurement_failed = true;
                        return Err("editor input arrived before handoff".into());
                    }
                }
            }
            Ok(self.poll_measurement_child_focus(&action.id, input_serial, "handoff", cx)?.is_some())
        }
        pub(crate) fn measurement_editor_input_request(
            &self,
            action: &crate::continuation_measurement_contract::MeasurementAction,
            baseline_revision: u64,
            input_serial: u64,
        ) -> Result<crate::continuation_measurement_ledger::InputRequest, String> {
            if self.measurement_failed
                || !matches!(
                    &action.operation,
                    crate::continuation_measurement_contract::MeasurementOperation::EditorTitle(_)
                )
                || input_serial == 0
                || !self.bound
                || self.revoked
                || !matches!(self.close, EditorCloseState::Open)
                || self.snapshot()["nativeVisible"] != true
            {
                return Err("editor input unavailable".into());
            }
            let source = self.source().ok_or("editor source absent")?;
            let layout_epoch = self
                .measurement_paint
                .as_ref()
                .filter(|(paint, _)| self.current(paint))
                .map(|(_, serial)| *serial)
                .ok_or("editor paint absent")?;
            Ok(crate::continuation_measurement_ledger::InputRequest {
                action_id: action.id.clone(),
                view: crate::continuation_measurement_ledger::ViewIdentity {
                    id: source.view_id,
                    epoch: source.navigation_epoch,
                },
                source_id: self.spec.item_id.clone(),
                baseline_revision,
                input_serial,
                layout_epoch,
            })
        }
        pub(crate) fn measurement_editor_input_evidence(
            &mut self,
            action: &crate::continuation_measurement_contract::MeasurementAction,
            input_serial: u64,
            window: &mut Window,
            cx: &App,
        ) -> Result<Option<crate::continuation_measurement_editor_proof::EditorInputEvidence>, String> {
            if self.measurement_failed {
                return Err("editor measurement already failed".into());
            }
            let result = self.measurement_editor_input_evidence_inner(
                action,
                input_serial,
                window,
                cx,
            );
            if result.is_err() {
                self.measurement_failed = true;
            }
            result
        }
        fn measurement_editor_input_evidence_inner(
            &mut self,
            action: &crate::continuation_measurement_contract::MeasurementAction,
            input_serial: u64,
            window: &mut Window,
            cx: &App,
        ) -> Result<Option<crate::continuation_measurement_editor_proof::EditorInputEvidence>, String> {
            let expected = match &action.operation {
                crate::continuation_measurement_contract::MeasurementOperation::EditorTitle(
                    text,
                ) => text,
                _ => return Err("editor input action denied".into()),
            };
            let source = self.source().ok_or("editor source absent")?;
            let value = self
                .measurement_input_value
                .clone()
                .ok_or("editor owned input callback absent")?;
            let update = value
                .get("update")
                .filter(|v| v.is_object())
                .ok_or("editor input update absent")?;
            let layout_epoch = self
                .measurement_paint
                .as_ref()
                .filter(|(paint, _)| self.current(paint))
                .map(|(_, serial)| *serial)
                .ok_or("editor paint absent")?;
            if !self
                .measurement_input_after_paint
                .is_some_and(|prior| layout_epoch > prior)
            {
                return Ok(None);
            }
            if !self.bound
                || self.revoked
                || !matches!(self.close, EditorCloseState::Open)
                || self.snapshot()["nativeVisible"] != true
                || !window.is_window_active()
                || value["focused"] != true
                || value["visible"] != true
                || value["editable"] != true
                || update["actionId"] != action.id
                || update["inputSerial"] != input_serial
                || update["viewId"] != source.view_id
                || update["epoch"] != source.navigation_epoch
                || update["trusted"] != true
                || update["committed"] != true
                || update["text"] != *expected
            {
                return Err("editor input binding stale".into());
            }
            let Some(fresh) =
                self.poll_measurement_child_focus(&action.id, input_serial, "L1", cx)?
            else {
                return Ok(None);
            };
            if fresh["editSequence"] != update["editSequence"]
                || fresh["revision"]
                    .as_u64()
                    .zip(update["revision"].as_u64())
                    .is_none_or(|(now, old)| now < old)
            {
                return Err("editor input state changed before L1".into());
            }
            let source = self.source().ok_or("editor source absent")?;
            if !self.current(&source) || !window.is_window_active() {
                return Err("editor focus owner changed".into());
            }
            let revision = update["revision"]
                .as_u64()
                .ok_or("editor input revision absent")?;
            self.measurement_input_value = None;
            self.measurement_input_after_paint = None;
            Ok(Some(crate::continuation_measurement_editor_proof::EditorInputEvidence {
                action_id: action.id.clone(),
                view: crate::continuation_measurement_ledger::ViewIdentity {
                    id: source.view_id,
                    epoch: source.navigation_epoch,
                },
                source_id: self.spec.item_id.clone(),
                revision,
                input_serial,
                content_sha256: crate::continuation_measurement_contract::digest(
                    expected.as_bytes(),
                ),
                layout_epoch,
            }))
        }
        /// One finite action-specific callback. Typed text remains externally supplied.
        pub(crate) fn measurement_editor_probe(
            &mut self,
            action: &crate::continuation_measurement_contract::MeasurementAction,
            revision: u64,
            edit_sequence: u64,
            input_serial: u64,
            cx: &App,
        ) -> Result<Option<(Value, Option<crate::continuation_measurement_editor_proof::EditorCommandProof>)>, String> {
            self.measurement_editor_probe_inner(action, revision, edit_sequence, input_serial, None, cx)
        }
        pub(crate) fn measurement_editor_trusted_command_probe(
            &mut self,
            action: &crate::continuation_measurement_contract::MeasurementAction,
            revision: u64,
            edit_sequence: u64,
            serial: u64,
            issued: bool,
            cx: &App,
        ) -> Result<Option<(Value, Option<crate::continuation_measurement_editor_proof::EditorCommandProof>)>, String> {
            if serial == 0 { return Err("editor command serial absent".into()); }
            self.measurement_editor_probe_inner(action, revision, edit_sequence, 0, Some((serial, issued)), cx)
        }
        fn measurement_editor_probe_inner(
            &mut self,
            action: &crate::continuation_measurement_contract::MeasurementAction,
            revision: u64,
            edit_sequence: u64,
            input_serial: u64,
            trusted_command: Option<(u64, bool)>,
            cx: &App,
        ) -> Result<
            Option<(
                Value,
                Option<crate::continuation_measurement_editor_proof::EditorCommandProof>,
            )>,
            String,
        > {
            use crate::continuation_measurement_contract::MeasurementOperation as Op;
            if !measurement_slot_available(
                self.measurement_focus.is_some(),
                MeasurementSlotConsumer::Measurement,
            ) {
                return Ok(None);
            }
            self.poll_continuation(cx);
            if self.measurement_failed
                || !self.bound
                || self.revoked
                || !matches!(self.close, EditorCloseState::Open)
                || self.snapshot()["nativeVisible"] != true
                || self.continuation.action.is_some()
                || self.golden_callback.current.is_some()
            {
                return Err("editor probe owner unavailable".into());
            }
            let source = self.source().ok_or("editor source absent")?;
            if !self
                .measurement_paint
                .as_ref()
                .is_some_and(|(paint, _)| self.current(paint))
            {
                return Err("editor paint absent".into());
            }
            let (operation, expected) = match &action.operation {
                Op::EditorTitle(text) if input_serial > 0 => ("title", text.as_str()),
                Op::EditorUndo => ("undo", ""),
                Op::EditorRedo => ("redo", ""),
                Op::EditorSave => ("save", ""),
                _ => return Err("unsupported editor measurement action".into()),
            };
            if self.continuation.lease.pending() {
                return Ok(None);
            }
            if self.measurement_probe_action.as_deref() != Some(action.id.as_str()) {
                if self.continuation.value.is_some()
                    || self.measurement_input_value.is_some()
                    || (self.measurement_probe_action.is_some()
                        && !self.measurement_probe_completed)
                {
                    return Err("previous editor callback unresolved".into());
                }
                self.measurement_probe_action = Some(action.id.clone());
                self.measurement_probe_completed = false;
            } else if self.measurement_probe_completed {
                return Err("editor action callback already consumed".into());
            }
            if let Some(value) = self.continuation.value.take() {
                let sequence = self
                    .continuation
                    .value_sequence
                    .take()
                    .ok_or("editor callback identity absent")?;
                let value = value?;
                if value["actionId"] != action.id
                    || value["operation"] != operation
                    || value["viewId"] != source.view_id
                    || value["epoch"] != source.navigation_epoch
                    || !self.current(&source)
                {
                    self.continuation.lease.mark_unknown();
                    return Err("editor callback stale".into());
                }
                if operation == "title" {
                    if value.get("update").is_some_and(|u| !u.is_null()) {
                        self.measurement_probe_completed = true;
                        self.measurement_input_after_paint =
                            self.measurement_paint.as_ref().map(|(_, serial)| *serial);
                        self.measurement_input_value = Some(value.clone());
                    }
                    return Ok(Some((value, None)));
                }
                if let Some((serial, issued)) = trusted_command {
                    if value["commandSerial"] != serial || value["commandIssueGate"] != true || value["commandActivated"] != issued || value["invoked"] == true || value["commandPremature"] == true {
                        self.measurement_failed = true;
                        return Err("editor command callback ordering changed".into());
                    }
                    let (pending_serial, pending_issued, started_paint) = self.measurement_trusted_probe_paint.take().ok_or("editor command dispatch paint absent")?;
                    if pending_serial != serial || pending_issued != issued { return Err("editor command dispatch scope changed".into()); }
                    let (_, current_paint) = self.measurement_current_paint().ok_or("editor command paint absent")?;
                    if !measurement_trusted_command_paint_check(started_paint, current_paint, value["commandTrusted"] == true)? { return Ok(None); }
                    if value["commandTrusted"] == true {
                        if !issued { self.measurement_failed = true; return Err("editor command before directive".into()); }
                        self.measurement_probe_completed = true;
                        let proof = crate::continuation_measurement_editor_proof::EditorCommandProof::mint(action.id.clone(), sequence);
                        return Ok(Some((value, Some(proof))));
                    }
                    if value["commandArmed"] != true {
                        self.measurement_failed = true;
                        return Err("editor command arm or focus lost".into());
                    }
                    return Ok(Some((value, None)));
                }
                if value["invoked"] == true {
                    self.measurement_probe_completed = true;
                    let proof =
                        crate::continuation_measurement_editor_proof::EditorCommandProof::mint(
                            action.id.clone(),
                            sequence,
                        );
                    return Ok(Some((value, Some(proof))));
                }
            }
            let trusted_dispatch_paint = if trusted_command.is_some() {
                Some(self.measurement_current_paint().ok_or("editor command paint absent")?.1)
            } else { None };
            let view = self.entity.as_ref().ok_or("editor view absent")?;
            let now = self
                .continuation_clock
                .elapsed()
                .as_millis()
                .min(u64::MAX as u128) as u64;
            let sequence = self
                .continuation
                .lease
                .reserve(&source.view_id, source.navigation_epoch, now)
                .map_err(str::to_owned)?;
            let mut binding = json!({"actionId":action.id,"cycle":action.cycle,"viewId":source.view_id,"epoch":source.navigation_epoch,"kind":self.binding.as_ref().and_then(|x|x["kind"].as_str()),"operation":operation,"revision":revision,"editSequence":edit_sequence,"inputSerial":input_serial,"expected":expected});
            if let Some((serial, issued)) = trusted_command {
                binding["commandMode"] = json!("trusted");
                binding["commandSerial"] = json!(serial);
                binding["commandRequireIssue"] = json!(true);
                binding["commandIssued"] = json!(issued);
            }
            let script = include_str!("continuation_measurement_editor.js")
                .replace("__BINDING__", &binding.to_string());
            let tx = self.continuation_tx.clone();
            let failed = self.continuation_failed.clone();
            let callback_view = source.view_id.clone();
            let callback_epoch = source.navigation_epoch;
            let admitted = view
                .read(cx)
                .raw()
                .evaluate_script_with_callback(&script, move |raw| {
                    let value = if raw.len() > 64 * 1024 {
                        Err("editor callback exceeds bound".into())
                    } else {
                        serde_json::from_str(&raw).map_err(|_| "editor callback invalid".into())
                    };
                    if tx
                        .try_send(ContinuationProbeReceipt {
                            sequence,
                            view_id: callback_view.clone(),
                            epoch: callback_epoch,
                            value,
                        })
                        .is_err()
                    {
                        failed.store(true, Ordering::Relaxed);
                    }
                });
            if admitted.is_err() {
                if self.continuation.lease.admission_failed(sequence).is_err() {
                    self.continuation.lease.mark_unknown();
                }
                return Err("editor callback not admitted".into());
            }
            self.continuation
                .lease
                .admitted(sequence)
                .map_err(str::to_owned)?;
            if let (Some((serial, issued)), Some(paint)) = (trusted_command, trusted_dispatch_paint) {
                self.measurement_trusted_probe_paint = Some((serial, issued, paint));
            }
            Ok(None)
        }
        pub fn continuation_probe(
            &mut self,
            action: crate::continuation_workloads::surfaces::Action,
            window: &mut Window,
            cx: &App,
        ) -> Result<crate::continuation_workloads::surfaces::Observation, String> {
            use crate::continuation_workloads::surfaces::{Action, InputView, Observation};
            if !crate::continuation_workloads::surfaces::enabled() {
                return Err("editor continuation registry absent".into());
            }
            if !measurement_slot_available(
                self.measurement_focus.is_some(),
                MeasurementSlotConsumer::Legacy,
            ) {
                return Ok(Observation::Pending);
            }
            self.poll_continuation(cx);
            if !self.bound || self.revoked || !matches!(self.close, EditorCloseState::Open) {
                return Err("editor continuation owner unavailable".into());
            }
            if self.snapshot()["nativeVisible"] != true {
                return Ok(Observation::Pending);
            }
            let source = self
                .source()
                .ok_or("editor continuation source unavailable")?;
            let (operation, arm, input_id, expected) = match action {
                Action::EditorTitle => (
                    "editor-title",
                    true,
                    "work-editor-2",
                    "Continuation edited design",
                ),
                Action::EncodingEdit => (
                    "encoding-edit",
                    true,
                    "work-encoding-3",
                    "Continuation encoding design",
                ),
                Action::EditorUndo => ("undo", false, "", ""),
                Action::EditorRedo => ("redo", false, "", ""),
                Action::EditorSave => ("save", false, "", ""),
                Action::Observe => ("observe", false, "", ""),
                _ => return Err("unsupported fixed editor action".into()),
            };
            if self.continuation.lease.pending() {
                return Ok(Observation::Pending);
            }
            if self.continuation.action != Some(action) {
                self.continuation.action = Some(action);
                self.continuation.value = None;
            }
            if let Some(value) = self.continuation.value.take() {
                let value = value?;
                if value["viewId"] != source.view_id
                    || value["epoch"] != source.navigation_epoch
                    || !self.current(&source)
                {
                    return Err("editor fixture callback stale".into());
                }
                if arm {
                    return Ok(Observation::DomInput {
                        input: InputView {
                            view_id: source.view_id,
                            epoch: source.navigation_epoch,
                            text: value["text"].as_str().unwrap_or("").into(),
                            focused: window.is_window_active() && value["focused"] == true,
                            visible: value["visible"] == true,
                            editable: value["editable"] == true,
                        },
                        update: value.get("update").filter(|v| !v.is_null()).cloned(),
                    });
                }
                if value["busy"] != true
                    && (operation == "observe" && value["saved"] == true
                        || value["invoked"] == true
                            && (operation != "save" || value["saved"] == true))
                {
                    return Ok(Observation::Complete);
                }
            }
            let view = self.entity.as_ref().ok_or("editor view closed")?;
            let now = self
                .continuation_clock
                .elapsed()
                .as_millis()
                .min(u64::MAX as u128) as u64;
            let sequence = self
                .continuation
                .lease
                .reserve(&source.view_id, source.navigation_epoch, now)
                .map_err(str::to_owned)?;
            let callback_view = source.view_id.clone();
            let callback_epoch = source.navigation_epoch;

            let script=include_str!("continuation_editor.js").replace("__BINDING__",&json!({"viewId":source.view_id,"epoch":source.navigation_epoch,"revision":self.last_revision,"kind":self.binding.as_ref().and_then(|b|b["kind"].as_str()),"operation":operation,"arm":arm,"inputId":input_id,"expected":expected}).to_string());
            let callback = self.continuation_tx.clone();
            let failed = self.continuation_failed.clone();
            let admitted = view
                .read(cx)
                .raw()
                .evaluate_script_with_callback(&script, move |raw| {
                    let value = if raw.len() > 64 * 1024 {
                        Err("editor fixture callback exceeds bound".into())
                    } else {
                        serde_json::from_str(&raw)
                            .map_err(|_| "editor fixture callback is invalid".into())
                    };
                    if callback
                        .try_send(ContinuationProbeReceipt {
                            sequence,
                            view_id: callback_view.clone(),
                            epoch: callback_epoch,
                            value,
                        })
                        .is_err()
                    {
                        failed.store(true, Ordering::Relaxed);
                    }
                });
            if admitted.is_err() {
                if self.continuation.lease.admission_failed(sequence).is_err() {
                    self.continuation.lease.mark_unknown();
                    self.fence("Fixed editor callback admission outcome unknown.", cx);
                }
                return Err("fixed editor callback was not admitted".into());
            }
            if self.continuation.lease.admitted(sequence).is_err() {
                self.continuation.lease.mark_unknown();
                self.fence("Fixed editor callback admission is stale.", cx);
                return Err("fixed editor callback admission is stale".into());
            }
            Ok(Observation::Pending)
        }
        pub fn set_visible(&self, visible: bool, cx: &App) -> Result<(), Error> {
            if visible
                && (self.revoked || !self.bound || !matches!(self.close, EditorCloseState::Open))
            {
                return Err("editor cannot show before binding or while closing".into());
            }
            self.entity
                .as_ref()
                .ok_or("editor controller closed")?
                .read(cx)
                .set_visible(visible)?;
            let mut actual = BOOL::default();
            unsafe {
                self.controller
                    .as_ref()
                    .ok_or("editor controller closed")?
                    .IsVisible(&mut actual)?;
            }
            if actual.as_bool() != visible {
                return Err("editor native visibility readback mismatch".into());
            }
            Ok(())
        }
        pub fn focus(&self, cx: &App) -> Result<(), Error> {
            if self.revoked || !self.bound || !matches!(self.close, EditorCloseState::Open) {
                return Err("editor focus unavailable".into());
            }
            self.entity
                .as_ref()
                .ok_or("editor closed")?
                .read(cx)
                .raw()
                .focus()?;
            Ok(())
        }
        pub fn close_state(&self) -> EditorCloseState {
            self.close.clone()
        }
        /// Failure-only allowlisted evidence; never polls or advances cleanup.
        pub(crate) fn golden_close_failure(
            &self,
            ticket: u64,
            log: &mut super::close_diagnostic::CloseFailureLog,
        ) -> Option<String> {
            use super::close_diagnostic::{CloseEvidence, LocalEvidence, LocalState};
            if !crate::native_work_golden::enabled() {
                return None;
            }
            let EditorCloseState::Blocked(reason) = &self.close else {
                return None;
            };
            let local = self.initialization_lease.snapshot();
            let state = match self.initialization_lease.cleanup_state() {
                CleanupState::Pending => LocalState::Pending,
                CleanupState::Settled => LocalState::Settled,
                CleanupState::Unknown => LocalState::Unknown,
            };
            let record = log.record(
                ticket,
                reason,
                self.browser.close_evidence(),
                LocalEvidence {
                    state,
                    settled: local.locally_settled,
                    pending_callbacks: local.pending_callbacks as usize,
                    abandoned_callbacks: local.abandoned_callbacks as usize,
                    controller_owners: local.controller_owners as usize,
                    child_retained: local.child_hwnd.is_some(),
                    future_dropped: local.future_dropped,
                    close_hresult: local.controller_close_hresult,
                    destroy_hresult: local.child_destroy_hresult,
                },
                CloseEvidence {
                    native_teardown_started: self.native_teardown_started,
                    revoke_confirmed: self.revoke_confirmed,
                    final_lifecycle_verified: self.golden_closed_lifecycle.is_some(),
                    saved_revision: self
                        .golden_closed_lifecycle
                        .as_ref()
                        .and_then(|v| v["savedRevision"].as_u64()),
                    saved_sequence: self
                        .golden_closed_lifecycle
                        .as_ref()
                        .and_then(|v| v["savedSequence"].as_u64()),
                    document_revision: self.last_revision,
                    pending: self.pending.len(),
                    queued: self.queued.len(),
                },
            )?;
            let record = super::close_observation::append_failure_timing(
                record,
                self.browser.bind_failure_observation(ticket),
            );
            Some(match self.close_deadline {
                Some(deadline) => deadline.append_diagnostic(record),
                None => record,
            })
        }
        pub fn request_close(&mut self, cx: &App) -> Result<(), Error> {
            if !matches!(self.close, EditorCloseState::Open) {
                return Err("editor close already pending or blocked".into());
            }
            if self.measurement_failed && self.measurement_focus.is_some() {
                self.poll_continuation(cx);
                self.continuation
                    .drain_failed_focus(&mut self.measurement_focus);
            }
            let source_settled = self
                .golden_observer_pump
                .as_ref()
                .is_none_or(|p| p.settled());
            let callback_settled = self.continuation.lease.can_close()
                && self.measurement_focus.is_none()
                && self.continuation.value.is_none();
            if measurement_failed_retirable(
                self.measurement_failed,
                callback_settled,
                source_settled,
                self.continuation.lease.unknown,
            ) {
                self.measurement_focus = None;
                self.measurement_mutation = None;
                self.measurement_input_value = None;
            }
            if !self.continuation.lease.can_close()
                || self.measurement_focus.is_some()
                || self.measurement_mutation.is_some()
                || self.measurement_open.is_some()
                || self.measurement_input_value.is_some()
                || self
                    .golden_observer_pump
                    .as_ref()
                    .is_some_and(|pump| !pump.settled())
            {
                return Err("fixed editor callback is pending or unknown".into());
            }
            let source = self.source().ok_or("editor not bound")?;
            // One whole-close deadline starts here, before any callback-capable
            // native hide or host submission. Commit it only on admitted Pending.
            let close_deadline =
                super::close_deadline::CloseDeadline::ordinary(self.browser.clock_ms());
            // Cancel media fetching even while the source actor is occupied.
            if self.spec.profile.ordinary(){self.service.cancel_media();}
            // Hide before issuing the ticket: no new native input can race the proof.
            self.set_visible(false, cx)?;
            if self.spec.profile.ordinary() {
                if let Some(policy) = self.resources.borrow_mut().as_mut() {
                    policy.clear_ordinary();
                }
            }
            if self.spec.profile.read_only() {
                self.close_deadline=Some(close_deadline);self.close=EditorCloseState::Pending;
                self.revoked=true;self.bound=false;self.queued.clear();
                if let Some(bridge)=&self.bridge {bridge.revoke();}
                self.queue_revoke();return Ok(());
            }
            let ticket = self.service.submit(EditorOperation::FlushBegin {
                source: CallbackSource::from(&source),
                timeout_ms: 30000,
            })?;
            self.pending.insert(ticket.id, Pending::FlushBegin);
            self.close_deadline = Some(close_deadline);
            self.close = EditorCloseState::Pending;
            Ok(())
        }
        pub fn snapshot(&self) -> Value {
            let mut visible = BOOL::default();
            let readback = self
                .controller
                .as_ref()
                .is_some_and(|c| unsafe { c.IsVisible(&mut visible).is_ok() });
            let policy=self.controller.as_ref().and_then(|controller| unsafe {
                (||->windows::core::Result<Value>{
                    let view=controller.CoreWebView2()?;let settings=view.Settings()?;
                    let mut messages=BOOL::default();let mut hosts=BOOL::default();
                    settings.IsWebMessageEnabled(&mut messages)?;settings.AreHostObjectsAllowed(&mut hosts)?;
                    let mut url=PWSTR::null();view.Source(&mut url)?;
                    Ok(json!({"webMessagesEnabled":messages.as_bool(),"hostObjectsAllowed":hosts.as_bool(),"sourceIsCanonical":take_pwstr(url)==EDITOR_DOCUMENT_URL}))
                })().ok()
            });
            json!({"generation":self.spec.generation,"viewId":self.spec.view_id,"itemId":self.spec.item_id,"partition":self.spec.storage.partition,"parentPid":std::process::id(),"browserPid":self.browser_pid,"browserTermination":self.browser.snapshot(),"parentHwnd":self.parent_hwnd,"nativeVisible":readback.then(||visible.as_bool()),"bound":self.bound,"revoked":self.revoked,"ownerRevokeConfirmed":self.revoke_confirmed,"navigationEpoch":self.source().map(|s|s.navigation_epoch),"documentRevision":self.last_revision,"pending":self.pending.len(),"queued":self.queued.len(),"close":format!("{:?}",self.close),"ordinaryCloseRequestStartedMs":self.close_deadline.map(|d|d.request_started_ms),"ordinaryCloseDeadlineMs":self.close_deadline.map(|d|d.deadline_ms),"nativePolicy":policy,"evidence":{"resourceDenied":self.evidence.resource_denied.load(Ordering::Relaxed),"frameDenied":self.evidence.frame_denied.load(Ordering::Relaxed),"popupDenied":self.evidence.popup_denied.load(Ordering::Relaxed),"downloadDenied":self.evidence.download_denied.load(Ordering::Relaxed),"permissionDenied":self.evidence.permission_denied.load(Ordering::Relaxed),"bridgeDenied":self.evidence.bridge_denied.load(Ordering::Relaxed),"bundledResponses":self.evidence.bundled_responses.load(Ordering::Relaxed),"requests":self.evidence.requests.load(Ordering::Relaxed),"replies":self.evidence.replies.load(Ordering::Relaxed)}})
        }
        fn close_deadline_expired(&mut self, cx: &App) -> bool {
            super::close_deadline::dispatch_close_deadline(
                matches!(self.close, EditorCloseState::Pending),
                self.close_deadline,
                self.browser.clock_ms(),
                || {
                    self.browser.expire_close_deadline();
                    self.fence("Native editor ordinary close deadline expired.", cx);
                },
            )
        }
        fn fence(&mut self, message: &str, cx: &App) {
            if self.spec.profile.ordinary() {self.service.cancel_media();}
            if self.spec.profile.ordinary() {
                if let Some(policy) = self.resources.borrow_mut().as_mut() {
                    policy.clear_ordinary();
                }
            }
            if !matches!(self.close, EditorCloseState::Confirmed) {
                self.close = EditorCloseState::Blocked(message.into());
            }
            self.revoked = true;
            self.bound = false;
            self.queued.clear();
            if let Some(bridge) = &self.bridge {
                bridge.revoke();
            }
            let _ = self.set_visible(false, cx);
            self.queue_revoke();
        }
        fn queue_revoke(&mut self) {
            if !self.revoke_queued {
                if let Ok(ticket) = self.service.submit(EditorOperation::Revoke {
                    view_id: self.spec.view_id.clone(),
                }) {
                    self.revoke_queued = true;
                    self.pending.insert(ticket.id, Pending::Revoke);
                }
            }
        }
        fn registration(&mut self, value: Value, cx: &App) -> Result<(), Error> {
            let mut binding = value["binding"].clone();
            let kind = binding["kind"].as_str().ok_or("editor kind absent")?;
            if self.spec.profile.ordinary() {
                let methods = if self.spec.profile.read_only() { json!(["work.document.read","work.document.readChunk"]) } else { json!(super::ORDINARY_EDIT_METHODS) };
                if self.spec.profile.ordinary_kind()!=Some(kind) || binding["methods"]!=methods || binding["commands"]!=json!([])
                    || value.as_object().is_none_or(|o|o.len()!=1)
                    || (self.spec.profile.read_only() && binding["presentation"]!="read-only")
                    || (!self.spec.profile.read_only() && binding.get("presentation").is_some()) {
                    return Err("ordinary editor grant denied".into());
                }
            }
            if !["design", "image", "slides", "document", "video", "motion"].contains(&kind) {
                return Err("editor kind denied".into());
            }
            binding
                .as_object_mut()
                .ok_or("invalid native editor binding")?
                .remove("kind");
            if self.spec.profile.read_only(){binding.as_object_mut().ok_or("invalid binding")?.remove("presentation");}
            let cap: EditorCapability = serde_json::from_value(binding)?;
            cap.validate()?;
            if cap.generation != self.spec.generation
                || cap.view_id != self.spec.view_id
                || cap.item_id != self.spec.item_id
                || cap.navigation_epoch != 1
            {
                return Err("editor registration identity changed".into());
            }
            if self.spec.profile.ordinary() {
                *self.resources.borrow_mut()=Some(ResourcePolicy{transport:None,ordinary_assets:BTreeMap::new(),ordinary_media:None,csp:CSP.replace("media-src ","media-src 'self' ").replace("connect-src 'none'","connect-src 'self'")});
            } else {
                let transport=&value["assetTransport"];
                let transport=EditorAssetTransport::validate(transport["origin"].as_str().ok_or("missing asset origin")?,transport["header"].as_str().ok_or("missing asset header")?,transport["secret"].as_str().ok_or("missing native asset proof")?)?;
                let csp=transport.csp();
                if value["contentSecurityPolicy"].as_str()!=Some(csp.as_str()){return Err("editor CSP differs from its fixed resource policy".into());}
                self.bridge.as_mut().ok_or("editor bridge closed")?.install_asset_transport(&transport.origin,&transport.secret)?;
                *self.resources.borrow_mut()=Some(ResourcePolicy{transport:Some(transport),ordinary_assets:BTreeMap::new(),ordinary_media:None,csp});
            }
            self.binding = Some(value["binding"].clone());
            self.capability = Some(cap);
            self.entity
                .as_ref()
                .ok_or("editor closed")?
                .read(cx)
                .raw()
                .load_url(EDITOR_DOCUMENT_URL)?;
            Ok(())
        }
        /// Call from the UI owner's existing timer. No blocking pipe IO or host
        /// callbacks occur here, and native callbacks only queue bounded data.
        pub fn poll(&mut self, cx: &App) {
            let followup = self.browser.observe_failed_runtime_tick(
                self.native_teardown_started,
                matches!(self.close, EditorCloseState::Blocked(_)),
                self.initialization_lease.cleanup_state(),
            );
            if let Some(value) = followup {
                eprintln!(
                    "native-editor-close-followup {}",
                    super::close_observation::format_followup(value)
                );
            }
            if self.close_deadline_expired(cx) {
                return;
            }
            // Keep the observer above alive after failure, but never run another
            // acceptance poll or accept a retained late host receipt.
            if matches!(self.close, EditorCloseState::Blocked(_)) {
                return;
            }
            if !self.native_teardown_started
                && self.browser.poll(CleanupState::Pending) == CleanupState::Unknown
            {
                self.fence("Native editor browser termination is unconfirmed.", cx);
            }
            self.poll_continuation(cx);
            if self.overflow.replace(false) {
                self.fence("Native editor callback capacity exhausted.", cx);
            }
            let events: Vec<_> = self.events.borrow_mut().drain(..).collect();
            for event in events {
                match event {
                    RuntimeEvent::Ready { navigation_epoch } => {
                        if self.revoked || navigation_epoch != 1 || self.capability.is_none() {
                            self.fence(
                                "Native editor navigation was not the provisioned document.",
                                cx,
                            );
                            continue;
                        }
                        let result = self
                            .bridge
                            .as_ref()
                            .ok_or("editor bridge closed".to_owned())
                            .and_then(|bridge| {
                                bridge
                                    .activate(
                                        self.capability
                                            .as_ref()
                                            .expect("checked capability")
                                            .clone(),
                                    )
                                    .and_then(|_| {
                                        bridge.post_binding(
                                            self.binding.as_ref().expect("registered binding"),
                                        )
                                    })
                            });
                        if result.is_ok() {
                            self.bound = true
                        } else {
                            self.fence("Native editor binding failed.", cx)
                        }
                    }
                    RuntimeEvent::Revoked { navigation_epoch } => {
                        if navigation_epoch > 0 && !self.revoked {
                            self.fence("Native editor authority was revoked; retained drafts require a fresh view.",cx)
                        }
                    }
                    RuntimeEvent::Request(request) => {
                        if !self.revoked {
                            increment(&self.evidence.requests);
                            self.queued.push_back(request);
                        }
                    }
                    RuntimeEvent::Denied => {
                        increment(&self.evidence.bridge_denied);
                    }
                }
            }
            for event in self.service.poll() {
                // A poll can span the boundary while servicing earlier work.
                // Reject late close receipts before they advance another phase.
                if self.close_deadline_expired(cx)
                    || matches!(self.close, EditorCloseState::Blocked(_))
                {
                    return;
                }
                let event = if let Some(pump) = &self.golden_observer_pump {
                    let current = if self.bound && !self.revoked {
                        self.source()
                            .filter(|source| {
                                source.top_frame
                                    && source.url == EDITOR_DOCUMENT_URL
                                    && source.generation == self.spec.generation
                                    && source.view_id == self.spec.view_id
                            })
                            .map(|source| crate::native_work_golden_observer::ObserverScope {
                                generation: source.generation,
                                view_id: source.view_id,
                                epoch: source.navigation_epoch,
                            })
                    } else {
                        None
                    };
                    match pump.route(event, current) {
                        Ok(Some(event)) => event,
                        Ok(None) => continue,
                        Err(_) => {
                            self.fence("Golden observer receipt is stale or unknown.", cx);
                            continue;
                        }
                    }
                } else {
                    event
                };
                let ServiceEvent::Completed { ticket, result } = event;
                let Some(pending) = self.pending.remove(&ticket.id) else {
                    self.fence("Unexpected editor receipt.", cx);
                    continue;
                };
                if ticket.generation != self.spec.generation {
                    self.fence("Stale editor host generation.", cx);
                    continue;
                }
                if let Err(error) = self.complete(pending, result, cx) {
                    self.fence(&error.to_string(), cx);
                }
            }
            if self.close_deadline_expired(cx) || matches!(self.close, EditorCloseState::Blocked(_))
            {
                return;
            }
            if !self.revoked && matches!(self.close, EditorCloseState::Pending) {
                let pending_page = self
                    .pending
                    .values()
                    .filter(|p| matches!(p, Pending::Request { .. }))
                    .count();
                match self.close_proof.ready(
                    self.last_revision,
                    pending_page
                        + usize::from(self.continuation.lease.pending())
                        + usize::from(
                            self.golden_observer_pump
                                .as_ref()
                                .is_some_and(|pump| pump.pending()),
                        ),
                    self.queued.len(),
                ) {
                    Ok(true)
                        if !self
                            .pending
                            .values()
                            .any(|p| matches!(p, Pending::CloseState)) =>
                    {
                        if self.source().is_none() {
                            self.fence("Editor source was revoked during close.", cx);
                        } else {
                            let source = self.source().expect("checked current source");
                            match self.service.submit(EditorOperation::Lifecycle {
                                source: CallbackSource::from(&source),
                            }) {
                                Ok(ticket) => {
                                    self.pending.insert(ticket.id, Pending::CloseState);
                                }
                                Err(_) => self.fence(
                                    "Shared host rejected final editor lifecycle verification.",
                                    cx,
                                ),
                            }
                        }
                    }
                    Ok(_) => {}
                    Err(error) => self.fence(&error, cx),
                }
            }
            if self.revoke_confirmed
                && matches!(self.close, EditorCloseState::Pending)
                && self.pending.is_empty()
                && self.queued.is_empty()
                && !self.continuation.lease.pending()
                && self
                    .golden_observer_pump
                    .as_ref()
                    .is_none_or(|pump| pump.settled())
            {
                if !self.native_teardown_started {
                    match self.close_controller(cx) {
                        Ok(()) => self.native_teardown_started = true,
                        Err(error) => self.close = EditorCloseState::Blocked(error.to_string()),
                    }
                }
                if self.native_teardown_started {
                    match self.browser.poll(self.initialization_lease.cleanup_state()) {
                        CleanupState::Settled => self.close = EditorCloseState::Confirmed,
                        CleanupState::Unknown => {
                            self.close = EditorCloseState::Blocked(
                                "Native editor cleanup is unconfirmed.".into(),
                            )
                        }
                        CleanupState::Pending => {}
                    }
                }
            }
            if self.revoked {
                self.queue_revoke();
                return;
            }
            if !self
                .pending
                .values()
                .any(|p| matches!(p, Pending::Request { .. }))
            {
                if let Some(request) = self.queued.pop_front() {
                    if !self.current(&request.source) {
                        self.fence("Queued editor source is no longer current.", cx);
                        return;
                    }
                    let source = request.source.clone();
                    let request_id = request.request_id.clone();
                    let method = request.method.clone();
                    match request.dispatch(&self.service) {
                        Ok(ticket) => {
                            self.pending.insert(
                                ticket.id,
                                Pending::Request {
                                    source,
                                    request_id,
                                    method,
                                },
                            );
                        }
                        Err(_) => {
                            self.fence("Shared host rejected the queued editor operation.", cx)
                        }
                    }
                }
            }
        }
        fn complete(
            &mut self,
            pending: Pending,
            result: Result<Value, EditorServiceError>,
            cx: &App,
        ) -> Result<(), Error> {
            match pending {
                Pending::Register => {
                    if self.revoked {
                        self.queue_revoke();
                        return Ok(());
                    }
                    self.registration(result?, cx)?;
                }
                Pending::Request {
                    source,
                    request_id,
                    method,
                } => {
                    if !self.current(&source) {
                        return Ok(());
                    }
                    let value = match &result {
                        Ok(value) => {
                            json!({"type":"editor.reply","requestId":request_id,"result":value["reply"]})
                        }
                        Err(error) => {
                            json!({"type":"editor.reply","requestId":request_id,"error":{"code":error.code(),"message":error.to_string()}})
                        }
                    };
                    self.bridge
                        .as_ref()
                        .ok_or("editor bridge closed")?
                        .reply(&request_id, &value)?;
                    increment(&self.evidence.replies);
                    if let Ok(value) = result {
                        let reply = &value["reply"];
                        let revision = reply["document"]["revision"]
                            .as_u64()
                            .or_else(|| reply["revision"].as_u64());
                        let complete_document = matches!(
                            method.as_str(),
                            "work.document.read"
                                | "work.document.commit"
                                | "work.document.transfer.commit"
                        ) || method == "work.document.readChunk"
                            && reply.get("nextCursor") == Some(&Value::Null);
                        // A chunked read carries a revision before its document is
                        // complete. Publish once, after its final chunk, so the
                        // page cannot receive duplicate mappings while loading.
                        let complete_document = complete_document
                            && (!self.spec.profile.ordinary()
                                || method != "work.document.read"
                                || reply.get("document").is_some_and(Value::is_object));
                        if complete_document {
                            if let Some(revision) = revision {
                                if self.spec.profile.ordinary() && self.last_revision.is_some_and(|old| old != revision) {
                                    if let Some(policy)=self.resources.borrow_mut().as_mut(){policy.clear_ordinary();}
                                }
                                self.last_revision = Some(revision);
                                if let Ok(ticket) = self.service.submit(EditorOperation::Assets {
                                    source: CallbackSource::from(&source),
                                    document_revision: revision,
                                }) {
                                    self.pending.insert(ticket.id, Pending::Assets { source, revision });
                                }
                            }
                        }
                    }
                }
                Pending::Assets { source, revision } => {
                    if self.current(&source) && self.last_revision == Some(revision)
                        && (!self.spec.profile.ordinary() || matches!(self.close, EditorCloseState::Open)) {
                        if self.spec.profile.ordinary() {
                            let (assets, mut mapping) = ordinary_editor_assets(
                                &result?, &source, &self.spec.item_id, revision, self.spec.profile.ordinary_kind()==Some("video"),
                            )?;
                            let mut policy = self.resources.borrow_mut();
                            let current = policy.as_mut().ok_or("editor resource policy missing")?;
                            if current.transport.is_some() {
                                return Err("ordinary editor transport changed".into());
                            }
                            current.ordinary_assets = assets;
                            current.ordinary_media = None;
                            if let Some(media)=self.service.take_media(revision){
                                let url=format!("{EDITOR_ORIGIN}/ordinary-assets/{}",media.hash);
                                mapping["assets"].as_array_mut().ok_or("invalid asset mapping")?.push(json!({"assetId":media.asset_id,"url":url}));
                                current.ordinary_media=Some(media);
                            }
                            drop(policy);
                            self.bridge.as_ref().ok_or("editor bridge closed")?.post_assets(&mapping)?;
                        } else if let Ok(mapping) = result {
                            self.bridge.as_ref().ok_or("editor bridge closed")?.post_assets(&mapping)?;
                        }
                    }
                }
                Pending::FlushBegin => {
                    let value = result?;
                    let flush_id = value["flushId"]
                        .as_str()
                        .ok_or("invalid native flush ticket")?;
                    let source = self.source().ok_or("editor revoked during close")?;
                    self.bridge
                        .as_ref()
                        .ok_or("editor bridge closed")?
                        .post_flush(flush_id)?;
                    let ticket = self.service.submit(EditorOperation::FlushAwait {
                        source: CallbackSource::from(&source),
                        flush_id: flush_id.into(),
                    })?;
                    self.pending.insert(ticket.id, Pending::FlushAwait);
                }
                Pending::FlushAwait => {
                    let value = result?;
                    self.close_proof.record(&value)?;
                }
                Pending::CloseState => {
                    let value = result?;
                    // A request admitted while this read was pending needs a new
                    // lifecycle read after its actual receipt, never a stale proof.
                    if !self.queued.is_empty()
                        || self
                            .pending
                            .values()
                            .any(|p| matches!(p, Pending::Request { .. }))
                    {
                        return Ok(());
                    }
                    self.close_proof.verify_lifecycle(&value)?;
                    if self.source().is_none() {
                        return Err(
                            "Editor source revoked during final lifecycle verification.".into()
                        );
                    }
                    self.golden_closed_lifecycle = Some(value);
                    if self.spec.profile.ordinary() {
                        if let Some(policy) = self.resources.borrow_mut().as_mut() {
                            policy.clear_ordinary();
                        }
                    }
                    self.revoked = true;
                    self.bound = false;
                    if let Some(bridge) = &self.bridge {
                        bridge.revoke();
                    }
                    self.queue_revoke();
                }
                Pending::Revoke => {
                    let value = result?;
                    if value["revoked"] != true {
                        return Err("Editor revoke was not confirmed.".into());
                    }
                    self.revoke_confirmed = true;
                }
            }
            Ok(())
        }
        fn close_controller(&mut self, cx: &App) -> Result<(), Error> {
            if self.close_deadline_expired(cx) {
                return Err("Native editor ordinary close deadline expired.".into());
            }
            let deadline = self
                .close_deadline
                .ok_or("Editor close deadline is absent.")?;
            self.set_visible(false, cx)?;
            if !self
                .browser
                .begin_close_before(deadline, self.initialization_lease.cleanup_state())
            {
                return Err("Native editor cleanup admission is unconfirmed.".into());
            }
            drop(self.bridge.take());
            drop(self.guards.take());
            // The Wry native owner performs the single explicit Close and records
            // its result before releasing the exact child. Extra COM/entity/frame
            // references cannot be mistaken for a native cleanup receipt.
            self.initialization_lease.cancel();
            drop(self.controller.take());
            drop(self.entity.take());
            Ok(())
        }
    }
    impl Drop for OwnedEditorRuntime {
        fn drop(&mut self) {
            if self.close != EditorCloseState::Confirmed {
                self.browser.abandon();
            }
            if let Some(pump) = &self.golden_observer_pump {
                pump.owner_closed();
            }
            if let Some(bridge) = &self.bridge {
                bridge.revoke();
            }
            if !self.revoke_queued {
                let _ = self.service.submit(EditorOperation::Revoke {
                    view_id: self.spec.view_id.clone(),
                });
            }
            drop(self.bridge.take());
            drop(self.guards.take());
            self.initialization_lease.cancel();
            drop(self.controller.take());
            drop(self.entity.take());
        }
    }
    #[cfg(test)]
    mod measurement_mutation_observer_tests {
        #[::core::prelude::v1::test]
        fn mixed_editor_failed_pending_focus_drains_only_its_settled_callback_for_close() {
            use super::{ContinuationProbe, MeasurementFocusCallback};
            let mut probe = ContinuationProbe::default();
            let serial = probe.lease.reserve("view", 1, 0).unwrap();
            probe.lease.admitted(serial).unwrap();
            let mut focus = Some(MeasurementFocusCallback {
                action_id: "action".into(),
                view_id: "view".into(),
                epoch: 1,
                input_serial: 2,
                stage: "L1",
                callback_sequence: serial,
                paint_serial: 7,
            });
            // Failure is latched while the native callback remains pending.
            probe.drain_failed_focus(&mut focus);
            assert!(focus.is_some());
            assert!(!probe.lease.can_close());
            // The actual shared callback lease accepts its exact controlled completion.
            probe.lease.accept(serial, "view", 1, 1).unwrap();
            probe.value_sequence = Some(serial);
            probe.value = Some(Ok(serde_json::json!({"actionId":"action"})));
            probe.drain_failed_focus(&mut focus);
            assert!(
                focus.is_none(),
                "settled callback must be retired without resuming the action"
            );
            assert!(probe.value.is_none());
            assert!(probe.value_sequence.is_none());
            assert!(probe.lease.can_close());

            let mut unknown = ContinuationProbe::default();
            let serial = unknown.lease.reserve("view", 1, 0).unwrap();
            unknown.lease.admitted(serial).unwrap();
            let mut focus = Some(MeasurementFocusCallback {
                action_id: "action".into(),
                view_id: "view".into(),
                epoch: 1,
                input_serial: 2,
                stage: "L2",
                callback_sequence: serial,
                paint_serial: 7,
            });
            unknown.lease.mark_unknown();
            unknown.drain_failed_focus(&mut focus);
            assert!(focus.is_some());
            assert!(!unknown.lease.can_close());

            let mut foreign = ContinuationProbe::default();
            let serial = foreign.lease.reserve("view", 1, 0).unwrap();
            foreign.lease.admitted(serial).unwrap();
            foreign.lease.accept(serial, "view", 1, 1).unwrap();
            foreign.value_sequence = Some(serial + 1);
            foreign.value = Some(Ok(serde_json::json!({})));
            let mut focus = Some(MeasurementFocusCallback {
                action_id: "action".into(),
                view_id: "view".into(),
                epoch: 1,
                input_serial: 2,
                stage: "L1",
                callback_sequence: serial,
                paint_serial: 7,
            });
            foreign.drain_failed_focus(&mut focus);
            assert!(foreign.lease.unknown);
            assert!(focus.is_some());
            assert!(!foreign.lease.can_close());
        }
        #[::core::prelude::v1::test]
        fn mixed_editor_dispatch_failure_retains_pending_then_drains_exact_settled_focus() {
            use super::{ContinuationProbe, MeasurementFocusCallback};
            let mut failed = false;
            let mut probe = ContinuationProbe::default();
            let serial = probe.lease.reserve("view", 1, 0).unwrap();
            probe.lease.admitted(serial).unwrap();
            let mut focus = Some(MeasurementFocusCallback {
                action_id: "action".into(),
                view_id: "view".into(),
                epoch: 1,
                input_serial: 2,
                stage: "L1",
                callback_sequence: serial,
                paint_serial: 7,
            });
            super::note_measurement_dispatch_failure(&mut failed);
            assert!(
                failed,
                "dispatcher failure must reach actual owner close state"
            );
            assert!(!super::measurement_failed_retirable(
                failed,
                probe.lease.can_close(),
                true,
                probe.lease.unknown
            ));
            probe.lease.accept(serial, "view", 1, 1).unwrap();
            probe.value_sequence = Some(serial);
            probe.value = Some(Ok(serde_json::json!({})));
            probe.drain_failed_focus(&mut focus);
            assert!(focus.is_none());
            assert!(super::measurement_failed_retirable(
                failed,
                probe.lease.can_close(),
                true,
                probe.lease.unknown
            ));
            probe.lease.mark_unknown();
            assert!(!super::measurement_failed_retirable(
                failed,
                probe.lease.can_close(),
                true,
                probe.lease.unknown
            ));
        }
        #[::core::prelude::v1::test]
        fn mixed_editor_focus_l1_l2_reject_stale_paint_witness_and_requery() {
            for stage in ["L1", "L2"] {
                assert!(
                    super::measurement_focus_paint_matches(7, 7),
                    "{stage} same paint is current"
                );
                assert!(
                    !super::measurement_focus_paint_matches(7, 8),
                    "{stage} old query must be reissued for newer paint"
                );
            }
        }
        #[::core::prelude::v1::test]
        fn mixed_editor_focus_callback_slot_excludes_all_other_consumers_until_drained() {
            use super::MeasurementSlotConsumer as Consumer;
            for consumer in [Consumer::Measurement, Consumer::Legacy, Consumer::Golden] {
                assert!(!super::measurement_slot_available(true, consumer));
                assert!(super::measurement_slot_available(false, consumer));
            }
        }
        #[::core::prelude::v1::test]
        fn mixed_editor_settled_known_failure_can_retire_but_unsettled_or_unknown_cannot() {
            assert!(super::measurement_failed_retirable(true, true, true, false));
            assert!(!super::measurement_failed_retirable(
                false, true, true, false
            ));
            assert!(!super::measurement_failed_retirable(
                true, false, true, false
            ));
            assert!(!super::measurement_failed_retirable(
                true, true, false, false
            ));
            assert!(!super::measurement_failed_retirable(true, true, true, true));
        }
        #[::core::prelude::v1::test]
        fn mixed_editor_command_callback_paint_disallows_stale_consumed_evidence() {
            assert!(super::measurement_trusted_command_paint_check(7, 7, true).unwrap());
            assert!(!super::measurement_trusted_command_paint_check(7, 8, false).unwrap(), "unconsumed stale arm may be queried again");
            assert!(super::measurement_trusted_command_paint_check(7, 8, true).is_err(), "consumed trusted evidence cannot be replayed after repaint");
        }        #[::core::prelude::v1::test]
        fn mixed_editor_owner_child_focus_accepts_fresh_matching_visible_editable_child() {
            let fresh = serde_json::json!({"actionId":"action", "viewId":"view", "epoch":1, "inputSerial":2, "currentElement":true, "focused":true, "visible":true, "editable":true});
            assert!(super::measurement_child_focus_check(
                "action",
                "view",
                1,
                2,
                "L1",
                Some(&fresh)
            )
            .is_ok());
        }
        #[::core::prelude::v1::test]
        fn mixed_editor_owner_l1_rejects_focus_loss_after_callback_before_new_paint() {
            let fresh = serde_json::json!({"actionId":"action", "viewId":"view", "epoch":1, "inputSerial":2, "currentElement":true, "focused":false, "visible":true, "editable":true});
            assert!(super::measurement_child_focus_check(
                "action",
                "view",
                1,
                2,
                "L1",
                Some(&fresh)
            )
            .is_err());
        }
        #[::core::prelude::v1::test]
        fn mixed_editor_owner_l2_rejects_replaced_or_disabled_child_after_l1() {
            for fresh in [
                serde_json::json!({"actionId":"action", "viewId":"view", "epoch":1, "inputSerial":2, "currentElement":false, "focused":true, "visible":true, "editable":true}),
                serde_json::json!({"actionId":"action", "viewId":"view", "epoch":1, "inputSerial":2, "currentElement":true, "focused":true, "visible":true, "editable":false}),
            ] {
                assert!(super::measurement_child_focus_check(
                    "action",
                    "view",
                    1,
                    2,
                    "L2",
                    Some(&fresh)
                )
                .is_err());
            }
        }
        #[::core::prelude::v1::test]
        fn mixed_editor_owner_child_focus_rejects_missing_or_foreign_fresh_callback() {
            assert!(
                super::measurement_child_focus_check("action", "view", 1, 2, "L1", None).is_err()
            );
            let foreign = serde_json::json!({"actionId":"old", "viewId":"view", "epoch":1, "inputSerial":2, "currentElement":true, "focused":true, "visible":true, "editable":true});
            assert!(super::measurement_child_focus_check(
                "action",
                "view",
                1,
                2,
                "L1",
                Some(&foreign)
            )
            .is_err());
        }
        use super::*;
        fn source(epoch: u64) -> EditorSource {
            EditorSource {
                generation: "generation".into(),
                view_id: "editor-view".into(),
                navigation_epoch: epoch,
                url: EDITOR_DOCUMENT_URL.into(),
                top_frame: true,
            }
        }
        #[::core::prelude::v1::test]
        fn mixed_editor_owner_observer_starts_only_after_exact_command_and_rejects_late_navigation()
        {
            let action = "mixed-edit-personal120-3";
            let command =
                crate::continuation_measurement_editor_proof::EditorCommandProof::test_mint(
                    action.into(),
                    7,
                );
            let gate = EditorMutationObserverGate::start(action, source(1), &command)
                .expect("exact admitted callback starts the owner observer");
            assert!(
                gate.finish(action, &source(2)).is_err(),
                "late completion after navigation cannot be accepted"
            );
        }
        #[::core::prelude::v1::test]
        fn mixed_editor_owner_observer_rejects_stale_command_before_start() {
            let command =
                crate::continuation_measurement_editor_proof::EditorCommandProof::test_mint(
                    "old-action".into(),
                    7,
                );
            assert!(
                EditorMutationObserverGate::start("current-action", source(1), &command).is_err()
            );
            let missing =
                crate::continuation_measurement_editor_proof::EditorCommandProof::test_mint(
                    "current-action".into(),
                    0,
                );
            assert!(
                EditorMutationObserverGate::start("current-action", source(1), &missing).is_err()
            );
        }
        #[::core::prelude::v1::test]
        fn mixed_editor_owner_overflow_preserves_callback_ownership_and_fences_replay() {
            let mut lease = ContinuationCallbackLease::default();
            let sequence = lease.reserve("editor-view", 1, 0).unwrap();
            lease.admitted(sequence).unwrap();
            lease.mark_unknown(); // exact overflow path used by poll_continuation
            assert!(!lease.can_close());
            assert!(lease.pending());
            assert!(lease.accept(sequence, "editor-view", 1, 1).is_err());
            assert!(lease.reserve("editor-view", 1, 2).is_err());
        }
        #[::core::prelude::v1::test]
        fn mixed_editor_owner_observer_rejects_foreign_generation_after_start() {
            let action = "mixed-edit-personal120-3";
            let command =
                crate::continuation_measurement_editor_proof::EditorCommandProof::test_mint(
                    action.into(),
                    7,
                );
            let gate = EditorMutationObserverGate::start(action, source(1), &command).unwrap();
            let mut foreign = source(1);
            foreign.generation = "other".into();
            assert!(gate.finish(action, &foreign).is_err());
        }
        #[::core::prelude::v1::test]
        fn mixed_editor_owner_observer_rejects_foreign_action_after_start() {
            let action = "mixed-edit-personal120-3";
            let command =
                crate::continuation_measurement_editor_proof::EditorCommandProof::test_mint(
                    action.into(),
                    7,
                );
            let gate = EditorMutationObserverGate::start(action, source(1), &command)
                .expect("exact admitted callback starts the owner observer");
            assert!(gate.finish("mixed-edit-personal120-4", &source(1)).is_err());
        }
    }
}
#[cfg(target_os = "windows")]
#[cfg_attr(test, allow(unused_imports))]
pub use native::{EditorCloseState, OwnedEditorRuntime, TrustedEditorSpec};
#[cfg(target_os = "windows")]
#[cfg_attr(test, allow(unused_imports))]
pub(crate) use native::{
    EditorInitialization, EditorInitializationPoll, MeasurementFailureCloseStatus,
    MeasurementMutationResult, MeasurementMutationTrigger,
};

#[cfg(all(test, target_os = "windows"))]
mod measurement_editor_open_tests {
    include!("measurement_editor_tests_first/measurement_editor_task6_tests.rs");
}
