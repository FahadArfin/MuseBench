//! Draft single-owner, nonblocking framed pipe; integration is incomplete.
use super::ProcessError;
use std::{collections::VecDeque, ffi::c_void, thread, time::{Duration, Instant}};
use zeroize::{Zeroize, Zeroizing};

#[link(name = "kernel32")]
unsafe extern "system" {
    fn ReadFile(handle: *mut c_void, buffer: *mut c_void, count: u32, done: *mut u32, overlapped: *mut c_void) -> i32;
    fn WriteFile(handle: *mut c_void, buffer: *const c_void, count: u32, done: *mut u32, overlapped: *mut c_void) -> i32;
}

pub(super) enum Received { Frame(Zeroizing<Vec<u8>>), Idle, Eof }
pub(super) struct BrokerPipe {
    // Access only while PendingBroker owns this exact synchronous PIPE_NOWAIT handle.
    raw: usize,
    partial: Zeroizing<[u8; 4100]>,
    used: usize,
    frame_deadline: Option<Instant>,
    frames: VecDeque<Zeroizing<Vec<u8>>>,
    eof: bool,
    failed: bool,
    #[cfg(test)] test_written: usize,
}
impl BrokerPipe {
    #[cfg(test)]
    pub(super) fn test_written_bytes(&self) -> usize { self.test_written }
    // Caller preserves exclusive read/write ownership and original handle lifetime.
    pub(super) unsafe fn new(raw: *mut c_void) -> Self {
        Self { raw: raw as usize, partial: Zeroizing::new([0; 4100]), used: 0, frame_deadline: None, frames: VecDeque::new(), eof: false, failed: false, #[cfg(test)] test_written: 0 }
    }
    #[cfg(test)]
    pub(super) fn test_poll_queued(&mut self) -> Result<usize, ProcessError> {
        self.poll()?;
        Ok(self.frames.len())
    }
    #[cfg(test)]
    pub(super) fn test_queued(&self) -> usize { self.frames.len() }
    #[cfg(test)]
    pub(super) fn test_queued_digest(&self) -> [u8; 32] {
        use sha2::{Digest, Sha256};
        let mut digest = Sha256::new();
        for frame in &self.frames { digest.update((frame.len() as u32).to_le_bytes()); digest.update(&frame[..]); }
        digest.finalize().into()
    }
    #[cfg(test)]
    pub(super) fn test_eof_and_partial(&self) -> (bool, usize) { (self.eof, self.used) }
    // Private consistency check; the PendingBroker still owns the actual handle.
    pub(super) fn belongs_to(&self, raw: usize) -> bool { self.raw == raw }
    // Only helper output is permitted at this post-acceptance boundary. A partial
    // frame must complete in the retained pipe before this boundary can succeed.
    pub(super) fn valid_promotion_input(&self) -> bool {
        use base64::{engine::general_purpose::STANDARD, Engine};
        if self.failed || self.eof || self.used != 0 || self.frame_deadline.is_some_and(|at| Instant::now() >= at) { return false; }
        let valid = self.frames.iter().all(|frame| {
            let Ok(text) = std::str::from_utf8(frame) else { return false; };
            let Some(encoded) = text.strip_prefix("{\"kind\":\"helperOutput\",\"data\":\"").and_then(|s| s.strip_suffix("\"}")) else { return false; };
            let Ok(bytes) = STANDARD.decode(encoded) else { return false; };
            let bytes = Zeroizing::new(bytes);
            let canonical = Zeroizing::new(STANDARD.encode(&*bytes));
            !bytes.is_empty() && bytes.len() <= 2048 && &*canonical == encoded
        });
        valid && self.frame_deadline.is_none_or(|at| Instant::now() < at)
    }
    fn fail<T>(&mut self) -> Result<T, ProcessError> { self.failed = true; Err(ProcessError::Disconnected) }
    fn poll(&mut self) -> Result<(), ProcessError> {
        if self.failed { return self.fail(); }
        if self.eof { return Ok(()); }
        if self.frame_deadline.is_some_and(|at| Instant::now() >= at) { return self.fail(); }
        let limit = if self.used < 4 { 4 } else {
            let size = u32::from_le_bytes(self.partial[..4].try_into().unwrap()) as usize;
            if size == 0 || size > 4096 { return self.fail(); }
            size + 4
        };
        let mut n = 0u32;
        // SAFETY: owner retains the exact synchronous pipe, and the fixed buffer
        // is valid throughout the call; no operation outlives this stack frame.
        let ok = unsafe { ReadFile(self.raw as *mut c_void, self.partial[self.used..limit].as_mut_ptr().cast(), (limit-self.used) as u32, &mut n, std::ptr::null_mut()) };
        if ok == 0 {
            return match std::io::Error::last_os_error().raw_os_error() {
                Some(232) => Ok(()), // PIPE_NOWAIT ERROR_NO_DATA is idle.
                Some(109) if self.used == 0 => { self.eof = true; Ok(()) },
                _ => self.fail(),
            };
        }
        if n as usize > limit - self.used { return self.fail(); }
        if n == 0 { return Ok(()); }
        if self.used == 0 { self.frame_deadline = Some(Instant::now() + Duration::from_secs(8)); }
        self.used += n as usize;
        if self.frame_deadline.is_some_and(|at| Instant::now() >= at) { return self.fail(); }
        if self.used >= 4 {
            let size = u32::from_le_bytes(self.partial[..4].try_into().unwrap()) as usize;
            if size == 0 || size > 4096 { return self.fail(); }
            if self.used == size + 4 {
                if self.frames.len() == 8 { return self.fail(); }
                let frame = Zeroizing::new(self.partial[4..self.used].to_vec());
                self.partial.zeroize(); self.used = 0; self.frame_deadline = None;
                self.frames.push_back(frame);
            }
        }
        Ok(())
    }
    // Complete only an already-started outer frame before promotion. Existing
    // queued frames and their order stay in this same parser allocation.
    pub(super) fn settle_partial(&mut self, deadline: Instant) -> Result<(), ProcessError> {
        while self.used != 0 {
            if self.failed || self.eof || Instant::now() >= deadline { return self.fail(); }
            self.poll()?;
            if Instant::now() >= deadline { return self.fail(); }
            if self.used != 0 { thread::sleep(Duration::from_millis(2)); }
        }
        if self.failed || self.eof || Instant::now() >= deadline { return self.fail(); }
        Ok(())
    }
    pub(super) fn receive(&mut self, deadline: Instant) -> Result<Received, ProcessError> {
        loop {
            if self.failed { return self.fail(); }
            if self.frame_deadline.is_some_and(|at| Instant::now() >= at) { return self.fail(); }
            if Instant::now() >= deadline {
                return Ok(Received::Idle);
            }
            if let Some(frame) = self.frames.pop_front() { return Ok(Received::Frame(frame)); }
            if self.eof { return Ok(Received::Eof); }
            self.poll()?;
            if Instant::now() >= deadline { return Ok(Received::Idle); }
            thread::sleep(Duration::from_millis(2));
        }
    }
    // This check and the subsequent write run on the same exclusive owner.
    // Bytes arriving after the poll are dispatched by the active-state parser.
    pub(super) fn commit_if_idle(&mut self, body: &[u8], deadline: Instant) -> Result<(), ProcessError> {
        if self.failed || self.eof || !self.frames.is_empty() || self.used != 0 || Instant::now() >= deadline { return self.fail(); }
        self.poll()?;
        if self.eof || !self.frames.is_empty() || self.used != 0 || Instant::now() >= deadline { return self.fail(); }
        self.send(body, deadline)
    }
    pub(super) fn send(&mut self, body: &[u8], deadline: Instant) -> Result<(), ProcessError> {
        if body.is_empty() || body.len() > 4096 || self.failed || self.eof { return self.fail(); }
        let mut frame = Zeroizing::new((body.len() as u32).to_le_bytes().to_vec());
        frame.extend_from_slice(body);
        let mut offset = 0;
        while offset < frame.len() {
            if Instant::now() >= deadline { return self.fail(); }
            let mut n = 0u32;
            // SAFETY: the original retained pipe and source allocation live
            // through the complete synchronous call.
            let ok = unsafe { WriteFile(self.raw as *mut c_void, frame[offset..].as_ptr().cast(), (frame.len() - offset) as u32, &mut n, std::ptr::null_mut()) };
            if ok == 0 { if std::io::Error::last_os_error().raw_os_error() != Some(232) { return self.fail(); } n = 0; }
            if n as usize > frame.len() - offset { return self.fail(); }
            #[cfg(test)] { self.test_written = self.test_written.saturating_add(n as usize); }
            offset += n as usize;
            if Instant::now() >= deadline { return self.fail(); }
            if offset < frame.len() {
                self.poll()?;
                if self.eof { return self.fail(); }
                thread::sleep(Duration::from_millis(2));
            }
        }
        Ok(())
    }
}