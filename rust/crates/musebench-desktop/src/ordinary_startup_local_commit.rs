// Session-only text. Never retain the reviewed publication capability or its timestamp.
#[derive(Clone, PartialEq, Eq)]
struct CommitLocation {
    project: String,
    checkout: String,
    path: String,
    branch: String,
}

impl CommitLocation {
    fn new(owner: &Selection, choice: &SavedWorktreeChoice) -> Self {
        Self {
            project: owner.project_id.clone(), checkout: choice.id().into(),
            path: choice.path().into(), branch: choice.branch().into(),
        }
    }
}

struct FailedCommit {
    profile: std::sync::Weak<OrdinaryProfile>,
    generation: String,
    location: CommitLocation,
    name: String,
    email: String,
    message: String,
}

impl FailedCommit {
    fn belongs(&self, profile: &Arc<OrdinaryProfile>, generation: &str) -> bool {
        self.profile.ptr_eq(&Arc::downgrade(profile)) && self.generation == generation
    }
}

struct LocalCommitFields {
    unconfirmed: bool,
    name: Entity<InputState>,
    email: Entity<InputState>,
    message: Entity<gpui_kit::component::input::TextareaState>,
    _subscriptions: [Subscription; 3],
    request: Arc<()>,
    review: Option<(
        musebench_platform::ordinary_profile::GitCommitDraft,
        Arc<musebench_platform::ordinary_profile::GitCommitReview>,
    )>,
}

impl LocalCommitFields {
    fn new(window: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> Self {
        let mut field = |hint: &'static str, max: usize| {
            let input = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(hint)
                    .validate(move |s, _| s.len() <= max && !s.chars().any(char::is_control))
            });
            let watch = cx.subscribe_in(&input, window, |view, input, event, _, cx| {
                if !matches!(event, InputEvent::Change) {
                    return;
                }
                let Some(fields) = view
                    .navigation
                    .worktree_picker
                    .as_mut()
                    .and_then(|p| p.comparison.as_mut())
                    .and_then(|c| c.local_commit.as_mut())
                else {
                    return;
                };
                if [&fields.name, &fields.email]
                    .iter()
                    .any(|i| i.entity_id() == input.entity_id())
                {
                    fields.request = Arc::new(());
                    fields.review = None;
                    cx.notify();
                }
            });
            (input, watch)
        };
        let (name, a) = field("Author name", 128);
        let (email, b) = field("Author email", 254);
        let message = cx.new(|cx| {
            gpui_kit::component::input::TextareaState::new(window, cx)
                .auto_grow(2, 6)
                .placeholder("Commit summary and optional body")
        });
        let c = cx.subscribe_in(&message, window, |view, input, event, _, cx| {
            if !matches!(event, InputEvent::Change) {
                return;
            }
            if let Some(fields) = view
                .navigation
                .worktree_picker
                .as_mut()
                .and_then(|p| p.comparison.as_mut())
                .and_then(|c| c.local_commit.as_mut())
                .filter(|f| f.message.entity_id() == input.entity_id())
            {
                fields.request = Arc::new(());
                fields.review = None;
                cx.notify();
            }
        });
        Self {
            name,
            email,
            message,
            _subscriptions: [a, b, c],
            unconfirmed: false,
            request: Arc::new(()),
            review: None,
        }
    }
}

impl OrdinaryStartupView {
    fn local_commit_controls(
        &self,
        fields: &LocalCommitFields,
        compare: &GitCompare,
        picker: &WorktreePicker,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut panel = div()
            .flex()
            .flex_col()
            .gap_1()
            .child("Commit staged changes locally")
            .child("Copy your draft before leaving. This window remembers the latest rejected draft for up to eight checkouts. Unconfirmed commits require a history check.")
            .child(
                Input::new(&fields.name)
                    .aria_label("Commit author name")
                    .disabled(disabled),
            )
            .child(
                Input::new(&fields.email)
                    .aria_label("Commit author email")
                    .disabled(disabled),
            )
            .child(
                gpui_kit::component::input::Textarea::new(&fields.message)
                    .aria_label("Commit message")
                    .disabled(disabled),
            );
        // Keep a recovery path even when commit publication is uncertain or
        // the rest of the panel is disabled while a request is running.
        let copy_choice = compare.choice.clone();
        panel = panel.child(Button::new("ordinary.git.commit.copy-draft")
            .label("Copy commit draft")
            .on_activate(false, cx.listener(move |view, _, _, cx| {
                let Some(fields) = view.navigation.worktree_picker.as_ref()
                    .and_then(|p| p.comparison.as_ref())
                    .filter(|c| Arc::ptr_eq(&c.choice, &copy_choice))
                    .and_then(|c| c.local_commit.as_ref()) else { return; };
                let text = format!("Author: {} <{}>\n\n{}",
                    fields.name.read(cx).value(), fields.email.read(cx).value(),
                    fields.message.read(cx).value());
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
                view.status = "Commit draft copied.".into();
                cx.notify();
            })));
        if fields.unconfirmed {
            return panel.child("Commit not confirmed. Copy this draft before refreshing, then check local history.");
        }
        let location = CommitLocation::new(&picker.owner, &compare.choice);
        if self.navigation.failed_commits.iter().any(|f| f.location == location
            && f.belongs(&self.saved.profile, &self.saved.generation)) {
            let choice = compare.choice.clone();
            let page = picker.generation.clone();
            let request = fields.request.clone();
            panel = panel.child(Button::new("ordinary.git.commit.restore-failed")
                .label("Restore rejected draft into empty fields")
                .on_activate(disabled, cx.listener(move |view, _, w, cx| {
                    if view.busy() || view.navigation.unknown || !view.current_checkout_page(&page)
                        || !w.is_window_active() || !w.is_visible()
                        || !view.navigation.worktrees.iter().any(|row| Arc::ptr_eq(row, &choice)) { return; }
                    let Some(index) = view.navigation.failed_commits.iter().position(|f| f.location == location
                        && f.belongs(&view.saved.profile, &view.saved.generation)) else { return; };
                    let Some(fields) = view.navigation.worktree_picker.as_mut()
                        .filter(|p| CommitLocation::new(&p.owner, &choice) == location)
                        .and_then(|p| p.comparison.as_mut())
                        .filter(|c| Arc::ptr_eq(&c.choice, &choice))
                        .and_then(|c| c.local_commit.as_mut())
                        .filter(|f| !f.unconfirmed && Arc::ptr_eq(&f.request, &request)) else { return; };
                    if fields.message.update(cx, |s,cx| s.marked_text_range(w,cx).is_some())
                        || [&fields.name, &fields.email].into_iter().any(|i| i.update(cx, |s,cx| s.marked_text_range(w,cx).is_some())) { return; }
                    if !fields.name.read(cx).value().is_empty() || !fields.email.read(cx).value().is_empty()
                        || !fields.message.read(cx).value().is_empty() {
                        view.status = "Copy or clear the current fields before restoring a rejected draft.".into();
                        cx.notify();
                        return;
                    }
                    fields.review = None;
                    fields.request = Arc::new(());
                    let saved = &view.navigation.failed_commits[index];
                    fields.name.update(cx, |s,cx| s.set_value(saved.name.clone(), w, cx));
                    fields.email.update(cx, |s,cx| s.set_value(saved.email.clone(), w, cx));
                    fields.message.update(cx, |s,cx| s.set_value(saved.message.clone(), w, cx));
                    if fields.name.read(cx).value().as_ref() == saved.name.as_str()
                        && fields.email.read(cx).value().as_ref() == saved.email.as_str()
                        && fields.message.read(cx).value().replace("\r\n", "\n") == saved.message {
                        view.navigation.failed_commits.remove(index);
                        view.status = "Restored commit text. Review the staged changes again.".into();
                    } else {
                        view.status = "Some text could not be restored. The rejected draft is still available.".into();
                    }
                    cx.notify();
                })));
        }
        if let Some((draft, review)) = &fields.review {
            panel = panel
                .child(format!(
                    "{} · {} staged paths · parent {}",
                    review.branch,
                    review.changes.len(),
                    review.parent
                ))
                .child(format!(
                    "{} <{}> · {}",
                    draft.name, draft.email, draft.message
                ))
                .child(format!("Proposed commit {}", review.commit));
            for change in &review.changes {
                let kind = match (&change.before, &change.after) {
                    (None, Some(_)) => "Add",
                    (Some(_), None) => "Delete",
                    (Some((a, _)), Some((b, _))) if a != b => "Change mode or contents",
                    _ => "Modify",
                };
                panel = panel.child(format!("{kind} · {}", change.path));
            }
            panel = panel.child("Confirming commits every staged path shown above. Working files stay unchanged. Local hooks and signing are disabled. Nothing is pushed.");
        }
        let mut row = div().flex().flex_wrap().gap_1();
        for publish in [false, true] {
            if publish && fields.review.is_none() {
                continue;
            }
            let choice = compare.choice.clone();
            let commit_location = CommitLocation::new(&picker.owner, &choice);
            let generation = picker.generation.clone();
            let token = fields.request.clone();
            let id = if publish {
                "ordinary.git.commit.confirm"
            } else {
                "ordinary.git.commit.review"
            };
            let label = if publish {
                "Confirm local commit"
            } else {
                "Review staged changes"
            };
            row = row.child(Button::new(id).label(label).on_activate(disabled,
                cx.listener(move |view, _, w, cx| {
                    if view.busy() || view.navigation.unknown || !view.current_checkout_page(&generation)
                        || !w.is_window_active() || !w.is_visible()
                        || !view.navigation.worktrees.iter().any(|row| Arc::ptr_eq(row,&choice)) { return; }
                    let Some(fields) = view.navigation.worktree_picker.as_mut()
                        .and_then(|p| p.comparison.as_mut())
                        .filter(|c| Arc::ptr_eq(&c.choice,&choice))
                        .and_then(|c| c.local_commit.as_mut())
                        .filter(|f| Arc::ptr_eq(&f.request,&token)) else { return; };
                    if fields.unconfirmed { return; }
                    if fields.message.update(cx, |state,cx| state.marked_text_range(w,cx).is_some()) || [&fields.name,&fields.email].into_iter()
                        .any(|i| i.update(cx, |state,cx| state.marked_text_range(w,cx).is_some())) { return; }
                    let name = fields.name.read(cx).value().to_string();
                    let email = fields.email.read(cx).value().to_string();
                    let message = fields.message.read(cx).value().to_string().replace("\r\n","\n");
                    if message.len() > 16 * 1024 {
                        view.status = "Commit message exceeds 16 KiB. Shorten it before review.".into();
                        cx.notify();
                        return;
                    }
                    let (draft, approval) = if publish {
                        let Some((draft, review)) = fields.review.take() else { return; };
                        if draft.name != name || draft.email != email || draft.message != message { return; }
                        (draft, Some(review))
                    } else {
                        fields.review = None;
                        let Ok(now) = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) else { return; };
                        (musebench_platform::ordinary_profile::GitCommitDraft { name, email, message, timestamp: now.as_secs() }, None)
                    };
                    fields.request = Arc::new(());
                    let request = fields.request.clone();
                    let recovery = publish.then(|| FailedCommit {
                        profile: Arc::downgrade(&view.saved.profile),
                        generation: view.saved.generation.clone(),
                        location: commit_location.clone(),
                        name: draft.name.clone(), email: draft.email.clone(), message: draft.message.clone(),
                    });
                    let owner = choice.clone();
                    let page = generation.clone();
                    let git_load = view.git_load.begin();
                    view.status = if publish { "Checking the reviewed commit…" } else { "Reading the staged index…" }.into();
                    cx.notify();
                    let job = cx.background_executor().spawn(async move {
                        let deadline = Instant::now() + Duration::from_secs(30);
                        if let Some(review) = approval {
                            owner.publish_git_commit(&draft, &review, deadline).map(|_| None)
                        } else {
                            owner.review_git_commit(&draft, deadline).map(|review| Some((draft, Arc::new(review))))
                        }
                    });
                    cx.spawn_in(w, async move |view,cx| {
                        let result = job.await;
                        let _ = view.update(cx, |view, cx| {
                            if !view.git_load.finish(&git_load) { return; }
                            cx.notify();
                            // The platform reports Unknown once publication has been attempted.
                            // Never turn an uncertain result into a reusable draft.
                            let rejected = matches!(&result, Err(ColdComposerError::Stale | ColdComposerError::Unsupported));
                            if let Some(saved) = recovery.filter(|f| f.belongs(&view.saved.profile, &view.saved.generation)) {
                                let drafts = &mut view.navigation.failed_commits;
                                drafts.retain(|f| f.belongs(&view.saved.profile, &view.saved.generation)
                                    && f.location != saved.location);
                                if rejected {
                                    drafts.insert(0, saved);
                                    drafts.truncate(8);
                                }
                            }
                            if !view.current_checkout_page(&page) { return; }
                            if publish {
                                if result.is_ok() {
                                    view.navigation.worktrees.clear();
                                    view.navigation.worktree_picker = None;
                                    view.status = "Created the local commit. Refresh worktrees to see the new history.".into();
                                } else {
                                    if !rejected {
                                        if let Some(fields) = view.navigation.worktree_picker.as_mut()
                                            .and_then(|p| p.comparison.as_mut()).and_then(|c| c.local_commit.as_mut())
                                            .filter(|f| Arc::ptr_eq(&f.request,&request)) {
                                            fields.unconfirmed = true;
                                        }
                                    }
                                    view.status = if rejected {
                                        "Commit rejected before publication. Your draft remains here; review staged changes again."
                                    } else {
                                        "Commit not confirmed. Copy the draft, refresh worktrees and check the branch before retrying."
                                    }.into();
                                }
                                return;
                            }
                            let Some(fields) = view.navigation.worktree_picker.as_mut()
                                .and_then(|p| p.comparison.as_mut()).and_then(|c| c.local_commit.as_mut())
                                .filter(|f| Arc::ptr_eq(&f.request,&request)) else { return; };
                            if let Ok(Some(review)) = result {
                                fields.review = Some(review);
                                view.status = "Review the staged paths and commit identity before confirming.".into();
                            } else {
                                view.status = "Could not prepare a commit. Check the author, message, staged changes and checkout status.".into();
                            }
                        });
                    }).detach();
                })));
        }
        panel.child(row)
    }
}
