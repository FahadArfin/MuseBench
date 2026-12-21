//! A reviewed project check or preview owns exactly one supervised Node process tree.
use super::*;
#[path="direct_node_console.rs"]
mod direct_node_console;
use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::process) enum DirectNodeExit {
    Exited(u32),
    Stopped,
    TimedOut,
    Aborted,
    OutputLimit,
    NotStarted,
}

/// Opaque identity captured from the suspended, job-bound child. No process
/// handle or termination authority crosses the public preview interface.
#[derive(Clone)]
pub struct ViteProcess {
    pid: u32,
    handle: std::sync::Arc<OwnedHandle>,
}

impl ViteProcess {
    fn retain(pid: u32, process: &OwnedHandle) -> Option<Self> {
        let owner = Self { pid, handle: std::sync::Arc::new(process.try_clone().ok()?) };
        owner.running_pid()?;
        Some(owner)
    }

    pub fn running_pid(&self) -> Option<u32> {
        // SAFETY: the retained duplicate is live across both synchronous calls.
        // A terminated process or an inconclusive wait never proves ownership.
        let handle = self.handle.as_raw_handle();
        const WAIT_TIMEOUT: u32 = 258;
        let running = unsafe {
            GetProcessId(handle) == self.pid && WaitForSingleObject(handle, 0) == WAIT_TIMEOUT
        };
        (self.pid != 0 && running).then_some(self.pid)
    }
}

#[cfg(test)]
mod preview_identity_tests {
    use super::ViteProcess;
    use std::{
        io::Read,
        os::windows::{io::AsHandle, process::CommandExt},
        process::{Command, Stdio},
        time::{Duration, Instant},
    };

    #[test]
    fn vite_identity_waiting_fixture() {
        if std::env::var_os("MUSEBENCH_PREVIEW_IDENTITY_CHILD").is_some() {
            let _ = std::io::stdin().read(&mut [0u8; 1]);
        }
    }

    #[test]
    fn vite_identity_tracks_original_child_through_exit() {
        let mut child = Command::new(std::env::current_exe().unwrap())
            .arg("vite_identity_waiting_fixture")
            .env("MUSEBENCH_PREVIEW_IDENTITY_CHILD", "1")
            .creation_flags(0x0800_0000)
            .stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null())
            .spawn().unwrap();
        let pid = child.id();
        let process = child.as_handle().try_clone_to_owned().unwrap();
        assert!(ViteProcess::retain(std::process::id(), &process).is_none());
        let owner = ViteProcess::retain(pid, &process).unwrap();
        drop(process);
        assert_eq!(owner.running_pid(), Some(pid));
        drop(child.stdin.take());
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(status) = child.try_wait().unwrap() {
                assert!(status.success());
                break;
            }
            if Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                panic!("child fixture did not exit");
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        drop(child);
        assert_eq!(owner.running_pid(), None);
    }
}

enum DirectCommand<'a> {
    Check(&'a str),
    Vite { port: u16, started: &'a dyn Fn(ViteProcess) -> bool },
}

pub(super) struct GoalProbe<'a> {
    command: DirectCommand<'a>,
    pub(super) input: Option<&'a crate::process::ManagedTerminalInput>,
    pub(super) exit: Cell<Option<u32>>,
    pub(super) started: Cell<bool>,
    // Set by the owned launcher only when its exact root and entire Job have
    // been observed to exit after an error. Rejection alone is not this proof.
    pub(super) cleanup_proven: Cell<bool>,
    cancel: &'a AtomicBool,
    stopped: Cell<Option<DirectNodeExit>>,
    captured: RefCell<Zeroizing<Vec<u8>>>,
    tail: RefCell<Option<PipeReader>>,
    observed: &'a dyn Fn(&[u8]) -> bool,
    published: Cell<usize>,
    last_publication: Cell<Option<Instant>>,
}
impl PartialEq for GoalProbe<'_> {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self, other)
    }
}
impl GoalProbe<'_> {
    pub(super) fn arguments(&self) -> String {
        match &self.command {
            DirectCommand::Check(args) => (*args).to_owned(),
            DirectCommand::Vite { port, .. } => format!(
                "node_modules/vite/bin/vite.js --host 127.0.0.1 --port {port} --strictPort"
            ),
        }
    }
    pub(super) fn is_preview(&self) -> bool {
        matches!(&self.command, DirectCommand::Vite { .. })
    }
    // The child is still suspended and already belongs to the verified Job.
    // Only the owner can later establish that this PID owns the listener.
    pub(super) fn admit_preview(&self, pid: u32, process: &OwnedHandle) -> bool {
        let DirectCommand::Vite { started, .. } = &self.command else { return false; };
        !self.cancel.load(Ordering::Acquire)
            && ViteProcess::retain(pid, process).is_some_and(started)
    }
    pub(super) fn retain_pipe(&self, pipe: &PipeReader) -> Result<(), ProcessError> {
        *self.tail.borrow_mut() = Some(pipe.try_clone().map_err(|_| ProcessError::Rejected)?);
        Ok(())
    }
    fn finish_interrupted(self) -> Result<(DirectNodeExit, Zeroizing<Vec<u8>>), ProcessError> {
        let stop = self.stopped.get().ok_or(ProcessError::Rejected)?;
        let retain_aborted = !self.is_preview() && self.cleanup_proven.get();
        let mut captured = self.captured.into_inner();
        // run_probe has already observed this process and its whole Job exit.
        // Consume only bytes waiting in its retained pipe, within the original limit.
        let mut pipe = self.tail.into_inner().ok_or(ProcessError::Rejected)?;
        let captured_len = captured.len();
        if let Err(error) = drain(&mut pipe, &mut captured, crate::process::MANAGED_COMMAND_OUTPUT_BYTES) {
            captured.truncate(captured_len);
            return if retain_aborted { Ok((DirectNodeExit::Aborted, captured)) } else { Err(error) };
        }
        Ok((stop, captured))
    }
    pub(super) fn interrupted(&self, deadline: Instant) -> bool {
        if !self.started.get() {
            return self.cancel.load(Ordering::Acquire);
        }
        let cause = if self.cancel.load(Ordering::Acquire) {
            Some(DirectNodeExit::Stopped)
        } else if Instant::now() >= deadline {
            Some(DirectNodeExit::TimedOut)
        } else {
            None
        };
        if self.stopped.get().is_none() {
            self.stopped.set(cause);
        }
        self.stopped.get().is_some()
    }
    pub(super) fn capture(&self, bytes: &[u8]) -> Result<(), ProcessError> {
        let mut captured = self.captured.borrow_mut();
        let offset = captured.len();
        if let Some(new) = bytes.get(offset..) {
            captured.extend_from_slice(new);
        }
        if bytes.len() > self.published.get()
            && self
                .last_publication
                .get()
                .is_none_or(|at| at.elapsed() >= Duration::from_millis(300))
        {
            if !(self.observed)(bytes) {
                return Err(ProcessError::Rejected);
            }
            self.published.set(bytes.len());
            self.last_publication.set(Some(Instant::now()));
        }
        Ok(())
    }
}

pub(in crate::process) fn run_goal_check(
    image: &File,
    app: &Path,
    profile: &CliEnvironment,
    cwd: &Path,
    args: &str,
    input: Option<&crate::process::ManagedTerminalInput>,
    deadline: Instant,
    cancel: &AtomicBool,
    recheck: impl Fn() -> bool,
    observed: impl Fn(&[u8]) -> bool,
) -> Result<(DirectNodeExit, Zeroizing<Vec<u8>>), ProcessError> {
    run_direct_node(image, app, profile, cwd, DirectCommand::Check(args), input, deadline, cancel, recheck, observed)
}

/// The caller retains its reviewed Node image, workspace and Vite entry point
/// throughout the run. The PID callback must return without waiting for a port.
#[allow(clippy::too_many_arguments)]
pub(in crate::process) fn run_vite_preview(
    image: &File,
    app: &Path,
    profile: &CliEnvironment,
    cwd: &Path,
    port: u16,
    deadline: Instant,
    cancel: &AtomicBool,
    recheck: impl Fn() -> bool,
    started: impl Fn(ViteProcess) -> bool,
    observed: impl Fn(&[u8]) -> bool,
) -> Result<(DirectNodeExit, Zeroizing<Vec<u8>>), ProcessError> {
    if cancel.load(Ordering::Acquire) {
        return Ok((DirectNodeExit::Stopped, Zeroizing::new(Vec::new())));
    }
    if port < 1024 {
        return Err(ProcessError::Rejected);
    }
    let now = Instant::now();
    if deadline <= now {
        return Ok((DirectNodeExit::TimedOut, Zeroizing::new(Vec::new())));
    }
    run_direct_node(
        image, app, profile, cwd, DirectCommand::Vite { port, started: &started }, None,
        deadline.min(now + Duration::from_secs(60 * 60)), cancel, recheck, observed,
    )
}

#[allow(clippy::too_many_arguments)]
fn run_direct_node(
    image: &File,
    app: &Path,
    profile: &CliEnvironment,
    cwd: &Path,
    command: DirectCommand<'_>,
    input: Option<&crate::process::ManagedTerminalInput>,
    deadline: Instant,
    cancel: &AtomicBool,
    recheck: impl Fn() -> bool,
    observed: impl Fn(&[u8]) -> bool,
) -> Result<(DirectNodeExit, Zeroizing<Vec<u8>>), ProcessError> {
    let goal = GoalProbe {
        command,
        input,
        exit: Cell::new(None),
        started: Cell::new(false),
        cleanup_proven: Cell::new(false),
        cancel,
        stopped: Cell::new(None),
        observed: &observed,
        published: Cell::new(0),
        last_publication: Cell::new(None),
        captured: RefCell::new(Zeroizing::new(Vec::new())),
        tail: RefCell::new(None),
    };
    if input.is_some_and(|mailbox| mailbox.is_console()) {
        return direct_node_console::run(goal, image, app, profile, cwd, deadline, recheck);
    }
    match run_probe(
        image,
        app,
        profile,
        cwd,
        deadline,
        recheck,
        Probe::Goal(&goal),
        |_| Ok(()),
    ) {
        Ok((_, out)) => Ok((
            DirectNodeExit::Exited(goal.exit.get().ok_or(ProcessError::CleanupUnknown)?),
            out,
        )),
        Err(ProcessError::Rejected) if goal.started.get() && goal.stopped.get().is_some() && goal.cleanup_proven.get() => {
            goal.finish_interrupted()
        }
        Err(ProcessError::Rejected) if goal.is_preview() && !goal.started.get()
            && cancel.load(Ordering::Acquire) => {
            Ok((DirectNodeExit::Stopped, Zeroizing::new(Vec::new())))
        }
        Err(e) if !goal.is_preview() && goal.cleanup_proven.get() && e != ProcessError::CleanupUnknown => {
            // Preserve the already captured bounded output. Do not invent a
            // successful exit code or drain a pipe that failed its output limit.
            Ok((DirectNodeExit::Aborted, goal.captured.into_inner()))
        }
        Err(e) => Err(e),
    }
}
