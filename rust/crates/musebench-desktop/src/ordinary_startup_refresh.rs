use musebench_platform::ordinary_profile::{
    SavedCodeRefresh, SavedControllerError, SavedErrorDismissal, SavedRefreshResult,
    SavedReportContent, SavedReportView,
};

struct ControllerErrorPanel {
    owner: Selection,
    review: Option<Arc<SavedControllerError>>,
    notice: &'static str,
}

enum ControllerErrorResult {
    Reviewed(Option<SavedControllerError>),
    Dismissed(SavedErrorDismissal),
}

impl OrdinaryStartupView {
    pub(super) fn reviewing_controller_error(&self) -> bool {
        self.navigation.controller_error.as_ref().is_some_and(|panel| {
            panel.review.is_some() && self.selected.as_ref() == Some(&panel.owner)
        })
    }

    fn controller_error_action(
        &mut self,
        owner: &Selection,
        dismiss: Option<Arc<SavedControllerError>>,
        cx: &mut Context<Self>,
    ) {
        if self.section != Section::Code || self.closing || self.busy()
            || self.navigation.reviewing_navigation() || self.muse_requires_recovery()
            || self.selected.as_ref() != Some(owner) || self.saved.sidebar.active.as_ref() != Some(owner)
        {
            return;
        }
        if let Some(expected) = &dismiss {
            let shown = self.navigation.controller_error.as_ref()
                .filter(|panel| &panel.owner == owner)
                .and_then(|panel| panel.review.as_ref());
            if shown.is_none_or(|current| !Arc::ptr_eq(current, expected)) {
                return;
            }
        }

        self.revoke_reviewed_requests();
        let profile = self.saved.profile.clone();
        let target = owner.clone();
        let expected = owner.clone();
        let writing = dismiss.is_some();
        self.loading = true;
        self.navigation.writing = writing;
        self.navigation.controller_error = Some(ControllerErrorPanel {
            owner: owner.clone(),
            notice: if writing { "Dismissing the saved error…" } else { "Reading the saved error…" },
            review: dismiss.clone(),
        });
        let job = cx.background_executor().spawn(async move {
            let deadline = Instant::now() + Duration::from_secs(6);
            match dismiss {
                Some(review) => review.dismiss(deadline).map(ControllerErrorResult::Dismissed),
                None => SavedControllerError::review(
                    profile, &target.project_id, target.task_id.as_deref(), deadline,
                ).map(ControllerErrorResult::Reviewed),
            }
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |view, cx| {
                view.loading = false;
                view.navigation.writing = false;
                if writing && matches!(&result, Err(ColdComposerError::Unknown)) {
                    view.navigation.unknown = true;
                    if !view.status.is_empty() { view.status.push('\n'); }
                    view.status.push_str("Error dismissal could not be confirmed. Reopen the workspace to check the saved message.");
                }
                if view.selected.as_ref() == Some(&expected) && view.selected == view.saved.sidebar.active {
                    let (review, notice) = match result {
                        Ok(ControllerErrorResult::Reviewed(Some(review))) => {
                            (Some(Arc::new(review)), "Saved controller error")
                        }
                        Ok(ControllerErrorResult::Reviewed(None)) => (None, "No saved controller error."),
                        Ok(ControllerErrorResult::Dismissed(receipt)) => {
                            view.composer.accept_error_dismissal(receipt);
                            (None, "Saved controller error dismissed.")
                        }
                        Err(ColdComposerError::Unknown) if writing => (None, "Dismissal unconfirmed. Reopen the workspace."),
                        Err(ColdComposerError::Stale) => (None, "The saved state changed. Review the error again."),
                        Err(_) => (None, "Couldn’t verify the saved error. Finish active work and review again."),
                    };
                    view.navigation.controller_error = Some(ControllerErrorPanel { owner: expected, review, notice });
                } else {
                    view.navigation.controller_error = None;
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn controller_error_controls(&self, owner: &Selection, disabled: bool, cx: &mut Context<Self>) -> Div {
        let blocked = disabled || self.closing || self.navigation.reviewing_navigation() || self.muse_requires_recovery();
        let target = owner.clone();
        let mut area = div().flex().flex_col().gap_1().max_w(px(360.)).child(
            Button::new("ordinary.saved.error.review").label("Review saved error")
                .on_activate(blocked, cx.listener(move |v, _, _, cx| v.controller_error_action(&target, None, cx))),
        );
        let Some(panel) = self.navigation.controller_error.as_ref().filter(|p| &p.owner == owner) else {
            return area;
        };
        area = area.child(div().id("ordinary.saved.error.status").role(Role::Status)
            .aria_label(panel.notice).child(panel.notice));
        if let Some(review) = &panel.review {
            let message = review.message().to_owned();
            let shown = review.clone();
            let target = owner.clone();
            area = area
                .child(div().id("ordinary.saved.error.message").aria_label(message.clone()).child(message))
                .child(Button::new("ordinary.saved.error.dismiss").label("Dismiss this saved error")
                    .on_activate(blocked, cx.listener(move |v, _, _, cx| {
                        v.controller_error_action(&target, Some(shown.clone()), cx);
                    })));
        }
        let target = owner.clone();
        area.child(Button::new("ordinary.saved.error.close").label("Close error review")
            .on_activate(self.workspace_read_pending(), cx.listener(move |v, _, _, cx| {
                if !v.workspace_read_pending() && v.navigation.controller_error.as_ref().is_some_and(|p| p.owner == target) {
                    v.navigation.controller_error = None;
                    cx.notify();
                }
            })))
    }
}

pub(super) struct FilesView {
    owner: Selection,
    result: Arc<SavedRefreshResult>,
    pub(super) browser: reports::ChangeBrowser,
    comparison: Option<FileComparison>,
}
impl Navigation {
    pub(super) fn park_file_review(&mut self, cx: &App) {
        if let Some(files) = self.refreshed_files.take() {
            self.guide_drafts.park(&files.browser, &files.result, cx);
        }
    }
}

impl FilesView {
    pub(super) fn showing_comparison(&self) -> bool { self.comparison.is_some() }
}
struct FileComparison {
    index: usize,
    view: SavedReportView,
    page: usize,
    pages: usize,
    body: String,
}
impl OrdinaryStartupView {
    pub(super) fn refresh_saved_source(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || !self.allow_native_navigation(w, cx) {
            return;
        }
        let Some(owner) = self
            .selected
            .clone()
            .filter(|o| Some(o) == self.saved.sidebar.active.as_ref())
        else {
            return;
        };
        let profile = self.saved.profile.clone();
        let target = owner.clone();
        self.loading = true;
        self.navigation.writing = true;
        self.status = "Reading the current project files…".into();
        let job = cx.background_executor().spawn(async move {
            let d = Instant::now() + Duration::from_secs(35);
            let result = SavedCodeRefresh::review(
                profile.clone(),
                &target.project_id,
                target.task_id.as_deref(),
                d,
            )
            .and_then(|r| r.apply(d));
            let sidebar = if result.is_ok() {
                OrdinaryWorker::read_bootstrap_sidebar(profile, Instant::now() + READ_BUDGET)
                    .ok()
                    .flatten()
                    .and_then(|v| serde_json::from_value::<Sidebar>(v).ok())
            } else {
                None
            };
            let indexed = result.map(|result| {
                let index = reports::ChangeIndex::workspace(&result);
                (result, index)
            });
            (indexed, sidebar)
        });
        cx.spawn_in(w, async move |this, cx| {
            let (result, sidebar) = job.await;
            let _ = this.update_in(cx, |view, w, cx| {
                view.loading = false;
                view.navigation.writing = false;
                // An uncertain apply remains relevant even if the selection changed
                // while the worker was running. Fence further writes until reopened.
                if matches!(&result, Err(ColdComposerError::Unknown)) {
                    view.navigation.unknown = true;
                    view.status = "The refresh result is unconfirmed. Reopen the project to review its current state.".into();
                }
                if view.selected.as_ref() == Some(&owner)
                    && view.saved.sidebar.active.as_ref() == Some(&owner)
                {
                    view.navigation.park_file_review(cx);
                    match result {
                        Ok((result, index)) => {
                            if let Some(sidebar) = sidebar {
                                view.saved.sidebar = sidebar;
                            }
                            view.navigation.controller_error = None;
                            let mut browser = reports::ChangeBrowser::new(owner.clone(), None, index, w, cx);
                            view.navigation.guide_drafts.restore(&mut browser, &result, w, cx);
                            view.navigation.refreshed_files = Some(FilesView {
                                browser,
                                owner,
                                result: Arc::new(result),
                                comparison: None,
                            });
                            // Retain an explicitly frozen, noninteractive result only
                            // when refresh proves the very same project revision.
                            // Never carry picker grants, write reviews or source reads.
                            let keep_frozen = view.navigation.setup.cancel.is_none()
                                && view.navigation.setup.terminal.as_ref().is_some_and(|run|
                                    view.terminal_snapshot_current(run)
                                    && matches!(run.operation, "project check" | "validation profile")
                                    && view.navigation.refreshed_files.as_ref().is_some_and(|files|
                                        files.result.revision == run.revision)
                                    && view.navigation.setup.terminal_find.as_ref().is_some_and(|find|
                                        run.frozen.lock().ok().is_some_and(|held|
                                            held.as_ref().is_some_and(|f| Arc::ptr_eq(f, &find.view)))));
                            let mut prior = std::mem::take(&mut view.navigation.setup);
                            if keep_frozen {
                                view.navigation.setup.terminal = prior.terminal.take();
                                view.navigation.setup.terminal_find = prior.terminal_find.take().map(|mut find| {
                                    find.source = None;
                                    find.export = None;
                                    find
                                });
                            }
                            view.composer.detach();
                            view.ensure_composer(w, cx);
                            view.status = "Project files refreshed.".into();
                        }
                        Err(ColdComposerError::Unknown) => {
                            view.navigation.unknown = true;
                            view.status = "The refresh result is unconfirmed. Reopen the project to review its current state.".into();
                        }
                        Err(_) => {
                            view.status = "A chat, check or file changed during refresh, or this project is unavailable. Review the current selection and try again.".into();
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    pub(super) fn refresh_files_controls(&self, disabled: bool, cx: &mut Context<Self>) -> Div {
        let mut panel = div().flex().flex_col().gap_1();
        let Some(owner) = self
            .selected
            .as_ref()
            .filter(|v| Some(*v) == self.saved.sidebar.active.as_ref())
        else {
            return panel;
        };
        panel = panel.child(self.controller_error_controls(owner, disabled, cx));
        panel = panel.child(
            Button::new("ordinary.saved.files.refresh")
                .label("Refresh project files")
                .on_activate(
                    disabled,
                    cx.listener(|v, _, w, cx| v.refresh_saved_source(w, cx)),
                ),
        );
        let Some(state) = self
            .navigation
            .refreshed_files
            .as_ref()
            .filter(|r| &r.owner == owner)
        else {
            return panel;
        };
        let result = &state.result;
        let summary = if owner.task_id.is_some() {
            let count = result.changes.len();
            let files = if count == 1 {
                "changed file"
            } else {
                "changed files"
            };
            let scripts = if result.scripts == 1 {
                "package script"
            } else {
                "package scripts"
            };
            format!("{count} {files} · {} {scripts}", result.scripts)
        } else {
            let scripts = if result.scripts == 1 {
                "package script"
            } else {
                "package scripts"
            };
            format!("{} {scripts}", result.scripts)
        };
        panel = panel
            .child(
                div()
                    .id("ordinary.saved.files.summary")
                    .role(Role::Status)
                    .aria_label(summary.clone())
                    .child(summary),
            )
            .child(format!("Source revision {}", result.revision));
        if result.check_stale {
            panel = panel.child("The saved check covers an earlier revision.");
        }
        if let Some(comparison) = &state.comparison {
            return self.file_comparison_panel(panel, state, comparison, disabled, cx);
        }
        if owner.task_id.is_some() {
            panel = panel.child("Current project compared with this chat’s starting files.")
                .child(self.change_browser_panel(&state.browser, disabled, cx));
        }
        let expected = state.result.clone();
        panel.child(
            Button::new("ordinary.saved.files.close")
                .label("Close changed files")
                .on_activate(
                    disabled,
                    cx.listener(move |v, _, _, cx| {
                        if !v.navigation.refreshed_files.as_ref().is_some_and(|f| Arc::ptr_eq(&f.result, &expected)) { return; }
                        v.navigation.park_file_review(cx);
                        cx.notify();
                    }),
                ),
        )
    }
}

include!("ordinary_startup_refresh_diff.rs");
