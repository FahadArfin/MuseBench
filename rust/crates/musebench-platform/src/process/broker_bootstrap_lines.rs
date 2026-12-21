//! Private sole-reader bootstrap decoder; ownership stays with PendingBroker.
use super::{broker_pipe::{BrokerPipe, Received}, ProcessError};
use base64::{engine::general_purpose::STANDARD, Engine};
use std::time::Instant;
use zeroize::{Zeroize, Zeroizing};

// This decoder owns the exact framed parser while the pending bundle owns the
// underlying handle. No asynchronous operation survives any method call.
pub(super) struct BootstrapLines {
    pipe: BrokerPipe,
    buffered: Zeroizing<Vec<u8>>,
    failed: bool,
}
impl BootstrapLines {
    pub(super) fn new(pipe: BrokerPipe) -> Self {
        Self { pipe, buffered: Zeroizing::new(Vec::with_capacity(16385)), failed: false }
    }
    fn fail<T>(&mut self) -> Result<T, ProcessError> {
        self.failed = true;
        Err(ProcessError::Disconnected)
    }
    pub(super) fn send_outer(&mut self, frame: &[u8], deadline: Instant) -> Result<(), ProcessError> {
        if self.failed || Instant::now() >= deadline { return self.fail(); }
        if self.pipe.send(frame, deadline).is_err() || Instant::now() >= deadline { return self.fail(); }
        Ok(())
    }
    pub(super) fn send_control(&mut self, line: &[u8], deadline: Instant) -> Result<(), ProcessError> {
        if self.failed || line.is_empty() || line.len() > 2048 || Instant::now() >= deadline { return self.fail(); }
        let encoded = Zeroizing::new(STANDARD.encode(line));
        let body = Zeroizing::new(format!("{{\"kind\":\"helperInput\",\"data\":\"{}\"}}", &*encoded));
        if self.pipe.send(body.as_bytes(), deadline).is_err() || Instant::now() >= deadline { return self.fail(); }
        Ok(())
    }
    pub(super) fn read_line(&mut self, deadline: Instant) -> Result<Zeroizing<Vec<u8>>, ProcessError> {
        loop {
            if self.failed || Instant::now() >= deadline { return self.fail(); }
            if let Some(index) = self.buffered.iter().position(|b| *b == b'\n') {
                let line = Zeroizing::new(self.buffered[..=index].to_vec());
                let mut rest = Zeroizing::new(Vec::with_capacity(16385));
                rest.extend_from_slice(&self.buffered[index + 1..]);
                self.buffered.zeroize(); self.buffered = rest;
                if Instant::now() >= deadline { return self.fail(); }
                return Ok(line);
            }
            match self.pipe.receive(deadline) {
                Ok(Received::Idle) if Instant::now() < deadline => continue,
                Ok(Received::Frame(frame)) => {
                    let Ok(text) = std::str::from_utf8(&frame) else { return self.fail(); };
                    let Some(encoded) = text.strip_prefix("{\"kind\":\"helperOutput\",\"data\":\"").and_then(|s| s.strip_suffix("\"}")) else { return self.fail(); };
                    let Ok(bytes) = STANDARD.decode(encoded) else { return self.fail(); };
                    let bytes = Zeroizing::new(bytes);
                    let canonical = Zeroizing::new(STANDARD.encode(&*bytes));
                    if bytes.is_empty() || bytes.len() > 2048 || &*canonical != encoded || self.buffered.len().saturating_add(bytes.len()) > 16385 { return self.fail(); }
                    self.buffered.extend_from_slice(&bytes);
                    if Instant::now() >= deadline { return self.fail(); }
                }
                _ => return self.fail(),
            }
        }
    }
    // Caller must retain the returned pipe and buffered bytes together with the
    // same PendingBroker; an error must not create a new raw-handle reader.
    pub(super) fn into_parts(self) -> Result<(BrokerPipe, Zeroizing<Vec<u8>>), Self> {
        if self.failed { return Err(self); }
        Ok((self.pipe, self.buffered))
    }
}
#[cfg(test)]
mod real_pipe_tests {
    use super::*;
    use std::{ffi::c_void, fs::File, io::Write, os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle}, ptr, time::Duration};

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateNamedPipeW(name: *const u16, open: u32, mode: u32, instances: u32, output: u32, input: u32, timeout: u32, security: *mut c_void) -> *mut c_void;
        fn CreateFileW(name: *const u16, access: u32, share: u32, security: *mut c_void, creation: u32, flags: u32, template: *mut c_void) -> *mut c_void;
        fn ConnectNamedPipe(pipe: *mut c_void, overlapped: *mut c_void) -> i32;
    }
    // Disposable local test pipe. This does not test production ACLs or peer identity.
    fn pair() -> (OwnedHandle, File) {
        let mut random = [0u8; 16];
        getrandom::fill(&mut random).expect("fixture randomness");
        let suffix: String = random.iter().map(|b| format!("{b:02x}")).collect();
        let name: Vec<u16> = format!(r"\\.\pipe\musebench-decoder-test-{suffix}").encode_utf16().chain(Some(0)).collect();
        let server = unsafe { CreateNamedPipeW(name.as_ptr(), 3 | 0x0008_0000, 1, 1, 4096, 4096, 0, ptr::null_mut()) };
        assert_ne!(server as isize, -1, "server: {}", std::io::Error::last_os_error());
        let server = unsafe { OwnedHandle::from_raw_handle(server) };
        let client = unsafe { CreateFileW(name.as_ptr(), 0xC000_0000, 0, ptr::null_mut(), 3, 0, ptr::null_mut()) };
        assert_ne!(client as isize, -1, "client: {}", std::io::Error::last_os_error());
        let client = unsafe { File::from_raw_handle(client) };
        let connected = unsafe { ConnectNamedPipe(server.as_raw_handle(), ptr::null_mut()) };
        if connected == 0 { assert_eq!(std::io::Error::last_os_error().raw_os_error(), Some(535)); }
        (server, client)
    }
    fn frame(client: &mut File, body: &[u8]) {
        client.write_all(&(body.len() as u32).to_le_bytes()).unwrap();
        client.write_all(body).unwrap();
    }
    fn decoder(server: &OwnedHandle) -> BootstrapLines {
        BootstrapLines::new(unsafe { BrokerPipe::new(server.as_raw_handle()) })
    }
    fn deadline() -> Instant { Instant::now() + Duration::from_secs(2) }
    fn rejected(lines: BootstrapLines) -> BootstrapLines {
        match lines.into_parts() { Err(lines) => lines, Ok(_) => panic!("failed decoder was extractable") }
    }

    #[test]
    fn actual_pipe_retains_second_line_and_original_channel() {
        let (server, mut client) = pair();
        let data = STANDARD.encode(b"first\nsecond\n");
        frame(&mut client, format!("{{\"kind\":\"helperOutput\",\"data\":\"{data}\"}}").as_bytes());
        let mut lines = decoder(&server);
        assert_eq!(&*lines.read_line(deadline()).unwrap(), b"first\n");
        let (pipe, rest) = match lines.into_parts() { Ok(parts) => parts, Err(_) => panic!("healthy decoder refused") };
        assert_eq!(&*rest, b"second\n");
        assert!(pipe.belongs_to(server.as_raw_handle() as usize));
    }
    #[test]
    fn actual_pipe_malformed_frame_is_sticky() {
        let (server, mut client) = pair();
        frame(&mut client, br#"{"kind":"bad"}"#);
        let mut lines = decoder(&server);
        assert!(lines.read_line(deadline()).is_err());
        let mut lines = rejected(lines);
        assert!(lines.read_line(deadline()).is_err());
    }
    #[test]
    fn actual_pipe_peer_closure_is_observed_and_sticky() {
        let (server, client) = pair();
        let mut lines = decoder(&server);
        drop(client);
        assert!(lines.read_line(deadline()).is_err());
        let lines = rejected(lines);
        assert_eq!(lines.pipe.test_eof_and_partial(), (true, 0), "peer closure was not observed as pipe EOF");
    }
    #[test]
    fn actual_pipe_partial_header_at_caller_deadline_is_sticky() {
        let (server, mut client) = pair();
        client.write_all(&[12, 0]).unwrap();
        let mut lines = decoder(&server);
        assert!(lines.read_line(Instant::now() + Duration::from_millis(250)).is_err());
        let lines = rejected(lines);
        assert_eq!(lines.pipe.test_eof_and_partial(), (false, 2), "partial header not observed before deadline");
    }
}
