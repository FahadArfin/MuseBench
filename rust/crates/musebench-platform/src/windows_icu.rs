//! Optional access to the Windows-provided ICU. One module reference keeps
//! resolved function pointers valid for the lifetime of the process.
use std::{
    ffi::{CStr, c_char, c_void},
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
