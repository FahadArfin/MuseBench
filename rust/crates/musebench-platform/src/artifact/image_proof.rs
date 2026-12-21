//! Candidate private held-image proof for review/integration by root.
//!
//! This file is staged outside tracked source. Put it under `artifact/` and
//! declare/re-export it from `artifact.rs` only after the tests-first contract
//! in `image-proof-tests-first.md` is wired and run.

use super::{PackagedAuthority, ValidatedPackage};
use std::{
    ffi::c_void,
    fs::File,
    os::windows::ffi::OsStringExt,
    os::windows::io::AsRawHandle,
    path::PathBuf,
    sync::Arc,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum HeldImageKind {
    Node,
    Helper,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct HeldFileId {
    pub(crate) volume_serial: u64,
    pub(crate) identifier: [u8; 16],
}

/// Owns an Arc to the exact validated package whose original file and
/// ancestor guards were used. `application_path` is derived from that held
/// file handle; it is never accepted as a caller-supplied authority token.
pub(crate) struct HeldImageProof {
    package: Arc<ValidatedPackage>,
    kind: HeldImageKind,
    application_path: PathBuf,
    identity: HeldFileId,
}

impl HeldImageProof {
    pub(crate) fn kind(&self) -> HeldImageKind {
        self.kind
    }

    /// This is a launch input derived from the held handle. Keep `self` alive
    /// through process creation and all child use; do not reopen this path to
    /// establish identity.
    pub(crate) fn application_path(&self) -> &std::path::Path {
        &self.application_path
    }

    pub(crate) fn identity(&self) -> HeldFileId {
        self.identity
    }

    pub(crate) fn revalidate_held_source(&self) -> Result<(), HeldImageError> {
        let file = self.file()?;
        let now = file_id(file)?;
        let path = final_dos_path(file)?;
        if now != self.identity || path != self.application_path || file_link_count(file)? != 1 {
            return Err(HeldImageError);
        }
        Ok(())
    }

    fn file(&self) -> Result<&File, HeldImageError> {
        let index = match self.kind {
            HeldImageKind::Node => self.package.node_guard_index,
            HeldImageKind::Helper => self.package.helper_guard_index,
        }
        .ok_or(HeldImageError)?;
        self.package._read_guards.get(index).ok_or(HeldImageError)
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct HeldImageError;

impl PackagedAuthority {
    pub(crate) fn held_node_image_proof(&self) -> Result<HeldImageProof, HeldImageError> {
        held_image_proof(&self.package, HeldImageKind::Node)
    }

    pub(crate) fn held_helper_image_proof(&self) -> Result<HeldImageProof, HeldImageError> {
        held_image_proof(&self.package, HeldImageKind::Helper)
    }
}

fn held_image_proof(
    package: &Arc<ValidatedPackage>,
    kind: HeldImageKind,
) -> Result<HeldImageProof, HeldImageError> {
    let proof = HeldImageProof {
        package: Arc::clone(package),
        kind,
        application_path: PathBuf::new(),
        identity: HeldFileId {
            volume_serial: 0,
            identifier: [0; 16],
        },
    };
    let file = proof.file()?;
    let identity = file_id(file)?;
    let application_path = final_dos_path(file)?;
    if application_path.as_os_str().is_empty() || file_link_count(file)? != 1 {
        return Err(HeldImageError);
    }
    Ok(HeldImageProof {
        package: proof.package,
        kind,
        application_path,
        identity,
    })
}

pub(super) fn file_link_count(file: &File) -> Result<u32, HeldImageError> {
    #[repr(C)]
    struct FileStandardInfo {
        allocation_size: i64,
        end_of_file: i64,
        number_of_links: u32,
        delete_pending: u8,
        directory: u8,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetFileInformationByHandleEx(
            file: *mut c_void,
            class: i32,
            information: *mut c_void,
            size: u32,
        ) -> i32;
    }
    const FILE_STANDARD_INFO_CLASS: i32 = 1;
    let mut info = FileStandardInfo {
        allocation_size: 0,
        end_of_file: 0,
        number_of_links: 0,
        delete_pending: 0,
        directory: 0,
    };
    let ok = unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FILE_STANDARD_INFO_CLASS,
            (&mut info as *mut FileStandardInfo).cast(),
            std::mem::size_of::<FileStandardInfo>() as u32,
        )
    };
    if ok == 0 || info.directory != 0 || info.delete_pending != 0 {
        return Err(HeldImageError);
    }
    Ok(info.number_of_links)
}

fn file_id(file: &File) -> Result<HeldFileId, HeldImageError> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetFileInformationByHandleEx(
            file: *mut c_void,
            class: i32,
            information: *mut c_void,
            size: u32,
        ) -> i32;
    }
    const FILE_ID_INFO_CLASS: i32 = 18;
    let mut info = HeldFileId {
        volume_serial: 0,
        identifier: [0; 16],
    };
    let ok = unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FILE_ID_INFO_CLASS,
            (&mut info as *mut HeldFileId).cast(),
            std::mem::size_of::<HeldFileId>() as u32,
        )
    };
    if ok == 0 || info.volume_serial == 0 || info.identifier == [0; 16] {
        return Err(HeldImageError);
    }
    Ok(info)
}

fn final_dos_path(file: &File) -> Result<PathBuf, HeldImageError> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetFinalPathNameByHandleW(
            file: *mut c_void,
            output: *mut u16,
            length: u32,
            flags: u32,
        ) -> u32;
    }
    const VOLUME_NAME_DOS: u32 = 0;
    const BUFFER: usize = 32768;
    let mut wide = vec![0u16; BUFFER];
    let len = unsafe {
        GetFinalPathNameByHandleW(
            file.as_raw_handle(),
            wide.as_mut_ptr(),
            wide.len() as u32,
            VOLUME_NAME_DOS,
        )
    } as usize;
    if len == 0 || len >= wide.len() {
        return Err(HeldImageError);
    }
    wide.truncate(len);
    Ok(PathBuf::from(std::ffi::OsString::from_wide(&wide)))
}

