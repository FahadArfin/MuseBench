impl OrdinaryMspReview {
    /// Forget only the stored native link of a disconnected, reviewed chat.
    /// Original execution receipts, conversation history, drafts and held queue
    /// entries remain available even when their native session is detached.
    pub fn start_fresh(self, deadline: Instant) -> Result<()> {
        self.remove_saved_session(deadline).map(|_| ())
    }
    pub(super) fn remove_saved_session(mut self, deadline: Instant) -> Result<Source> {
        let _slot = session_slot(&self.source.roots, true)?;
        self.source.attach_chat(deadline)?;
        self.source.current(deadline)?;
        if self.saved_session_id().is_none() || self.source.pending()?.is_some() {
            return Err(Stale);
        }
        let task_id = self.source.task.clone();
        self.source.edit_with_app(deadline, |db,task,app| {
            if task["nativeSession"].is_null() { return Err(Stale); }
            let active = task["runs"].as_array().is_some_and(|runs| runs.iter().any(|r|
                matches!(r["status"].as_str(),Some("working"|"waiting"|"starting"|"running"|"queued"|"pending"))));
            let open: bool = db.query_row(
                "SELECT EXISTS(SELECT 1 FROM execution_receipts WHERE task_id=?1 AND json_extract(json,'$.phase') IS NOT 'settled')
                     OR EXISTS(SELECT 1 FROM run_changes WHERE task_id=?1 AND json_extract(json,'$.status')='pending')",
                [&task_id], |row| row.get(0))?;
            if active || open { return Err(Unsupported); }
            // The exclusive session slot rules out another retained process. A surviving
            // opening marker or an uncertain cleanup is refused before this transaction.
            if !app["runtime"].is_object() { return Err(Unsupported); }
            app["runtime"]["cleanup"] = json!("confirmed");
            task["nativeSession"] = Value::Null;
            Ok(())
        }, |after| {
            let app:Value=serde_json::from_str(&after.app).map_err(|_| Unknown)?;
            if after.prior.is_none() && app["runtime"]["cleanup"]=="confirmed" { Ok(()) } else { Err(Unknown) }
        })?;
        Ok(self.source)
    }
}

impl OrdinaryMspReview {
    /// Observe a verified exec connection without completing or retiring another
    /// process's pending MSP opening during an access confirmation.
    pub(crate) fn read_restricted_access(profile: Arc<OrdinaryProfile>, project: &str, task: &str, deadline: Instant) -> Result<Self> {
        let source = Source::load_with(profile, project, task, deadline, SessionKind::RestrictedExec)?;
        let review = Self {source};
        review.require_disconnected_exec(deadline)?;
        Ok(review)
    }
    pub(crate) fn require_disconnected_exec(&self, deadline: Instant) -> Result<()> {
        self.source.current(deadline)?;
        if self.saved_session_id().is_some() || self.source.pending()?.is_some() {
            return Err(Stale);
        }
        Ok(())
    }
}
