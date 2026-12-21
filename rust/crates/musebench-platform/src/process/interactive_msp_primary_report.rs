#[derive(Default)]
pub(super) struct ReportChain {
    owned: Vec<String>,
    waiting: bool,
    watch: bool,
    late: bool,
}
impl ReportChain {
    pub(super) fn root(&mut self, turn: &str) {
        self.owned.clear();
        self.owned.push(turn.to_owned());
        self.waiting = false;
        self.watch = false;
        self.late = false;
    }
    pub(super) fn foreground(&self) -> Option<&str> {
        self.owned.last().map(String::as_str)
    }
    pub(super) fn waiting(&self) -> bool {
        self.waiting
    }
}
impl PrimaryTracker {
    pub(super) fn active_root<'a>(&'a self, active: Option<&'a str>) -> Option<&'a str> {
        let foreground = active?;
        if self.receipt.is_none() && self.resumed.is_none() {
            // The initial restored foreground is independently bound to its original saved run.
            return Some(foreground);
        }
        if self.terminal || self.report.waiting || self.report.foreground() != Some(foreground) {
            return None;
        }
        self.report.owned.first().map(String::as_str)
    }
    pub(super) fn watch_completed(&mut self, peer: &Handshake) {
        self.report.watch =
            self.status == Some("completed") && peer.observed_primary_child(&self.report.owned);
    }
    pub(super) fn hold_report(&mut self, peer: &Handshake) -> Result<(), ProcessError> {
        if !self.terminal || !peer.observed_primary_child(&self.report.owned) {
            return Err(ProcessError::Rejected);
        }
        self.report.waiting = true;
        self.terminal = false;
        self.status = Some("running");
        Ok(())
    }
    pub(super) fn reporting(
        &mut self,
        peer: &mut Handshake,
        value: &Value,
    ) -> Result<Option<String>, ProcessError> {
        if !(self.report.waiting || self.terminal && self.report.watch)
            || value["method"] != "turn/started"
            || self
                .receipt
                .as_ref()
                .map(|r| r.session.as_str())
                .or_else(|| self.resumed.as_ref().map(|r| r.session.as_str()))
                .is_none_or(|session| value["params"]["sessionId"] != session)
        {
            return Ok(None);
        }
        let p = &value["params"];
        if p["viewCursor"].as_str().is_some_and(|c| {
            self.seen
                .contains_key(&format!("{:x}", Sha256::digest(c.as_bytes())))
        }) {
            // The ordinary cursor fold below verifies identical delivery versus conflict.
            return Ok(None);
        }
        let prior = self.report.foreground().ok_or(ProcessError::Rejected)?;
        let turn = peer
            .observe_primary_report(prior, &self.report.owned, value)
            .map_err(|_| ProcessError::Rejected)?;
        if self.historical_turns.contains(&turn)
            || self.turns.len() >= 128
            || !self.turns.insert(turn.clone())
        {
            return Err(ProcessError::Rejected);
        }
        if self.terminal {
            self.report.late = true;
            self.terminal = false;
            self.terminal_published = false;
        }
        self.report.watch = false;
        self.report.owned.push(turn.clone());
        self.report.waiting = false;
        self.status = Some("running");
        self.terminal_reason = None;
        self.finish_notice = None;
        Ok(Some(turn))
    }
}
