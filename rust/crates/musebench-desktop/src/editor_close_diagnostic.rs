//! Bounded failure evidence only. Never includes raw source, paths or capability
//! material; collecting/formatting this receipt cannot change cleanup admission.
use std::fmt::Write;

#[derive(Clone, Copy, Debug)]
pub enum BrowserPhase {
    Unbound,
    Armed,
    Closing,
    Confirmed,
    Unknown,
}
#[derive(Clone, Copy, Debug)]
pub enum LocalState {
    Pending,
    Settled,
    Unknown,
}
#[derive(Clone, Copy, Debug)]
pub struct BrowserEvidence {
    pub phase: BrowserPhase,
    pub pid: u32,
    pub creation_time: u64,
    pub normal_exit: bool,
    pub handler_removed: bool,
    pub signaled: bool,
    pub query_unknown: bool,
    pub exit_code: Option<u32>,
    pub hresult: Option<i32>,
}
#[derive(Clone, Copy, Debug)]
pub struct LocalEvidence {
    pub state: LocalState,
    pub settled: bool,
    pub pending_callbacks: usize,
    pub abandoned_callbacks: usize,
    pub controller_owners: usize,
    pub child_retained: bool,
    pub future_dropped: bool,
    pub close_hresult: Option<i32>,
    pub destroy_hresult: Option<i32>,
}
#[derive(Clone, Copy, Debug)]
pub struct CloseEvidence {
    pub native_teardown_started: bool,
    pub revoke_confirmed: bool,
    pub final_lifecycle_verified: bool,
    pub saved_revision: Option<u64>,
    pub saved_sequence: Option<u64>,
    pub document_revision: Option<u64>,
    pub pending: usize,
    pub queued: usize,
}
#[derive(Default)]
pub struct CloseFailureLog {
    last_ticket: Option<u64>,
}
impl CloseFailureLog {
    /// Golden ticket IDs are monotonic. Repeated/older IDs cannot log again.
    /// Unrecognized error text is untrusted and is never interpolated.
    pub fn record(
        &mut self,
        ticket: u64,
        reason: &str,
        b: BrowserEvidence,
        l: LocalEvidence,
        c: CloseEvidence,
    ) -> Option<String> {
        if ticket == 0 || self.last_ticket.is_some_and(|last| ticket <= last) {
            return None;
        }
        self.last_ticket = Some(ticket);
        let reason = match reason {
            "Native editor cleanup is unconfirmed." => "Native editor cleanup is unconfirmed.",
            "Native editor browser termination is unconfirmed." => {
                "Native editor browser termination is unconfirmed."
            }
            "Editor document changed after its persistence proof." => {
                "Editor document changed after its persistence proof."
            }
            "Editor lifecycle advanced or became unsettled after its persistence proof." => {
                "Editor lifecycle advanced or became unsettled after its persistence proof."
            }
            "Editor close did not receive its original confirmed persistence proof." => {
                "Editor close did not receive its original confirmed persistence proof."
            }
            "No original editor close proof." => "No original editor close proof.",
            "Editor revoke was not confirmed." => "Editor revoke was not confirmed.",
            _ => "Unclassified editor close failure (details withheld).",
        };
        let phase = match b.phase {
            BrowserPhase::Unbound => "unbound",
            BrowserPhase::Armed => "armed",
            BrowserPhase::Closing => "closing",
            BrowserPhase::Confirmed => "confirmed",
            BrowserPhase::Unknown => "unknown",
        };
        let local = match l.state {
            LocalState::Pending => "pending",
            LocalState::Settled => "settled",
            LocalState::Unknown => "unknown",
        };
        let mut out = String::with_capacity(1536);
        // Every string is a fixed literal, all remaining values are typed scalars.
        // The longest possible output on the supported x64 target is <2048 bytes.
        let _ = write!(
            out,
            r#"{{"schemaVersion":1,"scope":"native-editor-close-failure","ticket":{ticket},"blockedReason":"{reason}","browserPhase":"{phase}","browserPid":{},"creationFileTimeUtc":"{}","normalExitObserved":{},"handlerRemovalConfirmed":{},"processSignaled":{},"processQueryUnknown":{},"processExitCode":{},"browserHresult":{},"localState":"{local}","locallySettled":{},"pendingCallbacks":{},"abandonedCallbacks":{},"controllerOwners":{},"childRetained":{},"futureDropped":{},"controllerCloseHresult":{},"childDestroyHresult":{},"nativeTeardownStarted":{},"revokeConfirmed":{},"finalLifecycleVerified":{},"savedRevision":{},"savedSequence":{},"documentRevision":{},"pending":{},"queued":{}}}"#,
            b.pid,
            b.creation_time,
            b.normal_exit,
            b.handler_removed,
            b.signaled,
            b.query_unknown,
            json_number(b.exit_code),
            json_number(b.hresult),
            l.settled,
            l.pending_callbacks,
            l.abandoned_callbacks,
            l.controller_owners,
            l.child_retained,
            l.future_dropped,
            json_number(l.close_hresult),
            json_number(l.destroy_hresult),
            c.native_teardown_started,
            c.revoke_confirmed,
            c.final_lifecycle_verified,
            json_number(c.saved_revision),
            json_number(c.saved_sequence),
            json_number(c.document_revision),
            c.pending,
            c.queued
        );
        Some(out)
    }
}
fn json_number(value: Option<impl std::fmt::Display>) -> String {
    value.map_or_else(|| "null".into(), |value| value.to_string())
}
#[cfg(test)]
#[path = "editor_close_diagnostic_tests.rs"]
mod tests;
