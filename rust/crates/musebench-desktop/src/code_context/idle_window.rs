//! Bounded UI-local observation window, not source or presentation authority.
// Only its parent retained-view owner supplies observations. The fixed deadline
// is separate from the raw callback time; gaps are never filled retrospectively.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct IdleWindow {
    pub start_ms: u64,
    pub end_observation_ms: Option<u64>,
    pub maximum_gap_ms: u64,
    pub observations: u16,
    pub failure: Option<&'static str>,
    last_ms: u64,
    last_callback_ms: u64,
    deadline_ms: u64,
    latest_end_ms: u64,
}
impl IdleWindow {
    pub(super) fn new(start_ms: u64) -> Result<Self, &'static str> {
        let deadline_ms = start_ms
            .checked_add(120000)
            .ok_or("idle deadline overflow")?;
        let latest_end_ms = deadline_ms
            .checked_add(5000)
            .ok_or("idle allowance overflow")?;
        Ok(Self {
            start_ms,
            end_observation_ms: None,
            maximum_gap_ms: 0,
            observations: 1,
            failure: None,
            last_ms: start_ms,
            last_callback_ms: start_ms,
            deadline_ms,
            latest_end_ms,
        })
    }
    pub(super) fn observe(&mut self, now: u64, current: bool) -> Result<bool, &'static str> {
        if let Some(reason) = self.failure {
            return Err(reason);
        }
        if self.end_observation_ms.is_some() {
            return Ok(true);
        }
        if now < self.last_callback_ms {
            return Err(self.fail("idle clock rolled back"));
        }
        self.last_callback_ms = now;
        let gap = now - self.last_ms;
        self.maximum_gap_ms = self.maximum_gap_ms.max(gap);
        if gap > 5000 {
            return Err(self.fail("idle observation gap exceeded"));
        }
        if now > self.latest_end_ms {
            return Err(self.fail("idle end observation overdue"));
        }
        if !current {
            return Err(self.fail("retained idle view changed or unavailable"));
        }
        // Validate every callback, but retain at most four samples per second
        // plus the actual callback that closes the fixed observation window.
        if gap >= 250 || now >= self.deadline_ms {
            if self.observations == 2048 {
                return Err(self.fail("idle observation limit"));
            }
            self.observations += 1;
            self.last_ms = now;
        }
        if now >= self.deadline_ms {
            self.end_observation_ms = Some(now);
            return Ok(true);
        }
        Ok(false)
    }
    pub(super) fn fail(&mut self, reason: &'static str) -> &'static str {
        self.failure.get_or_insert(reason);
        self.failure.unwrap()
    }
}

#[cfg(test)]
#[path = "idle_window_tests.rs"]
mod tests;
