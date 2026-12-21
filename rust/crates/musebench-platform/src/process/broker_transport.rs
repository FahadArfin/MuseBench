//! Draft broker transport. Not integrated or ready for execution.
use super::{owned_job::{decode_output, EventState, SensitiveBytes, Wire}, pending_broker::PendingBroker, broker_pipe::{BrokerPipe, Received}, ProcessError};
use base64::{engine::general_purpose::STANDARD, Engine};
use std::{mem::ManuallyDrop, os::windows::io::OwnedHandle, time::{Duration, Instant}};
use zeroize::{Zeroize, Zeroizing};

pub(super) struct BrokerBundle {
    // All channel and parser state remains in the same retained allocation.
    pub(super) pending: ManuallyDrop<PendingBroker>,
    pub(super) root: ManuallyDrop<OwnedHandle>,
    pub(super) capability: ManuallyDrop<Zeroizing<String>>,
    pub(super) pipe: BrokerPipe,
    pub(super) state: EventState,
    pub(super) root_created: u64,
    pub(super) started: Instant,
    chunk: Zeroizing<Vec<u8>>,
    chunk_offset: usize,
    line: Zeroizing<[u8; 16385]>,
    line_len: usize,
    helper_eof: [bool; 2],
    verified: bool,
}
pub(super) struct BrokerTransport { bundle: ManuallyDrop<BrokerBundle> }
// A polling budget limits waiting, not delivery of an already consumed event.
// Startup exchange uses the strict original absolute deadline instead.
fn completed_stdout(state: &mut EventState, bytes: SensitiveBytes, finished: Instant, deadline: Instant, strict: bool) -> Result<Option<Vec<u8>>, ProcessError> {
    if strict && finished >= deadline {
        state.failed = true;
        return Err(ProcessError::Disconnected);
    }
    Ok(Some(bytes.into_inner()))
}
impl std::ops::Deref for BrokerTransport {
    type Target = BrokerBundle;
    fn deref(&self) -> &Self::Target { &self.bundle }
}
impl std::ops::DerefMut for BrokerTransport {
    fn deref_mut(&mut self) -> &mut Self::Target { &mut self.bundle }
}
impl Drop for BrokerTransport {
    fn drop(&mut self) { /* Unknown: retain the entire original bundle. */ }
}
impl BrokerTransport {
    #[cfg(test)]
    pub(super) fn test_has_queued_helper_bytes(&self) -> bool { self.chunk_offset < self.chunk.len() || self.line_len != 0 }
    // Caller already validated the actual Accepted, original process/Job and
    // profile and transfers all read-ahead plus the one original pipe.
    pub(super) fn from_parts(pending: PendingBroker, root: ManuallyDrop<OwnedHandle>, capability: ManuallyDrop<Zeroizing<String>>, chunk: ManuallyDrop<Zeroizing<Vec<u8>>>, helper_eof: [bool; 2], pid: u32, root_created: u64, started: Instant, pipe: BrokerPipe) -> Self {
        let mut state = EventState::new(); state.root_pid = Some(pid); state.failed = false;
        Self { bundle: ManuallyDrop::new(BrokerBundle { pending: ManuallyDrop::new(pending), root, capability, pipe, state, root_created, started, chunk: ManuallyDrop::into_inner(chunk), chunk_offset: 0, line: Zeroizing::new([0; 16385]), line_len: 0, helper_eof, verified: false }) }
    }
    fn fail<T>(&mut self) -> Result<T, ProcessError> { self.state.failed = true; Err(ProcessError::Disconnected) }
    fn read_failure<T>(&mut self, stage: &'static str) -> Result<T, ProcessError> {
        eprintln!("measurement-broker: read-boundary={stage}");
        self.fail()
    }
    pub(super) fn control(&mut self, value: &impl serde::Serialize, deadline: Instant) -> Result<(), ProcessError> {
        if self.state.failed { return self.fail(); }
        let mut line = Zeroizing::new(Vec::new());
        if serde_json::to_writer(&mut *line, value).is_err() { return self.fail(); }
        line.push(b'\n');
        if line.len() > 2048 { return self.fail(); }
        let data = Zeroizing::new(STANDARD.encode(&*line));
        let envelope = Zeroizing::new(format!("{{\"kind\":\"helperInput\",\"data\":\"{}\"}}", &*data));
        if self.pipe.send(envelope.as_bytes(), deadline).is_err() { return self.fail(); }
        Ok(())
    }
    pub(super) fn write(&mut self, bytes: &[u8], deadline: Instant) -> Result<(), ProcessError> {
        if self.state.failed || self.state.terminal.is_some() || bytes.len() > 1024*1024+4 { return self.fail(); }
        for part in bytes.chunks(1024) {
            let encoded = Zeroizing::new(STANDARD.encode(part));
            let line = Zeroizing::new(format!("{{\"action\":\"stdin\",\"data\":\"{}\"}}\n", &*encoded));
            let envelope_data = Zeroizing::new(STANDARD.encode(line.as_bytes()));
            let envelope = Zeroizing::new(format!("{{\"kind\":\"helperInput\",\"data\":\"{}\"}}", &*envelope_data));
            if self.pipe.send(envelope.as_bytes(), deadline).is_err() {
                eprintln!("measurement-broker: write-failed");
                return self.fail();
            }
        }
        Ok(())
    }
    pub(super) fn read(&mut self, timeout: Duration) -> Result<Option<Vec<u8>>, ProcessError> {
        let result = self.read_inner(Instant::now() + timeout, false);
        if result.is_err() { eprintln!("measurement-broker: post-start-read-failed"); }
        result
    }
    pub(super) fn read_until(&mut self, deadline: Instant) -> Result<Option<Vec<u8>>, ProcessError> {
        self.read_inner(deadline, true)
    }
    fn read_inner(&mut self, deadline: Instant, strict: bool) -> Result<Option<Vec<u8>>, ProcessError> {
        loop {
            if self.state.failed { return self.read_failure("previous-failure"); }
            if Instant::now() >= deadline { return Ok(None); }
            while self.chunk_offset < self.chunk.len() {
                if Instant::now() >= deadline { return Ok(None); }
                let byte = self.chunk[self.chunk_offset]; self.chunk_offset += 1;
                if self.line_len == self.line.len() { return self.read_failure("helper-line-limit"); }
                let index = self.line_len; self.line[index] = byte; self.line_len = index + 1;
                if byte == b'\n' {
                    let value = serde_json::from_slice(&self.line[..self.line_len]);
                    let line_len = self.line_len; self.line[..line_len].zeroize(); self.line_len = 0;
                    let event = match value { Ok(v) => Wire::Event(v), Err(_) => Wire::Bad };
                    let output = match self.state.consume_wire(event) {
                        Ok(output) => output,
                        Err(_) => return self.read_failure("helper-event"),
                    };
                    if let Some(bytes) = output {
                        return completed_stdout(&mut self.state, bytes, Instant::now(), deadline, strict);
                    }
                }
            }
            self.chunk.zeroize(); self.chunk.clear(); self.chunk_offset = 0;
            if self.helper_eof == [true, true] {
                if self.line_len != 0 { return self.read_failure("truncated-helper-line"); }
                self.state.eof = true;
                // The helper has finished both streams. Report only its typed process
                // facts. Child stdout and stderr can contain profile data.
                let terminal = self.state.terminal.as_ref().map(|(confirmed, active, reason)| {
                    let kind = match reason.as_str() {
                        "rootExit" => "root-exit", "ownerEof" => "owner-eof",
                        "stop" => "stop", "timeout" => "timeout", _ => "other",
                    };
                    (*confirmed, *active, kind)
                });
                eprintln!("measurement-broker: read-boundary=helper-eof root_exit={:?} cleanup={:?} child_stderr_bytes={}", self.state.root_exit, terminal, self.state.stderr_bytes);
                return Err(ProcessError::Disconnected);
            }
            let received = match self.pipe.receive(deadline) { Ok(v) => v, Err(_) => return self.read_failure("outer-pipe") };
            match received {
                Received::Idle => return Ok(None),
                Received::Eof => return self.read_failure("outer-eof"),
                Received::Frame(frame) => {
                    if &frame[..] == b"{\"kind\":\"helperEof\",\"stream\":\"stdout\"}" {
                        if self.helper_eof[0] || self.line_len != 0 { return self.read_failure("invalid-stdout-eof"); }
                        self.helper_eof[0] = true;
                    } else if &frame[..] == b"{\"kind\":\"helperEof\",\"stream\":\"stderr\"}" {
                        if self.helper_eof[1] { return self.read_failure("duplicate-stderr-eof"); }
                        self.helper_eof[1] = true;
                    } else {
                        if self.helper_eof[0] { return self.read_failure("output-after-eof"); }
                        let text = match std::str::from_utf8(&frame) { Ok(v) => v, Err(_) => return self.read_failure("outer-utf8") };
                        let encoded = text.strip_prefix("{\"kind\":\"helperOutput\",\"data\":\"").and_then(|s| s.strip_suffix("\"}"));
                        let Some(encoded) = encoded else { return self.read_failure("outer-shape"); };
                        let decoded = match decode_output(encoded) { Ok(v) => Zeroizing::new(v), Err(_) => return self.read_failure("outer-base64") };
                        let canonical = Zeroizing::new(STANDARD.encode(&*decoded));
                        if decoded.is_empty() || decoded.len() > 2048 || &*canonical != encoded { return self.read_failure("outer-output-bound"); }
                        self.chunk = decoded; self.chunk_offset = 0;
                    }
                }
            }
        }
    }
    // The idle poll and first broker envelope are serialized on this exact
    // retained pipe. Earlier decoded helper bytes and partial lines are just
    // as disqualifying as queued or partial outer frames.
    pub(super) fn commit_worker_if_idle(&mut self, bytes:&[u8], deadline:Instant)->Result<(),ProcessError>{
        if self.state.failed || self.state.eof || self.state.terminal.is_some() || self.helper_eof != [false,false]
            || self.chunk_offset < self.chunk.len() || self.line_len != 0 || bytes.is_empty() || bytes.len()>1028 || Instant::now()>=deadline {return self.fail();}
        let mut parts=bytes.chunks(1024);
        let first=parts.next().ok_or(ProcessError::Disconnected)?;
        let encoded=Zeroizing::new(STANDARD.encode(first));
        let line=Zeroizing::new(format!("{{\"action\":\"stdin\",\"data\":\"{}\"}}\n",&*encoded));
        let envelope_data=Zeroizing::new(STANDARD.encode(line.as_bytes()));
        let envelope=Zeroizing::new(format!("{{\"kind\":\"helperInput\",\"data\":\"{}\"}}",&*envelope_data));
        if self.pipe.commit_if_idle(envelope.as_bytes(),deadline).is_err(){return self.fail();}
        for part in parts {if self.write(part,deadline).is_err(){return self.fail();}}
        if Instant::now()>=deadline{return self.fail();}Ok(())
    }
    // Called only after verified cleanup and successful checked record release.
    pub(super) fn release_after_records(self) -> Result<(), Self> {
        if !self.verified { return Err(self); }
        let mut this = ManuallyDrop::new(self);
        // SAFETY: verified cleanup is sticky, this consumes the only transport,
        // and all outstanding pipe operations have completed synchronously.
        let mut bundle = ManuallyDrop::new(unsafe { ManuallyDrop::take(&mut this.bundle) });
        let pending = unsafe { ManuallyDrop::take(&mut bundle.pending) };
        unsafe {
            ManuallyDrop::drop(&mut bundle.root);
            ManuallyDrop::drop(&mut bundle.capability);
            pending.release_after_confirmed_cleanup();
            ManuallyDrop::drop(&mut bundle);
        }
        Ok(())
    }
    pub(super) fn confirm_exit(&mut self, timeout: Duration) -> Result<super::CleanupReceipt, ProcessError> {
        if self.state.failed || self.verified { return Err(ProcessError::CleanupUnknown); }
        let deadline = Instant::now() + timeout;
        while !self.state.eof {
            if Instant::now() >= deadline { self.state.failed = true; return Err(ProcessError::CleanupUnknown); }
            match self.read(deadline.saturating_duration_since(Instant::now()).min(Duration::from_millis(50))) {
                Ok(Some(bytes)) => { drop(Zeroizing::new(bytes)); }
                Ok(None) => {}
                Err(_) if self.state.eof && !self.state.failed => {}
                Err(_) => { self.state.failed = true; return Err(ProcessError::CleanupUnknown); }
            }
        }
        let Some((true, 0, reason)) = self.state.terminal.clone() else { self.state.failed = true; return Err(ProcessError::CleanupUnknown); };
        if self.state.root_exit.is_none() || !matches!(reason.as_str(), "rootExit" | "stop" | "timeout" | "ownerEof") { self.state.failed = true; return Err(ProcessError::CleanupUnknown); }
        let mut random = Zeroizing::new([0u8; 32]);
        if getrandom::fill(&mut *random).is_err() { self.state.failed = true; return Err(ProcessError::CleanupUnknown); }
        let token = Zeroizing::new(random.iter().map(|b| format!("{b:02x}")).collect::<String>());
        let request = Zeroizing::new(format!("{{\"kind\":\"bridgeClose\",\"token\":\"{}\"}}", &*token));
        let expected = Zeroizing::new(format!("{{\"kind\":\"bridgeClosed\",\"token\":\"{}\"}}", &*token));
        if self.pipe.send(request.as_bytes(), deadline).is_err() { self.state.failed = true; return Err(ProcessError::CleanupUnknown); }
        loop {
            if Instant::now() >= deadline { self.state.failed = true; return Err(ProcessError::CleanupUnknown); }
            match self.pipe.receive(deadline) {
                Ok(Received::Frame(frame)) if frame.as_slice() == expected.as_bytes() => break,
                Ok(Received::Idle) => continue,
                _ => { self.state.failed = true; return Err(ProcessError::CleanupUnknown); }
            }
        }
        loop {
            if Instant::now() >= deadline { self.state.failed = true; return Err(ProcessError::CleanupUnknown); }
            match self.pipe.receive(deadline) {
                Ok(Received::Eof) => break,
                Ok(Received::Idle) => continue,
                _ => { self.state.failed = true; return Err(ProcessError::CleanupUnknown); }
            }
        }
        let codes = loop {
            if Instant::now() >= deadline { self.state.failed = true; return Err(ProcessError::CleanupUnknown); }
            if let Ok(codes) = self.pending.verify_quiescent(&self.root) { break codes; }
            std::thread::sleep(Duration::from_millis(5));
        };
        let root_exit = self.state.root_exit.expect("checked above");
        let expected_helper = if reason == "rootExit" { root_exit } else { 130 };
        if codes.0 != 0 || codes.1 != expected_helper || codes.2 != root_exit || Instant::now() >= deadline { self.state.failed = true; return Err(ProcessError::CleanupUnknown); }
        self.verified = true;
        Ok(super::CleanupReceipt { root_exit: Some(root_exit), helper_exit: codes.1 as i32, active_processes: 0, reason })
    }
}
#[cfg(test)]
mod poll_deadline_tests {
    use super::*;
    #[test]
    fn consumed_stdout_survives_poll_deadline_but_not_exchange_deadline() {
        fn parsed_output() -> (EventState, SensitiveBytes) {
            // Match the admitted transport state, then use its actual event parser.
            let mut state = EventState::new();
            state.root_pid = Some(123);
            state.failed = false;
            let event = serde_json::json!({"kind":"stdout","data":STANDARD.encode(b"complete frame")});
            let bytes = state.consume_wire(Wire::Event(event)).unwrap().unwrap();
            (state, bytes)
        }
        let deadline = Instant::now();
        let finished = deadline + Duration::from_millis(1);
        let (mut poll_state, bytes) = parsed_output();
        assert_eq!(completed_stdout(&mut poll_state, bytes, finished, deadline, false).unwrap(), Some(b"complete frame".to_vec()));
        assert!(!poll_state.failed);
        let (mut exchange_state, bytes) = parsed_output();
        assert!(completed_stdout(&mut exchange_state, bytes, finished, deadline, true).is_err());
        assert!(exchange_state.failed);
    }
}
