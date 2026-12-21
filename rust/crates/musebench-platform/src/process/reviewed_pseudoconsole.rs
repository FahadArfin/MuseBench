//! Reviewed Node pseudoconsole primitive. The caller owns the
//! pipes, process and Job and must drain output concurrently with teardown.
//! All methods that wait must run off the UI thread. A close timeout is not a
//! cleanup receipt and does not cancel the worker.
mod input;
pub(in crate::process) use input::ConsoleWriter;
mod pipes;
mod decoder;
mod attributes;
pub(in crate::process) use attributes::Attributes;
use std::{ffi::{c_char, c_void}, io::{self, Read}, os::windows::io::{AsRawHandle, BorrowedHandle}, sync::mpsc, thread, time::Duration};

#[repr(C)]
#[derive(Clone, Copy)]
struct Coord { x: i16, y: i16 }
#[derive(Clone, Copy)]
pub(super) struct Dimensions(Coord);
impl Dimensions {
    pub(super) fn new(columns: u16, rows: u16) -> Option<Self> {
        if !(1..=1000).contains(&columns) || !(1..=1000).contains(&rows) { return None; }
        Some(Self(Coord { x: columns as i16, y: rows as i16 }))
    }
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetModuleHandleW(name: *const u16) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const c_char) -> *mut c_void;
}
type Create = unsafe extern "system" fn(Coord, *mut c_void, *mut c_void, u32, *mut isize) -> i32;
type Resize = unsafe extern "system" fn(isize, Coord) -> i32;
type Close = unsafe extern "system" fn(isize);
struct Api { create: Create, resize: Resize, close: Close }
impl Api {
    fn resolve() -> io::Result<Self> {
        let name: Vec<u16> = "kernel32.dll\0".encode_utf16().collect();
        // kernel32 is already loaded for the process lifetime; never load a
        // search-path-dependent library and never release this borrowed module.
        let module = unsafe { GetModuleHandleW(name.as_ptr()) };
        if module.is_null() { return Err(io::Error::last_os_error()); }
        let create = unsafe { GetProcAddress(module, c"CreatePseudoConsole".as_ptr()) };
        let resize = unsafe { GetProcAddress(module, c"ResizePseudoConsole".as_ptr()) };
        let close = unsafe { GetProcAddress(module, c"ClosePseudoConsole".as_ptr()) };
        if create.is_null() || resize.is_null() || close.is_null() {
            return Err(io::Error::new(io::ErrorKind::Unsupported, "Windows pseudoconsole API unavailable"));
        }
        // SAFETY: names and signatures are the documented kernel32 exports;
        // the module remains loaded for the entire process lifetime.
        Ok(unsafe { Self { create: std::mem::transmute::<*mut c_void, Create>(create), resize: std::mem::transmute::<*mut c_void, Resize>(resize), close: std::mem::transmute::<*mut c_void, Close>(close) } })
    }
}
fn hr(value: i32) -> io::Result<()> {
    if value >= 0 { Ok(()) } else { Err(io::Error::other(format!("pseudoconsole HRESULT 0x{:08x}", value as u32))) }
}
// Submission never waits for a busy owner. A timed-out operation may still
// complete later; neither a timeout nor a disconnected channel proves cleanup.
const RESIZE_WAIT: Duration = Duration::from_secs(2);
enum Request { Resize(Dimensions, mpsc::Sender<i32>), Close(mpsc::Sender<()>) }

/// The worker uniquely owns HPCON. Borrow the raw attribute only while this
/// owner is alive; never CloseHandle it or race launch with shutdown.
pub(super) struct ReviewedPseudoConsole { handle: isize, requests: Option<mpsc::SyncSender<Request>> }
#[derive(Debug)]
enum CreateError {
    Failed(io::Error),
    Unconfirmed(thread::JoinHandle<()>),
    Panicked,
}
impl From<io::Error> for CreateError {
    fn from(error: io::Error) -> Self { Self::Failed(error) }
}
impl ReviewedPseudoConsole {
    /// Both borrowed synchronous pipe endpoints remain live until this call
    /// returns. Close the ConPTY-side copies after successful creation.
    fn create(size: Dimensions, input: BorrowedHandle<'_>, output: BorrowedHandle<'_>) -> Result<Self, CreateError> {
        let api = Api::resolve()?;
        let input = input.try_clone_to_owned()?;
        let output = output.try_clone_to_owned()?;
        let input_raw = input.as_raw_handle() as usize;
        let output_raw = output.as_raw_handle() as usize;
        if input_raw == 0 || input_raw == usize::MAX || output_raw == 0 || output_raw == usize::MAX {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "invalid pipe handle").into());
        }
        let (requests, receiver) = mpsc::sync_channel(1);
        let (ready, response) = mpsc::sync_channel(1);
        // Spawn before creation: no HPCON exists if thread creation fails.
        let worker = thread::Builder::new().name("reviewed-conpty-owner".into()).spawn(move || {
            let mut handle = 0isize;
            // The worker owns duplicated endpoints, including after a caller timeout.
            let result = unsafe { (api.create)(size.0, input.as_raw_handle(), output.as_raw_handle(), 0, &mut handle) };
            drop(input); drop(output);
            if result < 0 || handle == 0 {
                if handle != 0 { unsafe { (api.close)(handle) }; }
                let _ = ready.send(Err(result));
                return;
            }
            if ready.send(Ok(handle)).is_err() {
                unsafe { (api.close)(handle) };
                return;
            }
            while let Ok(request) = receiver.recv() {
                match request {
                    Request::Resize(size, reply) => { let result = unsafe { (api.resize)(handle, size.0) }; let _ = reply.send(result); }
                    Request::Close(reply) => { unsafe { (api.close)(handle) }; let _ = reply.send(()); return; }
                }
            }
            unsafe { (api.close)(handle) };
        })?;
        match response.recv_timeout(Duration::from_secs(3)) {
            Ok(Ok(handle)) => Ok(Self { handle, requests: Some(requests) }),
            Ok(Err(code)) if worker.is_finished() => {
                if worker.join().is_err() {
                    // A panic is not a cleanup receipt.
                    return Err(CreateError::Panicked);
                }
                Err(CreateError::Failed(io::Error::other(format!("CreatePseudoConsole failed: 0x{:08x}", code as u32))))
            }
            _ => {
                // If ready raced the timeout, disconnect both channels. The
                // worker closes a late HPCON before its successful join.
                drop(response);
                drop(requests);
                Err(CreateError::Unconfirmed(worker))
            }
        }
    }
    pub(super) fn resize(&mut self, size: Dimensions) -> io::Result<()> {
        let (tx, rx) = mpsc::channel();
        self.requests.as_ref().ok_or_else(|| io::Error::other("closed"))?.try_send(Request::Resize(size, tx))
            .map_err(|_| io::Error::other("pseudoconsole owner busy or stopped; resize not submitted"))?;
        hr(rx.recv_timeout(RESIZE_WAIT).map_err(|_| io::Error::new(io::ErrorKind::TimedOut,
            "resize outcome unknown; owner may still be processing"))?)
    }
    /// Continue draining output while waiting. If the request queue is busy,
    /// retain the sender so the caller can retry without losing the receipt.
    /// A timeout or channel failure remains cleanup unknown.
    pub(super) fn close(&mut self) -> io::Result<CloseReceipt> {
        let (tx, rx) = mpsc::channel();
        self.requests.as_ref().ok_or_else(|| io::Error::other("closed"))?.try_send(Request::Close(tx))
            .map_err(|error| match error {
                mpsc::TrySendError::Full(_) => io::Error::new(io::ErrorKind::WouldBlock, "console owner busy"),
                mpsc::TrySendError::Disconnected(_) => io::Error::new(io::ErrorKind::BrokenPipe, "console owner disconnected"),
            })?;
        self.requests.take();
        Ok(CloseReceipt(rx, std::cell::Cell::new(false)))
    }
}
pub(super) struct CloseReceipt(mpsc::Receiver<()>, std::cell::Cell<bool>);
impl CloseReceipt {
    pub(super) fn wait(&self, timeout: Duration) -> bool {
        match self.0.recv_timeout(timeout.min(Duration::from_secs(10))) {
            Ok(()) => true,
            Err(mpsc::RecvTimeoutError::Timeout) => false,
            Err(mpsc::RecvTimeoutError::Disconnected) => { self.1.set(true); false }
        }
    }
    fn unprovable(&self) -> bool { self.1.get() }
}
// Dropping the sender signals the pre-existing worker to close. Without an
// explicit receipt, callers cannot assert that teardown completed.

/// Drain concurrently with process execution and console closure. Retention is
/// bounded even when the child writes indefinitely; the caller owns the worker
/// and must arrange cancellation and join before claiming cleanup completed.
pub(super) fn drain_bounded(mut reader: impl Read, limit: usize) -> io::Result<(Vec<u8>, bool)> {
    const MAX_RETAINED: usize = 128 * 1024;
    let limit = limit.min(MAX_RETAINED);
    let mut retained = Vec::new();
    let mut truncated = false;
    let mut buffer = [0u8; 8192];
    loop {
        let count = match reader.read(&mut buffer) {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            other => other?,
        };
        if count == 0 { break; }
        let keep = count.min(limit.saturating_sub(retained.len()));
        retained.extend_from_slice(&buffer[..keep]);
        truncated |= keep != count;
    }
    Ok((retained, truncated))
}

/// Owns console creation, output draining and shutdown. The supervised
/// direct Node runner owns the process, its Job and the input writer.
pub(in crate::process) struct ConsoleHost {
    pipes: pipes::Pipes,
    reader: pipes::Reader,
    console: Option<ReviewedPseudoConsole>,
    close: Option<CloseReceipt>,
    close_confirmed: bool,
    close_failed: bool,
    finished: bool,
    decoder: decoder::Decoder,
    consumed: usize,
    text: Vec<u8>,
    invalid: bool,
    output_limit: bool,
}
pub(in crate::process) enum ConsoleOpenError {
    Failed(io::Error),
    Unconfirmed(SetupCleanup),
}

// Retain both exact workers until their normal completion is established.
pub(in crate::process) struct SetupCleanup {
    reader: pipes::Reader,
    creator: Option<thread::JoinHandle<()>>,
    creator_panicked: bool,
}
fn poll_creator(worker: &mut Option<thread::JoinHandle<()>>, panicked: &mut bool) -> Result<bool, ()> {
    if *panicked { return Err(()); }
    if worker.as_ref().is_some_and(|handle| handle.is_finished()) {
        if worker.take().is_some_and(|handle| handle.join().is_err()) {
            *panicked = true;
            return Err(());
        }
    }
    Ok(worker.is_none())
}
impl SetupCleanup {
    pub(in crate::process) fn retry(&mut self, timeout: Duration) -> Result<bool, ()> {
        let joined = self.reader.stop(timeout);
        let reader_failed = self.reader.join_failed();
        let creator = poll_creator(&mut self.creator, &mut self.creator_panicked);
        let creator_settled = !matches!(creator, Ok(false));
        // A failed reader must not stop attempts to join a live creator, and
        // a creator panic must not abandon a still-cancellable reader.
        if (joined || reader_failed) && creator_settled
            && (reader_failed || creator.is_err()) { return Err(()); }
        Ok(joined && matches!(creator, Ok(true)))
    }
}

impl ConsoleHost {
    pub(in crate::process) fn open() -> Result<Self, ConsoleOpenError> {
        let mut pipes = pipes::Pipes::new().map_err(ConsoleOpenError::Failed)?;
        let mut reader = pipes.start_reader().map_err(ConsoleOpenError::Failed)?;
        let created = match pipes.console_ends() {
            Some((input, output)) => ReviewedPseudoConsole::create(Dimensions::new(80, 24).unwrap(), input, output),
            None => Err(CreateError::Failed(io::Error::other("missing console pipes"))),
        };
        let console = match created {
            Ok(console) => console,
            Err(error) => {
                pipes.close_console_ends();
                let (failure, creator, creator_panicked) = match error {
                    CreateError::Failed(error) => (Some(error), None, false),
                    CreateError::Unconfirmed(worker) => (None, Some(worker), false),
                    CreateError::Panicked => (None, None, true),
                };
                if !reader.stop(Duration::from_secs(1)) || creator.is_some() || creator_panicked {
                    return Err(ConsoleOpenError::Unconfirmed(SetupCleanup { reader, creator, creator_panicked }));
                }
                return Err(ConsoleOpenError::Failed(failure.expect("proved creation failure")));
            }
        };
        pipes.close_console_ends();
        Ok(Self { pipes, reader, console: Some(console), close: None, close_confirmed: false, close_failed: false,
            finished: false, decoder: decoder::Decoder::new(), consumed: 0, text: Vec::new(), invalid: false, output_limit: false })
    }
    pub(in crate::process) fn take_input(&mut self) -> Option<std::fs::File> { self.pipes.take_input() }
    pub(in crate::process) fn attributes<'a>(&'a self, job: BorrowedHandle<'a>) -> io::Result<Attributes<'a>> {
        Attributes::new(job, self.console.as_ref().ok_or_else(|| io::Error::other("console closing"))?)
    }
    /// Cumulative complete lines only. Truncation or decoding errors invalidate
    /// the snapshot instead of presenting a partial transcript as complete.
    pub(in crate::process) fn snapshot(&mut self) -> io::Result<Vec<u8>> {
        if self.invalid { return Err(io::Error::other("terminal output unavailable")); }
        let (bytes, truncated) = self.reader.snapshot().ok_or_else(|| io::Error::other("output unavailable"))?;
        let bytes = zeroize::Zeroizing::new(bytes);
        if truncated { self.output_limit = true; self.invalid = true; return Err(io::Error::other("terminal output truncated")); }
        if bytes.len() < self.consumed { self.invalid = true; return Err(io::Error::other("terminal output unavailable")); }
        // ConPTY emits this exact initial reset once. Do not generalize to
        // cursor movements or screen clearing in later program output.
        const RESET: &[u8] = b"\x1b[?9001h\x1b[?1004h\x1b[?25l\x1b[2J\x1b[m\x1b[H";
        if self.consumed == 0 {
            if bytes.starts_with(RESET) { self.consumed = RESET.len(); }
            else if RESET.starts_with(&bytes) && !self.close_confirmed { return Ok(Vec::new()); }
        }
        for chunk in bytes[self.consumed..].chunks(256) {
            let lines = self.decoder.push(chunk).map_err(|_| { self.invalid = true; io::Error::other("terminal decode failed") })?;
            for line in lines {
                if self.text.len().saturating_add(line.len() + 1) > 128 * 1024 { self.output_limit = true; self.invalid = true; return Err(io::Error::other("decoded output limit")); }
                self.text.extend_from_slice(line.as_bytes()); self.text.push(b'\n');
            }
        }
        self.consumed = bytes.len();
        Ok(self.text.clone())
    }
    /// Includes an uncommitted partial line. It can change or disappear; the
    /// consumer must apply credential and prompt disclosure policy before display.
    pub(in crate::process) fn preview(&mut self) -> io::Result<Vec<u8>> {
        let mut text = self.snapshot()?;
        if let Some(partial) = self.decoder.preview() {
            if text.len().saturating_add(partial.len()) > 128 * 1024 {
                self.output_limit = true; self.invalid = true; return Err(io::Error::other("decoded output limit"));
            }
            text.extend_from_slice(partial.as_bytes());
        }
        Ok(text)
    }

    pub(in crate::process) fn output_limit_hit(&self) -> bool { self.output_limit }
    pub(in crate::process) fn cleanup_unprovable(&self) -> bool {
        self.close_failed || self.close.as_ref().is_some_and(CloseReceipt::unprovable)
            || self.reader.eof_unprovable()
    }
    /// Once full proof is impossible, still cancel and join the reader before
    /// parking the owner. This is not a successful EOF or close receipt.
    pub(in crate::process) fn retire_unprovable_reader(&mut self, timeout: Duration) -> bool {
        self.cleanup_unprovable() && (self.reader.stop(timeout) || self.reader.join_failed())
    }

    /// A false result means cleanup remains unknown; retain this owner and retry.
    pub(in crate::process) fn finish(&mut self, timeout: Duration) -> bool {
        if self.finished { return true; }
        let Some(deadline) = std::time::Instant::now().checked_add(timeout) else { return false; };
        if !self.close_confirmed {
            if self.close.is_none() {
                let Some(console) = self.console.as_mut() else { return false; };
                let receipt = match console.close() {
                    Ok(receipt) => receipt,
                    Err(error) => {
                        if error.kind() == io::ErrorKind::BrokenPipe { self.close_failed = true; }
                        return false;
                    }
                };
                self.console.take();
                self.close = Some(receipt);
            }
            if !self.close.as_ref().is_some_and(|r| r.wait(deadline.saturating_duration_since(std::time::Instant::now()))) { return false; }
            self.close_confirmed = true;
        }
        if !self.reader.wait_eof(deadline.saturating_duration_since(std::time::Instant::now())) { return false; }
        // Output decoding cannot change the already established cleanup proof.
        if self.snapshot().is_ok() {
            match self.decoder.finish() {
                Ok(Some(line)) if self.text.len().saturating_add(line.len() + 1) <= 128 * 1024 => {
                    self.text.extend_from_slice(line.as_bytes()); self.text.push(b'\n');
                }
                Ok(None) => {}
                Ok(Some(_)) => { self.output_limit = true; self.invalid = true; }
                Err(()) => self.invalid = true,
            }
        }
        self.finished = true;
        true
    }
}
impl Drop for ConsoleHost {
    fn drop(&mut self) { use zeroize::Zeroize; self.text.zeroize(); }
}
#[cfg(test)]
mod tests {
    use super::{drain_bounded, Dimensions};
    #[test]
    fn drain_caps_retention_and_reports_truncation() {
        assert_eq!(drain_bounded(&b"abcdef"[..], 3).unwrap(), (b"abc".to_vec(), true));
        assert_eq!(drain_bounded(&b"abc"[..], 3).unwrap(), (b"abc".to_vec(), false));
    }
    // Windows-only smoke fixture: no child process or application profile.
    // Run centrally on a disposable test host; close remains unknown on timeout.
    #[test]
    fn smoke_empty_pseudoconsole_lifecycle() {
        use super::{pipes::Pipes, ReviewedPseudoConsole};
        use std::time::Duration;
        let (done, result) = std::sync::mpsc::sync_channel(1);
        std::thread::spawn(move || {
        let mut pipes = Pipes::new().expect("create non-inheritable pipes");
        let mut reader = pipes.start_reader().expect("start output drain");
        let (input, output) = pipes.console_ends().expect("console endpoints");
        let mut console = ReviewedPseudoConsole::create(Dimensions::new(80, 24).unwrap(), input, output)
            .expect("create pseudoconsole");
        pipes.close_console_ends();
        console.resize(Dimensions::new(100, 30).unwrap()).expect("resize pseudoconsole");
        let receipt = console.close().expect("request pseudoconsole close");
        let closed = receipt.wait(Duration::from_secs(5));
        let joined = reader.stop(Duration::from_secs(5));
        assert!(closed, "pseudoconsole close unconfirmed");
        assert!(joined, "output reader shutdown unconfirmed");
        let _ = done.send(());
        });
        result.recv_timeout(Duration::from_secs(15)).expect("smoke worker failed or timed out; cleanup unknown");
    }
    #[test]
    fn busy_close_preserves_owner_for_retry_and_receipt() {
        use super::{Request, ReviewedPseudoConsole};
        let (sender, receiver) = std::sync::mpsc::sync_channel(1);
        let (resize_reply, _) = std::sync::mpsc::channel();
        assert!(sender.try_send(Request::Resize(Dimensions::new(80, 24).unwrap(), resize_reply)).is_ok());
        let mut console = ReviewedPseudoConsole { handle: 1, requests: Some(sender) };
        assert!(console.close().is_err());
        assert!(console.requests.is_some());
        assert!(matches!(receiver.try_recv(), Ok(Request::Resize(_, _))));
        let receipt = console.close().unwrap();
        assert!(console.requests.is_none());
        let Ok(Request::Close(reply)) = receiver.try_recv() else { panic!("missing close request"); };
        assert!(!receipt.wait(std::time::Duration::ZERO));
        reply.send(()).unwrap();
        assert!(receipt.wait(std::time::Duration::from_millis(10)));
    }
    #[test]
    fn timed_out_creator_requires_normal_worker_join() {
        let (release, wait) = std::sync::mpsc::channel();
        let mut creator = Some(std::thread::spawn(move || { let _ = wait.recv(); }));
        let mut panicked = false;
        assert_eq!(super::poll_creator(&mut creator, &mut panicked), Ok(false));
        release.send(()).unwrap();
        let until = std::time::Instant::now() + std::time::Duration::from_secs(1);
        while creator.as_ref().is_some_and(|worker| !worker.is_finished()) && std::time::Instant::now() < until {
            std::thread::yield_now();
        }
        assert_eq!(super::poll_creator(&mut creator, &mut panicked), Ok(true));
        assert!(creator.is_none());

        let mut failed = Some(std::thread::spawn(|| panic!("synthetic creator panic")));
        let until = std::time::Instant::now() + std::time::Duration::from_secs(1);
        while failed.as_ref().is_some_and(|worker| !worker.is_finished()) && std::time::Instant::now() < until {
            std::thread::yield_now();
        }
        assert_eq!(super::poll_creator(&mut failed, &mut panicked), Err(()));
        assert_eq!(super::poll_creator(&mut failed, &mut panicked), Err(()));
    }
    #[test]
    fn disconnected_close_receipt_is_unprovable_not_a_timeout() {
        let (sender, receiver) = std::sync::mpsc::channel();
        let receipt = super::CloseReceipt(receiver, std::cell::Cell::new(false));
        assert!(!receipt.wait(std::time::Duration::ZERO));
        assert!(!receipt.unprovable());
        drop(sender);
        assert!(!receipt.wait(std::time::Duration::ZERO));
        assert!(receipt.unprovable());
    }
    #[test]
    fn dimension_bounds() {
        assert!(Dimensions::new(1, 1).is_some());
        assert!(Dimensions::new(1000, 1000).is_some());
        for (x, y) in [(0, 1), (1, 0), (1001, 1), (1, 1001), (u16::MAX, 1)] {
            assert!(Dimensions::new(x, y).is_none());
        }
    }
}