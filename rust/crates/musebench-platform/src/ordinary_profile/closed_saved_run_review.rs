// The original run_changes.reviewed value is SHA-256 over the compact JSON
// array [path,beforeHash,afterHash]. A missing side must remain JSON null.
fn run_file_token(row: &Value) -> Option<String> {
    let path = row["path"].as_str()?;
    if !valid_path(path) || path.encode_utf16().count() > 1024 || path.chars().any(|c| c < ' ') {
        return None;
    }
    let before = row.get("beforeHash")?;
    let after = row.get("afterHash")?;
    if before == after
        || (!before.is_null() && digest(before).is_err())
        || (!after.is_null() && digest(after).is_err())
    {
        return None;
    }
    let bytes = serde_json::to_vec(&(path, before, after)).ok()?;
    Some(format!("{:x}", Sha256::digest(bytes)))
}

fn current_run_file(row: &Value, source: &exec_turn::ReviewedCheckout) -> bool {
    let Some(path) = row["path"].as_str() else {
        return false;
    };
    let Some(files) = source.files().as_object() else {
        return false;
    };
    match files.get(path) {
        Some(current) => !row["afterHash"].is_null() && current["hash"] == row["afterHash"],
        None => row.get("afterHash").is_some_and(Value::is_null),
    }
}

fn reviewed_now(
    saved: &Value,
    item: &SavedReportFile,
    live: Option<&exec_turn::ReviewedCheckout>,
) -> bool {
    let (Some(source), Some(token)) = (live, &item.review_token) else {
        return false;
    };
    saved["reviewed"][item.path.as_str()].as_str() == Some(token.as_str())
        && details(saved, &item.path)
            .ok()
            .flatten()
            .is_some_and(|row| current_run_file(row, source))
}

fn feedback_source(row: &Value, side: SavedReportView) -> Result<(&'static str, &str, &str)> {
    if row["binary"] != false || row["omitted"] != false {
        return Err(Unsupported);
    }
    let (name, hash) = match side {
        SavedReportView::Before => ("before", digest(&row["beforeHash"])?),
        SavedReportView::After => ("after", digest(&row["afterHash"])?),
        SavedReportView::Changes => return Err(Unsupported),
    };
    let source = bounded(&row[name], 128 * 1024).ok_or(Unsupported)?;
    if format!("{:x}", Sha256::digest(source.as_bytes())) != hash {
        return Err(Stale);
    }
    Ok((name, hash, source))
}

fn feedback_line_numbers(source: &str, page: usize) -> Option<(usize, usize)> {
    let first = 1 + source
        .chars()
        .take(page.checked_mul(TEXT_CHARS)?)
        .filter(|c| *c == '\n')
        .count();
    let lines = source.split_terminator('\n').count();
    (first <= lines).then_some((first, lines))
}

fn run_idle(roots: &OrdinarySourceRoots) -> Result<()> {
    navigation::no_pending_session_open(roots)?;
    if roots
        .profile
        .schedule_runtime_in_use
        .load(Ordering::Acquire)
    {
        return Err(Unsupported);
    }
    Ok(())
}

fn selected_run(
    db: &Connection,
    project: &str,
    task: &str,
    root: &str,
    run: &str,
    revision: &str,
    path: &str,
    token: &str,
    source: &exec_turn::ReviewedCheckout,
) -> Result<(String, Value)> {
    let (_, state) = navigation::navigation_owner(db, Some(project), Some(task), true, &[])?;
    let (_, active_root) = history_tools::selected(db, project, task)?;
    if !valid_id(run)
        || run.chars().any(|c| c < ' ')
        || root != active_root
        || state["task"]["runs"].as_array().is_none_or(|runs| {
            runs.len() > 2048 || runs.iter().filter(|row| row["id"] == run).count() != 1
        })
    {
        return Err(Stale);
    }
    let raw: String = db.query_row(
        "SELECT json FROM run_changes WHERE task_id=?1 AND run_id=?2 AND octet_length(json)<=?3",
        params![task, run, MEMBERS_LIMIT], |r| r.get(0),
    ).optional()?.ok_or(Stale)?;
    let saved: Value = serde_json::from_str(&raw).map_err(|_| Unsupported)?;
    if saved["taskId"] != task
        || saved["runId"] != run
        || saved["root"] != root
        || saved["status"] != "complete"
        || digest(&saved["revision"])? != revision
    {
        return Err(Stale);
    }
    let mut matches = summaries(&saved)?
        .iter()
        .filter(|entry| entry["path"] == path);
    let item = file_item(&saved, matches.next().ok_or(Stale)?)?;
    let row = details(&saved, path)?.ok_or(Stale)?;
    if matches.next().is_some()
        || item.review_token.as_deref() != Some(token)
        || !current_run_file(row, source)
    {
        return Err(Stale);
    }
    // Cross-check summary, inline detail and both retained manifests.
    let before = version(&saved, path, false)?;
    let after = version(&saved, path, true)?;
    let status = match (&before, &after) {
        (Version::Missing, Version::Missing) => return Err(Stale),
        (Version::Missing, _) => "added",
        (_, Version::Missing) => "deleted",
        _ => "modified",
    };
    if status != item.status {
        return Err(Stale);
    }
    Ok((raw, saved))
}

impl OrdinarySavedComposer {
    // Use the draft owner's normal database fence even though this edit
    // modifies only run_changes. A successful mark refreshes its write lease
    // without saving, discarding or substituting any in-progress draft text.
    pub fn set_run_file_reviewed(
        &mut self,
        request: &SavedReportRequest,
        token: &str,
        reviewed: bool,
        deadline: Instant,
    ) -> Result<Vec<String>> {
        let SavedReportRequest::File {
            run,
            revision,
            path,
            ..
        } = request
        else {
            return Err(Unsupported);
        };
        let roots = self.roots.clone();
        run_idle(&roots)?;
        let source =
            exec_turn::ReviewedCheckout::observe(&roots, &self.basis.project_root, deadline)?;
        let mut marks = Vec::new();
        self.write_fenced(
            deadline,
            |db, basis, project, task| {
                let (raw, saved) = selected_run(
                    db,
                    project,
                    task,
                    &basis.project_root,
                    run,
                    revision,
                    path,
                    token,
                    &source,
                )?;
                let existing = saved["reviewed"].as_object().ok_or(Unsupported)?;
                if (existing.get(path).and_then(Value::as_str) == Some(token)) == reviewed {
                    return Err(Stale);
                }
                let mut next = serde_json::Map::new();
                for row in saved["files"].as_array().ok_or(Unsupported)? {
                    let Some(name) = row["path"].as_str() else {
                        return Err(Unsupported);
                    };
                    let Some(key) = run_file_token(row) else {
                        continue;
                    };
                    let keep = if name == path {
                        reviewed
                    } else {
                        existing.get(name).and_then(Value::as_str) == Some(key.as_str())
                            && current_run_file(row, &source)
                    };
                    if keep {
                        if next.insert(name.into(), Value::String(key)).is_some() {
                            return Err(Stale);
                        }
                        marks.push(name.to_owned());
                    }
                }
                // Never interpolate a file path into a JSON path expression.
                let next = Value::Object(next);
                let updated: String = db.query_row(
                    "SELECT json_set(?1,'$.reviewed',json(?2))",
                    params![raw, next.to_string()],
                    |row| row.get(0),
                )?;
                let mut expected = saved;
                expected["reviewed"] = next;
                if serde_json::from_str::<Value>(&updated).map_err(|_| Unsupported)? != expected {
                    return Err(Stale);
                }
                if updated.len() > MEMBERS_LIMIT as usize
                    || db.execute(
                        "UPDATE run_changes SET json=?1 WHERE task_id=?2 AND run_id=?3 AND json=?4",
                        params![updated, task, run, raw],
                    )? != 1
                {
                    return Err(Stale);
                }
                Ok(())
            },
            || {
                run_idle(&roots)?;
                source.verify(&roots, deadline)
            },
        )?;
        Ok(marks)
    }

    pub fn prepare_run_feedback(
        &self,
        request: &SavedReportRequest,
        token: &str,
        start: usize,
        end: usize,
        note: &str,
        deadline: Instant,
    ) -> Result<String> {
        let SavedReportRequest::File {
            run,
            revision,
            path,
            view,
            page,
        } = request
        else {
            return Err(Unsupported);
        };
        if self.poisoned
            || start == 0
            || end < start
            || end - start > 500
            || note.contains('\0')
            || note.trim().is_empty()
            || note.encode_utf16().count() > 4000
        {
            return Err(Unsupported);
        }
        run_idle(&self.roots)?;
        self.roots.check_project_workspace(&self.workspace)?;
        let source =
            exec_turn::ReviewedCheckout::observe(&self.roots, &self.basis.project_root, deadline)?;
        let (file, stamp, epoch, feedback) = read_closed_db(&self.roots, deadline, |db| {
            if read_basis(db, &self.project, &self.task)? != self.basis {
                return Err(Stale);
            }
            let (_, saved) = selected_run(
                db,
                &self.project,
                &self.task,
                &self.basis.project_root,
                run,
                revision,
                path,
                token,
                &source,
            )?;
            let row = details(&saved, path)?.ok_or(Stale)?;
            let (side, hash, text) = feedback_source(row, *view)?;
            let (_, last) = feedback_line_numbers(text, *page).ok_or(Stale)?;
            if end > last {
                return Err(Unsupported);
            }
            let quoted = serde_json::to_string(path).map_err(|_| Unsupported)?;
            Ok(format!("Review feedback for run {run}\nFile: {quoted} · {side} lines {start}–{end}\nCaptured SHA-256: {hash}\n\n{}", note.trim()))
        })?;
        if file != self.file || stamp != self.stamp || epoch != self.epoch {
            return Err(Stale);
        }
        run_idle(&self.roots)?;
        source.verify(&self.roots, deadline)?;
        if self.roots.controller_epoch().load(Ordering::Acquire) != self.epoch {
            return Err(Stale);
        }
        self.roots.check_project_workspace(&self.workspace)?;
        Ok(feedback)
    }
}
