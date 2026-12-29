//! Private raw Job transport. It has no profile or record-release authority.
use super::*;

pub(super) fn wipe_slice(bytes: &mut [u8]) {
    bytes.zeroize();
    #[cfg(test)]
    sensitive_transport_tests::observe_wipe(bytes);
}
pub(super) fn wipe_vec(bytes: &mut Vec<u8>) {
    wipe_slice(bytes.as_mut_slice());
    bytes.zeroize();
}
pub(super) struct SensitiveBytes(pub(super) Vec<u8>);
impl SensitiveBytes {
    pub(super) fn into_inner(mut self) -> Vec<u8> {
        std::mem::take(&mut self.0)
    }
}
impl Drop for SensitiveBytes {
    fn drop(&mut self) {
        wipe_vec(&mut self.0);
    }
}

pub(super) enum Wire {
    Event(Value),
    Private(SensitiveBytes),
    Eof,
    Bad,
}
impl Drop for Wire {
    fn drop(&mut self) {
        // The queued outer event owns this base64 allocation even if never consumed.
        // Take its String allocation without copying it and wipe before release.
        if let Self::Event(value) = self {
            if let Some(Value::String(data)) = value.get_mut("data") {
                drop(SensitiveBytes(std::mem::take(data).into_bytes()));
            }
        }
    }
}

#[derive(Serialize)]
pub(super) struct StdinControl<'a> {
    pub(super) action: &'static str,
    pub(super) data: &'a str,
}

pub(super) fn write_control(
    input: &mut impl Write,
    value: &impl Serialize,
) -> Result<(), ProcessError> {
    let mut body = SensitiveBytes(Vec::new());
    serde_json::to_writer(&mut body.0, value).map_err(|_| ProcessError::Disconnected)?;
    input
        .write_all(&body.0)
        .and_then(|_| input.write_all(b"\n"))
        .and_then(|_| input.flush())
        .map_err(|_| ProcessError::Disconnected)
}

pub(super) fn decode_output(encoded: &str) -> Result<Vec<u8>, ProcessError> {
    if encoded.is_empty() || encoded.len() > 10924 {
        return Err(ProcessError::Disconnected);
    }
    // decode_vec can leave partial output on a decode error; keep it guarded.
    let mut bytes = SensitiveBytes(Vec::with_capacity(8193));
    STANDARD
        .decode_vec(encoded, &mut bytes.0)
        .map_err(|_| ProcessError::Disconnected)?;
    let canonical = SensitiveBytes(STANDARD.encode(&bytes.0).into_bytes());
    if bytes.0.len() > 8192 || canonical.0 != encoded.as_bytes() {
        return Err(ProcessError::Disconnected);
    }
    Ok(bytes.into_inner())
}

pub(super) fn write_stdin_part(input: &mut impl Write, part: &[u8]) -> Result<(), ProcessError> {
    let encoded = SensitiveBytes(STANDARD.encode(part).into_bytes());
    write_control(
        input,
        &StdinControl {
            action: "stdin",
            data: std::str::from_utf8(&encoded.0).expect("base64 is ASCII"),
        },
    )
}

pub(super) fn discard_diagnostic(mut reader: impl Read) -> bool {
    let mut buf = SensitiveBytes(vec![0; 1]);
    matches!(reader.read(&mut buf.0), Ok(0))
}
#[derive(Clone)]
pub(super) struct EventState {
    pub(super) root_pid: Option<u32>,
    pub(super) root_exit: Option<u32>,
    pub(super) terminal: Option<(bool, u32, String)>,
    pub(super) eof: bool,
    pub(super) failed: bool,
    pub(super) stderr_bytes: usize,
}
impl EventState {
    /// Process termination only. The caller retains every unknown profile/write lease.
    pub(super) fn fenced_cleanup_receipt(&self, helper_exit: Option<i32>, stderr_clean: bool) -> Option<CleanupReceipt> {
        if self.failed || !self.eof || !stderr_clean || self.root_pid.is_none() || self.root_exit.is_none() { return None; }
        let (true, 0, reason) = self.terminal.as_ref()? else { return None; };
        let expected = match reason.as_str() {
            "rootExit" => self.root_exit.map(|code| code as i32),
            "ownerEof" | "stop" | "timeout" => Some(130),
            _ => None,
        };
        if helper_exit.is_none() || helper_exit != expected { return None; }
        Some(CleanupReceipt { root_exit: self.root_exit, helper_exit: helper_exit?, active_processes: 0, reason: reason.clone() })
    }
    pub(super) fn new() -> Self {
        Self { root_pid: None, root_exit: None, terminal: None, eof: false, failed: true, stderr_bytes: 0 }
    }
}
pub(super) struct RawJob {
    pub(super) helper: Child,
    #[cfg(all(test, windows))]
    pub(super) test_package: Option<crate::artifact::TestPackagedAuthority>,
    #[cfg(windows)]
    root_identity: Option<root_handoff::RootIdentity>,
    #[cfg(windows)]
    pub(super) identity_writer_unjoined: std::sync::Arc<std::sync::atomic::AtomicBool>,
    pub(super) input: Option<ChildStdin>,
    pub(super) events: Receiver<Wire>,
    pub(super) state: EventState,
    pub(super) helper_stderr: Option<thread::JoinHandle<bool>>,
}
impl std::ops::Deref for RawJob {
    type Target = EventState;
    fn deref(&self) -> &Self::Target { &self.state }
}
impl std::ops::DerefMut for RawJob {
    fn deref_mut(&mut self) -> &mut Self::Target { &mut self.state }
}
impl RawJob {
    // Infallible transfer of the exact spawned Child before any pipe or pump work.
    #[cfg(not(windows))]
    pub(super) fn new(helper: Child, events: Receiver<Wire>) -> Self {
        Self {
            helper,
            input: None,
            events,
            state: EventState::new(),
            helper_stderr: None,
        }
    }
    #[cfg(all(windows, test))]
    pub(super) fn new(helper: Child, events: Receiver<Wire>) -> Self {
        Self::new_with_flag(
            helper,
            events,
            std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        )
    }
    #[cfg(windows)]
    fn new_with_flag(
        helper: Child,
        events: Receiver<Wire>,
        identity_writer_unjoined: std::sync::Arc<std::sync::atomic::AtomicBool>,
    ) -> Self {
        Self {
            helper,
            #[cfg(test)]
            test_package: None,
            root_identity: None,
            identity_writer_unjoined,
            input: None,
            events,
            state: EventState::new(),
            helper_stderr: None,
        }
    }
    pub(super) fn spawn(command: &mut Command, events: Receiver<Wire>) -> std::io::Result<Self> {
        #[cfg(windows)]
        let unjoined = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        #[cfg(all(test, windows))]
        let spawned = launch_guard_tests::io_checkpoint(launch_guard_tests::Fault::Spawn)
            .and_then(|_| launch_guard_tests::spawn_helper(command));
        #[cfg(not(all(test, windows)))]
        let spawned = command.spawn();
        #[cfg(all(test, windows))]
        return spawned.map(|helper| Self::new_with_flag(helper, events, unjoined));
        #[cfg(all(not(test), windows))]
        return spawned.map(|helper| Self::new_with_flag(helper, events, unjoined));
        #[cfg(not(windows))]
        spawned.map(|helper| Self::new(helper, events))
    }
    pub(super) fn try_wait(&mut self) -> std::io::Result<Option<std::process::ExitStatus>> {
        self.helper.try_wait()
    }
    pub(super) fn setup(&mut self, tx: SyncSender<Wire>) -> Result<(), ProcessError> {
        self.setup_mode(tx, false)
    }
    #[cfg(windows)]
    pub(super) fn setup_identity(&mut self, tx: SyncSender<Wire>) -> Result<(), ProcessError> {
        self.setup_mode(tx, true)
    }
    fn setup_mode(&mut self, tx: SyncSender<Wire>, identity: bool) -> Result<(), ProcessError> {
        #[cfg(all(test, windows))]
        if launch_guard_tests::take_fault(launch_guard_tests::Fault::MissingStdin) {
            drop(self.helper.stdin.take());
        }
        // Preserve the existing optional stdin policy.
        self.input = self.helper.stdin.take();
        #[cfg(all(test, windows))]
        if launch_guard_tests::take_fault(launch_guard_tests::Fault::MissingStdout) {
            drop(self.helper.stdout.take());
        }
        let output = self
            .helper
            .stdout
            .take()
            .ok_or(ProcessError::CleanupUnknown)?;
        #[cfg(all(test, windows))]
        if launch_guard_tests::take_fault(launch_guard_tests::Fault::MissingStderr) {
            drop(self.helper.stderr.take());
        }
        let stderr = self
            .helper
            .stderr
            .take()
            .ok_or(ProcessError::CleanupUnknown)?;
        #[cfg(all(test, windows))]
        launch_guard_tests::io_checkpoint(launch_guard_tests::Fault::OutputThread)
            .map_err(|_| ProcessError::CleanupUnknown)?;
        thread::Builder::new()
            .spawn(move || {
                if identity {
                    read_outer_mode(output, tx, true)
                } else {
                    read_outer(output, tx)
                }
            })
            .map_err(|_| ProcessError::CleanupUnknown)?;
        // Diagnostics remain discarded and bounded; absence is not clean EOF.
        #[cfg(all(test, windows))]
        launch_guard_tests::io_checkpoint(launch_guard_tests::Fault::DiagnosticThread)
            .map_err(|_| ProcessError::CleanupUnknown)?;
        let helper_stderr = thread::Builder::new()
            .spawn(move || discard_diagnostic(stderr))
            .map_err(|_| ProcessError::CleanupUnknown)?;
        self.helper_stderr = Some(helper_stderr);
        Ok(())
    }
    // Startup-only summary of the actual helper event; never print its data.
    #[cfg(all(windows, not(feature = "standalone-image")))]
    pub(super) fn consume_ordinary_startup(&mut self, timeout: Duration) -> Result<Option<SensitiveBytes>, ProcessError> {
        let wire = match self.events.recv_timeout(timeout) {
            Ok(wire)=>wire,
            Err(mpsc::RecvTimeoutError::Timeout)=>return Ok(None),
            Err(_)=>{self.eof=true;eprintln!("ordinary-handoff: event=channel-disconnected");return Ok(None);}
        };
        let (kind,number)=match &wire {
            Wire::Eof=>("eof",None),Wire::Bad=>("bad",None),Wire::Private(_)=>("unexpected-private",None),
            Wire::Event(value)=>match value.get("kind").and_then(Value::as_str) {
                Some("stdout")=>("stdout",None),Some("stderr")=>("stderr",None),
                Some("rootExit")=>("root-exit",value.get("exitCode").and_then(Value::as_i64)),
                Some("cleanup")=>("cleanup",None),Some("error")=>("helper-error",value.get("win32Error").and_then(Value::as_i64)),
                Some("ready")=>("unexpected-ready",None),_=>("other",None)
            },
        };
        let outcome=self.state.consume_wire(wire);
        if outcome.is_err() || matches!(kind,"eof"|"root-exit"|"cleanup"|"helper-error") {
            eprintln!("ordinary-handoff: event={} number={:?} stderr_bytes={} rejected={}",kind,number,self.stderr_bytes,outcome.is_err());
        }
        outcome
    }
    pub(super) fn consume(
        &mut self,
        timeout: Duration,
    ) -> Result<Option<SensitiveBytes>, ProcessError> {
        let wire = match self.events.recv_timeout(timeout) {
            Ok(w) => w,
            Err(mpsc::RecvTimeoutError::Timeout) => return Ok(None),
            Err(_) => {
                self.eof = true;
                return Ok(None);
            }
        };
        self.state.consume_wire(wire)
    }
}
impl EventState {
    pub(super) fn consume_wire(&mut self, mut wire: Wire) -> Result<Option<SensitiveBytes>, ProcessError> {
        let result = (|| match &mut wire {
            Wire::Eof => {
                self.eof = true;
                Ok(None)
            }
            Wire::Bad | Wire::Private(_) => Err(ProcessError::Disconnected),
            Wire::Event(value) => {
                let keys = match value.get("kind").and_then(Value::as_str) {
                    Some("ready") => &["kind", "pid", "jobAssigned"][..],
                    Some("stdout" | "stderr") => &["kind", "data"][..],
                    Some("rootExit") => &["kind", "exitCode"][..],
                    Some("cleanup") => &["kind", "confirmed", "activeProcesses", "reason"][..],
                    _ => return Err(ProcessError::Disconnected),
                };
                if value.as_object().is_none_or(|v| {
                    v.len() != keys.len() || v.keys().any(|k| !keys.contains(&k.as_str()))
                }) {
                    return Err(ProcessError::Disconnected);
                }
                match value.get("kind").and_then(Value::as_str) {
                    Some("ready")
                        if self.root_pid.is_none()
                            && self.terminal.is_none()
                            && value["jobAssigned"] == true =>
                    {
                        self.root_pid = Some(
                            value["pid"]
                                .as_u64()
                                .filter(|p| *p > 0 && *p <= u32::MAX as u64)
                                .ok_or(ProcessError::Disconnected)?
                                as u32,
                        );
                        Ok(None)
                    }
                    Some("stdout" | "stderr")
                        if self.root_pid.is_some() && self.terminal.is_none() =>
                    {
                        let encoded = value["data"].as_str().ok_or(ProcessError::Disconnected)?;
                        let bytes = SensitiveBytes(decode_output(encoded)?);
                        if value["kind"] == "stdout" {
                            // Keep it guarded through private launch/cleanup callers,
                            // which may discard output instead of returning it.
                            Ok(Some(bytes))
                        } else {
                            self.stderr_bytes = self.stderr_bytes.saturating_add(bytes.0.len());
                            if self.stderr_bytes > 65536 {
                                return Err(ProcessError::Disconnected);
                            }
                            Ok(None)
                        }
                    }
                    Some("rootExit")
                        if self.root_pid.is_some()
                            && self.root_exit.is_none()
                            && self.terminal.is_none() =>
                    {
                        self.root_exit = Some(
                            value["exitCode"]
                                .as_u64()
                                .filter(|p| *p <= u32::MAX as u64)
                                .ok_or(ProcessError::Disconnected)?
                                as u32,
                        );
                        Ok(None)
                    }
                    Some("cleanup") if self.terminal.is_none() => {
                        let confirmed = value["confirmed"]
                            .as_bool()
                            .ok_or(ProcessError::Disconnected)?;
                        let active = value["activeProcesses"]
                            .as_u64()
                            .filter(|p| *p <= u32::MAX as u64)
                            .ok_or(ProcessError::Disconnected)?
                            as u32;
                        let reason = value["reason"]
                            .as_str()
                            .filter(|r| r.len() <= 100)
                            .ok_or(ProcessError::Disconnected)?
                            .to_owned();
                        if confirmed && (active != 0 || self.root_exit.is_none()) {
                            return Err(ProcessError::Disconnected);
                        }
                        self.terminal = Some((confirmed, active, reason));
                        Ok(None)
                    }
                    _ => Err(ProcessError::Disconnected),
                }
            }
        })();
        if result.is_err() {
            self.failed = true;
        }
        result
    }
}

pub(super) fn read_outer(output: impl Read, tx: SyncSender<Wire>) {
    read_outer_mode(output, tx, false);
}
fn read_outer_mode(mut output: impl Read, tx: SyncSender<Wire>, identity: bool) {
    let mut private_remaining = if identity { 2 } else { 0 };
    // Own every byte buffer: BufReader would retain an additional unwiped chunk.
    let mut chunk = SensitiveBytes(vec![0; 4096]);
    let mut line = SensitiveBytes(Vec::with_capacity(16385));
    loop {
        match output.read(&mut chunk.0) {
            Ok(0) => {
                let _ = tx.try_send(if line.0.is_empty() {
                    Wire::Eof
                } else {
                    Wire::Bad
                });
                return;
            }
            Ok(n) => {
                for byte in &chunk.0[..n] {
                    line.0.push(*byte);
                    if line.0.len() > 16384 || (private_remaining != 0 && line.0.len() > 256) {
                        let _ = tx.try_send(Wire::Bad);
                        return;
                    }
                    if *byte == b'\n' {
                        let event = if private_remaining != 0 {
                            private_remaining -= 1;
                            if line.0.len() > 256 {
                                Wire::Bad
                            } else {
                                Wire::Private(SensitiveBytes(std::mem::take(&mut line.0)))
                            }
                        } else {
                            serde_json::from_slice::<Value>(&line.0)
                                .map(Wire::Event)
                                .unwrap_or(Wire::Bad)
                        };
                        wipe_vec(&mut line.0);
                        if tx.try_send(event).is_err() {
                            return;
                        }
                    }
                }
                wipe_slice(&mut chunk.0);
            }
            _ => {
                let _ = tx.try_send(Wire::Bad);
                return;
            }
        }
    }
}

#[cfg(test)]
mod transport_boundary_tests {
    use super::*;

    #[test]
    fn malformed_and_unterminated_outer_frames_are_bad() {
        for bytes in [b"{bad}\n".as_slice(), b"{\"kind\":\"ready\"}".as_slice()] {
            let (tx, rx) = mpsc::sync_channel(2);
            read_outer(bytes, tx);
            assert!(matches!(rx.recv().unwrap(), Wire::Bad));
        }
    }

    #[test]
    fn outer_frame_limit_and_saturated_queue_close_the_reader() {
        let (tx, rx) = mpsc::sync_channel(1);
        read_outer(vec![b'x'; 16385].as_slice(), tx);
        assert!(matches!(rx.recv().unwrap(), Wire::Bad));
        let (tx, rx) = mpsc::sync_channel(1);
        read_outer(b"{}\n{}\n".as_slice(), tx);
        assert!(matches!(rx.recv().unwrap(), Wire::Event(_)));
        assert!(rx.recv().is_err());
    }

    #[test]
    fn clean_outer_eof_is_distinct_from_bad_input() {
        let (tx, rx) = mpsc::sync_channel(1);
        read_outer(&b""[..], tx);
        assert!(matches!(rx.recv().unwrap(), Wire::Eof));
    }
}

#[cfg(all(test, windows))]
mod differential_tests {
    use super::*;
    use std::path::PathBuf;

    const CHILD: &str = "process::owned_job::differential_tests::inert_child";
    const OWNER: &str = "process::owned_job::differential_tests::unknown_owner_child";
    const ROOT: &str = "MUSEBENCH_C20_TEST_ROOT";
    const CASE: &str = "MUSEBENCH_C20_TEST_CASE";

    #[test]
    fn inert_child() {}

    fn child(test: &str) -> Child {
        Command::new(std::env::current_exe().unwrap())
            .args(["--exact", test])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap()
    }

    struct FixtureJob(RawJob);
    impl Drop for FixtureJob {
        fn drop(&mut self) {
            let _ = self.0.helper.kill();
            let _ = self.0.helper.wait();
        }
    }
    fn job(capacity: usize) -> (SyncSender<Wire>, FixtureJob) {
        let (tx, rx) = mpsc::sync_channel(capacity);
        let mut job = RawJob::new(child(CHILD), rx);
        job.failed = false;
        (tx, FixtureJob(job))
    }
    fn push(tx: &SyncSender<Wire>, value: Value) {
        assert!(tx.try_send(Wire::Event(value)).is_ok());
    }
    fn consume(job: &mut RawJob) -> Result<Option<Vec<u8>>, ProcessError> {
        job.consume(Duration::from_secs(1))
            .map(|v| v.map(SensitiveBytes::into_inner))
    }
    fn ready() -> Value {
        json!({"kind":"ready","pid":123,"jobAssigned":true})
    }
    fn root_exit() -> Value {
        json!({"kind":"rootExit","exitCode":0})
    }
    fn cleanup() -> Value {
        json!({"kind":"cleanup","confirmed":true,"activeProcesses":0,"reason":"rootExit"})
    }

    #[test]
    fn actual_consumer_rejects_invalid_order_fields_and_data_with_sticky_failure() {
        let cases: Vec<Vec<Value>> = vec![
            vec![ready(), ready()],
            vec![json!({"kind":"stdout","data":"eA=="})],
            vec![root_exit()],
            vec![ready(), root_exit(), root_exit()],
            vec![ready(), root_exit(), cleanup(), ready()],
            vec![
                ready(),
                root_exit(),
                cleanup(),
                json!({"kind":"stdout","data":"eA=="}),
            ],
            vec![ready(), root_exit(), cleanup(), root_exit()],
            vec![ready(), root_exit(), cleanup(), cleanup()],
            vec![json!({"kind":"ready","pid":123})],
            vec![json!({"kind":"ready","pid":123,"jobAssigned":true,"extra":1})],
            vec![json!({"kind":"ready","pid":"123","jobAssigned":true})],
            vec![ready(), json!({"kind":"stdout","data":"bad!"})],
            vec![
                ready(),
                json!({"kind":"cleanup","confirmed":true,"activeProcesses":0,"reason":"rootExit"}),
            ],
            vec![
                ready(),
                root_exit(),
                json!({"kind":"cleanup","confirmed":true,"activeProcesses":1,"reason":"rootExit"}),
            ],
        ];
        for sequence in cases {
            let (tx, mut fixture) = job(8);
            let last = sequence.len() - 1;
            for (index, event) in sequence.into_iter().enumerate() {
                push(&tx, event);
                let result = consume(&mut fixture.0);
                if index == last {
                    assert_eq!(result, Err(ProcessError::Disconnected));
                    assert!(fixture.0.failed);
                } else {
                    assert!(result.is_ok());
                    assert!(!fixture.0.failed);
                }
            }
        }
    }

    #[test]
    fn actual_consumer_preserves_valid_event_sequence() {
        let (tx, mut fixture) = job(1);
        push(&tx, ready());
        assert!(consume(&mut fixture.0).unwrap().is_none());
        push(&tx, json!({"kind":"stdout","data":"eA=="}));
        assert_eq!(consume(&mut fixture.0).unwrap(), Some(b"x".to_vec()));
        push(&tx, root_exit());
        assert!(consume(&mut fixture.0).unwrap().is_none());
        push(&tx, cleanup());
        assert!(consume(&mut fixture.0).unwrap().is_none());
        assert_eq!(fixture.0.root_exit, Some(0));
        assert_eq!(fixture.0.terminal, Some((true, 0, "rootExit".into())));
        assert!(!fixture.0.failed);
    }

    #[test]
    fn diagnostic_reader_accepts_only_clean_empty_eof() {
        assert!(discard_diagnostic(&b""[..]));
        assert!(!discard_diagnostic(&b"x"[..]));
        struct Broken;
        impl Read for Broken {
            fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
                Err(std::io::Error::other("injected read failure"))
            }
        }
        assert!(!discard_diagnostic(Broken));
    }
    #[test]
    fn actual_consumer_enforces_cumulative_stderr_limit() {
        let (tx, mut fixture) = job(1);
        push(&tx, ready());
        assert!(consume(&mut fixture.0).unwrap().is_none());
        let block = STANDARD.encode(vec![b'x'; 8192]);
        for _ in 0..8 {
            push(&tx, json!({"kind":"stderr","data":&block}));
            assert!(consume(&mut fixture.0).unwrap().is_none());
        }
        assert_eq!(fixture.0.stderr_bytes, 65536);
        assert!(!fixture.0.failed);
        push(&tx, json!({"kind":"stderr","data":"eA=="}));
        assert_eq!(consume(&mut fixture.0), Err(ProcessError::Disconnected));
        assert!(fixture.0.failed);
    }

    #[test]
    fn actual_consumer_distinguishes_timeout_disconnect_and_saturation() {
        let (tx, mut fixture) = job(1);
        assert!(fixture.0.consume(Duration::ZERO).unwrap().is_none());
        assert!(!fixture.0.eof);
        drop(tx);
        assert!(consume(&mut fixture.0).unwrap().is_none());
        assert!(fixture.0.eof);
        assert!(!fixture.0.failed);

        let (tx, mut fixture) = job(1);
        read_outer(
            b"{\"kind\":\"ready\",\"pid\":123,\"jobAssigned\":true}\n{}\n".as_slice(),
            tx,
        );
        assert!(consume(&mut fixture.0).unwrap().is_none());
        assert_eq!(fixture.0.root_pid, Some(123));
        assert!(consume(&mut fixture.0).unwrap().is_none());
        assert!(fixture.0.eof);
        assert!(fixture.0.terminal.is_none());
    }

    fn root_from_env() -> Option<PathBuf> {
        std::env::var_os(ROOT).map(PathBuf::from)
    }

    #[test]
    fn unknown_cleanup_retains_original_lease_and_records_in_bounded_owner() {
        if root_from_env().is_some() {
            return;
        }
        for case in [
            "eof-before-ready",
            "eof-after-ready",
            "unconfirmed",
            "bad-frame",
            "helper-mismatch",
            "reason-mismatch",
            "timeout",
            "diagnostic",
            "saturated",
        ] {
            let root = std::env::temp_dir().join(format!(
                "mb-c20-{}-{}-{}",
                std::process::id(),
                case,
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            println!("C20_FIXTURE case={case} path={}", root.display());
            fs::create_dir_all(root.join("profiles/run")).unwrap();
            fs::write(root.join(".musebench-rust-pilot-fixture.json"),
                r#"{"schemaVersion":1,"purpose":"MuseBench disposable Rust migration fixture","seed":20261105}"#).unwrap();
            let mut owner = Command::new(std::env::current_exe().unwrap())
                .args(["--exact", OWNER])
                .env(ROOT, &root)
                .env(CASE, case)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap();
            let deadline = Instant::now() + Duration::from_secs(20);
            let status = loop {
                if let Some(status) = owner.try_wait().unwrap() {
                    break status;
                }
                if Instant::now() >= deadline {
                    let _ = owner.kill();
                    let _ = owner.wait();
                    panic!("owner timed out, fixture preserved: {}", root.display());
                }
                thread::sleep(Duration::from_millis(20));
            };
            assert!(
                status.success(),
                "owner failed for {case}, fixture preserved: {}",
                root.display()
            );
            let data = root.join("profiles/run");
            assert!(data.join(".rust-profile-owner.json").exists());
            let reopened = PilotProfile::open(&root, &data).unwrap();
            drop(reopened);
            // Root retains every fixture until its independently supervised Job is empty.
        }
    }

    #[test]
    fn unknown_owner_child() {
        let Some(root) = root_from_env() else {
            return;
        };
        let case = std::env::var(CASE).unwrap();
        let data = root.join("profiles/run");
        let profile = Arc::new(PilotProfile::open(&root, &data).unwrap());
        let record = data.join(".rust-profile-owner.json");
        fs::write(&record, b"retained-owner-record").unwrap();
        let (tx, rx) = mpsc::sync_channel(1);
        let mut raw = RawJob::new(child(CHILD), rx);
        raw.failed = false;
        let mut host = OwnedHost {
            profile: profile.clone(),
            generation: "c20".into(),
            capability: "c20".into(),
            transport: super::HostTransport::Direct(raw),
            cleanup: None,
            cleanup_failure: None,
            replacement_fenced: false,
        };
        let job = host.transport.direct_mut().expect("direct fixture");
        match case.as_str() {
            "eof-before-ready" => {}
            "eof-after-ready" => job.root_pid = Some(123),
            "unconfirmed" => {
                job.root_pid = Some(123);
                job.root_exit = Some(0);
                job.terminal = Some((false, 0, "rootExit".into()));
            }
            "bad-frame" => {
                assert!(tx.try_send(Wire::Bad).is_ok());
            }
            "helper-mismatch" => {
                job.root_pid = Some(123);
                job.root_exit = Some(1);
                job.terminal = Some((true, 0, "rootExit".into()));
            }
            "reason-mismatch" => {
                job.root_pid = Some(123);
                job.root_exit = Some(0);
                job.terminal = Some((true, 0, "stop".into()));
            }
            "diagnostic" => {
                job.root_pid = Some(123);
                job.root_exit = Some(0);
                job.terminal = Some((true, 0, "rootExit".into()));
                job.helper_stderr = Some(thread::spawn(|| false));
            }
            "saturated" => {
                read_outer(
                    b"{\"kind\":\"ready\",\"pid\":123,\"jobAssigned\":true}\n{}\n".as_slice(),
                    tx.clone(),
                );
            }
            "timeout" => {}
            _ => panic!("unknown case"),
        }
        let result = if case == "timeout" {
            let result = host.confirm_exit(Duration::ZERO);
            drop(tx);
            result
        } else {
            drop(tx);
            host.confirm_exit(Duration::from_secs(5))
        };
        assert_eq!(result.unwrap_err(), ProcessError::CleanupUnknown);
        assert!(!host.cleanup_confirmed());
        let diagnostic = host
            .cleanup_failure_diagnostic()
            .expect("first cleanup refusal");
        match case.as_str() {
            "timeout" => {
                assert!(matches!(diagnostic.stage, CleanupFailureStage::Deadline));
                assert!(host.transport.state().failed);
                assert!(!diagnostic.eof);
            }
            "helper-mismatch" | "reason-mismatch" | "diagnostic" => {
                assert!(matches!(
                    diagnostic.stage,
                    CleanupFailureStage::OuterOrExitMismatch
                ));
                assert_eq!(diagnostic.helper_exit, Some(0));
                assert_eq!(diagnostic.terminal_confirmed, Some(true));
                assert_eq!(diagnostic.terminal_active, Some(0));
                assert!(diagnostic.eof);
                if case == "helper-mismatch" {
                    assert_eq!(diagnostic.root_exit, Some(1));
                }
                if case == "reason-mismatch" {
                    assert_eq!(diagnostic.terminal_reason, Some("stop"));
                }
                if case == "diagnostic" {
                    assert!(diagnostic.failed);
                }
            }
            _ => {
                assert!(matches!(
                    diagnostic.stage,
                    CleanupFailureStage::TerminalUnconfirmed
                ));
                assert_eq!(diagnostic.helper_exit, Some(0));
                assert!(diagnostic.eof);
                if case == "bad-frame" {
                    assert!(diagnostic.failed);
                    assert!(host.transport.state().root_pid.is_none());
                    assert!(diagnostic.terminal_confirmed.is_none());
                }
                if case == "unconfirmed" {
                    assert_eq!(diagnostic.terminal_confirmed, Some(false));
                }
                if case == "eof-before-ready" {
                    assert!(host.transport.state().root_pid.is_none());
                }
                if case == "eof-after-ready" || case == "saturated" {
                    assert_eq!(host.transport.state().root_pid, Some(123));
                    assert!(diagnostic.terminal_confirmed.is_none());
                }
            }
        }
        drop(host);
        drop(profile);
        assert_eq!(fs::read(&record).unwrap(), b"retained-owner-record");
        assert!(PilotProfile::open(&root, &data).is_err());
    }
}

// Tests-first private-byte parser seam. The real parser must validate the raw
// line before serde_json::Value loses order, duplicate keys and lexical form.
#[cfg(test)]
fn validate_root_offer_for_test(line: &[u8], challenge: &str) -> Result<(), ProcessError> {
    parse_root_offer(line, challenge).map(|_| ())
}

#[cfg(test)]
mod root_identity_wire_tests {
    use super::*;

    #[test]
    fn root_offer_requires_original_canonical_bytes_and_exact_challenge() {
        let challenge = "a".repeat(64);
        let frame = format!("{{\"kind\":\"rootIdentityOffer\",\"version\":1,\"challenge\":\"{challenge}\",\"pid\":123,\"handle\":\"0000000000000123\"}}\n");
        assert!(frame.len() <= 256);
        assert!(validate_root_offer_for_test(frame.as_bytes(), &challenge).is_ok());
        let invalid = [
            frame.replace("\"version\":1", "\"version\":1,\"version\":1"),
            frame.replace("{\"kind\"", "{ \"kind\""),
            frame.replace("\"pid\":123", "\"pid\":0123"),
            frame.replace("0000000000000123", "000000000000012A"),
            frame.replace("0000000000000123", "0000000000000000"),
            frame.replace("\"version\":1", "\"version\":1,\"extra\":0"),
            frame.replace(&challenge, &"b".repeat(64)),
            frame.trim_end().to_owned(),
            format!("{frame}x"),
        ];
        for value in invalid {
            assert!(validate_root_offer_for_test(value.as_bytes(), &challenge).is_err());
        }
    }
    #[cfg(windows)]
    #[test]
    fn accepted_requires_fresh_ack_token_and_exact_original_bytes() {
        let challenge = "a".repeat(64);
        let token = "b".repeat(64);
        let frame=format!("{{\"kind\":\"rootIdentityAccepted\",\"version\":1,\"challenge\":\"{challenge}\",\"ackToken\":\"{token}\",\"pid\":123,\"jobAssigned\":true}}\n");
        assert!(parse_root_accepted(frame.as_bytes(), &challenge, &token, 123).is_ok());
        let old=format!("{{\"kind\":\"rootIdentityAccepted\",\"version\":1,\"challenge\":\"{challenge}\",\"pid\":123,\"jobAssigned\":true}}\n");
        assert!(parse_root_accepted(old.as_bytes(), &challenge, &token, 123).is_err());
        assert!(parse_root_accepted(
            frame.replace(&token, &challenge).as_bytes(),
            &challenge,
            &token,
            123
        )
        .is_err());
        assert!(parse_root_accepted(frame.as_bytes(), &challenge, &"c".repeat(64), 123).is_err());
        assert!(parse_root_accepted(
            frame
                .replace("\"pid\":123", "\"pid\":123,\"pid\":123")
                .as_bytes(),
            &challenge,
            &token,
            123
        )
        .is_err());
        assert!(parse_root_accepted(
            frame.replace("{\"kind\"", "{ \"kind\"").as_bytes(),
            &challenge,
            &token,
            123
        )
        .is_err());
    }
}

#[cfg(any(test, windows))]
pub(in crate::process) fn parse_root_offer(line: &[u8], challenge: &str) -> Result<(u32, u64), ProcessError> {
    let fail = || ProcessError::Disconnected;
    if line.len() > 256
        || challenge.len() != 64
        || !challenge
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err(fail());
    }
    let text = std::str::from_utf8(line).map_err(|_| fail())?;
    let prefix = format!(
        "{{\"kind\":\"rootIdentityOffer\",\"version\":1,\"challenge\":\"{challenge}\",\"pid\":"
    );
    let rest = text.strip_prefix(&prefix).ok_or_else(fail)?;
    let (pid, handle) = rest.split_once(",\"handle\":\"").ok_or_else(fail)?;
    if pid.is_empty() || pid.starts_with('0') || !pid.bytes().all(|b| b.is_ascii_digit()) {
        return Err(fail());
    }
    let pid: u32 = pid.parse().map_err(|_| fail())?;
    let handle = handle.strip_suffix("\"}\n").ok_or_else(fail)?;
    if handle.len() != 16
        || !handle
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err(fail());
    }
    let handle = u64::from_str_radix(handle, 16).map_err(|_| fail())?;
    if pid == 0 || handle == 0 || handle > isize::MAX as u64 {
        return Err(fail());
    }
    Ok((pid, handle))
}
#[cfg(windows)]
pub(in crate::process) fn parse_root_accepted(
    line: &[u8],
    challenge: &str,
    token: &str,
    pid: u32,
) -> Result<(), ProcessError> {
    let expected = zeroize::Zeroizing::new(format!("{{\"kind\":\"rootIdentityAccepted\",\"version\":1,\"challenge\":\"{challenge}\",\"ackToken\":\"{token}\",\"pid\":{pid},\"jobAssigned\":true}}\n"));
    if line.len() <= 256 && line == expected.as_bytes() {
        Ok(())
    } else {
        Err(ProcessError::Disconnected)
    }
}
#[cfg(windows)]
mod root_handoff {
    use super::*;
    use std::sync::Arc;
    use std::{
        ffi::c_void,
        os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
        sync::atomic::{AtomicBool, Ordering},
    };
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcess() -> *mut c_void;
        fn GetCurrentThread() -> *mut c_void;
        fn DuplicateHandle(
            source: *mut c_void,
            handle: *mut c_void,
            target: *mut c_void,
            duplicate: *mut *mut c_void,
            access: u32,
            inherit: i32,
            options: u32,
        ) -> i32;
        fn GetProcessId(handle: *mut c_void) -> u32;
        fn GetProcessTimes(
            handle: *mut c_void,
            create: *mut u64,
            exit: *mut u64,
            kernel: *mut u64,
            user: *mut u64,
        ) -> i32;
        fn WaitForSingleObject(handle: *mut c_void, timeout: u32) -> u32;
        fn CancelIoEx(handle: *mut c_void, overlapped: *mut c_void) -> i32;
    }
    pub(super) struct RootIdentity {
        handle: OwnedHandle,
        pid: u32,
        created: u64,
    }
    impl RootIdentity {
        fn inspect(handle: &OwnedHandle, expected: u32) -> Result<u64, ProcessError> {
            let raw = handle.as_raw_handle();
            let (mut create, mut exit, mut kernel, mut user) = (0, 0, 0, 0);
            // SAFETY: handle is retained throughout all non-mutating observations.
            unsafe {
                if GetProcessId(raw) != expected {eprintln!("ordinary-handoff: root-pid-mismatch");return Err(ProcessError::Disconnected);}
                let wait=WaitForSingleObject(raw,0);if wait!=258{eprintln!("ordinary-handoff: root-wait={}",wait);return Err(ProcessError::Disconnected);}
                if GetProcessTimes(raw,&mut create,&mut exit,&mut kernel,&mut user)==0{eprintln!("ordinary-handoff: root-times-failed win32_error={:?}",std::io::Error::last_os_error().raw_os_error());return Err(ProcessError::Disconnected);}
                if create==0{eprintln!("ordinary-handoff: root-creation-unavailable");return Err(ProcessError::Disconnected);}
            }
            Ok(create)
        }
        pub(super) fn snapshot(&self, helper: &Child) -> Result<(u32, u64), ProcessError> {
            // SAFETY: Child owns this process handle while this method borrows it.
            let wait=unsafe { WaitForSingleObject(helper.as_raw_handle(), 0) };
            if wait != 258 { eprintln!("ordinary-handoff: helper-wait={}",wait); return Err(ProcessError::Disconnected); }
            if Self::inspect(&self.handle, self.pid)? != self.created { eprintln!("ordinary-handoff: root-creation-mismatch"); return Err(ProcessError::Disconnected); }
            Ok((self.pid, self.created))
        }
        fn duplicate(helper: &Child, pid: u32, source: u64) -> Result<Self, ProcessError> {
            if std::mem::size_of::<usize>() != 8 {
                return Err(ProcessError::Disconnected);
            }
            let mut duplicate = std::ptr::null_mut();
            // SAFETY: the source is a handle value in the retained helper's table.
            // Only the trusted opt-in helper can emit it while pinning its slot.
            let ok = unsafe {
                DuplicateHandle(
                    helper.as_raw_handle(),
                    source as usize as *mut c_void,
                    GetCurrentProcess(),
                    &mut duplicate,
                    0x00101000,
                    0,
                    0,
                )
            };
            if ok == 0 || duplicate.is_null() {
                let code=if ok==0{std::io::Error::last_os_error().raw_os_error()}else{None};
                eprintln!("ordinary-handoff: root-duplicate-failed win32_error={:?}",code);
                return Err(ProcessError::Disconnected);
            }
            // SAFETY: successful DuplicateHandle returned the uniquely owned handle.
            let handle = unsafe { OwnedHandle::from_raw_handle(duplicate) };
            let created = Self::inspect(&handle, pid)?;
            let identity = Self {
                handle,
                pid,
                created,
            };
            identity.snapshot(helper)?;
            Ok(identity)
        }
    }
    enum WriterEvent {
        Ready(OwnedHandle),
        Written,
        Finished,
        Failed,
    }
    struct Writer {
        tx: Option<SyncSender<SensitiveBytes>>,
        input: Option<Arc<ChildStdin>>,
        events: Receiver<WriterEvent>,
        thread: Option<thread::JoinHandle<()>>,
        os_thread: Option<OwnedHandle>,
        cancelled: Arc<AtomicBool>,
        unjoined: Arc<AtomicBool>,
    }
    impl Writer {
        fn start(
            input: ChildStdin,
            deadline: Instant,
            unjoined: Arc<AtomicBool>,
        ) -> Result<Self, ProcessError> {
            let input = Arc::new(input);
            let worker_input = input.clone();
            let (tx, rx) = mpsc::sync_channel::<SensitiveBytes>(1);
            let (events_tx, events) = mpsc::channel();
            let cancelled = Arc::new(AtomicBool::new(false));
            let worker_cancel = cancelled.clone();
            #[cfg(test)]
            let test_stall = launch_guard_tests::take_fault(launch_guard_tests::Fault::WriterUnjoined);
            #[cfg(not(test))]
            let test_stall = false;
            let worker = thread::Builder::new()
                .spawn(move || {
                    let mut duplicate = std::ptr::null_mut();
                    // SAFETY: duplicate this worker's pseudo thread handle as a real handle.
                    let ok = unsafe {
                        DuplicateHandle(
                            GetCurrentProcess(),
                            GetCurrentThread(),
                            GetCurrentProcess(),
                            &mut duplicate,
                            0,
                            0,
                            2,
                        )
                    };
                    if ok == 0 || duplicate.is_null() {
                        let _ = events_tx.send(WriterEvent::Failed);
                        return;
                    }
                    // SAFETY: successful DuplicateHandle owns this thread reference.
                    let handle = unsafe { OwnedHandle::from_raw_handle(duplicate) };
                    if events_tx.send(WriterEvent::Ready(handle)).is_err() {
                        return;
                    }
                    // Test-only unjoined case: keep the exact worker alive longer
                    // than cancellation's bounded join after cancellation is set.
                    if test_stall {
                        while !worker_cancel.load(Ordering::Acquire) {
                            thread::sleep(Duration::from_millis(10));
                        }
                        #[cfg(test)]
                        launch_guard_tests::await_writer_release();
                    }
                    let mut input = &*worker_input;
                    while let Ok(bytes) = rx.recv() {
                        if worker_cancel.load(Ordering::Acquire) {
                            break;
                        }
                        if input
                            .write_all(&bytes.0)
                            .and_then(|_| input.flush())
                            .is_err()
                        {
                            let _ = events_tx.send(WriterEvent::Failed);
                            return;
                        }
                        if events_tx.send(WriterEvent::Written).is_err() {
                            return;
                        }
                    }
                    let _ = events_tx.send(WriterEvent::Finished);
                })
                .map_err(|_| ProcessError::CleanupUnknown)?;
            let os_thread =
                match events.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                    Ok(WriterEvent::Ready(handle)) => handle,
                    _ => {
                        cancelled.store(true, Ordering::Release);
                        drop(tx);
                        unjoined.store(true, Ordering::Release);
                        std::mem::forget(worker);
                        return Err(ProcessError::CleanupUnknown);
                    }
                };
            Ok(Self {
                tx: Some(tx),
                input: Some(input),
                events,
                thread: Some(worker),
                os_thread: Some(os_thread),
                cancelled,
                unjoined,
            })
        }
        fn write(&mut self, bytes: SensitiveBytes, deadline: Instant) -> Result<(), ProcessError> {
            if Instant::now() >= deadline {
                return Err(ProcessError::CleanupUnknown);
            }
            self.tx
                .as_ref()
                .ok_or(ProcessError::CleanupUnknown)?
                .try_send(bytes)
                .map_err(|_| ProcessError::CleanupUnknown)?;
            match self
                .events
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            {
                Ok(WriterEvent::Written) if Instant::now() < deadline => Ok(()),
                _ => Err(ProcessError::CleanupUnknown),
            }
        }
        fn finish(mut self, deadline: Instant) -> Result<ChildStdin, ProcessError> {
            drop(self.tx.take());
            match self
                .events
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            {
                Ok(WriterEvent::Finished) => {
                    while self
                        .thread
                        .as_ref()
                        .is_some_and(|worker| !worker.is_finished())
                        && Instant::now() < deadline
                    {
                        thread::sleep(Duration::from_millis(1));
                    }
                    if self
                        .thread
                        .as_ref()
                        .is_some_and(|worker| !worker.is_finished())
                    {
                        self.cancel();
                        return Err(ProcessError::CleanupUnknown);
                    }
                    if let Some(worker) = self.thread.take() {
                        worker.join().map_err(|_| ProcessError::CleanupUnknown)?;
                    }
                    Arc::try_unwrap(self.input.take().ok_or(ProcessError::CleanupUnknown)?)
                        .map_err(|_| ProcessError::CleanupUnknown)
                }
                _ => {
                    self.cancel();
                    Err(ProcessError::CleanupUnknown)
                }
            }
        }
        fn cancel(&mut self) {
            self.cancelled.store(true, Ordering::Release);
            drop(self.tx.take());
            let deadline = Instant::now() + Duration::from_secs(1);
            while self.thread.as_ref().is_some_and(|t| !t.is_finished())
                && Instant::now() < deadline
            {
                // SAFETY: this is the exact retained ChildStdin handle used by
                // the worker; this Arc keeps the slot alive throughout the call.
                // Cancellation is only a request: joining below is the proof.
                if let Some(input) = self.input.as_ref() {
                    unsafe {
                        CancelIoEx(input.as_raw_handle(), std::ptr::null_mut());
                    }
                }
                thread::sleep(Duration::from_millis(10));
            }
            if self.thread.as_ref().is_some_and(|t| t.is_finished()) {
                if let Some(thread) = self.thread.take() {
                    let _ = thread.join();
                }
            }
            if self.thread.is_some() {
                // The launcher leaks its entire owner on this condition. Keep the
                // worker and its cancellation handle alive as well.
                self.unjoined.store(true, Ordering::Release);
                if let Some(thread) = self.thread.take() {
                    std::mem::forget(thread);
                }
                if let Some(handle) = self.os_thread.take() {
                    #[cfg(test)]
                    launch_guard_tests::record_leaked_writer(handle.as_raw_handle());
                    std::mem::forget(handle);
                }
            }
        }
    }
    impl Drop for Writer {
        fn drop(&mut self) {
            if self.thread.is_some() {
                self.cancel();
            }
        }
    }

    fn private_handoff_event(event: Result<Wire,mpsc::RecvTimeoutError>) -> Result<SensitiveBytes,ProcessError> {
        match event {
            Ok(mut wire)=>match &mut wire {
                Wire::Private(bytes)=>Ok(SensitiveBytes(std::mem::take(&mut bytes.0))),
                Wire::Event(value)=>{
                    let kind=match value.get("kind").and_then(Value::as_str){Some("error")=>"helper-error",Some("notStarted")=>"not-started",Some("rootExit")=>"root-exit",Some("cleanup")=>"cleanup",Some("stdout")=>"stdout",Some("stderr")=>"stderr",_=>"other"};
                    let code=if kind=="helper-error" {value.get("win32Error").and_then(Value::as_i64)}else{None};
                    eprintln!("ordinary-handoff: unexpected-event={} win32_error={:?}",kind,code);Err(ProcessError::CleanupUnknown)
                },
                Wire::Eof=>{eprintln!("ordinary-handoff: unexpected-eof");Err(ProcessError::CleanupUnknown)},
                Wire::Bad=>{eprintln!("ordinary-handoff: malformed-helper-output");Err(ProcessError::CleanupUnknown)},
            },
            Err(mpsc::RecvTimeoutError::Timeout)=>{eprintln!("ordinary-handoff: private-wait-timeout");Err(ProcessError::CleanupUnknown)},
            Err(mpsc::RecvTimeoutError::Disconnected)=>{eprintln!("ordinary-handoff: private-channel-disconnected");Err(ProcessError::CleanupUnknown)},
        }
    }
    // Phase reflects the last actual operation, including failures from `?`.
    struct HandoffDiagnostic { started: Instant, deadline: Instant, phase: &'static str, complete: bool }
    impl Drop for HandoffDiagnostic { fn drop(&mut self) { if !self.complete { eprintln!("ordinary-handoff: phase={} elapsed_ms={} deadline_expired={}",self.phase,self.started.elapsed().as_millis(),Instant::now()>=self.deadline); } } }
    impl RawJob {
        // Sends through the original helper with the same bounded/cancellable writer.
        pub(in crate::process) fn write_owned_frame(&mut self, frame: &[u8], deadline: Instant) -> Result<(), ProcessError> {
            if frame.len() > 1024 * 1024 + 4 || self.failed { return Err(ProcessError::Disconnected); }
            let input = self.input.take().ok_or(ProcessError::CleanupUnknown)?;
            let mut writer = Writer::start(input, deadline, self.identity_writer_unjoined.clone())?;
            for part in frame.chunks(8192) {
                let encoded = SensitiveBytes(STANDARD.encode(part).into_bytes());
                let control = StdinControl { action: "stdin", data: std::str::from_utf8(&encoded.0).map_err(|_| ProcessError::Disconnected)? };
                let mut bytes = SensitiveBytes(serde_json::to_vec(&control).map_err(|_| ProcessError::Disconnected)?);
                bytes.0.push(b'\n');
                writer.write(bytes, deadline)?;
                thread::sleep(Duration::from_millis(10));
            }
            self.input = Some(writer.finish(deadline)?);
            Ok(())
        }
        pub(in crate::process) fn identity_snapshot(&self) -> Result<(u32, u64), ProcessError> {
            if self.failed {
                return Err(ProcessError::Disconnected);
            }
            self.root_identity
                .as_ref()
                .ok_or(ProcessError::Disconnected)?
                .snapshot(&self.helper)
        }
        pub(in crate::process) fn retain_live_handles(&self) -> Result<[OwnedHandle;2], ProcessError> {
            use std::os::windows::io::AsHandle;
            self.identity_snapshot()?;
            let root=self.root_identity.as_ref().ok_or(ProcessError::Disconnected)?;
            Ok([self.helper.as_handle().try_clone_to_owned().map_err(|_|ProcessError::Disconnected)?,
                root.handle.try_clone().map_err(|_|ProcessError::Disconnected)?])
        }
        #[cfg(test)]
        pub(in crate::process) fn establish_identity(&mut self, deadline: Instant, profile: &PilotProfile) -> Result<(), ProcessError> {
            self.establish_identity_with(deadline, || profile.revalidate_owned_paths().map_err(|_| ProcessError::CleanupUnknown))
        }
        pub(in crate::process) fn establish_identity_with(
            &mut self,
            deadline: Instant,
            revalidate: impl Fn() -> Result<(), ProcessError>,
        ) -> Result<(), ProcessError> {
            let mut diagnostic=HandoffDiagnostic{started:Instant::now(),deadline,phase:"entropy",complete:false};
            let mut random = [0u8; 32];
            getrandom::fill(&mut random).map_err(|_| ProcessError::Rejected)?;
            let challenge = random
                .iter()
                .map(|v| format!("{v:02x}"))
                .collect::<String>();
            random.zeroize();
            diagnostic.phase="writer-begin";
            let input = self.input.take().ok_or(ProcessError::CleanupUnknown)?;
            let mut writer = Writer::start(input, deadline, self.identity_writer_unjoined.clone())?;
            let begin=SensitiveBytes(format!("{{\"action\":\"rootIdentityBegin\",\"version\":1,\"challenge\":\"{challenge}\"}}\n").into_bytes());
            writer.write(begin, deadline)?;
            diagnostic.phase="read-offer";
            let offer=private_handoff_event(self.events.recv_timeout(deadline.saturating_duration_since(Instant::now())))?;
            if Instant::now() >= deadline {
                return Err(ProcessError::CleanupUnknown);
            }
            diagnostic.phase="parse-offer";
            let (pid, handle) = parse_root_offer(&offer.0, &challenge)?;
            diagnostic.phase="duplicate-root";
            let identity = RootIdentity::duplicate(&self.helper, pid, handle)?;
            diagnostic.phase="validate-roots-before-ack";
            revalidate()?;
            let mut token_bytes = zeroize::Zeroizing::new([0u8; 32]);
            let mut token = zeroize::Zeroizing::new(String::with_capacity(64));
            const HEX: &[u8; 16] = b"0123456789abcdef";
            for _ in 0..2 {
                getrandom::fill(&mut *token_bytes).map_err(|_| ProcessError::Rejected)?;
                token.zeroize();
                for byte in token_bytes.iter() {
                    token.push(HEX[(byte >> 4) as usize] as char);
                    token.push(HEX[(byte & 15) as usize] as char);
                }
                if *token != challenge {
                    break;
                }
            }
            if *token == challenge {
                return Err(ProcessError::Rejected);
            }
            diagnostic.phase="send-ack";
            let ack=SensitiveBytes(format!("{{\"action\":\"rootIdentityAck\",\"version\":1,\"challenge\":\"{challenge}\",\"ackToken\":\"{}\"}}\n", *token).into_bytes());
            writer.write(ack, deadline)?;
            diagnostic.phase="read-accepted";
            let accepted=private_handoff_event(self.events.recv_timeout(deadline.saturating_duration_since(Instant::now())))?;
            if Instant::now() >= deadline {
                return Err(ProcessError::CleanupUnknown);
            }
            diagnostic.phase="parse-accepted";
            parse_root_accepted(&accepted.0, &challenge, &token, pid)?;
            token.zeroize();
            diagnostic.phase="snapshot-root-after-ack";
            identity.snapshot(&self.helper)?;
            revalidate()?;
            diagnostic.phase="writer-finish";
            self.input = Some(writer.finish(deadline)?);
            if Instant::now() >= deadline {
                return Err(ProcessError::CleanupUnknown);
            }
            self.root_pid = Some(pid);
            self.root_identity = Some(identity);
            diagnostic.complete=true;
            Ok(())
        }
    }
    #[cfg(test)]
    mod fault_tests {
        use super::*;
        use std::os::windows::process::CommandExt;

        struct OwnedChild(Child);
        impl Drop for OwnedChild {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }

        #[test]
        fn actual_sync_pipe_cancel_joins_without_killing_child() {
            use std::io::Write;
            #[link(name = "kernel32")]
            unsafe extern "system" {
                fn CancelSynchronousIo(handle: *mut c_void) -> i32;
            }
            let node =
                PathBuf::from(std::env::var_os("MUSEBENCH_LG_NODE").expect("pinned Node path"));
            assert!(node.is_absolute());
            assert_eq!(
                format!("{:x}", Sha256::digest(fs::read(&node).unwrap())),
                "33b1bc1a8aca11fd5a4f2699e51019c63c0af30cf437701d07af69be7706771b"
            );
            let (reader, mut writer) = std::io::pipe().unwrap();
            let child = Command::new(node)
                .args(["-e", "setInterval(()=>{},1000)"])
                .stdin(Stdio::from(reader))
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .creation_flags(0x08000000)
                .spawn()
                .unwrap();
            let mut child = OwnedChild(child);
            let (ready_tx, ready_rx) = mpsc::sync_channel(1);
            let (done_tx, done_rx) = mpsc::sync_channel(1);
            let worker = thread::spawn(move || {
                let mut duplicate = std::ptr::null_mut();
                let ok = unsafe {
                    DuplicateHandle(
                        GetCurrentProcess(),
                        GetCurrentThread(),
                        GetCurrentProcess(),
                        &mut duplicate,
                        0,
                        0,
                        2,
                    )
                };
                assert_ne!(ok, 0);
                assert!(!duplicate.is_null());
                // SAFETY: successful DuplicateHandle returned an owned thread handle.
                let handle = unsafe { OwnedHandle::from_raw_handle(duplicate) };
                ready_tx.send(handle).unwrap();
                let result = writer.write_all(&vec![b'x'; 1024 * 1024]);
                let _ = done_tx.send(result);
            });
            let handle = ready_rx
                .recv_timeout(Duration::from_secs(3))
                .expect("worker setup");
            assert!(
                matches!(
                    done_rx.recv_timeout(Duration::from_millis(400)),
                    Err(mpsc::RecvTimeoutError::Timeout)
                ),
                "positive control requires an actual blocked write"
            );
            assert!(
                child.0.try_wait().unwrap().is_none(),
                "nonreading child must remain live"
            );
            let deadline = Instant::now() + Duration::from_secs(1);
            let mut accepted = false;
            let result = loop {
                // SAFETY: exact retained handle to the worker performing the write.
                if unsafe { CancelSynchronousIo(handle.as_raw_handle()) } != 0 {
                    accepted = true;
                }
                match done_rx.recv_timeout(Duration::from_millis(10)) {
                    Ok(result) => break Some(result),
                    Err(mpsc::RecvTimeoutError::Disconnected) => break None,
                    Err(mpsc::RecvTimeoutError::Timeout) if Instant::now() < deadline => {}
                    Err(mpsc::RecvTimeoutError::Timeout) => break None,
                }
            };
            let join_deadline = Instant::now() + Duration::from_secs(1);
            while !worker.is_finished() && Instant::now() < join_deadline {
                thread::sleep(Duration::from_millis(10));
            }
            let needed_teardown = !worker.is_finished();
            if needed_teardown {
                let _ = child.0.kill();
                let stop_deadline = Instant::now() + Duration::from_secs(1);
                while !worker.is_finished() && Instant::now() < stop_deadline {
                    thread::sleep(Duration::from_millis(10));
                }
            }
            assert!(
                worker.is_finished(),
                "worker remained unjoined after bounded teardown; inconclusive"
            );
            worker.join().unwrap();
            assert!(
                !needed_teardown,
                "worker did not join without child teardown; inconclusive"
            );
            assert!(accepted, "OS must acknowledge a cancellation request");
            assert!(
                matches!(result, Some(Err(_))),
                "blocked write must actually complete with error"
            );
            assert!(
                child.0.try_wait().unwrap().is_none(),
                "cancellation must not kill the child"
            );
        }
        #[test]
        fn real_blocked_pipe_write_is_cancelled_and_worker_joins() {
            let node =
                PathBuf::from(std::env::var_os("MUSEBENCH_LG_NODE").expect("pinned Node path"));
            assert!(node.is_absolute());
            let hash = format!("{:x}", Sha256::digest(fs::read(&node).unwrap()));
            assert_eq!(
                hash,
                "33b1bc1a8aca11fd5a4f2699e51019c63c0af30cf437701d07af69be7706771b"
            );
            let child = Command::new(node)
                .args(["-e", "setInterval(()=>{},1000)"])
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .creation_flags(0x08000000)
                .spawn()
                .unwrap();
            let mut child = OwnedChild(child);
            let input = child.0.stdin.take().unwrap();
            let unjoined = Arc::new(AtomicBool::new(false));
            let mut writer = Writer::start(
                input,
                Instant::now() + Duration::from_secs(3),
                unjoined.clone(),
            )
            .unwrap();
            let start = Instant::now();
            let result = writer.write(
                SensitiveBytes(vec![b'x'; 1024 * 1024]),
                start + Duration::from_millis(400),
            );
            assert!(
                result.is_err(),
                "non-reading child must block the real pipe write"
            );
            assert!(
                start.elapsed() >= Duration::from_millis(300),
                "must reach deadline, not fail setup"
            );
            drop(writer);
            assert!(
                !unjoined.load(Ordering::Acquire),
                "CancelIoEx must join the blocked worker"
            );
            assert!(
                child.0.try_wait().unwrap().is_none(),
                "worker cancellation must not kill the child"
            );
        }
    }
}

#[cfg(test)]
mod stopped_cleanup_tests {
    use super::*;

    fn terminal(reason: &str, root: u32) -> EventState {
        EventState { root_pid: Some(123), root_exit: Some(root), terminal: Some((true,0,reason.into())), eof: true, failed: false, stderr_bytes: 0 }
    }
    #[test]
    fn stopped_cleanup_accepts_only_matching_actual_terminal_evidence() {
        let receipt=terminal("ownerEof",130).fenced_cleanup_receipt(Some(130),true).unwrap();
        assert_eq!(receipt.reason,"ownerEof");
        assert_eq!(receipt.root_exit,Some(130));
        assert_eq!(receipt.helper_exit,130);
        assert!(!super::super::normal_exit(&receipt));
        assert!(terminal("rootExit",0).fenced_cleanup_receipt(Some(0),true).is_some());
        assert!(terminal("stop",130).fenced_cleanup_receipt(Some(130),true).is_some());
    }
    #[test]
    fn stopped_cleanup_rejects_missing_or_conflicting_evidence() {
        let good=terminal("ownerEof",130);
        assert!(good.fenced_cleanup_receipt(None,true).is_none());
        assert!(good.fenced_cleanup_receipt(Some(0),true).is_none());
        assert!(good.fenced_cleanup_receipt(Some(130),false).is_none());
        for variant in 0..7 {
            let mut state=good.clone();
            match variant {0=>state.eof=false,1=>state.failed=true,2=>state.root_pid=None,3=>state.root_exit=None,4=>state.terminal=None,5=>state.terminal=Some((false,0,"ownerEof".into())),_=>state.terminal=Some((true,1,"ownerEof".into()))}
            assert!(state.fenced_cleanup_receipt(Some(130),true).is_none(),"variant {variant}");
        }
        assert!(terminal("helperError",130).fenced_cleanup_receipt(Some(130),true).is_none());
    }
    #[test]
    fn stopped_cleanup_does_not_erase_malformed_wire_failure() {
        let mut state=terminal("ownerEof",130);
        assert!(state.consume_wire(Wire::Bad).is_err());
        assert!(state.fenced_cleanup_receipt(Some(130),true).is_none());
    }
}
