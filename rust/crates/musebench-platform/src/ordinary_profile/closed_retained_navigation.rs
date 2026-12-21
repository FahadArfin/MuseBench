// Selection authority comes only from live in-process owners. Re-read their
// original rows inside the same transaction that switches the active chat.
fn live_task<'a>(
    held: &'a [SavedNavigationBinding],
    project: Option<&str>,
    task: Option<&str>,
) -> Option<&'a SavedNavigationBinding> {
    held.iter()
        .find(|b| Some(b.project.as_str()) == project && Some(b.task.as_str()) == task)
}
fn check_navigation_bindings(
    db: &Connection,
    state: &Value,
    held: &[SavedNavigationBinding],
) -> Result<()> {
    if held.is_empty() {
        return if ledger_idle(db)? {
            Ok(())
        } else {
            Err(Unsupported)
        };
    }
    super::exec_turn::check_live_chat_rows(db, held)?;
    for binding in held {
        let (project,task):(String,String)=db.query_row(
            "SELECT p.json,t.json FROM projects p JOIN tasks t ON t.id=?2 WHERE p.id=?1 AND length(CAST(p.json AS BLOB))<=524288 AND length(CAST(t.json AS BLOB))<=?3",
            params![binding.project,binding.task,MEMBERS_LIMIT],|r|Ok((r.get(0)?,r.get(1)?))).optional()?.ok_or(Stale)?;
        let project = json_value(&project)?;
        let task = json_value(&task)?;
        let visible = state["tasks"].as_array().ok_or(Unsupported)?;
        let mut rows = visible.iter().filter(|r| r["id"] == binding.task);
        let summary = rows.next().ok_or(Stale)?;
        if rows.next().is_some()
            || summary["projectId"] != binding.project
            || summary["updatedAt"] != task["updatedAt"]
            || task["id"] != binding.task
            || task["projectId"] != binding.project
            || task["mode"] != "muse"
            || task["archived"] == true
            || project["id"] != binding.project
            || project["root"] != binding.root
            || !state["projects"].as_array().is_some_and(|ps| {
                ps.iter()
                    .filter(|p| p["id"] == binding.project)
                    .eq([&project])
            })
        {
            return Err(Stale);
        }
        if let Some(session) = &binding.session_id {
            let link = &task["nativeSession"];
            if link["id"] != *session || link["root"] != binding.root || link["transport"] != "msp"
            {
                return Err(Stale);
            }
        }
        let runs = task["runs"].as_array().ok_or(Unsupported)?;
        if runs.len() > 40
            || runs.iter().any(|r| {
                !matches!(
                    r["status"].as_str(),
                    Some("completed" | "failed" | "cancelled" | "interrupted")
                ) && (binding.prompt.is_none() || r["id"].as_str() != binding.prompt.as_deref())
            })
        {
            return Err(Unsupported);
        }
        let Some(prompt) = binding.prompt.as_deref() else {
            continue;
        };
        let receipt:String=db.query_row("SELECT json FROM execution_receipts WHERE task_id=?1 AND id=?2 AND length(CAST(json AS BLOB))<=65536",
            params![binding.task,prompt],|r|r.get(0)).optional()?.ok_or(Stale)?;
        let receipt = json_value(&receipt)?;
        let mut matches = runs
            .iter()
            .filter(|r| r["id"] == prompt || r["promptId"] == prompt);
        let run = matches.next().ok_or(Stale)?;
        if matches.next().is_some()
            || run["id"] != prompt
            || run["promptId"] != prompt
            || !matches!(
                run["status"].as_str(),
                Some("queued" | "working" | "waiting")
            )
            || receipt["taskId"] != binding.task
            || receipt["id"] != prompt
            || !matches!(
                receipt["phase"].as_str(),
                Some("intent" | "dispatched" | "running")
            )
            || receipt["result"] != "unknown"
            || matches!(
                receipt["cleanup"].as_str(),
                Some("pending" | "unknown" | "unconfirmed")
            )
            || matches!(receipt["delivery"].as_str(), Some("submitted" | "unknown"))
        {
            return Err(Stale);
        }
        if let Some(session) = &binding.session_id {
            if receipt["phase"] != "running"
                || receipt["nativeSessionId"] != *session
                || !run["runId"].is_string()
                || run["runId"] != receipt["runId"]
            {
                return Err(Stale);
            }
        } else {
            let origin = &receipt["nativeRecovery"];
            if receipt["nativeConcurrentDraft"] != true
                || origin["version"] != 1
                || origin["owner"] != "musebench-gpui-restricted-exec"
                || origin["projectId"] != binding.project
                || origin["taskId"] != binding.task
                || origin["root"] != binding.root
                || origin["promptId"] != prompt
            {
                return Err(Stale);
            }
        }
        let capture:Option<Option<String>>=db.query_row("SELECT CASE WHEN length(CAST(json AS BLOB))<=?3 THEN json END FROM run_changes WHERE task_id=?1 AND run_id=?2",
            params![binding.task,prompt,MEMBERS_LIMIT],|r|r.get(0)).optional()?;
        match capture {
            Some(Some(raw)) => {
                let change = json_value(&raw)?;
                let capture_matches = match change["status"].as_str() {
                    Some("pending") => change["root"] == binding.root,
                    // The original restart path can retire a capture before a retained
                    // peer proves that its turn is still running. Its receipt stays live.
                    Some("complete") if binding.session_id.is_some() => change["root"] == binding.root,
                    Some("unavailable") if binding.session_id.is_some() => change["root"].is_null(),
                    _ => false,
                };
                if change["taskId"] != binding.task || change["runId"] != prompt || !capture_matches {
                    return Err(Stale);
                }
            }
            Some(None) => return Err(Unsupported),
            None if binding.session_id.is_none() => return Err(Stale),
            None => {}
        }
    }
    Ok(())
}

impl OrdinarySavedNavigation {
    pub fn select_listed_chat(profile: Arc<OrdinaryProfile>, previous_project: Option<&str>,
        previous_task: Option<&str>, row:&crate::ordinary_profile::SidebarChat,
        owners:&[SavedChatNavigation], deadline:Instant) -> Result<()> {
        let roots=OrdinarySourceRoots::prepare(profile)?;
        let select=|held:&[SavedNavigationBinding]|{
            let task=Self::apply_scoped(&roots,previous_project,previous_task,&row.project_id,
                Operation::Select(Some(&row.id),Some(&row.updated_at)),None,held,deadline)?;
            if task.as_ref()!=Some(&row.id){return Err(Unknown);}
            Ok(())
        };
        if owners.is_empty() {select(&[])}
        else {SavedChatNavigation::with_owners_write(owners,&roots,deadline,select)}
    }

    pub fn select_retained(
        profile: Arc<OrdinaryProfile>,
        previous_project: Option<&str>,
        previous_task: Option<&str>,
        project: &str,
        task: Option<&str>,
        owners: &[SavedChatNavigation],
        deadline: Instant,
    ) -> Result<()> {
        let roots = OrdinarySourceRoots::prepare(profile)?;
        SavedChatNavigation::with_owners_write(owners, &roots, deadline, |held| {
            Self::apply_scoped(
                &roots,
                previous_project,
                previous_task,
                project,
                Operation::Select(task, None),
                None,
                held,
                deadline,
            )
            .map(|_| ())
        })
    }
}

impl OrdinarySavedComposer {
    pub fn save_text_with_owners(
        &mut self,
        text: &str,
        mode: &str,
        owners: &[SavedChatNavigation],
        deadline: Instant,
    ) -> Result<()> {
        if self.poisoned {
            return Err(Unknown);
        }
        let roots = self.roots.clone();
        SavedChatNavigation::with_owners_write(owners, &roots, deadline, |held| {
            if live_task(held, Some(&self.project), Some(&self.task)).is_some() {
                return Err(Unsupported);
            }
            let (file, stamp, epoch, now) = read_closed_db(&roots, deadline, |db| {
                no_pending_session_open(&roots)?;
                let source = target_for_navigation(
                    db,
                    Some(&self.project),
                    Some(&self.task),
                    &self.project,
                    &Operation::Select(Some(&self.task), None),
                    true,
                    held,
                )?;
                if source.task.is_none() {
                    return Err(Stale);
                }
                read_basis(db, &self.project, &self.task)
            })?;
            // An owned sibling may have advanced the app projection while the
            // user typed. Only the target's exact reviewed task and draft may be saved.
            if file != self.file
                || now.project_root != self.basis.project_root
                || now.task != self.basis.task
                || now.raw != self.basis.raw
            {
                return Err(Stale);
            }
            self.basis = now;
            self.epoch = epoch;
            self.stamp = stamp;
            self.save_text(text, mode, deadline)
        })
    }
}
