include!("ordinary_startup_worktree_picker.rs");

fn git_candidate_exclusion_notice(excluded: bool) -> &'static str {
    if excluded {
        "Partial results: conflicted paths and their ancestors, descendants, or case aliases, protected paths, and unsupported or non-text paths may be excluded. A staged deletion can appear when its path is otherwise eligible."
    } else { "" }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn git_candidate_notice_discloses_partial_results_and_deletions() {
    assert_eq!(git_candidate_exclusion_notice(false), "");
    let notice = git_candidate_exclusion_notice(true);
    assert!(notice.contains("Partial results"));
    assert!(notice.contains("case aliases"));
    assert!(notice.contains("staged deletion"));
}

impl OrdinaryStartupView {
    pub(super) fn load_managed_worktrees(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || self.navigation.unknown || !self.allow_native_navigation(w, cx) {
            return;
        }
        let Some(owner) = self
            .selected
            .clone()
            .filter(|s| Some(s) == self.saved.sidebar.active.as_ref())
        else {
            return;
        };
        let selection = owner.clone();
        let profile = self.saved.profile.clone();
        if self.navigation.git_open && self.navigation.worktree_picker.as_ref().is_some_and(|p| p.owner == owner) {
            if let Some(picker) = &mut self.navigation.worktree_picker { picker.reset_page(); picker.source_head = None; }
        } else {
            self.navigation.worktree_picker = Some(WorktreePicker::new(owner.clone(), w, cx));
        }
        let Some(inspection) = self.navigation.worktree_picker.as_ref().map(|picker| picker.generation.clone()) else { return; };
        let inspected_profile = profile.clone();
        self.navigation.checkout_notices.clear();
        self.navigation.worktrees.clear();
        self.status = "Checking managed worktree branches...".into();
        let git_load = self.git_load.begin();
        let job = cx.background_executor().spawn(async move {
            SavedWorktreeChoice::inspect_picker(
                profile,
                &owner.project_id,
                owner.task_id.as_deref(),
                Instant::now() + READ_BUDGET,
            )
        });
        cx.spawn_in(w, async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                if !this.git_load.finish(&git_load) { return; }
                if Arc::ptr_eq(&this.saved.profile,&inspected_profile)
                    && this.navigation.worktree_picker.as_ref().is_some_and(|p| p.owner == selection && Arc::ptr_eq(&p.generation,&inspection))
                    && this.selected.as_ref() == Some(&selection) && this.saved.sidebar.active.as_ref() == Some(&selection) {
                    match result {
                        Ok((None, notices, _)) => {
                            this.navigation.git_open = false;
                            this.status = notices.into_iter().next().unwrap_or_else(||
                                "The selected checkout could not be verified.".into());
                        }
                        Ok((Some(rows), notices, source_head)) => {
                            if let Some(picker) = &mut this.navigation.worktree_picker {
                                picker.source_head = source_head;
                            }
                            this.navigation.git_open = true;
                            this.navigation.git_review = None;
                            this.navigation.archive_review = None;
                            this.navigation.restore_review = None;
                            this.navigation.checkout_notices = notices;
                            this.status = if !this.navigation.checkout_notices.is_empty() {
                                "Some checkouts are unavailable. Review their branches before refreshing."
                            } else if rows.is_empty() {
                                "No managed Git worktrees are available for this project."
                            } else {
                                "Choose a managed Git worktree."
                            }
                            .into();
                            this.navigation.worktrees = rows.into_iter().map(Arc::new).collect();
                        }
                        Err(_) => {
                            this.navigation.git_open = false;
                            this.navigation.worktrees.clear();
                            this.status =
                                "Managed checkouts are unavailable for this project.".into();
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    fn review_git_creation(
        &mut self,
        archive: Option<Arc<SavedWorktreeChoice>>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy()
            || self.navigation.unknown
            || !self.navigation.git_open
            || self.navigation.git_review.is_some()
            || self.navigation.archive_review.is_some()
            || self.navigation.restore_review.is_some()
            || archive.as_ref().is_some_and(|chosen| {
                !chosen.has_archive()
                    || !self.navigation.worktrees.iter().any(|v| Arc::ptr_eq(chosen, v))
            })
            || !self.allow_native_navigation(w, cx)
        {
            return;
        }
        let Some(owner) = self
            .selected
            .clone()
            .filter(|s| Some(s) == self.saved.sidebar.active.as_ref())
        else {
            return;
        };
        let branch = self
            .navigation
            .git_branch
            .read(cx)
            .value()
            .trim()
            .to_string();
        let base = self.navigation.git_base.read(cx).value().trim().to_string();
        let expected = owner.clone();
        let profile = self.saved.profile.clone();
        let inspected_profile = profile.clone();
        let Some(generation) = self.navigation.worktree_picker.as_ref().map(|p| p.generation.clone()) else { return; };
        let recovery = archive.is_some();
        let git_load = self.git_load.begin();
        self.status = if recovery {
            "Verifying the retained Git snapshot…"
        } else {
            "Reading the selected local Git tree…"
        }.into();
        let job = cx.background_executor().spawn(async move {
            SavedGitCreation::inspect(
                profile,
                &owner.project_id,
                owner.task_id.as_deref(),
                &branch,
                if base.is_empty() { "HEAD" } else { &base },
                archive.as_deref(),
                Instant::now() + Duration::from_secs(90),
            )
        });
        cx.spawn_in(w, async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                if !this.git_load.finish(&git_load) { return; }
                if this.selected.as_ref() == Some(&expected)
                    && this.saved.sidebar.active.as_ref() == Some(&expected)
                    && this.navigation.git_open
                    && Arc::ptr_eq(&this.saved.profile, &inspected_profile)
                    && this.navigation.worktree_picker.as_ref().is_some_and(|p| p.owner == expected && Arc::ptr_eq(&p.generation, &generation))
                {
                    match result {
                        Ok(value) => {
                            this.navigation.git_review = Some(Arc::new(value));
                            this.status = "Review the commit, files and destination before creating the checkout.".into();
                        }
                        Err(_) if recovery => {
                            this.status = "Recovery is unavailable. Check the new branch name and refresh the worktree list to verify the archive.".into();
                        }
                        Err(_) => {
                            this.status = "Check the new branch, base commit, installed Git version, and project configuration.".into();
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    fn review_git_restore(
        &mut self,
        choice: Arc<SavedWorktreeChoice>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy() || !self.allow_native_navigation(w, cx) {
            return;
        }
        let Some(owner) = self
            .selected
            .clone()
            .filter(|v| Some(v) == self.saved.sidebar.active.as_ref())
        else {
            return;
        };
        let expected = owner.clone();
        let profile = self.saved.profile.clone();
        let inspected_profile = profile.clone();
        let Some(generation) = self.navigation.worktree_picker.as_ref().map(|p| p.generation.clone()) else { return; };
        let git_load = self.git_load.begin();
        let job = cx.background_executor().spawn(async move {
            SavedGitRestore::inspect(
                profile,
                &owner.project_id,
                owner.task_id.as_deref(),
                &choice,
                Instant::now() + Duration::from_secs(60),
            )
        });
        cx.spawn_in(w, async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                if !this.git_load.finish(&git_load) { return; }
                if this.selected.as_ref() == Some(&expected) && this.saved.sidebar.active.as_ref() == Some(&expected)
                    && this.navigation.git_open && Arc::ptr_eq(&this.saved.profile, &inspected_profile)
                    && this.navigation.worktree_picker.as_ref().is_some_and(|p| p.owner == expected && Arc::ptr_eq(&p.generation, &generation)) {
                    match result {
                        Ok(review) => {
                            this.navigation.restore_review = Some(Arc::new(review));
                            this.status =
                                "Review the archived checkout before restoring it.".into();
                        }
                        Err(_) => {
                            this.status = "This archived checkout changed or is unavailable.".into()
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    fn review_git_archive(
        &mut self,
        choice: Arc<SavedWorktreeChoice>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !choice.selected_checkout() || choice.archived() || choice.incomplete()
            || choice.recovery_only() || archive_lock_feedback(choice.lock_at_inspection()).0
            || self.busy() || !self.allow_native_navigation(w, cx)
        {
            return;
        }
        let Some(owner) = self
            .selected
            .clone()
            .filter(|v| Some(v) == self.saved.sidebar.active.as_ref())
        else {
            return;
        };
        let selection = owner.clone();
        let profile = self.saved.profile.clone();
        let inspected_profile = profile.clone();
        let Some(generation) = self.navigation.worktree_picker.as_ref().map(|p| p.generation.clone()) else { return; };
        let git_load = self.git_load.begin();
        self.status = "Reading tracked and untracked worktree files…".into();
        let job = cx.background_executor().spawn(async move {
            SavedGitArchive::inspect(
                profile,
                &owner.project_id,
                owner.task_id.as_deref(),
                &choice,
                Instant::now() + Duration::from_secs(90),
            )
        });
        cx.spawn_in(w,async move|this,cx|{let result=job.await;let _=this.update(cx,|this,cx|{
            if !this.git_load.finish(&git_load) { return; }if this.selected.as_ref()==Some(&selection) && this.saved.sidebar.active.as_ref()==Some(&selection)
                && this.navigation.git_open && Arc::ptr_eq(&this.saved.profile,&inspected_profile)
                && this.navigation.worktree_picker.as_ref().is_some_and(|p| p.owner == selection && Arc::ptr_eq(&p.generation,&generation)){
                match result{
                    Ok(review)=>{this.navigation.archive_review=Some(Arc::new(review));this.status="Review the worktree contents for this archive.".into();}
                    Err(_)=>this.status="This checkout changed, is locked, or contains files that require the original controller.".into()
                }
            }cx.notify();
        });}).detach();
        cx.notify();
    }
    fn managed_worktree_controls(&self, disabled: bool, cx: &mut Context<Self>) -> Div {
        let mut area = div().flex().flex_col().gap_2();
        if self.selected.is_none() || self.selected != self.saved.sidebar.active {
            return area;
        }
        if !self.navigation.git_open {
            return area.child(
                Button::new("ordinary.saved.worktrees.inspect")
                    .label("Managed Git worktrees…")
                    .on_activate(
                        disabled,
                        cx.listener(|this, _, w, cx| this.load_managed_worktrees(w, cx)),
                    ),
            );
        }
        if let Some(review) = &self.navigation.restore_review {
            area = area
                .child(format!(
                    "Restore {} to the ready worktree list",
                    review.branch()
                ))
                .child(review.path().to_owned())
                .child(format!(
                    "Retained archive {} · {}",
                    review.reference(),
                    review.commit()
                ));
            let review = review.clone();
            return area
                .child(
                    Button::new("ordinary.saved.worktrees.restore.confirm")
                        .label("Restore this checkout")
                        .on_activate(
                            disabled,
                            cx.listener(move |this, _, w, cx| {
                                this.navigate_saved(Action::RestoreManaged(review.clone()), w, cx)
                            }),
                        ),
                )
                .child(
                    Button::new("ordinary.saved.worktrees.restore.back")
                        .label("Back to worktrees")
                        .on_activate(
                            disabled,
                            cx.listener(|this, _, _, cx| {
                                this.navigation.restore_review = None;
                                cx.notify();
                            }),
                        ),
                );
        }
        if let Some(review) = &self.navigation.archive_review {
            area = area
                .child(format!("Archive {} at {}", review.branch(), review.head()))
                .child(review.path().to_owned())
                .child(review.reference())
                .child("The archive retains the reviewed working-file contents and a separate copy of staged file contents. Ignored files are excluded. Index flags are not retained; keep the original checkout if you need them or ignored files.");
            for (name, change, file) in review.files() {
                area = area.child(match file {
                    Some((oid, size)) => format!("{change} · {name} · {size} bytes · {oid}"),
                    None => format!("{change} · {name}"),
                });
            }
            for (path, entry) in review.separate_index_entries() {
                area = area.child(match entry {
                    Some(oid) => format!("Staged version · {path} · {oid}"),
                    None => format!("Staged deletion · {path}"),
                });
            }
            let review = review.clone();
            return area
                .child(
                    Button::new("ordinary.saved.worktrees.archive.confirm")
                        .label("Archive reviewed contents")
                        .on_activate(
                            disabled,
                            cx.listener(move |this, _, w, cx| {
                                this.navigate_saved(Action::ArchiveManaged(review.clone()), w, cx)
                            }),
                        ),
                )
                .child(
                    Button::new("ordinary.saved.worktrees.archive.back")
                        .label("Back to worktrees")
                        .on_activate(
                            disabled,
                            cx.listener(|this, _, _, cx| {
                                this.navigation.archive_review = None;
                                cx.notify();
                            }),
                        ),
                );
        }
        if let Some(review) = &self.navigation.git_review {
            let confirm = if let Some((branch, path, reference, missing)) = review.recovery_source() {
                area = area
                    .child(format!("Recover the retained snapshot of {branch}"))
                    .child(format!("Original checkout · {path}"))
                    .child(if missing {
                        "The original folder is missing. Recovery creates a separate checkout."
                    } else {
                        "The original branch, working files and archive will remain unchanged."
                    })
                    .child(format!("Archived ref · {reference}"));
                area = if let Some(index_commit) = review.recovery_index_commit() {
                    let total = review.recovery_index_files().count();
                    area = area.child(format!("Original HEAD · {}", review.commit()))
                        .child(format!("Retained staged contents · {index_commit}"))
                        .child("Recovery creates a new branch at the original HEAD and restores working files and staged file contents separately. Ignored files and index flags were not retained.")
                        .child(format!("Staged entries · {total}"));
                    for (path, oid, size) in review.recovery_index_files() {
                        area = area.child(format!("Staged · {path} · {size} bytes · {oid}"));
                    }
                    area
                } else {
                    area.child(format!("Archived snapshot · {}", review.commit()))
                        .child("This older archive recovers the working-file snapshot as a new checkout. Separate staged contents and ignored files were not retained.")
                };
                "Recover into a new checkout"
            } else {
                area = area.child(format!("Base {} · {}", review.base(), review.commit()));
                "Create reviewed local checkout"
            };
            area = area
                .child(format!("Source repository · {}", review.root()))
                .child(format!("New branch · {}", review.branch()))
                .child(format!("New checkout · {}", review.destination()));
            for (path, oid, size) in review.files() {
                area = area.child(format!("{path} · {size} bytes · {oid}"));
            }
            let review = review.clone();
            return area
                .child(
                    Button::new("ordinary.saved.worktrees.create.confirm")
                        .label(confirm)
                        .on_activate(
                            disabled,
                            cx.listener(move |this, _, w, cx| {
                                if this.navigation.git_open
                                    && this.selected == this.saved.sidebar.active
                                    && this.navigation.git_review.as_ref().is_some_and(|active| Arc::ptr_eq(active, &review))
                                {
                                    this.navigate_saved(Action::CreateManaged(review.clone()), w, cx)
                                }
                            }),
                        ),
                )
                .child(
                    Button::new("ordinary.saved.worktrees.create.back")
                        .label("Back to worktrees")
                        .on_activate(
                            disabled,
                            cx.listener(|this, _, _, cx| {
                                this.navigation.git_review = None;
                                this.navigation.archive_review = None;
                                this.navigation.restore_review = None;
                                cx.notify();
                            }),
                        ),
                );
        }
        area = area.child(
            Button::new("ordinary.saved.worktrees.refresh")
                .label("Refresh checkout branches")
                .on_activate(disabled || self.navigation.reviewing_setup(),
                    cx.listener(|this, _, w, cx| this.load_managed_worktrees(w, cx))),
        );
        if self.navigation.worktrees.iter().any(|v| v.has_archive()) {
            area = area.child("Review the retained archive before recovery. Leave the new branch blank to generate a name.");
        }
        area = area
            .child(
                Input::new(&self.navigation.git_branch)
                    .aria_label("New Git branch")
                    .disabled(disabled),
            )
            .child(
                Input::new(&self.navigation.git_base)
                    .aria_label("Base branch or commit")
                    .disabled(disabled),
            )
            .child(
                Button::new("ordinary.saved.worktrees.create.review")
                    .label("Review new local worktree")
                    .on_activate(
                        disabled
                            || self
                                .navigation
                                .git_branch
                                .read(cx)
                                .value()
                                .trim()
                                .is_empty(),
                        cx.listener(|this, _, w, cx| this.review_git_creation(None, w, cx)),
                    ),
            );
        let (mut area, rows) = self.worktree_rows(area, disabled, cx);
        for row in rows {
            let choice = match row {
                CheckoutRow::Blocked(notice) => {
                    area = area.child(div().child(format!("{notice} · Git lock unknown · Listed chats unknown")));
                    continue;
                }
                CheckoutRow::Choice(choice) => choice,
            };
            let Some(picker) = self.navigation.worktree_picker.as_ref() else {continue};
            let open_generation = picker.generation.clone();
            if choice.incomplete() {
                area = area.child(format!(
                    "Incomplete worktree · {} · base {} · {}",
                    choice.branch(),
                    choice.base(),
                    choice.path()
                )).child(checkout_metadata(choice));
                continue;
            }
            let picked = choice.clone();
            if !choice.recovery_only() {
                let state = match (choice.selected_checkout(), choice.archived()) {
                    (true, true) => "Selected, archived",
                    (true, false) => "Selected",
                    (false, true) => "Archived",
                    (false, false) => "Ready",
                };
                area = area.child(format!("{state} · {}", choice.branch()));
            } else {
                area = area.child(format!("Recovery only · {}", choice.branch()));
            }
            area = area.child(checkout_metadata(choice));
            if choice.selected_checkout() && !choice.archived() && !choice.recovery_only() {
                for (action, label, history) in [
                    ("open", if choice.selected_checkout() { "Review, stage or commit files" } else { "Compare a tracked file" }, false),
                    ("commits", "Compare two commits", true),
                ] {
                    let selected = choice.clone();
                    let generation = picker.generation.clone();
                    area = area.child(Button::new(format!("ordinary.saved.worktrees.compare.{action}.{}", choice.id()))
                        .label(label)
                        .on_activate(disabled, cx.listener(move |view, _, window, cx| {
                            if !view.current_checkout_page(&generation)
                                || !view.navigation.worktrees.iter().any(|row| Arc::ptr_eq(row, &selected)) { return; }
                            let path = cx.new(|cx| InputState::new(window, cx)
                                .placeholder("Relative file path")
                                .validate(|s, _| s.len() <= 1024 && !s.chars().any(char::is_control)));
                            let watch = cx.subscribe_in(&path, window, |view, input, event, _, cx| {
                                if matches!(event, InputEvent::Change) {
                                    if let Some(compare)=view.navigation.worktree_picker.as_mut().and_then(|p|p.comparison.as_mut()) {
                                        if compare.path.entity_id()==input.entity_id() {
                                            if compare.listed_path.as_ref().is_some_and(|(path,_)| input.read(cx).value().as_ref() != path.as_str()) {
                                                compare.listed_path=None;
                                            }
                                            compare.result=None;
                                            compare.request=Arc::new(());
                                            cx.notify();
                                        }
                                    }
                                }
                            });
                            let revisions = history.then(|| CommitFields::new(&selected, window, cx));
                            let local_commit = (!history && selected.selected_checkout() && selected.lock_at_inspection() == Some(false))
                                .then(|| LocalCommitFields::new(window, cx));
                            if let Some(state) = &mut view.navigation.worktree_picker {
                                state.comparison = Some(GitCompare { status_focus: cx.focus_handle(), local_commit, revisions, choice: selected.clone(), path, _watch:watch, request:Arc::new(()), result: None, files: None, listed_path: None });
                                cx.notify();
                            }
                        })));
                }
                if let Some(compare) = picker.comparison.as_ref().filter(|c| Arc::ptr_eq(&c.choice, choice)) {
                    if let Some(fields) = &compare.local_commit {
                        area = area.child(self.local_commit_controls(fields, compare, picker, disabled, cx));
                    }
                    let field = compare.path.clone();
                    let selected = choice.clone();
                    let generation = picker.generation.clone();
                    let value = field.read(cx).value().to_string();
                    let (read_label, invalid_ids) = if let Some(fields) = &compare.revisions {
                        area = area.child("Compare the same relative path in two local commits. Enter two different full 40-digit hexadecimal IDs. The path must exist in at least one commit. Protected and conflicted paths are excluded.")
                            .child("From")
                            .child(Input::new(&fields.base).aria_label("Earlier commit ID").disabled(disabled))
                            .child("To · defaults to the inspected checkout HEAD")
                            .child(Input::new(&fields.tip).aria_label("Later commit ID").disabled(disabled));
                        area = area.child(self.git_history_controls(compare, fields, picker, disabled, cx));
                        area = area.child(self.git_changed_commit_controls(compare, fields, picker, disabled, cx));
                        ("Review commit diff", fields.ids(cx).is_none())
                    } else {
                        area = area.child("Enter a relative path to compare HEAD, staged and working contents. Use Review new file for an eligible untracked text file. Protected and conflicted paths are unavailable.");
                        ("Review this path", false)
                    };
                    area = area.child(Input::new(&field).aria_label("Repository file path").disabled(disabled))
                        .child(Button::new("ordinary.saved.worktrees.compare.read").label(read_label)
                            .on_activate(disabled || invalid_ids || !git_compare_path(&value), cx.listener(move |view, _, window, cx| {
                                if field.update(cx, |i,cx| i.marked_text_range(window,cx).is_some()) { return; }
                                let path = field.read(cx).value().to_string();
                                view.review_git_path(selected.clone(), generation.clone(), field.clone(), path, false, GitJump::First, None, window, cx);
                            })));
                    if compare.revisions.is_none() {
                        let selected=choice.clone(); let generation=picker.generation.clone();
                        if choice.selected_checkout() && choice.lock_at_inspection() == Some(false) {
                            let new_choice = choice.clone();
                            let page = picker.generation.clone();
                            let input = compare.path.clone();
                            area = area.child(Button::new("ordinary.saved.worktrees.compare.new")
                                .label("Review new file")
                                .on_activate(disabled || !git_compare_path(&value), cx.listener(move |view, _, window, cx| {
                                    if !window.is_window_active() || !window.is_visible() { return; }
                                    let path = input.read(cx).value().to_string();
                                    view.review_git_path(new_choice.clone(), page.clone(), input.clone(), path, true, GitJump::First, None, window, cx);
                                })));
                        }
                        area=area.child("Discovery supports up to 4,096 combined HEAD and index file entries, with additional object and time limits. Non-text working files appear only when HEAD and the index show a staged change. Binary versions cannot be displayed as text. An oversized or unsupported file can interrupt this page.");
                        area=area.child(Button::new("ordinary.saved.worktrees.files.refresh").label("Find changed tracked files")
                            .on_activate(disabled,cx.listener(move |view,_,window,cx| view.refresh_git_files(selected.clone(),generation.clone(),0,None,window,cx))));
                        if let Some(page)=&compare.files {
                            let files=&page.paths;
                            area=area.child(format!("Candidate window {} · up to 32 eligible tracked paths inspected. Untracked and protected paths are not listed; each window is a fresh working-file observation.{}",
                                page.start/32+1, git_candidate_exclusion_notice(page.excluded)));
                            for (name,label,target,blocked) in [
                                ("previous-window","Previous candidate window",page.start.saturating_sub(32),page.start==0),
                                ("next-window","Next candidate window",page.start+32,!page.more),
                            ] {
                                let selected=choice.clone(); let generation=picker.generation.clone(); let fingerprint=page.fingerprint.clone();
                                let request=compare.request.clone(); let prior_start=page.start;
                                area=area.child(Button::new(format!("ordinary.saved.worktrees.files.{name}")).label(label)
                                    .on_activate(disabled||blocked,cx.listener(move |view,_,window,cx| {
                                        let current=view.navigation.worktree_picker.as_ref().and_then(|p|p.comparison.as_ref())
                                            .is_some_and(|c| Arc::ptr_eq(&c.choice,&selected) && Arc::ptr_eq(&c.request,&request)
                                                && c.files.as_ref().is_some_and(|p|p.start==prior_start && p.fingerprint==fingerprint));
                                        if !current {return;}
                                        view.refresh_git_files(selected.clone(),generation.clone(),target,Some(fingerprint.clone()),window,cx);
                                    })));
                            }
                            if files.is_empty() { area=area.child("No changed eligible files in this window. Later windows may contain changes."); }
                            else { area=area.child("Select a changed path below, then choose Review this path. Previous and next changed file stay within this window."); }
                            let current=files.iter().position(|path|path==&value);
                            for (index, path) in files.iter().enumerate() {
                                let selected=choice.clone(); let generation=picker.generation.clone();
                                let field=compare.path.clone(); let request=compare.request.clone();
                                let prior=value.clone(); let target=path.clone();
                                let fingerprint=page.fingerprint.clone(); let start=page.start;
                                let label=if current==Some(index) { format!("Selected: {path}") }
                                    else { format!("Select: {path}") };
                                area=area.child(Button::new(format!("ordinary.saved.worktrees.files.select.{index}"))
                                    .label(label).on_activate(disabled,cx.listener(move |view,_,window,cx| {
                                        if !view.current_checkout_page(&generation) || !view.navigation.worktrees.iter().any(|r|Arc::ptr_eq(r,&selected)) {return;}
                                        let current=view.navigation.worktree_picker.as_ref().and_then(|p|p.comparison.as_ref())
                                            .is_some_and(|c| Arc::ptr_eq(&c.choice,&selected) && Arc::ptr_eq(&c.request,&request)
                                                && c.path.entity_id()==field.entity_id() && c.path.read(cx).value().as_ref()==prior.as_str()
                                                && c.files.as_ref().is_some_and(|p|p.start==start && p.fingerprint==fingerprint
                                                    && p.paths.get(index)==Some(&target)));
                                        if current {
                                            if let Some(c)=view.navigation.worktree_picker.as_mut().and_then(|p|p.comparison.as_mut()) {
                                                c.listed_path=Some((target.clone(),fingerprint.clone()));
                                            }
                                            field.update(cx,|input,cx|input.set_value(target.clone(),window,cx));
                                        }
                                    })));
                            }
                            if let Some(index)=current {area=area.child(format!("Selected file {} of {} · {}",index+1,files.len(),value));}
                            let (previous,next)=git_file_targets(current,files.len());
                            for (name,label,target) in [
                                ("previous-file","Previous changed file",previous),
                                ("next-file","Next changed file",next),
                            ] {
                                let field=compare.path.clone();let generation=picker.generation.clone();let selected=choice.clone();
                                let path=target.and_then(|i|files.get(i)).cloned();
                                let request=compare.request.clone(); let prior=value.clone();
                                area=area.child(Button::new(format!("ordinary.saved.worktrees.files.{name}"))
                                    .label(label).on_activate(disabled||path.is_none(),cx.listener(move |view,_,window,cx| {
                                        if !view.current_checkout_page(&generation) || !view.navigation.worktrees.iter().any(|r|Arc::ptr_eq(r,&selected)) {return;}
                                        let current=view.navigation.worktree_picker.as_ref().and_then(|p|p.comparison.as_ref())
                                            .is_some_and(|c| Arc::ptr_eq(&c.choice,&selected) && Arc::ptr_eq(&c.request,&request)
                                                && c.path.entity_id()==field.entity_id() && c.path.read(cx).value().as_ref()==prior.as_str()
                                                && target.and_then(|i|c.files.as_ref()?.paths.get(i)).is_some_and(|item|Some(item)==path.as_ref()));
                                        if !current {return;}
                                        if let Some(path)=path.as_ref() {
                                            let fingerprint=view.navigation.worktree_picker.as_ref().and_then(|p|p.comparison.as_ref())
                                                .and_then(|c|c.files.as_ref()).map(|p|p.fingerprint.clone());
                                            if let Some(c)=view.navigation.worktree_picker.as_mut().and_then(|p|p.comparison.as_mut()) {
                                                c.listed_path=fingerprint.map(|f|(path.clone(),f));
                                            }
                                            field.update(cx,|input,cx|input.set_value(path.clone(),window,cx));
                                        }
                                    })));
                            }
                        }
                    }
                    let visible_result = compare.result.as_ref().filter(|result|
                        result.path == value && result.commits == compare.revisions.as_ref().and_then(|r| r.ids(cx)));
                    let announcement = visible_result.map_or_else(|| "Comparison awaiting review.".to_owned(), git_comparison_status);
                    area=area.child(div().id("ordinary.git.comparison.status").track_focus(&compare.status_focus)
                        .role(Role::Status).aria_label(announcement.clone()).child(announcement));
                    if let Some(result)=visible_result {
                            area=area.child(result.text.as_str().to_owned());
                            for staging in [true, false] {
                                let review_token = if staging { result.stage_token } else { result.unstage_token };
                                if result.commits.is_some() || (if staging { review_token.is_none() } else { !result.unstage_preview }) { continue; }
                                let delete = result.stage_delete;
                                let new_file = result.new_file;
                                let choice = compare.choice.clone();
                                let generation=picker.generation.clone();
                                let token=compare.request.clone(); let field=compare.path.clone();
                                let path=result.path.clone(); let fingerprint=result.fingerprint.clone();
                                area=area.child(Button::new(if staging { "ordinary.saved.worktrees.stage.preview" } else { "ordinary.saved.worktrees.unstage.preview" })
                                    .label(if !staging { "Preview unstage" } else if delete { "Preview staged deletion" } else { "Preview stage" })
                                    .on_activate(disabled,cx.listener(move |view,_,window,cx| {
                                        if view.busy() || !view.current_checkout_page(&generation)
                                            || !window.is_window_active() || !window.is_visible()
                                            || !view.navigation.worktrees.iter().any(|r|Arc::ptr_eq(r,&choice)) {return;}
                                        let Some(c)=view.navigation.worktree_picker.as_mut().and_then(|p|p.comparison.as_mut()) else{return;};
                                        if !Arc::ptr_eq(&c.choice,&choice) || !Arc::ptr_eq(&c.request,&token)
                                            || c.path.entity_id()!=field.entity_id() || field.read(cx).value().as_ref()!=path.as_str()
                                            || field.update(cx,|i,cx|i.marked_text_range(window,cx).is_some()) {return;}
                                        if let Some(r)=c.result.as_mut().filter(|r|r.commits.is_none() && r.path==path && r.fingerprint==fingerprint) {
                                            r.show_unstage_preview = !staging; r.show_stage_preview = staging; cx.notify();
                                        }
                                    })));
                                let visible = if staging { result.show_stage_preview } else { result.show_unstage_preview };
                                if visible {
                                    if let Some(review) = review_token.filter(|_| compare.choice.lock_at_inspection() == Some(false)) {
                                        let selected = compare.choice.clone();
                                        let generation = picker.generation.clone();
                                        let request = compare.request.clone();
                                        let field = compare.path.clone();
                                        let path = result.path.clone();
                                        area = area.child(Button::new(if staging { "ordinary.saved.worktrees.stage.confirm" } else { "ordinary.saved.worktrees.unstage.confirm" })
                                            .label(if !staging { "Confirm unstage of entire file" } else if delete { "Confirm stage deletion" } else { "Confirm stage of entire file" })
                                            .on_activate(disabled, cx.listener(move |view, _, window, cx| {
                                                if view.busy() || view.navigation.unknown || !view.current_checkout_page(&generation)
                                                    || !window.is_window_active() || !window.is_visible()
                                                    || !view.navigation.worktrees.iter().any(|row| Arc::ptr_eq(row, &selected))
                                                    || field.update(cx, |i,cx| i.marked_text_range(window,cx).is_some())
                                                { return; }
                                                let Some(c) = view.navigation.worktree_picker.as_mut().and_then(|p| p.comparison.as_mut()) else { return; };
                                                if !Arc::ptr_eq(&c.choice, &selected) || !Arc::ptr_eq(&c.request, &request)
                                                    || c.path.entity_id() != field.entity_id() || field.read(cx).value().as_ref() != path.as_str()
                                                    || c.revisions.is_some() || !c.result.as_ref().is_some_and(|r|
                                                        r.commits.is_none() && r.path == path && (if staging {
                                                            r.new_file == new_file && r.show_stage_preview && r.stage_token == Some(review) && r.stage_delete == delete
                                                        } else {
                                                            r.show_unstage_preview && r.unstage_token == Some(review)
                                                        }))
                                                { return; }
                                                c.result = None;
                                                c.files = None;
                                                c.request = Arc::new(());
                                                let owner = selected.clone();
                                                let filename = path.clone();
                                                let page = generation.clone();
                                                let git_load = view.git_load.begin();
                                                view.status = "Verifying the checkout and staged file…".into();
                                                cx.notify();
                                                let task = cx.background_executor().spawn(async move {
                                                    let deadline = Instant::now() + Duration::from_secs(15);
                                                    if staging && new_file { owner.stage_new_git_file(&filename, review, deadline) }
                                                    else if staging { owner.stage_git_file(&filename, review, deadline) }
                                                    else { owner.unstage_git_file(&filename, review, deadline) }
                                                });
                                                cx.spawn_in(window, async move |view, cx| {
                                                    let outcome = task.await;
                                                    let _ = view.update(cx, |view, cx| {
                                                        if !view.git_load.finish(&git_load) { return; }
                                                        if view.current_checkout_page(&page) {
                                                            view.navigation.worktrees.clear();
                                                            view.navigation.worktree_picker = None;
                                                            view.status = if outcome.is_ok() {
                                                                if staging { "Staged the reviewed change. Refresh worktrees for current status." }
                                                                else { "File unstaged. Working files were unchanged. Refresh worktrees for current status." }
                                                            } else {
                                                                "Index update could not be confirmed. Refresh worktrees and check the index before retrying."
                                                            }.into();
                                                        }
                                                        cx.notify();
                                                    });
                                                }).detach();
                                            })));
                                    }
                                    area = area.child(if staging && new_file {
                                        "Confirming adds this new file to the index as a regular file. Review all pages. The entire file is staged as saved, without filters or line-ending conversion."
                                    } else if staging && delete {
                                        "The tracked file is missing. Confirming removes its entire index entry. Any staged-only content may be lost."
                                    } else if staging {
                                        "Review the unstaged pages. Confirming stages the entire working file exactly as saved, including omitted lines. No filters or line-ending conversion run. This replaces any staged-only content."
                                    } else { "The staged comparison shows what would be reversed for this path. The index entry would match HEAD and your working file would stay intact. This preview makes no changes. Confirming unstages the entire file, including omitted changes. A staged addition becomes untracked. Staged-only content may be lost. Check the staged page count and comparison limits above before confirming. Working-file mode and unavailable binary content are outside this review." });
                                }
                            }

                            let new_file = result.new_file;
                            let (first,previous,next) = git_change_targets(result.selected,result.hunks.len());
                            for (name,label,jump) in [
                                ("previous","Previous comparison page",(result.page>0).then_some(GitJump::Page(result.page.saturating_sub(1)))),
                                ("next","Next comparison page",(result.page+1<result.pages).then_some(GitJump::Page(result.page+1))),
                                ("first-change","First change",first),
                                ("previous-change","Previous change",previous),
                                ("next-change","Next change",next),
                            ] {
                                let choice=choice.clone();let generation=picker.generation.clone();let field=compare.path.clone();
                                let path=result.path.clone();let fingerprint=result.fingerprint.clone();
                                let rendered_request=compare.request.clone();
                                let rendered_page=result.page;
                                let rendered_selection=result.selected;
                                area=area.child(Button::new(format!("ordinary.saved.worktrees.compare.{name}"))
                                    .label(label).on_activate(disabled||jump.is_none(),cx.listener(move |view,_,window,cx| {
                                        let Some(jump)=jump else {return;};
                                        let Some((request,focus))=view.navigation.worktree_picker.as_ref()
                                            .and_then(|p|p.comparison.as_ref())
                                            .filter(|c| Arc::ptr_eq(&c.choice,&choice) && c.path.entity_id()==field.entity_id()
                                                && Arc::ptr_eq(&c.request,&rendered_request)
                                                && c.result.as_ref().is_some_and(|r| r.path==path && r.fingerprint==fingerprint
                                                    && r.page==rendered_page && r.selected==rendered_selection))
                                            .map(|c|(c.request.clone(),c.status_focus.clone())) else {return;};
                                        view.review_git_path(choice.clone(),generation.clone(),field.clone(),path.clone(),new_file,jump,Some(fingerprint.clone()),window,cx);
                                        // Keep focus on a status element that survives the asynchronous
                                        // refresh, only when this navigation actually began.
                                        if window.is_window_active() && window.is_visible()
                                            && view.navigation.worktree_picker.as_ref().and_then(|p|p.comparison.as_ref())
                                                .is_some_and(|c| !Arc::ptr_eq(&c.request,&request)) {
                                            focus.focus(window,cx);
                                        }
                                    })));
                            }
                    }
                }
            }
            if choice.conflicts_at_inspection().is_some_and(|(count,_)| *count>0)
                && choice.selected_checkout() && !choice.archived() && !choice.recovery_only() {
                let generation=picker.generation.clone(); let selected=choice.clone();
                area=area.child(Button::new(format!("ordinary.saved.worktrees.conflict.list.{}",choice.id()))
                    .label("Review conflict paths")
                    .on_activate(disabled,cx.listener(move |view,_,w,cx| {
                        view.read_conflict_page(selected.clone(),generation.clone(),0,None,w,cx);
                    })));
                if let Some(page)=picker.conflict_pages.as_ref()
                    .filter(|p|Arc::ptr_eq(&p.choice,choice)).and_then(|p|p.page.as_ref()) {
                    area=area.child(format!("Conflict page {} · {} eligible paths{}",page.start/8+1,page.paths.len(),
                        if page.excluded {" · Protected or unsupported paths omitted"} else {""}));
                    for (index,(path,mask)) in page.paths.iter().enumerate() {
                        let generation=picker.generation.clone(); let selected=choice.clone();
                        let name=path.clone(); let stage_mask=*mask; let start=page.start;
                        let fingerprint=page.fingerprint.clone();
                        area=area.child(Button::new(format!("ordinary.saved.worktrees.conflict.{}.{index}",choice.id()))
                            .label(format!("Inspect conflict: {path}"))
                            .on_activate(disabled,cx.listener(move |view,_,_,cx| {
                                if !view.current_checkout_page(&generation)
                                    || !view.navigation.worktrees.iter().any(|row|Arc::ptr_eq(row,&selected)) {return;}
                                let Some(picker)=view.navigation.worktree_picker.as_mut() else {return;};
                                let valid=picker.conflict_pages.as_ref().filter(|p|Arc::ptr_eq(&p.choice,&selected))
                                    .and_then(|p|p.page.as_ref()).is_some_and(|p|p.start==start && p.fingerprint==fingerprint
                                        && p.paths.get(index).is_some_and(|(p,m)|p==&name && *m==stage_mask));
                                if valid {
                                    picker.conflict_selection=Some(ConflictSelection {choice:selected.clone(),
                                        path:name.clone(),mask:stage_mask,start,fingerprint:fingerprint.clone(),
                                        request:Arc::new(()),state:ConflictRead::Summary});
                                    cx.notify();
                                }
                            })));
                        if let Some(selection)=picker.conflict_selection.as_ref()
                            .filter(|s|Arc::ptr_eq(&s.choice,choice) && s.path==*path && s.start==page.start
                                && s.fingerprint==page.fingerprint) {
                            area=area.child(format!("{path} · {}",conflict_stage_summary(*mask)));
                            area=self.conflict_details(area,selection,picker,disabled,cx);
                        }
                    }
                    for (id,label,target,blocked) in [
                        ("previous","Previous conflicts",page.start.saturating_sub(8),page.start==0),
                        ("next","Next conflicts",page.start+8,!page.more),
                    ] {
                        let selected=choice.clone(); let generation=picker.generation.clone();
                        let fingerprint=page.fingerprint.clone(); let old_start=page.start;
                        area=area.child(Button::new(format!("ordinary.saved.worktrees.conflicts.{id}"))
                            .label(label).on_activate(disabled||blocked,cx.listener(move |view,_,w,cx| {
                                let valid=view.navigation.worktree_picker.as_ref().and_then(|p|p.conflict_pages.as_ref())
                                    .filter(|p|Arc::ptr_eq(&p.choice,&selected)).and_then(|p|p.page.as_ref())
                                    .is_some_and(|p|p.start==old_start && p.fingerprint==fingerprint);
                                if valid {view.read_conflict_page(selected.clone(),generation.clone(),target,Some(fingerprint.clone()),w,cx);}
                            })));
                    }
                }
            }
            if choice.selected_checkout() && !choice.archived(){area=self.managed_setup_scripts(area,choice,disabled,cx);}
            if choice.selected_checkout() && !choice.archived() && !choice.recovery_only() {
                let (locked, notice) = archive_lock_feedback(choice.lock_at_inspection());
                if let Some(message) = notice {
                    area = area.child(message);
                }
                let current = choice.clone();
                let generation = picker.generation.clone();
                area = area.child(
                    Button::new(format!("ordinary.saved.worktrees.archive.{}", choice.id()))
                        .label(format!("Review archive of {}", choice.branch()))
                        .on_activate(
                            disabled || locked,
                            cx.listener(move |this, _, w, cx| {
                                if this.current_checkout_page(&generation) {
                                    this.review_git_archive(current.clone(), w, cx)
                                }
                            }),
                        ),
                );
            }
            if choice.archived() && choice.has_archive() && !choice.recovery_only() {
                let archived = choice.clone();
                let generation = picker.generation.clone();
                area = area.child(
                    Button::new(format!("ordinary.saved.worktrees.restore.{}", choice.id()))
                        .label(format!("Review restoring {}", choice.branch()))
                        .on_activate(
                            disabled,
                            cx.listener(move |this, _, w, cx| {
                                if this.current_checkout_page(&generation) {
                                    this.review_git_restore(archived.clone(), w, cx)
                                }
                            }),
                        ),
                );
            }
            if choice.recovery_only() {
                area = area.child(format!("Missing checkout · {} · {}", choice.branch(), choice.path()));
            }
            if let Some(commit) = choice.archive_commit() {
                let retained = choice.clone();
                let generation = picker.generation.clone();
                area = area.child(format!("Retained snapshot · {commit}"));
                area = area.child(
                    Button::new(format!("ordinary.saved.worktrees.recover.{}", choice.id()))
                        .label(format!("Review recovery of {}", choice.branch()))
                        .on_activate(
                            disabled,
                            cx.listener(move |this, _, w, cx| {
                                if this.current_checkout_page(&generation) {
                                    this.review_git_creation(Some(retained.clone()), w, cx)
                                }
                            }),
                        ),
                );
            }
            if choice.recovery_only() {
                continue;
            }
            area = area
                .child(format!(
                    "{} · base {} · commit at last check {}",
                    choice.path(),
                    choice.base(),
                    choice.commit()
                ))
                .child(
                    Button::new(format!("ordinary.saved.worktrees.open.{}", choice.id()))
                        .label(format!("Open {}", choice.branch()))
                        .on_activate(
                            disabled,
                            cx.listener(move |this, _, w, cx| {
                                if this.current_checkout_page(&open_generation)
                                    && this.navigation.worktrees.iter().any(|row| Arc::ptr_eq(row, &picked)) {
                                    this.navigate_saved(Action::Managed(picked.clone()), w, cx)
                                }
                            }),
                        ),
                );
        }
        let close_generation = self.navigation.worktree_picker.as_ref().map(|picker| picker.generation.clone());
        area.child(
            Button::new("ordinary.saved.worktrees.close")
                .label("Close worktree list")
                .on_activate(
                    disabled,
                    cx.listener(move |this, _, _, cx| {
                        if this.busy() || !this.navigation.worktree_picker.as_ref().is_some_and(|p|
                            close_generation.as_ref().is_some_and(|generation| Arc::ptr_eq(&p.generation,generation))) { return; }
                        this.navigation.worktrees.clear();
                        this.navigation.checkout_notices.clear();
                        this.navigation.worktree_picker = None;
                        this.navigation.git_open = false;
                        this.navigation.setup=SetupView::default();
                        this.navigation.git_review = None;
                        this.navigation.archive_review = None;
                        this.navigation.restore_review = None;
                        cx.notify();
                    }),
                ),
        )
    }
}
