//! STARTUPINFOEX attribute storage for the reviewed Job and HPCON.
use super::ReviewedPseudoConsole;
use std::{ffi::c_void, io, mem::size_of, os::windows::io::{AsRawHandle, BorrowedHandle}};

#[link(name = "kernel32")]
unsafe extern "system" {
    fn InitializeProcThreadAttributeList(list: *mut c_void, count: u32, flags: u32, size: *mut usize) -> i32;
    fn UpdateProcThreadAttribute(list: *mut c_void, flags: u32, attribute: usize,
        value: *mut c_void, size: usize, previous: *mut c_void, returned: *mut usize) -> i32;
    fn DeleteProcThreadAttributeList(list: *mut c_void);
}
const JOB_LIST: usize = 0x0002_000d;
const PSEUDOCONSOLE: usize = 0x0002_0016;
const MAX_ATTRIBUTE_BYTES: usize = 65536;

/// Owns the initialized list and borrows both owners until the list is dropped.
/// The caller must retain this object throughout any future CreateProcess call.
pub(in crate::process) struct Attributes<'a> {
    storage: Vec<usize>,
    job_value: Box<*mut c_void>,
    _job: BorrowedHandle<'a>,
    _console: &'a ReviewedPseudoConsole,
}
impl<'a> Attributes<'a> {
    pub(super) fn new(job: BorrowedHandle<'a>, console: &'a ReviewedPseudoConsole) -> io::Result<Self> {
        let raw = job.as_raw_handle();
        if raw.is_null() || raw as isize == -1 || console.handle == 0 || console.requests.is_none() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "invalid Job or pseudoconsole"));
        }
        let mut bytes = 0usize;
        // The sizing call is expected to fail with insufficient buffer.
        unsafe { InitializeProcThreadAttributeList(std::ptr::null_mut(), 2, 0, &mut bytes); }
        if bytes == 0 || bytes > MAX_ATTRIBUTE_BYTES {
            return Err(io::Error::other("invalid attribute list size"));
        }
        let mut storage = vec![0usize; bytes.div_ceil(size_of::<usize>())];
        let list = storage.as_mut_ptr().cast();
        if unsafe { InitializeProcThreadAttributeList(list, 2, 0, &mut bytes) } == 0 {
            return Err(io::Error::last_os_error());
        }
        // Construct the owner before updates so every failure deletes the list.
        let mut result = Self { storage, job_value: Box::new(raw), _job: job, _console: console };
        let list = result.as_mut_ptr();
        let job_ptr = (&mut *result.job_value as *mut *mut c_void).cast();
        if unsafe { UpdateProcThreadAttribute(list, 0, JOB_LIST, job_ptr, size_of::<*mut c_void>(),
            std::ptr::null_mut(), std::ptr::null_mut()) } == 0 {
            return Err(io::Error::last_os_error());
        }
        // Windows expects the HPCON value itself as lpValue, not its address.
        if unsafe { UpdateProcThreadAttribute(list, 0, PSEUDOCONSOLE, console.handle as *mut c_void,
            size_of::<isize>(), std::ptr::null_mut(), std::ptr::null_mut()) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(result)
    }
    pub(in crate::process) fn as_mut_ptr(&mut self) -> *mut c_void { self.storage.as_mut_ptr().cast() }
}
impl Drop for Attributes<'_> {
    fn drop(&mut self) { unsafe { DeleteProcThreadAttributeList(self.storage.as_mut_ptr().cast()); } }
}