use super::*;
#[path = "ordinary_startup_schedule_editor.rs"]
mod editor;
#[path = "ordinary_startup_schedule_runtime.rs"]
pub(in crate::ordinary_startup_view) mod runtime;
pub(super) use runtime::ScheduleRuntimeUi;
#[path = "ordinary_startup_schedule_history.rs"]
mod history;
#[path = "ordinary_startup_schedule_overview.rs"]
mod overview;
use musebench_platform::ordinary_profile::{
    ColdComposerError, OrdinarySavedSchedules, SavedScheduleChange,
};

fn schedule_text(id: &'static str, label: impl Into<SharedString>) -> Stateful<Div> {
    let label=label.into();
    div().id(id).accessibility_id(id).role(Role::Group).aria_label(label.clone()).child(label)
}

#[derive(Default)]
pub(super) struct Pane {
    token: Arc<()>,
    overview: Option<overview::Filter>,
    details: history::Details,
    editor: Option<editor::Editor>,
    shown: bool,
    pub(super) pending: bool,
    selection: Option<Selection>,
    page: Option<Arc<OrdinarySavedSchedules>>,
    index: usize,
    prompt_expanded: bool,
    confirm_remove: bool,
    status: String,
}

impl Pane {
    fn finish_pending(&mut self, token: &Arc<()>, same_profile: bool) -> bool {
        if !Arc::ptr_eq(token, &self.token) || !self.pending {
            return false;
        }
        if !same_profile {
            // The old pane still owns this request, but its profile is gone.
            *self = Self::default();
            return false;
        }
        self.pending = false;
        true
    }
}

#[cfg(test)]
mod completion_tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn schedule_completion_clears_only_its_own_pending_pane() {
        let mut pane = Pane { pending: true, ..Default::default() };
        let token = pane.token.clone();
        assert!(!pane.finish_pending(&Arc::new(()), true));
        assert!(pane.pending);
        assert!(pane.finish_pending(&token, true));
        assert!(!pane.finish_pending(&token, true));
        pane.pending = true;
        assert!(!pane.finish_pending(&token, false));
        assert!(!pane.pending);
        assert!(!Arc::ptr_eq(&token, &pane.token));
    }
}

fn local(value: &str) -> Option<chrono::DateTime<chrono::Local>> {
    chrono::DateTime::parse_from_rfc3339(value)
        .ok()
        .map(|d| d.with_timezone(&chrono::Local))
}
fn budget_label(value: &str) -> &str {
    match value {
        "standard" => "Standard · 3 minutes per run",
        "extended" => "Extended · 15 minutes per run",
        "deep" => "Deep · 45 minutes per run",
        _ => value,
    }
}
fn when(value: &str) -> String {
    local(value).map_or_else(
        || value.to_owned(),
        |d| d.format("%Y-%m-%d %H:%M %:z").to_string(),
    )
}

impl OrdinaryStartupView {
    pub(super) fn schedules_visible(&self) -> bool {
        self.schedule_pane.shown && self.selected.is_some() && self.schedule_pane.selection == self.selected
    }
    pub(super) fn schedules_loaded(&self) -> bool {
        self.schedules_visible() && self.schedule_pane.page.is_some() && !self.schedule_pane.pending
    }
    pub(super) fn show_schedule_list(&mut self, show:bool, window:&mut Window, cx:&mut Context<Self>) -> bool {
        if self.busy() || self.schedule_pane.editor_active() || self.selected.is_none() || self.selected!=self.saved.sidebar.active {
            return false;
        }
        if show && (!self.schedules_visible() || self.schedule_pane.page.is_none()) {
            self.load_schedules(window,cx);
        } else if !show && self.schedules_visible() {
            self.schedule_runtime.cancel_review();
            self.schedule_pane=Pane::default();
            cx.notify();
        }
        true
    }
    fn load_schedules(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let current = self.schedule_pane.page.as_ref()
            .filter(|_| self.schedules_visible())
            .and_then(|page| page.rows().get(self.schedule_pane.index))
            .map(|row| row.id().to_owned());
        self.reload_schedule(None, current, window, cx);
    }
    fn load_schedules_for_review(
        &mut self,
        saved: Option<[u8; 32]>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.reload_schedule(saved, None, window, cx);
    }
    fn reload_schedule(
        &mut self,
        saved: Option<[u8; 32]>,
        current: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(selection) = self
            .selected
            .clone()
            .filter(|s| Some(s) == self.saved.sidebar.active.as_ref())
        else {
            return;
        };
        let profile = self.saved.profile.clone();
        let expected_profile = profile.clone();
        self.schedule_runtime.cancel_review();
        self.schedule_pane = Pane {
            shown: true,
            pending: true,
            selection: Some(selection.clone()),
            status: "Reading scheduled chats…".into(),
            ..Default::default()
        };
        let token = self.schedule_pane.token.clone();
        let read = cx.background_executor().spawn(async move {
            OrdinarySavedSchedules::open(
                profile,
                &selection.project_id,
                selection.task_id.as_deref(),
                Instant::now() + READ_BUDGET,
            )
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = read.await;
            let _ = this.update_in(cx, |this, _, cx| {
                let same_profile = Arc::ptr_eq(&expected_profile, &this.saved.profile);
                if !this.schedule_pane.finish_pending(&token, same_profile) {
                    if !same_profile { cx.notify(); }
                    return;
                }
                let pane = &mut this.schedule_pane;
                if pane.selection != this.selected || this.selected != this.saved.sidebar.active {
                    *pane = Pane::default();
                } else if let Ok(page) = result {
                    pane.status.clear();
                    if let Some(saved) = saved {
                        let Some(index) = page.saved_index(saved) else {
                            pane.status = "The saved schedule changed or is unavailable. Refresh to review schedules.".into();
                            cx.notify();
                            return;
                        };
                        pane.index = index;
                    } else if let Some(current) = current {
                        if let Some(index) = page.rows().iter().position(|row| row.id() == current) {
                            pane.index = index;
                        } else {
                            pane.status = "The previously selected schedule is unavailable.".into();
                        }
                    }
                    pane.page = Some(Arc::new(page));
                    if saved.is_some() {
                        this.schedule_runtime_review(cx);
                    }
                } else {
                    pane.status = "The saved schedules could not be verified. Refresh after reviewing the selected project.".into();
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    fn change_schedule(
        &mut self,
        change: SavedScheduleChange,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy()
            || self.schedule_runtime.present()
            || self.schedule_pane.selection != self.selected
            || self.selected != self.saved.sidebar.active
            || (change == SavedScheduleChange::Remove && !self.schedule_pane.confirm_remove)
        {
            return;
        }
        let Some(page) = self.schedule_pane.page.take() else {
            return;
        };
        let index = self.schedule_pane.index;
        let token = self.schedule_pane.token.clone();
        let expected_profile = self.saved.profile.clone();
        let current = page.rows().get(index)
            .filter(|_| change != SavedScheduleChange::Remove)
            .map(|row| row.id().to_owned());
        self.schedule_pane.pending = true;
        self.schedule_pane.confirm_remove = false;
        self.schedule_pane.status = "Updating the saved schedule…".into();
        let save = cx
            .background_executor()
            .spawn(async move { page.change(index, change, Instant::now() + READ_BUDGET) });
        cx.spawn_in(window, async move |this, cx| {
            let result = save.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let same_profile = Arc::ptr_eq(&expected_profile, &this.saved.profile);
                if !this.schedule_pane.finish_pending(&token, same_profile) {
                    if !same_profile { cx.notify(); }
                    return;
                }
                match result {
                    Ok(()) => {
                        this.status = match change {
                            SavedScheduleChange::Pause => "Schedule paused.",
                            SavedScheduleChange::Remove => "Schedule removed.",
                            SavedScheduleChange::ReviewInterruption => {
                                "Interrupted run recorded as uncertain. The schedule is paused."
                            }
                        }
                        .into();
                        this.reload_schedule(None, current, window, cx);
                    }
                    Err(ColdComposerError::Unknown) => this.schedule_pane.status =
                        "The change could not be confirmed. Refresh and check the stored schedule."
                            .into(),
                    Err(_) => {
                        this.schedule_pane.status =
                            "The saved schedule or project changed. Refresh to review it again."
                                .into()
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    pub(super) fn saved_schedule_controls(&self, busy: bool, cx: &mut Context<Self>) -> Div {
        let pane = &self.schedule_pane;
        let shown = pane.shown && pane.selection == self.selected;
        let mut panel = div().flex().flex_col().gap_1().child(
            Button::new("ordinary.saved.schedules")
                .label(if shown {
                    "Hide scheduled chats"
                } else {
                    "Show scheduled chats"
                })
                .on_activate(
                    busy || pane.editor_active()
                        || self.selected.is_none()
                        || self.selected != self.saved.sidebar.active,
                    cx.listener(move |this, _, w, cx| {
                        this.show_schedule_list(!shown,w,cx);
                    }),
                ),
        );
        if !shown {
            return panel;
        }
        if !self.schedule_runtime.present() {
            panel = panel.child(self.schedule_runtime_controls(busy, cx));
        }
        if pane.editor_active() {
            return panel.child(self.schedule_editor_controls(busy, cx));
        }
        panel = panel
            .child(
                Button::new("ordinary.saved.schedules.refresh")
                    .label("Refresh scheduled chats")
                    .on_activate(
                        busy,
                        cx.listener(|this, _, w, cx| this.load_schedules(w, cx)),
                    ),
            )
            .child(schedule_text("ordinary.schedules.notice",pane.status.clone()));
        let Some(page) = &pane.page else {
            return panel;
        };
        panel = panel.child(page.timezone.as_deref().map_or_else(
            || "Times use this computer’s time zone.".to_owned(),
            |s| format!("Time zone: {s}"),
        ));
        if page.withheld > 0 {
            panel = panel.child(format!(
                "{} saved schedule(s) could not be verified for this project.",
                page.withheld
            ));
        }
        if pane.overview.is_some() {
            return panel.child(self.schedule_overview(page, busy, cx));
        }
        if page.rows().len() > 1 {
            panel = panel.child(Button::new("ordinary.schedules.overview")
                .label(format!("Browse all {} schedules", page.rows().len()))
                .on_activate(busy, cx.listener({
                    let owner = page.clone();
                    move |this, _, _, cx| this.set_schedule_overview(&owner, Some(overview::Filter::All), cx)
                })));
        }
        panel = panel.child(
            Button::new("ordinary.saved.schedules.new")
                .label("New scheduled chat")
                .on_activate(
                    busy || self.schedule_runtime.present(),
                    cx.listener(|this, _, window, cx| this.open_schedule_editor(None, window, cx)),
                ),
        );
        let Some(row) = page.rows().get(pane.index) else {
            return panel.child("No verified schedules in this project.");
        };
        let total = page.rows().len();
        let local_timer = self.schedule_runtime.timer_for(row.id());
        let running_here = local_timer.is_some_and(|timer| timer.running());
        let status = self.schedule_row_status(row);
        let interval = if row.interval_minutes == 0 {
            "Once".into()
        } else {
            format!("Every {} minutes", row.interval_minutes)
        };
        panel = panel
            .child(schedule_text("ordinary.schedules.selected",format!(
                "{} of {total} · {} · {status}",
                pane.index + 1,
                row.title
            )))
            .child(format!(
                "{interval} · {} of {} attempts",
                row.attempts, row.max_runs
            ));
        if !self.schedule_runtime.review_current(self) {
            if let Some(spec) = page.spec(pane.index) {
                let mut chars = spec.prompt.chars();
                let preview: String = chars.by_ref().take(180).collect();
                let long = chars.next().is_some();
                let prompt = if long && !pane.prompt_expanded {
                    format!("{preview}…")
                } else {
                    spec.prompt.clone()
                };
                panel = panel.child(schedule_text("ordinary.schedules.prompt", prompt));
                if long {
                    panel = panel.child(
                        Button::new("ordinary.schedules.prompt.toggle")
                            .label(if pane.prompt_expanded { "Show less" } else { "Show full prompt" })
                            .on_activate(busy, cx.listener(|this, _, _, cx| {
                                let pane = &mut this.schedule_pane;
                                pane.prompt_expanded = !pane.prompt_expanded;
                                cx.notify();
                            })),
                    );
                }
                if !row.interrupted && !self.schedule_runtime.present() {
                    if spec.full_access || spec.run_options.approval != "ask" {
                        panel = panel.child("To enable in this window, edit the schedule with full access off and approval set to ask.");
                    } else if row.attempts >= u64::from(row.max_runs) {
                        panel = panel.child("No attempts remain. Editing preserves previous attempts.");
                    } else if row.template {
                        panel = panel.child(format!("Review the recovered folder before saving a future start time. Project folder: {}", page.project_root()));
                    } else if row.next_at.is_none() {
                        panel = panel.child("Edit this schedule to choose a new start time.");
                    }
                }
            }
        }
        if !row.enabled && !row.interrupted && local_timer.is_none() {
            if let Some(reason) = &row.reason {
                panel = panel.child(schedule_text("ordinary.schedules.reason", reason.clone()));
            }
        }
        if let Some(due) = &row.next_at {
            let overdue = row.enabled && local(due).is_some_and(|d| d <= chrono::Local::now());
            panel = panel.child(format!(
                "{} {}",
                if overdue {
                    "Past due ·"
                } else {
                    "Next scheduled time"
                },
                when(due)
            ));
        }
        if let Some(note) = row
            .next_at
            .as_deref()
            .and_then(|due| history::overdue_note(due, row.interval_minutes, row.enabled))
        {
            panel = panel.child(note);
        }
        for (status, due) in &row.recent {
            panel = panel.child(format!(
                "{}{}",
                overview::status_label(status),
                due.as_deref()
                    .map_or(String::new(), |v| format!(" · {}", when(v)))
            ));
        }
        panel = panel.child(self.render_schedule_outcomes(busy, cx));
        let mut actions = div().flex().flex_wrap().gap_2();
        for (id, label, next) in [
            ("previous", "Previous schedule", pane.index.checked_sub(1)),
            (
                "next",
                "Next schedule",
                pane.index.checked_add(1).filter(|i| *i < total),
            ),
        ] {
            actions = actions.child(
                Button::new(SharedString::from(format!("ordinary.saved.schedules.{id}")))
                    .label(label)
                    .on_activate(
                        busy || next.is_none(),
                        cx.listener({
                            let owner = page.clone();
                            move |this, _, _, cx| {
                                if let Some(i) = next { this.select_schedule_row(&owner, i, cx); }
                            }
                        }),
                    ),
            );
        }
        if running_here {
            return panel.child(actions);
        }
        if !row.interrupted && page.spec(pane.index).is_some() {
            let index = pane.index;
            actions = actions.child(
                Button::new("ordinary.saved.schedules.edit")
                    .label(if row.template { "Review and save template" } else { "Edit schedule" })
                    .on_activate(
                        busy || self.schedule_runtime.present(),
                        cx.listener(move |this, _, window, cx| {
                            this.open_schedule_editor(Some(index), window, cx)
                        }),
                    ),
            );
        }
        let change_busy = busy || self.schedule_runtime.present();
        if row.interrupted {
            actions = actions.child(
                Button::new("ordinary.saved.schedules.recover")
                    .label("Record interrupted outcome and pause")
                    .on_activate(
                        change_busy,
                        cx.listener(|this, _, w, cx| {
                            this.change_schedule(SavedScheduleChange::ReviewInterruption, w, cx)
                        }),
                    ),
            );
        } else {
            if row.enabled {
                actions = actions.child(
                    Button::new("ordinary.saved.schedules.pause")
                        .label("Pause schedule")
                        .on_activate(
                            change_busy,
                            cx.listener(|this, _, w, cx| {
                                this.change_schedule(SavedScheduleChange::Pause, w, cx)
                            }),
                        ),
                );
            }
            if pane.confirm_remove {
                panel = panel.child(format!(
                    "Remove “{}” and its saved schedule history? Saved chats will remain.",
                    row.title
                ));
                actions = actions
                    .child(
                        Button::new("ordinary.saved.schedules.confirm-remove")
                            .label("Confirm removal")
                            .on_activate(
                                change_busy,
                                cx.listener(|this, _, w, cx| {
                                    this.change_schedule(SavedScheduleChange::Remove, w, cx)
                                }),
                            ),
                    )
                    .child(
                        Button::new("ordinary.saved.schedules.keep")
                            .label("Keep schedule")
                            .on_activate(
                                busy,
                                cx.listener(|this, _, _, cx| {
                                    this.schedule_pane.confirm_remove = false;
                                    cx.notify();
                                }),
                            ),
                    );
            } else {
                actions = actions.child(
                    Button::new("ordinary.saved.schedules.remove")
                        .label("Remove schedule")
                        .on_activate(
                            change_busy,
                            cx.listener(|this, _, _, cx| {
                                this.schedule_runtime.cancel_review();
                                this.schedule_pane.confirm_remove = true;
                                cx.notify();
                            }),
                        ),
                );
            }
        }
        panel.child(actions)
    }
}
