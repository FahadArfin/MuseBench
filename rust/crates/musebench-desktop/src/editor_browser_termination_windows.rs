//! STA adapter retaining the actual browser environment and process identity.
//! Controller/HWND cleanup remains the independent Wry initialization receipt.
use super::{
    browser_termination::{
        BrowserTermination, Decision, ExitEvent, ExitMailbox, LocalCleanup, Phase,
        ProcessObservation,
    },
    close_deadline::CloseDeadline,
    close_observation::{
        dispatch_failed_runtime_tick, CallbackTrace, FailureObserver, FailureTimingEvidence,
        Followup, ObservationInput, ProcessSample, TimedEvent, Timeline,
    },
    initialization::CleanupState,
};
use std::{
    any::Any,
    cell::{Cell, RefCell},
    rc::Rc,
    time::Instant,
};
use webview2_com::{BrowserProcessExitedEventHandler, Microsoft::Web::WebView2::Win32::*};
use windows::{
    core::{IUnknown, Interface, PWSTR},
    Win32::{
        Foundation::{
            CloseHandle, GetLastError, FILETIME, HANDLE, WAIT_FAILED, WAIT_OBJECT_0, WAIT_TIMEOUT,
        },
        System::Threading::{
            GetExitCodeProcess, GetProcessTimes, OpenProcess, QueryFullProcessImageNameW,
            WaitForSingleObject, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
            PROCESS_SYNCHRONIZE,
        },
    },
};
use wry::WebViewExtWindows;

type Error = Box<dyn std::error::Error>;

struct ProcessHandle(HANDLE);
impl ProcessHandle {
    fn observe(&self) -> ProcessObservation {
        unsafe {
            match WaitForSingleObject(self.0, 0) {
                WAIT_TIMEOUT => ProcessObservation::Running,
                WAIT_OBJECT_0 => {
                    let mut code = 0;
                    match GetExitCodeProcess(self.0, &mut code) {
                        Ok(()) => ProcessObservation::Exited(code),
                        Err(_) => ProcessObservation::Unknown,
                    }
                }
                _ => ProcessObservation::Unknown,
            }
        }
    }
    fn close(&mut self) -> windows::core::Result<()> {
        unsafe {
            CloseHandle(self.0)?;
        }
        self.0 = HANDLE::default();
        Ok(())
    }
    /// Read only the original handle. This never changes acceptance state or
    /// updates its frozen last observation, and it never reopens a numeric PID.
    fn diagnostic_sample(&self) -> ProcessSample {
        unsafe {
            let wait = WaitForSingleObject(self.0, 0);
            let mut error = if wait == WAIT_FAILED {
                Some(GetLastError().0)
            } else {
                None
            };
            let mut observation = match wait {
                WAIT_TIMEOUT => ProcessObservation::Running,
                WAIT_OBJECT_0 => {
                    let mut code = 0;
                    if GetExitCodeProcess(self.0, &mut code).is_ok() {
                        ProcessObservation::Exited(code)
                    } else {
                        error = Some(GetLastError().0);
                        ProcessObservation::Unknown
                    }
                }
                _ => ProcessObservation::Unknown,
            };
            let mut creation = FILETIME::default();
            let mut exit = FILETIME::default();
            let mut kernel = FILETIME::default();
            let mut user = FILETIME::default();
            let times = GetProcessTimes(self.0, &mut creation, &mut exit, &mut kernel, &mut user);
            if times.is_err() {
                error.get_or_insert(GetLastError().0);
                observation = ProcessObservation::Unknown;
            }
            let creation =
                (u64::from(creation.dwHighDateTime) << 32) | u64::from(creation.dwLowDateTime);
            let exit = (u64::from(exit.dwHighDateTime) << 32) | u64::from(exit.dwLowDateTime);
            ProcessSample {
                observation,
                creation_filetime: creation,
                exit_filetime: (times.is_ok() && wait == WAIT_OBJECT_0 && exit != 0)
                    .then_some(exit),
                query_win32_error: error,
                wait_result: Some(wait.0),
            }
        }
    }
}
impl Drop for ProcessHandle {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            let _ = unsafe { CloseHandle(self.0) };
        }
    }
}
struct NativeOwnership {
    environment: ICoreWebView2Environment5,
    token: Option<i64>,
    process: Option<ProcessHandle>,
}
struct Owner {
    core: RefCell<BrowserTermination>,
    mailbox: ExitMailbox,
    phase: Cell<Phase>,
    started: Cell<bool>,
    clock: Instant,
    environment_identity: Cell<usize>,
    browser_pid: Cell<u32>,
    creation_time: Cell<u64>,
    last_process: Cell<ProcessObservation>,
    last_hresult: Cell<Option<i32>>,
    image_basename: RefCell<Option<String>>,
    native: RefCell<Option<NativeOwnership>>,
    keepalive: Rc<dyn Any>,
    timeline: RefCell<Timeline>,
    callback_diagnostic: CallbackTrace,
    failed_observer: RefCell<FailureObserver>,
}
impl Drop for Owner {
    fn drop(&mut self) {
        // The actual shell gate normally prevents this owner disappearing while
        // pending/unknown. An unexpected entity loss must not release the native
        // environment/profile and silently masquerade as cleanup. Quarantine
        // these exact owners until process death; no normal receipt is produced.
        if self.started.get() && !self.core.get_mut().may_release_owners() {
            std::mem::forget((self.native.get_mut().take(), self.keepalive.clone()));
        }
    }
}

#[derive(Clone)]
pub(crate) struct EditorBrowserTermination(Rc<Owner>);
impl EditorBrowserTermination {
    pub(crate) fn new(keepalive: Rc<dyn Any>) -> Self {
        Self(Rc::new(Owner {
            core: RefCell::new(BrowserTermination::default()),
            mailbox: ExitMailbox::default(),
            phase: Cell::new(Phase::Unbound),
            started: Cell::new(false),
            clock: Instant::now(),
            environment_identity: Cell::new(0),
            browser_pid: Cell::new(0),
            creation_time: Cell::new(0),
            last_process: Cell::new(ProcessObservation::Unknown),
            last_hresult: Cell::new(None),
            image_basename: RefCell::new(None),
            native: RefCell::new(None),
            keepalive,
            timeline: RefCell::new(Timeline::default()),
            callback_diagnostic: CallbackTrace::default(),
            failed_observer: RefCell::new(FailureObserver::default()),
        }))
    }
    pub(crate) fn native_started(&self) {
        self.0.started.set(true);
    }
    pub(crate) fn abandon(&self) {
        self.fail();
    }
    pub(crate) fn browser_pid(&self) -> u32 {
        self.0.browser_pid.get()
    }
    fn now(&self) -> u64 {
        u64::try_from(self.0.clock.elapsed().as_millis()).unwrap_or(u64::MAX)
    }
    pub(crate) fn clock_ms(&self) -> u64 {
        self.now()
    }
    pub(crate) fn expire_close_deadline(&self) {
        self.0.core.borrow_mut().expire_close_deadline();
        self.sync_phase();
    }
    fn sync_phase(&self) {
        self.0.phase.set(self.0.core.borrow().phase());
        if self.0.phase.get() == Phase::Unknown {
            self.0.timeline.borrow_mut().failed(self.now());
        }
    }
    fn fail(&self) {
        self.0.core.borrow_mut().fail();
        self.sync_phase();
    }
    fn drain(&self) {
        self.0.mailbox.drain(&mut self.0.core.borrow_mut());
        self.sync_phase();
    }
    fn observe(&self) -> ProcessObservation {
        self.observe_timed().0
    }
    fn observe_timed(&self) -> (ProcessObservation, u64, u64) {
        let started_ms = self.now();
        let observation = self
            .0
            .native
            .borrow()
            .as_ref()
            .and_then(|native| native.process.as_ref())
            .map_or(ProcessObservation::Unknown, ProcessHandle::observe);
        let completed_ms = self.now();
        self.0.last_process.set(observation);
        self.0
            .timeline
            .borrow_mut()
            .process(started_ms, completed_ms, observation);
        (observation, started_ms, completed_ms)
    }
    /// Called while the hidden raw view is owned, before adoption can expose it.
    /// Every COM call below occurs without any mutable receipt/mailbox borrow.
    pub(crate) fn arm(&self, raw: &wry::WebView) -> Result<(), Error> {
        let result = self.arm_inner(raw);
        if let Err(error) = &result {
            if let Some(error) = error.downcast_ref::<windows::core::Error>() {
                self.0.last_hresult.set(Some(error.code().0));
            }
            self.fail();
        }
        result
    }
    fn arm_inner(&self, raw: &wry::WebView) -> Result<(), Error> {
        if !self.0.started.get() || self.0.phase.get() != Phase::Unbound {
            return Err("editor browser termination owner cannot be rebound".into());
        }
        let environment = raw.environment().cast::<ICoreWebView2Environment5>()?;
        let identity = environment.cast::<IUnknown>()?.as_raw() as usize;
        self.0.environment_identity.set(identity);
        *self.0.native.borrow_mut() = Some(NativeOwnership {
            environment: environment.clone(),
            token: None,
            process: None,
        });
        let weak = Rc::downgrade(&self.0);
        let callback = BrowserProcessExitedEventHandler::create(Box::new(move |sender, args| {
            let Some(owner) = weak.upgrade() else {
                return Ok(());
            };
            let phase = owner.phase.get();
            let receipt = (|| -> windows::core::Result<ExitEvent> {
                let sender = sender.ok_or_else(windows::core::Error::from_win32)?;
                let args = args.ok_or_else(windows::core::Error::from_win32)?;
                let sender_identity = sender.cast::<IUnknown>()?.as_raw() as usize;
                let mut pid = 0;
                let mut kind = COREWEBVIEW2_BROWSER_PROCESS_EXIT_KIND_FAILED;
                unsafe {
                    args.BrowserProcessId(&mut pid)?;
                    args.BrowserProcessExitKind(&mut kind)?;
                }
                Ok(ExitEvent {
                    browser_pid: pid,
                    valid_source: sender_identity == owner.environment_identity.get(),
                    normal: kind == COREWEBVIEW2_BROWSER_PROCESS_EXIT_KIND_NORMAL,
                    observed_phase: phase,
                })
            })();
            match receipt {
                Ok(receipt) => {
                    // An independent Cell-only trace survives acceptance becoming
                    // Unknown; observation never consumes its acceptance receipt.
                    owner.callback_diagnostic.publish(
                        TimedEvent {
                            event: receipt,
                            arrived_ms: u64::try_from(owner.clock.elapsed().as_millis())
                                .unwrap_or(u64::MAX),
                        },
                        owner.browser_pid.get(),
                    );
                    owner.mailbox.publish(receipt)
                }
                Err(error) => {
                    owner.callback_diagnostic.parse_failed();
                    owner.last_hresult.set(Some(error.code().0));
                    owner.mailbox.fail();
                }
            }
            Ok(())
        }));
        let mut token = 0;
        unsafe {
            environment.add_BrowserProcessExited(&callback, &mut token)?;
        }
        self.0
            .native
            .borrow_mut()
            .as_mut()
            .ok_or("editor environment owner absent")?
            .token = Some(token);
        let native = raw.webview();
        let mut pid = 0;
        unsafe {
            native.BrowserProcessId(&mut pid)?;
        }
        if pid == 0 {
            return Err("editor browser identity is empty".into());
        }
        let handle = ProcessHandle(unsafe {
            OpenProcess(
                PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION,
                false,
                pid,
            )?
        });
        let mut creation = FILETIME::default();
        let mut exit = FILETIME::default();
        let mut kernel = FILETIME::default();
        let mut user = FILETIME::default();
        // Install the opened handle before any subsequent fallible query, so an
        // error retains its exact identity rather than reopening an arbitrary PID.
        self.0
            .native
            .borrow_mut()
            .as_mut()
            .ok_or("editor environment owner absent")?
            .process = Some(handle);
        let raw_handle = self
            .0
            .native
            .borrow()
            .as_ref()
            .and_then(|n| n.process.as_ref())
            .ok_or("editor browser handle absent")?
            .0;
        unsafe {
            GetProcessTimes(raw_handle, &mut creation, &mut exit, &mut kernel, &mut user)?;
        }
        let creation =
            (u64::from(creation.dwHighDateTime) << 32) | u64::from(creation.dwLowDateTime);
        let mut name = vec![0u16; 32_768];
        let mut length = name.len() as u32;
        if unsafe {
            QueryFullProcessImageNameW(
                raw_handle,
                PROCESS_NAME_WIN32,
                PWSTR(name.as_mut_ptr()),
                &mut length,
            )
        }
        .is_ok()
        {
            let path = String::from_utf16_lossy(&name[..length as usize]);
            *self.0.image_basename.borrow_mut() = path
                .rsplit(['\\', '/'])
                .next()
                .filter(|name| !name.is_empty() && name.len() <= 128)
                .map(str::to_owned);
        }
        let mut rebound = 0;
        unsafe {
            native.BrowserProcessId(&mut rebound)?;
        }
        if pid != rebound {
            return Err("editor browser identity changed during binding".into());
        }
        self.0.browser_pid.set(pid);
        self.0.creation_time.set(creation);
        self.drain();
        let observation = self.observe();
        self.0.core.borrow_mut().arm(pid, creation, observation);
        self.sync_phase();
        if self.0.phase.get() != Phase::Armed {
            return Err("editor browser termination binding is unconfirmed".into());
        }
        Ok(())
    }
    /// Failed initialization/cancellation retains its once-only five-second cap.
    pub(crate) fn begin_close(&self) {
        let deadline = CloseDeadline::fallback(self.now());
        self.begin_close_before(deadline, CleanupState::Pending);
    }
    /// Ordinary close supplies its original request deadline, never a fresh cap.
    pub(crate) fn begin_close_before(&self, deadline: CloseDeadline, local: CleanupState) -> bool {
        if !self.0.started.get() {
            return false;
        }
        match self.0.phase.get() {
            Phase::Closing => return true,
            Phase::Confirmed | Phase::Unknown => return false,
            Phase::Unbound | Phase::Armed => {}
        }
        self.drain();
        let (observation, started_ms, completed_ms) = self.observe_timed();
        let now = self.now();
        let absolute_deadline = deadline.native_deadline(now);
        if deadline.remaining(now) == 0 {
            self.0.core.borrow_mut().expire_close_deadline();
        } else {
            self.0
                .core
                .borrow_mut()
                .begin_close(now, absolute_deadline, observation);
        }
        self.sync_phase();
        let mut timeline = self.0.timeline.borrow_mut();
        timeline.admit_if_closing(
            self.0.phase.get(),
            now,
            absolute_deadline,
            local_cleanup(local),
        );
        timeline.process(started_ms, completed_ms, observation);
        self.0.phase.get() == Phase::Closing
    }
    pub(crate) fn poll(&self, local: CleanupState) -> CleanupState {
        if !self.0.started.get() {
            return local;
        }
        {
            let now = self.now();
            let mut timing = self.0.timeline.borrow_mut();
            timing.resumed_poll(now);
            timing.local(now, local_cleanup(local));
        }
        if self.0.phase.get() == Phase::Confirmed && self.0.native.borrow().is_none() {
            return CleanupState::Settled;
        }
        self.drain();
        if self.0.phase.get() == Phase::Unbound {
            self.fail();
        }
        let local = match local {
            CleanupState::Pending => LocalCleanup::Pending,
            CleanupState::Settled => LocalCleanup::Settled,
            CleanupState::Unknown => LocalCleanup::Unknown,
        };
        let observation = self.observe();
        let decision = self
            .0
            .core
            .borrow_mut()
            .poll(self.now(), local, observation);
        self.sync_phase();
        let decision = if decision == Decision::RemoveHandler {
            // Clone the interface and copy the token, releasing the ownership
            // borrow before COM can synchronously invoke a callback.
            let registration = self
                .0
                .native
                .borrow()
                .as_ref()
                .and_then(|n| n.token.map(|t| (n.environment.clone(), t)));
            let removed = registration.is_some_and(|(environment, token)| {
                match unsafe { environment.remove_BrowserProcessExited(token) } {
                    Ok(()) => true,
                    Err(error) => {
                        self.0.last_hresult.set(Some(error.code().0));
                        false
                    }
                }
            });
            if removed {
                if let Some(native) = self.0.native.borrow_mut().as_mut() {
                    native.token = None;
                }
            }
            self.0.core.borrow_mut().removal_finished(removed);
            self.drain();
            let decision = self
                .0
                .core
                .borrow_mut()
                .poll(self.now(), local, self.observe());
            self.sync_phase();
            decision
        } else {
            decision
        };
        match decision {
            Decision::Unknown => CleanupState::Unknown,
            Decision::Pending | Decision::RemoveHandler => CleanupState::Pending,
            Decision::Confirmed => {
                let closed = self
                    .0
                    .native
                    .borrow_mut()
                    .as_mut()
                    .and_then(|n| n.process.as_mut())
                    .is_some_and(|process| process.close().is_ok());
                if !closed {
                    self.fail();
                    return CleanupState::Unknown;
                }
                let native = self.0.native.borrow_mut().take();
                drop(native);
                CleanupState::Settled
            }
        }
    }
    pub(crate) fn snapshot(&self) -> serde_json::Value {
        let (normal_exit, removed) = self.0.core.borrow().evidence();
        let process = self.0.last_process.get();
        serde_json::json!({"phase":format!("{:?}",self.0.phase.get()),"started":self.0.started.get(),"browserPid":self.0.browser_pid.get(),"creationFileTimeUtc":self.0.creation_time.get().to_string(),"imageBasename":self.0.image_basename.borrow().as_deref(),"normalExitObserved":normal_exit,"handlerRemovalConfirmed":removed,"processSignaled":matches!(process,ProcessObservation::Exited(_)),"processQueryUnknown":process==ProcessObservation::Unknown,"processExitCode":match process{ProcessObservation::Exited(code)=>Some(code),_=>None},"lastHresult":self.0.last_hresult.get()})
    }
    /// Bind after the existing one-shot golden failure log admits this ticket.
    /// No COM/native calls, mailbox drains or acceptance state changes occur.
    pub(crate) fn bind_failure_observation(&self, ticket: u64) -> FailureTimingEvidence {
        let timeline = *self.0.timeline.borrow();
        self.0.failed_observer.borrow_mut().bind(
            ticket,
            self.0.browser_pid.get(),
            self.0.creation_time.get(),
            timeline,
        );
        FailureTimingEvidence {
            reason: self.0.core.borrow().failure_reason(),
            timeline,
            callback: self.0.callback_diagnostic.snapshot(),
        }
    }
    /// Called by the existing runtime poll even after GoldenWork is unknown.
    /// Only original-handle Win32 queries and independent diagnostic fields are
    /// read; browser.poll/drain/remove/release are deliberately absent.
    pub(crate) fn observe_failed_runtime_tick(
        &self,
        native_teardown_started: bool,
        blocked: bool,
        local: CleanupState,
    ) -> Option<Followup> {
        dispatch_failed_runtime_tick(
            native_teardown_started,
            blocked,
            &mut self.0.failed_observer.borrow_mut(),
            || {
                let sample_started_ms = self.now();
                let process = self
                    .0
                    .native
                    .borrow()
                    .as_ref()
                    .and_then(|native| native.process.as_ref())
                    .map_or(
                        ProcessSample {
                            observation: ProcessObservation::Unknown,
                            creation_filetime: 0,
                            exit_filetime: None,
                            query_win32_error: None,
                            wait_result: None,
                        },
                        ProcessHandle::diagnostic_sample,
                    );
                let sample_completed_ms = self.now();
                ObservationInput {
                    sample_started_ms,
                    now_ms: sample_completed_ms,
                    local: local_cleanup(local),
                    process,
                    callback: self.0.callback_diagnostic.snapshot(),
                }
            },
        )
    }
    pub(crate) fn close_evidence(&self) -> super::close_diagnostic::BrowserEvidence {
        use super::close_diagnostic::{BrowserEvidence, BrowserPhase};
        let (normal_exit, handler_removed) = self.0.core.borrow().evidence();
        let process = self.0.last_process.get();
        BrowserEvidence {
            phase: match self.0.phase.get() {
                Phase::Unbound => BrowserPhase::Unbound,
                Phase::Armed => BrowserPhase::Armed,
                Phase::Closing => BrowserPhase::Closing,
                Phase::Confirmed => BrowserPhase::Confirmed,
                Phase::Unknown => BrowserPhase::Unknown,
            },
            pid: self.0.browser_pid.get(),
            creation_time: self.0.creation_time.get(),
            normal_exit,
            handler_removed,
            signaled: matches!(process, ProcessObservation::Exited(_)),
            query_unknown: process == ProcessObservation::Unknown,
            exit_code: match process {
                ProcessObservation::Exited(code) => Some(code),
                _ => None,
            },
            hresult: self.0.last_hresult.get(),
        }
    }
}

fn local_cleanup(local: CleanupState) -> LocalCleanup {
    match local {
        CleanupState::Pending => LocalCleanup::Pending,
        CleanupState::Settled => LocalCleanup::Settled,
        CleanupState::Unknown => LocalCleanup::Unknown,
    }
}
