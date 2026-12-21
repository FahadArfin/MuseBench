//! A reviewer runs in one foreground turn owned by its parent. Earlier
//! reviewChildren entries are history, never handles to running processes.
use super::*;
use musebench_platform::ordinary_profile::{SavedExecResult, SavedReviewerRequest};
use std::sync::atomic::AtomicU8;

const RUNNING: u8 = 0;
const REQUESTED: u8 = 1;
const FINISHED: u8 = 2;

pub(super) struct Run {
    parent: Selection,
    generation: String,
    attempt: u64,
    role: String,
    signal: Arc<AtomicBool>,
    phase: AtomicU8,
}

impl Run {
    pub(super) fn bind(
        view: &OrdinaryStartupView, request: &SavedReviewerRequest, signal: Arc<AtomicBool>,
    ) -> Option<Arc<Self>> {
        let parent = view.reviewer_target()?;
        if parent.project_id != request.project_id()
            || parent.task_id.as_deref() != Some(request.parent_id())
            || view.local_cli.owner.as_ref() != Some(&parent)
            || view.local_cli.turn.active() || view.local_cli.running
        {
            return None;
        }
        Some(Arc::new(Self {
            parent,
            generation: view.saved.generation.clone(),
            attempt: view.local_cli.attempt,
            role: request.role().into(),
            signal,
            phase: AtomicU8::new(RUNNING),
        }))
    }

    pub(super) fn bound_to(&self, view: &OrdinaryStartupView) -> bool {
        let cli = &view.local_cli;
        view.saved.generation == self.generation && cli.attempt == self.attempt
            && cli.owner.as_ref() == Some(&self.parent)
            && view.selected.as_ref() == Some(&self.parent)
            && view.saved.sidebar.active.as_ref() == Some(&self.parent)
            && cli.running && cli.turn.reviewer_active && cli.turn.matches(&self.signal)
    }

    fn current(&self, view: &OrdinaryStartupView, window: &Window) -> bool {
        !view.closing && !view.opening && !view.navigation.writing
            && view.section == Section::Code && window.is_window_active() && window.is_visible()
            && self.bound_to(view) && !self.signal.load(Ordering::Acquire)
            && self.phase.load(Ordering::Acquire) == RUNNING
    }

    // Only the same invocation's worker can retire this handle. A late stop
    // click cannot signal the next reviewer, even for the same question.
    pub(super) fn finish(&self) -> bool {
        self.phase.swap(FINISHED, Ordering::AcqRel) == REQUESTED
    }

    fn request(&self) -> bool {
        if self.phase.compare_exchange(RUNNING, REQUESTED, Ordering::AcqRel, Ordering::Acquire).is_err() {
            return false;
        }
        self.signal.store(true, Ordering::Release);
        true
    }
}

pub(super) fn outcome_notice(result: &Result<SavedExecResult, SavedTurnError>) -> &'static str {
    match result {
        Ok(receipt) if receipt.cleanup_confirmed && receipt.acceptance == "accepted" => {
            match receipt.result.as_str() {
                "cancelled" => "Reviewer cancelled. Process cleanup confirmed.",
                "completed" => "The reviewer finished before cancellation took effect. Process cleanup confirmed.",
                "failed" => "The reviewer run failed. Process cleanup confirmed.",
                _ => "Process cleanup confirmed. Review the saved run to check the outcome.",
            }
        }
        Err(SavedTurnError::Stale | SavedTurnError::Invalid) =>
            "Reviewer startup was declined. No active reviewer was confirmed.",
        _ => "Could not confirm the reviewer stopped. Check the saved execution receipt before trying again.",
    }
}

pub(super) struct Outcome {
    selected: Option<Selection>,
    generation: String,
    notice: String,
}

impl OrdinaryStartupView {
    pub(super) fn active_reviewer_controls(&self, cx: &mut Context<Self>) -> Div {
        let cli = &self.local_cli;
        let mut panel = div().flex().flex_col().gap_2().min_w_0();
        let Some(run) = cli.turn.reviewer_run.clone().filter(|r| r.bound_to(self)) else {
            return panel.child("The active reviewer no longer matches this parent chat.");
        };
        let requested = run.signal.load(Ordering::Acquire);
        let notice = if requested { "Waiting for the reviewer’s shutdown receipt…" }
            else { cli.notice.as_str() };
        panel = panel.child(div().id("ordinary.saved.turn.status").role(Role::Status)
            .aria_label(notice.to_owned()).child(notice.to_owned()));
        if requested || run.phase.load(Ordering::Acquire) != RUNNING { return panel; }
        let Some(stamp) = cli.turn.stop_review.clone() else {
            return panel.child(Button::new("ordinary.saved.turn.stop")
                .label("Stop this independent reviewer…")
                .on_activate(false, cx.listener(move |view, _, w, cx| {
                    if !run.current(view, w) || view.local_cli.turn.stop_review.is_some() { return; }
                    view.local_cli.turn.stop_review = Some(Arc::new(()));
                    cx.notify();
                })));
        };
        let parent = self.saved.sidebar.known_tasks().find(|task|
            task.project_id == run.parent.project_id && Some(&task.id) == run.parent.task_id.as_ref())
            .map(|task| task.title.as_str()).unwrap_or("Current chat");
        let back = stamp.clone();
        panel.child(format!("Parent chat · {parent}"))
            .child(format!("Stop the active {} reviewer? Other chats and previous reports will remain unchanged.", run.role))
            .child(div().flex().flex_wrap().gap_2()
                .child(Button::new("ordinary.saved.reviewer.stop.confirm").label("Stop reviewer")
                    .on_activate(false, cx.listener(move |view, _, w, cx| {
                        if !run.current(view, w)
                            || !view.local_cli.turn.stop_review.as_ref().is_some_and(|s| Arc::ptr_eq(s, &stamp))
                            || !run.request() { return; }
                        view.local_cli.turn.stop_review = None;
                        cx.notify();
                    })))
                .child(Button::new("ordinary.saved.reviewer.stop.back").label("Keep reviewing")
                    .on_activate(false, cx.listener(move |view, _, _, cx| {
                        if view.local_cli.turn.stop_review.as_ref().is_some_and(|s| Arc::ptr_eq(s, &back)) {
                            view.local_cli.turn.stop_review = None;
                            cx.notify();
                        }
                    }))))
    }

    // The sidebar now normally selects the newly created child, whereas the
    // CLI owner remains the parent. Never transfer a connection to show a notice.
    pub(super) fn record_reviewer_stop(&mut self, notice: &'static str, refreshed: bool) {
        self.local_cli.turn.stop_outcome = Some(Arc::new(Outcome {
            selected: self.selected.clone(),
            generation: self.saved.generation.clone(),
            notice: if refreshed { notice.into() } else {
                format!("{notice} Reopen the workspace to refresh the reviewer chat.")
            },
        }));
    }

    pub(in crate::ordinary_startup_view::local_cli) fn reviewer_stop_outcome(
        &self, cx: &mut Context<Self>,
    ) -> Option<Div> {
        let outcome = self.local_cli.turn.stop_outcome.as_ref()?.clone();
        if self.saved.generation != outcome.generation || self.selected != outcome.selected
            || self.saved.sidebar.active != outcome.selected { return None; }
        Some(div().flex().flex_wrap().gap_2()
            .child(div().id("ordinary.saved.reviewer.stop.receipt").role(Role::Status)
                .aria_label(outcome.notice.clone()).child(outcome.notice.clone()))
            .child(Button::new("ordinary.saved.reviewer.stop.dismiss").label("Dismiss")
                .on_activate(false, cx.listener(move |view, _, _, cx| {
                    let current = &mut view.local_cli.turn.stop_outcome;
                    if current.as_ref().is_some_and(|v| Arc::ptr_eq(v, &outcome)) {
                        *current = None;
                        cx.notify();
                    }
                }))))
    }
}

#[cfg(test)]
mod stop_tests {
    use super::*;

    fn run(signal: Arc<AtomicBool>) -> Run {
        Run {
            parent: Selection { project_id: "project".into(), task_id: Some("task".into()) },
            generation: "generation".into(), attempt: 1, role: "review".into(),
            signal, phase: AtomicU8::new(RUNNING),
        }
    }

    #[::core::prelude::v1::test]
    fn stop_signals_only_its_bound_invocation_and_is_single_use() {
        let first_signal = Arc::new(AtomicBool::new(false));
        let second_signal = Arc::new(AtomicBool::new(false));
        let first = run(first_signal.clone());
        let second = run(second_signal.clone());
        assert!(first.request());
        assert!(first_signal.load(Ordering::Acquire));
        assert!(!second_signal.load(Ordering::Acquire));
        assert!(!first.request());
        assert!(first.finish());
        assert!(!first.request());
        assert!(!second.finish());
        assert!(!second.request());
        assert!(!second_signal.load(Ordering::Acquire));
    }

    #[::core::prelude::v1::test]
    fn rejected_or_unknown_start_is_not_reported_as_confirmed_cleanup() {
        assert!(outcome_notice(&Err(SavedTurnError::Stale)).contains("No active reviewer"));
        assert!(outcome_notice(&Err(SavedTurnError::Invalid)).contains("No active reviewer"));
    }
}
