impl SavedExecReview {
    /// Read the same selected draft, project revision and replay window used by
    /// a restricted turn. Never return the executable review or prepare a run.
    pub fn inspect_saved_context(
        profile: Arc<OrdinaryProfile>,
        project: &str,
        task: &str,
        deadline: Instant,
    ) -> Result<(String, Value)> {
        let review = Self::load(profile, project, task, deadline)?;
        let mut summary = review.prepared.summary;
        summary["sourceAudit"] = review.prepared.source_audit;
        summary["mode"] = json!(match review.input.mode {
            RestrictedTurnMode::ChatNoShell => "chat",
            RestrictedTurnMode::Plan => "plan",
            _ => return Err(Unsupported),
        });
        Ok((review.prepared.prompt, summary))
    }
}
