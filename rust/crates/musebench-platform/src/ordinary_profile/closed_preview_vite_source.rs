// An eligible script is only a discovery hint. It cannot approve a process,
// act as a browser witness, or authorize checkpoint acceptance.
impl SavedPreviewSnapshot {
    pub fn vite_scripts(&self) -> Vec<String> {
        let manifest = &self.files["package.json"];
        if manifest["binary"] != false || manifest["size"].as_u64().is_none_or(|n| n > 1024 * 1024) {
            return Vec::new();
        }
        let Ok(task) = parse(&self.source.rows.task) else { return Vec::new() };
        if task["revision"] != self.revision { return Vec::new(); }
        let Ok(app) = parse(&self.source.rows.app) else { return Vec::new() };
        let scripts = &app["activeProject"]["scripts"];
        let Some(list) = scripts.as_object().filter(|m| m.len() <= 512) else { return Vec::new() };
        // Large manifests are hash-only in the snapshot. Reopen against
        // that exact hash in the worker before presenting a launch review.
        if let Some(text) = manifest["text"].as_str() {
            if !crate::process::VitePreviewReview::matches_scripts(text.as_bytes(), scripts) {
                return Vec::new();
            }
        }
        list.iter().filter_map(|(name, command)| {
            crate::process::VitePreviewReview::supports(name, command.as_str()?)
                .then(|| name.clone())
        }).collect()
    }

    pub(crate) fn check_vite_owner(&self, root: &str, deadline: Instant) -> Result<()> {
        let src = &self.source;
        if self.root != root || Instant::now() >= deadline {
            return Err(Stale);
        }
        src.roots.check_project_workspace(&src.workspace)?;
        let (file, stamp, epoch, ()) = read_closed_db(&src.roots, deadline, |db| {
            let raw = rows(db, &src.project, &src.task)?;
            if raw != src.rows
                || history_tools::selected(db, &src.project, &src.task)?.1 != root
                || parse(&raw.task)?["revision"] != self.revision
            {
                return Err(Stale);
            }
            can_save(&src.roots, db, &raw, &src.task)
        })?;
        if file != src.file || stamp != src.stamp || epoch != src.epoch {
            return Err(Stale);
        }
        Ok(())
    }

    // Keep the full, read-only source inventory pinned through the final
    // suspended-process check. Never publish objects as part of preview.
    pub(crate) fn hold_vite_checkout(&self, deadline: Instant) -> Result<impl Fn() -> bool + '_> {
        let roots = &self.source.roots;
        let checkout = context::ReviewedCheckout::observe(roots, &self.root, deadline)?;
        if checkout.revision() != self.revision || checkout.files() != &self.files {
            return Err(Stale);
        }
        self.check_vite_owner(&self.root, deadline)?;
        // Retain a deny-write handle through launch. Rechecking its stamp
        // avoids opening a fresh SQL reader while a writer waits on this lock.
        let database = database_file(roots, 1)?;
        Ok(move || {
            Instant::now() < deadline
                && check_regular(&database, self.source.file).is_ok()
                && database_stamp(&database).is_ok_and(|stamp| stamp == self.source.stamp)
                && roots.controller_epoch().load(Ordering::Acquire) == self.source.epoch
                && clean(roots).is_ok()
                && navigation::no_pending_session_open(roots).is_ok()
                && checkout.verify(roots, deadline).is_ok()
        })
    }
}
