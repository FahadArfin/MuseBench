// Leases on every component are acquired from the volume root down, before
// reading any image resources. No component may redirect or be renamed.
use super::image::{file_name, local_path, Image};
use std::{
    ffi::c_void, fs::{File, OpenOptions}, os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    path::Path, ptr::{null_mut, read_unaligned},
};
use windows::Win32::{
    Foundation::HANDLE,
    Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT,
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ, FILE_SHARE_WRITE,
        GetFileInformationByHandle, VOLUME_NAME_DOS, VOLUME_NAME_NT,
    },
};

#[link(name = "advapi32")]
unsafe extern "system" {
    fn GetSecurityInfo(
        file: *mut c_void, kind: u32, information: u32, owner: *mut *mut c_void,
        group: *mut *mut c_void, acl: *mut *mut c_void, sacl: *mut *mut c_void,
        descriptor: *mut *mut c_void,
    ) -> u32;
    fn IsValidSid(sid: *mut c_void) -> i32;
    fn GetLengthSid(sid: *mut c_void) -> u32;
    fn IsValidAcl(acl: *mut c_void) -> i32;
    fn GetAce(acl: *mut c_void, index: u32, out: *mut *mut c_void) -> i32;
}
#[link(name = "kernel32")]
unsafe extern "system" {
    fn LocalFree(pointer: *mut c_void) -> *mut c_void;
    fn QueryDosDeviceW(drive: *const u16, targets: *mut u16, capacity: u32) -> u32;
}

struct Descriptor(*mut c_void);
impl Drop for Descriptor {
    fn drop(&mut self) { unsafe { LocalFree(self.0); } }
}

// LocalSystem, BUILTIN\Administrators or Windows Modules Installer. A
// user-owned executable or directory fails even with a read-only DACL.
fn trusted(sid: &[u8]) -> bool {
    if sid.len() < 8 || sid[0] != 1 || sid[2..8] != [0, 0, 0, 0, 0, 5]
        || sid.len() != 8 + usize::from(sid[1]) * 4
    {
        return false;
    }
    let parts: Vec<u32> = sid[8..].chunks_exact(4)
        .map(|p| u32::from_le_bytes([p[0], p[1], p[2], p[3]])).collect();
    matches!(parts.as_slice(), [18] | [32, 544]
        | [80, 956008885, 3418522649, 1831038044, 1853292631, 2271478464])
}

fn protected(file: &File, volume_root: bool) -> bool {
    let (mut owner, mut acl, mut descriptor) = (null_mut(), null_mut(), null_mut());
    // SE_FILE_OBJECT, OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION.
    if unsafe { GetSecurityInfo(file.as_raw_handle(), 1, 5, &mut owner, null_mut(),
        &mut acl, null_mut(), &mut descriptor) } != 0 || descriptor.is_null()
    {
        return false;
    }
    let _descriptor = Descriptor(descriptor);
    if owner.is_null() || acl.is_null() || unsafe { IsValidSid(owner) == 0 || IsValidAcl(acl) == 0 } {
        return false;
    }
    // Both pointers belong to the validated descriptor retained above.
    let length = unsafe { GetLengthSid(owner) } as usize;
    if !(12..=68).contains(&length)
        || !trusted(unsafe { std::slice::from_raw_parts(owner.cast::<u8>(), length) })
    {
        return false;
    }
    let count = unsafe { read_unaligned(acl.cast::<u16>().add(2)) };
    if count == 0 || count > 128 { return false; }
    // Generic write/all, delete, owner/DACL changes, EA/attribute writes and
    // deleting children. Only the volume root may allow creating siblings.
    let forbidden = 0x500d_0150u32 | if volume_root { 0 } else { 0x06 };
    for index in 0..u32::from(count) {
        let mut raw = null_mut();
        if unsafe { GetAce(acl, index, &mut raw) } == 0 || raw.is_null() { return false; }
        let ace = raw.cast::<u8>();
        let (kind, flags, size) = unsafe {
            (*ace, *ace.add(1), read_unaligned(ace.add(2).cast::<u16>()) as usize)
        };
        if flags & 0x08 != 0 || kind == 1 { continue; } // Inherit-only or denied.
        if kind != 0 || !(20..=76).contains(&size) { return false; }
        // Only ordinary ACCESS_ALLOWED_ACE entries have this exact layout.
        let mask = unsafe { read_unaligned(ace.add(4).cast::<u32>()) };
        if mask & forbidden != 0
            && !trusted(unsafe { std::slice::from_raw_parts(ace.add(8), size - 8) })
        {
            return false;
        }
    }
    true
}

#[derive(PartialEq, Eq)]
struct Identity {
    volume: u32,
    index: u64,
    native: String,
}

fn open(path: &str) -> Option<File> {
    OpenOptions::new().access_mode(0x0002_0081) // READ_CONTROL | FILE_READ_ATTRIBUTES | FILE_LIST_DIRECTORY
        .share_mode(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0 | FILE_FLAG_BACKUP_SEMANTICS.0)
        .open(path).ok()
}

fn identity(dir: &File, path: &str) -> Option<Identity> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    unsafe { GetFileInformationByHandle(HANDLE(dir.as_raw_handle()), &mut info) }.ok()?;
    let index = (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow);
    if index == 0 || info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0
        || info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY.0 == 0
        || !file_name(dir, VOLUME_NAME_DOS)?.strip_prefix(r"\\?\")?.eq_ignore_ascii_case(path)
    {
        return None;
    }
    let native = file_name(dir, VOLUME_NAME_NT)?;
    let lower = native.to_ascii_lowercase();
    let (volume, suffix) = lower.strip_prefix(r"\device\harddiskvolume")?.split_once('\\')?;
    if volume.is_empty() || !volume.bytes().all(|b| b.is_ascii_digit())
        || !suffix.eq_ignore_ascii_case(path.get(3..)?) || !protected(dir, path.len() == 3)
    {
        return None;
    }
    Some(Identity { volume: info.dwVolumeSerialNumber, index, native })
}

struct Directory {
    path: String,
    file: File,
    identity: Identity,
}

// Reject substituted drives and ambiguous mappings before any directory
// lookup. Every leased component must resolve on this same native volume.
fn mapping(path: &str) -> Option<String> {
    let drive = path.get(..3)?;
    if !drive.as_bytes()[0].is_ascii_alphabetic() || !drive.ends_with(":\\") { return None; }
    let name = [u16::from(drive.as_bytes()[0]), u16::from(b':'), 0];
    let mut targets = [0u16; 512];
    let count = unsafe { QueryDosDeviceW(name.as_ptr(), targets.as_mut_ptr(), targets.len() as u32) };
    let target = targets.get(..count as usize)?.strip_suffix(&[0, 0])?;
    let native = String::from_utf16(target).ok()?;
    let volume = native.strip_prefix(r"\Device\HarddiskVolume")?;
    if volume.is_empty() || !volume.bytes().all(|b| b.is_ascii_digit()) { return None; }
    Some(native)
}

pub(super) struct Chain {
    volume: String,
    directories: Vec<Directory>,
}

impl Chain {
    pub(super) fn pin(path: &str, current: &dyn Fn() -> bool) -> Option<Self> {
        if !current() { return None; }
        let volume = mapping(path)?;
        if !local_path(path) { return None; }
        let parents: Vec<_> = Path::new(path).parent()?.ancestors().collect();
        if !(3..=10).contains(&parents.len()) { return None; }
        let mut directories = Vec::new();
        for parent in parents.into_iter().rev() {
            if !current() { return None; }
            let path = parent.to_str()?.to_owned();
            let file = open(&path)?;
            let identity = identity(&file, &path)?;
            if !identity.native.eq_ignore_ascii_case(&format!("{volume}{}", path.get(2..)?)) {
                return None;
            }
            directories.push(Directory { path, file, identity });
        }
        Some(Self { volume, directories })
    }

    pub(super) fn current(&self, image: &Image) -> bool {
        if mapping(&image.path).as_ref() != Some(&self.volume) || !local_path(&image.path)
            || self.directories.is_empty()
        {
            return false;
        }
        for dir in &self.directories {
            if identity(&dir.file, &dir.path).as_ref() != Some(&dir.identity)
                || open(&dir.path).and_then(|f| identity(&f, &dir.path)).as_ref() != Some(&dir.identity)
            {
                return false;
            }
        }
        let Some(suffix) = image.path.get(2..) else { return false };
        file_name(image.file(), VOLUME_NAME_NT)
            .is_some_and(|path| path.eq_ignore_ascii_case(&format!("{}{suffix}", self.volume)))
            && image.current() && protected(image.file(), false)
            && mapping(&image.path).as_ref() == Some(&self.volume)
    }
}
