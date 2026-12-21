use super::*;

struct Inventory {
    owner: SavedCustomize,
    review: Option<ServerReview>,
}

fn inspect(profile: Arc<OrdinaryProfile>, target: &Binding) -> Result<Inventory, ColdComposerError> {
    let deadline = Instant::now() + READ_BUDGET;
    let owner = match &target.selection {
        Some(s) => SavedCustomize::open(profile, &s.project_id, s.task_id.as_deref(), deadline)?,
        None => SavedCustomize::profile_only(profile, deadline)?,
    };
    let review = owner.review_servers(Instant::now() + READ_BUDGET).ok();
    Ok(Inventory { owner, review })
}

fn reflects(
    review: &ServerReview,
    change: &ServerAction,
    before: Option<&ServerRow>,
) -> bool {
    let get = |name: &str| review.rows.iter().find(|r| r.name == name);
    let unchanged = |row: &ServerRow| before.is_some_and(|prior| {
        row.name == prior.name && row.options == prior.options && row.details == prior.details
            && row.required == prior.required && row.conflicted == prior.conflicted
    });
    match change {
        ServerAction::Save(draft) => get(name_of(draft)).is_some_and(|r| {
            !r.conflicted && r.approved && r.enabled && !r.required && r.options.is_empty() && r.details.as_ref() == Some(draft)
        }),
        ServerAction::SaveWithOptions(draft,raw) => get(name_of(draft)).is_some_and(|r| {
            !r.conflicted && r.approved && r.enabled && !r.required && r.details.as_ref()==Some(draft)
                && draft.review_options(raw).is_ok_and(|expected| expected==r.options)
        }),
        ServerAction::ReplaceDefinition { name, revision, draft } => get(name).is_some_and(|row| {
            before.is_some_and(|prior| prior.name == *name && prior.revision == *revision
                && editable(row) && !row.approved && !row.enabled && row.revision != *revision
                && row.details.as_ref() == Some(draft) && row.required == prior.required
                && row.options == prior.options && row.options_json == prior.options_json)
        }),
        ServerAction::UpdateOptions { name, revision, options, required } => get(name).is_some_and(|row| {
            before.is_some_and(|prior| prior.name == *name && prior.revision == *revision
                && row.revision != *revision && editable(row)
                && row.required == *required && row.details == prior.details
                && prior.working_folder_changes(options).is_ok_and(|changed| {
                    if changed { !row.approved && !row.enabled }
                    else { row.approved && row.enabled == prior.enabled }
                })
                && row.details.as_ref().is_some_and(|draft| {
                    draft.review_options(options).is_ok_and(|expected| expected == row.options)
                }))
        }),
        ServerAction::Approve(name) => get(name).is_some_and(|r| {
            !r.conflicted && r.approved && unchanged(r)
                && before.is_some_and(|prior| r.enabled == prior.enabled && r.revision == prior.revision)
        }),
        ServerAction::Enable(name) => get(name)
            .is_some_and(|r| !r.conflicted && r.enabled && r.approved && unchanged(r)),
        ServerAction::Disable(name) => get(name).is_some_and(|r| !r.enabled && unchanged(r)
            && before.is_some_and(|prior| r.approved == (prior.approved && !prior.conflicted))),
        ServerAction::Remove(name) => get(name).is_none(),
    }
}

impl OrdinaryStartupView {
    pub(in crate::ordinary_startup_view::customize) fn inspect_servers(
        &mut self,
        keep_draft: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(binding) = Binding::current(self) else {
            return;
        };
        if self.busy() || self.customize.project_mcp.active() || self.customize.servers.request.is_some()
            || self.customize.servers.auth.is_some() || self.customize.servers.auth_run.is_some() {
            return;
        }
        let Some(attempt) = self.customize.attempt.checked_add(1) else {
            self.customize.notice = "Customize needs to be reopened before inspecting servers.".into();
            cx.notify(); return;
        };
        let state = &mut self.customize;
        let (form, recipe) = if keep_draft && state.servers.binding.as_ref() == Some(&binding) {
            (state.servers.form.take(), state.servers.recipe.take())
        } else {
            if state.server_edits(cx) {
                return;
            }
            (None, None)
        };
        state.servers = Pane {
            binding: Some(binding.clone()),
            form,
            recipe,
            ..Default::default()
        };
        state.owner = None;
        state.attempt = attempt;
        state.pending = true;
        state.confirm = false;
        state.notice = "Reading local MCP settings and access reviews…".into();
        let profile = self.saved.profile.clone();
        let expected_profile = profile.clone();
        let target = binding.clone();
        let job = cx
            .background_executor()
            .spawn(async move { inspect(profile, &target) });
        cx.spawn(async move |view,cx| {
            let result = job.await;
            let _ = view.update(cx, |v,cx| {
                if v.customize.attempt != attempt || !v.customize.pending { return; }
                v.customize.pending = false;
                cx.notify();
                if !Arc::ptr_eq(&v.saved.profile, &expected_profile)
                    || Binding::current(v).as_ref() != Some(&binding) { return; }
                let state = &mut v.customize;
                match result {
                    Ok(Inventory { owner, review }) => {
                        state.owner = Some((binding.selection, owner));
                        state.servers.review = review;
                        state.servers.changed();
                        state.notice = if state.servers.review.is_none() {
                            "Could not verify server settings and access reviews together. Only inventory information is available.".into()
                        } else if state.servers.recipe.is_some() {
                            "Review the recommended server before adding it to your CLI profile.".into()
                        } else if state.servers.form.is_some() {
                            "Refreshed profile settings. Review your draft against the current server list.".into()
                        } else { String::new() };
                    }
                    Err(_) => state.notice = "The selected project or local profile could not be verified. Inspect the settings again after pending changes finish.".into(),
                }
            });
        }).detach();
        cx.notify();
    }

    pub(super) fn commit_server(&mut self, binding: Binding, cx: &mut Context<Self>) {
        if self.busy() || Binding::current(self).as_ref() != Some(&binding) { return; }
        let Some(attempt) = self.customize.attempt.checked_add(1) else {
            self.customize.notice = "Customize needs to be reopened before saving a server.".into();
            cx.notify(); return;
        };
        let state = &mut self.customize;
        let pane = &mut state.servers;
        let Some(request) = pane.request.as_ref() else {
            return;
        };
        // Reconstruct the exact canonical draft or row action at invocation.
        // The platform then checks this owner's pinned settings and reviews.
        let operation = Edit::from_action(request);
        if pane.proposal(operation, cx).as_ref().ok() != Some(request) {
            pane.changed();
            state.notice = "The server details changed. Review them again before saving.".into();
            cx.notify();
            return;
        }
        let before = pane.selected().cloned();
        let Some((_, mut owner)) = state.owner.take() else {
            return;
        };
        let Some(review) = pane.review.take() else { return };
        let Some(change) = pane.request.take() else { return };
        let replaced = match &change {
            ServerAction::ReplaceDefinition { name, .. } => Some(name.clone()),
            ServerAction::UpdateOptions { name, options, .. }
                if before.as_ref().is_some_and(|row| row.working_folder_changes(options) == Ok(true)) =>
                Some(name.clone()),
            _ => None,
        };
        pane.changed();
        pane.selected = None;
        pane.offset = 0;
        state.attempt = attempt;
        state.pending = true;
        state.notice = "Applying the reviewed local MCP change…".into();
        let profile = self.saved.profile.clone();
        let expected_profile = profile.clone();
        let target = binding.clone();
        let job = cx.background_executor().spawn(async move {
            let result = owner.change_server(review, change.clone(), Instant::now() + READ_BUDGET);
            drop(owner);
            result?;
            let fresh = inspect(profile, &target).ok();
            let observed = fresh
                .as_ref()
                .and_then(|s| s.review.as_ref())
                .is_some_and(|r| reflects(r, &change, before.as_ref()));
            Ok::<_, ColdComposerError>((fresh, observed))
        });
        cx.spawn(async move |view, cx| {
            let result = job.await;
            let _ = view.update(cx, |v,cx| {
                if v.customize.attempt != attempt || !v.customize.pending { return; }
                v.customize.pending = false;
                cx.notify();
                if !Arc::ptr_eq(&v.saved.profile, &expected_profile)
                    || Binding::current(v).as_ref() != Some(&binding) { return; }
                let state = &mut v.customize;
                state.servers.changed();
                state.notice = match result {
                    Ok((fresh, observed)) => {
                        // A completed write is not a confirmed readback. Retain
                        // the draft until a fresh review proves the outcome.
                        let recipe = if observed {
                            state.servers.form = None;
                            state.servers.recipe.take()
                        } else {
                            None
                        };
                        if let Some(inventory) = fresh {
                            state.owner = Some((binding.selection, inventory.owner));
                            if observed {
                                state.servers.review = inventory.review;
                                if let Some(index) = replaced.as_ref().and_then(|name| {
                                    state.servers.review.as_ref()?.rows.iter().position(|row| &row.name == name)
                                }) {
                                    state.servers.selected = Some(index);
                                    state.servers.offset = index / PAGE * PAGE;
                                }
                            }
                        }
                        if observed {
                            match operation {
                                Edit::Add if recipe.is_some_and(|r| r.oauth) =>
                                    "Saved and approved the HTTPS server. Use the official Muse CLI for provider sign-in. Tool availability has not been checked.",
                                Edit::Add if recipe.is_some() =>
                                    "Saved and approved the public documentation server. No provider sign-in is required for this endpoint.",
                                Edit::Add => "Added this optional server and confirmed its enabled and approved settings in the local profile.",
                                Edit::UpdateOptions if replaced.is_some() => "Saved the working folder change, disabled the server and cleared approval. Review the server again before enabling.",
                                Edit::UpdateOptions => "Confirmed the new options and access review. The server’s enabled setting is unchanged.",
                                Edit::ReplaceDefinition => "Saved the new connection disabled and cleared its previous approval. Review enabling when ready.",
                                Edit::Approve => "Confirmed the saved access review. The server’s enabled setting is unchanged.",
                                Edit::Enable => "Confirmed the enabled setting and access review in the local profile.",
                                Edit::Disable => "Confirmed the disabled setting in the local profile.",
                                Edit::Remove => "Confirmed removal from the local profile. Provider credentials are unchanged.",
                            }
                        } else {
                            "The local write completed, but the current profile could not confirm the requested state. Any draft is retained. Inspect again before making another change."
                        }
                    }
                    Err(ColdComposerError::Unknown) => "The change or temporary-file cleanup could not be confirmed. Inspect the local profile before trying again.",
                    Err(ColdComposerError::Stale) => "The saved settings, access reviews or selection changed. Inspect again and review a fresh change.",
                    Err(_) if matches!(operation, Edit::UpdateOptions) && replaced.is_some() =>
                        "Could not verify this change. Check that the folder exists inside the selected project and uses its exact local path, then inspect again.",
                    Err(_) => "Could not apply this configuration safely. Check the local profile and inspect again.",
                }.into();
            });
        }).detach();
        cx.notify();
    }
}
