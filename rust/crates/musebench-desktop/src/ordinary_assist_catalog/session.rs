use std::{ffi::c_void, mem::size_of, os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle}};
use windows::Win32::{
    Foundation::HANDLE,
    Security::{
        GetTokenInformation, SID_AND_ATTRIBUTES, TOKEN_INFORMATION_CLASS, TOKEN_QUERY,
        TokenElevation, TokenIntegrityLevel, TokenSessionId, TokenUIAccess, TokenUser,
    },
    System::Threading::{GetCurrentProcess, GetCurrentThreadId, OpenProcessToken},
};

// The desktop crate already links User32. Keep desktop inspection read-only.
// A thread's desktop and the process window station are borrowed handles.
#[link(name = "user32")]
unsafe extern "system" {
    fn GetThreadDesktop(id: u32) -> isize;
    fn GetProcessWindowStation() -> isize;
    fn OpenInputDesktop(flags: u32, inherit: i32, access: u32) -> isize;
    fn GetUserObjectInformationW(object: isize, index: u32, out: *mut u16, bytes: u32, used: *mut u32) -> i32;
    fn CloseDesktop(desktop: isize) -> i32;
}
#[link(name = "wtsapi32")]
unsafe extern "system" {
    fn WTSQuerySessionInformationW(server: *mut c_void, id: u32, class: i32, data: *mut *mut u8, length: *mut u32) -> i32;
    fn WTSFreeMemory(data: *mut c_void);
}

fn named(handle: isize, expected: &str) -> bool {
    let mut text = [0u16; 256];
    let mut used = 0;
    // UOI_NAME uses a byte length, including the terminating UTF-16 NUL.
    handle != 0 && unsafe {
        GetUserObjectInformationW(handle, 2, text.as_mut_ptr(), 512, &mut used) != 0
    } && used <= 512 && text.iter().position(|unit| *unit == 0) == Some(expected.len())
        && String::from_utf16(&text[..expected.len()]).is_ok_and(|name| name.eq_ignore_ascii_case(expected))
}

pub(super) fn default_desktop(thread: u32) -> bool {
    thread != 0 && named(unsafe { GetThreadDesktop(thread) }, "Default")
}

fn interactive(id: u32) -> bool {
    if id == 0 || !named(unsafe { GetProcessWindowStation() }, "WinSta0")
        || !default_desktop(unsafe { GetCurrentThreadId() })
    {
        return false;
    }
    let mut data = std::ptr::null_mut();
    let mut len = 0;
    // WTSConnectState / WTSActive. The API owns this allocation until free.
    if unsafe { WTSQuerySessionInformationW(std::ptr::null_mut(), id, 8, &mut data, &mut len) } == 0
        || data.is_null()
    {
        return false;
    }
    let active = len == 4 && unsafe { data.cast::<u32>().read_unaligned() } == 0;
    unsafe { WTSFreeMemory(data.cast()) };
    if !active { return false; }
    // DESKTOP_READOBJECTS only. Failure includes protected and locked desktops.
    let input = unsafe { OpenInputDesktop(0, 0, 1) };
    if input == 0 { return false; }
    let default = named(input, "Default");
    let closed = unsafe { CloseDesktop(input) } != 0;
    default && closed
}

fn number(token: HANDLE, class: TOKEN_INFORMATION_CLASS) -> Option<u32> {
    let (mut value, mut written) = (0u32, 0);
    unsafe { GetTokenInformation(token, class, Some((&mut value as *mut u32).cast()), 4, &mut written) }.ok()?;
    (written == 4).then_some(value)
}

fn sid(token: HANDLE, class: TOKEN_INFORMATION_CLASS) -> Option<Vec<u8>> {
    // TOKEN_USER and TOKEN_MANDATORY_LABEL both begin with SID_AND_ATTRIBUTES.
    // Copy only the self-contained SID after checking its offset and length.
    let mut storage = [0usize; 128];
    let mut written = 0;
    let capacity = std::mem::size_of_val(&storage);
    unsafe {
        GetTokenInformation(token, class, Some(storage.as_mut_ptr().cast()), capacity as u32, &mut written)
    }.ok()?;
    let size = written as usize;
    if size < size_of::<SID_AND_ATTRIBUTES>() || size > capacity { return None; }
    let entry = unsafe { &*storage.as_ptr().cast::<SID_AND_ATTRIBUTES>() };
    let offset = (entry.Sid.0 as usize).checked_sub(storage.as_ptr() as usize)?;
    if offset < size_of::<SID_AND_ATTRIBUTES>() || offset > size { return None; }
    let bytes = unsafe { std::slice::from_raw_parts(storage.as_ptr().cast::<u8>(), size) };
    let sid = bytes.get(offset..)?;
    if sid.len() < 8 || sid[0] != 1 || !(1..=15).contains(&sid[1]) { return None; }
    Some(sid.get(..8 + 4 * usize::from(sid[1]))?.to_vec())
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Owner {
    session: u32,
    user: Vec<u8>,
}

impl Owner {
    fn read(process: HANDLE) -> Option<Self> {
        let mut token = HANDLE::default();
        unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) }.ok()?;
        if token.is_invalid() { return None; }
        // OpenProcessToken returned a new owned handle, closed on every exit.
        let handle = unsafe { OwnedHandle::from_raw_handle(token.0) };
        let token = HANDLE(handle.as_raw_handle());
        if number(token, TokenElevation)? != 0 || number(token, TokenUIAccess)? != 0 {
            return None;
        }
        let label = sid(token, TokenIntegrityLevel)?;
        if label.len() != 12 || label[..8] != [1, 1, 0, 0, 0, 0, 0, 16] { return None; }
        let integrity = u32::from_le_bytes(label[8..].try_into().ok()?);
        if !(0x1000..=0x2000).contains(&integrity) { return None; }
        Some(Self { session: number(token, TokenSessionId)?, user: sid(token, TokenUser)? })
    }

    pub(super) fn local() -> Option<Self> {
        let owner = Self::read(unsafe { GetCurrentProcess() })?;
        interactive(owner.session).then_some(owner)
    }

    pub(super) fn owns(&self, process: HANDLE) -> bool {
        Self::read(process).as_ref() == Some(self)
    }

    pub(super) fn current(&self) -> bool {
        Self::local().as_ref() == Some(self)
    }
}
