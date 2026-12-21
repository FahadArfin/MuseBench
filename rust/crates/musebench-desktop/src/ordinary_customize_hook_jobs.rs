use super::*;

type Loaded = (SavedCustomize, String, Vec<ProjectHook>, Option<SavedHookPresets>);

fn read_hooks(profile: Arc<OrdinaryProfile>, selection: &Selection) -> Result<Loaded, ColdComposerError> {
    let until = Instant::now() + READ_BUDGET;
    let owner = SavedCustomize::open(
        profile.clone(),
        &selection.project_id,
        selection.task_id.as_deref(),
        until,
    )?;
    let (root, items) = owner.project_hooks(until)?;
    // Presets have their own source revision. Missing or invalid presets do
    // not prevent the user from disabling or removing a project command.
    let presets = SavedHookPresets::read(profile, Instant::now() + READ_BUDGET).ok();
    Ok((owner, root, items, presets))
}

impl OrdinaryStartupView {
    fn begin_hook_job(&mut self, message: &str, cx: &mut Context<Self>) -> Option<u64> {
        if self.customize.pending { return None; }
        let attempt = self.customize.attempt.checked_add(1)?;
        self.customize.attempt = attempt;
        self.customize.pending = true;
        self.customize.notice = message.into();
        if let Some(editor) = self.customize.hooks.as_mut() {
            editor.invalidate();
        }
        cx.notify();
        Some(attempt)
    }

    fn finish_hook_job(&mut self, target: &Target, attempt: u64, cx: &mut Context<Self>) -> bool {
        if self.customize.attempt != attempt || !self.customize.pending { return false; }
        self.customize.pending = false;
        cx.notify();
        if Target::current(self).as_ref() != Some(target) {
            self.customize.notice.clear();
            return false;
        }
        self.customize.notice.clear();
        true
    }

    pub(super) fn inspect_hooks(&mut self, target: Target, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(editor) = &self.customize.hooks {
            if editor.target != target || editor.composing(w, cx) {
                return;
            }
        }
        let Some(attempt) = self.begin_hook_job("Reading project hooks and local presets…", cx) else { return };
        let profile = self.saved.profile.clone();
        let selection = target.selection.clone();
        let job = cx
            .background_executor()
            .spawn(async move { read_hooks(profile, &selection) });
        cx.spawn_in(w, async move |this, cx| {
            let result = job.await;
            let _ = this.update_in(cx, |this, w, cx| {
                if !this.finish_hook_job(&target, attempt, cx) { return; }
                let state = &mut this.customize;
                let Ok((owner, root, items, presets)) = result else {
                    if let Some(editor) = state.hooks.as_mut() { editor.owner = None; }
                    state.notice = "Could not verify this project’s hook settings. Check the selection and refresh before saving.".into();
                    return;
                };
                if let Some(editor) = state.hooks.as_mut() {
                    if editor.root != root {
                        editor.owner = None;
                        state.notice = "The project folder changed. Discard the old draft and reopen Hooks before continuing.".into();
                        return;
                    }
                    let keep_commands = editor.changed(cx);
                    let keep_name = editor.name_changed(cx);
                    if !keep_commands { editor.replace(&items, w, cx); }
                    editor.owner = Some(owner);
                    editor.saved = items;
                    editor.presets = presets;
                    if editor.selected().is_none() { editor.preset_id = None; }
                    if !keep_name { editor.select(editor.preset_id.clone(), w, cx); }
                    if keep_commands || keep_name {
                        state.notice = "Refreshed saved settings and kept your draft. Review it against the current project hooks before saving.".into();
                    }
                } else {
                    let rows = items.iter().map(|h| Row::new(h, w, cx)).collect();
                    state.hooks = Some(Editor {
                        target, root, owner: Some(owner), saved: items, rows, reviewed: None,
                        presets, preset_id: None, preset_name: Field::new("", 80, w, cx), prompt: None,
                    });
                }
            });
        }).detach();
    }

    pub(super) fn save_reviewed_hooks(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.customize.pending || self.customize.attempt == u64::MAX { return; }
        let Some(editor) = self.customize.hooks.as_mut() else {
            return;
        };
        let Some(reviewed) = editor.reviewed.take() else {
            return;
        };
        if !editor.changed(cx) || editor.validated(cx).as_ref().ok() != Some(&reviewed) {
            self.customize.notice = "The draft changed. Review the current commands before saving.".into();
            cx.notify();
            return;
        }
        let Some(mut owner) = editor.owner.take() else {
            return;
        };
        let target = editor.target.clone();
        let root = editor.root.clone();
        let Some(attempt) = self.begin_hook_job("Saving reviewed project hooks…", cx) else { return };
        let job = cx.background_executor().spawn(async move {
            // Use only the owner that produced the reviewed snapshot. A write
            // consumes its read, so arm a subsequent edit with a fresh read.
            owner.save_project_hooks(reviewed.clone(), Instant::now() + READ_BUDGET)?;
            let current = owner
                .project_hooks(Instant::now() + READ_BUDGET)
                .is_ok_and(|(folder, hooks)| folder == root && hooks == reviewed);
            Ok::<_, ColdComposerError>((current.then_some(owner), reviewed))
        });
        cx.spawn_in(w, async move |this, cx| {
            let result = job.await;
            let _ = this.update_in(cx, |this, w, cx| {
                if !this.finish_hook_job(&target, attempt, cx) { return; }
                let state = &mut this.customize;
                let Some(editor) = state.hooks.as_mut() else { return };
                state.notice = match result {
                    Ok((owner, items)) => {
                        if editor.validated(cx).as_ref().ok() == Some(&items) {
                            editor.replace(&items, w, cx);
                        }
                        editor.owner = owner;
                        editor.saved = items;
                        if editor.owner.is_none() {
                            "Saved project hooks. Refresh to inspect the current settings before another save."
                        } else if editor.saved.iter().any(|item| item.enabled) {
                            "Saved project hooks. Approve enabled commands again before starting a new interactive Muse session."
                        } else {
                            "Saved project hooks. No commands are enabled."
                        }
                    }
                    Err(ColdComposerError::Unknown) => "The save outcome is unknown. Refresh and inspect the saved hooks before retrying.",
                    Err(_) => "Could not save against the inspected project. Refresh and review the current hooks before retrying.",
                }.into();
            });
        }).detach();
    }

    pub(super) fn write_hook_preset(&mut self, action: HookAction, w: &mut Window, cx: &mut Context<Self>) {
        if self.customize.pending || self.customize.attempt == u64::MAX { return; }
        let Some(editor) = self.customize.hooks.as_mut() else {
            return;
        };
        let Some(store) = editor.presets.as_ref() else {
            return;
        };
        let id = match action {
            HookAction::Create if store.items().len() < MAX_PRESETS => None,
            HookAction::Update | HookAction::Delete => {
                let Some(selected) = editor.selected() else { return };
                Some(selected.id.clone())
            }
            _ => return,
        };
        let delete = matches!(action, HookAction::Delete);
        let name = editor.preset_name.text(cx);
        let name = name
            .trim_matches(|c: char| c == '\u{feff}' || (c != '\u{85}' && c.is_whitespace()))
            .to_owned();
        let items = if delete {
            if editor.name_changed(cx) {
                return;
            }
            Vec::new()
        } else {
            if name.is_empty()
                || name.chars().any(|c| c <= '\u{1f}' || c == '\u{7f}')
                || store
                    .items()
                    .iter()
                    .any(|p| Some(&p.id) != id.as_ref() && p.name.to_lowercase() == name.to_lowercase())
            {
                self.customize.notice =
                    "Choose a unique preset name on one line, up to 80 characters.".into();
                cx.notify();
                return;
            }
            let Ok(items) = editor.validated(cx) else { return };
            items
        };
        let target = editor.target.clone();
        let Some(store) = editor.presets.take() else {
            return;
        };
        let Some(attempt) = self.begin_hook_job(
            if delete {
                "Removing local preset…"
            } else {
                "Saving local preset…"
            },
            cx,
        ) else { return };
        let job = cx.background_executor().spawn(async move {
            let until = Instant::now() + READ_BUDGET;
            if delete {
                let id = id.as_deref().ok_or(ColdComposerError::Stale)?;
                return store.remove(id, until).map(|store| (store, None));
            }
            let store = store.save(id.as_deref(), &name, items, until)?;
            let selected = store
                .items()
                .iter()
                .find(|p| p.name == name)
                .map(|p| p.id.clone());
            Ok((store, selected))
        });
        cx.spawn_in(w, async move |this, cx| {
            let result = job.await;
            let _ = this.update_in(cx, |this, w, cx| {
                if !this.finish_hook_job(&target, attempt, cx) {
                    return;
                }
                let state = &mut this.customize;
                let Some(editor) = state.hooks.as_mut() else {
                    return;
                };
                state.notice = match result {
                    Ok((store, id)) => {
                        editor.presets = Some(store);
                        editor.select(id, w, cx);
                        if delete {
                            "Removed the preset. Project hooks are unchanged."
                        } else {
                            "Saved the local preset. Project hooks are unchanged."
                        }
                    }
                    Err(ColdComposerError::Unknown) => {
                        "The preset change could not be verified. Refresh before trying again."
                    }
                    Err(_) => {
                        "Could not save against the inspected presets. Refresh the list before trying again."
                    }
                }
                .into();
            });
        })
        .detach();
    }
}
