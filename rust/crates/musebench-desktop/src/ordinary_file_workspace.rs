impl OrdinaryStartupView {
    fn load_all_review_files(&mut self, key: ChangeKey, w: &mut Window, cx: &mut Context<Self>) {
        let Some(files) = self.navigation.refreshed_files.as_ref()
            .filter(|f| f.browser.key == key && !f.showing_comparison()) else { return };
        let source = files.reviewed_source().clone();
        self.loading = true;
        self.status = "Comparing the file list with this chat’s baseline…".into();
        let job = cx.background_executor().spawn(async move {
            let unchanged = source.unchanged_files(Instant::now() + Duration::from_secs(35))?;
            // Changed entries retain their original indices for review marks
            // and for the database's revision-bound change row validation.
            let mut entries = ChangeIndex::workspace(&source).files;
            entries.extend(unchanged.into_iter().map(|(path, hash, binary)| ChangeEntry {
                search: path.to_lowercase(), path, status: "unchanged".into(),
                binary, counts: (!binary).then_some((0, 0)), approximate: false,
                unchanged: Some(hash),
            }));
            Ok::<_, musebench_platform::ordinary_profile::ColdComposerError>(ChangeIndex::sorted(entries))
        });
        cx.spawn_in(w, async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |v, cx| {
                v.loading = false;
                if let Some(browser) = v.current_changes_mut(key) {
                    match result {
                        Ok(mut index) => {
                            for (entry, prior) in index.files.iter_mut().zip(&browser.index.files) {
                                entry.counts = prior.counts;
                                entry.approximate = prior.approximate;
                            }
                            browser.index = index;
                            browser.indexed_all = true;
                            browser.all_files = true;
                            browser.filter = Filter::All;
                            browser.directory.clear();
                            browser.rebuild(false);
                            v.status = "Showing the workspace and deleted baseline files.".into();
                        }
                        Err(_) => {
                            browser.invalidate_guide();
                            v.status = "The file list or baseline could not be verified. Refresh project files and try again.".into();
                        }
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
}
