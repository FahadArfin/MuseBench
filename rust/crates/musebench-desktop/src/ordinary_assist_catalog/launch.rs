use super::{image, registered::Registration, Image, Owner, CANCELLED, STALE};
use std::{cell::Cell, mem::size_of, path::Path, time::{Duration, Instant}};
use windows::{
    core::{PCWSTR, PWSTR},
    Win32::{
        Foundation::{CloseHandle, WAIT_OBJECT_0, WAIT_TIMEOUT},
        System::Threading::{
            CreateProcessW, GetProcessId, GetProcessIdOfThread, GetThreadId, ResumeThread,
            TerminateProcess, WaitForSingleObject, CREATE_SUSPENDED, CREATE_UNICODE_ENVIRONMENT,
            PROCESS_INFORMATION, STARTUPINFOW,
        },
    },
};

const FAILED: &str = "Windows could not confirm the program start. Check the app before continuing.";
const CLEANUP_UNKNOWN: &str = "Windows could not confirm that the program stopped. Check the app before trying again.";

fn wide(text: &str) -> Vec<u16> { text.encode_utf16().chain([0]).collect() }

fn environment() -> Option<Vec<u16>> {
    // Construct a fresh, sorted, double-NUL-terminated environment. Never
    // inherit MuseBench credentials, provider settings, search paths, hooks,
    // or registry-supplied App Paths directory lists.
    let root = image::system_directory()?;
    let drive = root.get(..2)?;
    if !drive.as_bytes()[0].is_ascii_alphabetic() || !drive.ends_with(':')
        || !root.get(2..)?.starts_with('\\') || root.contains([';', '"', '=', '%', '\0'])
    {
        return None;
    }
    Some(wide(&format!("PATH={root}\\System32\0SystemDrive={drive}\0SystemRoot={root}\0WINDIR={root}\0")))
}

// Retain exactly the handles returned by CreateProcessW. A failed check,
// cancellation or unwind before successful resumption triggers termination of
// the suspended child. A successfully resumed app belongs to the user.
struct Child {
    handles: PROCESS_INFORMATION,
    resumed: bool,
}

// Child owns both handles on the calling launch worker from successful
// CreateProcessW until this scope exits. No handle is borrowed by another
// thread. Explicit abort waits while the process handle remains valid and
// reports uncertainty to the caller. Drop cannot return an error, so during
// unwinding it retries termination and closes the owned handles best-effort.
impl Drop for Child {
    fn drop(&mut self) {
        unsafe {
            if !self.resumed && !self.handles.hProcess.is_invalid() {
                let _ = TerminateProcess(self.handles.hProcess, 125);
                let _ = WaitForSingleObject(self.handles.hProcess, 500);
            }
            if !self.handles.hThread.is_invalid() { let _ = CloseHandle(self.handles.hThread); }
            if !self.handles.hProcess.is_invalid() { let _ = CloseHandle(self.handles.hProcess); }
        }
    }
}

fn cleanup_error(confirmed: bool) -> &'static str {
    if confirmed { FAILED } else { CLEANUP_UNKNOWN }
}

impl Child {
    // A failed launch is not a successful cleanup. The process handle remains
    // owned through this wait; Drop makes one final best-effort attempt.
    fn abort(&self) -> &'static str {
        unsafe {
            let _ = TerminateProcess(self.handles.hProcess, 125);
            cleanup_error(WaitForSingleObject(self.handles.hProcess, 500) == WAIT_OBJECT_0)
        }
    }

    fn matches(&self, image: &Image, owner: &Owner) -> bool {
        let info = &self.handles;
        let process = info.hProcess;
        let thread = info.hThread;
        !process.is_invalid() && !thread.is_invalid() && info.dwProcessId != 0 && info.dwThreadId != 0
            && unsafe {
                GetProcessId(process) == info.dwProcessId && GetProcessIdOfThread(thread) == info.dwProcessId
                    && GetThreadId(thread) == info.dwThreadId
                    && WaitForSingleObject(process, 0) == WAIT_TIMEOUT
                    && WaitForSingleObject(thread, 0) == WAIT_TIMEOUT
            }
            && owner.owns(process) && image.matches_process(process)
    }
}

pub(super) fn once(
    entry: &Registration, image: &Image, owner: &Owner, current: &dyn Fn() -> bool,
) -> Result<u32, &'static str> {
    let until = Instant::now() + Duration::from_secs(5);
    let active = || Instant::now() < until && current() && Instant::now() < until;
    let live = || active() && entry.current(image) && owner.current() && active();
    if !entry.consume() || !live() { return Err(CANCELLED); }

    // Rehash the same pinned image. The outer approval check also reads the
    // saved policy, so poll that at bounded intervals during chunked hashing.
    let checked = Cell::new(Instant::now());
    let during_hash = || {
        if Instant::now() >= until { return false; }
        if checked.get().elapsed() < Duration::from_millis(40) { return true; }
        checked.set(Instant::now());
        active()
    };
    let verified = Image::read(&image.path, &during_hash).ok_or(STALE)?;
    if verified.id != image.id || verified.path != image.path || !live()
        || !entry.trusted(image) || !active()
    {
        return Err(STALE);
    }

    let program = wide(&image.path);
    let mut command = wide(&format!("\"{}\"", image.path)); // argv[0] only
    let directory = wide(Path::new(&image.path).parent().and_then(Path::to_str).ok_or(STALE)?);
    let environment = environment().ok_or(STALE)?;
    let mut desktop = wide(r"WinSta0\Default");
    let startup = STARTUPINFOW {
        cb: size_of::<STARTUPINFOW>() as u32,
        lpDesktop: PWSTR(desktop.as_mut_ptr()),
        ..Default::default()
    };
    let mut handles = PROCESS_INFORMATION::default();
    if !live() { return Err(CANCELLED); }
    // Explicit absolute application, no shell, elevation, association lookup,
    // inherited handles or extra arguments. The initial thread stays suspended
    // until its actual process, session, registration and approval agree.
    unsafe {
        CreateProcessW(
            PCWSTR(program.as_ptr()), Some(PWSTR(command.as_mut_ptr())), None, None, false,
            CREATE_SUSPENDED | CREATE_UNICODE_ENVIRONMENT, Some(environment.as_ptr().cast()),
            PCWSTR(directory.as_ptr()), &startup, &mut handles,
        )
    }.map_err(|_| FAILED)?;
    let mut child = Child { handles, resumed: false };
    if !active() || !child.matches(image, owner) || !live() { return Err(child.abort()); }
    if unsafe { ResumeThread(child.handles.hThread) } != 1 { return Err(child.abort()); }
    child.resumed = true;
    Ok(child.handles.dwProcessId)
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn unconfirmed_child_cleanup_requires_review() {
    assert_eq!(cleanup_error(false), CLEANUP_UNKNOWN);
    assert_eq!(cleanup_error(true), FAILED);
}