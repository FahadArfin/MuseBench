//! Handle-relative temporary creation and no-replace promotion, Windows only.
use crate::nt_file::{UnicodeString, ObjectAttributes, IoStatusBlock as IoStatus, NtCreateFile, NtSetInformationFile};
use super::Rejected;
use std::{
    ffi::c_void,
    fs::File,
    os::windows::io::{AsRawHandle, FromRawHandle},
};
#[repr(C)]
struct Rename {
    replace: u8,
    root: *mut c_void,
    name_bytes: u32,
    name: [u16; 13],
}
#[repr(C)]
struct Disposition {
    delete: u8,
}
pub(super) struct Temporary {
    file: Option<File>,
    promoted: bool,
}
impl std::ops::Deref for Temporary {
    type Target = File;
    fn deref(&self) -> &File {
        self.file.as_ref().unwrap()
    }
}
impl std::ops::DerefMut for Temporary {
    fn deref_mut(&mut self) -> &mut File {
        self.file.as_mut().unwrap()
    }
}
impl Temporary {
    pub(super) fn promote(mut self) -> Result<File, Rejected> {
        promote(self.file.as_ref().ok_or(Rejected)?)?;
        self.promoted = true;
        self.file.take().ok_or(Rejected)
    }
}
impl Drop for Temporary {
    fn drop(&mut self) {
        if !self.promoted {
            if let Some(file) = self.file.as_ref() {
                if discard(file).is_err() {
                    // Drop cannot return an error. The next update attempt must
                    // review the existing partial file before proceeding.
                    eprintln!("Could not confirm removal of the update staging file.");
                }
            }
        }
    }
}
pub(super) fn create(parent: &File) -> Result<Temporary, Rejected> {
    let mut name: Vec<u16> = "installer.partial".encode_utf16().collect();
    let size = (name.len() * 2) as u16;
    let mut unicode = UnicodeString {
        length: size,
        maximum_length: size,
        buffer: name.as_mut_ptr(),
    };
    let attributes = ObjectAttributes {
        length: std::mem::size_of::<ObjectAttributes>() as u32,
        root: parent.as_raw_handle(),
        name: &mut unicode,
        attributes: 0x40 | 0x1000,
        security: std::ptr::null_mut(),
        qos: std::ptr::null_mut(),
    };
    let mut h = std::ptr::null_mut();
    let mut io = IoStatus {
        status_or_pointer: 0,
        information: 0,
    };
    // READ_DATA | WRITE_DATA | DELETE | READ_ATTRIBUTES | SYNCHRONIZE,
    // exclusive create, share-read only, non-directory, synchronous.
    let status = unsafe {
        NtCreateFile(
            &mut h,
            1 | 2 | 0x10000 | 0x80 | 0x100000,
            &attributes,
            &mut io,
            std::ptr::null(),
            0x80,
            1,
            2,
            0x20 | 0x40,
            std::ptr::null(),
            0,
        )
    };
    let file = if !h.is_null() && h as isize != -1 {
        Some(unsafe { File::from_raw_handle(h) })
    } else {
        None
    };
    if status != 0 || io.status_or_pointer as i32 != 0 || io.information != 2 {
        if let Some(file) = file.as_ref() {
            if discard(file).is_err() {
                eprintln!("Could not confirm removal of the update staging file.");
            }
        }
        return Err(Rejected);
    }
    Ok(Temporary {
        file: Some(file.ok_or(Rejected)?),
        promoted: false,
    })
}
fn promote(file: &File) -> Result<(), Rejected> {
    let name: Vec<u16> = "installer.exe".encode_utf16().collect();
    let mut info = Rename {
        replace: 0,
        root: std::ptr::null_mut(),
        name_bytes: (name.len() * 2) as u32,
        name: [0; 13],
    };
    info.name[..name.len()].copy_from_slice(&name);
    let mut io = IoStatus {
        status_or_pointer: 0,
        information: 0,
    };
    let status = unsafe {
        NtSetInformationFile(
            file.as_raw_handle(),
            &mut io,
            (&info as *const Rename).cast(),
            std::mem::size_of::<Rename>() as u32,
            10,
        )
    };
    if status != 0 || io.status_or_pointer as i32 != 0 {
        Err(Rejected)
    } else {
        Ok(())
    }
}
fn discard(file: &File) -> Result<(), Rejected> {
    let info = Disposition { delete: 1 };
    let mut io = IoStatus {
        status_or_pointer: 0,
        information: 0,
    };
    // The borrowed File owns the live handle for the duration of this
    // synchronous call. The stack buffers remain valid until it returns.
    let status = unsafe {
        NtSetInformationFile(
            file.as_raw_handle(),
            &mut io,
            (&info as *const Disposition).cast(),
            std::mem::size_of::<Disposition>() as u32,
            13,
        )
    };
    if status == 0 && io.status_or_pointer as i32 == 0 {
        Ok(())
    } else {
        Err(Rejected)
    }
}
