use super::super::chat_leases::ChatLease;
use super::super::chat_transactions::ChatTransaction;
use super::*;

/// Read exactly the held task, including its original draft, regardless of which
/// window selection is projected in app.json. Both selected and unselected tasks
/// must still agree with the same original project and summary records.
pub(super) fn task_rows(db: &Connection, project: &str, task: &str) -> Result<Rows> {
    current_schema(db)?;
    let (app,t,p):(String,String,String)=db.query_row(
        "SELECT a.json,t.json,p.json FROM app a JOIN tasks t ON t.id=?1 JOIN projects p ON p.id=?2 WHERE a.id=1 AND json_extract(t.json,'$.projectId')=p.id AND length(CAST(a.json AS BLOB))<=?3 AND length(CAST(t.json AS BLOB))<=?3 AND length(CAST(p.json AS BLOB))<=?3",
        params![task,project,MEMBERS_LIMIT],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional()?.ok_or(Stale)?;
    let a = parse(&app)?;
    let target = parse(&t)?;
    let owner = parse(&p)?;
    let selected = a["task"]["id"] == task;
    if target["id"] != task
        || target["projectId"] != project
        || owner["id"] != project
        || selected
            && (a["task"] != target
                || !OrdinarySourceRoots::selected_project_matches(&a["activeProject"], &owner))
        || !a["projects"]
            .as_array()
            .is_some_and(|ps| ps.iter().filter(|p| p["id"] == project).eq([&owner]))
        || !a["tasks"].as_array().is_some_and(|ts| {
            let mut matching = ts.iter().filter(|s| s["id"] == task);
            matching
                .next()
                .is_some_and(|s| s["projectId"] == project && s["updatedAt"] == target["updatedAt"])
                && matching.next().is_none()
        })
    {
        return Err(Stale);
    }
    let raw:Option<Option<String>>=db.query_row("SELECT CASE WHEN length(CAST(json AS BLOB))<=?2 THEN json END FROM code_drafts WHERE draft_key=?1",params![format!("{project}:{task}"),DRAFT_LIMIT],|r|r.get(0)).optional()?;
    let draft = raw.map(|v| v.ok_or(Unsupported)).transpose()?;
    Ok(Rows {
        app,
        task: t,
        project: p,
        draft,
        background: !selected,
    })
}
fn unchanged(old: &Rows, now: &Rows) -> Result<()> {
    if old.task != now.task
        || old.project != now.project
        || old.draft != now.draft
        || parse(&old.app)?["memories"] != parse(&now.app)?["memories"]
    {
        return Err(Stale);
    }
    Ok(())
}
/// Only a live exact owner excuses an unfinished original ledger row. Unknown
/// settled receipts and captures without the corresponding live prompt fence
/// the whole group, including after process restart.
pub(super) fn check_active(db: &Connection, bindings: &[SavedNavigationBinding]) -> Result<()> {
    let mut stmt=db.prepare("SELECT task_id,id,CASE WHEN length(CAST(json AS BLOB))<=524288 THEN json END FROM execution_receipts WHERE json_extract(json,'$.phase') IS NOT 'settled' OR json_extract(json,'$.result') IS 'unknown' OR json_extract(json,'$.delivery') IN ('submitted','unknown') OR json_extract(json,'$.cleanup') IN ('unknown','pending','unconfirmed') LIMIT 5")?;
    let mut pending = stmt.query([])?;
    while let Some(row) = pending.next()? {
        let task: String = row.get(0)?;
        let prompt: String = row.get(1)?;
        let raw: String = row.get(2)?;
        let r = parse(&raw)?;
        let owner = bindings
            .iter()
            .find(|b| b.task == task && b.prompt.as_deref() == Some(prompt.as_str()))
            .ok_or(Unsupported)?;
        if r["id"] != prompt || r["taskId"] != task || r["phase"] == "settled" {
            return Err(Unsupported);
        }
        if owner.session_id.is_none()
            && (r["nativeConcurrentDraft"] != true
                || r["nativeRecovery"]["projectId"] != owner.project
                || r["nativeRecovery"]["root"] != owner.root
                || r["nativeRecovery"]["promptId"] != prompt)
        {
            return Err(Unsupported);
        }
    }
    let mut stmt=db.prepare("SELECT task_id,run_id FROM run_changes WHERE json_extract(json,'$.status')='pending' LIMIT 5")?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let task: String = row.get(0)?;
        let id: String = row.get(1)?;
        if !bindings
            .iter()
            .any(|b| b.task == task && b.prompt.as_deref() == Some(&id))
        {
            return Err(Unsupported);
        }
    }
    Ok(())
}
impl SavedExecReview {
    pub fn is_background_eligible(&self) -> bool {
        self.input.queued.is_none()
            && self.input.goal.is_none()
            && self.source.scheduled.is_none()
            && matches!(
                self.input.mode,
                RestrictedTurnMode::ChatNoShell | RestrictedTurnMode::Plan
            )
            && self.input.approval == "ask"
            && (self.source.rows.draft.is_some() || self.mobile.is_some())
    }
    /// A handle stays inactive until the verified worker publishes a durable
    /// intent for this exact draft. An executable choice alone cannot activate it.
    pub fn enable_background_navigation(&mut self) -> Result<SavedChatNavigation> {
        if !self.is_background_eligible() || self.navigation.is_some() {
            return Err(Unsupported);
        }
        let grant = SavedChatNavigation::default();
        self.navigation = Some(grant.clone());
        Ok(grant)
    }
    pub(crate) fn admit_connected_draft(
        &mut self,
        conn: &crate::process::SavedRestrictedConnection,
    ) -> Result<()> {
        if self.navigation.is_some() {
            if !self.is_background_eligible()
                || !conn.matches_goal(
                    &self.profile(),
                    &self.input.project_id,
                    &self.input.task_id,
                    &self.input.workspace_root,
                )
            {
                return Err(Stale);
            }
            self.navigation_admitted = true;
        }
        Ok(())
    }
    /// Single-use CLI picks run the same draft transaction after the worker
    /// verifies the selected project, executable, environment and readiness.
    /// Only plain, local, shell-disabled chat can park without a connection.
    pub(crate) fn admit_checked_chat_draft(&mut self, verified_root: &str) -> Result<()> {
        if self.navigation.is_some() {
            if !self.can_chat_only() || self.input.workspace_root != verified_root {
                return Err(Stale);
            }
            self.navigation_admitted = true;
        }
        Ok(())
    }
    pub(super) fn claim_draft(&mut self, deadline: Instant) -> Result<ChatTransaction> {
        if !self.navigation_admitted || !self.is_background_eligible() {
            return Err(Unsupported);
        }
        let s = &mut self.source;
        let lease = ChatLease::acquire(&s.roots, s.workspace.clone(), &s.project, &s.task)?;
        let tx = ChatTransaction::attach(&s.roots, lease, &self.input.workspace_root, deadline)?;
        tx.knows_review(&s.roots, s.file, &s.stamp, s.epoch, deadline)?;
        s.transaction = Some(tx.clone());
        Ok(tx)
    }
}
impl Source {
    pub(super) fn parallel_current(&self, tx: &ChatTransaction, deadline: Instant) -> Result<()> {
        tx.with_read(&self.roots, deadline, |_| {
            self.roots.check_project_workspace(&self.workspace)?;
            let (id, _, _, now) = read_closed_db(&self.roots, deadline, |db| {
                task_rows(db, &self.project, &self.task)
            })?;
            if id != self.file {
                return Err(Stale);
            }
            unchanged(&self.rows, &now)
        })
    }
    pub(super) fn parallel_edit(
        &mut self,
        tx: &ChatTransaction,
        deadline: Instant,
        edit: impl FnOnce(&Connection, &Rows) -> Result<()>,
    ) -> Result<()> {
        let roots = self.roots.clone();
        tx.with_write(&roots, deadline, |bindings| {
            let (file, stamp, epoch, before) = read_closed_db(&roots, deadline, |db| {
                task_rows(db, &self.project, &self.task)
            }).inspect_err(|_e| {
                #[cfg(feature = "private-window-tests")]
                eprintln!("private saved turn preimage read: {_e:?}");
            })?;
            if file != self.file {
                return Err(Stale);
            }
            unchanged(&self.rows, &before).inspect_err(|_e| {
                #[cfg(feature = "private-window-tests")]
                eprintln!("private saved turn changed preimage: task={}, project={}, draft={}", self.rows.task != before.task, self.rows.project != before.project, self.rows.draft != before.draft);
            })?;
            // The first durable intent is always created on the still-selected
            // task. Later progress may project only this task's background row.
            let our = bindings
                .iter()
                .find(|b| b.project == self.project && b.task == self.task)
                .ok_or(Stale)?;
            if our.prompt.is_none() && before.background {
                return Err(Stale);
            }
            let (post, next) = commit_closed(
                &roots,
                file,
                &stamp,
                epoch,
                deadline,
                |db| {
                    let now = task_rows(db, &self.project, &self.task)?;
                    if now != before {
                        return Err(Stale);
                    }
                    if our.prompt.is_none() {
                        super::super::navigation::no_pending_session_open(&roots)?;
                        check_active(db, bindings)?;
                    }
                    edit(db, &now)?;
                    task_rows(db, &self.project, &self.task)
                },
                || Ok(roots.check_project_workspace(&self.workspace)?),
            ).inspect_err(|_e| {
                #[cfg(feature = "private-window-tests")]
                eprintln!("private saved turn transaction: {_e:?}");
            })?;
            let (id, stamp, epoch, actual) = read_closed_db(&roots, deadline, |db| {
                task_rows(db, &self.project, &self.task)
            })
            .map_err(|_e| {
                #[cfg(feature = "private-window-tests")]
                eprintln!("private saved turn postimage read: {_e:?}");
                Unknown
            })?;
            if file != id || epoch != next || post != actual {
                return Err(Unknown);
            }
            self.rows = actual;
            self.stamp = stamp;
            self.epoch = epoch;
            Ok(())
        })
    }
}
