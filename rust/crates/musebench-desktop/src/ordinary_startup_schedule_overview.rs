//! Navigate verified schedules for the selected project. Only a detail page
//! can prepare a fresh enable review or offer a change to the schedule.
use super::*;
use musebench_platform::ordinary_profile::SavedScheduleRow;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Filter {
    All,
    Attention,
}

pub(super) fn status_label(status: &str) -> &'static str {
    match status {
        "starting" => "Starting",
        "running" => "Running",
        "waiting" => "Needs attention",
        "completed" => "Completed",
        "failed" => "Failed",
        "stopped" => "Stopped",
        "uncertain" => "Outcome unknown",
        "timed-out" => "Time limit reached",
        "skipped" => "Skipped",
        _ => "Status unavailable",
    }
}

impl OrdinaryStartupView {
    fn schedule_page_current(&self, page: &Arc<OrdinarySavedSchedules>) -> bool {
        let pane = &self.schedule_pane;
        !self.busy() && !pane.pending && !pane.editor_active() && self.schedules_visible()
            && self.selected == self.saved.sidebar.active
            && pane.page.as_ref().is_some_and(|current| Arc::ptr_eq(current, page))
    }

    pub(super) fn set_schedule_overview(
        &mut self,
        page: &Arc<OrdinarySavedSchedules>,
        filter: Option<Filter>,
        cx: &mut Context<Self>,
    ) {
        if !self.schedule_page_current(page) { return; }
        self.schedule_runtime.cancel_review();
        self.schedule_pane.confirm_remove = false;
        self.schedule_pane.overview = filter;
        cx.notify();
    }

    pub(super) fn select_schedule_row(
        &mut self,
        page: &Arc<OrdinarySavedSchedules>,
        index: usize,
        cx: &mut Context<Self>,
    ) {
        if !self.schedule_page_current(page) || page.rows().get(index).is_none() { return; }
        self.schedule_runtime.cancel_review();
        let pane = &mut self.schedule_pane;
        pane.overview = None;
        pane.confirm_remove = false;
        pane.prompt_expanded = false;
        pane.index = index;
        pane.details = history::Details::default();
        pane.status.clear();
        cx.notify();
    }

    pub(super) fn schedule_row_status(&self, row: &SavedScheduleRow) -> &'static str {
        let timer = self.schedule_runtime.timer_for(row.id());
        if row.template {
            "Paused template"
        } else if timer.is_some_and(|t| t.running()) {
            "Running in this window"
        } else if row.interrupted {
            "Interrupted · outcome unconfirmed"
        } else if timer.is_some_and(|t| !t.finished()) {
            "Enabled in this window"
        } else if row.enabled {
            "Enabled in the saved profile"
        } else {
            "Paused"
        }
    }

    fn schedule_needs_attention(&self, row: &SavedScheduleRow) -> bool {
        !self.schedule_runtime.timer_for(row.id()).is_some_and(|t| t.running())
            && (row.interrupted || row.uncertain_runs > 0 || row.recent.first().is_some_and(|(status, _)|
                matches!(status.as_str(), "failed" | "timed-out" | "uncertain")))
    }

    pub(super) fn schedule_overview(
        &self,
        page: &Arc<OrdinarySavedSchedules>,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let rows = page.rows();
        let count = rows.iter().filter(|row| self.schedule_needs_attention(row)).count();
        let filter = self.schedule_pane.overview;
        let mut controls = div().flex().flex_wrap().gap_2();
        for (key, label, to) in [
            ("all", format!("All ({})", rows.len()), Some(Filter::All)),
            ("attention", format!("Needs attention ({count})"), Some(Filter::Attention)),
            ("back", "Back to selected schedule".to_owned(), None),
        ] {
            let owner = page.clone();
            controls = controls.child(Button::new(SharedString::from(format!("ordinary.schedules.overview.{key}")))
                .label(label)
                .on_activate(busy || filter == to, cx.listener(move |view, _, _, cx| {
                    view.set_schedule_overview(&owner, to, cx)
                })));
        }
        let mut list = div().id("ordinary.schedules.overview.rows").role(Role::Group)
            .aria_label("Verified schedules for this project").max_h(px(380.)).overflow_y_scroll()
            .flex().flex_col().gap_2();
        if filter == Some(Filter::Attention) {
            list = list.child("Interrupted schedules, retained unknown outcomes and recent failures or timeouts.");
            if count == 0 { list = list.child("No schedules need attention."); }
        }
        for (index, row) in rows.iter().enumerate() {
            if filter == Some(Filter::Attention) && !self.schedule_needs_attention(row) { continue; }
            let owner = page.clone();
            let left = u64::from(row.max_runs).saturating_sub(row.attempts);
            let mut line = format!("{} · {left} attempts left", self.schedule_row_status(row));
            if let Some(due) = &row.next_at {
                line.push_str(&format!(" · {} {}", if row.enabled { "Next" } else { "Saved time" }, when(due)));
            }
            if row.uncertain_runs > 0 {
                line.push_str(&format!(" · {} unknown outcomes in history", row.uncertain_runs));
            }
            if let Some((status, _)) = row.recent.first() {
                line.push_str(&format!(" · Last run · {}", status_label(status)));
            }
            list = list.child(div().flex_none().flex().flex_col().gap_1()
                .child(Button::new(SharedString::from(format!("ordinary.schedules.overview.row.{index}")))
                    .label(format!("{} · {}", index + 1, row.title))
                    .on_activate(busy, cx.listener(move |view, _, _, cx| {
                        view.select_schedule_row(&owner, index, cx)
                    })))
                .child(line));
        }
        div().flex().flex_col().gap_2().child(controls).child(list)
    }
}
