use super::*;
use gpui_kit::component::{
    input::{InputEvent, Textarea, TextareaState},
};
use musebench_platform::ordinary_profile::{
    ColdComposerError, OrdinarySavedNavigation, SavedGoalChange as Change, SavedTaskGoal,
};

#[path="ordinary_startup_goal_continuation.rs"]
mod continuation;
fn valid_goal_objective(value:&str) -> bool {
    value.encode_utf16().count() <= 1000
        && !value.trim_matches(|c:char| c == '\u{feff}' || c != '\u{85}' && c.is_whitespace()).is_empty()
}

pub(super) struct GoalEditor {
    flow:continuation::Continuation,
    owner: Option<SavedTaskGoal>,
    bound: Option<Selection>,
    input: Entity<TextareaState>,
    original: String,
    pub(super) pending: bool,
    edit_ticket: Option<Arc<()>>,
    uncertain: bool,
    _change: Subscription,
}
impl GoalEditor {
    pub(super) fn new(window: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> Self {
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(2, 5)
                .placeholder("Objective for this chat")
        });
        let change = cx.subscribe_in(&input, window, |view, field, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                if &view.goal.input == field { view.goal.flow.invalidate_review(); }
                cx.notify();
            }
        });
        Self {
            flow:Default::default(),
            owner: None,
            bound: None,
            input,
            original: String::new(),
            pending: false,
            edit_ticket: None,
            uncertain: false,
            _change: change,
        }
    }
    fn dirty(&mut self, window: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> bool {
        self.bound.is_some()
            && (self.input.read(cx).value().as_ref() != self.original
                || self
                    .input
                    .update(cx, |v, cx| v.marked_text_range(window, cx).is_some()))
    }
    fn dismiss(&mut self) {
        self.flow=Default::default();
        self.bound = None;
        self.owner = None;
        self.original.clear();
        self.edit_ticket = None;
    }
}
impl OrdinaryStartupView {
    pub(super) fn goal_allows_navigation(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        closing: bool,
    ) -> bool {
        if self.goal.pending || self.goal.dirty(window, cx) || self.goal.uncertain && !closing {
            self.section = Section::Goal;
            self.status = if self.goal.pending {
                "Wait for the goal update to finish."
            } else if self.goal.uncertain {
                "Reopen the workspace to verify the last goal change."
            } else {
                "Save or discard the goal edit before leaving."
            }
            .into();
            cx.notify();
            return false;
        }
        self.goal.dismiss();
        true
    }
    pub(super) fn edit_goal(&mut self, change: Option<Change>, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || self.goal.uncertain || self.saved.sidebar.active != self.selected {
            return;
        }
        let Some(target) = self.selected.clone() else {
            return;
        };
        let Some(task) = target.task_id.clone() else {
            return;
        };
        let saved = self.goal.owner.clone();
        if change.is_none() {
            if !self.allow_native_navigation(window, cx) {
                return;
            }
            self.section = Section::Goal;
            self.goal.bound = Some(target.clone());
            self.goal.original.clear();
            self.goal
                .input
                .update(cx, |i, cx| i.set_value("", window, cx));
        } else if self.goal.bound.as_ref() != Some(&target)
            || saved.is_none()
            || self
                .goal
                .input
                .update(cx, |i, cx| i.marked_text_range(window, cx).is_some())
        {
            return;
        }
        let updated = change.is_some();
        if updated { self.goal.flow.invalidate_review(); }
        let profile = self.saved.profile.clone();
        let expected_profile = profile.clone();
        let expected_generation = self.saved.generation.clone();
        let expected_target = target.clone();
        let ticket = Arc::new(());
        self.goal.edit_ticket = Some(ticket.clone());
        self.goal.pending = true;
        self.status = if updated {
            "Saving the reviewed chat goal…"
        } else {
            "Reading the saved chat goal…"
        }
        .into();
        let db = cx.background_executor().spawn(async move {
            let d = Instant::now() + Duration::from_secs(8);
            if let Some(change) = change {
                OrdinarySavedNavigation::change_goal(
                    profile.clone(),
                    saved.ok_or(ColdComposerError::Stale)?,
                    change,
                    d,
                )?;
            }
            OrdinarySavedNavigation::review_goal(profile, &target.project_id, &task, d).map_err(
                |e| {
                    if updated {
                        ColdComposerError::Unknown
                    } else {
                        e
                    }
                },
            )
        });
        cx.spawn_in(window,async move|this,cx|{let result=db.await;let _=this.update_in(cx,|this,w,cx|{
            if !this.goal.edit_ticket.as_ref().is_some_and(|current| Arc::ptr_eq(current, &ticket)) { return; }
            this.goal.edit_ticket=None;
            this.goal.pending=false;
            if this.closing || this.section != Section::Goal
                || this.goal.bound.as_ref() != Some(&expected_target)
                || this.selected.as_ref() != Some(&expected_target)
                || this.saved.sidebar.active.as_ref() != Some(&expected_target)
                || !Arc::ptr_eq(&this.saved.profile, &expected_profile)
                || this.saved.generation != expected_generation
            {
                this.goal.owner=None;
                this.goal.uncertain=updated;
                this.status=if updated { "The chat changed while the goal was saving. Reopen the workspace to verify the earlier goal; your text remains here." }
                    else { "The chat changed while the goal was loading. Reopen the goal for the current chat." }.into();
                cx.notify();
                return;
            }
            match result{
                Ok(goal)=>{
                    this.goal.original=goal.objective.clone().unwrap_or_default();
                    this.goal.input.update(cx,|i,cx|i.set_value(this.goal.original.clone(),w,cx));
                    this.goal.owner=Some(goal);
                    if updated{this.composer.detach();this.status="Chat goal saved.".into();}else{this.status="Saved chat goal".into();}
                }
                Err(e)=>{
                    this.goal.owner=None;this.goal.uncertain=e==ColdComposerError::Unknown;
                    this.status=match e{ColdComposerError::Stale=>"The selected chat or goal changed. Close this editor and review the current value.",ColdComposerError::Unknown=>"The change could not be verified. Keep your text and reopen the workspace to check it.",ColdComposerError::Unsupported=>"This saved goal requires the full workspace editor."}.into();
                }
            }
            cx.notify();
        });}).detach();
        cx.notify();
    }
    pub(super) fn goal_button(&self, busy: bool, cx: &mut Context<Self>) -> Div {
        let panel = div();
        if self.selected != self.saved.sidebar.active
            || self
                .selected
                .as_ref()
                .and_then(|s| s.task_id.as_ref())
                .is_none()
        {
            return panel;
        }
        panel.child(
            Button::new("ordinary.saved.goal")
                .label("Chat goal")
                .on_activate(
                    busy,
                    cx.listener(|this, _, w, cx| this.edit_goal(None, w, cx)),
                ),
        )
    }
    pub(super) fn render_goal(&self, cx: &mut Context<Self>) -> Div {
        let value = self.goal.input.read(cx).value().to_string();
        let dirty = value != self.goal.original;
        let ready = !self.goal.pending && self.goal.owner.is_some() && !self.goal.uncertain;
        let mut panel = div().flex().flex_col().gap_2().child(
            div()
                .id("ordinary.saved.goal.title")
                .role(Role::Heading)
                .aria_label("Chat goal")
                .child("Chat goal"),
        );
        if let Some(g) = &self.goal.owner {
            let summary = match (&g.objective, g.paused, g.continuation_armed) {
                (None, _, _) => "No saved objective.",
                (_, _, true) => "A saved continuation can be paused.",
                (_, true, _) => "Objective paused. No saved continuation is armed.",
                _ => "Objective active. No saved continuation is armed.",
            };
            panel = panel.child(
                div()
                    .id("ordinary.saved.goal.state")
                    .role(Role::Group)
                    .aria_label(summary)
                    .child(summary),
            );
        }
        panel = panel.child(
            Textarea::new(&self.goal.input)
                .aria_label("Chat objective")
                .readonly(!ready)
                .disabled(self.goal.pending),
        );
        for (id, label, paused) in [
            ("ordinary.saved.goal.active", "Save active objective", false),
            ("ordinary.saved.goal.paused", "Save paused objective", true),
        ] {
            let objective = value.clone();
            let already = self.goal.owner.as_ref().is_some_and(|g| {
                g.objective.as_deref() == Some(&objective)
                    && g.paused == paused
                    && !g.continuation_armed
            });
            panel = panel.child(Button::new(id).label(label).on_activate(
                !ready
                    || already
                    || !valid_goal_objective(&objective),
                cx.listener(move |this, _, w, cx| {
                    this.edit_goal(
                        Some(Change::Set {
                            objective: objective.clone(),
                            paused,
                        }),
                        w,
                        cx,
                    )
                }),
            ));
        }
        if self
            .goal
            .owner
            .as_ref()
            .is_some_and(|g| g.continuation_armed)
        {
            panel = panel.child(
                Button::new("ordinary.saved.goal.stop")
                    .label("Pause saved continuation")
                    .on_activate(
                        !ready || dirty,
                        cx.listener(|this, _, w, cx| {
                            this.edit_goal(Some(Change::PauseContinuation), w, cx)
                        }),
                    ),
            );
        }
        if dirty {
            panel = panel.child(
                Button::new("ordinary.saved.goal.discard")
                    .label("Discard goal edit")
                    .on_activate(
                        self.goal.pending,
                        cx.listener(|this, _, w, cx| {
                            let old = this.goal.original.clone();
                            this.goal.input.update(cx, |i, cx| i.set_value(old, w, cx));
                            cx.notify();
                        }),
                    ),
            );
        }
        panel=panel.child(self.goal_continuation_controls(dirty,cx));
        if !self.goal.uncertain {
            panel = panel.child(
                Button::new("ordinary.saved.goal.close")
                    .label("Back to Code")
                    .on_activate(
                        self.goal.pending,
                        cx.listener(|this, _, w, cx| {
                            if this.goal_allows_navigation(w, cx, false) {
                                this.section = Section::Code;
                                this.status = "Saved workspace".into();
                                cx.notify();
                            }
                        }),
                    ),
            );
        }
        panel
    }
}

#[cfg(test)]
mod goal_input_tests {
    use super::valid_goal_objective;
    #[::core::prelude::v1::test]
    fn objective_validation_matches_saved_goal_whitespace_and_limit() {
        assert!(!valid_goal_objective("\u{feff} \u{feff}"));
        assert!(valid_goal_objective("\u{85}"));
        assert!(valid_goal_objective(&"a".repeat(1000)));
        assert!(!valid_goal_objective(&"a".repeat(1001)));
        assert!(!valid_goal_objective(&"😀".repeat(501)));
    }
}
