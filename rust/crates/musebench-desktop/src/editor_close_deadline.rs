//! One fixed ordinary-close deadline, measured in the browser owner's clock.
//! Initialization/cancellation keeps its separate bounded fallback policy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CloseDeadline {
    pub request_started_ms: u64,
    pub deadline_ms: u64,
}
impl CloseDeadline {
    pub fn ordinary(now: u64) -> Self {
        Self {
            request_started_ms: now,
            deadline_ms: now.saturating_add(30_000),
        }
    }
    pub fn fallback(now: u64) -> Self {
        Self {
            request_started_ms: now,
            deadline_ms: now.saturating_add(5_000),
        }
    }
    pub fn native_deadline(self, _now: u64) -> u64 {
        // Expired callers still receive the original bound, never a new window.
        self.deadline_ms
    }
    pub fn remaining(self, now: u64) -> u64 {
        self.deadline_ms.saturating_sub(now)
    }
    pub fn expired(self, now: u64) -> bool {
        now >= self.deadline_ms
    }
    pub fn append_diagnostic(self, mut record: String) -> String {
        use std::fmt::Write;
        if record.ends_with('}') {
            record.pop();
            let _ = write!(
                record,
                ",\"ordinaryCloseRequestStartedMs\":{},\"ordinaryCloseDeadlineMs\":{}}}",
                self.request_started_ms, self.deadline_ms
            );
        }
        record
    }
}
pub(crate) fn dispatch_close_deadline(
    pending: bool,
    deadline: Option<CloseDeadline>,
    now: u64,
    fence: impl FnOnce(),
) -> bool {
    if pending && deadline.is_none_or(|deadline| deadline.expired(now)) {
        fence();
        true
    } else {
        false
    }
}

#[cfg(test)]
#[path = "editor_close_deadline_tests.rs"]
mod tests;
