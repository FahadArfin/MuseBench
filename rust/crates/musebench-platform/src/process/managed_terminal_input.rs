//! A single-use mailbox for one explicitly reviewed direct Node Job.
//! The UI never receives a process or pipe handle. Only the Job thread writes.
use std::io::{self, Write};
use std::sync::Mutex;
use zeroize::Zeroizing;

#[derive(Default)]
struct State {
    console: bool,
    claimed: bool,
    started: bool,
    ended: bool,
    eof: bool,
    lines: usize,
    written: usize,
    bytes: usize,
    pending: Option<(Zeroizing<Vec<u8>>, usize)>,
}

/// A completed pipe write does not imply child acknowledgement.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct TerminalInputProgress {
    pub lines_written: usize,
    pub remaining_lines: usize,
    pub remaining_bytes: usize,
    pub queued: bool,
    pub unfinished: bool,
    pub closed: bool,
    pub ready: bool,
}

#[derive(Default)]
// The mode is immutable after construction. Reading it must not wait for a
// worker that is checking authority or submitting a write under the mutex.
pub struct ManagedTerminalInput(Mutex<State>, bool);

impl ManagedTerminalInput {
    pub fn reviewed_console() -> Self { let mut s=State::default(); s.console=true; Self(Mutex::new(s), true) }
    pub fn is_console(&self) -> bool { self.1 }
    /// Record a fully completed writer operation without submitting more input.
    pub(super) fn console_acknowledge(&self) -> bool {
        let Ok(mut s)=self.0.lock() else { return false; };
        if !s.console || !s.claimed || s.ended || s.pending.as_ref().is_none_or(|(_, offset)| *offset != 1) { return false; }
        s.pending=None; s.written+=1; true
    }
    pub(super) fn console_poll(&self, current: impl FnOnce()->bool, submit: impl FnOnce(&[u8])->bool, acknowledged: bool) -> bool {
        let Ok(mut s)=self.0.lock() else { return false; };
        if !s.console || !s.claimed || s.ended { return false; }
        if !current() { s.ended=true; s.pending=None; return false; }
        s.started=true;
        if acknowledged {
            if s.pending.as_ref().is_none_or(|(_, offset)| *offset != 1) { s.ended=true; s.pending=None; return false; }
            s.pending=None; s.written+=1;
        }
        if let Some((line, offset))=s.pending.as_mut() {
            if *offset==0 && submit(line) { *offset=1; }
        }
        true
    }

    pub(crate) fn claim(&self) -> bool {
        let Ok(mut state) = self.0.lock() else { return false };
        if state.claimed || state.ended { return false; }
        state.claimed = true;
        true
    }

    /// Stop discards the unsent suffix. Explicit EOF drains it first.
    pub fn discard_pending(&self) {
        self.finish();
    }

    // Stop and EOF must acquire the lock: dropping either request on
    // contention could permit further writes or prevent the pending drain.
    // Worker callbacks under this lock must remain nonblocking/bounded.
    pub(crate) fn finish(&self) {
        if let Ok(mut state) = self.0.lock() {
            state.ended = true;
            state.pending = None;
        }
    }

    pub fn progress(&self) -> Option<TerminalInputProgress> {
        // Status refresh runs on the UI thread. An unavailable snapshot is
        // retried on the next refresh without delaying the interface.
        let state = self.0.try_lock().ok()?;
        let closed = state.ended || state.eof;
        Some(TerminalInputProgress {
            lines_written: state.written,
            remaining_lines: 64 - state.lines,
            remaining_bytes: 16384 - state.bytes,
            queued: state.pending.is_some(),
            unfinished: state.ended && state.lines != state.written,
            closed,
            ready: state.started && !closed && state.pending.is_none(),
        })
    }

    pub fn ready(&self) -> bool {
        self.0.try_lock().is_ok_and(|state|
            state.started && !state.ended && !state.eof && state.pending.is_none())
    }

    pub fn closed(&self) -> bool {
        self.0.lock().map_or(true, |state| state.ended || state.eof)
    }

    pub fn send_line(&self, text: &str) -> bool {
        if text.len() > 1024 || text.chars().any(|c| c.is_control()
            || matches!(c, '\u{2028}' | '\u{2029}')) { return false; }
        let Ok(mut state) = self.0.try_lock() else { return false };
        if !state.started || state.ended || state.eof || state.pending.is_some()
            || state.lines >= 64 || state.bytes + text.len() + 1 > 16384 { return false; }
        let mut line = Zeroizing::new(Vec::with_capacity(text.len() + 1));
        line.extend_from_slice(text.as_bytes());
        line.push(if state.console { b'\r' } else { b'\n' });
        state.bytes += line.len();
        state.lines += 1;
        state.eof = state.lines == 64 || state.bytes == 16384;
        state.pending = Some((line, 0));
        true
    }

    #[cfg(test)]
    fn pump(&self, writer: &mut impl Write) -> bool {
        self.pump_if(writer, || true)
    }

    pub fn request_eof(&self) {
        if let Ok(mut state) = self.0.lock() {
            state.eof = true;
        }
    }

    // One nonblocking write per supervised poll. The authority callback runs
    // under the lock so a stop cannot race an authorized write. Mutex scheduling
    // and the authority check have no fixed wall-clock bound.
    pub(crate) fn pump_if(&self, writer: &mut impl Write, current: impl FnOnce() -> bool) -> bool {
        let Ok(mut state) = self.0.lock() else { return false };
        if !state.claimed || state.ended || state.console { return false; }
        // Check the owner inside the lock after all filesystem checks.
        if !current() {
            state.ended = true;
            state.pending = None;
            return false;
        }
        state.started = true;
        if let Some((line, offset)) = state.pending.as_mut() {
            match writer.write(&line[*offset..]) {
                // PIPE_NOWAIT can report a successful zero-byte write when full.
                // Retry only the unwritten suffix after the next ownership check.
                Ok(0) => return true,
                Ok(n) => *offset += n,
                Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted) => return true,
                Err(_) => {
                    state.ended = true;
                    state.pending = None;
                    return false;
                }
            }
            if *offset < line.len() { return true; }
            state.written += 1;
            state.pending = None;
        }
        !state.eof
    }
}

#[cfg(test)]
mod managed_terminal_input_tests {
    use super::*;

    #[test]
    fn ui_snapshot_and_submission_do_not_wait_for_worker_lock() {
        let input = ManagedTerminalInput::reviewed_console();
        assert!(input.claim());
        assert!(input.console_poll(|| true, |_| true, false));
        let held = input.0.lock().unwrap();
        assert!(input.is_console());
        assert!(input.progress().is_none());
        assert!(!input.ready());
        assert!(!input.send_line("retry"));
        drop(held);
        assert!(input.ready());
        assert!(input.send_line("retry"));
        assert!(input.progress().unwrap().queued);
    }

    #[test]
    fn console_waits_for_ack_and_eof_adds_no_bytes() {
        let input=ManagedTerminalInput::reviewed_console();
        assert!(input.is_console()); assert!(input.claim());
        assert!(input.console_poll(||true, |_| panic!("nothing queued"), false));
        assert!(input.send_line("hello")); input.request_eof();
        let mut captured=Vec::new();
        assert!(input.console_poll(||true, |bytes| { captured.extend_from_slice(bytes); true }, false));
        assert_eq!(captured,b"hello\r"); assert_eq!(input.progress().unwrap().lines_written,0);
        assert!(input.console_poll(||true, |_| panic!("already submitted"), true));
        let progress=input.progress().unwrap(); assert_eq!(progress.lines_written,1);
        assert!(progress.closed && !progress.queued); assert!(!input.send_line("later"));
        assert!(!ManagedTerminalInput::default().is_console());
    }

    #[test]
    fn one_owner_one_pending_line_and_eof_after_partial_write() {
        let input = ManagedTerminalInput::default();
        assert!(!input.send_line("before launch"));
        assert!(input.claim());
        assert!(!input.claim());
        let mut out = Vec::new();
        assert!(input.pump(&mut out));
        assert!(!input.send_line("two\nlines"));
        assert!(!input.send_line(&"é".repeat(513)));
        assert!(input.send_line("ok"));
        assert!(!input.send_line("again"));
        let mut prefix = [0u8; 1];
        assert!(input.pump(&mut &mut prefix[..]));
        assert_eq!(prefix, [b'o']);
        let waiting = input.progress().unwrap();
        assert!(waiting.queued && !waiting.ready);
        assert_eq!((waiting.lines_written, waiting.remaining_lines, waiting.remaining_bytes), (0,63,16381));
        input.request_eof();
        assert!(!input.pump(&mut out));
        assert_eq!(out, b"k\n");
        let completed = input.progress().unwrap();
        assert!(completed.closed && !completed.queued && !completed.unfinished);
        assert_eq!(completed.lines_written, 1);
        assert!(!input.send_line("after eof"));
    }

    #[test]
    fn terminal_backpressure_keeps_exact_unwritten_suffix_until_next_poll() {
        let input = ManagedTerminalInput::default();
        assert!(input.claim());
        let mut out = Vec::new();
        assert!(input.pump(&mut out));
        assert!(input.send_line("queued"));
        let mut prefix = [0; 2];
        assert!(input.pump(&mut &mut prefix[..]));
        assert!(input.pump(&mut &mut [0u8; 0][..]));
        let waiting = input.progress().unwrap();
        assert!(waiting.queued && !waiting.closed && waiting.lines_written == 0);
        input.request_eof();
        assert!(!input.pump(&mut out));
        assert_eq!(&prefix, b"qu");
        assert_eq!(out, b"eued\n");
        assert_eq!(input.progress().unwrap().lines_written, 1);
    }

    #[test]
    fn stop_between_polls_discards_unwritten_suffix_even_after_eof() {
        for explicit_stop in [true, false] {
            let input = ManagedTerminalInput::default();
            assert!(input.claim());
            let mut out = Vec::new();
            assert!(input.pump(&mut out));
            assert!(input.send_line("pending"));
            let mut prefix = [0u8; 1];
            assert!(input.pump(&mut &mut prefix[..]));
            assert_eq!(prefix, [b'p']);
            input.request_eof();
            if explicit_stop { input.discard_pending(); }
            assert!(!input.pump_if(&mut out, || explicit_stop));
            assert!(input.closed());
            assert!(!input.pump(&mut out));
            assert!(out.is_empty());
        }
    }

    #[test]
    fn line_and_byte_limits_and_cleanup_cannot_replay_input() {
        for (line, limit) in [("", 64), (&"x".repeat(1023)[..], 16)] {
            let input = ManagedTerminalInput::default();
            assert!(input.claim());
            let mut writer = io::sink();
            assert!(input.pump(&mut writer));
            for n in 1..=limit {
                assert!(input.send_line(line));
                assert_eq!(input.pump(&mut writer), n < limit);
            }
            assert!(input.closed());
            assert!(!input.send_line(""));
        }
        let input = ManagedTerminalInput::default();
        assert!(input.claim());
        let mut out = Vec::new();
        assert!(input.pump(&mut out));
        assert!(input.send_line("pending"));
        input.finish();
        assert!(!input.pump(&mut out));
        assert!(out.is_empty());
    }
}
