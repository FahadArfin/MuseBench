//! Private ConPTY pipe endpoints and cancellable output worker.
use std::{ffi::c_void, fs::File, io::{self, Read}, os::windows::io::{AsRawHandle, BorrowedHandle, FromRawHandle, OwnedHandle}, sync::{Arc, Mutex, atomic::{AtomicBool, Ordering}}, thread::{self, JoinHandle}, time::{Duration, Instant}};

const PIPE_CAPACITY: u32 = 8192;
const OUTPUT_LIMIT: usize = 128 * 1024;
#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreatePipe(read: *mut *mut c_void, write: *mut *mut c_void, attributes: *mut c_void, size: u32) -> i32;
    fn SetHandleInformation(handle: *mut c_void, mask: u32, flags: u32) -> i32;
    fn CancelSynchronousIo(thread: *mut c_void) -> i32;
}

fn pair() -> io::Result<(File, File)> {
    let mut read = std::ptr::null_mut();
    let mut write = std::ptr::null_mut();
    // Null security attributes make both handles non-inheritable.
    if unsafe { CreatePipe(&mut read, &mut write, std::ptr::null_mut(), PIPE_CAPACITY) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let read = unsafe { OwnedHandle::from_raw_handle(read) };
    let write = unsafe { OwnedHandle::from_raw_handle(write) };
    for handle in [&read, &write] {
        if unsafe { SetHandleInformation(handle.as_raw_handle(), 1, 0) } == 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok((File::from(read), File::from(write)))
}

/// Console-side ends must be dropped after CreatePseudoConsole succeeds.
pub(super) struct Pipes {
    console_input: Option<File>,
    console_output: Option<File>,
    input: Option<File>,
    output: Option<File>,
}
impl Pipes {
    pub(super) fn new() -> io::Result<Self> {
        let (console_input, input) = pair()?;
        let (output, console_output) = pair()?;
        Ok(Self { console_input: Some(console_input), console_output: Some(console_output), input: Some(input), output: Some(output) })
    }
    pub(super) fn console_ends(&self) -> Option<(BorrowedHandle<'_>, BorrowedHandle<'_>)> {
        use std::os::windows::io::AsHandle;
        Some((self.console_input.as_ref()?.as_handle(), self.console_output.as_ref()?.as_handle()))
    }
    pub(super) fn close_console_ends(&mut self) { self.console_input.take(); self.console_output.take(); }
    /// The returned input pipe is blocking: it must not be passed to a queue
    /// requiring nonblocking writes without a separately owned write worker.
    pub(super) fn take_input(&mut self) -> Option<File> { self.input.take() }
    pub(super) fn start_reader(&mut self) -> io::Result<Reader> {
        let mut file = self.output.take().ok_or_else(|| io::Error::other("output already claimed"))?;
        let stop = Arc::new(AtomicBool::new(false));
        let output = Arc::new(Mutex::new(Output::default()));
        let worker_stop = stop.clone();
        let worker_output = output.clone();
        let eof = Arc::new(AtomicBool::new(false));
        let worker_eof = eof.clone();
        let worker = thread::Builder::new().name("reviewed-conpty-reader".into()).spawn(move || {
            let mut buffer = [0u8; 8192];
            while !worker_stop.load(Ordering::Acquire) {
                match file.read(&mut buffer) {
                    Ok(0) => { worker_eof.store(true, Ordering::Release); break; },
                    Ok(n) => {
                        let Ok(mut out) = worker_output.lock() else { break; };
                        let keep = n.min(OUTPUT_LIMIT.saturating_sub(out.bytes.len()));
                        out.bytes.extend_from_slice(&buffer[..keep]);
                        out.truncated |= keep < n;
                    }
                    Err(e) if e.raw_os_error() == Some(109) => { worker_eof.store(true, Ordering::Release); break; }
                    Err(e) if e.kind() == io::ErrorKind::Interrupted && !worker_stop.load(Ordering::Acquire) => continue,
                    Err(_) => break,
                }
            }
        })?;
        Ok(Reader { stop, output, worker: Some(worker), joined: None, eof })
    }
}
#[derive(Default)]
struct Output { bytes: Vec<u8>, truncated: bool }
impl Drop for Output { fn drop(&mut self) { use zeroize::Zeroize; self.bytes.zeroize(); } }
pub(super) struct Reader { stop: Arc<AtomicBool>, output: Arc<Mutex<Output>>, worker: Option<JoinHandle<()>>, joined: Option<bool>, eof: Arc<AtomicBool> }
fn eof_unprovable(joined: Option<bool>, eof: bool) -> bool {
    joined.is_some_and(|ok| !ok || !eof)
}
impl Reader {
    pub(super) fn eof_unprovable(&self) -> bool {
        eof_unprovable(self.joined, self.eof.load(Ordering::Acquire))
    }
    pub(super) fn join_failed(&self) -> bool { self.joined == Some(false) }
    pub(super) fn snapshot(&self) -> Option<(Vec<u8>, bool)> {
        self.output.lock().ok().map(|out| (out.bytes.clone(), out.truncated))
    }
    /// Wait for EOF without cancelling and discarding bytes still in the pipe.
    pub(super) fn wait_eof(&mut self, timeout: Duration) -> bool {
        let Some(deadline) = Instant::now().checked_add(timeout) else { return false; };
        loop {
            let Some(worker) = self.worker.as_ref() else { return self.joined.unwrap_or(false) && self.eof.load(Ordering::Acquire); };
            if worker.is_finished() {
                let joined = self.worker.take().is_some_and(|handle| handle.join().is_ok());
                self.joined = Some(joined);
                return joined && self.eof.load(Ordering::Acquire);
            }
            if Instant::now() >= deadline { return false; }
            thread::sleep(Duration::from_millis(5).min(deadline.saturating_duration_since(Instant::now())));
        }
    }    /// Unknown retains the exact worker handle; call again to retry. Never
    /// interpret a cancellation request or timeout as a completed join.
    pub(super) fn stop(&mut self, timeout: Duration) -> bool {
        self.stop.store(true, Ordering::Release);
        let Some(deadline) = Instant::now().checked_add(timeout) else { return false; };
        loop {
            let Some(worker) = self.worker.as_ref() else { return self.joined.unwrap_or(false); };
            if worker.is_finished() {
                let joined = self.worker.take().is_some_and(|handle| handle.join().is_ok());
                self.joined = Some(joined);
                return joined;
            }
            unsafe { CancelSynchronousIo(worker.as_raw_handle()); }
            if Instant::now() >= deadline { return false; }
            thread::sleep(Duration::from_millis(5).min(deadline.saturating_duration_since(Instant::now())));
        }
    }
}
#[cfg(test)]
mod tests {
    #[test]
    fn joined_reader_without_eof_can_never_prove_drain() {
        assert!(!super::eof_unprovable(None, false));
        assert!(!super::eof_unprovable(Some(true), true));
        assert!(super::eof_unprovable(Some(true), false));
        assert!(super::eof_unprovable(Some(false), false));
        assert!(super::eof_unprovable(Some(false), true));
    }
}
// A caller must retain Reader and retry stop when it returns false. Dropping it
// without a confirmed join is not a cleanup receipt.