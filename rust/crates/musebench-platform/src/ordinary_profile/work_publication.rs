// The original Work owner stages and flushes the temporary; this module can
// publish only the fixed journal siblings under the retained item lease.
use super::*;
use sha2::{Digest, Sha256};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkPublicationPhase {
    Snapshot,
    Backup,
    Pointer,
    Mirror,
    Manifest,
}
#[derive(Debug)]
pub enum WorkPublicationError {
    Invalid,
    Unavailable,
    Unknown,
}
#[derive(Debug)]
pub struct WorkPublicationReceipt {
    pub phase: WorkPublicationPhase,
    pub revision: u64,
    pub bytes: u64,
    pub sha256: [u8; 32],
}
pub(super) enum DestinationBefore {
    Absent,
    Present {
        identity: Identity,
        bytes: u64,
        sha256: [u8; 32],
    },
}

#[repr(C)]
struct Rename {
    replace: u8,
    root: *mut c_void,
    name_bytes: u32,
    name: [u16; 128],
}

fn open_read(parent: &File, name: &str, rename: bool) -> Result<File, WorkPublicationError> {
    let mut wide: Vec<u16> = name.encode_utf16().collect();
    let length = u16::try_from(wide.len() * 2).map_err(|_| WorkPublicationError::Invalid)?;
    let mut unicode = UnicodeString {
        length,
        maximum_length: length,
        buffer: wide.as_mut_ptr(),
    };
    let attributes = ObjectAttributes {
        length: std::mem::size_of::<ObjectAttributes>() as u32,
        root: parent.as_raw_handle(),
        name: &mut unicode,
        attributes: OBJ_CASE_INSENSITIVE | OBJ_DONT_REPARSE,
        security: std::ptr::null_mut(),
        qos: std::ptr::null_mut(),
    };
    let mut handle = std::ptr::null_mut();
    let mut io = IoStatusBlock {
        status_or_pointer: 0,
        information: 0,
    };
    let access = 1 | READ_ATTRIBUTES | SYNCHRONIZE | if rename { 0x10000 } else { 0 };
    // Deny another writer or deleter during validation and handle-relative rename.
    let status = unsafe {
        NtCreateFile(
            &mut handle,
            access,
            &attributes,
            &mut io,
            std::ptr::null(),
            0x80,
            1,
            FILE_OPEN,
            SYNCHRONOUS_NONALERT | FILE_NON_DIRECTORY,
            std::ptr::null(),
            0,
        )
    };
    let file = if !handle.is_null() && handle as isize != -1 {
        Some(unsafe { File::from_raw_handle(handle) })
    } else {
        None
    };
    if status != 0 || io.status_or_pointer as i32 != 0 || io.information != 1 {
        return Err(WorkPublicationError::Unavailable);
    }
    file.ok_or(WorkPublicationError::Unavailable)
}
fn checked_bytes(
    file: &File,
    expected: u64,
    digest: [u8; 32],
) -> Result<Vec<u8>, WorkPublicationError> {
    let id = file_identity(file).map_err(|_| WorkPublicationError::Unavailable)?;
    check_regular(file, id).map_err(|_| WorkPublicationError::Unavailable)?;
    if file
        .metadata()
        .map_err(|_| WorkPublicationError::Unavailable)?
        .len()
        != expected
    {
        return Err(WorkPublicationError::Invalid);
    }
    let mut bytes = vec![0; expected as usize];
    let mut pos = 0;
    while pos < bytes.len() {
        let n = file
            .seek_read(&mut bytes[pos..], pos as u64)
            .map_err(|_| WorkPublicationError::Unavailable)?;
        if n == 0 {
            return Err(WorkPublicationError::Unavailable);
        }
        pos += n;
    }
    if file
        .metadata()
        .map_err(|_| WorkPublicationError::Unavailable)?
        .len()
        != expected
        || <[u8; 32]>::from(Sha256::digest(&bytes)) != digest
    {
        return Err(WorkPublicationError::Invalid);
    }
    Ok(bytes)
}
/// The scoped Work import has already held and verified the selected item's previous catalog.
#[derive(Clone,Copy)]
pub(super) enum CatalogSlot{Assets,Templates,Brands,LegacyPreview,ProviderJobs}
impl CatalogSlot{
    pub(super) fn leaf(self,lease:&OrdinaryWorkWriteLease)->String{match self{Self::ProviderJobs=>"provider-jobs.json".into(),Self::Assets=>"catalog.json".into(),Self::Templates=>"templates.json".into(),Self::Brands=>"brand-kits.json".into(),Self::LegacyPreview=>format!("{}.json",lease.item_id)}}
}
pub(super) fn replace_work_catalog(staged:&File,slot:CatalogSlot,lease:&OrdinaryWorkWriteLease)->Result<(),super::closed_work_library::WorkSaveError>{
    let name:Vec<_>=slot.leaf(lease).encode_utf16().collect();
    let mut info=Rename{replace:1,root:std::ptr::null_mut(),name_bytes:(name.len()*2) as u32,name:[0;128]};
    info.name[..name.len()].copy_from_slice(&name);
    let mut io=IoStatusBlock{status_or_pointer:0,information:0};
    let status=unsafe{NtSetInformationFile(staged.as_raw_handle(),&mut io,&info as *const _ as *const c_void,std::mem::size_of::<Rename>() as u32,10)};
    if status!=0||io.status_or_pointer as i32!=0{return Err(super::closed_work_library::WorkSaveError::Unknown);}Ok(())
}
impl OrdinaryWorkWriteLease {
    /// Create only an unpublished sibling under this retained item's snapshot
    /// directory. The ordinary journal still owns revision allocation and commit.
    pub fn stage_paragraph(
        &self,
        previous: u64,
        revision: u64,
        updated_at: &str,
        source_hash: [u8; 32],
        source_bytes: u64,
        temp_leaf: &str,
        edit: &musebench_core::work::document_edit::ParagraphChange<'_>,
    ) -> Result<(u64, [u8; 32]), WorkPublicationError> {
        use std::io::{Read, Write};
        let id = temp_leaf
            .strip_prefix(".work-document-")
            .and_then(|s| s.strip_suffix(".tmp"));
        if self.publication_unknown
            || self.held.len() != 4
            || self.dispatched
            || !id.is_some_and(work_item_uuid)
            || !(1..=16 * 1024 * 1024).contains(&source_bytes)
        {
            return Err(WorkPublicationError::Invalid);
        }
        self.revalidate()
            .map_err(|_| WorkPublicationError::Unavailable)?;
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Pointer {
            version: u8,
            item_id: String,
            head: u64,
            history: Vec<Entry>,
        }
        #[derive(serde::Deserialize)]
        struct Entry {
            revision: u64,
            file: String,
            hash: String,
            bytes: u64,
        }
        let pointer_file = open_read(&self.held[2].file, "revisions.json", false)?;
        let identity =
            file_identity(&pointer_file).map_err(|_| WorkPublicationError::Unavailable)?;
        check_regular(&pointer_file, identity).map_err(|_| WorkPublicationError::Unavailable)?;
        let pointer_size = pointer_file
            .metadata()
            .map_err(|_| WorkPublicationError::Unavailable)?
            .len();
        if !(1..=2 * 1024 * 1024).contains(&pointer_size) {
            return Err(WorkPublicationError::Invalid);
        }
        let mut pointer_data = Vec::with_capacity(pointer_size as usize);
        (&pointer_file)
            .take(pointer_size + 1)
            .read_to_end(&mut pointer_data)
            .map_err(|_| WorkPublicationError::Unavailable)?;
        if pointer_data.len() as u64 != pointer_size {
            return Err(WorkPublicationError::Invalid);
        }
        let pointer: Pointer =
            serde_json::from_slice(&pointer_data).map_err(|_| WorkPublicationError::Invalid)?;
        let digest = hex(&source_hash);
        let source_leaf = format!("r{previous}-{digest}.json");
        if pointer.version != 1
            || pointer.item_id != self.item_id
            || pointer.head != previous
            || !pointer.history.last().is_some_and(|entry| {
                entry.revision == previous
                    && entry.hash == digest
                    && entry.file == source_leaf
                    && entry.bytes == source_bytes
            })
        {
            return Err(WorkPublicationError::Invalid);
        }
        let parent = &self.held[3].file;
        let old = open_read(parent, &source_leaf, false)?;
        let bytes = checked_bytes(&old, source_bytes, source_hash)?;
        let output = musebench_core::work::document_edit::author_snapshot(
            &bytes,
            &self.item_id,
            previous,
            revision,
            updated_at,
            edit,
        )
        .ok_or(WorkPublicationError::Invalid)?;
        self.revalidate()
            .map_err(|_| WorkPublicationError::Unavailable)?;
        let mut file = nt_open_shared(Some(parent), temp_leaf, true, true, Some(1))
            .map_err(|_| WorkPublicationError::Unavailable)?;
        let identity = file_identity(&file).map_err(|_| WorkPublicationError::Unavailable)?;
        check_regular(&file, identity).map_err(|_| WorkPublicationError::Unavailable)?;
        file.write_all(&output)
            .and_then(|()| file.sync_all())
            .map_err(|_| WorkPublicationError::Unavailable)?;
        self.revalidate()
            .map_err(|_| WorkPublicationError::Unavailable)?;
        Ok((output.len() as u64, Sha256::digest(&output).into()))
    }
    /// Synchronous: call on the retained worker owner, never the UI thread.
    /// Once dispatched, only an actual completed source transaction may release
    /// this lease with `finish_after_source_ack`; uncertain outcomes remain held.
    pub fn publish_staged(
        &mut self,
        phase: WorkPublicationPhase,
        revision: u64,
        temp_leaf: &str,
        bytes: u64,
        sha256: [u8; 32],
    ) -> Result<WorkPublicationReceipt, WorkPublicationError> {
        self.publish_verified(phase, revision, temp_leaf, bytes, sha256, None)
    }
    pub(super) fn publish_verified(
        &mut self,
        phase: WorkPublicationPhase,
        revision: u64,
        temp_leaf: &str,
        bytes: u64,
        sha256: [u8; 32],
        before: Option<DestinationBefore>,
    ) -> Result<WorkPublicationReceipt, WorkPublicationError> {
        if self.publication_unknown {
            return Err(WorkPublicationError::Unknown);
        }
        if revision > 9_007_199_254_740_991 {
            return Err(WorkPublicationError::Invalid);
        }
        let (parent, dest, limit, prefix) = match phase {
            WorkPublicationPhase::Snapshot => (
                3,
                format!("r{revision}-{}.json", hex(&sha256)),
                16 * 1024 * 1024,
                ".work-document-",
            ),
            WorkPublicationPhase::Backup => (
                2,
                "revisions.previous.json".to_owned(),
                2 * 1024 * 1024,
                ".work-document-",
            ),
            WorkPublicationPhase::Pointer => (
                2,
                "revisions.json".to_owned(),
                2 * 1024 * 1024,
                ".work-document-",
            ),
            WorkPublicationPhase::Mirror => (
                2,
                "work-document.json".to_owned(),
                16 * 1024 * 1024,
                ".work-document-",
            ),
            WorkPublicationPhase::Manifest => {
                (0, "manifest.json".to_owned(), 8 * 1024 * 1024, ".work-")
            }
        };
        let id = temp_leaf
            .strip_prefix(prefix)
            .and_then(|s| s.strip_suffix(".tmp"))
            .ok_or(WorkPublicationError::Invalid)?;
        if parent >= self.held.len() || !work_item_uuid(id) || bytes == 0 || bytes > limit {
            return Err(WorkPublicationError::Invalid);
        }
        self.revalidate()
            .map_err(|_| WorkPublicationError::Unavailable)?;
        let file = open_read(&self.held[parent].file, temp_leaf, true)?;
        let identity = file_identity(&file).map_err(|_| WorkPublicationError::Unavailable)?;
        let content = checked_bytes(&file, bytes, sha256)?;
        let metadata = || {
            serde_json::from_slice::<serde_json::Value>(&content)
                .map_err(|_| WorkPublicationError::Invalid)
        };
        match phase {
            WorkPublicationPhase::Snapshot | WorkPublicationPhase::Mirror => {
                // A source-owned document may contain escaped, unpaired UTF-16
                // outside this identity header. Its bytes are already hash-bound.
                #[derive(serde::Deserialize)]
                struct Header {
                    id: String,
                    revision: u64,
                }
                let header: Header =
                    serde_json::from_slice(&content).map_err(|_| WorkPublicationError::Invalid)?;
                if header.id != self.item_id || header.revision != revision {
                    return Err(WorkPublicationError::Invalid);
                }
            }
            WorkPublicationPhase::Pointer | WorkPublicationPhase::Backup => {
                let json = metadata()?;
                let head = json.get("head").and_then(|v| v.as_u64());
                if json.get("version").and_then(|v| v.as_u64()) != Some(1)
                    || json.get("itemId").and_then(|v| v.as_str()) != Some(self.item_id.as_str())
                    || head.is_none_or(|n| n > 9_007_199_254_740_991)
                    || !json
                        .get("history")
                        .and_then(|v| v.as_array())
                        .is_some_and(|entries| {
                            !entries.is_empty()
                                && (phase == WorkPublicationPhase::Backup
                                    || entries.iter().any(|entry| {
                                        entry.get("revision").and_then(|v| v.as_u64())
                                            == Some(revision)
                                    }))
                        })
                {
                    return Err(WorkPublicationError::Invalid);
                }
            }
            WorkPublicationPhase::Manifest => {
                let json = metadata()?;
                if json.get("version").and_then(|v| v.as_u64()) != Some(1)
                    || !json.get("items").is_some_and(|v| v.is_array())
                {
                    return Err(WorkPublicationError::Invalid);
                }
            }
        }
        self.revalidate()
            .map_err(|_| WorkPublicationError::Unavailable)?;
        let name: Vec<u16> = dest.encode_utf16().collect();
        if name.len() > 128 {
            return Err(WorkPublicationError::Invalid);
        }
        let replace = match before {
            None => phase != WorkPublicationPhase::Snapshot,
            Some(expected) => match (
                expected,
                nt_open_shared(Some(&self.held[parent].file), &dest, false, true, Some(1)),
            ) {
                (DestinationBefore::Absent, Err(ProfileError::MissingEntry)) => false,
                (
                    DestinationBefore::Present {
                        identity,
                        bytes,
                        sha256,
                    },
                    Ok(file),
                ) => {
                    if file_identity(&file).ok() != Some(identity) {
                        return Err(WorkPublicationError::Invalid);
                    }
                    checked_bytes(&file, bytes, sha256)?;
                    true
                }
                _ => return Err(WorkPublicationError::Invalid),
            },
        };
        let mut info = Rename {
            replace: replace as u8,
            root: std::ptr::null_mut(),
            name_bytes: (name.len() * 2) as u32,
            name: [0; 128],
        };
        info.name[..name.len()].copy_from_slice(&name);
        self.dispatched = true;
        let mut io = IoStatusBlock {
            status_or_pointer: 0,
            information: 0,
        };
        let status = unsafe {
            NtSetInformationFile(
                file.as_raw_handle(),
                &mut io,
                &info as *const _ as *const c_void,
                std::mem::size_of::<Rename>() as u32,
                10,
            )
        };
        if status != 0 || io.status_or_pointer as i32 != 0 {
            self.publication_unknown = true;
            self.evidence = Some(file);
            return Err(WorkPublicationError::Unknown);
        }
        drop(file);
        let reopened = match open_read(&self.held[parent].file, &dest, false) {
            Ok(f) => f,
            Err(_) => {
                self.publication_unknown = true;
                return Err(WorkPublicationError::Unknown);
            }
        };
        if file_identity(&reopened).ok() != Some(identity)
            || checked_bytes(&reopened, bytes, sha256).is_err()
            || self.revalidate().is_err()
        {
            self.publication_unknown = true;
            self.evidence = Some(reopened);
            return Err(WorkPublicationError::Unknown);
        }
        Ok(WorkPublicationReceipt {
            phase,
            revision,
            bytes,
            sha256,
        })
    }
    /// Called only after the original worker's complete transaction response and
    /// authoritative readback have both been joined by the original owner. A lost/ambiguous response must drop the lease still fenced.
    pub fn finish_after_source_ack(self) -> Result<(), WorkPublicationError> {
        self.finish_after_verified_readback()
    }
    pub(super) fn finish_after_verified_readback(mut self) -> Result<(), WorkPublicationError> {
        self.confirm_verified_publication()
    }
    pub(super) fn confirm_verified_publication(&mut self) -> Result<(), WorkPublicationError> {
        if self.publication_unknown {
            return Err(WorkPublicationError::Unknown);
        }
        self.revalidate()
            .map_err(|_| WorkPublicationError::Unknown)?;
        self.dispatched = false;
        Ok(())
    }
}
