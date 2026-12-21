use super::*;

impl OrdinarySavedSchedules {
    /// Explicitly review one already-uncertain original history entry. This
    /// records only the matching native orphan outcome; it never runs a task.
    pub fn recover_uncertain_chat(
        &self,
        index: usize,
        outcome: usize,
        deadline: Instant,
    ) -> Result<()> {
        let row = self.rows.get(index).ok_or(Stale)?;
        let _slot = super::super::exec_turn::scheduled_recovery_slot(&self.roots)?;
        let folder = folder_identity(&self.roots, &self.workspace, &self.root)?;
        let (expected, epoch) = commit_closed(
            &self.roots,
            self.file,
            &self.stamp,
            self.epoch,
            deadline,
            |db| {
                if selection(db, &self.project, self.task.as_deref())?
                    != (self.root.clone(), self.app_digest)
                {
                    return Err(Stale);
                }
                let raw:String=db.query_row("SELECT json FROM code_schedules WHERE id=?1 AND length(CAST(json AS BLOB))<=262144",[&row.id],|r|r.get(0)).optional()?.ok_or(Stale)?;
                if <[u8; 32]>::from(Sha256::digest(raw.as_bytes())) != row.digest {
                    return Err(Stale);
                }
                let value: Value = serde_json::from_str(&raw).map_err(|_| Unsupported)?;
                if value["root"] != self.root || !folder.matches(&value["rootIdentity"]) {
                    return Err(Stale);
                }
            if !value["active"].is_null() {
                return Err(Stale);
            }
                let run = value["history"]
                    .as_array()
                    .and_then(|v| v.get(outcome))
                    .ok_or(Stale)?;
                if run["status"] != "uncertain" || run["taskId"].is_null() {
                    return Err(Unsupported);
                }
                super::super::exec_turn::recover_schedule_in_transaction(
                    db,
                    &self.project,
                    &row.id,
                    run,
                )?;
                Ok(raw)
            },
            || {
                self.roots
                    .check_project_workspace(&self.workspace)
                    .map_err(Into::into)
            },
        )?;
        let (file, _, actual_epoch, actual) = read_closed_db(&self.roots, deadline, |db| {
            Ok(db
                .query_row(
                    "SELECT json FROM code_schedules WHERE id=?1",
                    [&row.id],
                    |r| r.get::<_, String>(0),
                )
                .optional()?)
        })
        .map_err(|_| Unknown)?;
        if file != self.file
            || epoch != actual_epoch
            || actual.as_deref() != Some(expected.as_str())
        {
            return Err(Unknown);
        }
        Ok(())
    }
}
