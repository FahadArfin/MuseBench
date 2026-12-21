impl super::super::SavedTraySnapshot {
    /// A click acknowledges only the unread IDs shown for the task that actually opened.
    pub fn mark_opened(
        &self,
        profile: Arc<OrdinaryProfile>,
        task: &str,
        ids: &[String],
        owners: &[SavedChatNavigation],
        deadline: Instant,
    ) -> Result<()> {
        if ids.is_empty() {
            return Ok(());
        }
        let project = self.project(task).ok_or(Stale)?;
        let shown = self
            .menu
            .unread
            .iter()
            .find(|r| r.task_id == task)
            .ok_or(Stale)?;
        if shown.activity_ids != ids || ids.len() > 200 {
            return Err(Stale);
        }
        let roots = OrdinarySourceRoots::prepare(profile)?;
        let write = || {
            let check = |db: &Connection| -> Result<String> {
                let root = checked_root(db, project, task)?;
                let selected:bool=db.query_row("SELECT json->>'$.activeProject.id'=?1 AND json->>'$.task.id'=?2 FROM app WHERE id=1",params![project,task],|r|r.get(0))?;
                if !selected {
                    return Err(Stale);
                }
                Ok(root)
            };
            let (file, stamp, epoch, root) = read_closed_db(&roots, deadline, check)?;
            let held = roots.hold_project_workspace(&root)?;
            commit_closed(
                &roots,
                file,
                &stamp,
                epoch,
                deadline,
                |db| {
                    if check(db)? != root {
                        return Err(Stale);
                    }
                    let at: String = db.query_row("SELECT strftime('%Y-%m-%dT%H:%M:%fZ','now')", [], |r| r.get(0))?;
                    let mut set = db.prepare(
                        "UPDATE activity_inbox SET read_at=?3 WHERE id=?1 AND task_id=?2 AND read_at IS NULL
                            AND at>=strftime('%Y-%m-%dT%H:%M:%fZ','now','-30 days')
                            AND id IN (SELECT id FROM activity_inbox ORDER BY at DESC,rowid DESC LIMIT 200)",
                    )?;
                    for id in ids {
                        if set.execute(params![id, task, at])? != 1 { return Err(Stale); }
                    }
                    Ok(())
                },
                || Ok(roots.check_project_workspace(&held)?),
            )?;
            Ok(())
        };
        if owners.is_empty() {
            write()
        } else {
            SavedChatNavigation::with_owners_write(owners, &roots, deadline, |_| write())
        }
    }
}
