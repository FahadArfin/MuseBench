//! The in-box desktop recognizer is selected from a local SAPI token. Only
//! the Windows system speech libraries and fixed SAPI classes are admitted.
use super::SpeechCaptureError as Error;
use std::{
    ffi::{c_char, c_void},
    fs::{File, OpenOptions},
    os::windows::{ffi::OsStrExt, fs::OpenOptionsExt, io::AsRawHandle},
    path::{Path, PathBuf},
};
use windows::core::{Interface, GUID, HRESULT, PCWSTR};
use windows::Win32::System::Com::IClassFactory;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetSystemDirectoryW(out: *mut u16, n: u32) -> u32;
    fn LoadLibraryExW(name: *const u16, reserved: *mut c_void, flags: u32) -> *mut c_void;
    fn FreeLibrary(module: *mut c_void) -> i32;
    fn GetModuleFileNameW(module: *mut c_void, out: *mut u16, n: u32) -> u32;
    fn GetProcAddress(module: *mut c_void, name: *const c_char) -> *mut c_void;
}
#[link(name = "advapi32")]
unsafe extern "system" {
    fn RegOpenKeyExW(
        root: isize,
        key: *const u16,
        options: u32,
        access: u32,
        out: *mut isize,
    ) -> i32;
    fn RegGetValueW(
        root: isize,
        key: *const u16,
        name: *const u16,
        flags: u32,
        kind: *mut u32,
        data: *mut c_void,
        bytes: *mut u32,
    ) -> i32;
    fn RegCloseKey(key: isize) -> i32;
}
const ENGINE: &str = "{DAC9F469-0C67-4643-9258-87EC128C5941}";
pub(super) fn engine_clsid(clsid: &str) -> bool {
    clsid.eq_ignore_ascii_case(ENGINE)
}
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}
fn system() -> Result<PathBuf, Error> {
    let mut buf = [0; 32768];
    let n = unsafe { GetSystemDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
    if n == 0 || n >= buf.len() {
        return Err(Error::Unavailable);
    }
    Ok(PathBuf::from(
        String::from_utf16(&buf[..n]).map_err(|_| Error::Unavailable)?,
    ))
}
fn id(file: &File) -> Result<(u32, u32, u32), Error> {
    use windows::Win32::{
        Foundation::HANDLE,
        Storage::FileSystem::{GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION},
    };
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info) }
        .map_err(|_| Error::Unavailable)?;
    Ok((
        info.dwVolumeSerialNumber,
        info.nFileIndexHigh,
        info.nFileIndexLow,
    ))
}
pub(super) struct SystemDll {
    file: File,
    module: *mut c_void,
}
impl Drop for SystemDll {
    fn drop(&mut self) {
        unsafe {
            FreeLibrary(self.module);
        }
    }
}
impl SystemDll {
    pub(super) fn open(relative: &str) -> Result<Self, Error> {
        let path = system()?.join(relative);
        let file = OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&path)
            .map_err(|_| Error::Unavailable)?;
        if !file.metadata().is_ok_and(|m| m.is_file()) {
            return Err(Error::Unavailable);
        }
        let name = path
            .as_os_str()
            .encode_wide()
            .chain(Some(0))
            .collect::<Vec<_>>();
        let module = unsafe { LoadLibraryExW(name.as_ptr(), std::ptr::null_mut(), 0x100 | 0x800) };
        if module.is_null() {
            return Err(Error::Unavailable);
        }
        let result = Self { file, module };
        let mut buffer = [0; 32768];
        let n = unsafe { GetModuleFileNameW(module, buffer.as_mut_ptr(), buffer.len() as u32) }
            as usize;
        if n == 0 || n >= buffer.len() {
            return Err(Error::Unavailable);
        }
        let loaded = String::from_utf16(&buffer[..n]).map_err(|_| Error::Unavailable)?;
        if id(&File::open(loaded).map_err(|_| Error::Unavailable)?)? != id(&result.file)? {
            return Err(Error::Unavailable);
        }
        Ok(result)
    }
    pub(super) fn component<T: Interface>(&self, id: &GUID) -> Result<T, Error> {
        type GetClass =
            unsafe extern "system" fn(*const GUID, *const GUID, *mut *mut c_void) -> HRESULT;
        unsafe {
            let p = GetProcAddress(self.module, c"DllGetClassObject".as_ptr());
            if p.is_null() {
                return Err(Error::Unavailable);
            }
            let class: GetClass = std::mem::transmute(p);
            let mut raw = std::ptr::null_mut();
            class(id, &IClassFactory::IID, &mut raw)
                .ok()
                .map_err(|_| Error::Unavailable)?;
            if raw.is_null() {
                return Err(Error::Unavailable);
            }
            let factory = IClassFactory::from_raw(raw);
            factory.CreateInstance(None).map_err(|_| Error::Unavailable)
        }
    }
    pub(super) fn check_engine_registration(&self) -> Result<(), Error> {
        const HKCU: isize = 0x80000001u32 as i32 as isize;
        const HKCR: isize = 0x80000000u32 as i32 as isize;
        let class = format!("CLSID\\{ENGINE}");
        for (root, key) in [
            (HKCU, format!("Software\\Classes\\{class}")),
            (HKCR, format!("{class}\\TreatAs")),
            (HKCR, format!("{class}\\AutoConvertTo")),
        ] {
            let mut found = 0;
            match unsafe { RegOpenKeyExW(root, wide(&key).as_ptr(), 0, 0x20019, &mut found) } {
                2 | 3 => (),
                0 => {
                    unsafe {
                        RegCloseKey(found);
                    }
                    return Err(Error::Unavailable);
                }
                _ => return Err(Error::Unavailable),
            }
        }
        let mut path = [0u16; 32768];
        let mut bytes = (path.len() * 2) as u32;
        let key = wide(&format!("{class}\\InprocServer32"));
        let rc = unsafe {
            RegGetValueW(
                HKCR,
                key.as_ptr(),
                PCWSTR::null().0,
                0x2 | 0x4,
                std::ptr::null_mut(),
                path.as_mut_ptr().cast(),
                &mut bytes,
            )
        };
        if rc != 0 || bytes < 4 || bytes % 2 != 0 || bytes as usize > path.len() * 2 {
            return Err(Error::Unavailable);
        }
        // For an expanded REG_EXPAND_SZ, pcbData can cover more space than
        // the terminated expanded name (depending on the original variable).
        let end = path[..bytes as usize / 2]
            .iter()
            .position(|v| *v == 0)
            .ok_or(Error::Unavailable)?;
        let s = String::from_utf16(&path[..end]).map_err(|_| Error::Unavailable)?;
        if id(&File::open(Path::new(&s)).map_err(|_| Error::Unavailable)?)? != id(&self.file)? {
            return Err(Error::Unavailable);
        }
        Ok(())
    }
}
