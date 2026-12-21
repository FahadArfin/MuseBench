//! Read-only facts for a failed close. This module cannot touch the acceptance
//! mailbox/core, release native owners, or turn diagnostic evidence into success.
use super::browser_termination::{
    ExitEvent, FailureReason, LocalCleanup, Phase, ProcessObservation,
};
use std::{cell::Cell, fmt::Write};

const FOLLOWUP_BUDGET_MS: u64 = 30_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Timeline {
    pub close_admitted_ms: Option<u64>,
    pub deadline_ms: Option<u64>,
    pub first_resumed_poll_ms: Option<u64>,
    pub last_local_unsettled_ms: Option<u64>,
    pub first_local_settled_ms: Option<u64>,
    pub failure_observed_ms: Option<u64>,
    pub last_process_running_ms: Option<u64>,
    pub first_process_exited_ms: Option<u64>,
}
impl Timeline {
    pub fn admit_if_closing(&mut self, phase: Phase, now: u64, deadline: u64, local: LocalCleanup) {
        if phase != Phase::Closing || self.close_admitted_ms.is_some() {
            return;
        }
        self.close_admitted_ms = Some(now);
        self.deadline_ms = Some(deadline);
        self.local(now, local);
    }
    pub fn resumed_poll(&mut self, now: u64) {
        if self.close_admitted_ms.is_some() {
            self.first_resumed_poll_ms.get_or_insert(now);
        }
    }
    pub fn local(&mut self, now: u64, local: LocalCleanup) {
        if self.close_admitted_ms.is_none() || self.first_local_settled_ms.is_some() {
            return;
        }
        if local == LocalCleanup::Settled {
            self.first_local_settled_ms = Some(now);
        } else {
            self.last_local_unsettled_ms = Some(now);
        }
    }
    pub fn failed(&mut self, now: u64) {
        self.failure_observed_ms.get_or_insert(now);
    }
    pub fn process(&mut self, started_ms: u64, completed_ms: u64, process: ProcessObservation) {
        if self.close_admitted_ms.is_none()
            || self.first_process_exited_ms.is_some()
            || started_ms > completed_ms
        {
            return;
        }
        match process {
            ProcessObservation::Running => self.last_process_running_ms = Some(started_ms),
            ProcessObservation::Exited(_) => self.first_process_exited_ms = Some(completed_ms),
            ProcessObservation::Unknown => {}
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TimedEvent {
    pub event: ExitEvent,
    pub arrived_ms: u64,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CallbackSnapshot {
    pub first: Option<TimedEvent>,
    pub first_matching: Option<TimedEvent>,
    pub deliveries: u32,
    pub parse_failed: bool,
}
#[derive(Default)]
pub struct CallbackTrace {
    first: Cell<Option<TimedEvent>>,
    first_matching: Cell<Option<TimedEvent>>,
    deliveries: Cell<u32>,
    parse_failed: Cell<bool>,
}
impl CallbackTrace {
    pub fn publish(&self, event: TimedEvent, expected_pid: u32) {
        self.deliveries.set(self.deliveries.get().saturating_add(1));
        if self.first.get().is_none() {
            self.first.set(Some(event));
        }
        if event.event.valid_source
            && event.event.browser_pid == expected_pid
            && self.first_matching.get().is_none()
        {
            self.first_matching.set(Some(event));
        }
    }
    pub fn parse_failed(&self) {
        self.deliveries.set(self.deliveries.get().saturating_add(1));
        self.parse_failed.set(true);
    }
    pub fn snapshot(&self) -> CallbackSnapshot {
        CallbackSnapshot {
            first: self.first.get(),
            first_matching: self.first_matching.get(),
            deliveries: self.deliveries.get(),
            parse_failed: self.parse_failed.get(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProcessSample {
    pub observation: ProcessObservation,
    pub creation_filetime: u64,
    pub exit_filetime: Option<u64>,
    pub query_win32_error: Option<u32>,
    pub wait_result: Option<u32>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ObservationInput {
    pub sample_started_ms: u64,
    /// End of the same original-handle query bracket; also the cutoff clock.
    pub now_ms: u64,
    pub local: LocalCleanup,
    pub process: ProcessSample,
    pub callback: CallbackSnapshot,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TerminalKind {
    MatchedEventAndSignal,
    Cutoff,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Followup {
    pub ticket: u64,
    pub browser_pid: u32,
    pub creation_filetime: u64,
    pub terminal: TerminalKind,
    pub input: ObservationInput,
    pub timeline: Timeline,
}
#[derive(Clone, Copy)]
struct Binding {
    ticket: u64,
    pid: u32,
    created: u64,
    timeline: Timeline,
}
#[derive(Default)]
pub struct FailureObserver {
    binding: Option<Binding>,
    terminal: bool,
}
impl FailureObserver {
    pub fn bind(&mut self, ticket: u64, pid: u32, created: u64, timeline: Timeline) {
        if self.binding.is_none()
            && ticket != 0
            && pid != 0
            && created != 0
            && timeline.failure_observed_ms.is_some()
        {
            self.binding = Some(Binding {
                ticket,
                pid,
                created,
                timeline,
            });
        }
    }
    pub fn pending(&self) -> bool {
        self.binding.is_some() && !self.terminal
    }
    pub fn tick(&mut self, input: ObservationInput) -> Option<Followup> {
        if !self.pending() {
            return None;
        }
        let binding = self.binding.as_mut()?;
        binding.timeline.local(input.now_ms, input.local);
        if input.process.creation_filetime == binding.created
            && input.process.query_win32_error.is_none()
        {
            binding.timeline.process(
                input.sample_started_ms,
                input.now_ms,
                input.process.observation,
            );
        }
        let cutoff = binding
            .timeline
            .failure_observed_ms?
            .saturating_add(FOLLOWUP_BUDGET_MS);
        let matching_event = input.callback.first_matching.is_some_and(|receipt| {
            receipt.event.valid_source && receipt.event.browser_pid == binding.pid
        });
        let exact_signal = input.process.creation_filetime == binding.created
            && matches!(input.process.observation, ProcessObservation::Exited(_))
            && input.process.exit_filetime.is_some()
            && input.process.query_win32_error.is_none();
        let terminal = if input.now_ms >= cutoff {
            TerminalKind::Cutoff
        } else if matching_event && exact_signal {
            TerminalKind::MatchedEventAndSignal
        } else {
            return None;
        };
        self.terminal = true;
        Some(Followup {
            ticket: binding.ticket,
            browser_pid: binding.pid,
            creation_filetime: binding.created,
            terminal,
            input,
            timeline: binding.timeline,
        })
    }
}
/// The production adapter must call this same dispatch from the existing runtime
/// timer route, including after GoldenWork becomes unknown. No golden-state gate.
pub fn dispatch_failed_runtime_tick(
    native_teardown_started: bool,
    blocked: bool,
    observer: &mut FailureObserver,
    read: impl FnOnce() -> ObservationInput,
) -> Option<Followup> {
    if native_teardown_started && blocked && observer.pending() {
        observer.tick(read())
    } else {
        None
    }
}

#[derive(Clone, Copy)]
pub struct FailureTimingEvidence {
    pub reason: Option<FailureReason>,
    pub timeline: Timeline,
    pub callback: CallbackSnapshot,
}

/// `record` comes only from the existing allowlisted CloseFailureLog formatter.
/// This appends typed scalar diagnostics to that same one-shot failure record.
pub fn append_failure_timing(mut record: String, evidence: FailureTimingEvidence) -> String {
    if !record.ends_with('}') {
        return record;
    }
    record.pop();
    let _ = write!(
        record,
        ",\"browserFailureReason\":{},\"browserTiming\":{},\"callbackDiagnostics\":{}}}",
        reason_json(evidence.reason),
        timeline_json(evidence.timeline),
        callback_json(evidence.callback)
    );
    record
}

pub fn format_followup(value: Followup) -> String {
    let terminal = match value.terminal {
        TerminalKind::MatchedEventAndSignal => "matched-event-and-signal",
        TerminalKind::Cutoff => "cutoff",
    };
    let process = value.input.process;
    let code = match process.observation {
        ProcessObservation::Exited(code) => Some(code),
        _ => None,
    };
    let mut out = String::with_capacity(2048);
    let _ = write!(out, "{{\"schemaVersion\":1,\"scope\":\"native-editor-close-followup\",\"nativeAcceptance\":false,\"ticket\":{},\"browserPid\":{},\"creationFileTimeUtc\":\"{}\",\"terminal\":\"{terminal}\",\"sampleStartedMs\":{},\"sampleCompletedMs\":{},\"diagnosticCutoffMs\":{},\"processSignaled\":{},\"processQueryUnknown\":{},\"processExitCode\":{},\"observedCreationFileTimeUtc\":\"{}\",\"exitFileTimeUtc\":{},\"queryWin32Error\":{},\"waitResult\":{},\"localState\":\"{}\",\"browserTiming\":{},\"callbackDiagnostics\":{}}}",
        value.ticket, value.browser_pid, value.creation_filetime, value.input.sample_started_ms, value.input.now_ms,
        number(value.timeline.failure_observed_ms.map(|at| at.saturating_add(FOLLOWUP_BUDGET_MS))),
        process.wait_result == Some(0), process.observation == ProcessObservation::Unknown, number(code), process.creation_filetime,
        process.exit_filetime.map_or_else(|| "null".into(), |at| format!("\"{at}\"")), number(process.query_win32_error), number(process.wait_result), local_name(value.input.local), timeline_json(value.timeline), callback_json(value.input.callback));
    out
}
fn number(value: Option<impl std::fmt::Display>) -> String {
    value.map_or_else(|| "null".into(), |n| n.to_string())
}
fn local_name(local: LocalCleanup) -> &'static str {
    match local {
        LocalCleanup::Pending => "pending",
        LocalCleanup::Settled => "settled",
        LocalCleanup::Unknown => "unknown",
    }
}
fn phase_name(phase: Phase) -> &'static str {
    match phase {
        Phase::Unbound => "unbound",
        Phase::Armed => "armed",
        Phase::Closing => "closing",
        Phase::Confirmed => "confirmed",
        Phase::Unknown => "unknown",
    }
}
fn timeline_json(value: Timeline) -> String {
    format!("{{\"closeAdmittedMs\":{},\"deadlineMs\":{},\"firstResumedPollMs\":{},\"lastLocalUnsettledMs\":{},\"firstLocalSettledMs\":{},\"failureObservedMs\":{},\"lastProcessRunningMs\":{},\"firstProcessExitedMs\":{}}}", number(value.close_admitted_ms), number(value.deadline_ms), number(value.first_resumed_poll_ms), number(value.last_local_unsettled_ms), number(value.first_local_settled_ms), number(value.failure_observed_ms), number(value.last_process_running_ms), number(value.first_process_exited_ms))
}
fn event_json(value: Option<TimedEvent>) -> String {
    value.map_or_else(|| "null".into(), |value| format!("{{\"browserPid\":{},\"sourceMatches\":{},\"normal\":{},\"phase\":\"{}\",\"arrivedMs\":{}}}", value.event.browser_pid, value.event.valid_source, value.event.normal, phase_name(value.event.observed_phase), value.arrived_ms))
}
fn callback_json(value: CallbackSnapshot) -> String {
    format!(
        "{{\"deliveries\":{},\"parseFailed\":{},\"firstEvent\":{},\"firstMatchingEvent\":{}}}",
        value.deliveries,
        value.parse_failed,
        event_json(value.first),
        event_json(value.first_matching)
    )
}
fn reason_json(reason: Option<FailureReason>) -> String {
    let Some(reason) = reason else {
        return "null".into();
    };
    let name = match reason {
        FailureReason::ExplicitAbandon => "explicit-abandon",
        FailureReason::ArmRejected => "arm-rejected",
        FailureReason::CloseAdmissionRejected => "close-admission-rejected",
        FailureReason::EventPhase => "event-phase",
        FailureReason::EventSource => "event-source",
        FailureReason::EventPid => "event-pid",
        FailureReason::EventFailed => "event-failed",
        FailureReason::EventDuplicate => "event-duplicate",
        FailureReason::LocalUnknown => "local-unknown",
        FailureReason::ProcessUnknown => "process-unknown",
        FailureReason::UnexpectedExit => "unexpected-exit",
        FailureReason::Deadline => "deadline",
        FailureReason::RemovalRejected => "removal-rejected",
        FailureReason::MailboxAnomaly => "mailbox-anomaly",
    };
    format!("\"{name}\"")
}

#[cfg(test)]
#[path = "editor_close_observation_tests.rs"]
mod tests;
