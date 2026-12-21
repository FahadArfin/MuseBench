//! Evidence policy for intentional editor browser termination. No native success
//! is synthesized here: the STA adapter supplies actual event and handle results.
use std::cell::{Cell, RefCell};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Unbound,
    Armed,
    Closing,
    Confirmed,
    Unknown,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LocalCleanup {
    Pending,
    Settled,
    Unknown,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProcessObservation {
    Running,
    Exited(u32),
    Unknown,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    Pending,
    RemoveHandler,
    Confirmed,
    Unknown,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExitEvent {
    pub browser_pid: u32,
    pub valid_source: bool,
    pub normal: bool,
    pub observed_phase: Phase,
}

pub struct BrowserTermination {
    phase: Phase,
    browser_pid: u32,
    deadline: Option<u64>,
    normal_exit: bool,
    removal_requested: bool,
    removed: bool,
    failure_reason: Option<FailureReason>,
}
impl Default for BrowserTermination {
    fn default() -> Self {
        Self {
            phase: Phase::Unbound,
            browser_pid: 0,
            deadline: None,
            normal_exit: false,
            removal_requested: false,
            removed: false,
            failure_reason: None,
        }
    }
}
impl BrowserTermination {
    pub fn phase(&self) -> Phase {
        self.phase
    }
    pub fn arm(&mut self, pid: u32, created: u64, process: ProcessObservation) {
        if self.phase != Phase::Unbound
            || pid == 0
            || created == 0
            || process != ProcessObservation::Running
        {
            self.fail_with(FailureReason::ArmRejected);
            return;
        }
        self.browser_pid = pid;
        self.phase = Phase::Armed;
    }
    /// Admission is once-only and must precede every callback-capable teardown.
    pub fn begin_close(&mut self, now: u64, deadline: u64, process: ProcessObservation) {
        if self.phase != Phase::Armed || now >= deadline || process != ProcessObservation::Running {
            self.fail_with(FailureReason::CloseAdmissionRejected);
            return;
        }
        self.deadline = Some(deadline);
        self.phase = Phase::Closing;
    }
    pub fn event(&mut self, event: ExitEvent) {
        let reason = if self.phase != Phase::Closing || event.observed_phase != Phase::Closing {
            Some(FailureReason::EventPhase)
        } else if !event.valid_source {
            Some(FailureReason::EventSource)
        } else if !event.normal {
            Some(FailureReason::EventFailed)
        } else if event.browser_pid != self.browser_pid {
            Some(FailureReason::EventPid)
        } else if self.normal_exit {
            Some(FailureReason::EventDuplicate)
        } else {
            None
        };
        if let Some(reason) = reason {
            self.fail_with(reason);
            return;
        }
        self.normal_exit = true;
    }
    pub fn fail(&mut self) {
        self.fail_with(FailureReason::ExplicitAbandon);
    }
    fn fail_with(&mut self, reason: FailureReason) {
        self.failure_reason.get_or_insert(reason);
        self.phase = Phase::Unknown;
    }
    /// Success is provisional until the caller drains any removal-time events
    /// and performs another poll with the same absolute deadline.
    pub fn removal_finished(&mut self, success: bool) {
        if self.phase != Phase::Closing || !self.removal_requested || self.removed || !success {
            self.fail_with(FailureReason::RemovalRejected);
            return;
        }
        self.removed = true;
    }
    pub fn poll(&mut self, now: u64, local: LocalCleanup, process: ProcessObservation) -> Decision {
        if self.phase == Phase::Unknown {
            return Decision::Unknown;
        }
        if self.phase == Phase::Confirmed {
            return Decision::Confirmed;
        }
        if local == LocalCleanup::Unknown {
            self.fail_with(FailureReason::LocalUnknown);
            return Decision::Unknown;
        }
        if process == ProcessObservation::Unknown {
            self.fail_with(FailureReason::ProcessUnknown);
            return Decision::Unknown;
        }
        if self.phase != Phase::Closing {
            if matches!(process, ProcessObservation::Exited(_)) {
                self.fail_with(FailureReason::UnexpectedExit);
            }
            return if self.phase == Phase::Unknown {
                Decision::Unknown
            } else {
                Decision::Pending
            };
        }
        if self.deadline.is_none_or(|deadline| now >= deadline) {
            self.fail_with(FailureReason::Deadline);
            return Decision::Unknown;
        }
        if local != LocalCleanup::Settled
            || !self.normal_exit
            || !matches!(process, ProcessObservation::Exited(_))
        {
            return Decision::Pending;
        }
        if !self.removal_requested {
            self.removal_requested = true;
            return Decision::RemoveHandler;
        }
        if !self.removed {
            return Decision::Pending;
        }
        self.phase = Phase::Confirmed;
        Decision::Confirmed
    }
    pub fn may_release_owners(&self) -> bool {
        self.phase == Phase::Confirmed
    }
    pub fn evidence(&self) -> (bool, bool) {
        (self.normal_exit, self.removed)
    }
}

/// One actual receipt slot. Every delivery anomaly is sticky and cannot be
/// hidden by consuming an earlier valid receipt. Callback publication never panics
/// on an outstanding borrow and never invokes COM or the receipt core.
#[derive(Default)]
pub struct ExitMailbox {
    slot: RefCell<Option<ExitEvent>>,
    failed: Cell<bool>,
}
impl ExitMailbox {
    pub fn publish(&self, event: ExitEvent) {
        match self.slot.try_borrow_mut() {
            Ok(mut slot) if slot.is_none() => *slot = Some(event),
            _ => self.fail(),
        }
    }
    pub fn fail(&self) {
        self.failed.set(true);
    }
    pub fn drain(&self, core: &mut BrowserTermination) {
        let event = match self.slot.try_borrow_mut() {
            Ok(mut slot) => slot.take(),
            Err(_) => {
                self.fail();
                None
            }
        };
        if self.failed.get() {
            core.fail_with(FailureReason::MailboxAnomaly);
        }
        if let Some(event) = event {
            core.event(event);
        }
    }
}

#[cfg(test)]
#[path = "editor_browser_termination_tests.rs"]
mod tests;

/// Diagnostic cause only; recording it never changes the cleanup decision.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailureReason {
    ExplicitAbandon,
    ArmRejected,
    CloseAdmissionRejected,
    EventPhase,
    EventSource,
    EventPid,
    EventFailed,
    EventDuplicate,
    LocalUnknown,
    ProcessUnknown,
    UnexpectedExit,
    Deadline,
    RemovalRejected,
    MailboxAnomaly,
}
impl BrowserTermination {
    pub fn failure_reason(&self) -> Option<FailureReason> {
        self.failure_reason
    }
}

impl BrowserTermination {
    /// Outer ordinary-close expiry is sticky even before native teardown starts.
    pub fn expire_close_deadline(&mut self) {
        if self.phase != Phase::Confirmed {
            self.fail_with(FailureReason::Deadline);
        }
    }
}
