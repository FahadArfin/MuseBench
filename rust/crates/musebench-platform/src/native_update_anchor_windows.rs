//! Independent, protected receipt anchors under the fixture's stages parent.
//! These append-only anchors never confer installed update authority.
use super::{create_receipt, digest, info, open, ordinary_stream, read_record, File,
    OwnedStagePath, ProfileLease, Rejected, RollbackJournal, RollbackPhase,
    FILE_SHARE_READ, IoStatus, ObjectAttributes, UnicodeString, NtCreateFile};
use crate::protection::{ProtectedBytes, SecretProtector, SecretPurpose};
use serde::{Deserialize, Serialize};
use std::{fs, os::windows::io::{AsRawHandle, FromRawHandle}, path::PathBuf};

const PURPOSE: &str = "MuseBench disposable rollback receipt anchor";
const MAX_HISTORY: usize = 9;
const LIMIT: usize = 16 * 1024;

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AnchorRecord {
    schema_version: u8,
    purpose: String,
    root_identity: String,
    stage_id: String,
    destination_identity: String,
    anchor_identity: String,
    sequence: u8,
    receipt_sha256: String,
    predecessor_sha256: Option<String>,
}

fn valid_digest(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn anchor_name(sequence: u8) -> String { format!("anchor-{sequence:020}.bin") }

// Lifetime is pinned by the native directory handle returned by this exact,
// exclusive relative create. Reparse points and alternate streams are denied.
fn create_directory(parent: &File, name: &str) -> Result<File, Rejected> {
    let mut name: Vec<u16> = name.encode_utf16().collect();
    let length = u16::try_from(name.len() * 2).map_err(|_| Rejected)?;
    let mut unicode = UnicodeString { length, maximum_length: length, buffer: name.as_mut_ptr() };
    let attributes = ObjectAttributes { length: std::mem::size_of::<ObjectAttributes>() as u32,
        root: parent.as_raw_handle(), name: &mut unicode, attributes: 0x40 | 0x1000,
        security: std::ptr::null_mut(), qos: std::ptr::null_mut() };
    let mut handle = std::ptr::null_mut();
    let mut status = IoStatus { status_or_pointer: 0, information: 0 };
    let result = unsafe { NtCreateFile(&mut handle, 0x00120089, &attributes,
        &mut status, std::ptr::null(), 0x10, FILE_SHARE_READ, 2,
        0x20 | 0x1 | 0x00200000, std::ptr::null(), 0) };
    let file = if handle.is_null() || handle as isize == -1 { None }
        else { Some(unsafe { File::from_raw_handle(handle) }) };
    if result != 0 || status.status_or_pointer as i32 != 0 || status.information != 2 { return Err(Rejected); }
    let file = file.ok_or(Rejected)?;
    info(&file, true)?;
    ordinary_stream(&file, true)?;
    Ok(file)
}

fn read_anchor(file: &File) -> Result<AnchorRecord, Rejected> {
    let protected = ProtectedBytes::from_envelope(read_record(file, LIMIT)?);
    let plain = SecretProtector::windows().unprotect(SecretPurpose::LocalProfile, &protected)
        .map_err(|_| Rejected)?;
    let record: AnchorRecord = serde_json::from_slice(plain.expose()).map_err(|_| Rejected)?;
    if serde_json::to_vec(&record).map_err(|_| Rejected)?.as_slice() != plain.expose() { return Err(Rejected); }
    Ok(record)
}

fn sequences(path: &std::path::Path) -> Result<Vec<u8>, Rejected> {
    let mut result = Vec::new();
    for item in fs::read_dir(path).map_err(|_| Rejected)? {
        if result.len() >= MAX_HISTORY { return Err(Rejected); }
        let name = item.map_err(|_| Rejected)?.file_name().into_string().map_err(|_| Rejected)?;
        let sequence = name.strip_prefix("anchor-").and_then(|n| n.strip_suffix(".bin"))
            .and_then(|n| n.parse::<u8>().ok()).ok_or(Rejected)?;
        if name != anchor_name(sequence) { return Err(Rejected); }
        result.push(sequence);
    }
    result.sort_unstable();
    if result.iter().enumerate().any(|(i, &sequence)| sequence as usize != i) { return Err(Rejected); }
    Ok(result)
}

pub(super) struct AnchorStore {
    parent: File,
    directory: File,
    path: PathBuf,
    root_identity: String,
    stage_id: String,
    destination: String,
    anchor_identity: String,
    history: Vec<(File, AnchorRecord)>,
}

impl AnchorStore {
    fn open(lease: &ProfileLease, stage: &OwnedStagePath, destination: &str, create: bool) -> Result<Self, Rejected> {
        lease.verify_owned_stage(stage).map_err(|_| Rejected)?;
        let parent_path = stage.directory().parent().ok_or(Rejected)?;
        let stage_id = stage.directory().file_name().and_then(|n| n.to_str()).ok_or(Rejected)?.to_owned();
        if stage_id.len() != 32 || !stage_id.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
            return Err(Rejected);
        }
        let parent = open(parent_path, true, FILE_SHARE_READ)?;
        // Verify again after pinning the parent used for the independent store.
        lease.verify_owned_stage(stage).map_err(|_| Rejected)?;
        let name = format!(".rollback-anchor-{stage_id}");
        let path = parent_path.join(&name);
        let directory = if create { create_directory(&parent, &name)? } else { open(&path, true, FILE_SHARE_READ)? };
        ordinary_stream(&directory, true)?;
        let anchor_identity = info(&directory, true)?.1;
        let mut result = Self { parent, directory, path, root_identity: lease.receipt().root_identity,
            stage_id, destination: destination.to_owned(), anchor_identity, history: Vec::new() };
        for sequence in sequences(&result.path)? {
            let file = open(&result.path.join(anchor_name(sequence)), false, FILE_SHARE_READ)?;
            let record = read_anchor(&file)?;
            result.validate_next(&record)?;
            result.history.push((file, record));
        }
        if create != result.history.is_empty() { return Err(Rejected); }
        result.verify(lease, stage)?;
        Ok(result)
    }

    pub(super) fn create(lease: &ProfileLease, stage: &OwnedStagePath, destination: &str) -> Result<Self, Rejected> {
        Self::open(lease, stage, destination, true)
    }

    pub(super) fn reopen(lease: &ProfileLease, stage: &OwnedStagePath, destination: &str) -> Result<Self, Rejected> {
        Self::open(lease, stage, destination, false)
    }

    pub(super) fn len(&self) -> usize { self.history.len() }

    pub(super) fn initial(&self) -> Result<&str, Rejected> {
        self.history.first().map(|(_, record)| record.receipt_sha256.as_str()).ok_or(Rejected)
    }

    fn validate_next(&self, record: &AnchorRecord) -> Result<(), Rejected> {
        if self.history.len() >= MAX_HISTORY || record.sequence as usize != self.history.len()
            || record.schema_version != 1 || record.purpose != PURPOSE
            || record.root_identity != self.root_identity || record.stage_id != self.stage_id
            || record.destination_identity != self.destination || record.anchor_identity != self.anchor_identity
            || !valid_digest(&record.receipt_sha256)
            || record.predecessor_sha256.as_deref() != self.history.last().map(|(_, previous)| previous.receipt_sha256.as_str())
        { return Err(Rejected); }
        Ok(())
    }

    pub(super) fn verify(&self, lease: &ProfileLease, stage: &OwnedStagePath) -> Result<(), Rejected> {
        lease.verify_owned_stage(stage).map_err(|_| Rejected)?;
        let parent_path = stage.directory().parent().ok_or(Rejected)?;
        let parent = open(parent_path, true, FILE_SHARE_READ)?;
        let directory = open(&self.path, true, FILE_SHARE_READ)?;
        let (volume, destination) = info(stage.held_directory(), true)?;
        if lease.receipt().root_identity != self.root_identity || destination != self.destination
            || stage.directory().file_name().and_then(|n| n.to_str()) != Some(self.stage_id.as_str())
            || info(&parent, true)? != info(&self.parent, true)?
            || info(&directory, true)? != info(&self.directory, true)?
            || info(&directory, true)?.1 != self.anchor_identity
            || info(&directory, true)?.0 != volume || info(&parent, true)?.0 != volume
            || sequences(&self.path)?.len() != self.history.len()
        { return Err(Rejected); }
        for (file, record) in &self.history {
            if read_anchor(file)? != *record { return Err(Rejected); }
        }
        lease.verify_owned_stage(stage).map_err(|_| Rejected)
    }

    pub(super) fn matches(&self, sequence: u8, journal: &RollbackJournal) -> Result<bool, Rejected> {
        Ok(self.history.get(sequence as usize).is_some_and(|(_, record)|
            journal.sequence() == sequence && journal.binding().transaction_id == self.stage_id
            && journal.binding().destination_identity == self.destination
            && journal.encode().is_ok_and(|bytes| digest(&bytes) == record.receipt_sha256)))
    }

    pub(super) fn append(&mut self, lease: &ProfileLease, stage: &OwnedStagePath,
        previous: Option<&RollbackJournal>, next: &RollbackJournal) -> Result<(), Rejected> {
        self.verify(lease, stage)?;
        if next.binding().transaction_id != self.stage_id || next.binding().destination_identity != self.destination {
            return Err(Rejected);
        }
        let predecessor_sha256 = if let Some(previous) = previous {
            if previous.sequence() as usize + 1 != self.history.len() || !self.matches(previous.sequence(), previous)? {
                return Err(Rejected);
            }
            previous.verify_chain_successor(next)?;
            Some(digest(&previous.encode()?))
        } else {
            if !self.history.is_empty() || next.phase() != RollbackPhase::Prepared { return Err(Rejected); }
            None
        };
        let record = AnchorRecord { schema_version: 1, purpose: PURPOSE.into(), root_identity: self.root_identity.clone(),
            stage_id: self.stage_id.clone(), destination_identity: self.destination.clone(),
            anchor_identity: self.anchor_identity.clone(), sequence: next.sequence(),
            receipt_sha256: digest(&next.encode()?), predecessor_sha256 };
        self.validate_next(&record)?;
        let plain = serde_json::to_vec(&record).map_err(|_| Rejected)?;
        let protected = SecretProtector::windows().protect(SecretPurpose::LocalProfile, &plain).map_err(|_| Rejected)?;
        let bytes = protected.envelope();
        if bytes.len() > LIMIT { return Err(Rejected); }
        // Exclusive creation plus the held fixture write lease is a CAS on the
        // exact next sequence. A failed write leaves unresolved evidence.
        let file = create_receipt(&self.directory, &anchor_name(record.sequence), bytes)?;
        if read_anchor(&file)? != record { return Err(Rejected); }
        self.history.push((file, record));
        self.verify(lease, stage)
    }
}
