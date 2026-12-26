//! Optional access to the Windows-provided ICU. One module reference keeps
//! resolved function pointers valid for the lifetime of the process.
use std::{
    ffi::{c_char, c_void, CStr},
    ptr::{self, NonNull},
    sync::OnceLock,
};

#[link(name = "kernel32")]
unsafe extern "system" {
    fn LoadLibraryExW(name: *const u16, file: *mut c_void, flags: u32) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const c_char) -> *mut c_void;
}
struct SystemIcu(NonNull<c_void>);
// Windows module handles are process-wide; this reference is never released.
unsafe impl Send for SystemIcu {}
unsafe impl Sync for SystemIcu {}

pub(crate) fn symbol(name: &CStr) -> Option<NonNull<c_void>> {
    static ICU: OnceLock<Option<SystemIcu>> = OnceLock::new();
    let module = ICU
        .get_or_init(|| {
            const LOAD_LIBRARY_SEARCH_SYSTEM32: u32 = 0x800;
            NonNull::new(unsafe {
                LoadLibraryExW(
                    windows::core::w!("icu.dll").as_ptr(),
                    ptr::null_mut(),
                    LOAD_LIBRARY_SEARCH_SYSTEM32,
                )
            })
            .map(SystemIcu)
        })
        .as_ref()?;
    NonNull::new(unsafe { GetProcAddress(module.0.as_ptr(), name.as_ptr()) })
}

pub(crate) fn local_timezone() -> Option<String> {
    type DefaultZone = unsafe extern "C" fn(*mut u16, i32, *mut i32) -> i32;
    let zone: DefaultZone =
        unsafe { std::mem::transmute(symbol(c"ucal_getDefaultTimeZone")?.as_ptr()) };
    let mut units = [0u16; 128];
    let mut status = 0;
    let n = usize::try_from(unsafe { zone(units.as_mut_ptr(), units.len() as i32, &mut status) })
        .ok()?;
    if status > 0 || n == 0 || n >= units.len() {
        return None;
    }
    let id = String::from_utf16(&units[..n]).ok()?;
    (!id.chars().any(char::is_control)).then_some(id)
}

// An owned, thread-local collator for the Windows system ICU.
type Open = unsafe extern "C" fn(*const std::ffi::c_char, *mut i32) -> *mut c_void;
type Close = unsafe extern "C" fn(*mut c_void);
type Key = unsafe extern "C" fn(*const c_void, *const u16, i32, *mut u8, i32) -> i32;
pub(crate) struct Collator {
    raw: std::ptr::NonNull<c_void>,
    close: Close,
    sort_key: Key,
}
impl Drop for Collator {
    fn drop(&mut self) {
        // SAFETY: open returned this uniquely owned non-null ICU collator.
        unsafe { (self.close)(self.raw.as_ptr()) }
    }
}
impl Collator {
    pub(crate) fn open(locale: Option<&CStr>) -> Option<Self> {
        // SAFETY: fixed ICU C signatures from the pinned Windows system DLL.
        let open: Open = unsafe { std::mem::transmute(symbol(c"ucol_open")?.as_ptr()) };
        let close: Close = unsafe { std::mem::transmute(symbol(c"ucol_close")?.as_ptr()) };
        let sort_key: Key = unsafe { std::mem::transmute(symbol(c"ucol_getSortKey")?.as_ptr()) };
        let mut status = 0;
        // A null locale selects ICU's default locale.
        let raw = unsafe { open(locale.map_or(std::ptr::null(), CStr::as_ptr), &mut status) };
        let this = Self {
            raw: std::ptr::NonNull::new(raw)?,
            close,
            sort_key,
        };
        if status > 0 {
            return None;
        }
        Some(this)
    }

    pub(crate) fn key(&self, name: &str) -> Option<Vec<u8>> {
        let units: Vec<_> = name.encode_utf16().collect();
        let length = i32::try_from(units.len()).ok()?;
        let mut key = [0u8; 2048];
        // SAFETY: UTF-16 input and output buffers remain valid for the whole call;
        // their lengths fit the ICU signed length parameters.
        let n = unsafe {
            (self.sort_key)(
                self.raw.as_ptr(),
                units.as_ptr(),
                length,
                key.as_mut_ptr(),
                key.len() as i32,
            )
        };
        let bytes = key.get(..usize::try_from(n).ok()?)?;
        if bytes.last() != Some(&0) {
            return None;
        }
        Some(bytes.to_owned())
    }
}
