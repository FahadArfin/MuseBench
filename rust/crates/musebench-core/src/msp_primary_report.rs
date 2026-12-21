use super::*;

impl Handshake {
    /// The foreground peer can speak again after reporting a child result. This
    /// observes an existing native turn and never builds an outbound command.
    pub fn observed_primary_child(&self, owned: &[String]) -> bool {
        self.opened_verified
            && self
                .opening
                .as_ref()
                .filter(|o| o.undisturbed())
                .and_then(|o| o.identity().ok())
                .is_some_and(|(parent, _)| self.children.has_reporting_child(parent, owned))
    }
    pub fn observe_primary_report(
        &mut self,
        prior: &str,
        owned: &[String],
        frame: &Value,
    ) -> Result<String, Error> {
        let p = &frame["params"];
        let child_turn = p["turnId"]
            .as_str()
            .filter(|s| {
                !s.is_empty() && s.encode_utf16().count() <= 200 && !s.chars().any(char::is_control)
            })
            .ok_or(Error::Protocol)?;
        let session = self.opening.as_ref().ok_or(Error::State)?.identity()?.0;
        if frame["jsonrpc"] != "2.0"
            || frame["method"] != "turn/started"
            || ["id", "error", "result"]
                .iter()
                .any(|k| frame.get(*k).is_some())
            || p["sessionId"] != session
            || p["commandId"] != child_turn
            || p["viewCursor"]
                .as_str()
                .is_none_or(|c| c.is_empty() || c.len() > 32768)
            || self
                .primary_turn
                .as_deref()
                .or_else(|| self.opening.as_ref()?.restored_active_turn())
                != Some(prior)
            || self.compaction.terminal.as_deref() != Some(prior)
            || owned.is_empty()
            || owned.len() >= 128
            || owned.iter().any(|id| id == child_turn)
            || !self.observed_primary_child(owned)
        {
            return Err(Error::State);
        }
        self.primary_turn = Some(child_turn.into());
        self.compaction.terminal = None;
        Ok(child_turn.into())
    }
}
