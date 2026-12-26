//! Read-only authority for a pinned Windows x64 CLI.
//! Version, size and digest must all belong to the same release.
use super::*;
use sha2::{Digest, Sha256};
use std::io::Read;

pub(super) struct Release {
    version: &'static str,
    pub(super) bytes: u64,
    sha256: &'static str,
    scope: Scope,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Scope {
    Existing,
    SavedChat,
}

// Original offline input manifest SHA-256
// 73bb07ceac8c23713e1ca07e6cccf286f96699f55c75c25e0bde7e8a83ad52c2.
static LEGACY: Release = Release {
    version: "1.4.14",
    bytes: 435_429_624,
    sha256: "20d18c426cc26e9e4b3cc07008ec07ec97e12e466a2be8cd2797b2e0e2018382",
    scope: Scope::Existing,
};

// Meta muse-stable 1.5.1-R11278.1, artifacts.x86_windows.
static STABLE: Release = Release {
    version: "1.5.1",
    bytes: 410_874_616,
    sha256: "0d247ef99e26098b7a03a020bb304558792ffbee7856e461598903513a335fd3",
    scope: Scope::Existing,
};

// https://api.meta.ai/muse-code/channels/muse-stable, release
// 1.5.5-R11585.1, artifacts.x86_windows. Never resolve channels at runtime.
static CHAT: Release = Release {
    version: musebench_core::msp_handshake::SAVED_CHAT_VERSION,
    bytes: 424_959_224,
    sha256: "99312f8592c9cc94ff487e289b81b4828487a3832cbc926ccb214e3dec9445a4",
    scope: Scope::SavedChat,
};
const CHAT_RELATIVE_PATH: &str = r"Programs\muse\muse-bin-1.5.5-R11585.1.exe";
const CHAT_CERTIFICATE: &str = "3660db29e56adde278ded53fa44273e2c46f8baae60014c8c671df2a56801ff3";

impl Release {
    fn version_matches(&self, report: &str) -> bool {
        match self.scope {
            Scope::Existing => musebench_core::runtime_state::matches_muse_version_for(report, self.version),
            Scope::SavedChat => {
                let line = report.strip_suffix("\r\n").or_else(|| report.strip_suffix('\n')).unwrap_or(report);
                line == "Muse Code 1.5.5 (1.5.5-R11585.1)"
            }
        }
    }
}

#[cfg(windows)]
fn installed_path() -> Result<PathBuf, PlatformError> {
    use windows::Win32::{
        System::Com::CoTaskMemFree,
        UI::Shell::{SHGetKnownFolderPath, FOLDERID_LocalAppData, KF_FLAG_DONT_VERIFY},
    };
    // The current user's known folder only. No PATH, shell, launcher, env
    // override, directory scan or network fallback. retain() pins all parents.
    let folder = unsafe { SHGetKnownFolderPath(&FOLDERID_LocalAppData, KF_FLAG_DONT_VERIFY, None) }
        .map_err(|_| PlatformError::Unavailable)?;
    let text = unsafe { folder.to_string() };
    unsafe { CoTaskMemFree(Some(folder.0.cast())) };
    let root = PathBuf::from(text.map_err(|_| PlatformError::Denied)?);
    if !root.is_absolute() {
        return Err(PlatformError::Denied);
    }
    Ok(root.join(CHAT_RELATIVE_PATH))
}

// Length is only a prefilter. The selected image is not admitted until the
// digest of the retained handle also agrees with this exact release.
pub(super) fn candidate(bytes: u64) -> Result<&'static Release, PlatformError> {
    [&LEGACY, &STABLE, &CHAT]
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

    pub fn saved_chat_only(&self) -> bool {
        self.release.scope == Scope::SavedChat
    }

    pub(crate) fn version_matches(&self, report: &str) -> bool {
        self.release.version_matches(report)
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
        if self.saved_chat_only() {
            return Err(PlatformError::Denied);
        }
        self.checked_chat_or_version_path(selection)
    }

    /// The settings owner can use the signed saved-chat release for the
    /// fixed account projection and a user-initiated device login only.
    pub(crate) fn checked_settings_account_path(&self, selection: &str) -> Result<&Path, PlatformError> {
        self.checked_chat_or_version_path(selection)
    }

    /// Only the local version probe, explicit Settings account owner and a
    /// reviewed shell-disabled saved chat can use this retained path.
    pub(crate) fn checked_chat_or_version_path(&self, selection: &str) -> Result<&Path, PlatformError> {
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
    /// Native user send only. Issue and consume the same owner-bound,
    /// one-use grant as the explicit picker, on the platform worker.
    #[cfg(windows)]
    pub fn consume_installed_chat_cli(
        &self,
        grants: &mut FileGrantStore,
        owner: &str,
        selection: String,
        epoch_current: impl Fn() -> bool + Send + Sync + 'static,
    ) -> Result<VerifiedMuseExecutable, MuseSelectionError> {
        if selection.is_empty() || selection.len() > 4096 || !epoch_current() {
            return Err(MuseSelectionError::SelectionChanged);
        }
        let purpose = FilePurpose::MuseExecutable;
        let held = self.retain(owner, purpose, installed_path()?, false)?;
        let grant = grants.issue(owner, purpose, held, 30_000)?;
        let image = self.consume_muse_executable(grants, owner, &grant.id, selection, epoch_current)?;
        // A different pinned release copied over the expected filename must
        // never gain broader capabilities through automatic discovery.
        if !std::ptr::eq(image.release, &CHAT) {
            return Err(MuseSelectionError::DigestMismatch);
        }
        Ok(image)
    }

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
        result.checked_chat_or_version_path(&result.selection)?;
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
        #[cfg(windows)]
        if result.saved_chat_only() {
            // Windows verifies the held file with no prompts/network. Bind
            // the trusted chain to the exact Meta leaf as well as the digest.
            let signer = crate::native_updates::inspect_signature(&result.file, &result.path)
                .map_err(|_| MuseSelectionError::VerificationFailed)?;
            if signer.publisher != "Meta Platforms, Inc." || signer.certificate_sha256 != CHAT_CERTIFICATE {
                return Err(MuseSelectionError::VerificationFailed);
            }
        }
        result.checked_chat_or_version_path(&result.selection)?;
        Ok(result)
    }
}

#[cfg(all(windows, any(test, all(debug_assertions, feature = "private-window-tests"))))]
#[path = "saved_turn_fixture.rs"]
mod saved_turn_fixture;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_chat_cli_pins_only_the_release_banner_and_image() {
        let release = candidate(424_959_224).unwrap();
        assert!(std::ptr::eq(release, &CHAT));
        assert!(release.scope == Scope::SavedChat);
        assert!(candidate(CHAT.bytes + 1).is_err());
        assert!(release.version_matches("Muse Code 1.5.5 (1.5.5-R11585.1)\r\n"));
        for report in [
            "1.5.5",
            "Muse Code 1.5.5 (1.5.5-R11585.2)",
            "Muse Code 1.5.5 (1.5.5-R11585.1)\nextra",
            "Muse Code 1.5.1 (1.5.1-R11278.1)",
        ] {
            assert!(!release.version_matches(report));
        }
        for prior in [&LEGACY, &STABLE] {
            assert!(candidate(prior.bytes).unwrap().scope == Scope::Existing);
            assert!(!prior.version_matches("Muse Code 1.5.5 (1.5.5-R11585.1)"));
        }
    }

    #[cfg(windows)]
    #[test]
    fn saved_chat_cli_rejects_expired_epoch_before_discovery() {
        let files = RetainedFiles::new();
        let mut grants = files.grant_store(|| 1);
        assert!(matches!(
            files.consume_installed_chat_cli(&mut grants, "chat-verification", "draft-1".into(), || false),
            Err(MuseSelectionError::SelectionChanged)
        ));
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "requires the signed Meta Windows 1.5.5-R11585.1 image in the user install directory"]
    fn saved_chat_cli_installed_pin_and_epoch() {
        use std::sync::{Arc, atomic::{AtomicBool, Ordering}};
        let files = RetainedFiles::new();
        let mut grants = files.grant_store(|| 1);
        let current = Arc::new(AtomicBool::new(true));
        let flag = current.clone();
        let image = files.consume_installed_chat_cli(
            &mut grants, "chat-verification", "draft-1".into(), move || flag.load(Ordering::Acquire),
        ).unwrap();
        assert!(image.saved_chat_only());
        assert!(image.checked_application_path("draft-1").is_err());
        assert!(image.checked_chat_or_version_path("draft-1").is_ok());
        assert!(image.checked_chat_or_version_path("draft-2").is_err());
        current.store(false, Ordering::Release);
        assert!(image.checked_chat_or_version_path("draft-1").is_err());
    }
}
