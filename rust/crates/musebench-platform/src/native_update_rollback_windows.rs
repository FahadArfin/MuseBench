//! Experimental directory rotation inside a retained disposable fixture stage.
//! No installed-path, process launch, installer or profile activation authority.
use crate::nt_file::{UnicodeString, ObjectAttributes, IoStatusBlock as IoStatus, NtCreateFile, NtSetInformationFile};
use super::{journal::{FixtureRegistryValues, FixtureRollbackMetadata, ObservedState, PayloadIdentity, RollbackBinding, RollbackEffect, RollbackEvent, RollbackJournal, RollbackPhase, RollbackRecovery}, Rejected, RollbackFailure};
use crate::storage::{LeaseMode, OwnedStagePath, ProfileLease};
use sha2::{Digest, Sha256};
use std::{
    ffi::c_void,
    fs::{self, File, OpenOptions},
    io::Write,
    os::windows::{fs::{FileExt, OpenOptionsExt}, io::{AsRawHandle, FromRawHandle}},
    path::Path,
};

#[path = "native_update_anchor_windows.rs"]
mod anchor;
use anchor::AnchorStore;

const OWNER_MARKER: &str = ".rollback-owner.json";
const JOURNAL_LIMIT: usize = 16 * 1024;
const NAMES: [&str; 4] = ["active", "candidate", "backup", "rejected"];
const MAX_ENTRIES: usize = 16_384;
const MAX_BYTES: u64 = 8 * 1024 * 1024 * 1024;
const FILE_SHARE_READ: u32 = 1;
const FILE_SHARE_DELETE: u32 = 4;
const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x00200000;
const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x02000000;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetFileInformationByHandle(handle: *mut c_void, out: *mut u32) -> i32;
    fn GetFileInformationByHandleEx(handle: *mut c_void, class: i32, out: *mut c_void, size: u32) -> i32;
}
#[repr(C)]
struct Rename {
    replace: u8,
    root: *mut c_void,
    name_bytes: u32,
    name: [u16; 16],
}

// BY_HANDLE_FILE_INFORMATION consists of 13 DWORDs, including three
// FILETIMEs (two DWORDs each). The borrowed File owns the handle throughout
// this synchronous call; the aligned stack output is never retained.
fn info(file: &File, directory: bool) -> Result<(u32, String), Rejected> {
    let mut words = [0u32; 13];
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), words.as_mut_ptr()) } == 0
        || words[0] & 0x400 != 0
        || (words[0] & 0x10 != 0) != directory
        || (!directory && words[10] != 1)
    {
        return Err(Rejected);
    }
    Ok((words[7], format!("{:08x}:{:08x}{:08x}", words[7], words[11], words[12])))
}

fn ordinary_stream(file: &File, directory: bool) -> Result<(), Rejected> {
    // The borrowed File and aligned 4096-byte stack buffer live through the
    // synchronous call and parsing. The OS retains neither pointer.
    // FileStreamInfo. Refuse alternate or unverifiable streams. An ordinary
    // directory may have no stream; an ordinary file has exactly ::$DATA.
    let mut buf = [0u64; 512];
    if unsafe { GetFileInformationByHandleEx(file.as_raw_handle(), 7, buf.as_mut_ptr().cast(), 4096) } == 0 {
        // ERROR_HANDLE_EOF means no streams for a directory. Every other
        // error remains a rejection, including EOF for a regular file.
        return if directory && std::io::Error::last_os_error().raw_os_error() == Some(38) {
            Ok(())
        } else { Err(Rejected) };
    }
    let bytes = unsafe { std::slice::from_raw_parts(buf.as_ptr().cast::<u8>(), 4096) };
    let next = u32::from_le_bytes(bytes[..4].try_into().map_err(|_| Rejected)?);
    let length = u32::from_le_bytes(bytes[4..8].try_into().map_err(|_| Rejected)?) as usize;
    if directory && next == 0 && length == 0 { return Ok(()); }
    let expected: Vec<u8> = "::$DATA".encode_utf16().flat_map(u16::to_le_bytes).collect();
    if next != 0 || length != expected.len() || bytes[24..24 + length] != expected {
        return Err(Rejected);
    }
    Ok(())
}

fn open(path: &Path, directory: bool, share: u32) -> Result<File, Rejected> {
    let mut options = OpenOptions::new();
    options.read(true).share_mode(share)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | if directory { FILE_FLAG_BACKUP_SEMANTICS } else { 0 });
    let file = options.open(path).map_err(|_| Rejected)?;
    info(&file, directory)?;
    Ok(file)
}

fn valid_name(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && !name.ends_with(['.', ' '])
        && !name.chars().any(|c| c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
}

fn hash_file(file: &File, size: u64) -> Result<[u8; 32], Rejected> {
    let mut digest = Sha256::new();
    let mut offset = 0;
    let mut buf = [0u8; 65536];
    while offset < size {
        let len = (size - offset).min(buf.len() as u64) as usize;
        let got = file.seek_read(&mut buf[..len], offset).map_err(|_| Rejected)?;
        if got == 0 { return Err(Rejected); }
        digest.update(&buf[..got]);
        offset += got as u64;
    }
    if file.seek_read(&mut buf[..1], offset).map_err(|_| Rejected)? != 0 { return Err(Rejected); }
    Ok(digest.finalize().into())
}

struct Tree {
    hash: Sha256,
    bytes: u64,
    held: Vec<File>,
    uninstaller: Option<String>,
}

impl Tree {
    fn walk(&mut self, path: &Path, prefix: &str, depth: usize, volume: u32) -> Result<(), Rejected> {
        if depth > 32 { return Err(Rejected); }
        let mut entries = fs::read_dir(path).map_err(|_| Rejected)?
            .take(MAX_ENTRIES + 1)
            .map(|item| {
                let item = item.map_err(|_| Rejected)?;
                let name = item.file_name().into_string().map_err(|_| Rejected)?;
                if !valid_name(&name) { return Err(Rejected); }
                Ok((name, item.path()))
            }).collect::<Result<Vec<_>, Rejected>>()?;
        if entries.len() > MAX_ENTRIES { return Err(Rejected); }
        entries.sort_by(|a, b| a.0.cmp(&b.0));
        for (name, child) in entries {
            if self.held.len() >= MAX_ENTRIES { return Err(Rejected); }
            let metadata = fs::symlink_metadata(&child).map_err(|_| Rejected)?;
            let directory = metadata.is_dir();
            // Deny writes and path replacement while checking the complete tree.
            let held = open(&child, directory, FILE_SHARE_READ)?;
            if info(&held, directory)?.0 != volume { return Err(Rejected); }
            ordinary_stream(&held, directory)?;
            let relative = if prefix.is_empty() { name } else { format!("{prefix}/{name}") };
            if relative.len() > 4096 { return Err(Rejected); }
            self.hash.update([if directory { b'D' } else { b'F' }]);
            self.hash.update((relative.len() as u32).to_le_bytes());
            self.hash.update(relative.as_bytes());
            if !directory {
                let length = held.metadata().map_err(|_| Rejected)?.len();
                self.bytes = self.bytes.checked_add(length).ok_or(Rejected)?;
                if self.bytes > MAX_BYTES { return Err(Rejected); }
                self.hash.update(length.to_le_bytes());
                let sha256 = hash_file(&held, length)?;
                self.hash.update(sha256);
                if relative == "Uninstall.exe" {
                    self.uninstaller = Some(sha256.iter().map(|byte| format!("{byte:02x}")).collect::<String>());
                }
            }
            self.held.push(held);
            if directory { self.walk(&child, &relative, depth + 1, volume)?; }
        }
        Ok(())
    }
}

fn scan(path: &Path, root: &File, volume: u32) -> Result<(PayloadIdentity, Vec<File>, Option<String>), Rejected> {
    let (actual_volume, file_identity) = info(root, true)?;
    if actual_volume != volume { return Err(Rejected); }
    ordinary_stream(root, true)?;
    let current = open(path, true, FILE_SHARE_READ | FILE_SHARE_DELETE)?;
    if info(&current, true)?.1 != file_identity { return Err(Rejected); }
    let mut tree = Tree { hash: Sha256::new(), bytes: 0, held: Vec::new(), uninstaller: None };
    tree.hash.update(b"MuseBench experimental package tree v1\0");
    tree.walk(path, "", 0, volume)?;
    if tree.held.is_empty() || info(&current, true)?.1 != file_identity { return Err(Rejected); }
    Ok((PayloadIdentity { file_identity, sha256: format!("{:x}", tree.hash.finalize()) }, tree.held, tree.uninstaller))
}

// Open an exact single component under the held stage. Only the specific
// native name-not-found status establishes absence.
fn open_slot(parent: &File, name: &str) -> Result<Option<File>, Rejected> {
    let mut name: Vec<u16> = name.encode_utf16().collect();
    let len = u16::try_from(name.len() * 2).map_err(|_| Rejected)?;
    let mut unicode = UnicodeString { length: len, maximum_length: len, buffer: name.as_mut_ptr() };
    let attributes = ObjectAttributes { length: std::mem::size_of::<ObjectAttributes>() as u32,
        root: parent.as_raw_handle(), name: &mut unicode, attributes: 0x40 | 0x1000,
        security: std::ptr::null_mut(), qos: std::ptr::null_mut() };
    let mut handle = std::ptr::null_mut();
    let mut status = IoStatus { status_or_pointer: 0, information: 0 };
    // The parent File, UTF-16 allocation, attributes and IO status remain
    // live on this thread through synchronous NtCreateFile (SYNCHRONIZE and
    // FILE_SYNCHRONOUS_IO_NONALERT). A returned handle is owned immediately.
    let result = unsafe { NtCreateFile(&mut handle, 0x00120089 | 0x00010000, &attributes,
        &mut status, std::ptr::null(), 0, FILE_SHARE_READ, 1, 0x20 | 0x1 | 0x00200000,
        std::ptr::null(), 0) };
    let file = if handle.is_null() || handle as isize == -1 { None }
        else { Some(unsafe { File::from_raw_handle(handle) }) };
    if result as u32 == 0xc0000034 && file.is_none() { return Ok(None); }
    if result != 0 || status.status_or_pointer as i32 != 0 { return Err(Rejected); }
    let file = file.ok_or(Rejected)?;
    info(&file, true)?;
    Ok(Some(file))
}

fn rename(parent: &File, source: &File, target: &str) -> Result<(), Rejected> {
    let name: Vec<u16> = target.encode_utf16().collect();
    let mut data = Rename { replace: 0, root: parent.as_raw_handle(), name_bytes: (name.len() * 2) as u32, name: [0; 16] };
    if name.len() > data.name.len() { return Err(Rejected); }
    data.name[..name.len()].copy_from_slice(&name);
    let mut io = IoStatus { status_or_pointer: 0, information: 0 };
    // Both Files own their handles for this synchronous call. The aligned
    // Rename and IO status remain on this thread's stack until it returns.
    let status = unsafe { NtSetInformationFile(source.as_raw_handle(), &mut io,
        (&data as *const Rename).cast(), std::mem::size_of::<Rename>() as u32, 10) };
    if status != 0 || io.status_or_pointer as i32 != 0 { return Err(Rejected); }
    Ok(())
}

fn create_receipt(parent: &File, name: &str, bytes: &[u8]) -> Result<File, Rejected> {
    let mut name: Vec<u16> = name.encode_utf16().collect();
    let len = u16::try_from(name.len() * 2).map_err(|_| Rejected)?;
    let mut unicode = UnicodeString { length: len, maximum_length: len, buffer: name.as_mut_ptr() };
    let attributes = ObjectAttributes { length: std::mem::size_of::<ObjectAttributes>() as u32,
        root: parent.as_raw_handle(), name: &mut unicode, attributes: 0x40 | 0x1000,
        security: std::ptr::null_mut(), qos: std::ptr::null_mut() };
    let mut handle = std::ptr::null_mut();
    let mut status = IoStatus { status_or_pointer: 0, information: 0 };
    // Parent, UTF-16 name, attributes and status outlive this synchronous
    // call. The returned handle transfers to File before write and sync,
    // so every error path closes it without deleting a partial receipt.
    let result = unsafe { NtCreateFile(&mut handle, 1 | 2 | 0x80 | 0x100000, &attributes, &mut status,
        std::ptr::null(), 0x80, FILE_SHARE_READ, 2, 0x20 | 0x40, std::ptr::null(), 0) };
    let file = if handle.is_null() || handle as isize == -1 { None }
        else { Some(unsafe { File::from_raw_handle(handle) }) };
    if result != 0 || status.status_or_pointer as i32 != 0 || status.information != 2 { return Err(Rejected); }
    let mut file = file.ok_or(Rejected)?;
    file.write_all(bytes).map_err(|_| Rejected)?;
    file.sync_all().map_err(|_| Rejected)?;
    Ok(file)
}

struct Observation {
    state: ObservedState,
    roots: [Option<File>; 4],
    children: Vec<File>,
    uninstallers: [Option<String>; 4],
}

impl Observation {
    fn verify_uninstallers(&self, journal: &RollbackJournal) -> Result<(), Rejected> {
        let Some(metadata) = journal.metadata() else { return Ok(()); };
        let binding = journal.binding();
        for (payload, hash) in [&self.state.active, &self.state.candidate, &self.state.backup, &self.state.rejected]
            .into_iter().zip(&self.uninstallers) {
            let expected = match payload {
                Some(payload) if payload.file_identity == binding.original.file_identity => Some(metadata.original_uninstaller_sha256.as_str()),
                Some(payload) if payload.file_identity == binding.candidate.file_identity => Some(metadata.candidate_uninstaller_sha256.as_str()),
                Some(_) => return Err(Rejected),
                None => None,
            };
            if hash.as_deref() != expected { return Err(Rejected); }
        }
        Ok(())
    }
}

fn verify_registry(journal: &RollbackJournal, registry: Option<&Option<FixtureRegistryValues>>) -> Result<(), Rejected> {
    match (journal.metadata(), registry) {
        (None, None) => Ok(()),
        (Some(metadata), Some(observed)) if metadata.accepts_registry(journal.phase(), observed) => Ok(()),
        _ => Err(Rejected),
    }
}

enum Stage<'a> {
    Borrowed(&'a OwnedStagePath),
    Reopened(OwnedStagePath),
}
impl Stage<'_> {
    fn get(&self) -> &OwnedStagePath {
        match self { Self::Borrowed(stage) => stage, Self::Reopened(stage) => stage }
    }
}

fn digest(bytes: &[u8]) -> String { format!("{:x}", Sha256::digest(bytes)) }

fn marker_bytes(lease: &ProfileLease, stage: &OwnedStagePath, destination: &str, initial: &str) -> Result<Vec<u8>, Rejected> {
    if initial.len() != 64 || !initial.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
        return Err(Rejected);
    }
    let stage_id = stage.directory().file_name().and_then(|name| name.to_str()).ok_or(Rejected)?;
    serde_json::to_vec(&serde_json::json!({
        "schemaVersion": 1,
        "purpose": "MuseBench disposable rollback owner",
        "rootIdentity": lease.receipt().root_identity,
        "stageId": stage_id,
        "destinationIdentity": destination,
        "initialReceiptSha256": initial
    })).map_err(|_| Rejected)
}

fn read_record(file: &File, limit: usize) -> Result<Vec<u8>, Rejected> {
    info(file, false)?;
    ordinary_stream(file, false)?;
    let mut bytes = vec![0u8; limit + 1];
    let mut used = 0;
    while used < bytes.len() {
        let got = file.seek_read(&mut bytes[used..], used as u64).map_err(|_| Rejected)?;
        if got == 0 { break; }
        used += got;
    }
    if used > limit { return Err(Rejected); }
    bytes.truncate(used);
    Ok(bytes)
}

fn receipt_name(sequence: u8) -> String { format!("rollback-{sequence:020}.json") }

fn receipt_sequence(name: &str) -> Result<Option<u8>, Rejected> {
    if !name.to_ascii_lowercase().starts_with("rollback-") { return Ok(None); }
    let sequence = name.strip_prefix("rollback-").and_then(|n| n.strip_suffix(".json"))
        .and_then(|n| n.parse::<u8>().ok()).ok_or(Rejected)?;
    if name != receipt_name(sequence) { return Err(Rejected); }
    Ok(Some(sequence))
}

fn validate_receipt_sequences(mut sequences: Vec<u8>) -> Result<Vec<u8>, Rejected> {
    sequences.sort_unstable();
    if sequences.len() > 32 || sequences.iter().copied().enumerate().any(|(i, sequence)| i != sequence as usize) {
        return Err(Rejected);
    }
    Ok(sequences)
}

fn receipt_sequences(stage: &OwnedStagePath) -> Result<Vec<u8>, Rejected> {
    let mut sequences = Vec::new();
    let mut count = 0;
    for item in fs::read_dir(stage.directory()).map_err(|_| Rejected)? {
        count += 1;
        if count > 128 { return Err(Rejected); }
        let item = item.map_err(|_| Rejected)?;
        let name = item.file_name().into_string().map_err(|_| Rejected)?;
        if let Some(sequence) = receipt_sequence(&name)? { sequences.push(sequence); }
    }
    validate_receipt_sequences(sequences)
}

#[cfg(test)]
#[derive(Clone, Copy, PartialEq, Eq)]
enum ApplyFault { BeforeRename, AfterRename, PartialReceipt }

/// Operations synchronously scan and hash bounded fixture trees and perform
/// filesystem writes and flushes on the calling thread. There is no I/O
/// deadline or cancellation guarantee. A host must run this on a worker and
/// retain the owner until the operation returns before shutting it down.
/// This is a live fixture-only capability. It is deliberately not serializable
/// or constructible from a directory string or a persisted journal.
pub struct FixtureRollbackFiles<'a> {
    lease: &'a ProfileLease,
    stage: Stage<'a>,
    volume: u32,
    destination: String,
    journal: RollbackJournal,
    durable: Vec<File>,
    marker: File,
    marker_bytes: Vec<u8>,
    initial_sha256: String,
    anchor: AnchorStore,
    fenced: bool,
    #[cfg(test)]
    fail_next_receipt: bool,
    #[cfg(test)]
    apply_fault: Option<ApplyFault>,
}

impl<'a> FixtureRollbackFiles<'a> {
    /// The caller must stage both unpacked package trees under the exact owned
    /// stage, named active and candidate, and supply independently verified tree
    /// digests. The framing is SHA-256 of the domain string with trailing NUL,
    /// then each entry in depth-first order, siblings sorted by UTF-8 name.
    /// Each entry is D or F, u32 LE full relative path byte length, path bytes
    /// (slash separators), and for files u64 LE length and raw SHA-256 bytes.
    /// Root directory names are omitted. Empty directories are included.
    /// No arbitrary path is accepted.
    pub fn prepare(lease: &'a ProfileLease, stage: &'a OwnedStagePath,
        original_sha256: &str, candidate_sha256: &str) -> Result<Self, Rejected> {
        Self::prepare_inner(lease, stage, original_sha256, candidate_sha256, None, None)
    }

    /// Bind independently reviewed synthetic uninstall registration and root
    /// uninstaller pre/postimages without accessing or modifying the registry.
    pub fn prepare_with_metadata(lease: &'a ProfileLease, stage: &'a OwnedStagePath,
        original_sha256: &str, candidate_sha256: &str, metadata: FixtureRollbackMetadata,
        registry: &Option<FixtureRegistryValues>) -> Result<Self, Rejected> {
        Self::prepare_inner(lease, stage, original_sha256, candidate_sha256, Some(metadata), Some(registry))
    }

    fn prepare_inner(lease: &'a ProfileLease, stage: &'a OwnedStagePath,
        original_sha256: &str, candidate_sha256: &str, metadata: Option<FixtureRollbackMetadata>,
        registry: Option<&Option<FixtureRegistryValues>>) -> Result<Self, Rejected> {
        if lease.receipt().mode != LeaseMode::Write { return Err(Rejected); }
        lease.verify_owned_stage(stage).map_err(|_| Rejected)?;
        let (volume, destination) = info(stage.held_directory(), true)?;
        let transaction_id = stage.directory().file_name().and_then(|n| n.to_str()).ok_or(Rejected)?.to_owned();
        let obs = Self::observe_at(lease, stage, volume)?;
        let original = obs.state.active.clone().ok_or(Rejected)?;
        let candidate = obs.state.candidate.clone().ok_or(Rejected)?;
        if original.sha256 != original_sha256 || candidate.sha256 != candidate_sha256 {
            return Err(Rejected);
        }
        let binding = RollbackBinding { transaction_id, destination_identity: destination.clone(), original, candidate };
        let journal = if let Some(metadata) = metadata {
            RollbackJournal::new_with_metadata(binding, &obs.state, metadata)?
        } else { RollbackJournal::new(binding, &obs.state)? };
        verify_registry(&journal, registry)?;
        obs.verify_uninstallers(&journal)?;
        let initial_sha256 = digest(&journal.encode()?);
        if !receipt_sequences(stage)?.is_empty() { return Err(Rejected); }
        // A failed create/write/flush may leave an anchor, marker or partial
        // receipt. Preserve those files for inspection. No owner is returned
        // and no payload rename occurs during preparation.
        let mut anchor = AnchorStore::create(lease, stage, &destination)?;
        let marker_bytes = marker_bytes(lease, stage, &destination, &initial_sha256)?;
        let marker = create_receipt(stage.held_directory(), OWNER_MARKER, &marker_bytes)?;
        // The fixture lease can be borrowed by more than one caller. Retain
        // an exclusive marker lock for this exact rotation owner as well.
        marker.try_lock().map_err(|_| Rejected)?;
        let durable = vec![Self::persist(stage, &journal)?];
        anchor.append(lease, stage, None, &journal)?;
        lease.verify_owned_stage(stage).map_err(|_| Rejected)?;
        let owner = Self { lease, stage: Stage::Borrowed(stage), volume, destination, journal,
            durable, marker, marker_bytes, initial_sha256, anchor, fenced: false,
            #[cfg(test)] fail_next_receipt: false,
            #[cfg(test)] apply_fault: None };
        owner.verify_receipt()?;
        Ok(owner)
    }

    /// Reacquire a generated disposable stage using its independently stored
    /// Windows-protected receipt history. Reopening never performs a rename.
    pub fn resume_anchored(lease: &'a ProfileLease, stage_id: &str) -> Result<Self, RollbackFailure> {
        Self::resume_inner(lease, stage_id, None, None)
    }

    /// Reopen a metadata-bound fixture with a fresh independent exact registry
    /// observation. Child trees and uninstallers are independently reopened.
    pub fn resume_anchored_with_metadata(lease: &'a ProfileLease, stage_id: &str,
        registry: &Option<FixtureRegistryValues>) -> Result<Self, RollbackFailure> {
        Self::resume_inner(lease, stage_id, None, Some(registry))
    }

    /// A caller with independently retained digests can also require them.
    /// They supplement the durable anchor; they cannot substitute for it.
    pub fn resume(lease: &'a ProfileLease, stage_id: &str,
        initial_receipt_sha256: &str, latest_receipt_sha256: &str) -> Result<Self, RollbackFailure> {
        Self::resume_inner(lease, stage_id, Some((initial_receipt_sha256, latest_receipt_sha256)), None)
    }

    // Like preparation, reopening performs synchronous bounded scans on
    // the caller. It may append a verified confirmation or fence; callers must
    // wait for completion and preserve the stage on failure.
    fn resume_inner(lease: &'a ProfileLease, stage_id: &str,
        witness: Option<(&str, &str)>, registry: Option<&Option<FixtureRegistryValues>>) -> Result<Self, RollbackFailure> {
        if lease.receipt().mode != LeaseMode::Write { return Err(Rejected.into()); }
        let stage = lease.reopen_stage(stage_id).map_err(|_| Rejected)?;
        let (volume, destination) = info(stage.held_directory(), true)?;
        let anchor = AnchorStore::reopen(lease, &stage, &destination)?;
        let initial_sha256 = anchor.initial()?.to_owned();
        if witness.is_some_and(|(initial, _)| initial != initial_sha256) { return Err(Rejected.into()); }
        let marker_bytes = marker_bytes(lease, &stage, &destination, &initial_sha256)?;
        let marker = open(&stage.directory().join(OWNER_MARKER), false, FILE_SHARE_READ)?;
        marker.try_lock().map_err(|_| Rejected)?;
        if read_record(&marker, JOURNAL_LIMIT)? != marker_bytes { return Err(Rejected.into()); }

        let sequences = receipt_sequences(&stage)?;
        if sequences.len() < anchor.len() || sequences.len() > anchor.len() + 1 { return Err(Rejected.into()); }
        let mut durable = Vec::new();
        let mut current: Option<RollbackJournal> = None;
        for sequence in sequences {
            let file = open(&stage.directory().join(receipt_name(sequence)), false, FILE_SHARE_READ)?;
            let bytes = read_record(&file, JOURNAL_LIMIT)?;
            let journal = RollbackJournal::decode(&bytes)?;
            if journal.encode()? != bytes || journal.sequence() != sequence
                || journal.binding().destination_identity != destination
                || journal.binding().transaction_id != stage_id {
                return Err(Rejected.into());
            }
            if let Some(previous) = &current {
                previous.verify_chain_successor(&journal)?;
            } else if journal.phase() != RollbackPhase::Prepared || digest(&bytes) != initial_sha256 {
                return Err(Rejected.into());
            }
            if (sequence as usize) < anchor.len() && !anchor.matches(sequence, &journal)? { return Err(Rejected.into()); }
            durable.push(file);
            current = Some(journal);
        }
        let mut owner = Self { lease, stage: Stage::Reopened(stage), volume, destination,
            journal: current.ok_or(Rejected)?, durable, marker, marker_bytes,
            initial_sha256, anchor, fenced: false,
            #[cfg(test)] fail_next_receipt: false,
            #[cfg(test)] apply_fault: None };
        verify_registry(&owner.journal, registry)?;
        let unanchored = owner.durable.len() == owner.anchor.len() + 1;
        let current_sha256 = digest(&owner.journal.encode()?);
        let witness_behind = witness.is_some_and(|(_, latest)| latest != current_sha256);
        let preceding_intent = if unanchored || witness_behind {
            let index = owner.durable.len().checked_sub(2).ok_or(Rejected)?;
            let bytes = read_record(&owner.durable[index], JOURNAL_LIMIT)?;
            if witness_behind && witness.is_some_and(|(_, latest)| digest(&bytes) != latest) { return Err(Rejected.into()); }
            let intent = RollbackJournal::decode(&bytes)?;
            let confirmation = intent.pending_confirmation().ok_or(Rejected)?;
            if owner.journal.event() != Some(confirmation) { return Err(Rejected.into()); }
            intent.verify_chain_successor(&owner.journal)?;
            Some((intent, confirmation))
        } else { None };

        // A corrupt or incomplete chain never constructs a capability. A
        // fully anchored chain with an uncertain layout remains inspectable
        // but is fenced. An unanchored confirmation requires positive proof
        // and must never itself authorize a new journal write on failure.
        let observed = match Self::observe_at(lease, owner.stage.get(), volume) {
            Ok(observed) => observed,
            Err(_) if preceding_intent.is_some() => return Err(Rejected.into()),
            Err(_) => { owner.fence()?; return Ok(owner); }
        };
        if observed.verify_uninstallers(&owner.journal).is_err() {
            if preceding_intent.is_some() { return Err(Rejected.into()); }
            owner.fence()?;
            return Ok(owner);
        }
        if let Some((intent, confirmation)) = preceding_intent {
            if intent.classify_recovery(&observed.state)? != RollbackRecovery::ConfirmEffect(confirmation) {
                return Err(Rejected.into());
            }
            intent.verify_successor(&owner.journal, confirmation, &observed.state)?;
            if !owner.journal.matches_observed(&observed.state) { return Err(Rejected.into()); }
            if unanchored {
                owner.anchor.append(lease, owner.stage.get(), Some(&intent), &owner.journal)?;
            }
        }
        owner.verify_receipt()?;
        match owner.journal.classify_recovery(&observed.state)? {
            RollbackRecovery::Stable | RollbackRecovery::PendingEffect(_) => {}
            RollbackRecovery::ConfirmEffect(event) => {
                // Exact post-layout proves a rename already happened. Append
                // only the corresponding confirmation, never repeat the effect.
                let next = owner.journal.recovery_successor(&observed.state)?.ok_or(Rejected)?;
                owner.journal.verify_successor(&next, event, &observed.state)?;
                verify_registry(&next, registry)?;
                if owner.append_transition(next).is_err() { owner.fence()?; }
            }
            RollbackRecovery::Terminal => {
                owner.fenced = owner.journal.phase() == RollbackPhase::Fenced;
            }
            RollbackRecovery::FenceRequired => owner.fence()?,
        }
        Ok(owner)
    }

    /// Initial digest for independent fixture observations.
    pub fn initial_receipt_sha256(&self) -> &str { &self.initial_sha256 }

    /// Latest digest for independent fixture observations. The owner itself
    /// checks the durable protected anchor before authorizing transitions.
    pub fn latest_receipt_sha256(&self) -> Result<String, Rejected> {
        self.verify_receipt()?;
        Ok(digest(&self.journal.encode()?))
    }

    /// True when the owner cannot authorize further effects, including a
    /// terminal layout mismatch that cannot amend the historical receipt.
    pub fn is_fenced(&self) -> bool { self.fenced }


    fn observe_at(lease: &ProfileLease, stage: &OwnedStagePath, volume: u32) -> Result<Observation, Rejected> {
        lease.verify_owned_stage(stage).map_err(|_| Rejected)?;
        let mut roots: [Option<File>; 4] = std::array::from_fn(|_| None);
        let mut entries: [Option<PayloadIdentity>; 4] = std::array::from_fn(|_| None);
        let mut uninstallers: [Option<String>; 4] = std::array::from_fn(|_| None);
        let mut children = Vec::new();
        for (index, name) in NAMES.iter().enumerate() {
            let path = stage.directory().join(name);
            let Some(root) = open_slot(stage.held_directory(), name)? else { continue; };
            let (payload, held, uninstaller) = scan(&path, &root, volume)?;
            roots[index] = Some(root);
            entries[index] = Some(payload);
            uninstallers[index] = uninstaller;
            children.extend(held);
        }
        lease.verify_owned_stage(stage).map_err(|_| Rejected)?;
        let [active, candidate, backup, rejected] = entries;
        Ok(Observation { state: ObservedState { active, candidate, backup, rejected }, roots, children, uninstallers })
    }

    fn persist(stage: &OwnedStagePath, journal: &RollbackJournal) -> Result<File, Rejected> {
        let bytes = journal.encode()?;
        let name = receipt_name(journal.sequence());
        create_receipt(stage.held_directory(), &name, &bytes)
    }

    fn verify_receipt(&self) -> Result<(), Rejected> {
        let stage = self.stage.get();
        self.lease.verify_owned_stage(stage).map_err(|_| Rejected)?;
        if info(stage.held_directory(), true)?.1 != self.destination
            || read_record(&self.marker, JOURNAL_LIMIT)? != self.marker_bytes
            || marker_bytes(self.lease, stage, &self.destination, &self.initial_sha256)? != self.marker_bytes {
            return Err(Rejected);
        }
        let sequences = receipt_sequences(stage)?;
        if sequences.len() != self.durable.len()
            || sequences.last().copied() != Some(self.journal.sequence()) {
            return Err(Rejected);
        }
        let mut previous: Option<RollbackJournal> = None;
        for (sequence, file) in self.durable.iter().enumerate() {
            let bytes = read_record(file, JOURNAL_LIMIT)?;
            let current = RollbackJournal::decode(&bytes)?;
            if current.encode()? != bytes || current.sequence() as usize != sequence {
                return Err(Rejected);
            }
            if let Some(prior) = &previous {
                prior.verify_chain_successor(&current)?;
            } else if current.phase() != RollbackPhase::Prepared || digest(&bytes) != self.initial_sha256 {
                return Err(Rejected);
            }
            previous = Some(current);
        }
        if previous.as_ref() != Some(&self.journal) || self.anchor.len() != self.durable.len()
            || !self.anchor.matches(self.journal.sequence(), &self.journal)? { return Err(Rejected); }
        self.anchor.verify(self.lease, stage)?;
        Ok(())
    }

    fn append_transition(&mut self, next: RollbackJournal) -> Result<(), Rejected> {
        self.verify_receipt()?;
        self.journal.verify_chain_successor(&next)?;
        // Exercise the same failed persistence path without changing filesystem
        // permissions or touching any non-fixture profile.
        #[cfg(test)]
        if std::mem::take(&mut self.fail_next_receipt) { return Err(Rejected); }
        #[cfg(test)]
        if self.apply_fault == Some(ApplyFault::PartialReceipt) {
            self.apply_fault = None;
            let bytes = next.encode()?;
            // Simulate a short write with a durable but undecodable new name.
            // The receipt must remain as evidence and must never authorize a rename.
            drop(create_receipt(self.stage.get().held_directory(), &receipt_name(next.sequence()), &bytes[..bytes.len() / 2])?);
            return Err(Rejected);
        }
        let durable = Self::persist(self.stage.get(), &next)?;
        // A receipt is never action authority until the independent store
        // has durably accepted its exact predecessor and successor.
        self.anchor.append(self.lease, self.stage.get(), Some(&self.journal), &next)?;
        self.journal = next;
        self.durable.push(durable);
        Ok(())
    }

    pub fn journal(&self) -> &RollbackJournal { &self.journal }

    /// Persist a witnessed transition before executing any subsequent effect.
    pub fn advance(&mut self, event: RollbackEvent) -> Result<(), RollbackFailure> {
        self.advance_inner(event, None)
    }

    pub fn advance_with_metadata(&mut self, event: RollbackEvent, registry: &Option<FixtureRegistryValues>) -> Result<(), RollbackFailure> {
        self.advance_inner(event, Some(registry))
    }

    fn advance_inner(&mut self, event: RollbackEvent, registry: Option<&Option<FixtureRegistryValues>>) -> Result<(), RollbackFailure> {
        if self.fenced { return Err(Rejected.into()); }
        verify_registry(&self.journal, registry)?;
        if let Err(error) = self.verify_receipt() {
            self.fence()?;
            return Err(error.into());
        }
        if event == RollbackEvent::Fence {
            self.fence()?;
            return if self.journal.phase() == super::journal::RollbackPhase::Fenced { Ok(()) } else { Err(Rejected.into()) };
        }
        let observed = match Self::observe_at(self.lease, self.stage.get(), self.volume) {
            Ok(observed) => observed,
            Err(error) => { self.fence()?; return Err(error.into()); }
        };
        if let Err(error) = observed.verify_uninstallers(&self.journal) { self.fence()?; return Err(error.into()); }
        let next = match self.journal.transition(event, &observed.state) {
            Ok(next) => next,
            Err(error) => { self.fence()?; return Err(error.into()); }
        };
        if let Err(error) = self.journal.verify_successor(&next, event, &observed.state) {
            self.fence()?;
            return Err(error.into());
        }
        verify_registry(&next, registry)?;
        let result = self.append_transition(next);
        if result.is_err() { self.fence()?; }
        result.map_err(Into::into)
    }

    /// Perform exactly the currently persisted intent. A mismatch or failure
    /// fences this live capability; no automatic restore or retry is attempted.
    pub fn apply_intent(&mut self) -> Result<(), RollbackFailure> {
        self.apply_inner(None)
    }

    pub fn apply_intent_with_metadata(&mut self, registry: &Option<FixtureRegistryValues>) -> Result<(), RollbackFailure> {
        self.apply_inner(Some(registry))
    }

    fn apply_inner(&mut self, registry: Option<&Option<FixtureRegistryValues>>) -> Result<(), RollbackFailure> {
        if self.fenced { return Err(Rejected.into()); }
        verify_registry(&self.journal, registry)?;
        let result = self.apply_checked(registry);
        if result.is_err() { self.fence()?; }
        result.map_err(Into::into)
    }

    fn fence(&mut self) -> Result<(), RollbackFailure> {
        self.fenced = true;
        // A live fence alone cannot authorize recovery after process loss.
        // Require the receipt and independent anchor to accept the fence.
        self.verify_receipt().map_err(|_| RollbackFailure::FencePersistenceFailed)?;
        if self.journal.phase() == RollbackPhase::Fenced { return Ok(()); }
        let next = self.journal.transition(RollbackEvent::Fence, &ObservedState::default())
            .map_err(|_| RollbackFailure::FencePersistenceFailed)?;
        self.append_transition(next).map_err(|_| RollbackFailure::FencePersistenceFailed)
    }

    fn apply_checked(&mut self, registry: Option<&Option<FixtureRegistryValues>>) -> Result<(), Rejected> {
        self.verify_receipt()?;
        let observed = Self::observe_at(self.lease, self.stage.get(), self.volume)?;
        observed.verify_uninstallers(&self.journal)?;
        let effect = self.journal.authorize_effect(&observed.state)?;
        let (from, to, confirmation) = match effect {
            RollbackEffect::MoveActiveToBackup => (0, 2, RollbackEvent::ConfirmBackup),
            RollbackEffect::MoveCandidateToActive => (1, 0, RollbackEvent::ConfirmActivation),
            RollbackEffect::MoveActiveToRejected => (0, 3, RollbackEvent::ConfirmRejected),
            RollbackEffect::MoveBackupToActive => (2, 0, RollbackEvent::ConfirmRestored),
        };
        // Windows can reject directory rotation while descendants remain
        // open. Keep both tree root handles and the fixture stage pinned,
        // release descendant locks only for the individual rename, and
        // independently verify every file and directory again afterwards.
        // A noncooperating writer can force a fence, not a verified activation.
        let Observation { roots, children, .. } = observed;
        drop(children);
        self.verify_receipt()?;
        #[cfg(test)]
        if self.apply_fault == Some(ApplyFault::BeforeRename) {
            self.apply_fault = None;
            return Err(Rejected);
        }
        rename(self.stage.get().held_directory(), roots[from].as_ref().ok_or(Rejected)?, NAMES[to])?;
        #[cfg(test)]
        if self.apply_fault == Some(ApplyFault::AfterRename) {
            self.apply_fault = None;
            return Err(Rejected);
        }
        drop(roots);
        let post = Self::observe_at(self.lease, self.stage.get(), self.volume)?;
        self.verify_receipt()?;
        let next = self.journal.transition(confirmation, &post.state)?;
        self.journal.verify_successor(&next, confirmation, &post.state)?;
        post.verify_uninstallers(&next)?;
        verify_registry(&next, registry)?;
        self.append_transition(next)
    }
}

#[cfg(test)]
mod split_receipt_tests {
    use super::*;
    use crate::storage::FixtureCapability;
    use std::path::PathBuf;

    struct Temp(PathBuf);
    impl Temp {
        fn new() -> Self {
            let mut nonce = [0u8; 16];
            getrandom::fill(&mut nonce).unwrap();
            let root = std::env::temp_dir().join(format!("musebench-split-{:032x}", u128::from_le_bytes(nonce)));
            fs::create_dir(&root).unwrap();
            fs::write(root.join("migration-fixture.json"), br#"{"schemaVersion":1,"purpose":"MuseBench disposable storage migration fixture"}"#).unwrap();
            Self(root)
        }
        fn lease(&self, existing: bool) -> ProfileLease {
            let cap = FixtureCapability::open(&self.0).unwrap();
            if existing { ProfileLease::acquire_existing_write(cap).unwrap() }
            else { ProfileLease::acquire(cap, LeaseMode::Write).unwrap() }
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); }
    }
    fn tree_digest(content: &[u8]) -> String {
        let mut hash = Sha256::new();
        hash.update(b"MuseBench experimental package tree v1\0");
        hash.update([b'F']);
        hash.update(7u32.to_le_bytes());
        hash.update(b"app.bin");
        hash.update((content.len() as u64).to_le_bytes());
        hash.update(Sha256::digest(content));
        format!("{:x}", hash.finalize())
    }

    #[test]
    fn interrupted_rollback_publication_preserves_payload_and_fences() {
        for fault in [ApplyFault::BeforeRename, ApplyFault::AfterRename, ApplyFault::PartialReceipt] {
            let temp = Temp::new();
            let (id, base) = {
                let lease = temp.lease(false);
                let stage = lease.new_stage().unwrap();
                let base = stage.directory().to_path_buf();
                let id = base.file_name().unwrap().to_str().unwrap().to_owned();
                for (name, bytes) in [("active", b"old".as_slice()), ("candidate", b"new".as_slice())] {
                    fs::create_dir(base.join(name)).unwrap();
                    fs::write(base.join(name).join("app.bin"), bytes).unwrap();
                }
                let mut owner = FixtureRollbackFiles::prepare(&lease, &stage, &tree_digest(b"old"), &tree_digest(b"new")).unwrap();
                owner.advance(RollbackEvent::BeginBackup).unwrap();
                owner.apply_fault = Some(fault);
                let result = owner.apply_intent();
                assert!(result.is_err());
                assert!(owner.is_fenced());
                assert!(owner.apply_intent().is_err());
                if fault == ApplyFault::PartialReceipt {
                    assert_eq!(result, Err(RollbackFailure::FencePersistenceFailed));
                }
                let old = if fault == ApplyFault::BeforeRename { "active" } else { "backup" };
                assert_eq!(fs::read(base.join(old).join("app.bin")).unwrap(), b"old");
                assert_eq!(fs::read(base.join("candidate/app.bin")).unwrap(), b"new");
                (id, base)
            };
            let lease = temp.lease(true);
            let resumed = FixtureRollbackFiles::resume_anchored(&lease, &id);
            if fault == ApplyFault::PartialReceipt { assert!(resumed.is_err()); }
            if let Ok(owner) = resumed { assert!(owner.is_fenced()); }
            let old = if fault == ApplyFault::BeforeRename { "active" } else { "backup" };
            assert_eq!(fs::read(base.join(old).join("app.bin")).unwrap(), b"old");
            assert_eq!(fs::read(base.join("candidate/app.bin")).unwrap(), b"new");
        }
    }

    #[test]
    fn unconfirmed_durable_fence_reports_recovery_required() {
        let temp = Temp::new();
        let lease = temp.lease(false);
        let stage = lease.new_stage().unwrap();
        let base = stage.directory();
        for (name, bytes) in [("active", b"old".as_slice()), ("candidate", b"new".as_slice())] {
            fs::create_dir(base.join(name)).unwrap();
            fs::write(base.join(name).join("app.bin"), bytes).unwrap();
        }
        let mut owner = FixtureRollbackFiles::prepare(&lease, &stage, &tree_digest(b"old"), &tree_digest(b"new")).unwrap();
        // Simulate a live journal that no longer agrees with its durable receipt.
        let observation = FixtureRollbackFiles::observe_at(&lease, &stage, owner.volume).unwrap();
        owner.journal = owner.journal.transition(RollbackEvent::BeginBackup, &observation.state).unwrap();
        drop(observation);
        assert_eq!(owner.advance(RollbackEvent::Fence), Err(RollbackFailure::FencePersistenceFailed));
        assert!(owner.is_fenced());
        assert!(base.join("active/app.bin").exists());
        assert!(!base.join("backup").exists());
    }

    #[test]
    fn failed_fence_preserves_durable_intent_across_restart() {
        let temp = Temp::new();
        let (id, base, intent_digest) = {
            let lease = temp.lease(false);
            let stage = lease.new_stage().unwrap();
            let base = stage.directory().to_path_buf();
            let id = base.file_name().unwrap().to_str().unwrap().to_owned();
            for (name, bytes) in [("active", b"old".as_slice()), ("candidate", b"new".as_slice())] {
                fs::create_dir(base.join(name)).unwrap();
                fs::write(base.join(name).join("app.bin"), bytes).unwrap();
            }
            let mut owner = FixtureRollbackFiles::prepare(&lease, &stage, &tree_digest(b"old"), &tree_digest(b"new")).unwrap();
            owner.advance(RollbackEvent::BeginBackup).unwrap();
            let intent_digest = owner.latest_receipt_sha256().unwrap();
            owner.fail_next_receipt = true;
            // An invalid transition attempts to fence. A failed fence must
            // override the original rejection and retain the live fence.
            assert_eq!(owner.advance(RollbackEvent::ConfirmActivation), Err(RollbackFailure::FencePersistenceFailed));
            assert!(owner.is_fenced());
            assert_eq!(owner.journal().phase(), RollbackPhase::BackupIntent);
            assert_eq!(owner.latest_receipt_sha256().unwrap(), intent_digest);
            assert_eq!(owner.apply_intent(), Err(RollbackFailure::Rejected));
            (id, base, intent_digest)
        };
        let lease = temp.lease(true);
        let owner = FixtureRollbackFiles::resume_anchored(&lease, &id).unwrap();
        assert_eq!(owner.journal().phase(), RollbackPhase::BackupIntent);
        assert_eq!(owner.latest_receipt_sha256().unwrap(), intent_digest);
        assert_eq!(fs::read(base.join("active/app.bin")).unwrap(), b"old");
        assert_eq!(fs::read(base.join("candidate/app.bin")).unwrap(), b"new");
        assert!(!base.join("backup").exists());
    }

    #[test]
    fn unanchored_confirmation_requires_exact_observed_effect() {
        for valid in [true, false] {
            let temp = Temp::new();
            let (id, base) = {
                let lease = temp.lease(false);
                let stage = lease.new_stage().unwrap();
                let base = stage.directory().to_path_buf();
                let id = base.file_name().unwrap().to_str().unwrap().to_owned();
                for (name, bytes) in [("active", b"old".as_slice()), ("candidate", b"new".as_slice())] {
                    fs::create_dir(base.join(name)).unwrap();
                    fs::write(base.join(name).join("app.bin"), bytes).unwrap();
                }
                let mut owner = FixtureRollbackFiles::prepare(&lease, &stage, &tree_digest(b"old"), &tree_digest(b"new")).unwrap();
                owner.advance(RollbackEvent::BeginBackup).unwrap();
                fs::rename(base.join("active"), base.join("backup")).unwrap();
                let observation = FixtureRollbackFiles::observe_at(&lease, &stage, owner.volume).unwrap();
                let confirmation = owner.journal.recovery_successor(&observation.state).unwrap().unwrap();
                drop(observation);
                // Simulate loss after durable receipt creation, before anchor append.
                drop(FixtureRollbackFiles::persist(&stage, &confirmation).unwrap());
                drop(owner);
                if !valid { fs::rename(base.join("backup"), base.join("active")).unwrap(); }
                (id, base)
            };
            let lease = temp.lease(true);
            let resumed = FixtureRollbackFiles::resume_anchored(&lease, &id);
            if valid {
                let owner = resumed.unwrap();
                assert_eq!(owner.journal().phase(), RollbackPhase::BackedUp);
                assert!(!owner.is_fenced());
                assert_eq!(fs::read(base.join("backup/app.bin")).unwrap(), b"old");
                assert!(!base.join("active").exists());
            } else {
                assert!(resumed.is_err());
                assert_eq!(fs::read(base.join("active/app.bin")).unwrap(), b"old");
                assert!(!base.join("backup").exists());
            }
            assert_eq!(fs::read(base.join("candidate/app.bin")).unwrap(), b"new");
        }
    }
}
#[cfg(test)]
mod receipt_inventory_tests {
    use super::*;
    use crate::storage::FixtureCapability;
    use std::path::PathBuf;

    struct Temp(PathBuf);
    impl Temp {
        fn new() -> Self {
            let mut nonce = [0u8; 16];
            getrandom::fill(&mut nonce).unwrap();
            let path = std::env::temp_dir().join(format!("musebench-receipts-{:032x}", u128::from_le_bytes(nonce)));
            fs::create_dir(&path).unwrap();
            fs::write(path.join("migration-fixture.json"), br#"{"schemaVersion":1,"purpose":"MuseBench disposable storage migration fixture"}"#).unwrap();
            Self(path)
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); }
    }

    #[test]
    fn receipt_inventory_boundaries_preserve_staged_payloads() {
        assert!(validate_receipt_sequences(vec![0, 0]).is_err());
        assert!(validate_receipt_sequences(vec![0, 2]).is_err());
        assert!(receipt_sequence("ROLLBACK-00000000000000000000.json").is_err());
        assert!(receipt_sequence("rollback-0.json").is_err());
        assert!(receipt_sequence("rollback-00000000000000000000.JSON").is_err());
        assert!(receipt_sequence("rollback-invalid.json").is_err());
        let temp = Temp::new();
        let cap = FixtureCapability::open(&temp.0).unwrap();
        let lease = ProfileLease::acquire(cap, LeaseMode::Write).unwrap();
        let stage = lease.new_stage().unwrap();
        let base = stage.directory();
        for (name, bytes) in [("active", b"old".as_slice()), ("candidate", b"new".as_slice())] {
            fs::create_dir(base.join(name)).unwrap();
            fs::write(base.join(name).join("app.bin"), bytes).unwrap();
        }
        for sequence in 0..32 {
            fs::write(base.join(receipt_name(sequence)), b"fixture").unwrap();
        }
        // This checks inventory acceptance only. Journal decoding and chain
        // verification independently require valid transitions and receipts.
        assert_eq!(receipt_sequences(&stage).unwrap(), (0..32).collect::<Vec<_>>());
        fs::write(base.join(receipt_name(32)), b"extra").unwrap();
        assert!(receipt_sequences(&stage).is_err());
        assert!(FixtureRollbackFiles::prepare(&lease, &stage, &tree_hash_for_inventory(b"old"), &tree_hash_for_inventory(b"new")).is_err());
        fs::remove_file(base.join(receipt_name(32))).unwrap();
        fs::remove_file(base.join(receipt_name(7))).unwrap();
        assert!(receipt_sequences(&stage).is_err());
        fs::write(base.join(receipt_name(7)), b"fixture").unwrap();
        for index in 0..128 {
            fs::write(base.join(format!("unrelated-{index}")), b"fixture").unwrap();
        }
        assert!(receipt_sequences(&stage).is_err());
        assert_eq!(fs::read(base.join("active/app.bin")).unwrap(), b"old");
        assert_eq!(fs::read(base.join("candidate/app.bin")).unwrap(), b"new");
        assert!(!base.join("backup").exists());
    }

    fn tree_hash_for_inventory(content: &[u8]) -> String {
        let mut hash = Sha256::new();
        hash.update(b"MuseBench experimental package tree v1\0");
        hash.update([b'F']);
        hash.update(7u32.to_le_bytes());
        hash.update(b"app.bin");
        hash.update((content.len() as u64).to_le_bytes());
        hash.update(Sha256::digest(content));
        format!("{:x}", hash.finalize())
    }
}
