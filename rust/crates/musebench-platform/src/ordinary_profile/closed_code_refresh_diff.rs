impl SavedRefreshResult {
    /// Read a displayed changed-file row against the same task baseline and current source.
    /// The list holds no workspace files open between explicit user reads.
    pub fn read_change(
        &self, index: usize, view: SavedReportView, page: usize, deadline: Instant,
    ) -> Result<SavedReportContent> {
        let chosen = self.changes.get(index).ok_or(Stale)?;
        self.with_comparison_sources(Some(index), deadline, |baseline, current| {
            let left = baseline.as_object().ok_or(Unsupported)?.get(&chosen.path);
            let right = current.as_object().ok_or(Unsupported)?.get(&chosen.path);
            if left.and_then(|r| r["hash"].as_str()) != chosen.before_hash.as_deref()
                || right.and_then(|r| r["hash"].as_str()) != chosen.after_hash.as_deref()
            {
                return Err(Stale);
            }
            reports::project_file_content(&self.roots, left, right, view, page, deadline)
        })
    }

    /// Extend the change list on demand. This path does not refresh the task,
    /// publish objects or read files supplied by the UI.
    pub fn unchanged_files(&self, deadline: Instant) -> Result<Vec<(String, String, bool)>> {
        self.with_comparison_sources(None, deadline, |baseline, current| {
            let left = baseline.as_object().ok_or(Unsupported)?;
            let right = current.as_object().ok_or(Unsupported)?;
            let mut rows = Vec::new();
            for (path, entry) in right {
                if Instant::now() >= deadline { return Err(Stale); }
                let Some(before) = left.get(path) else { continue };
                if before["hash"] != entry["hash"] { continue; }
                let digest = entry["hash"].as_str().filter(|s| s.len() == 64).ok_or(Unsupported)?;
                let binary = entry["binary"].as_bool().ok_or(Unsupported)?;
                if before["binary"] != binary { return Err(Stale); }
                rows.push((path.clone(), digest.to_owned(), binary));
            }
            Ok(rows)
        })
    }

    pub fn read_unchanged(
        &self, path: &str, digest: &str, page: usize, deadline: Instant,
    ) -> Result<SavedReportContent> {
        self.with_comparison_sources(None, deadline, |baseline, current| {
            let left = baseline.as_object().and_then(|m| m.get(path)).ok_or(Stale)?;
            let right = current.as_object().and_then(|m| m.get(path)).ok_or(Stale)?;
            if left["hash"] != digest || right["hash"] != digest || left["binary"] != right["binary"] {
                return Err(Stale);
            }
            // The current version and the baseline have the same digest.
            // Use the normal text reader, including its object and byte checks.
            reports::project_file_content(&self.roots, None, Some(right), SavedReportView::After, page, deadline)
        })
    }

    /// A diagnostic path is a case-sensitive key in the reviewed inventory only.
    /// Never resolve a path from command output against the filesystem.
    pub fn reviewed_output_line(&self, path: &str, line: usize, deadline: Instant) -> Result<String> {
        self.with_comparison_sources(None, deadline, |_, current| {
            let entry = current.as_object().and_then(|files| files.get(path)).ok_or(Stale)?;
            reports::reviewed_source_line(&self.roots, entry, line, deadline)
        })
    }

    fn with_comparison_sources<T>(
        &self, changed: Option<usize>, deadline: Instant,
        read: impl FnOnce(&Value, &Value) -> Result<T>,
    ) -> Result<T> {
        let task = self.task.as_deref().ok_or(Unsupported)?;
        let (file, stamp, epoch, (root, baseline)) = read_closed_db(&self.roots, deadline, |db| {
            let target = refresh_target(db, &self.project, Some(task))?;
            let task_record = &json_value(&target.app)?["task"];
            if task_record["revision"] != self.revision { return Err(Stale); }
            if let Some(index) = changed {
                let chosen = self.changes.get(index).ok_or(Stale)?;
                let row = task_record["changes"].get(index).ok_or(Stale)?;
                if row["revision"] != self.revision
                    || row["path"] != chosen.path
                    || row["beforeHash"].as_str() != chosen.before_hash.as_deref()
                    || row["afterHash"].as_str() != chosen.after_hash.as_deref()
                {
                    return Err(Stale);
                }
            }
            let left: (String,String) = db.query_row(
                "SELECT revision,json FROM baselines WHERE task_id=?1 AND length(CAST(json AS BLOB))<=2097152",
                [task], |r| Ok((r.get(0)?,r.get(1)?)),
            )?;
            if task_record["baselineRevision"] != left.0 { return Err(Stale); }
            let root = target.project["root"].as_str().ok_or(Stale)?.to_owned();
            Ok((root, json_value(&left.1)?))
        })?;
        if self.file != file || self.stamp != stamp || self.epoch != epoch {
            return Err(Stale);
        }
        let current = exec_turn::ReviewedCheckout::observe(&self.roots, &root, deadline)?;
        if current.revision() != self.revision { return Err(Stale); }
        let content = read(&baseline, current.files())?;
        current.verify(&self.roots, deadline)?;
        no_pending_session_open(&self.roots)?;
        let (file, stamp, epoch, ()) = read_closed_db(&self.roots, deadline, |db| {
            refresh_target(db, &self.project, Some(task)).map(|_| ())
        })?;
        if file != self.file || stamp != self.stamp || epoch != self.epoch {
            return Err(Stale);
        }
        Ok(content)
    }
}
