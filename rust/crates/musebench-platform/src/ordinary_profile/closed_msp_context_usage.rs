use super::*;
use crate::native_context_usage::{normalize, original_value, SavedContextUsage};
use crate::process::{InteractiveContextUsage, InteractiveMspSession};

impl OrdinaryMspSession {
    pub fn observe_context_usage(
        &mut self,
        peer: &InteractiveMspSession,
        update: &InteractiveContextUsage,
        deadline: Instant,
    ) -> Result<Option<SavedContextUsage>> {
        self.assert_current(deadline)?;
        let opened = peer.opened();
        if !opened.verified_binding()
            || !update.from_peer(peer)
            || opened.command_id != self.opening_command
            || opened.session_id != self.id
            || opened.project != self.project_id()
            || opened.task != self.task_id()
            || update.sequence() <= self.usage_sequence
        {
            return Err(Stale);
        }
        let observed = update.reading();
        if observed.is_none() && self.task_record()?["nativeContextUsage"].is_null() {
            self.usage_sequence = update.sequence();
            return Ok(None);
        }
        let mut applied = None;
        self.source.edit(
            deadline,
            |db, t| {
                let normalized = match &observed {
                    Some((epoch, value)) => {
                        let mut value = value.clone();
                        let at: String = db.query_row(
                            "SELECT strftime('%Y-%m-%dT%H:%M:%fZ',? / 1000.0,'unixepoch')",
                            [epoch],
                            |r| r.get(0),
                        )?;
                        value["observedAt"] = json!(at);
                        let mut reading = normalize(db, &value)?.ok_or(Stale)?;
                        reading.connected = true;
                        Some(reading)
                    }
                    None => normalize(db, &t["nativeContextUsage"])?,
                };
                let replacement = original_value(normalized.clone());
                if t["nativeContextUsage"] != replacement {
                    t["nativeContextUsage"] = replacement;
                }
                applied = normalized;
                Ok(())
            },
            |_| Ok(()),
        )?;
        self.usage_sequence = update.sequence();
        Ok(applied)
    }

    pub fn disconnect_context_usage(&mut self, deadline: Instant) -> Result<()> {
        self.assert_current(deadline)?;
        let task = self.task_record()?;
        if task["nativeContextUsage"]["connected"] != true {
            return Ok(());
        }
        self.source.edit(
            deadline,
            |db, t| {
                let saved = normalize(db, &t["nativeContextUsage"])?;
                t["nativeContextUsage"] = original_value(saved);
                Ok(())
            },
            |_| Ok(()),
        )
    }
}
