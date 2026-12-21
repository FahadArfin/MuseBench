// Sole admission path: the same reviewed direct Node check as ordinary pipe
// mode. No shell, Vite command, inherited handles or provider environment.
use super::*;
use crate::process::reviewed_pseudoconsole::{ConsoleHost,ConsoleOpenError,ConsoleWriter,SetupCleanup};
use std::{os::windows::io::AsHandle, sync::Arc};

#[link(name = "kernel32")]
unsafe extern "system" {
    fn TerminateProcess(process: *mut std::ffi::c_void, code: u32) -> i32;
}

// Reserve cleanup capacity before starting a console. Unconfirmed owners retain
// their slot until their exact process, Job and workers have all settled.
const MAX_CONSOLE_CLEANUPS: usize = 8;
static CONSOLE_CLEANUPS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
struct CleanupPermit<'a>(&'a std::sync::atomic::AtomicUsize);
fn reserve_cleanup(counter: &std::sync::atomic::AtomicUsize) -> Option<CleanupPermit<'_>> {
    counter.fetch_update(Ordering::AcqRel, Ordering::Acquire, |n|
        (n < MAX_CONSOLE_CLEANUPS).then_some(n + 1)).ok()?;
    Some(CleanupPermit(counter))
}
impl Drop for CleanupPermit<'_> {
    fn drop(&mut self) { self.0.fetch_sub(1, Ordering::AcqRel); }
}

enum CleanupOwner {
    Run { job: OwnedHandle, root: Option<OwnedHandle>, writer: Option<ConsoleWriter>,
        console: ConsoleHost, gone: bool, _permit: CleanupPermit<'static> },
    Setup { cleanup: SetupCleanup, _permit: CleanupPermit<'static> },
}
impl CleanupOwner {
    fn retry(&mut self) -> Result<bool, ()> {
        match self {
            Self::Setup { cleanup, .. } => cleanup.retry(Duration::from_millis(250)),
            Self::Run { job, root, writer, console, gone, .. } => {
                if !*gone {
                    if let Some(root) = root.as_ref() {
                        unsafe { TerminateProcess(root.as_raw_handle(), 125); }
                    }
                    unsafe { TerminateJobObject(job.as_raw_handle(), 125); }
                    *gone = root.as_ref().is_none_or(|root|
                        (unsafe { WaitForSingleObject(root.as_raw_handle(), 0) }) == 0)
                        && active(job) == Ok(0);
                }
                let stopped = writer.as_mut().is_none_or(|writer| writer.stop(Duration::from_millis(250)));
                let closed = console.finish(Duration::from_millis(250));
                let writer_failed = writer.as_ref().is_some_and(ConsoleWriter::cleanup_unprovable);
                let console_failed = console.cleanup_unprovable();
                let console_settled = closed || (console_failed
                    && console.retire_unprovable_reader(Duration::from_millis(250)));
                // Keep terminating the Job and joining any still-recoverable
                // workers before parking a permanently unprovable owner.
                if *gone && (stopped || writer_failed) && console_settled
                    && (writer_failed || console_failed) { return Err(()); }
                Ok(*gone && stopped && closed)
            }
        }
    }
}

fn retry_until_proven(mut retry: impl FnMut() -> Result<bool, ()>, mut wait: impl FnMut()) -> bool {
    loop {
        match retry() {
            Ok(true) => return true,
            Ok(false) => wait(),
            Err(()) => return false,
        }
    }
}

// A started custodian waits for either the original owner to finish or an
// explicit handoff. Spawn it before any process is created, so a spawn failure
// cannot discard live handles. Its bounded slot is held during every retry.
struct CleanupCustodian {
    sender: std::sync::mpsc::Sender<CleanupOwner>,
    permit: Option<CleanupPermit<'static>>,
}
impl CleanupCustodian {
    fn start() -> Result<Self, ProcessError> {
        let permit = reserve_cleanup(&CONSOLE_CLEANUPS).ok_or(ProcessError::CleanupUnknown)?;
        let (sender, receiver) = std::sync::mpsc::channel::<CleanupOwner>();
        std::thread::Builder::new().name("reviewed-conpty-cleanup".into()).spawn(move || {
            if let Ok(mut owner) = receiver.recv() {
                if !retry_until_proven(|| owner.retry(), || std::thread::sleep(Duration::from_millis(100))) {
                    // A panicked worker cannot provide proof. Retain its owner
                    // and slot without polling or reporting successful cleanup.
                    loop { std::thread::park(); }
                }
            }
        }).map_err(|_| ProcessError::CleanupUnknown)?;
        Ok(Self { sender, permit: Some(permit) })
    }
    fn retain(mut self, job: OwnedHandle, root: Option<OwnedHandle>, writer: Option<ConsoleWriter>, console: ConsoleHost, gone: bool) {
        let Some(permit) = self.permit.take() else { return; };
        self.handoff(CleanupOwner::Run { job, root, writer, console, gone, _permit: permit });
    }
    fn retain_setup(mut self, cleanup: SetupCleanup) {
        let Some(permit) = self.permit.take() else { return; };
        self.handoff(CleanupOwner::Setup { cleanup, _permit: permit });
    }
    fn handoff(&self, owner: CleanupOwner) {
        if let Err(error) = self.sender.send(owner) {
            // A failed custodian must not detach unproved owners or release its
            // admission slot. Keep it quarantined for the process lifetime.
            static QUARANTINE: std::sync::OnceLock<std::sync::Mutex<Vec<CleanupOwner>>> = std::sync::OnceLock::new();
            QUARANTINE.get_or_init(|| std::sync::Mutex::new(Vec::new()))
                .lock().unwrap_or_else(|poisoned| poisoned.into_inner()).push(error.0);
        }
    }
}

// Only used before creating a Job or console; no child exists to clean up.
fn refuse_console_start(input: &crate::process::ManagedTerminalInput) -> (DirectNodeExit, Zeroizing<Vec<u8>>) {
    input.finish();
    (DirectNodeExit::NotStarted, Zeroizing::new(Vec::new()))
}

// Output-limit reporting never substitutes for proof of process and console cleanup.
fn limit_after_cleanup(clean: bool, limited: bool) -> Result<bool, ProcessError> {
    if !clean { Err(ProcessError::CleanupUnknown) } else { Ok(limited) }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cleanup_admission_is_bounded_until_owner_is_released() {
        let slots = std::sync::atomic::AtomicUsize::new(0);
        let mut held = Vec::new();
        for _ in 0..MAX_CONSOLE_CLEANUPS { held.push(reserve_cleanup(&slots).unwrap()); }
        assert!(reserve_cleanup(&slots).is_none());
        drop(held.pop());
        assert!(reserve_cleanup(&slots).is_some());
        drop(held);
        assert_eq!(slots.load(Ordering::Acquire), 0);
    }
    #[test]
    fn cleanup_retries_without_releasing_capacity_until_proof() {
        let slots = std::sync::atomic::AtomicUsize::new(0);
        let permit = reserve_cleanup(&slots).unwrap();
        let calls = std::cell::Cell::new(0);
        let waits = std::cell::Cell::new(0);
        retry_until_proven(|| {
            assert_eq!(slots.load(Ordering::Acquire), 1);
            calls.set(calls.get() + 1);
            Ok(calls.get() == 3)
        }, || waits.set(waits.get() + 1));
        assert_eq!(waits.get(), 2);
        assert_eq!(slots.load(Ordering::Acquire), 1);
        drop(permit);
        assert_eq!(slots.load(Ordering::Acquire), 0);
    }
    #[test]
    fn unprovable_cleanup_stops_retrying() {
        let waits = std::cell::Cell::new(0);
        assert!(!retry_until_proven(|| Err(()), || waits.set(waits.get() + 1)));
        assert_eq!(waits.get(), 0);
    }
    #[test]
    fn refused_console_admission_is_not_started_and_closes_mailbox() {
        let input = crate::process::ManagedTerminalInput::reviewed_console();
        assert!(input.claim());
        let (exit, output) = refuse_console_start(&input);
        assert!(matches!(exit, DirectNodeExit::NotStarted));
        assert!(output.is_empty());
        assert!(input.closed());
        assert!(!input.send_line("later"));
    }
    #[test]
    fn output_limit_never_masks_unknown_cleanup() {
        assert_eq!(limit_after_cleanup(false, true), Err(ProcessError::CleanupUnknown));
        assert_eq!(limit_after_cleanup(true, true), Ok(true));
        assert_eq!(limit_after_cleanup(true, false), Ok(false));
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn run(
    goal:GoalProbe<'_>, image:&File, app:&Path, profile:&CliEnvironment, cwd:&Path,
    deadline:Instant, recheck:impl Fn()->bool,
) -> Result<(DirectNodeExit,Zeroizing<Vec<u8>>), ProcessError> {
    const WAIT_TIMEOUT:u32=258;
    let rejected=||ProcessError::Rejected;
    let input=goal.input.filter(|i|i.is_console()).ok_or_else(rejected)?;
    let valid=|| Instant::now()<deadline && !goal.interrupted(deadline) && recheck() && profile.revalidate().is_ok();
    if goal.is_preview() || !valid() || !app.is_absolute() || !cwd.is_absolute(){return Err(rejected());}
    let name=app.to_str().filter(|s|!s.contains(['"', '\0'])).ok_or_else(rejected)?;
    let args=goal.arguments();
    if args.contains('\0') {return Err(rejected());}
    let mut line=Zeroizing::new(wide(std::ffi::OsStr::new(&format!("\"{name}\" {args}"))));
    if line.len()>32767{return Err(rejected());}
    let mut env=Zeroizing::new(goal_environment(profile,app)?);
    let app=wide(app.as_os_str());
    let directory=wide(cwd.as_os_str());
    let cleanup = match CleanupCustodian::start() {
        Ok(cleanup) => cleanup,
        Err(_) => return Ok(refuse_console_start(input)),
    };
    let raw=unsafe{CreateJobObjectW(std::ptr::null_mut(),std::ptr::null())};
    if raw.is_null(){return Err(rejected());}
    let job=unsafe{OwnedHandle::from_raw_handle(raw)};
    let mut limits=ExtendedLimits::default();
    limits.basic.flags=0x2000;
    if unsafe{SetInformationJobObject(raw,9,(&limits as *const ExtendedLimits).cast(),size_of::<ExtendedLimits>() as u32)}==0 {
        return Err(rejected());
    }
    let mut console=match ConsoleHost::open() {
        Ok(console) => console,
        Err(ConsoleOpenError::Failed(_error)) => return Err(rejected()),
        Err(ConsoleOpenError::Unconfirmed(owner)) => {
            cleanup.retain_setup(owner);
            return Err(ProcessError::CleanupUnknown);
        }
    };
    let mut root=None;
    let mut writer=None;
    let mut output_limited=false;
    let permitted=Arc::new(AtomicBool::new(false));
    let operation=(||->Result<u32,ProcessError>{
        let mut info:ProcessInfo=unsafe{std::mem::zeroed()};
        {
        let mut attrs=console.attributes(job.as_handle()).map_err(|_|rejected())?;
            let mut startup:StartupInfoEx=unsafe{std::mem::zeroed()};
            startup.startup.cb=size_of::<StartupInfoEx>() as u32;
            startup.attributes=attrs.as_mut_ptr();
            // Keep redirected broker streams out of the child. Explicit null
            // slots let ConPTY establish stdin, stdout and stderr.
            startup.startup.flags=0x100; // STARTF_USESTDHANDLES
        if !valid() || unsafe{CreateProcessW(app.as_ptr(),line.as_mut_ptr(),
                std::ptr::null_mut(),std::ptr::null_mut(),0,0x00080404,env.as_mut_ptr().cast(),
                directory.as_ptr(),&mut startup.startup,&mut info)}==0 {return Err(rejected());}
        }
        let process=root.insert(unsafe{OwnedHandle::from_raw_handle(info.process)});
        let thread=unsafe{OwnedHandle::from_raw_handle(info.thread)};
        let mut member=0;
        if unsafe{IsProcessInJob(process.as_raw_handle(),raw,&mut member)}==0 || member==0
            || !same_native_name(image.as_raw_handle() as usize,process.as_raw_handle()) || !valid(){return Err(rejected());}
        permitted.store(true, Ordering::Release);
        let live=permitted.clone();
        let watch=process.try_clone().map_err(|_|rejected())?;
        let pipe=console.take_input().ok_or_else(rejected)?;
        let sender=writer.insert(ConsoleWriter::start(pipe,move||{
            live.load(Ordering::Acquire) && Instant::now()<deadline
                && unsafe{WaitForSingleObject(watch.as_raw_handle(),0)}==WAIT_TIMEOUT
        }).map_err(|_|rejected())?);
        if !valid() || unsafe{ResumeThread(thread.as_raw_handle())}!=1{return Err(rejected());}
        goal.started.set(true);
        let mut last_preview=Zeroizing::new(Vec::new());
        let mut next_preview=Instant::now();
        loop {
            if !valid(){return Err(rejected());}
            if Instant::now() >= next_preview {
                // Rewritten or partial lines need replacement, not append-only
                // capture. The interactive observer filters incomplete text.
                let bytes=Zeroizing::new(console.preview().map_err(|_|rejected())?);
                if bytes.len()>crate::process::MANAGED_COMMAND_OUTPUT_BYTES {output_limited=true;return Err(rejected());}
                if bytes!=last_preview {
                    if !(goal.observed)(&bytes) {return Err(rejected());}
                    last_preview=bytes;
                }
                next_preview=Instant::now()+Duration::from_millis(200);
            }
            match unsafe{WaitForSingleObject(process.as_raw_handle(),0)} {
                0 => {
                    permitted.store(false,Ordering::Release);
                    if active(&job)?==0 {
                        let mut code=0;
                        if unsafe{GetExitCodeProcess(process.as_raw_handle(),&mut code)}==0 || !valid(){return Err(rejected());}
                        return Ok(code);
                    }
                }
                WAIT_TIMEOUT => {
                    if sender.pump(input,||!goal.interrupted(deadline) && Instant::now()<deadline
                        && unsafe{WaitForSingleObject(process.as_raw_handle(),0)}==WAIT_TIMEOUT).is_err()
                        && unsafe{WaitForSingleObject(process.as_raw_handle(),0)}==WAIT_TIMEOUT {
                        return Err(rejected());
                    }
                }
                _=>return Err(rejected())
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    })();
    permitted.store(false,Ordering::Release);
    let mut gone=root.is_none() || operation.is_ok();
    if let Some(process)=root.as_ref().filter(|_|!gone) {
        // Membership verification may itself have failed. Terminate the exact
        // retained root as well as the Job, then prove both have exited.
        unsafe { TerminateProcess(process.as_raw_handle(), 125); TerminateJobObject(raw, 125); }
        let until=Instant::now()+Duration::from_secs(2);
        while Instant::now()<until {
            if unsafe{WaitForSingleObject(process.as_raw_handle(),0)}==0 && active(&job)==Ok(0) {
                gone=true;break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    let stopped=writer.as_mut().is_none_or(|worker|worker.stop(Duration::from_secs(2)));
    let write_confirmed=stopped && writer.as_mut().is_none_or(|worker|worker.harvest(input).is_ok());
    input.finish();
    let closed=console.finish(Duration::from_secs(3)) || console.finish(Duration::from_secs(1));
    if !gone || !stopped || !closed {
        cleanup.retain(job, root, writer, console, gone);
        return Err(ProcessError::CleanupUnknown);
    }
    if !goal.started.get(){return Err(rejected());}
    let snapshot=console.snapshot();
    let limited = output_limited || console.output_limit_hit()
        || snapshot.as_ref().is_ok_and(|bytes| bytes.len()>crate::process::MANAGED_COMMAND_OUTPUT_BYTES);
    if limit_after_cleanup(true, limited)? {
        return Ok((DirectNodeExit::OutputLimit, Zeroizing::new(Vec::new())));
    }
    let output=Zeroizing::new(snapshot.map_err(|_|rejected())?);
    let exit=match operation {
        Ok(_) if !write_confirmed=>DirectNodeExit::Aborted,
        Ok(code)=>DirectNodeExit::Exited(code),
        Err(_)=>goal.stopped.get().unwrap_or(DirectNodeExit::Aborted),
    };
    Ok((exit,output))
}
