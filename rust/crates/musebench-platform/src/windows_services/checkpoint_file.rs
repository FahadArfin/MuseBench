//! Restore reviewed checkpoint text through handles relative to the selected project.
use crate::nt_file::{UnicodeString, ObjectAttributes, IoStatusBlock, NtCreateFile, NtSetInformationFile};
use super::*;
use sha2::{Digest, Sha256};
use std::{
    os::windows::{
        fs::FileExt,
        io::{AsRawHandle, FromRawHandle},
    },
};
use zeroize::Zeroizing;

const MAX_BYTES: usize = 16 * 1024 * 1024;
#[derive(Debug)]
pub enum CheckpointWriteError {
    Open(i32),
    Directory,
    FileIdentity,
    Preimage,
    Rejected,
    Unknown,
}
impl CheckpointWriteError {
    pub fn stage(&self) -> &'static str {
        match self {
            Self::Open(code) => match *code as u32 {
                0xc000_0022 => "checkpoint.open-access-denied",
                0xc000_0043 => "checkpoint.open-sharing-violation",
                0xc000_0034 => "checkpoint.open-name-absent",
                0xc000_0035 => "checkpoint.open-name-exists",
                _ => "checkpoint.open-native-error",
            },
            Self::Directory => "checkpoint.directory-identity",
            Self::FileIdentity => "checkpoint.file-identity",
            Self::Preimage => "checkpoint.file-preimage",
            Self::Rejected => "checkpoint.file-rejected",
            Self::Unknown => "checkpoint.file-write-unconfirmed",
        }
    }
}
struct Parent {
    file: File,
    name: String,
    identity: (u32, u64),
}
/// The project picker owner, every descendant parent, and the original target
/// remain held while an exact, bounded replacement is staged and published.
pub struct CheckpointFileWrite {
    project: std::sync::Arc<ProjectDirectory>,
    parents: Vec<Parent>,
    file: Option<File>,
    before: [u8; 32],
    after: Option<[u8; 32]>,
    bytes: Zeroizing<Vec<u8>>,
    started: bool,
    unknown: bool,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum OpenChild {
    Directory,
    DirectoryOrCreate,
    ExistingFile,
    CreateFile,
    DeleteFile,
}
fn relative(parent: &File, name: &str, mode: OpenChild) -> Result<File, CheckpointWriteError> {
    let directory = matches!(mode, OpenChild::Directory | OpenChild::DirectoryOrCreate);
    if name.is_empty()
        || name.encode_utf16().count() > 255
        || name.contains(['\\', '/', ':', '\0'])
        || matches!(name, "." | "..")
        || name.eq_ignore_ascii_case(".git")
    {
        return Err(CheckpointWriteError::Rejected);
    }
    let mut wide: Vec<u16> = name.encode_utf16().collect();
    let len = u16::try_from(wide.len() * 2).map_err(|_| CheckpointWriteError::Rejected)?;
    let mut unicode = UnicodeString {
        length: len,
        maximum_length: len,
        buffer: wide.as_mut_ptr(),
    };
    let attributes = ObjectAttributes {
        length: std::mem::size_of::<ObjectAttributes>() as u32,
        root: parent.as_raw_handle(),
        name: &mut unicode,
        attributes: 0x40 | 0x1000,
        security: std::ptr::null_mut(),
        qos: std::ptr::null_mut(),
    };
    let mut handle = std::ptr::null_mut();
    let mut io = IoStatusBlock {
        status_or_pointer: 0,
        information: 0,
    };
    // Directories deny delete sharing. The file additionally denies write sharing;
    // publishing must continue through this same file identity.
    let access = if directory {
        0x20 | 0x80 | 0x100000
    } else {
        1 | 0x80
            | 0x100000
            | if mode == OpenChild::DeleteFile {
                0x10000
            } else {
                2
            }
    };
    let share = if directory { 3 } else { 1 };
    let status = unsafe {
        NtCreateFile(
            &mut handle,
            access,
            &attributes,
            &mut io,
            std::ptr::null(),
            0,
            share,
            match mode {
                OpenChild::DirectoryOrCreate => 3,
                OpenChild::CreateFile => 2,
                _ => 1,
            },
            0x20 | if directory { 1 } else { 0x40 },
            std::ptr::null(),
            0,
        )
    };
    let owned = if !handle.is_null() && handle as isize != -1 {
        Some(unsafe { File::from_raw_handle(handle) })
    } else {
        None
    };
    let selected = match mode {
        OpenChild::CreateFile => io.information == 2,
        OpenChild::DirectoryOrCreate => matches!(io.information, 1 | 2),
        _ => io.information == 1,
    };
    if status != 0 || io.status_or_pointer as i32 != 0 || !selected {
        return Err(CheckpointWriteError::Open(if status != 0 {
            status
        } else {
            io.status_or_pointer as i32
        }));
    }
    owned.ok_or(CheckpointWriteError::Rejected)
}
fn file_bytes(file: &File) -> Result<Vec<u8>, CheckpointWriteError> {
    let len = file
        .metadata()
        .map_err(|_| CheckpointWriteError::Rejected)?
        .len();
    if len > MAX_BYTES as u64 {
        return Err(CheckpointWriteError::Rejected);
    }
    let mut bytes = vec![0; len as usize];
    let mut at = 0;
    while at < bytes.len() {
        let n = file
            .seek_read(&mut bytes[at..], at as u64)
            .map_err(|_| CheckpointWriteError::Rejected)?;
        if n == 0 {
            return Err(CheckpointWriteError::Rejected);
        }
        at += n;
    }
    if file
        .metadata()
        .map_err(|_| CheckpointWriteError::Rejected)?
        .len()
        != len
        || (std::str::from_utf8(&bytes).is_err() || bytes.contains(&0))
    {
        return Err(CheckpointWriteError::Rejected);
    }
    Ok(bytes)
}
impl CheckpointFileWrite {
    pub fn prepare(
        project: ProjectDirectory,
        path: &str,
        before: [u8; 32],
        after: [u8; 32],
        bytes: Vec<u8>,
    ) -> Result<Self, CheckpointWriteError> {
        Self::prepare_shared(std::sync::Arc::new(project), path, before, after, bytes)
    }
    pub fn prepare_shared(
        project: std::sync::Arc<ProjectDirectory>,
        path: &str,
        before: [u8; 32],
        after: [u8; 32],
        bytes: Vec<u8>,
    ) -> Result<Self, CheckpointWriteError> {
        Self::prepare_transition_after_pending(project, path, Some(before), Some(after), bytes)
    }
    /// Creation may materialize previously absent directories and the file while
    /// acquiring the exclusive handle. The caller must already hold the original pending receipt.
    pub fn prepare_transition_after_pending(
        project: std::sync::Arc<ProjectDirectory>,
        path: &str,
        before: Option<[u8; 32]>,
        after: Option<[u8; 32]>,
        bytes: Vec<u8>,
    ) -> Result<Self, CheckpointWriteError> {
        if before.is_none() && after.is_none() {
            return Err(CheckpointWriteError::Rejected);
        }
        if bytes.len() > MAX_BYTES
            || std::str::from_utf8(&bytes).is_err()
            || bytes.contains(&0)
            || after.map_or(!bytes.is_empty(), |hash| {
                <[u8; 32]>::from(Sha256::digest(&bytes)) != hash
            })
        {
            return Err(CheckpointWriteError::Rejected);
        }
        project
            .revalidate()
            .map_err(|_| CheckpointWriteError::Directory)?;
        validate_path(&project.path.join(path)).map_err(|_| CheckpointWriteError::Rejected)?;
        let parts: Vec<&str> = path.split('/').collect();
        if parts.is_empty()
            || parts.len() > 128
            || parts.iter().any(|part| {
                part.is_empty()
                    || part.contains(['\\', '/', ':', '\0'])
                    || part.eq_ignore_ascii_case(".git")
                    || matches!(*part, "." | "..")
            })
        {
            return Err(CheckpointWriteError::Rejected);
        }
        let mut parents: Vec<Parent> = Vec::new();
        for name in &parts[..parts.len() - 1] {
            let parent = parents.last().map_or(&project.file, |p| &p.file);
            let file = relative(
                parent,
                name,
                if before.is_none() {
                    OpenChild::DirectoryOrCreate
                } else {
                    OpenChild::Directory
                },
            )?;
            let id = validate_file(&file, FilePurpose::ProjectOpen)
                .map_err(|_| CheckpointWriteError::Rejected)?;
            parents.push(Parent {
                file,
                name: (*name).to_owned(),
                identity: id,
            });
        }
        let parent = parents.last().map_or(&project.file, |p| &p.file);
        let file = relative(
            parent,
            parts[parts.len() - 1],
            if before.is_none() {
                OpenChild::CreateFile
            } else if after.is_none() {
                OpenChild::DeleteFile
            } else {
                OpenChild::ExistingFile
            },
        )?;
        validate_file(&file, FilePurpose::WorkImport)
            .map_err(|_| CheckpointWriteError::FileIdentity)?;
        let before = before.unwrap_or_else(|| Sha256::digest([]).into());
        let original = file_bytes(&file)?;
        if <[u8; 32]>::from(Sha256::digest(&original)) != before
            || original.contains(&0)
            || std::str::from_utf8(&original).is_err()
        {
            return Err(CheckpointWriteError::Preimage);
        }
        let value = Self {
            project,
            parents,
            file: Some(file),
            before,
            after,
            bytes: Zeroizing::new(bytes),
            started: false,
            unknown: false,
        };
        value.revalidate()?;
        Ok(value)
    }
    fn revalidate(&self) -> Result<(), CheckpointWriteError> {
        self.project
            .revalidate()
            .map_err(|_| CheckpointWriteError::Directory)?;
        for (index, held) in self.parents.iter().enumerate() {
            let parent = if index == 0 {
                &self.project.file
            } else {
                &self.parents[index - 1].file
            };
            let current = relative(parent, &held.name, OpenChild::Directory)?;
            if validate_file(&held.file, FilePurpose::ProjectOpen).ok() != Some(held.identity)
                || validate_file(&current, FilePurpose::ProjectOpen).ok() != Some(held.identity)
            {
                return Err(CheckpointWriteError::Rejected);
            }
        }
        Ok(())
    }
    /// Call only after the original controller durably records both Before restore
    /// and the exact pending file. Any failure after writing starts is unknown.
    pub fn publish_after_pending(&mut self) -> Result<(), CheckpointWriteError> {
        if self.started || self.unknown {
            return Err(CheckpointWriteError::Unknown);
        }
        self.revalidate()?;
        let file = self.file.as_ref().ok_or(CheckpointWriteError::Unknown)?;
        if <[u8; 32]>::from(Sha256::digest(file_bytes(file)?)) != self.before {
            return Err(CheckpointWriteError::Rejected);
        }
        self.started = true;
        let result = (|| {
            let Some(after) = self.after else {
                let mut io = IoStatusBlock {
                    status_or_pointer: 0,
                    information: 0,
                };
                let delete: u8 = 1;
                let status =
                    unsafe { NtSetInformationFile(file.as_raw_handle(), &mut io, std::ptr::from_ref(&delete).cast(), 1, 13) };
                if status < 0 || (io.status_or_pointer as i32) < 0 {
                    return Err(CheckpointWriteError::Unknown);
                }
                return Ok(());
            };
            let mut at = 0;
            while at < self.bytes.len() {
                let n = file
                    .seek_write(&self.bytes[at..], at as u64)
                    .map_err(|_| CheckpointWriteError::Unknown)?;
                if n == 0 {
                    return Err(CheckpointWriteError::Unknown);
                }
                at += n;
            }
            file.set_len(self.bytes.len() as u64)
                .map_err(|_| CheckpointWriteError::Unknown)?;
            file.sync_all().map_err(|_| CheckpointWriteError::Unknown)?;
            if self.revalidate().is_err()
                || file_bytes(file)
                    .ok()
                    .is_none_or(|actual| <[u8; 32]>::from(Sha256::digest(actual)) != after)
            {
                return Err(CheckpointWriteError::Unknown);
            }
            Ok(())
        })();
        if result.is_err() {
            self.unknown = true;
        } else {
            if self.after.is_none() {
                self.file.take();
            }
            self.bytes = Zeroizing::new(Vec::new());
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn held_existing_text_is_conflict_checked_and_preserves_sibling() {
        let root = std::env::temp_dir().join(format!(
            "muse-checkpoint-held-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&root).unwrap();
        std::fs::create_dir(root.join("nested")).unwrap();
        std::fs::write(root.join("nested/a.txt"), b"current").unwrap();
        std::fs::write(root.join("nested/sibling.txt"), b"sibling").unwrap();
        let directory = open_directory(&root).unwrap();
        let identity = validate_file(&directory, FilePurpose::ProjectOpen).unwrap();
        let project = ProjectDirectory {
            path: root.clone(),
            file: directory,
            parents: pin_parents(&root).unwrap(),
            identity,
        };
        let digest = |b: &[u8]| <[u8; 32]>::from(Sha256::digest(b));
        let project = std::sync::Arc::new(project);
        let mut owner = CheckpointFileWrite::prepare_shared(
            project.clone(),
            "nested/a.txt",
            digest(b"current"),
            digest(b"saved"),
            b"saved".to_vec(),
        )
        .unwrap();
        assert!(std::fs::write(root.join("nested/a.txt"), b"race").is_err());
        owner.publish_after_pending().unwrap();
        assert_eq!(std::fs::read(root.join("nested/a.txt")).unwrap(), b"saved");
        assert_eq!(
            std::fs::read(root.join("nested/sibling.txt")).unwrap(),
            b"sibling"
        );
        assert!(owner.publish_after_pending().is_err());
        assert!(CheckpointFileWrite::prepare_shared(
            project.clone(),
            "nested/sibling.txt",
            digest(b"wrong"),
            digest(b"second"),
            b"second".to_vec()
        )
        .is_err());
        let mut sibling = CheckpointFileWrite::prepare_shared(
            project.clone(),
            "nested/sibling.txt",
            digest(b"sibling"),
            digest(b"second"),
            b"second".to_vec(),
        )
        .unwrap();
        sibling.publish_after_pending().unwrap();
        assert!(std::fs::write(root.join("nested/a.txt"), b"late race").is_err());
        assert_eq!(
            std::fs::read(root.join("nested/sibling.txt")).unwrap(),
            b"second"
        );
        let mut create = CheckpointFileWrite::prepare_transition_after_pending(
            project.clone(),
            "recovered/tree.txt",
            None,
            Some(digest(b"created")),
            b"created".to_vec(),
        )
        .unwrap();
        create.publish_after_pending().unwrap();
        assert_eq!(
            std::fs::read(root.join("recovered/tree.txt")).unwrap(),
            b"created"
        );
        drop(create);
        assert!(CheckpointFileWrite::prepare_transition_after_pending(
            project.clone(),
            "recovered/tree.txt",
            None,
            Some(digest(b"replace unexpectedly")),
            b"replace unexpectedly".to_vec()
        )
        .is_err());
        assert!(CheckpointFileWrite::prepare_transition_after_pending(
            project.clone(),
            "recovered/tree.txt",
            Some(digest(b"wrong")),
            None,
            vec![]
        )
        .is_err());
        let mut delete = CheckpointFileWrite::prepare_transition_after_pending(
            project.clone(),
            "recovered/tree.txt",
            Some(digest(b"created")),
            None,
            vec![],
        )
        .unwrap();
        delete.publish_after_pending().unwrap();
        assert_eq!(
            std::fs::metadata(root.join("recovered/tree.txt"))
                .unwrap_err()
                .kind(),
            std::io::ErrorKind::NotFound
        );
        drop(delete);
        drop(sibling);
        drop(owner);
        drop(project);
        std::fs::remove_dir_all(root).unwrap();
    }
}
