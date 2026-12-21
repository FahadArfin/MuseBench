//! Real fixed Node source, synthetic parent fixture. Run under root's independently
//! enforced 180-second outer Job, including its child tree; timeout is failure.
#[path = "../src/process/measurement_bootstrap.rs"]
mod measurement_bootstrap;
#[cfg(windows)]
mod actual_node {
    use super::measurement_bootstrap::{self, Channel, ParentGate, Ready};
    use serde_json::{json, Value};
    use std::io::{Read, Write};
    use std::os::windows::process::CommandExt;
    use std::path::PathBuf;
    use std::process::{Child, ChildStdin, Command, Stdio};
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, TrySendError},
        Arc,
    };
    use std::thread;
    use std::time::{Duration, Instant};
    use zeroize::Zeroizing;

    struct TestChannel {
        input: Option<ChildStdin>,
        output: Receiver<Vec<u8>>,
        writes: usize,
        fenced: bool,
    }
    impl Channel for TestChannel {
        fn write(&mut self, bytes: &[u8], deadline: Instant) -> Result<(), ()> {
            if Instant::now() >= deadline {
                return Err(());
            }
            let input = self.input.as_mut().ok_or(())?;
            input
                .write_all(bytes)
                .and_then(|_| input.flush())
                .map_err(|_| ())?;
            self.writes += 1;
            Ok(())
        }
        fn read(&mut self, deadline: Instant) -> Result<Option<Vec<u8>>, ()> {
            let left = deadline.checked_duration_since(Instant::now()).ok_or(())?;
            match self
                .output
                .recv_timeout(left.min(Duration::from_millis(50)))
            {
                Ok(bytes) => Ok(Some(bytes)),
                Err(RecvTimeoutError::Timeout) => Ok(None),
                Err(RecvTimeoutError::Disconnected) => Err(()),
            }
        }
        // Fixture-only probe. The production owner must prove the ordered
        // idle-check and commit serialization point on its actual channel.
        fn commit_if_idle(&mut self, bytes: &[u8], deadline: Instant) -> Result<(), ()> {
            match self.output.try_recv() {
                Ok(mut extra) => {
                    extra.fill(0);
                    Err(())
                }
                Err(mpsc::TryRecvError::Empty) => self.write(bytes, deadline),
                Err(mpsc::TryRecvError::Disconnected) => Err(()),
            }
        }
        fn fence(&mut self) {
            self.fenced = true;
            self.input.take();
        }
    }
    struct ChildGuard {
        child: Child,
        cancel: Arc<AtomicBool>,
        reader: Option<thread::JoinHandle<()>>,
    }
    impl ChildGuard {
        fn wait(&mut self, max: Duration) -> Option<std::process::ExitStatus> {
            let deadline = Instant::now() + max;
            loop {
                match self.child.try_wait() {
                    Ok(Some(status)) => return Some(status),
                    Ok(None) if Instant::now() < deadline => {
                        thread::sleep(Duration::from_millis(10))
                    }
                    _ => return None,
                }
            }
        }
    }
    impl Drop for ChildGuard {
        fn drop(&mut self) {
            self.cancel.store(true, Ordering::Release);
            if self.child.try_wait().ok().flatten().is_none() {
                let _ = self.child.kill();
            }
            let _ = self.child.wait();
            if let Some(reader) = self.reader.take() {
                let _ = reader.join();
            }
        }
    }
    fn launch() -> (ChildGuard, TestChannel) {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../..")
            .canonicalize()
            .unwrap();
        let mut child =
            Command::new(root.join("artifacts/rust-migration/runtime-download/node.exe"))
                .arg(root.join("test/helpers/measurement-bootstrap-rust-fixture.mjs"))
                .current_dir(root)
                .creation_flags(0x08000000)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::inherit())
                .spawn()
                .unwrap();
        let input = child.stdin.take().unwrap();
        let mut stdout = child.stdout.take().unwrap();
        let (tx, rx) = mpsc::sync_channel(8);
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = cancel.clone();
        let reader = thread::spawn(move || {
            let mut scratch = [0u8; 8192];
            loop {
                let n = match stdout.read(&mut scratch) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => n,
                };
                let mut bytes = scratch[..n].to_vec();
                loop {
                    match tx.try_send(bytes) {
                        Ok(()) => break,
                        Err(TrySendError::Disconnected(_)) => return,
                        Err(TrySendError::Full(b)) => {
                            if stop.load(Ordering::Acquire) {
                                return;
                            }
                            bytes = b;
                            thread::sleep(Duration::from_millis(2));
                        }
                    }
                }
            }
        });
        (
            ChildGuard {
                child,
                cancel,
                reader: Some(reader),
            },
            TestChannel {
                input: Some(input),
                output: rx,
                writes: 0,
                fenced: false,
            },
        )
    }
    // Only used for the test-only initial metadata and normal post-active hello.
    fn frame_read(channel: &mut TestChannel, deadline: Instant, max: usize) -> Value {
        let mut bytes = Vec::new();
        loop {
            if let Some(chunk) = channel.read(deadline).expect("actual fixture pipe") {
                bytes.extend(chunk);
            }
            if bytes.len() >= 4 {
                let n = u32::from_le_bytes(bytes[..4].try_into().unwrap()) as usize;
                assert!(n > 0 && n <= max, "bounded frame");
                if bytes.len() >= n + 4 {
                    assert_eq!(bytes.len(), n + 4, "no pipelined bytes");
                    return serde_json::from_slice(&bytes[4..]).unwrap();
                }
            }
        }
    }
    fn frame(value: &Value) -> Vec<u8> {
        let body = serde_json::to_vec(value).unwrap();
        let mut out = (body.len() as u32).to_le_bytes().to_vec();
        out.extend(body);
        out
    }
    struct SyntheticGate {
        allow: bool,
        calls: usize,
        expected_pid: u32,
        generation: String,
    }
    impl ParentGate for SyntheticGate {
        fn verify_before_commit(&mut self, ready: &Ready, deadline: Instant) -> Result<(), ()> {
            self.calls += 1;
            if Instant::now() >= deadline
                || ready.child_pid != self.expected_pid
                || ready.source_generation != self.generation
                || !ready.source_owner_id.starts_with("source-")
                || !self.allow
            {
                return Err(());
            }
            Ok(())
        }
    }
    fn prepared(channel: &mut TestChannel, deadline: Instant) -> (String, Zeroizing<Vec<u8>>) {
        let v = frame_read(channel, deadline, 24_576);
        assert_eq!(v["kind"], "test.fixture.prepared");
        let generation = v["generation"].as_str().unwrap().to_owned();
        (
            generation,
            Zeroizing::new(serde_json::to_vec(&v["bootstrap"]).unwrap()),
        )
    }
    #[test]
    fn actual_node_four_frame_exchange_keeps_one_channel_and_then_allows_hello() {
        let deadline = Instant::now() + Duration::from_secs(60);
        let (mut owner, mut channel) = launch();
        let (generation, mut bootstrap) = prepared(&mut channel, deadline);
        let mut gate = SyntheticGate {
            allow: true,
            calls: 0,
            expected_pid: owner.child.id(),
            generation: generation.clone(),
        };
        let ready = measurement_bootstrap::exchange(
            &mut channel,
            &mut gate,
            &mut bootstrap,
            &generation,
            owner.child.id(),
            deadline,
        )
        .expect("actual child ready and active through native exchange");
        assert_eq!(
            gate.calls, 1,
            "the exact ready must be verified before commit"
        );
        assert_eq!(ready.child_pid, owner.child.id());
        assert_eq!(ready.source_generation, generation);
        assert!(ready.source_owner_id.starts_with("source-"));
        assert!(
            bootstrap.iter().all(|b| *b == 0),
            "sensitive bootstrap bytes wiped"
        );
        assert_eq!(
            channel.writes, 2,
            "bootstrap and commit only before normal hello"
        );
        channel.write(&frame(&json!({"protocol":2,"generation":generation,"kind":"request","requestId":"hello","method":"hello","params":{"capabilities":["code.fixture.v1"]}})),deadline).unwrap();
        let hello = frame_read(&mut channel, deadline, 1_048_576);
        assert_eq!(hello["requestId"], "hello");
        assert!(hello.get("result").is_some());
        channel.input.take();
        drop(channel);
        assert!(
            owner
                .wait(Duration::from_secs(12))
                .is_some_and(|s| s.success()),
            "normal actual child exit required"
        );
    }
    #[test]
    fn rejected_parent_gate_fences_actual_child_without_sending_commit() {
        let deadline = Instant::now() + Duration::from_secs(60);
        let (mut owner, mut channel) = launch();
        let (generation, mut bootstrap) = prepared(&mut channel, deadline);
        let mut gate = SyntheticGate {
            allow: false,
            calls: 0,
            expected_pid: owner.child.id(),
            generation: generation.clone(),
        };
        assert!(measurement_bootstrap::exchange(
            &mut channel,
            &mut gate,
            &mut bootstrap,
            &generation,
            owner.child.id(),
            deadline
        )
        .is_err());
        assert_eq!(gate.calls, 1, "rejection occurs after actual ready");
        assert_eq!(channel.writes, 1, "commit must not be written");
        assert!(channel.fenced);
        assert!(bootstrap.iter().all(|b| *b == 0));
        drop(channel);
        assert!(
            owner
                .wait(Duration::from_secs(12))
                .is_some_and(|s| !s.success()),
            "actual child must reject lost parent before active"
        );
    }
    #[derive(Clone, Copy)]
    enum Fault {
        Split,
        Duplicate,
        InvalidUtf8,
        Trailing,
        SeparateEarly,
    }
    struct AlterReady<'a> {
        inner: &'a mut TestChannel,
        mode: Fault,
        buffered: Zeroizing<Vec<u8>>,
        split: Zeroizing<Vec<u8>>,
        split_at: usize,
        first_done: bool,
        early_pending: bool,
    }
    impl Channel for AlterReady<'_> {
        fn write(&mut self, bytes: &[u8], deadline: Instant) -> Result<(), ()> {
            self.inner.write(bytes, deadline)
        }
        fn commit_if_idle(&mut self, bytes: &[u8], deadline: Instant) -> Result<(), ()> {
            if self.early_pending || self.split_at < self.split.len() {
                self.early_pending = false;
                return Err(());
            }
            self.inner.commit_if_idle(bytes, deadline)
        }
        fn fence(&mut self) {
            self.inner.fence();
        }
        fn read(&mut self, deadline: Instant) -> Result<Option<Vec<u8>>, ()> {
            if matches!(self.mode, Fault::Split) {
                if self.split_at < self.split.len() {
                    let byte = self.split[self.split_at];
                    self.split[self.split_at] = 0;
                    self.split_at += 1;
                    return Ok(Some(vec![byte]));
                }
                self.split.fill(0);
                self.split.clear();
                self.split_at = 0;
                if let Some(bytes) = self.inner.read(deadline)? {
                    self.split = Zeroizing::new(bytes);
                    if !self.split.is_empty() {
                        let byte = self.split[0];
                        self.split[0] = 0;
                        self.split_at = 1;
                        return Ok(Some(vec![byte]));
                    }
                }
                return Ok(None);
            }
            if self.first_done {
                return self.inner.read(deadline);
            }
            if let Some(bytes) = self.inner.read(deadline)? {
                let bytes = Zeroizing::new(bytes);
                self.buffered.extend_from_slice(&bytes);
            }
            if self.buffered.len() < 4 {
                return Ok(None);
            }
            let n = u32::from_le_bytes(self.buffered[..4].try_into().map_err(|_| ())?) as usize;
            if n == 0 || n > 1024 {
                return Err(());
            }
            if self.buffered.len() < n + 4 {
                return Ok(None);
            }
            if self.buffered.len() != n + 4 {
                return Err(());
            }
            let mut framed = match self.mode {
                Fault::Duplicate => {
                    let raw = std::str::from_utf8(&self.buffered[4..]).map_err(|_| ())?;
                    if !raw.contains("\"version\":1") {
                        return Err(());
                    }
                    let duplicate = Zeroizing::new(raw.replacen(
                        "\"version\":1",
                        "\"version\":1,\"version\":1",
                        1,
                    ));
                    let mut framed = (duplicate.len() as u32).to_le_bytes().to_vec();
                    framed.extend(duplicate.as_bytes());
                    framed
                }
                Fault::InvalidUtf8 => {
                    let mut framed = self.buffered.to_vec();
                    framed[4] = 0xff;
                    framed
                }
                Fault::Trailing => {
                    let mut framed = self.buffered.to_vec();
                    framed.push(b'X');
                    framed
                }
                Fault::SeparateEarly => {
                    self.early_pending = true;
                    self.buffered.to_vec()
                }
                Fault::Split => unreachable!(),
            };
            self.first_done = true;
            self.buffered.fill(0);
            self.buffered.clear();
            Ok(Some(std::mem::take(&mut framed)))
        }
    }
    #[test]
    fn actual_ready_and_active_survive_single_byte_transport_fragmentation() {
        let deadline = Instant::now() + Duration::from_secs(60);
        let (mut owner, mut channel) = launch();
        let (generation, mut bootstrap) = prepared(&mut channel, deadline);
        let mut gate = SyntheticGate {
            allow: true,
            calls: 0,
            expected_pid: owner.child.id(),
            generation: generation.clone(),
        };
        {
            let mut fragmented = AlterReady {
                inner: &mut channel,
                mode: Fault::Split,
                buffered: Zeroizing::new(Vec::new()),
                split: Zeroizing::new(Vec::new()),
                split_at: 0,
                first_done: false,
                early_pending: false,
            };
            let ready = measurement_bootstrap::exchange(
                &mut fragmented,
                &mut gate,
                &mut bootstrap,
                &generation,
                owner.child.id(),
                deadline,
            )
            .expect("actual split ready and active");
            assert_eq!(ready.child_pid, owner.child.id());
        }
        assert_eq!(gate.calls, 1);
        assert_eq!(channel.writes, 2);
        channel.input.take();
        drop(channel);
        assert!(owner
            .wait(Duration::from_secs(12))
            .is_some_and(|s| s.success()));
    }
    #[test]
    fn duplicate_member_in_actual_ready_fences_before_parent_gate_or_commit() {
        let deadline = Instant::now() + Duration::from_secs(60);
        let (mut owner, mut channel) = launch();
        let (generation, mut bootstrap) = prepared(&mut channel, deadline);
        let mut gate = SyntheticGate {
            allow: true,
            calls: 0,
            expected_pid: owner.child.id(),
            generation: generation.clone(),
        };
        {
            let mut corrupted = AlterReady {
                inner: &mut channel,
                mode: Fault::Duplicate,
                buffered: Zeroizing::new(Vec::new()),
                split: Zeroizing::new(Vec::new()),
                split_at: 0,
                first_done: false,
                early_pending: false,
            };
            assert!(measurement_bootstrap::exchange(
                &mut corrupted,
                &mut gate,
                &mut bootstrap,
                &generation,
                owner.child.id(),
                deadline
            )
            .is_err());
        }
        assert_eq!(gate.calls, 0, "invalid ready cannot reach parent gate");
        assert_eq!(channel.writes, 1, "no commit");
        assert!(channel.fenced);
        drop(channel);
        assert!(owner
            .wait(Duration::from_secs(12))
            .is_some_and(|s| !s.success()));
    }
    #[test]
    fn malformed_utf8_and_trailing_data_in_real_ready_fence_before_commit() {
        for mode in [Fault::InvalidUtf8, Fault::Trailing] {
            let deadline = Instant::now() + Duration::from_secs(60);
            let (mut owner, mut channel) = launch();
            let (generation, mut bootstrap) = prepared(&mut channel, deadline);
            let mut gate = SyntheticGate {
                allow: true,
                calls: 0,
                expected_pid: owner.child.id(),
                generation: generation.clone(),
            };
            {
                let mut corrupted = AlterReady {
                    inner: &mut channel,
                    mode,
                    buffered: Zeroizing::new(Vec::new()),
                    split: Zeroizing::new(Vec::new()),
                    split_at: 0,
                    first_done: false,
                    early_pending: false,
                };
                assert!(measurement_bootstrap::exchange(
                    &mut corrupted,
                    &mut gate,
                    &mut bootstrap,
                    &generation,
                    owner.child.id(),
                    deadline
                )
                .is_err());
            }
            assert_eq!(gate.calls, 0);
            assert_eq!(channel.writes, 1);
            assert!(channel.fenced);
            drop(channel);
            assert!(owner
                .wait(Duration::from_secs(12))
                .is_some_and(|s| !s.success()));
        }
    }
    struct LateGate {
        calls: usize,
    }
    impl ParentGate for LateGate {
        fn verify_before_commit(&mut self, _: &Ready, deadline: Instant) -> Result<(), ()> {
            self.calls += 1;
            thread::sleep(
                deadline.saturating_duration_since(Instant::now()) + Duration::from_millis(10),
            );
            Ok(())
        }
    }
    #[test]
    fn late_parent_verification_cannot_send_commit_or_admit_active() {
        // The deliberately shorter single deadline still starts before spawn.
        let deadline = Instant::now() + Duration::from_secs(15);
        let (mut owner, mut channel) = launch();
        let (generation, mut bootstrap) = prepared(&mut channel, deadline);
        let mut gate = LateGate { calls: 0 };
        assert!(measurement_bootstrap::exchange(
            &mut channel,
            &mut gate,
            &mut bootstrap,
            &generation,
            owner.child.id(),
            deadline
        )
        .is_err());
        assert_eq!(
            gate.calls, 1,
            "must reach actual child-ready before injected lateness"
        );
        assert_eq!(channel.writes, 1, "expired verification cannot send commit");
        assert!(channel.fenced);
        drop(channel);
        assert!(owner
            .wait(Duration::from_secs(12))
            .is_some_and(|s| !s.success()));
    }
    #[test]
    fn separately_queued_early_byte_blocks_commit_at_ordered_boundary() {
        let deadline = Instant::now() + Duration::from_secs(60);
        let (mut owner, mut channel) = launch();
        let (generation, mut bootstrap) = prepared(&mut channel, deadline);
        let mut gate = SyntheticGate {
            allow: true,
            calls: 0,
            expected_pid: owner.child.id(),
            generation: generation.clone(),
        };
        {
            let mut early = AlterReady {
                inner: &mut channel,
                mode: Fault::SeparateEarly,
                buffered: Zeroizing::new(Vec::new()),
                split: Zeroizing::new(Vec::new()),
                split_at: 0,
                first_done: false,
                early_pending: false,
            };
            assert!(measurement_bootstrap::exchange(
                &mut early,
                &mut gate,
                &mut bootstrap,
                &generation,
                owner.child.id(),
                deadline
            )
            .is_err());
        }
        assert_eq!(gate.calls, 1, "actual ready reached parent verification");
        assert_eq!(
            channel.writes, 1,
            "separate queued early byte must prevent commit"
        );
        assert!(channel.fenced);
        drop(channel);
        assert!(owner
            .wait(Duration::from_secs(12))
            .is_some_and(|s| !s.success()));
    }
}
