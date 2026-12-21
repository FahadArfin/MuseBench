// Sites controller recovery file evidence. Original SQLite files are never
// renamed, copied over or manually unlinked here. The only live mutation may
// occur inside the admitted SQLite checkpoint callback after durable capture.
use super::*;
use super::generation_history::SitesGenerationOwner;
use super::ordinary_sites_recovery_db::ReplayBoundary;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{io::Write, os::windows::fs::FileExt, time::Instant};

const MAIN: &str = "musebench.sqlite";
const WAL: &str = "musebench.sqlite-wal";
const SHM: &str = "musebench.sqlite-shm";
const JOURNAL: &str = "musebench.sqlite-journal";
const PENDING: &str = "controller-recovery-pending.json";
const MAIN_LIMIT: u64 = 128 * 1024 * 1024;
const WAL_LIMIT: u64 = 128 * 1024 * 1024;
const SHM_LIMIT: u64 = 8 * 1024 * 1024;
const TOTAL_LIMIT: u64 = 256 * 1024 * 1024;
const RECEIPT_LIMIT: u64 = 16 * 1024;
// A cancelled or interrupted review may already have preserved the only
// useful copy of an original sidecar. Retain every such stage, but admit no
// more than three bounded captures per generation directory.
const MAX_RECOVERY_STAGES: usize = 3;
const MAX_GENERATION_ENTRIES: usize = 16_384;
static RECOVERY_STAGE_ADMISSION: Mutex<()> = Mutex::new(());

fn deadline_current(deadline: Instant) -> Result<(), ProfileError> {
    if Instant::now() >= deadline { Err(ProfileError::InvalidRequest) } else { Ok(()) }
}

// Lock acquisition must respect the same deadline as stage enumeration. A
// stalled filesystem operation in another caller must not strand this request.
fn stage_admission(lock: &Mutex<()>, deadline: Instant)
    -> Result<std::sync::MutexGuard<'_, ()>, ProfileError>
{
    loop {
        deadline_current(deadline)?;
        match lock.try_lock() {
            Ok(guard) => { deadline_current(deadline)?; return Ok(guard); },
            Err(std::sync::TryLockError::Poisoned(_)) => return Err(ProfileError::IdentityChanged),
            Err(std::sync::TryLockError::WouldBlock) => {
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() { return Err(ProfileError::InvalidRequest); }
                std::thread::sleep(remaining.min(std::time::Duration::from_millis(5)));
            }
        }
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn recovery_stage_admission_respects_deadline_and_releases() {
    let lock = Mutex::new(());
    let held = lock.lock().unwrap();
    assert!(stage_admission(&lock, Instant::now() + std::time::Duration::from_millis(10)).is_err());
    drop(held);
    assert!(stage_admission(&lock, Instant::now() + std::time::Duration::from_secs(1)).is_ok());
    assert!(stage_admission(&lock, Instant::now()).is_err());
}

fn absent(parent: &DirectoryLease, name: &str) -> Result<(), ProfileError> {
    parent.revalidate()?;
    match open_relative(&parent.file, name, false, true) {
        Err(ProfileError::MissingEntry) => Ok(()),
        Ok(_) => Err(ProfileError::IdentityChanged),
        Err(error) => Err(error),
    }
}

fn clean_sidecars(parent: &DirectoryLease) -> Result<(), ProfileError> {
    for name in [WAL, SHM, JOURNAL] { absent(parent, name)?; }
    Ok(())
}

/// An unresolved publication marker fences both ordinary controller actions
/// and a second recovery. Even malformed or incomplete intent evidence blocks.
pub(super) fn require_no_unconfirmed_recovery(owner: &SitesGenerationOwner) -> Result<(), ProfileError> {
    let dirs = match owner.recovery_generation_directory() {
        Ok(dirs) => dirs,
        Err(ProfileError::MissingEntry) => return Ok(()),
        Err(error) => return Err(error),
    };
    absent(&dirs[1], PENDING)?;
    owner.recovery_roots_current()
}

#[derive(Clone, Copy)]
struct Facts {
    identity: Identity,
    size: u64,
    sha256: [u8; 32],
}
impl Facts {
    fn json(&self) -> serde_json::Value {
        json!({"volume":self.identity.volume.to_string(),"file":self.identity.file.to_string(),
            "bytes":self.size,"sha256":hex(&self.sha256)})
    }
}

struct Captured {
    name: &'static str,
    limit: u64,
    file: File,
    facts: Facts,
}

/// Facts survive the deliberate release of source read locks. They bind the
/// exact source bytes and identities across each SQLite admission boundary.
#[derive(Clone, Copy)]
struct ExpectedFile {
    name: &'static str,
    limit: u64,
    facts: Facts,
}
impl From<&Captured> for ExpectedFile {
    fn from(file: &Captured) -> Self {
        Self { name: file.name, limit: file.limit, facts: file.facts }
    }
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetFileInformationByHandleEx(handle: *mut c_void, class: i32, data: *mut c_void, size: u32) -> i32;
}

// Refuse foreign alternate data streams before SQLite may retire sidecars.
// Only the ordinary default data stream participates in the capture.
fn default_stream_only(file: &File) -> Result<(), ProfileError> {
    let mut storage = [0u64; 512];
    if unsafe { GetFileInformationByHandleEx(file.as_raw_handle(), 7, storage.as_mut_ptr().cast(), 4096) } == 0 {
        return Err(ProfileError::IdentityChanged);
    }
    let bytes = unsafe { std::slice::from_raw_parts(storage.as_ptr().cast::<u8>(), 4096) };
    let next = u32::from_le_bytes(bytes[..4].try_into().map_err(|_| ProfileError::IdentityChanged)?);
    let length = u32::from_le_bytes(bytes[4..8].try_into().map_err(|_| ProfileError::IdentityChanged)?) as usize;
    let expected: Vec<u8> = "::$DATA".encode_utf16().flat_map(u16::to_le_bytes).collect();
    if next != 0 || length != expected.len() || bytes[24..24 + length] != expected {
        return Err(ProfileError::IdentityChanged);
    }
    Ok(())
}

fn check_at(parent: &DirectoryLease, name: &str, file: &File, identity: Identity) -> Result<(), ProfileError> {
    parent.revalidate()?;
    check_regular(file, identity)?;
    if identity.volume != parent.facts.identity.volume
        || !same_path(&normalized_path(file, 0)?, &format!("{}\\{name}", normalized_path(&parent.file, 0)?)) {
        return Err(ProfileError::IdentityChanged);
    }
    Ok(())
}

fn hash(file: &File, limit: u64, deadline: Instant) -> Result<Facts, ProfileError> {
    let id = file_identity(file)?;
    check_regular(file, id)?;
    default_stream_only(file)?;
    let size = file.metadata().map_err(|_| ProfileError::IdentityChanged)?.len();
    if size > limit { return Err(ProfileError::InvalidRequest); }
    let mut digest = Sha256::new();
    let mut offset = 0;
    let mut buffer = [0u8; 64 * 1024];
    while offset < size {
        deadline_current(deadline)?;
        let want = (size - offset).min(buffer.len() as u64) as usize;
        let n = file.seek_read(&mut buffer[..want], offset).map_err(|_| ProfileError::IdentityChanged)?;
        if n == 0 { return Err(ProfileError::IdentityChanged); }
        digest.update(&buffer[..n]);
        offset += n as u64;
    }
    if file.seek_read(&mut buffer[..1], offset).map_err(|_| ProfileError::IdentityChanged)? != 0
        || file.metadata().map_err(|_| ProfileError::IdentityChanged)?.len() != size {
        return Err(ProfileError::IdentityChanged);
    }
    check_regular(file, id)?;
    default_stream_only(file)?;
    deadline_current(deadline)?;
    Ok(Facts { identity: id, size, sha256: digest.finalize().into() })
}

fn capture_file(parent: &DirectoryLease, name: &'static str, limit: u64, deadline: Instant)
    -> Result<Option<Captured>, ProfileError>
{
    parent.revalidate()?;
    let file = match nt_open_shared(Some(&parent.file), name, false, true, Some(1)) {
        Ok(file) => file,
        Err(ProfileError::MissingEntry) => return Ok(None),
        Err(error) => return Err(error),
    };
    let facts = hash(&file, limit, deadline)?;
    check_at(parent, name, &file, facts.identity)?;
    Ok(Some(Captured { name, limit, file, facts }))
}

fn verify_handoff(parent: &DirectoryLease, expected: &[ExpectedFile],
    boundary: ReplayBoundary, deadline: Instant,
) -> Result<(), ProfileError> {
    deadline_current(deadline)?;
    parent.revalidate()?;
    absent(parent, JOURNAL)?;
    if boundary == ReplayBoundary::IdentityOnly { return Ok(()); }

    // Before open all reviewed bytes, including the original SHM, must still
    // match. After SQLite opens, SHM is derivative and its bytes can change.
    // The exclusive SQLite transaction protects cooperating writers during
    // the second check of the main database and WAL before checkpoint.
    let before_open = boundary == ReplayBoundary::BeforeOpen;
    let share = if before_open { 1 } else { 3 };
    let mut held = Vec::new();
    for name in [MAIN, WAL, SHM] {
        let witness = expected.iter().find(|file| file.name == name);
        if before_open && witness.is_none() {
            absent(parent, name)?;
            continue;
        }
        let file = match nt_open_shared(Some(&parent.file), name, false, true, Some(share)) {
            Ok(file) => file,
            Err(ProfileError::MissingEntry) if name == SHM && witness.is_none() && !before_open => continue,
            Err(error) => return Err(error),
        };
        let id = file_identity(&file)?;
        check_at(parent, name, &file, id)?;
        default_stream_only(&file)?;
        if name == SHM && file.metadata().map_err(|_| ProfileError::IdentityChanged)?.len() > SHM_LIMIT {
            return Err(ProfileError::IdentityChanged);
        }
        if let Some(witness) = witness {
            if id != witness.facts.identity { return Err(ProfileError::IdentityChanged); }
            if before_open || name != SHM {
                let actual = hash(&file, witness.limit, deadline)?;
                if actual.identity != witness.facts.identity || actual.size != witness.facts.size
                    || actual.sha256 != witness.facts.sha256 {
                    return Err(ProfileError::IdentityChanged);
                }
            }
        } else if name != SHM {
            return Err(ProfileError::IdentityChanged);
        }
        held.push(file);
    }
    absent(parent, JOURNAL)?;
    parent.revalidate()?;
    deadline_current(deadline)?;
    // These temporary handles are released before SQLite opens, checkpoints,
    // or closes. Holding a sidecar lock across close can block SQLite cleanup.
    drop(held);
    Ok(())
}

fn verify_file(parent: &DirectoryLease, held: &Captured, deadline: Instant) -> Result<(), ProfileError> {
    check_at(parent, held.name, &held.file, held.facts.identity)?;
    let current = capture_file(parent, held.name, held.limit, deadline)?.ok_or(ProfileError::IdentityChanged)?;
    if current.facts.identity != held.facts.identity || current.facts.size != held.facts.size
        || current.facts.sha256 != held.facts.sha256 {
        return Err(ProfileError::IdentityChanged);
    }
    Ok(())
}

fn recovery_stage(parent: &DirectoryLease, deadline: Instant) -> Result<(String, DirectoryLease), ProfileError> {
    // The retained profile excludes another cooperating process. Serialize
    // count-and-create even if callers share one native history owner.
    let _admission = stage_admission(&RECOVERY_STAGE_ADMISSION, deadline)?;
    deadline_current(deadline)?;
    parent.revalidate()?;
    let path = normalized_path(&parent.file, 0)?;
    let mut count = 0;
    let entries = std::fs::read_dir(Path::new(&path)).map_err(|_| ProfileError::IdentityChanged)?;
    for (index, entry) in entries.enumerate() {
        deadline_current(deadline)?;
        if index >= MAX_GENERATION_ENTRIES { return Err(ProfileError::InvalidRequest); }
        let name = entry.map_err(|_| ProfileError::IdentityChanged)?.file_name();
        let name = name.to_str().ok_or(ProfileError::IdentityChanged)?;
        // Count even incomplete, malformed or foreign-named reserved entries.
        // Do not descend, follow links, modify or retire any prior evidence.
        if name.to_ascii_lowercase().starts_with("recovery-") {
            count += 1;
            if count >= MAX_RECOVERY_STAGES { return Err(ProfileError::InvalidRequest); }
        }
    }
    parent.revalidate()?;
    deadline_current(deadline)?;
    let mut nonce = [0u8; 16];
    getrandom::fill(&mut nonce).map_err(|_| ProfileError::EntropyUnavailable)?;
    let name = format!("recovery-{}", hex(&nonce));
    let stage = new_directory(parent, &name)?;
    Ok((name, stage))
}

fn new_directory(parent: &DirectoryLease, leaf: &str) -> Result<DirectoryLease, ProfileError> {
    parent.revalidate()?;
    let file = open_render_directory(&parent.file, leaf, true)?;
    let dir = DirectoryLease::from_file(file)?;
    check_parent(&parent.facts, &dir.facts)?;
    parent.revalidate()?;
    Ok(dir)
}

fn copy_file(source: &Captured, destination: &DirectoryLease, deadline: Instant)
    -> Result<Captured, ProfileError>
{
    deadline_current(deadline)?;
    destination.revalidate()?;
    let mut output = nt_open_shared(Some(&destination.file), source.name, true, true, Some(1))?;
    let id = file_identity(&output)?;
    check_at(destination, source.name, &output, id)?;
    let mut digest = Sha256::new();
    let mut offset = 0;
    let mut buffer = [0u8; 64 * 1024];
    while offset < source.facts.size {
        deadline_current(deadline)?;
        let want = (source.facts.size - offset).min(buffer.len() as u64) as usize;
        let n = source.file.seek_read(&mut buffer[..want], offset).map_err(|_| ProfileError::IdentityChanged)?;
        if n == 0 { return Err(ProfileError::IdentityChanged); }
        output.write_all(&buffer[..n]).map_err(|_| ProfileError::CreationFailed)?;
        digest.update(&buffer[..n]);
        offset += n as u64;
    }
    if <[u8; 32]>::from(digest.finalize()) != source.facts.sha256 {
        return Err(ProfileError::IdentityChanged);
    }
    output.sync_all().map_err(|_| ProfileError::CreationFailed)?;
    drop(output);
    let copied = capture_file(destination, source.name, source.limit, deadline)?.ok_or(ProfileError::IdentityChanged)?;
    if copied.facts.identity != id || copied.facts.size != source.facts.size
        || copied.facts.sha256 != source.facts.sha256 {
        return Err(ProfileError::IdentityChanged);
    }
    Ok(copied)
}

fn create_record(parent: &DirectoryLease, name: &str, bytes: &[u8], delete: bool) -> Result<File, ProfileError> {
    if bytes.is_empty() || bytes.len() as u64 > RECEIPT_LIMIT { return Err(ProfileError::InvalidRequest); }
    parent.revalidate()?;
    let mut file = nt_open_shared_inner(Some(&parent.file), name, true, true, Some(1), delete)?;
    let id = file_identity(&file)?;
    check_at(parent, name, &file, id)?;
    file.write_all(bytes).and_then(|_| file.sync_all()).map_err(|_| ProfileError::CreationFailed)?;
    check_at(parent, name, &file, id)?;
    Ok(file)
}

fn verify_record(parent: &DirectoryLease, name: &str, file: &File, expected: &[u8], deadline: Instant)
    -> Result<(), ProfileError>
{
    let facts = hash(file, RECEIPT_LIMIT, deadline)?;
    check_at(parent, name, file, facts.identity)?;
    if facts.size != expected.len() as u64 || facts.sha256 != <[u8; 32]>::from(Sha256::digest(expected)) {
        return Err(ProfileError::IdentityChanged);
    }
    Ok(())
}

fn exact_members(parent: &DirectoryLease, expected: &[&str], deadline: Instant) -> Result<(), ProfileError> {
    parent.revalidate()?;
    let path = normalized_path(&parent.file, 0)?;
    let mut names = Vec::new();
    for entry in std::fs::read_dir(Path::new(&path)).map_err(|_| ProfileError::IdentityChanged)? {
        deadline_current(deadline)?;
        if names.len() >= expected.len() { return Err(ProfileError::IdentityChanged); }
        let name = entry.map_err(|_| ProfileError::IdentityChanged)?.file_name()
            .into_string().map_err(|_| ProfileError::IdentityChanged)?;
        names.push(name);
    }
    names.sort();
    let mut expected = expected.to_vec();
    expected.sort_unstable();
    if names.iter().map(String::as_str).ne(expected.iter().copied()) {
        return Err(ProfileError::IdentityChanged);
    }
    parent.revalidate()
}

fn remove_minted_file(parent: &DirectoryLease, name: &str, expected: Facts, limit: u64,
    deadline: Instant,
) -> Result<(), ProfileError> {
    deadline_current(deadline)?;
    parent.revalidate()?;
    let file = open_relative_for_delete(&parent.file, name, true)?;
    check_at(parent, name, &file, expected.identity)?;
    let actual = hash(&file, limit, deadline)?;
    if actual.identity != expected.identity || actual.size != expected.size || actual.sha256 != expected.sha256 {
        return Err(ProfileError::IdentityChanged);
    }
    mark_delete_on_close(&file)?;
    drop(file);
    absent(parent, name)
}

fn remove_minted_empty_directory(parent: &DirectoryLease, name: &str, expected: Identity,
    deadline: Instant,
) -> Result<(), ProfileError> {
    deadline_current(deadline)?;
    parent.revalidate()?;
    let file = open_relative_for_delete(&parent.file, name, false)?;
    let dir = DirectoryLease::from_file(file)?;
    check_parent(&parent.facts, &dir.facts)?;
    if dir.facts.identity != expected
        || !same_path(&normalized_path(&dir.file, 0)?, &format!("{}\\{name}", normalized_path(&parent.file, 0)?)) {
        return Err(ProfileError::IdentityChanged);
    }
    exact_members(&dir, &[], deadline)?;
    mark_delete_on_close(&dir.file)?;
    drop(dir);
    absent(parent, name)
}

/// Holds source ancestry and bytes, an independent archive, and a separate
/// mutable disposable SQLite copy. Failed capture or publication preserves
/// all evidence. Only a fully reviewed, uncommitted stage can be retired.
pub(super) struct SitesRecoveryFiles {
    roots: OrdinarySourceRoots,
    dirs: [DirectoryLease; 3],
    stage_name: String,
    stage: Option<DirectoryLease>,
    archive: Option<DirectoryLease>,
    scratch: Option<DirectoryLease>,
    sources: Vec<Captured>,
    preserved: Vec<Captured>,
    scratch_main: Option<File>,
    scratch_identity: Identity,
    scratch_expected: Vec<ExpectedFile>,
    capture_record: Option<File>,
    capture_bytes: Vec<u8>,
    binding: [u8; 32],
    sealed: Option<[u8; 32]>,
    cleanup_review: bool,
}

impl SitesRecoveryFiles {
    pub(super) fn capture(owner: &SitesGenerationOwner, deadline: Instant) -> Result<Option<Self>, ProfileError> {
        require_no_unconfirmed_recovery(owner)?;
        deadline_current(deadline)?;
        owner.recovery_roots_current()?;
        let dirs = match owner.controller_directory(false) {
            Ok(dirs) => dirs,
            Err(ProfileError::MissingEntry) => return Ok(None),
            Err(error) => return Err(error),
        };
        let root = OrdinarySourceRoots::prepare(owner.recovery_profile())?;
        check_parent(&root.handles.directories[0].facts, &dirs[0].facts)?;
        let parent = &dirs[2];
        absent(parent, JOURNAL)?;
        let wal = capture_file(parent, WAL, WAL_LIMIT, deadline)?;
        let shm = capture_file(parent, SHM, SHM_LIMIT, deadline)?;
        if wal.is_none() {
            if shm.is_some() { return Err(ProfileError::IdentityChanged); }
            return Ok(None);
        }
        let main = capture_file(parent, MAIN, MAIN_LIMIT, deadline)?.ok_or(ProfileError::IdentityChanged)?;
        if main.facts.size < 4096 { return Err(ProfileError::IdentityChanged); }
        let mut sources = vec![main];
        sources.extend(wal);
        sources.extend(shm);
        let total: u64 = sources.iter().map(|source| source.facts.size).sum();
        if total > TOTAL_LIMIT { return Err(ProfileError::InvalidRequest); }

        let (name, stage) = recovery_stage(&dirs[1], deadline)?;
        let archive = new_directory(&stage, "original")?;
        let scratch = new_directory(&stage, "scratch")?;
        let mut preserved = Vec::new();
        for source in &sources {
            preserved.push(copy_file(source, &archive, deadline)?);
        }
        // The original SHM is evidence only. SQLite builds fresh shared-memory
        // coordination state from the qualified WAL in the scratch directory.
        let scratch_created = copy_file(&sources[0], &scratch, deadline)?;
        let scratch_identity = scratch_created.facts.identity;
        let mut scratch_expected = vec![ExpectedFile::from(&scratch_created)];
        drop(scratch_created);
        let scratch_wal = sources.iter().find(|file| file.name == WAL).ok_or(ProfileError::IdentityChanged)?;
        let copied_wal = copy_file(scratch_wal, &scratch, deadline)?;
        scratch_expected.push(ExpectedFile::from(&copied_wal));
        drop(copied_wal);
        let scratch_main = nt_open_shared(Some(&scratch.file), MAIN, false, true, Some(3))?;
        check_at(&scratch, MAIN, &scratch_main, scratch_identity)?;
        let capture_bytes = serde_json::to_vec(&json!({
            "schemaVersion":1,"purpose":"Sites controller recovery capture","stage":name,
            "controller":{"volume":parent.facts.identity.volume.to_string(),"file":parent.facts.identity.file.to_string()},
            "source":sources.iter().map(|file|json!({"name":file.name,"facts":file.facts.json()})).collect::<Vec<_>>(),
            "archive":preserved.iter().map(|file|json!({"name":file.name,"facts":file.facts.json()})).collect::<Vec<_>>(),
            "scratch":scratch_expected.iter().map(|file|json!({"name":file.name,"facts":file.facts.json()})).collect::<Vec<_>>()
        })).map_err(|_| ProfileError::InvalidRequest)?;
        let binding = Sha256::digest(&capture_bytes).into();
        let capture_record = create_record(&stage, "capture.json", &capture_bytes, false)?;
        let files = Self { roots: root, dirs, stage_name: name, stage: Some(stage),
            archive: Some(archive), scratch: Some(scratch), sources, preserved,
            scratch_main: Some(scratch_main), scratch_identity, scratch_expected, capture_record: Some(capture_record),
            capture_bytes, binding, sealed: None, cleanup_review: false };
        files.verify_source(deadline)?;
        files.verify_scratch_db()?;
        files.verify_archive(deadline)?;
        owner.recovery_roots_current()?;
        Ok(Some(files))
    }

    pub(super) fn binding_digest(&self) -> [u8; 32] { self.binding }

    /// Arm cancellation cleanup only after the caller has reviewed the exact
    /// recovered logical state and the associated site/workspace records.
    pub(super) fn mark_reviewed(&mut self) -> Result<(), ProfileError> {
        if self.sealed.is_none() { return Err(ProfileError::InvalidRequest); }
        self.verify_dirs()?;
        absent(&self.dirs[1], PENDING)?;
        self.cleanup_review = true;
        Ok(())
    }

    fn stage(&self) -> Result<&DirectoryLease, ProfileError> {
        self.stage.as_ref().ok_or(ProfileError::IdentityChanged)
    }
    fn archive(&self) -> Result<&DirectoryLease, ProfileError> {
        self.archive.as_ref().ok_or(ProfileError::IdentityChanged)
    }
    fn scratch(&self) -> Result<&DirectoryLease, ProfileError> {
        self.scratch.as_ref().ok_or(ProfileError::IdentityChanged)
    }
    fn scratch_main(&self) -> Result<&File, ProfileError> {
        self.scratch_main.as_ref().ok_or(ProfileError::IdentityChanged)
    }
    fn capture_record(&self) -> Result<&File, ProfileError> {
        self.capture_record.as_ref().ok_or(ProfileError::IdentityChanged)
    }

    fn verify_dirs(&self) -> Result<(), ProfileError> {
        self.roots.revalidate()?;
        for dir in &self.dirs { dir.revalidate()?; }
        check_parent(&self.roots.handles.directories[0].facts, &self.dirs[0].facts)?;
        check_parent(&self.dirs[0].facts, &self.dirs[1].facts)?;
        check_parent(&self.dirs[1].facts, &self.dirs[2].facts)?;
        let stage = self.stage()?;
        let archive = self.archive()?;
        let scratch = self.scratch()?;
        for dir in [stage, archive, scratch] { dir.revalidate()?; }
        check_parent(&self.dirs[1].facts, &stage.facts)?;
        check_parent(&stage.facts, &archive.facts)?;
        check_parent(&stage.facts, &scratch.facts)?;
        Ok(())
    }

    pub(super) fn verify_source(&self, deadline: Instant) -> Result<(), ProfileError> {
        self.verify_dirs()?;
        for name in [MAIN, WAL, SHM, JOURNAL] {
            if let Some(source) = self.sources.iter().find(|file| file.name == name) {
                verify_file(&self.dirs[2], source, deadline)?;
            } else {
                absent(&self.dirs[2], name)?;
            }
        }
        self.verify_dirs()
    }

    fn verify_archive(&self, deadline: Instant) -> Result<(), ProfileError> {
        self.verify_dirs()?;
        verify_record(self.stage()?, "capture.json", self.capture_record()?, &self.capture_bytes, deadline)?;
        for name in [MAIN, WAL, SHM, JOURNAL] {
            if let Some(archive) = self.preserved.iter().find(|file| file.name == name) {
                verify_file(self.archive()?, archive, deadline)?;
            } else { absent(self.archive()?, name)?; }
        }
        self.verify_dirs()
    }

    pub(super) fn scratch_db_path(&self) -> Result<PathBuf, ProfileError> {
        self.verify_scratch_db()?;
        Ok(PathBuf::from(normalized_path(self.scratch_main()?, 0)?))
    }

    pub(super) fn verify_scratch_db(&self) -> Result<(), ProfileError> {
        self.verify_dirs()?;
        check_at(self.scratch()?, MAIN, self.scratch_main()?, self.scratch_identity)?;
        let current = nt_open_shared(Some(&self.scratch()?.file), MAIN, false, true, Some(3))?;
        check_at(self.scratch()?, MAIN, &current, self.scratch_identity)?;
        default_stream_only(&current)?;
        Ok(())
    }

    pub(super) fn verify_scratch_boundary(&self, boundary: ReplayBoundary, deadline: Instant) -> Result<(), ProfileError> {
        self.verify_scratch_db()?;
        verify_handoff(self.scratch()?, &self.scratch_expected, boundary, deadline)?;
        self.verify_scratch_db()
    }

    pub(super) fn seal_clean_scratch(&mut self, deadline: Instant) -> Result<[u8; 32], ProfileError> {
        self.verify_source(deadline)?;
        self.verify_scratch_db()?;
        clean_sidecars(self.scratch()?)?;
        let clean = capture_file(self.scratch()?, MAIN, MAIN_LIMIT, deadline)?.ok_or(ProfileError::IdentityChanged)?;
        if clean.facts.identity != self.scratch_identity || clean.facts.size < 4096 {
            return Err(ProfileError::IdentityChanged);
        }
        self.verify_archive(deadline)?;
        self.sealed = Some(clean.facts.sha256);
        Ok(clean.facts.sha256)
    }

    /// The supplied callback performs only the independently reviewed SQLite
    /// original WAL recovery. No caller may manually remove a sidecar. Any
    /// uncertain outcome leaves the pending marker and archived evidence.
    pub(super) fn commit(mut self, deadline: Instant,
        recover_live: impl FnOnce(&Path, &dyn Fn(ReplayBoundary) -> Result<(), ProfileError>) -> Result<(), ProfileError>,
    ) -> Result<(), ProfileError> {
        self.cleanup_review = false;
        let sealed = self.sealed.ok_or(ProfileError::InvalidRequest)?;
        if self.seal_clean_scratch(deadline)? != sealed { return Err(ProfileError::IdentityChanged); }
        absent(&self.dirs[1], PENDING)?;
        let marker_bytes = serde_json::to_vec(&json!({
            "schemaVersion":1,"purpose":"Sites controller recovery publication intent",
            "captureSha256":hex(&self.binding),"expectedCleanSha256":hex(&sealed),
            "archive":self.stage()?.facts.identity.file.to_string()
        })).map_err(|_| ProfileError::InvalidRequest)?;
        // An exclusive pending marker survives every subsequent error or crash.
        // It also prevents a second owner from performing another live recovery.
        let marker = create_record(&self.dirs[1], PENDING, &marker_bytes, true)?;
        let marker_identity = file_identity(&marker)?;
        let intent = create_record(self.stage()?, "publication-intent.json", &marker_bytes, false)?;

        self.verify_source(deadline)?;
        self.verify_archive(deadline)?;
        let main = &self.sources[0];
        let source_identity = main.facts.identity;
        let live = nt_open_shared(Some(&self.dirs[2].file), MAIN, false, true, Some(3))?;
        check_at(&self.dirs[2], MAIN, &live, source_identity)?;
        let current = hash(&live, MAIN_LIMIT, deadline)?;
        if current.size != main.facts.size || current.sha256 != main.facts.sha256 {
            return Err(ProfileError::IdentityChanged);
        }
        verify_record(&self.dirs[1], PENDING, &marker, &marker_bytes, deadline)?;
        verify_record(self.stage()?, "publication-intent.json", &intent, &marker_bytes, deadline)?;
        self.verify_source(deadline)?;
        let path = PathBuf::from(normalized_path(&live, 0)?);
        let source_expected = self.sources.iter().map(ExpectedFile::from).collect::<Vec<_>>();
        // The source read locks deny competing writers through capture/review.
        // Release those locks solely for SQLite's required WAL/SHM ownership.
        // Retain the exact identity/digest witnesses, then recheck them before
        // open and before checkpoint. The main identity remains pinned.
        self.sources.clear();
        let verify_live = |boundary| {
            deadline_current(deadline)?;
            self.verify_dirs()?;
            check_at(&self.dirs[2], MAIN, &live, source_identity)?;
            let again = nt_open_shared(Some(&self.dirs[2].file), MAIN, false, true, Some(3))?;
            check_at(&self.dirs[2], MAIN, &again, source_identity)?;
            verify_record(&self.dirs[1], PENDING, &marker, &marker_bytes, deadline)?;
            verify_handoff(&self.dirs[2], &source_expected, boundary, deadline)
        };
        verify_live(ReplayBoundary::BeforeOpen)?;
        recover_live(&path, &verify_live)?;
        verify_live(ReplayBoundary::IdentityOnly)?;
        clean_sidecars(&self.dirs[2])?;
        let clean = capture_file(&self.dirs[2], MAIN, MAIN_LIMIT, deadline)?.ok_or(ProfileError::IdentityChanged)?;
        if clean.facts.identity != source_identity || clean.facts.sha256 != sealed {
            return Err(ProfileError::IdentityChanged);
        }
        self.verify_archive(deadline)?;
        verify_record(self.stage()?, "publication-intent.json", &intent, &marker_bytes, deadline)?;
        let complete_bytes = serde_json::to_vec(&json!({
            "schemaVersion":1,"purpose":"Sites controller recovery publication complete",
            "captureSha256":hex(&self.binding),"verifiedClean":clean.facts.json()
        })).map_err(|_| ProfileError::InvalidRequest)?;
        let complete = create_record(self.stage()?, "publication-complete.json", &complete_bytes, false)?;
        verify_record(self.stage()?, "publication-complete.json", &complete, &complete_bytes, deadline)?;
        clean_sidecars(&self.dirs[2])?;
        verify_file(&self.dirs[2], &clean, deadline)?;
        verify_record(&self.dirs[1], PENDING, &marker, &marker_bytes, deadline)?;
        check_at(&self.dirs[1], PENDING, &marker, marker_identity)?;
        // Retire only the exact marker minted by this commit, after durable
        // completion. Captured DB/WAL/SHM and both receipt files stay intact.
        mark_delete_on_close(&marker)?;
        drop(marker);
        absent(&self.dirs[1], PENDING)?;
        self.verify_dirs()?;
        Ok(())
    }

    fn cleanup_cancelled(&mut self, deadline: Instant) -> Result<(), ProfileError> {
        self.cleanup_review = false;
        let sealed = self.sealed.ok_or(ProfileError::InvalidRequest)?;
        // Retire the disposable copy only if the source is still complete and
        // unchanged. A changed/missing source may need the preserved archive.
        self.verify_source(deadline)?;
        self.verify_archive(deadline)?;
        self.verify_scratch_db()?;
        absent(&self.dirs[1], PENDING)?;
        exact_members(self.stage()?, &["original", "scratch", "capture.json"], deadline)?;
        let names = self.preserved.iter().map(|file| file.name).collect::<Vec<_>>();
        exact_members(self.archive()?, &names, deadline)?;
        exact_members(self.scratch()?, &[MAIN], deadline)?;
        let clean = capture_file(self.scratch()?, MAIN, MAIN_LIMIT, deadline)?.ok_or(ProfileError::IdentityChanged)?;
        if clean.facts.identity != self.scratch_identity || clean.facts.sha256 != sealed {
            return Err(ProfileError::IdentityChanged);
        }
        let clean_facts = clean.facts;
        drop(clean);
        let archive_files = self.preserved.iter().map(|file| (file.name, file.facts, file.limit)).collect::<Vec<_>>();
        let record_facts = hash(self.capture_record()?, RECEIPT_LIMIT, deadline)?;
        let archive_id = self.archive()?.facts.identity;
        let scratch_id = self.scratch()?.facts.identity;
        let stage_id = self.stage()?.facts.identity;
        // The captured source handles still deny writes. Drop only handles to
        // our own staged copies so exact delete-access handles can be reopened.
        self.preserved.clear();
        drop(self.scratch_main.take());
        drop(self.capture_record.take());

        for (name, facts, limit) in archive_files {
            remove_minted_file(self.archive()?, name, facts, limit, deadline)?;
        }
        remove_minted_file(self.scratch()?, MAIN, clean_facts, MAIN_LIMIT, deadline)?;
        remove_minted_file(self.stage()?, "capture.json", record_facts, RECEIPT_LIMIT, deadline)?;
        drop(self.archive.take());
        remove_minted_empty_directory(self.stage()?, "original", archive_id, deadline)?;
        drop(self.scratch.take());
        remove_minted_empty_directory(self.stage()?, "scratch", scratch_id, deadline)?;
        drop(self.stage.take());
        remove_minted_empty_directory(&self.dirs[1], &self.stage_name, stage_id, deadline)?;
        self.roots.revalidate()
    }
}

impl Drop for SitesRecoveryFiles {
    fn drop(&mut self) {
        if self.cleanup_review {
            // Cancellation/expiry cannot initiate live recovery. Bound cleanup
            // separately from the expired review deadline; any uncertainty
            // leaves remaining owned evidence counted by the retained quota.
            let _ = self.cleanup_cancelled(Instant::now() + std::time::Duration::from_secs(30));
        }
    }
}
