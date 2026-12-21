// List only retained changes from this chat and its current project root.
// The chooser never receives source text. Opening a choice must still go
// through the normal revision-bound index and file content readers.
impl OrdinarySavedReports {
    pub fn file_history(
        profile: Arc<OrdinaryProfile>, project: &str, task: &str, path: &str, deadline: Instant,
    ) -> Result<Vec<(SavedReportRun, String)>> {
        if !valid_id(project) || !valid_id(task) || !valid_path(path) {
            return Err(Unsupported);
        }
        let roots = OrdinarySourceRoots::prepare(profile)?;
        crate::storage::verify_migration_profile_ready(&roots).map_err(|_| Unsupported)?;
        let database = database_file(&roots, 3)?;
        let identity = file_identity(&database)?;
        let result = roots.read_existing_task_snapshot(task, deadline, |db| -> Result<_> {
            let (raw, root) = history_tools::selected(db, project, task)?;
            let workspace = roots.hold_project_workspace(&root)?;
            let record: Value = serde_json::from_str(&raw).map_err(|_| Unsupported)?;
            let runs = match record.get("runs") {
                Some(Value::Array(runs)) if runs.len() <= 2048 => runs.as_slice(),
                None | Some(Value::Null) => &[],
                _ => return Err(Unsupported),
            };
            let mut query = db.prepare(
                "SELECT run_id, CASE WHEN length(CAST(json AS BLOB)) <= 16777216 THEN json END
                 FROM run_changes WHERE task_id=?1 ORDER BY rowid DESC LIMIT 20"
            )?;
            let mut rows = query.query([task])?;
            let mut choices = Vec::new();
            while let Some(row) = rows.next()? {
                if Instant::now() >= deadline { return Err(Stale); }
                let id: String = row.get(0)?;
                if !valid_id(&id) { return Err(Stale); }
                let mut matching = runs.iter().filter(|r| r["id"] == id.as_str());
                let Some(run) = matching.next() else { continue };
                if matching.next().is_some() { return Err(Stale); }
                let Some(raw) = row.get::<_, Option<String>>(1)? else { continue };
                let saved: Value = serde_json::from_str(&raw).map_err(|_| Unsupported)?;
                if saved["taskId"] != task || saved["runId"] != id.as_str() { return Err(Stale); }
                if saved["status"] != "complete" || saved["root"] != root { continue; }
                let mut matches = summaries(&saved)?.iter().filter(|r| r["path"] == path);
                let Some(summary) = matches.next() else { continue };
                if matches.next().is_some() { return Err(Stale); }
                let file = file_item(&saved, summary)?;
                let revision = digest(&saved["revision"])?;
                choices.push((SavedReportRun {
                    id,
                    status: file.status,
                    prompt: run["prompt"].as_str().unwrap_or("").chars().take(92)
                        .map(|c| if c.is_control() { ' ' } else { c }).collect(),
                    time: bounded(&saved["capturedAt"], 64)
                        .or_else(|| bounded(&run["startedAt"], 64)).unwrap_or("").into(),
                }, revision.to_owned()));
            }
            roots.check_project_workspace(&workspace)?;
            if Instant::now() >= deadline { return Err(Stale); }
            Ok(choices)
        })?.ok_or(Stale)??;
        check_regular(&database_file(&roots, 3)?, identity)?;
        crate::storage::verify_migration_profile_ready(&roots).map_err(|_| Unsupported)?;
        Ok(result)
    }
}
