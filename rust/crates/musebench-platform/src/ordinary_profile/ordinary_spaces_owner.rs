// Publishes local Spaces hub and their library index through native directory handles. The ordinary
// profile lock coordinates MuseBench owners; it is not a filesystem fence
// against unrelated processes running as the same Windows user. Like the
// original Spaces store, compare-before-rename is not an atomic CAS.
use super::*;
use sha2::{Digest, Sha256};
mod library { include!("ordinary_spaces_library.rs"); }
mod snapshot { include!("ordinary_spaces_snapshot.rs"); }
#[path = "ordinary_spaces_listener.rs"]
mod listener;
mod creation { include!("ordinary_spaces_creation.rs"); }
mod content_import { include!("ordinary_spaces_content_import.rs"); }
mod content_apply { include!("ordinary_spaces_content_apply.rs"); }
pub use content_import::SpacesArchiveReview;
mod parked_recovery { include!("ordinary_spaces_parked_recovery.rs"); }
pub use parked_recovery::{SpacesDraftRecovery,SpacesDraftKey,SpacesDraftRecord,SpacesDraftContent,SpacesDraftInventory,GuestCheckpoint};
mod join_recovery { include!("ordinary_spaces_join_recovery.rs"); }
mod database { include!("ordinary_spaces_database.rs"); }
mod notes { include!("ordinary_spaces_notes.rs"); }
mod switching { include!("ordinary_spaces_switch.rs"); }
pub fn spaces_guest_origin(raw: &str) -> Option<String> {guest_transport::canonical_origin(raw)}
mod guest_transport { include!("ordinary_spaces_guest_transport.rs"); }
mod guest_join { include!("ordinary_spaces_guest_join.rs"); }
mod guest_access { include!("ordinary_spaces_guest_access.rs"); }
mod guest_projection { include!("ordinary_spaces_guest_projection.rs"); }
mod peer { include!("ordinary_spaces_peer.rs"); }

pub(crate) use switching::SwitchedSpace;
const CREATION_JOURNAL:&str = ".ordinary-space-create-pending.bin";
const JOIN_JOURNAL:&str = ".ordinary-space-join-pending.bin";
const DIR: &str = "spaces";
const MARKER: &str = ".ordinary-spaces-owner.json";
const LIMIT: u64 = 2 * 1024 * 1024;
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Marker {
    version: u32,
    purpose: String,
    source: StoredIdentity,
    spaces: StoredIdentity,
    hub: StoredIdentity,
}
#[derive(Debug)]
pub enum SpacesPublicationError {
    Rejected,
    Unknown,
}
#[repr(C)]
struct Rename {
    replace: u8,
    root: *mut c_void,
    name_bytes: u32,
    name: [u16; 128],
}
fn file_open(parent: &File, name: &str, rename: bool) -> Result<File, SpacesPublicationError> {
    let mut wide: Vec<u16> = name.encode_utf16().collect();
    let len = u16::try_from(wide.len() * 2).map_err(|_| SpacesPublicationError::Rejected)?;
    let mut u = UnicodeString {
        length: len,
        maximum_length: len,
        buffer: wide.as_mut_ptr(),
    };
    let a = ObjectAttributes {
        length: std::mem::size_of::<ObjectAttributes>() as u32,
        root: parent.as_raw_handle(),
        name: &mut u,
        attributes: OBJ_CASE_INSENSITIVE | OBJ_DONT_REPARSE,
        security: std::ptr::null_mut(),
        qos: std::ptr::null_mut(),
    };
    let mut h = std::ptr::null_mut();
    let mut io = IoStatusBlock {
        status_or_pointer: 0,
        information: 0,
    };
    let status = unsafe {
        NtCreateFile(
            &mut h,
            1 | READ_ATTRIBUTES | SYNCHRONIZE | if rename { 0x10000 } else { 0 },
            &a,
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
    let f = if !h.is_null() && h as isize != -1 {
        Some(unsafe { File::from_raw_handle(h) })
    } else {
        None
    };
    if status != 0 || io.status_or_pointer as i32 != 0 || io.information != 1 {
        return Err(SpacesPublicationError::Rejected);
    }
    f.ok_or(SpacesPublicationError::Rejected)
}
fn digest(file: &File, size: Option<u64>) -> Result<[u8; 32], SpacesPublicationError> {
    let identity = file_identity(file).map_err(|_| SpacesPublicationError::Rejected)?;
    check_regular(file, identity).map_err(|_| SpacesPublicationError::Rejected)?;
    let len = file
        .metadata()
        .map_err(|_| SpacesPublicationError::Rejected)?
        .len();
    if len == 0 || len > LIMIT || size.is_some_and(|v| v != len) {
        return Err(SpacesPublicationError::Rejected);
    }
    let mut hasher = Sha256::new();
    let mut offset = 0;
    let mut buffer = vec![0; 65536];
    while offset < len {
        let amount = usize::try_from((len - offset).min(buffer.len() as u64))
            .map_err(|_| SpacesPublicationError::Rejected)?;
        let n = file
            .seek_read(&mut buffer[..amount], offset)
            .map_err(|_| SpacesPublicationError::Rejected)?;
        if n == 0 {
            return Err(SpacesPublicationError::Rejected);
        }
        hasher.update(&buffer[..n]);
        offset += n as u64;
    }
    if file
        .metadata()
        .map_err(|_| SpacesPublicationError::Rejected)?
        .len()
        != len
    {
        return Err(SpacesPublicationError::Rejected);
    }
    Ok(hasher.finalize().into())
}
pub struct OrdinarySpacesOwner {
    roots: OrdinarySourceRoots,
    directory: DirectoryLease,
    hub: DirectoryLease,
    marker: File,
    marker_identity: Identity,
    marker_bytes: Vec<u8>,
    unknown: bool,
    database: Option<(File, Identity)>,
}
// Publish a complete v1 marker before exposing "spaces". The marker itself
// identifies the pending directory, so an interrupted rename is resumable.
// A crash before marker publication leaves only private, unclaimed stages.
fn pending_spaces(bytes: &[u8]) -> String {
    format!(".ordinary-spaces-{:x}.pending", Sha256::digest(bytes))
}

fn move_empty_spaces(
    roots: &OrdinarySourceRoots, from: &str, to: &str, record: &Marker,
) -> Result<(), ProfileError> {
    roots.revalidate()?;
    let source = &roots.handles.directories[0];
    if record.version != 1 || record.purpose != "MuseBench ordinary Spaces owner"
        || !record.source.matches(source.facts.identity)
    {
        return Err(ProfileError::IdentityChanged);
    }
    let directory = DirectoryLease::from_file(open_relative_for_delete(&source.file, from, false)?)?;
    check_parent(&source.facts, &directory.facts)?;
    if !record.spaces.matches(directory.facts.identity) {
        return Err(ProfileError::IdentityChanged);
    }
    {
        let hub = DirectoryLease::from_file(open_relative(&directory.file, "hub", false, false)?)?;
        check_parent(&directory.facts, &hub.facts)?;
        let mut entries = std::fs::read_dir(&directory.facts.guid_path)
            .map_err(|_| ProfileError::IdentityChanged)?;
        if !record.hub.matches(hub.facts.identity)
            || entries.next().and_then(Result::ok).is_none_or(|e| e.file_name() != "hub")
            || entries.next().is_some()
            || std::fs::read_dir(&hub.facts.guid_path)
                .map_err(|_| ProfileError::IdentityChanged)?.next().is_some()
        {
            return Err(ProfileError::IdentityChanged);
        }
    }
    roots.revalidate()?;
    fresh_controller::rename_leaf(&directory.file, None, to)
}

fn stage_spaces(roots: &OrdinarySourceRoots) -> Result<(), ProfileError> {
    let source = &roots.handles.directories[0];
    match open_relative(&source.file, DIR, false, false) {
        Err(ProfileError::MissingEntry) => (),
        Ok(_) => return Err(ProfileError::Collision),
        Err(e) => return Err(e),
    }
    let mut nonce = [0; 16];
    getrandom::fill(&mut nonce).map_err(|_| ProfileError::CreationFailed)?;
    let stage = format!(".ordinary-spaces-{}.tmp", hex(&nonce));
    let directory = DirectoryLease::from_file(open_relative(&source.file, &stage, true, false)?)?;
    check_parent(&source.facts, &directory.facts)?;
    let hub = DirectoryLease::from_file(open_relative(&directory.file, "hub", true, false)?)?;
    check_parent(&directory.facts, &hub.facts)?;
    let record = Marker {
        version: 1,
        purpose: "MuseBench ordinary Spaces owner".into(),
        source: StoredIdentity::from_identity(source.facts.identity),
        spaces: StoredIdentity::from_identity(directory.facts.identity),
        hub: StoredIdentity::from_identity(hub.facts.identity),
    };
    drop(hub);
    drop(directory);
    let bytes = serde_json::to_vec(&record).map_err(|_| ProfileError::CreationFailed)?;
    move_empty_spaces(roots, &stage, &pending_spaces(&bytes), &record)?;
    let leaf = format!(".ordinary-spaces-owner-{}.tmp", hex(&nonce));
    let id = write_private_stage(&source.file, &leaf, &bytes, || roots.revalidate().is_ok())?;
    let file = open_relative_for_delete(&source.file, &leaf, true)?;
    check_regular(&file, id)?;
    if bounded_bytes(&file)? != bytes {
        return Err(ProfileError::IdentityChanged);
    }
    roots.revalidate()?;
    fresh_controller::rename_leaf(&file, None, MARKER)
}

impl OrdinarySpacesOwner {
    pub(crate) fn open(roots: OrdinarySourceRoots) -> Result<Self, ProfileError> {
        let mut owner=Self::open_scoped(roots,true)?;
        owner.recover_creation(std::time::Instant::now()+std::time::Duration::from_secs(10))?;
        Ok(owner)
    }
    fn open_scoped(roots: OrdinarySourceRoots, create: bool) -> Result<Self, ProfileError> {
        roots.revalidate()?;
        let source = &roots.handles.directories[0];
        let marker = match open_relative(&source.file, MARKER, false, true) {
            Err(ProfileError::MissingEntry) if create => {
                stage_spaces(&roots)?;
                open_relative(&source.file, MARKER, false, true)
            }
            other => other,
        };
        let (directory, hub, marker, marker_identity, marker_bytes) = match marker {
            Ok(marker) => {
                let marker_identity = file_identity(&marker)?;
                check_regular(&marker, marker_identity)?;
                let marker_bytes = bounded_bytes(&marker)?;
                let record: Marker = serde_json::from_slice(&marker_bytes)
                    .map_err(|_| ProfileError::IdentityChanged)?;
                let directory = match open_relative(&source.file, DIR, false, false) {
                    Err(ProfileError::MissingEntry) if create => {
                        move_empty_spaces(&roots, &pending_spaces(&marker_bytes), DIR, &record)?;
                        DirectoryLease::from_file(open_relative(&source.file, DIR, false, false)?)?
                    }
                    result => DirectoryLease::from_file(result?)?,
                };
                check_parent(&source.facts, &directory.facts)?;
                let hub = DirectoryLease::from_file(open_relative(
                    &directory.file,
                    "hub",
                    false,
                    false,
                )?)?;
                check_parent(&directory.facts, &hub.facts)?;
                if !record.hub.matches(hub.facts.identity)
                    || record.version != 1
                    || record.purpose != "MuseBench ordinary Spaces owner"
                    || !record.source.matches(source.facts.identity)
                    || !record.spaces.matches(directory.facts.identity)
                {
                    return Err(ProfileError::IdentityChanged);
                }
                (directory, hub, marker, marker_identity, marker_bytes)
            }
            Err(e) => return Err(e),
        };
        let owner = Self {
            roots,
            directory,
            hub,
            marker,
            marker_identity,
            marker_bytes,
            unknown: false,
            database: None,
        };
        owner.revalidate()?;
        Ok(owner)
    }
    pub fn revalidate(&self) -> Result<(), ProfileError> {
        self.roots.revalidate()?;
        let source = &self.roots.handles.directories[0];
        self.directory.revalidate()?;
        check_parent(&source.facts, &self.directory.facts)?;
        let current = DirectoryLease::from_file(open_relative(&source.file, DIR, false, false)?)?;
        check_parent(&source.facts, &current.facts)?;
        if current.facts.identity != self.directory.facts.identity
            || !same_path(&current.facts.guid_path, &self.directory.facts.guid_path)
            || !same_path(&current.facts.nt_path, &self.directory.facts.nt_path)
        {
            return Err(ProfileError::IdentityChanged);
        }
        self.hub.revalidate()?;
        let hub_named =
            DirectoryLease::from_file(open_relative(&self.directory.file, "hub", false, false)?)?;
        check_parent(&self.directory.facts, &hub_named.facts)?;
        if hub_named.facts.identity != self.hub.facts.identity {
            return Err(ProfileError::IdentityChanged);
        }
        if let Some((file, id)) = &self.database {
            check_regular(file, *id)?;
            let named = open_relative(&self.hub.file, "spaces.sqlite", false, true)?;
            check_regular(&named, *id)?;
        }
        let named = open_relative(&source.file, MARKER, false, true)?;
        check_regular(&named, self.marker_identity)?;
        check_regular(&self.marker, self.marker_identity)?;
        if bounded_bytes(&named)? != self.marker_bytes
            || bounded_bytes(&self.marker)? != self.marker_bytes
        {
            return Err(ProfileError::IdentityChanged);
        }
        self.roots.revalidate()
    }
    pub fn prepare_database(&mut self) -> Result<(), ProfileError> {
        self.revalidate()?;
        for name in ["spaces.sqlite-wal", "spaces.sqlite-shm"] {
            match open_relative(&self.hub.file, name, false, true) {
                Ok(file) => {
                    let id = file_identity(&file)?;
                    check_regular(&file, id)?;
                }
                Err(ProfileError::MissingEntry) => (),
                Err(e) => return Err(e),
            }
        }
        if self.database.is_none() {
            let file = match open_relative(&self.hub.file, "spaces.sqlite", false, true) {
                Ok(v) => v,
                Err(ProfileError::MissingEntry) => {
                    drop(open_relative(&self.hub.file, "spaces.sqlite", true, true)?);
                    open_relative(&self.hub.file, "spaces.sqlite", false, true)?
                }
                Err(e) => return Err(e),
            };
            let id = file_identity(&file)?;
            check_regular(&file, id)?;
            self.database = Some((file, id));
        }
        self.revalidate()
    }
    // Cold opening the library needs neither a loopback server nor a database
    // writer. Only the redacted rows and the encrypted file digest leave here.
    pub(crate) fn cold_library(&self) -> Result<Option<(String, serde_json::Value)>, ProfileError> {
        self.with_connections(|digest, plain| Ok(library::project(plain).map(|page| (digest.to_owned(),page))))
    }
    fn with_connections<T>(&self, read: impl FnOnce(&str,&[u8]) -> Result<Option<T>,ProfileError>) -> Result<Option<T>, ProfileError> {
        use std::io::Read;
        use crate::protection::{open_ordinary_record, SecretPurpose};
        if self.unknown { return Err(ProfileError::IdentityChanged); }
        self.revalidate()?;
        let result = match nt_open_shared(Some(&self.directory.file), "connections.bin", false, true, Some(1)) {
            Ok(file) => {
                check_regular(&file, file_identity(&file)?)?;
                let len = file.metadata().map_err(|_| ProfileError::IdentityChanged)?.len();
                if len == 0 || len > LIMIT { return Err(ProfileError::IdentityChanged); }
                let mut bytes = zeroize::Zeroizing::new(Vec::with_capacity(len as usize));
                (&file).take(len + 1).read_to_end(&mut bytes).map_err(|_| ProfileError::IdentityChanged)?;
                if bytes.len() as u64 != len { return Err(ProfileError::IdentityChanged); }
                let digest = format!("{:x}", Sha256::digest(&*bytes));
                let plain = open_ordinary_record(&mut bytes, SecretPurpose::Spaces).map_err(|_| ProfileError::IdentityChanged)?;
                read(&digest,plain)?
            }
            Err(ProfileError::MissingEntry) => read("missing",br#"{"version":1,"connections":[]}"#)?,
            Err(error) => return Err(error),
        };
        self.revalidate()?;
        Ok(result)
    }
    pub fn fence_unknown(&mut self) {
        self.unknown = true;
    }
    pub fn publish(
        &mut self,
        phase: &str,
        temp: &str,
        destination: &str,
        bytes: u64,
        expected: Option<[u8; 32]>,
        sha256: [u8; 32],
    ) -> Result<(), SpacesPublicationError> {
        if !matches!(phase,"port"|"connections"){return Err(SpacesPublicationError::Rejected);}
        self.publish_owned(phase,temp,destination,bytes,expected,sha256)
    }
    fn publish_owned(&mut self, phase: &str, temp: &str, destination: &str, bytes: u64,
        expected: Option<[u8;32]>, sha256:[u8;32]) -> Result<(),SpacesPublicationError>{
        if self.unknown {
            return Err(SpacesPublicationError::Unknown);
        }
        let prefix = match phase {
            "port" if destination == "hub.json" => ".hub-",
            "creation" if destination == CREATION_JOURNAL && expected.is_none() => ".space-create-",
            "guest-join" if destination == JOIN_JOURNAL => ".space-join-",
            "connections" if destination == "connections.bin" => ".connections-",
            _ => return Err(SpacesPublicationError::Rejected),
        };
        let id = temp
            .strip_prefix(prefix)
            .and_then(|v| v.strip_suffix(".tmp"))
            .ok_or(SpacesPublicationError::Rejected)?;
        if !work_item_uuid(id)
            || bytes == 0
            || bytes > LIMIT
            || phase == "port" && (bytes > 1000 || expected.is_some())
        {
            return Err(SpacesPublicationError::Rejected);
        }
        let parent = &self.directory.file;
        self.revalidate()
            .map_err(|_| SpacesPublicationError::Rejected)?;
        let staged = file_open(parent, temp, true)?;
        let identity = file_identity(&staged).map_err(|_| SpacesPublicationError::Rejected)?;
        if digest(&staged, Some(bytes))? != sha256 {
            return Err(SpacesPublicationError::Rejected);
        }
        match (expected, open_relative(parent, destination, false, true)) {
            (None, Err(ProfileError::MissingEntry)) => (),
            (Some(expected), Ok(file)) if digest(&file, None)? == expected => (),
            _ => return Err(SpacesPublicationError::Rejected),
        }
        self.revalidate()
            .map_err(|_| SpacesPublicationError::Rejected)?;
        let name: Vec<u16> = destination.encode_utf16().collect();
        let mut info = Rename {
            replace: expected.is_some() as u8,
            root: std::ptr::null_mut(),
            name_bytes: (name.len() * 2) as u32,
            name: [0; 128],
        };
        info.name[..name.len()].copy_from_slice(&name);
        // Once the OS rename is dispatched, failed confirmation remains unknown.
        self.unknown = true;
        let mut io = IoStatusBlock {
            status_or_pointer: 0,
            information: 0,
        };
        let status = unsafe {
            NtSetInformationFile(
                staged.as_raw_handle(),
                &mut io,
                &info as *const _ as *const c_void,
                std::mem::size_of::<Rename>() as u32,
                10,
            )
        };
        if status != 0 || io.status_or_pointer as i32 != 0 {
            return Err(SpacesPublicationError::Unknown);
        }
        drop(staged);
        let after =
            file_open(parent, destination, false).map_err(|_| SpacesPublicationError::Unknown)?;
        if file_identity(&after).ok() != Some(identity)
            || digest(&after, Some(bytes)).ok() != Some(sha256)
            || self.revalidate().is_err()
        {
            return Err(SpacesPublicationError::Unknown);
        }
        self.unknown = false;
        Ok(())
    }
}

mod direct { include!("ordinary_spaces_direct.rs"); }
pub use direct::{OrdinaryLocalSpaces, SpacesHosting, SpacesLibrary, SpacesRequestError};
