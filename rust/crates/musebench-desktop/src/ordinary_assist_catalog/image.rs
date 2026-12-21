use super::{policy, session::Owner};
use sha2::{Digest, Sha256};
use std::{
    fs::{File, OpenOptions},
    os::windows::{
        fs::{FileExt, OpenOptionsExt},
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::{Component, Path, Prefix}, sync::Arc,
};
use windows::{
    core::{PCWSTR, PWSTR},
    Win32::{
        Foundation::{FILETIME, HANDLE, WAIT_TIMEOUT},
        Storage::FileSystem::{
            BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT,
            FILE_BASIC_INFO, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ, FileBasicInfo,
            GETFINALPATHNAMEBYHANDLE_FLAGS, GetDriveTypeW, GetFileInformationByHandle,
            GetFileInformationByHandleEx, GetFinalPathNameByHandleW, VOLUME_NAME_DOS, VOLUME_NAME_NT,
        },
        System::Threading::{
            GetProcessId, GetProcessTimes, OpenProcess, PROCESS_NAME_FORMAT, PROCESS_NAME_NATIVE,
            PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
            QueryFullProcessImageNameW, WaitForSingleObject,
        },
    },
};

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetSystemWindowsDirectoryW(name: *mut u16, capacity: u32) -> u32;
}

pub(super) fn system_directory() -> Option<String> {
    let mut buffer = [0u16; 1024];
    let len = unsafe { GetSystemWindowsDirectoryW(buffer.as_mut_ptr(), 1024) } as usize;
    if len == 0 || len >= buffer.len() { return None; }
    String::from_utf16(&buffer[..len]).ok()
}

pub(super) fn local_path(path: &str) -> bool {
    let value = Path::new(path);
    let Some(Component::Prefix(prefix)) = value.components().next() else { return false };
    if !matches!(prefix.kind(), Prefix::Disk(_)) || !value.is_absolute() || path.contains(['/', '\0'])
        || path.get(2..).is_none_or(|p| p.contains(':')) || path.split('\\').any(|s| s.ends_with(['.', ' ']))
    {
        return false;
    }
    let drive: Vec<u16> = path.encode_utf16().take(3).chain([0]).collect();
    // Fixed local drives only. Never open an executable on a network share.
    if unsafe { GetDriveTypeW(PCWSTR(drive.as_ptr())) } != 3 { return false; }
    let Some(system) = system_directory() else { return false };
    let lower = path.to_lowercase();
    !lower.starts_with(&format!("{}\\", system.trim_end_matches('\\').to_lowercase()))
        && !lower.contains(r"\windows\systemapps\")
        && !lower.contains(r"\windows defender\")
}

pub(super) fn file_name(file: &File, flags: GETFINALPATHNAMEBYHANDLE_FLAGS) -> Option<String> {
    let mut data = vec![0u16; 32768];
    let count = unsafe { GetFinalPathNameByHandleW(HANDLE(file.as_raw_handle()), &mut data, flags) } as usize;
    if count == 0 || count >= data.len() { return None; }
    String::from_utf16(&data[..count]).ok()
}

fn process_name(handle: HANDLE, format: PROCESS_NAME_FORMAT) -> Option<String> {
    let mut data = vec![0u16; 32768];
    let mut length = data.len() as u32;
    unsafe { QueryFullProcessImageNameW(handle, format, PWSTR(data.as_mut_ptr()), &mut length) }.ok()?;
    if length == 0 || length as usize >= data.len() { return None; }
    String::from_utf16(&data[..length as usize]).ok()
}

fn created(handle: HANDLE) -> Option<u64> {
    let [mut start, mut exit, mut kernel, mut user] = [FILETIME::default(); 4];
    unsafe { GetProcessTimes(handle, &mut start, &mut exit, &mut kernel, &mut user) }.ok()?;
    let time = (u64::from(start.dwHighDateTime) << 32) | u64::from(start.dwLowDateTime);
    (time != 0).then_some(time)
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Stamp {
    volume: u32,
    index: u64,
    size: u64,
    created: u64,
    written: u64,
    changed: u64,
}
fn stamp(file: &File) -> Option<Stamp> {
    let handle = HANDLE(file.as_raw_handle());
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    let mut times = FILE_BASIC_INFO::default();
    unsafe {
        GetFileInformationByHandle(handle, &mut info).ok()?;
        GetFileInformationByHandleEx(handle, FileBasicInfo, (&mut times as *mut FILE_BASIC_INFO).cast(),
            std::mem::size_of::<FILE_BASIC_INFO>() as u32).ok()?;
    }
    let size = (u64::from(info.nFileSizeHigh) << 32) | u64::from(info.nFileSizeLow);
    let index = (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow);
    if index == 0 || size == 0 || size > 256 * 1024 * 1024 || info.nNumberOfLinks != 1
        || info.dwFileAttributes & (FILE_ATTRIBUTE_DIRECTORY.0 | FILE_ATTRIBUTE_REPARSE_POINT.0) != 0
    {
        return None;
    }
    Some(Stamp {
        volume: info.dwVolumeSerialNumber, index, size,
        created: times.CreationTime.try_into().ok()?, written: times.LastWriteTime.try_into().ok()?,
        changed: times.ChangeTime.try_into().ok()?,
    })
}

fn open(path: &str) -> Option<File> {
    OpenOptions::new().read(true).share_mode(FILE_SHARE_READ.0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0).open(path).ok()
}

pub(super) struct Image {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) path: String,
    native: String,
    stamp: Stamp,
    file: File,
}
impl Image {
    pub(super) fn read(path: &str, current: &dyn Fn() -> bool) -> Option<Self> {
        if !current() || !local_path(path) { return None; }
        policy::image_name(path)?;
        let file = open(path)?;
        let before = stamp(&file)?;
        let canonical = file_name(&file, VOLUME_NAME_DOS)?.strip_prefix(r"\\?\")?.to_owned();
        let native = file_name(&file, VOLUME_NAME_NT)?;
        if path.to_lowercase() != canonical.to_lowercase() || !local_path(&canonical)
            || !native.to_ascii_lowercase().starts_with(r"\device\harddiskvolume")
        {
            return None;
        }
        let name = policy::image_name(&canonical)?;
        if !current() || !policy::resource_allowed(&canonical) { return None; }
        let mut hash = Sha256::new();
        let mut offset = 0;
        let mut data = vec![0; 128 * 1024];
        while offset < before.size {
            if !current() { return None; }
            let size = data.len().min((before.size - offset) as usize);
            let read = file.seek_read(&mut data[..size], offset).ok()?;
            if read == 0 { return None; }
            hash.update(&data[..read]);
            offset += read as u64;
        }
        // Electron hashes the lower-case canonical DOS path, a zero byte and
        // the *hexadecimal* content digest, all encoded as UTF-8.
        let content = format!("{:x}", hash.finalize());
        let id = format!("{:x}", Sha256::digest(format!("{}\0{content}", canonical.to_lowercase()).as_bytes()));
        let image = Self { id, name, path: canonical, native, stamp: before, file };
        (current() && image.current()).then_some(image)
    }

    pub(super) fn file(&self) -> &File { &self.file }

    pub(super) fn matches_process(&self, handle: HANDLE) -> bool {
        process_name(handle, PROCESS_NAME_WIN32)
            .is_some_and(|p| p.to_lowercase() == self.path.to_lowercase())
            && process_name(handle, PROCESS_NAME_NATIVE)
                .is_some_and(|p| p.to_lowercase() == self.native.to_lowercase())
    }

    pub(super) fn current(&self) -> bool {
        if stamp(&self.file) != Some(self.stamp) { return false; }
        let Some(live) = open(&self.path) else { return false };
        stamp(&live) == Some(self.stamp)
            && file_name(&live, VOLUME_NAME_NT).as_deref() == Some(self.native.as_str())
            && file_name(&live, VOLUME_NAME_DOS).as_deref().and_then(|s| s.strip_prefix(r"\\?\"))
                == Some(self.path.as_str())
    }
}

pub(super) struct Process {
    pub(super) pid: u32,
    pub(super) image: Arc<Image>,
    handle: OwnedHandle,
    started: u64,
}

impl Process {
    pub(super) fn open(
        pid: u32, owner: &Owner, images: &[Arc<Image>], current: &dyn Fn() -> bool,
    ) -> Option<Self> {
        if pid == 0 || pid == std::process::id() || !current() { return None; }
        let raw = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE, false, pid) }.ok()?;
        if raw.is_invalid() { return None; }
        // Retaining the read-only process handle prevents a recycled PID from
        // substituting a different process between approval and observation.
        let handle = unsafe { OwnedHandle::from_raw_handle(raw.0) };
        if !owner.owns(raw) || unsafe { WaitForSingleObject(raw, 0) } != WAIT_TIMEOUT { return None; }
        let started = created(raw)?;
        let path = process_name(raw, PROCESS_NAME_WIN32)?;
        let key = path.to_lowercase();
        let image = match images.iter().find(|i| i.path.to_lowercase() == key) {
            Some(held) => Arc::clone(held),
            None => Arc::new(Image::read(&path, current)?),
        };
        let process = Self { pid, image, handle, started };
        (current() && process.current(owner)).then_some(process)
    }

    pub(super) fn current(&self, owner: &Owner) -> bool {
        let handle = HANDLE(self.handle.as_raw_handle());
        let stamp = self.image.stamp;
        (unsafe { GetProcessId(handle) == self.pid && WaitForSingleObject(handle, 0) == WAIT_TIMEOUT })
            && created(handle) == Some(self.started)
            && stamp.created.max(stamp.written).max(stamp.changed) <= self.started
            && owner.owns(handle)
            && self.image.matches_process(handle)
            && self.image.current()
    }
}
