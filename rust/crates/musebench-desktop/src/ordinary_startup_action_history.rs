use super::*;
use musebench_platform::ordinary_profile::SavedCheckOutputs;

// Histories belong to the selected saved chat and to one verified output source.
// A run can have a historical action definition, independent of current edits.
pub(super) struct ActionHistory {
    owner: Selection,
    generation: String,
    source: Arc<SavedCheckOutputs>,
    opened: Option<(usize, String)>,
}

impl ActionHistory {
    pub(super) fn inspect(profile: Arc<OrdinaryProfile>, owner: Selection, generation: String) -> Option<Self> {
        Self::inspect_detailed(profile, owner, generation).ok()
    }

    fn inspect_detailed(profile: Arc<OrdinaryProfile>, owner: Selection, generation: String) -> Result<Self, ColdComposerError> {
        let source = SavedCheckOutputs::inspect(
            profile,
            &owner.project_id,
            owner.task_id.as_deref().ok_or(ColdComposerError::Stale)?,
            Instant::now() + Duration::from_secs(15),
        )?;
        Ok(Self { owner, generation, source: Arc::new(source), opened: None })
    }

    pub(super) fn current(&self, view: &OrdinaryStartupView) -> bool {
        view.action_history_scope(&self.owner, &self.generation)
    }
}

impl OrdinaryStartupView {
    pub(in crate::ordinary_startup_view) fn private_action_details_visible(&self) -> bool {
        self.project_actions.history.as_ref().is_some_and(|history| {
            history.opened.is_some() && history.current(self)
        })
    }

    fn action_history_scope(&self, owner: &Selection, generation: &str) -> bool {
        self.section == Section::Code
            && !self.closing
            && self.saved.generation == generation
            && self.selected.as_ref() == Some(owner)
            && self.saved.sidebar.active.as_ref() == Some(owner)
            && self.project_actions.owner.as_ref() == Some(owner)
            && !self.project_apps_private()
    }

    fn action_history_can_read(&self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        !self.busy()
            && !self.project_actions.editor.as_ref().is_some_and(|editor| editor.composing(w, cx))
    }

    fn refresh_action_history(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(owner) = self.project_actions.owner.clone() else { return };
        let generation = self.saved.generation.clone();
        if !self.action_history_scope(&owner, &generation) || !self.action_history_can_read(w, cx) {
            return;
        }
        let profile = self.saved.profile.clone();
        let source_owner = owner.clone();
        let source_generation = generation.clone();
        self.project_actions.pending = true;
        self.project_actions.history = None;
        let read = cx.background_executor().spawn(async move {
            ActionHistory::inspect_detailed(profile, source_owner, source_generation)
        });
        cx.spawn_in(w, async move |view, cx| {
            let result = read.await;
            let _ = view.update(cx, |view, cx| {
                view.project_actions.pending = false;
                if view.action_history_scope(&owner, &generation) {
                    match result {
                        Ok(history) => view.project_actions.history = Some(history),
                        Err(error) => {
                            view.project_actions.history = None;
                            view.status = match error {
                                ColdComposerError::Stale => "The selected chat or its saved history changed. Refresh recent action runs.",
                                ColdComposerError::Unknown => "Saved action history could not be verified. Refresh recent action runs.",
                                ColdComposerError::Unsupported => "Saved action history is unavailable or contains unsupported data.",
                            }.into();
                        }
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn toggle_inline_action_details(
        &mut self, source: &Arc<SavedCheckOutputs>, index: usize,
        w: &mut Window, cx: &mut Context<Self>,
    ) {
        if !self.action_history_can_read(w, cx) { return; }
        let Some(history) = self.project_actions.history.as_ref().filter(|history|
            history.current(self) && Arc::ptr_eq(&history.source, source)
        ) else { return };
        let owner = history.owner.clone();
        let generation = history.generation.clone();
        let Some(history) = self.project_actions.history.as_mut() else { return };
        if history.opened.take().is_some_and(|(at, _)| at == index) {
            cx.notify();
            return;
        }
        let source = source.clone();
        let request = source.clone();
        self.project_actions.pending = true;
        let read = cx.background_executor().spawn(async move { request.action_details(index) });
        cx.spawn_in(w, async move |view, cx| {
            let result = read.await;
            let _ = view.update(cx, |view, cx| {
                view.project_actions.pending = false;
                if view.action_history_scope(&owner, &generation) {
                    if let Some(history) = view.project_actions.history.as_mut().filter(|history|
                        Arc::ptr_eq(&history.source, &source)
                    ) {
                        match result {
                            Ok(details) => history.opened = Some((index, details)),
                            Err(_) => {
                                view.project_actions.history = None;
                                view.status = "Saved action history changed. Refresh recent action runs.".into();
                            }
                        }
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    pub(super) fn action_history_controls(
        &self, mut pane: Div, busy: bool, cx: &mut Context<Self>,
    ) -> Div {
        pane = pane.child(div().id("ordinary.actions.history.heading")
            .role(Role::Heading).child("Recent action runs in this chat"))
            .child(Button::new("ordinary.actions.history.refresh")
                .label("Refresh recent action runs")
                .on_activate(busy, cx.listener(|view, _, w, cx| view.refresh_action_history(w, cx))));
        let Some(history) = self.project_actions.history.as_ref().filter(|h| h.current(self)) else {
            return pane.child(if self.project_actions.pending {
                "Checking saved action history..."
            } else {
                "Saved action history is unavailable. Refresh to check again."
            });
        };
        if history.source.action_history().len() == 0 {
            return pane.child("No eligible saved action runs were found for this chat.");
        }
        pane = pane.child("Newest first. Saved excerpts may contain private information. Named actions do not count toward validation.");
        for (index, label) in history.source.action_history().enumerate() {
            let source = history.source.clone();
            let opened = history.opened.as_ref().filter(|(at, _)| *at == index);
            let verb = if opened.is_some() { "Hide" } else { "Review" };
            pane = pane.child(Button::new(format!("ordinary.actions.history.run.{index}"))
                .label(format!("{verb} \u{b7} {label}"))
                .on_activate(busy, cx.listener(move |view, _, w, cx| {
                    view.toggle_inline_action_details(&source, index, w, cx)
                })));
            if let Some((_, details)) = opened {
                pane = pane.child(div().id("ordinary.actions.history.details")
                    .role(Role::Label).aria_value(details.clone()).child(details.clone()));
            }
        }
        pane
    }
}
