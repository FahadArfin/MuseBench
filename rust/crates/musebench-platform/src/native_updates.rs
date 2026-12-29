//! Native release metadata, local feed checks, and verified fixture staging.
//! A digest or readiness observation is not an installer authorization: the
//! native portable has no configured release feed or publisher trust anchor.
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::Value;
use sha2::{Digest, Sha256, Sha512};
#[path = "native_update_journal.rs"]
pub mod journal;
#[cfg(windows)]
#[path = "native_update_rollback_windows.rs"]
mod rollback_windows;
#[cfg(windows)]
pub use rollback_windows::FixtureRollbackFiles;
#[cfg(windows)]
#[path = "native_update_stage_windows.rs"]
mod stage_windows;

/// Match the original restart blocker projection. This is passive evidence;
/// the actual owner must perform a fresh shutdown/cleanup check before handoff.
pub fn update_blocked(state: &Value) -> bool {
    fn truthy(v: &Value) -> bool {
        match v {
            Value::Null => false,
            Value::Bool(b) => *b,
            Value::Number(n) => n.as_f64().is_some_and(|x| x != 0.0),
            Value::String(s) => !s.is_empty(),
            _ => true,
        }
    }
    fn active(v: &Value) -> bool {
        matches!(
            v.as_str(),
            Some(
                "running"
                    | "starting"
                    | "submitting"
                    | "connecting"
                    | "checking-permissions"
                    | "recording"
                    | "transcribing"
                    | "listening"
                    | "stopping"
            )
        )
    }
    if !state.is_object() {
        return true;
    }
    let runtime = &state["runtime"];
    let task = &state["task"];
    truthy(&state["busy"])
        || active(&state["status"])
        || match &state["tasks"] {
            Value::Null => false,
            Value::Array(rows) => rows
                .iter()
                .any(|t| truthy(&t["runtimeBusy"]) || active(&t["runtimeStatus"])),
            _ => true,
        }
        || (!runtime.is_null()
            && (active(&runtime["status"])
                || truthy(&runtime["pending"])
                || truthy(&runtime["childrenBusy"])
                || truthy(&runtime["operationBusy"])
                || matches!(runtime["cleanup"].as_str(), Some("pending" | "unconfirmed"))))
        || (!task.is_null()
            && (task["check"]["status"] == "running"
                || task["validationRun"]["status"] == "running"
                || truthy(&task["goal"]["driver"]["armed"])))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rejected;

/// Failure of a disposable rollback operation. A failed durable fence requires
/// preserving the stage and inspecting its receipt and anchor before recovery.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RollbackFailure {
    Rejected,
    FencePersistenceFailed,
}
impl From<Rejected> for RollbackFailure {
    fn from(_: Rejected) -> Self { Self::Rejected }
}
impl std::fmt::Display for RollbackFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Rejected => f.write_str("Rollback operation rejected; inspect the staged receipt and observed layout."),
            Self::FencePersistenceFailed => f.write_str("Rollback stopped because the durable fence could not be confirmed. Preserve the stage and anchor, inspect their state, and do not retry effects automatically."),
        }
    }
}
impl std::error::Error for RollbackFailure {}


/// The ordinary portable has no native feed or pinned production signer.
/// Construction cannot select either one or grant download/install authority.
#[derive(Default)]
pub struct NativeUpdateOwner;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NativeUpdateStatus {
    NoConfiguredChannel,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NativeUpdateView {
    pub status: NativeUpdateStatus,
    pub percent: Option<u8>,
    pub work_active: bool,
}
impl NativeUpdateOwner {
    pub fn status(&self) -> NativeUpdateStatus {
        NativeUpdateStatus::NoConfiguredChannel
    }
    /// Passive presentation only; no status snapshot permits a handoff.
    pub fn view(&self, work_active: bool) -> NativeUpdateView {
        NativeUpdateView {
            status: self.status(),
            percent: None,
            work_active,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Identity {
    version: String,
    numbers: [u32; 3],
}
impl Identity {
    /// This identity is the separate experimental native application, never the
    /// stable Electron identity. It does not establish an installed app identity.
    pub fn experimental(version: &str) -> Result<Self, Rejected> {
        // Three decimal components of at most five bytes plus two separators.
        // Bound the split allocation before inspecting untrusted metadata.
        if version.len() > 17 {
            return Err(Rejected);
        }
        let mut numbers = [0; 3];
        let parts: Vec<_> = version.split('.').collect();
        if parts.len() != 3 {
            return Err(Rejected);
        }
        for (index, part) in parts.iter().enumerate() {
            if part.is_empty() || part.len() > 5 || !part.bytes().all(|c| c.is_ascii_digit()) {
                return Err(Rejected);
            }
            numbers[index] = part.parse().map_err(|_| Rejected)?;
        }
        Ok(Self {
            version: version.to_owned(),
            numbers,
        })
    }
    pub fn version(&self) -> &str {
        &self.version
    }
}

/// Streaming hash check. Input must come from an independently authenticated
/// original release/manifest; this type does not authenticate its caller.
pub struct Download {
    candidate: Identity,
    expected_bytes: u64,
    received: u64,
    expected_sha256: String,
    expected_sha512: Vec<u8>,
    sha256: Sha256,
    sha512: Sha512,
}
impl Download {
    pub fn new(
        current: &Identity,
        candidate: &Identity,
        name: &str,
        bytes: u64,
        sha256: &str,
        sha512: &str,
    ) -> Result<Self, Rejected> {
        if candidate.numbers <= current.numbers { return Err(Rejected); }
        Self::metadata(candidate, name, bytes, sha256, sha512)
    }

    fn metadata(candidate: &Identity, name: &str, bytes: u64, sha256: &str, sha512: &str) -> Result<Self, Rejected> {
        if name
                != format!(
                    "MuseBench-Native-Experimental-Setup-{}.exe",
                    candidate.version
                )
            || bytes == 0
            || bytes > u32::MAX as u64
            || sha256.len() != 64
            // Canonical padded base64 for a 64-byte digest is exactly 88 bytes.
            // Reject oversized metadata before the decoder allocates for it.
            || sha512.len() != 88
            || !sha256
                .bytes()
                .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
        {
            return Err(Rejected);
        }
        let expected_sha512 = STANDARD.decode(sha512).map_err(|_| Rejected)?;
        if expected_sha512.len() != 64 || STANDARD.encode(&expected_sha512) != sha512 {
            return Err(Rejected);
        }
        Ok(Self {
            candidate: candidate.clone(),
            expected_bytes: bytes,
            received: 0,
            expected_sha256: sha256.to_owned(),
            expected_sha512,
            sha256: Sha256::new(),
            sha512: Sha512::new(),
        })
    }
    pub fn push(&mut self, bytes: &[u8]) -> Result<u8, Rejected> {
        let total = self
            .received
            .checked_add(bytes.len() as u64)
            .ok_or(Rejected)?;
        if total > self.expected_bytes {
            return Err(Rejected);
        }
        self.sha256.update(bytes);
        self.sha512.update(bytes);
        self.received = total;
        Ok(((total * 100) / self.expected_bytes) as u8)
    }
    pub fn finish(self) -> Result<VerifiedDownload, Rejected> {
        if self.received != self.expected_bytes
            || format!("{:x}", self.sha256.finalize()) != self.expected_sha256
            || self.sha512.finalize().as_slice() != self.expected_sha512
        {
            return Err(Rejected);
        }
        Ok(VerifiedDownload {
            candidate: self.candidate,
            sha256: self.expected_sha256,
        })
    }
}
/// A hash observation only: does not authorize installation or hold a file.
pub struct VerifiedDownload {
    candidate: Identity,
    sha256: String,
}
impl VerifiedDownload {
    pub fn sha256(&self) -> &str {
        &self.sha256
    }
    pub fn version(&self) -> &str {
        self.candidate.version()
    }
    /// Passive status; actual shutdown and installer admission must recheck all
    /// owners and authenticated file identity at their own trust boundary.
    pub fn check_readiness(&self, states: &[Value]) -> Result<(), Rejected> {
        if states.is_empty() || states.len() > 64 || states.iter().any(update_blocked) {
            Err(Rejected)
        } else {
            Ok(())
        }
    }
}

/// Disposable-fixture staging only. The retained profile lease and stage owner
/// are rechecked; this is not an installed-profile or installer capability.
pub struct FixtureStaged {
    file: std::fs::File,
    path: std::path::PathBuf,
    verified: VerifiedDownload,
}
/// Passive snapshot metadata, never an install or rollback authorization.
pub struct FixtureRollbackReview {
    pub source_generation: String,
    pub snapshot_manifest_sha256: String,
    pub update_sha256: String,
    source_review: crate::storage::MigrationReview,
}
impl FixtureRollbackReview {
    pub fn source_observation(&self) -> &str {
        self.source_review.text()
    }
}
impl FixtureStaged {
    pub fn version(&self) -> &str {
        self.verified.version()
    }
    pub fn review_rollback(
        &self,
        lease: &crate::storage::ProfileLease,
        stage: &crate::storage::OwnedStagePath,
        snapshot: &crate::storage::ProfileSnapshotHost,
    ) -> Result<FixtureRollbackReview, Rejected> {
        self.verify(lease, stage)?;
        let (source_generation, snapshot_manifest_sha256) = snapshot
            .update_rollback_metadata(lease)
            .map_err(|_| Rejected)?;
        let source_review = snapshot.update_source_review(lease).map_err(|_| Rejected)?;
        self.verify(lease, stage)?;
        Ok(FixtureRollbackReview {
            source_generation,
            snapshot_manifest_sha256,
            update_sha256: self.verified.sha256.clone(),
            source_review,
        })
    }
    #[cfg(windows)]
    pub fn inspect_signature(
        &self,
        lease: &crate::storage::ProfileLease,
        stage: &crate::storage::OwnedStagePath,
    ) -> Result<SignatureObservation, Rejected> {
        self.verify(lease, stage)?;
        let result = inspect_signature(&self.file, &self.path);
        self.verify(lease, stage)?;
        result
    }
    /// Fixture comparison only. A future production channel must supply a
    /// compiled, authenticated publisher policy and timestamp verification.
    #[cfg(windows)]
    pub fn review_fixture_publisher(
        &self,
        lease: &crate::storage::ProfileLease,
        stage: &crate::storage::OwnedStagePath,
        publisher: &str,
        certificate_sha256: &str,
    ) -> Result<(), Rejected> {
        if publisher.is_empty()
            || publisher.len() > 2048
            || publisher.chars().any(char::is_control)
            || certificate_sha256.len() != 64
            || !certificate_sha256
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(Rejected);
        }
        let signed = self.inspect_signature(lease, stage)?;
        if signed.publisher != publisher || signed.certificate_sha256 != certificate_sha256 {
            return Err(Rejected);
        }
        Ok(())
    }
    pub fn verify(
        &self,
        lease: &crate::storage::ProfileLease,
        stage: &crate::storage::OwnedStagePath,
    ) -> Result<(), Rejected> {
        use std::io::{Read, Seek, SeekFrom};
        lease.verify_owned_stage(stage).map_err(|_| Rejected)?;
        if self.path != stage.directory().join("installer.exe") {
            return Err(Rejected);
        }
        let mut input = self.file.try_clone().map_err(|_| Rejected)?;
        input.seek(SeekFrom::Start(0)).map_err(|_| Rejected)?;
        let mut digest = Sha256::new();
        let mut buffer = [0u8; 65536];
        let mut total = 0u64;
        loop {
            let n = input.read(&mut buffer).map_err(|_| Rejected)?;
            if n == 0 {
                break;
            }
            total = total.checked_add(n as u64).ok_or(Rejected)?;
            if total > u32::MAX as u64 {
                return Err(Rejected);
            }
            digest.update(&buffer[..n]);
        }
        if format!("{:x}", digest.finalize()) != self.verified.sha256 {
            return Err(Rejected);
        }
        lease.verify_owned_stage(stage).map_err(|_| Rejected)
    }
}
pub fn stage_fixture(
    lease: &crate::storage::ProfileLease,
    stage: &crate::storage::OwnedStagePath,
    mut download: Download,
    input: &mut impl std::io::Read,
    mut progress: impl FnMut(u8),
) -> Result<FixtureStaged, Rejected> {
    use std::io::Write;
    if !matches!(
        lease.receipt().mode,
        crate::storage::LeaseMode::Write | crate::storage::LeaseMode::Snapshot
    ) {
        return Err(Rejected);
    }
    lease.verify_owned_stage(stage).map_err(|_| Rejected)?;
    #[cfg(not(windows))]
    let partial = stage.directory().join("installer.partial");
    let final_path = stage.directory().join("installer.exe");
    if std::fs::read_dir(stage.directory())
        .map_err(|_| Rejected)?
        .next()
        .is_some()
    {
        return Err(Rejected);
    }
    #[cfg(windows)]
    let mut file = stage_windows::create(stage.held_directory())?;
    #[cfg(not(windows))]
    let mut options = std::fs::OpenOptions::new();
    #[cfg(not(windows))]
    options.read(true).write(true).create_new(true);
    #[cfg(not(windows))]
    let mut file = options.open(&partial).map_err(|_| Rejected)?;
    let mut buffer = [0u8; 65536];
    let result = (|| {
        loop {
            let n = input.read(&mut buffer).map_err(|_| Rejected)?;
            if n == 0 {
                break;
            }
            let p = download.push(&buffer[..n])?;
            file.write_all(&buffer[..n]).map_err(|_| Rejected)?;
            progress(p);
        }
        file.sync_all().map_err(|_| Rejected)?;
        download.finish()
    })();
    let verified = match result {
        Ok(v) => v,
        Err(e) => {
            #[cfg(not(windows))]
            if lease.verify_owned_stage(stage).is_ok() {
                let _ = std::fs::remove_file(&partial);
            }
            return Err(e);
        }
    };
    lease.verify_owned_stage(stage).map_err(|_| Rejected)?;
    if final_path.exists() {
        return Err(Rejected);
    }
    #[cfg(windows)]
    let file = file.promote()?;
    #[cfg(not(windows))]
    {
        std::fs::hard_link(&partial, &final_path).map_err(|_| Rejected)?;
        std::fs::remove_file(&partial).map_err(|_| Rejected)?;
    }
    if !file.metadata().map_err(|_| Rejected)?.is_file() {
        return Err(Rejected);
    }
    let staged = FixtureStaged {
        file,
        path: final_path,
        verified,
    };
    staged.verify(lease, stage)?;
    Ok(staged)
}

#[cfg(test)]
#[path = "native_updates_test.rs"]
mod tests;

/// Cached-only Windows Authenticode observation. This does not authorize
/// installation: an actual update channel must pin an expected signer and
/// independently verify the trusted timestamp and the staged owner at handoff.
#[cfg(windows)]
#[derive(Debug)]
pub struct SignatureObservation {
    pub publisher: String,
    pub certificate_sha256: String,
}
#[cfg(windows)]
pub(crate) fn inspect_signature(
    file: &std::fs::File,
    path: &std::path::Path,
) -> Result<SignatureObservation, Rejected> {
    use std::{
        os::windows::{ffi::OsStrExt, fs::MetadataExt, io::AsRawHandle},
        ptr,
    };
    use windows::{
        core::PCWSTR,
        Win32::{
            Foundation::{HANDLE, HWND},
            Security::{
                Cryptography::{CertGetNameStringW, CERT_NAME_SIMPLE_DISPLAY_TYPE},
                WinTrust::*,
            },
        },
    };
    let metadata = file.metadata().map_err(|_| Rejected)?;
    if !metadata.is_file() || metadata.file_attributes() & 0x400 != 0 {
        return Err(Rejected);
    }
    let name: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    if name.len() > 32767 || name[..name.len() - 1].contains(&0) {
        return Err(Rejected);
    }
    let mut info = WINTRUST_FILE_INFO {
        cbStruct: std::mem::size_of::<WINTRUST_FILE_INFO>() as u32,
        pcwszFilePath: PCWSTR(name.as_ptr()),
        hFile: HANDLE(file.as_raw_handle()),
        ..Default::default()
    };
    let mut data = WINTRUST_DATA {
        cbStruct: std::mem::size_of::<WINTRUST_DATA>() as u32,
        dwUIChoice: WTD_UI_NONE,
        fdwRevocationChecks: WTD_REVOKE_WHOLECHAIN,
        dwUnionChoice: WTD_CHOICE_FILE,
        Anonymous: WINTRUST_DATA_0 { pFile: &mut info },
        dwStateAction: WTD_STATEACTION_VERIFY,
        dwProvFlags: WTD_CACHE_ONLY_URL_RETRIEVAL | WTD_REVOCATION_CHECK_CHAIN_EXCLUDE_ROOT,
        ..Default::default()
    };
    let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    // Windows owns the state and certificate pointers until CLOSE; never retain them.
    let result = unsafe {
        let status = WinVerifyTrust(
            HWND(ptr::null_mut()),
            &mut action,
            (&mut data as *mut WINTRUST_DATA).cast(),
        );
        let observed = (|| {
            if status != 0 || data.hWVTStateData.is_invalid() {
                return Err(Rejected);
            }
            let provider = WTHelperProvDataFromStateData(data.hWVTStateData);
            if provider.is_null() {
                return Err(Rejected);
            }
            let signer = WTHelperGetProvSignerFromChain(provider, 0, false, 0);
            if signer.is_null() {
                return Err(Rejected);
            }
            let cert = WTHelperGetProvCertFromChain(signer, 0);
            if cert.is_null() || (*cert).pCert.is_null() {
                return Err(Rejected);
            }
            let context = (*cert).pCert;
            let n = (*context).cbCertEncoded as usize;
            if n == 0 || n > 1024 * 1024 || (*context).pbCertEncoded.is_null() {
                return Err(Rejected);
            }
            let certificate_sha256 = format!(
                "{:x}",
                Sha256::digest(std::slice::from_raw_parts((*context).pbCertEncoded, n))
            );
            let length =
                CertGetNameStringW(context, CERT_NAME_SIMPLE_DISPLAY_TYPE, 0, None, None) as usize;
            if !(2..=2049).contains(&length) {
                return Err(Rejected);
            }
            let mut subject = vec![0u16; length];
            if CertGetNameStringW(
                context,
                CERT_NAME_SIMPLE_DISPLAY_TYPE,
                0,
                None,
                Some(&mut subject),
            ) as usize
                != length
                || subject[length - 1] != 0
            {
                return Err(Rejected);
            }
            let publisher = String::from_utf16(&subject[..length - 1]).map_err(|_| Rejected)?;
            if publisher.is_empty() || publisher.chars().any(char::is_control) {
                return Err(Rejected);
            }
            Ok(SignatureObservation {
                publisher,
                certificate_sha256,
            })
        })();
        data.dwStateAction = WTD_STATEACTION_CLOSE;
        let _ = WinVerifyTrust(
            HWND(ptr::null_mut()),
            &mut action,
            (&mut data as *mut WINTRUST_DATA).cast(),
        );
        observed
    };
    result
}

#[path = "native_update_manifest.rs"]
mod manifest;
/// Review original-format synthetic metadata without granting feed or signer authority.
pub fn review_fixture_offer(
    current: &Identity,
    latest: &[u8],
    native: &[u8],
    release: &[u8],
) -> Result<Download, Rejected> {
    manifest::review(current, latest, native, release)
}

#[cfg(windows)]
#[path = "native_update_local_feed.rs"]
mod local_feed;
#[cfg(windows)]
pub use local_feed::{LocalFeedError, LocalFeedReview, LocalFeedResult, LocalStageReview};

#[cfg(test)]
mod metadata_bounds_tests {
    use super::{Download, Identity};

    #[test]
    fn rejects_oversized_version_and_digest_metadata() {
        assert!(Identity::experimental(&"1.".repeat(10_000)).is_err());
        let current = Identity::experimental("1.0.0").unwrap();
        let candidate = Identity::experimental("1.0.1").unwrap();
        assert!(Download::new(
            &current,
            &candidate,
            "MuseBench-Native-Experimental-Setup-1.0.1.exe",
            1,
            &"a".repeat(64),
            &"A".repeat(1_000_000),
        ).is_err());
    }
}
