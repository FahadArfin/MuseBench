impl FilesView {
    pub(super) fn reviewed_source(&self) -> &Arc<SavedRefreshResult> { &self.result }
}

impl OrdinaryStartupView {
    pub(super) fn read_file_comparison(
        &mut self,
        index: usize,
        view: SavedReportView,
        page: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy() {
            return;
        }
        let Some(files) = self.navigation.refreshed_files.as_ref() else {
            return;
        };
        if self.selected.as_ref() != Some(&files.owner)
            || self.saved.sidebar.active.as_ref() != Some(&files.owner)
            || !files.browser.is_selected(index)
        {
            return;
        }
        let source = files.result.clone();
        let Some((path, hash)) = files.browser.workspace_entry(index) else { return };
        let unchanged = hash.map(|h| (path.to_owned(), h.to_owned()));
        let full = files.browser.full_context;
        let expected = source.clone();
        let owner = files.owner.clone();
        self.loading = true;
        let job = cx.background_executor().spawn(async move {
            let deadline = Instant::now() + Duration::from_secs(35);
            let content = if let Some((path, hash)) = unchanged {
                source.read_unchanged(&path, &hash, page, deadline)?
            } else {
                source.read_change(index, view, page, deadline)?
            };
            let (body, pages, counts) = match content {
                SavedReportContent::Comparison { before, after } => {
                    super::reports::summarize_diff(&before, &after, page, full)
                }
                SavedReportContent::TextPage { text, pages } => (text, pages, None),
                SavedReportContent::Message(message) => (message, 1, None),
            };
            Ok::<_, ColdComposerError>((FileComparison {
                index,
                view,
                page,
                pages,
                body,
            }, counts))
        });
        cx.spawn_in(w, async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                this.loading = false;
                if this.section == Section::Code && !this.closing
                    && this.selected.as_ref() == Some(&owner)
                    && this.saved.sidebar.active.as_ref() == Some(&owner)
                {
                    if let Some(files) = this.navigation.refreshed_files.as_mut()
                        .filter(|f| Arc::ptr_eq(&f.result, &expected) && f.browser.is_selected(index))
                    {
                        match result {
                            Ok((content, counts)) => {
                                files.browser.record_counts(index, counts);
                                files.comparison = Some(content);
                            }
                            Err(_) => {
                                files.browser.invalidate_guide();
                                files.comparison = None;
                                this.status = "The reviewed file, baseline or selection changed. Refresh project files to compare again.".into();
                            }
                        }
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn file_page_button(
        expected: Arc<SavedRefreshResult>,
        id: String,
        label: String,
        index: usize,
        view: SavedReportView,
        page: usize,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> Button {
        Button::new(SharedString::from(id))
            .label(label)
            .on_activate(
                disabled,
                cx.listener(move |this, _, w, cx| {
                    if !this.navigation.refreshed_files.as_ref().is_some_and(|f| Arc::ptr_eq(&f.result, &expected)) { return; }
                    this.read_file_comparison(index, view, page, w, cx)
                }),
            )
    }

    fn file_comparison_panel(
        &self,
        mut panel: Div,
        state: &FilesView,
        comparison: &FileComparison,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let Some((path, unchanged)) = state.browser.workspace_entry(comparison.index) else {
            return panel;
        };
        panel = panel.child(path.to_owned())
            .child(if unchanged.is_some() { "This file matches the chat baseline." }
                else { "Before shows the chat baseline. After shows the workspace at refresh." })
            .child(self.change_file_actions(&state.browser, comparison.index, &comparison.body,
                comparison.view, comparison.pages, disabled, cx));
        let modes = [
            ("diff", "Changes", SavedReportView::Changes),
            ("before", "Before", SavedReportView::Before),
            ("after", "After", SavedReportView::After),
        ];
        for (id, label, view) in modes {
            if unchanged.is_some() { break; }
            panel = panel.child(Self::file_page_button(
                state.result.clone(),
                format!("ordinary.saved.files.view.{id}"),
                label.into(),
                comparison.index,
                view,
                0,
                disabled || view == comparison.view,
                cx,
            ));
        }
        let body = if comparison.body.is_empty() {
            "(Empty file)".into()
        } else {
            comparison.body.clone()
        };
        panel = panel.child(state.browser.track_diff_scroll(reports::comparison_text_with_whitespace("ordinary.saved.files.content", path, &body,
            unchanged.is_none() && comparison.view == SavedReportView::Changes,
            state.browser.show_whitespace, cx)));
        if comparison.pages > 1 {
            panel = panel.child(format!(
                "Page {} of {}",
                comparison.page + 1,
                comparison.pages
            ));
            for (id, label, page, unavailable) in [
                ("first", "First page", 0, comparison.page == 0),
                (
                    "previous",
                    "Previous file page",
                    comparison.page.saturating_sub(1),
                    comparison.page == 0,
                ),
                (
                    "next",
                    "Next file page",
                    comparison.page + 1,
                    comparison.page + 1 >= comparison.pages,
                ),
                ("last", "Last page", comparison.pages - 1, comparison.page + 1 >= comparison.pages),
            ] {
                panel = panel.child(Self::file_page_button(
                    state.result.clone(),
                    format!("ordinary.saved.files.{id}"),
                    label.into(),
                    comparison.index,
                    comparison.view,
                    page,
                    disabled || unavailable,
                    cx,
                ));
            }
        }
        let expected = state.result.clone();
        panel.child(
            Button::new("ordinary.saved.files.back")
                .label(if state.browser.all_files { "Back to all files" } else { "Back to changed files" })
                .on_activate(
                    disabled,
                    cx.listener(move |this, _, _, cx| {
                        if let Some(files) = this.navigation.refreshed_files.as_mut().filter(|f| Arc::ptr_eq(&f.result, &expected)) {
                            files.comparison = None;
                        }
                        cx.notify();
                    }),
                ),
        )
    }
}
