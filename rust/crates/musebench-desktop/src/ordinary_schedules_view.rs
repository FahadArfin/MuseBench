//! Explicit inspection, using the existing actor owner and selected snapshot.
use super::*;
use crate::ordinary_code_actor::{SchedulePage, ScheduleRead, ScheduleTicket};
#[derive(Default)]
pub(super) struct SchedulesUi {
    ticket: Option<ScheduleTicket>,
    request: Option<(ScheduleRead, u64)>,
    page: Option<SchedulePage>,
    index: usize,
    shown: bool,
    status: String,
}
impl OrdinaryCodeView {
    fn schedule_binding(&self) -> Option<ScheduleRead> {
        if self.closing || self.actor_stopped || self.stale {
            return None;
        }
        let snapshot = self.snapshot.as_ref()?;
        let owner = snapshot.active.as_ref()?;
        Some(ScheduleRead {
            project_id: owner.project_id.clone(),
            selection: snapshot.selection.clone(),
            revision: snapshot.revision,
        })
    }
    fn inspect_schedules(&mut self) {
        if self.pending.is_some() || self.schedules.ticket.is_some() {
            return;
        }
        let Some(request) = self.schedule_binding() else {
            return;
        };
        self.schedules.shown = true;
        self.schedules.page = None;
        self.schedules.index = 0;
        match self.actor.read_schedules(request.clone()) {
            Ok(ticket) => {
                self.schedules.ticket = Some(ticket);
                self.schedules.request = Some((request, self.event_epoch));
                self.schedules.status = "Reading recorded schedules…".into();
            }
            Err(_) => {
                self.schedules.status =
                    "Recorded schedules are unavailable. Refresh the project and inspect again."
                        .into()
            }
        }
    }
    pub(super) fn poll_schedules(&mut self) -> bool {
        let Some(result) = self.schedules.ticket.as_ref().and_then(|t| t.poll()) else {
            return false;
        };
        self.schedules.ticket = None;
        let valid = self.schedules.request.as_ref().is_some_and(|(r, e)| {
            Some(r.clone()) == self.schedule_binding() && *e == self.event_epoch
        });
        if !valid || !self.schedules.shown {
            self.schedules.page = None;
            self.schedules.status =
                "The selected project changed. Inspect its saved schedules again.".into();
            return true;
        }
        match result {
            Ok(Some(page)) => {
                self.schedules.page = Some(page);
                self.schedules.status.clear();
            }
            _ => {
                self.schedules.page = None;
                self.schedules.status="Recorded schedules could not be confirmed. Inspect again after refreshing the project.".into();
            }
        }
        true
    }
    pub(super) fn schedule_controls(
        &self,
        mut panel: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let blocked = self.schedule_binding().is_none()
            || self.pending.is_some()
            || self.schedules.ticket.is_some();
        panel = panel.child(
            Button::new("ordinary.schedules.inspect")
                .label(if self.schedules.shown {
                    "Refresh scheduled chats"
                } else {
                    "Inspect scheduled chats"
                })
                .disabled(blocked)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.inspect_schedules();
                    cx.notify();
                })),
        );
        if !self.schedules.shown {
            return panel;
        }
        panel = panel.child(
            Button::new("ordinary.schedules.hide")
                .label("Hide scheduled chats")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.schedules.shown = false;
                    this.schedules.page = None;
                    cx.notify();
                })),
        );
        let line = |id: String, text: String| {
            div()
                .id(SharedString::from(id))
                .role(Role::Group)
                .aria_label(text.clone())
                .child(text)
        };
        panel = panel.child(line(
            "ordinary.schedules.notice".into(),
            "Schedule execution is unavailable in this window.".into(),
        ));
        if !self.schedules.status.is_empty() {
            panel = panel.child(line(
                "ordinary.schedules.status".into(),
                self.schedules.status.clone(),
            ));
        }
        let current = self.schedules.request.as_ref().is_some_and(|(r, e)| {
            Some(r.clone()) == self.schedule_binding() && *e == self.event_epoch
        });
        if !current {
            return panel.child(line(
                "ordinary.schedules.stale".into(),
                "Review the current project and inspect its schedules again.".into(),
            ));
        }
        let Some(page) = self.schedules.page.as_ref() else {
            return panel;
        };
        panel = panel.child(line(
            "ordinary.schedules.zone".into(),
            format!("Recorded times use {}.", page.timezone),
        ));
        if page.withheld > 0 {
            panel = panel.child(line(
                "ordinary.schedules.withheld".into(),
                format!("Schedules hidden because their project folder changed ({})", page.withheld),
            ));
        }
        if page.rows.is_empty() {
            return panel.child(line(
                "ordinary.schedules.empty".into(),
                "No readable schedules saved for this project.".into(),
            ));
        }
        let index = self.schedules.index.min(page.rows.len() - 1);
        let row = &page.rows[index];
        let repeat = if row.interval_minutes == 0 {
            "Once".to_owned()
        } else if row.interval_minutes % 60 == 0 {
            format!("Every {} h", row.interval_minutes / 60)
        } else {
            format!("Every {} min", row.interval_minutes)
        };
        for (id, label, next, disabled) in [
            (
                "previous",
                "Previous schedule",
                index.saturating_sub(1),
                index == 0,
            ),
            (
                "next",
                "Next schedule",
                index + 1,
                index + 1 >= page.rows.len(),
            ),
        ] {
            panel = panel.child(
                Button::new(SharedString::from(format!("ordinary.schedules.{id}")))
                    .label(label)
                    .disabled(disabled || blocked)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.schedules.index = next;
                        cx.notify();
                    })),
            );
        }
        panel = panel
            .child(line(
                "ordinary.schedules.title".into(),
                format!(
                    "Schedule {} of {} · {}",
                    index + 1,
                    page.rows.len(),
                    row.title
                ),
            ))
            .child(line(
                "ordinary.schedules.limits".into(),
                format!("{repeat} · {} attempts left · {} recorded attempts · limit {}",
                    row.max_runs.saturating_sub(row.attempts), row.attempts, row.max_runs),
            ))
            .child(line(
                "ordinary.schedules.recorded-status".into(),
                format!(
                    "Recorded status: {} · Next recorded local time: {}",
                    row.status,
                    row.next_at_local.as_deref().unwrap_or("none")
                ),
            ));
        if row.recent.is_empty() {
            panel = panel.child(line(
                "ordinary.schedules.no-outcomes".into(),
                "No recorded outcomes.".into(),
            ));
        }
        for (i, outcome) in row.recent.iter().enumerate() {
            panel = panel.child(line(
                format!("ordinary.schedules.outcome.{i}"),
                format!(
                    "Recorded outcome: {} · Scheduled local time: {}",
                    outcome.status,
                    outcome.due_at_local.as_deref().unwrap_or("not recorded")
                ),
            ));
        }
        if row.more_history {
            panel = panel.child(line(
                "ordinary.schedules.older".into(),
                "Only the three most recent retained outcomes are shown.".into(),
            ));
        }
        panel
    }
}
