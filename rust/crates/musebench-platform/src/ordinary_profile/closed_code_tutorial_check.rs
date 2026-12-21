// The native lesson checks a fixed HTML/CSS sample. No project command is
// resolved or launched, and an unrelated project cannot request this receipt.
fn selection(db: &Connection, project: &str, task: &str) -> Result<Target> {
    let target = target_for_checkout(
        db,
        Some(project),
        Some(task),
        project,
        &Operation::Select(Some(task), None),
        true,
    )?;
    let record = target.task.as_ref().ok_or(Stale)?;
    let baseline = target.baseline.as_ref().ok_or(Stale)?;
    if target.project["demo"] != true
        || !target.project["worktree"].is_null()
        || !target.project["scripts"]
            .as_object()
            .is_some_and(|s| s.is_empty())
        || record["mode"] != "demo"
        || !record["nativeSession"].is_null()
        || !record["reviewContract"].is_null()
        || !record["validationRun"].is_null()
        || matches!(
            record["check"]["status"].as_str(),
            Some("running" | "unknown")
        )
        || !ledger_idle(db)?
        || OrdinarySavedNavigation::tutorial_filter_enabled(baseline) != Some(false)
        || record["baselineRevision"] != demo::revision(baseline)?
    {
        return Err(Unsupported);
    }
    let app = json_value(&target.app)?;
    let mut summaries = app["tasks"]
        .as_array()
        .ok_or(Stale)?
        .iter()
        .filter(|t| t["id"] == task);
    let summary = summaries.next().ok_or(Stale)?;
    if summaries.next().is_some()
        || summary["mode"] != "demo"
        || summary["projectId"] != project
        || summary["updatedAt"] != record["updatedAt"]
        || summary["runtimeComplete"] != record["runtimeComplete"]
        || summary["archived"] == true
        || app["activeProject"] != target.project
        || app["task"] != *record
    {
        return Err(Stale);
    }
    let raw: String = db.query_row("SELECT json FROM tasks WHERE id=?1", [task], |r| r.get(0))?;
    if !journal::eligible(db, &target.app, &raw, project, task)? {
        return Err(Unsupported);
    }
    Ok(target)
}

impl OrdinarySavedNavigation {
    pub fn tutorial_check(
        profile: Arc<OrdinaryProfile>,
        project: &str,
        task: &str,
        deadline: Instant,
    ) -> Result<SavedWorktreeSetupResult> {
        if !valid_id(project) || !valid_id(task) {
            return Err(Unsupported);
        }
        let roots = OrdinarySourceRoots::prepare(profile)?;
        demo::idle(&roots, deadline)?;
        let (file, stamp, epoch, target) =
            read_closed_db(&roots, deadline, |db| selection(db, project, task))?;
        let record = target.task.as_ref().ok_or(Stale)?;
        let path = target.project["root"].as_str().ok_or(Unsupported)?;
        let workspace = roots.hold_project_workspace(path)?;
        let [folder] = workspace.held.as_slice() else {
            return Err(Unsupported);
        };
        check_parent(&roots.handles.directories[2].facts, &folder.facts)?;
        let suffix = folder
            .facts
            .guid_path
            .rsplit('\\')
            .next()
            .and_then(|s| s.strip_prefix("tea-store-"))
            .ok_or(Unsupported)?;
        if suffix.len() != 8 || !suffix.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(Unsupported);
        }
        demo::inventory(folder)?;
        let source = source::SourceCapture::open(&roots, path, deadline)?;
        let files = &source.files_json;
        let revision = source.revision.as_str();
        if record["revision"] != revision
            || demo::revision(files)? != revision
            || source.scripts != target.project["scripts"]
        {
            return Err(Stale);
        }
        let enabled = Self::tutorial_filter_enabled(files).ok_or(Unsupported)?;
        if enabled && (record["planApproved"] != true || record["runtimeComplete"] != true) {
            return Err(Unsupported);
        }
        if !enabled && record["baselineRevision"] != revision {
            return Err(Stale);
        }
        let (passed, details) = Self::tutorial_checks(files)?;
        if passed && !enabled {
            return Err(Unsupported);
        }
        let log = format!("{details}\nSource revision {revision}");
        if log.encode_utf16().count() > 8000 {
            return Err(Unsupported);
        }
        let verify = || {
            demo::idle(&roots, deadline)?;
            roots.check_project_workspace(&workspace)?;
            check_parent(&roots.handles.directories[2].facts, &folder.facts)?;
            demo::inventory(folder)?;
            source.verify(&roots, deadline)
        };
        let ((id, expected), next) = commit_closed(
            &roots,
            file,
            &stamp,
            epoch,
            deadline,
            |db| {
                if selection(db, project, task)? != target {
                    return Err(Stale);
                }
                let id = journal::uuid(db)?;
                let mut expected = Value::Null;
                exec_turn::save_selected_check(db, project, task, |t| {
                    if &*t != record {
                        return Err(Stale);
                    }
                    project_check_record::tutorial(db, t, &id, revision, enabled, passed, &log)?;
                    expected = t["check"].clone();
                    Ok(())
                })?;
                Ok((id, expected))
            },
            || verify(),
        )?;
        // Read back both task projections, the receipt and its captured
        // output. A failed confirmation must never invite an automatic rerun.
        let status = if passed { "passed" } else { "failed" };
        let (actual, _, current, ()) = read_closed_db(&roots, deadline, |db| {
            let saved = selection(db, project, task)?;
            let t = saved.task.as_ref().ok_or(Unknown)?;
            if t["check"] != expected
                || t["checkReceipts"].as_array().and_then(|r| r.last()) != Some(&expected)
                || t["revision"] != revision
                || !db.query_row(
                    "SELECT EXISTS(SELECT 1 FROM captured_outputs WHERE task_id=?1 AND id=?2 AND status=?3 AND body=?4)",
                    params![task, id, status, log], |r| r.get::<_, bool>(0),
                )?
            {
                return Err(Unknown);
            }
            Ok(())
        }).map_err(|_| Unknown)?;
        if actual != file || current != next || verify().is_err() {
            return Err(Unknown);
        }
        Ok(SavedWorktreeSetupResult {
            task_id: task.to_owned(),
            check_id: id,
            status: status.to_owned(),
            log,
        })
    }
}
