use super::*;
use super::personal_pins::{PortableMetaChatPins, SavedMetaChatPins};
use crate::windows_services::PersonalPinsExportFolder;
use std::os::windows::fs::FileExt;
use std::sync::atomic::{AtomicU8, Ordering};

#[cfg(test)]
static PINS_PUBLICATION_EXIT: AtomicU8 = AtomicU8::new(0);
#[cfg(test)]
pub(in super::super) fn pins_publication_exit_for_child_fixture(stage: u8) {
    PINS_PUBLICATION_EXIT.store(stage, Ordering::SeqCst);
}
#[cfg(test)]
fn pins_publication_fault(stage: u8) {
    if PINS_PUBLICATION_EXIT.compare_exchange(stage, 0, Ordering::SeqCst, Ordering::SeqCst).is_ok() {
        std::process::exit(86 + stage as i32);
    }
}

/// A non-blocking linearization point between cancellation and publication.
#[derive(Default)]
pub struct PersonalPinsPublication(AtomicU8);
impl PersonalPinsPublication {
    pub fn new() -> Self { Self::default() }
    pub fn is_active(&self) -> bool { self.0.load(Ordering::Acquire) == 0 }
    /// False means publication has already started and can no longer be cancelled.
    pub fn cancel(&self) -> bool {
        match self.0.compare_exchange(0, 1, Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) | Err(1) => true,
            Err(_) => false,
        }
    }
    pub(super) fn begin_publication(&self) -> bool {
        self.0.compare_exchange(0, 2, Ordering::AcqRel, Ordering::Acquire).is_ok()
    }
}

// The data file remains exclusive and delete-pending from before the
// first byte until the final publication decision. A failed or abandoned
// write cannot expose the user's pin list through a partially built stage.
pub(super) fn retain_created_file(file: &File) -> Result<(), ProfileError> {
    let mut status = IoStatusBlock { status_or_pointer: 0, information: 0 };
    let keep = FileDispositionInformation { delete_file: 0 };
    let result = unsafe {
        NtSetInformationFile(file.as_raw_handle(), &mut status,
            &keep as *const FileDispositionInformation as *const c_void,
            std::mem::size_of::<FileDispositionInformation>() as u32, 13)
    };
    if result < 0 { return Err(ProfileError::CreationFailed); }
    Ok(())
}

pub(super) fn write_pending(parent: &File, name: &str, bytes: &[u8]) -> Result<File, ProfileError> {
    if name.is_empty() || name.contains(['/', '\\', ':', '\0']) || matches!(name, "." | "..") {
        return Err(ProfileError::InvalidRequest);
    }
    let mut file = nt_open_shared_inner(Some(parent), name, true, true, Some(0), true)?;
    let identity = file_identity(&file)?;
    check_regular(&file, identity)?;
    // Windows may report zero links once delete disposition is set.
    // Validate the sole link before marking. The exclusive creator
    // handle denies a second opener through the publication decision.
    mark_delete_on_close(&file)?;
    file.write_all(bytes).and_then(|_| file.sync_all()).map_err(|_| ProfileError::CreationFailed)?;
    // Read the held CREATE_NEW file itself. A second open can conflict
    // with a sharing restriction, and must never select a replacement.
    let mut actual = vec![0; bytes.len()];
    let mut pos = 0;
    while pos < actual.len() {
        let n = file.seek_read(&mut actual[pos..], pos as u64)
            .map_err(|_| ProfileError::IdentityChanged)?;
        if n == 0 { return Err(ProfileError::IdentityChanged); }
        pos += n;
    }
    let info = file_information(&file)?;
    if info[10] > 1 || file_identity(&file)? != identity || actual != bytes || file.metadata().map_err(|_| ProfileError::IdentityChanged)?.len() != bytes.len() as u64 {
        return Err(ProfileError::IdentityChanged);
    }
    Ok(file)
}

impl SavedMetaChatPins {
    /// Classify preview failures without exposing paths or source content.
    pub fn preview_portable(&self) -> Result<PortableMetaChatPins, &'static str> {
        self.prepare_portable().map_err(|error| match error {
            ProfileError::MissingEntry => "missing",
            ProfileError::InvalidRequest => "invalid",
            _ => "unavailable",
        })
    }

    /// Publish only the exact reviewed pin file in a new local migration stage.
    pub fn export_portable(&self, reviewed: &PortableMetaChatPins, folder: &PersonalPinsExportFolder,
        publication: &PersonalPinsPublication, current: impl Fn() -> bool) -> Result<String, ProfileError> {
        let check = || {
            if !publication.is_active() || !current() { return Err(ProfileError::IdentityChanged); }
            folder.checked_parent().map_err(|_| ProfileError::IdentityChanged)?;
            if reviewed.is_selected_copy() {
                return reviewed.verify_selected_copy();
            }
            let now = self.prepare_portable()?;
            if now.basis != reviewed.basis || now.bytes != reviewed.bytes
                || now.account_count != reviewed.account_count || now.pin_count != reviewed.pin_count {
                return Err(ProfileError::IdentityChanged);
            }
            Ok(())
        };
        check()?;
        let (parent, path) = folder.checked_parent().map_err(|_| ProfileError::IdentityChanged)?;
        let mut random = [0u8; 16];
        getrandom::fill(&mut random).map_err(|_| ProfileError::CreationFailed)?;
        let id = hex(&random);
        let name = format!("MuseBench-Personal-Pins-{id}");
        let stage_path = path.join(&name).join("stages").join(&id);
        let (data, manifest) = crate::storage::portable_pins_payload(&reviewed.bytes, &id, &stage_path)
            .map_err(|_| ProfileError::InvalidRequest)?;
        let root = open_relative(parent, &name, true, false)?;
        let stages = open_relative(&root, "stages", true, false)?;
        let stage = open_relative(&stages, &id, true, false)?;
        let directory = open_relative(&stage, "data", true, false)?;
        let write = write_pending;
        let lock = write(&root, ".storage-owner.lock", &[])?;
        let manifest_file = write(&stage, "snapshot-manifest.json", &manifest)?;
        let marker = write(&root, "migration-fixture.json", br#"{"schemaVersion":1,"purpose":"MuseBench disposable storage migration fixture"}"#)?;
        check()?;
        let pins = write(&directory, "meta-chat-pins.json", &data)?;
        check()?;
        retain_created_file(&lock)?;
        retain_created_file(&manifest_file)?;
        retain_created_file(&marker)?;
        // Until this last release succeeds the marker is held exclusively
        // and the payload is deleted on close, even after an abrupt exit.
        // A crash can leave a marker with no payload; admission must reject it.
        #[cfg(test)]
        pins_publication_fault(1);
        if !current() || !publication.begin_publication() || retain_created_file(&pins).is_err() {
            let _ = mark_delete_on_close(&marker);
            return Err(ProfileError::IdentityChanged);
        }
        #[cfg(test)]
        pins_publication_fault(2);
        Ok(name)
    }
}
