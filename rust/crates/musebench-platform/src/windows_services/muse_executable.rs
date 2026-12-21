//! Read-only authority for the explicitly selected Windows x64 CLI.
//! Version, size and digest must all belong to the same release.
use super::*;
use sha2::{Digest, Sha256};
use std::io::Read;

pub(super) struct Release {
    version: &'static str,
    pub(super) bytes: u64,
    sha256: &'static str,
}

// Original offline input manifest SHA-256
// 73bb07ceac8c23713e1ca07e6cccf286f96699f55c75c25e0bde7e8a83ad52c2.
static LEGACY: Release = Release {
    version: "1.4.14",
    bytes: 435_429_624,
    sha256: "20d18c426cc26e9e4b3cc07008ec07ec97e12e466a2be8cd2797b2e0e2018382",
};

// Meta muse-stable 1.5.1-R11278.1, artifacts.x86_windows.
static STABLE: Release = Release {
    version: "1.5.1",
    bytes: 410_874_616,
    sha256: "0d247ef99e26098b7a03a020bb304558792ffbee7856e461598903513a335fd3",
};

// Length is only a prefilter. The selected image is not admitted until the
// digest of the retained handle also agrees with this exact release.
pub(super) fn candidate(bytes: u64) -> Result<&'static Release, PlatformError> {
    [&LEGACY, &STABLE]
        .into_iter()
        .find(|release| release.bytes == bytes)
        .ok_or(PlatformError::Denied)
}

pub(super) fn check_picker_path(path: &Path) -> Result<(), PlatformError> {
    if !path
        .extension()
        .is_some_and(|s| s.eq_ignore_ascii_case("exe"))
    {
        return Err(PlatformError::Denied);
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows::{core::PCWSTR, Win32::Storage::FileSystem::GetDriveTypeW};
        let root = path.ancestors().last().ok_or(PlatformError::Denied)?;
        let wide: Vec<_> = root.as_os_str().encode_wide().chain(Some(0)).collect();
        if unsafe { GetDriveTypeW(PCWSTR(wide.as_ptr())) } == 3 {
            return Ok(());
        }
    }
    Err(PlatformError::Denied)
}

/// Host-only proof. Dropping it releases the source file and its ancestor pins.
/// The selection string is the existing ordinary controller selection epoch.
pub struct VerifiedMuseExecutable {
    #[cfg(all(windows, any(test, all(debug_assertions, feature = "private-window-tests"))))]
    inert_fixture_bytes: Option<u64>,
    #[cfg(all(windows, any(test, all(debug_assertions, feature = "private-window-tests"))))]
    fixture_admission_expired: std::sync::atomic::AtomicBool,
    release: &'static Release,
    file: File,
    path: PathBuf,
    parents: Vec<(PathBuf, File)>,
    identity: (u32, u64),
    selection: String,
    expires: Instant,
    epoch_current: Box<dyn Fn() -> bool + Send + Sync>,
}

impl VerifiedMuseExecutable {
    /// Legacy fixture version. Runtime callers must use cli_version().
    pub const CLI_VERSION: &'static str = LEGACY.version;

    pub fn cli_version(&self) -> &'static str {
        self.release.version
    }

    pub(crate) fn held_image(&self) -> &File {
        &self.file
    }
    pub fn is_current_for(&self, selection: &str) -> bool {
        #[cfg(all(windows, any(test, all(debug_assertions, feature = "private-window-tests"))))]
        if self.fixture_admission_expired.load(std::sync::atomic::Ordering::Acquire) {
            return false;
        }
        self.expires > Instant::now() && self.owns_selection(selection)
    }
    pub(crate) fn owns_selection(&self, selection: &str) -> bool {
        selection == self.selection && (self.epoch_current)()
    }
    /// Valid only while this owner is held. Call again immediately before use.
    pub(crate) fn checked_application_path(&self, selection: &str) -> Result<&Path, PlatformError> {
        if !self.is_current_for(selection) {
            return Err(PlatformError::Denied);
        }
        self.check_committed_identity()?;
        if !self.is_current_for(selection) {
            return Err(PlatformError::Denied);
        }
        Ok(&self.path)
    }
    /// Recheck a connection that completed all admission probes while its picker was valid.
    /// No application path is returned and no new launch is authorized by this check.
    pub(crate) fn check_committed_identity(&self) -> Result<(), PlatformError> {
        let purpose = FilePurpose::MuseExecutable;
        for (name, guard) in &self.parents {
            check_parent(name, guard)?;
        }
        #[cfg(all(windows, any(test, all(debug_assertions, feature = "private-window-tests"))))]
        if let Some(expected) = self.inert_fixture_bytes {
            return saved_turn_fixture::verify_identity(self, expected);
        }
        for file in [&self.file, &open_attributes(&self.path)?] {
            if validate_file(file, purpose)? != self.identity
                || file.metadata().map_err(|_| PlatformError::Denied)?.len() != self.release.bytes
            {
                return Err(PlatformError::Denied);
            }
        }
        Ok(())
    }
    pub(crate) fn committed_application_path(&self) -> Result<&Path, PlatformError> {
        self.check_committed_identity()?;
        Ok(&self.path)
    }
}

/// Only fixed, non-sensitive rejection categories leave the retained-file owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MuseSelectionError {
    UnrecognizedSize,
    DigestMismatch,
    SelectionChanged,
    VerificationFailed,
}
impl From<PlatformError> for MuseSelectionError {
    fn from(_: PlatformError) -> Self {
        Self::VerificationFailed
    }
}

impl RetainedFiles {
    pub fn consume_muse_executable(
        &self,
        grants: &mut FileGrantStore,
        owner: &str,
        grant: &str,
        selection: String,
        epoch_current: impl Fn() -> bool + Send + Sync + 'static,
    ) -> Result<VerifiedMuseExecutable, MuseSelectionError> {
        if selection.is_empty() || selection.len() > 4096 || !epoch_current() {
            return Err(MuseSelectionError::SelectionChanged);
        }
        let purpose = FilePurpose::MuseExecutable;
        let owned = grants.consume(owner, grant, purpose)?;
        let mut retained = self
            .0
            .borrow_mut()
            .remove(owned.path())
            .ok_or(PlatformError::Denied)?;
        if retained.owner != owner || retained.purpose != purpose {
            return Err(MuseSelectionError::VerificationFailed);
        }
        let file = retained.file.take().ok_or(PlatformError::Denied)?;
        let release = candidate(file.metadata().map_err(|_| PlatformError::Denied)?.len())
            .map_err(|_| MuseSelectionError::UnrecognizedSize)?;
        let mut result = VerifiedMuseExecutable {
            #[cfg(all(windows, any(test, all(debug_assertions, feature = "private-window-tests"))))]
            inert_fixture_bytes: None,
            #[cfg(all(windows, any(test, all(debug_assertions, feature = "private-window-tests"))))]
            fixture_admission_expired: false.into(),
            release,
            file,
            path: owned.path().to_owned(),
            parents: retained.parents,
            identity: retained.identity.ok_or(PlatformError::Denied)?,
            expires: retained.expires,
            selection,
            epoch_current: Box::new(epoch_current),
        };
        result.checked_application_path(&result.selection)?;
        let mut hash = Sha256::new();
        let mut buffer = vec![0; 256 * 1024];
        let mut length = 0;
        while result.is_current_for(&result.selection) {
            let count = result
                .file
                .read(&mut buffer)
                .map_err(|_| PlatformError::Denied)?;
            if count == 0 {
                break;
            }
            length += count as u64;
            if length > release.bytes {
                return Err(MuseSelectionError::DigestMismatch);
            }
            hash.update(&buffer[..count]);
        }
        if !result.is_current_for(&result.selection) {
            return Err(MuseSelectionError::SelectionChanged);
        }
        if length != release.bytes || format!("{:x}", hash.finalize()) != release.sha256 {
            return Err(MuseSelectionError::DigestMismatch);
        }
        result.checked_application_path(&result.selection)?;
        Ok(result)
    }
}

#[cfg(all(windows, any(test, all(debug_assertions, feature = "private-window-tests"))))]
#[path = "saved_turn_fixture.rs"]
mod saved_turn_fixture;
