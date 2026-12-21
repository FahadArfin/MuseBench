use super::*;
use musebench_platform::ordinary_profile::{OrdinarySavedTranscript, SavedControlReceipt};

#[derive(Default)]
pub(super) struct ControlHistory {
    rows: Option<Vec<SavedControlReceipt>>,
    page: usize,
    expanded: Option<usize>,
    review_only: bool,
}

impl OrdinaryStartupView {
    pub(super) fn read_control_history(&mut self, cx: &mut Context<Self>) {
        if self.busy() || self.closing {
            return;
        }
        let Some(owner) = self.cli_target() else {
            return;
        };
        let Some(task) = owner.task_id.clone() else {
            return;
        };
        let project = owner.project_id.clone();
        let profile = self.saved.profile.clone();
        self.local_cli.owner = Some(owner.clone());
        self.local_cli.running = true;
        self.local_cli.history = ControlHistory::default();
        let job = cx.background_executor().spawn(async move {
            OrdinarySavedTranscript::control_receipts(
                profile,
                &project,
                &task,
                Instant::now() + Duration::from_secs(8),
            )
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                this.local_cli.running = false;
                if this.cli_target().as_ref() == Some(&owner) {
                    match result {
                        Ok(rows) => {
                            this.local_cli.history.rows = Some(rows);
                            this.local_cli.notice.clear();
                        }
                        Err(_) => {
                            this.local_cli.notice =
                                "The saved requests for this chat could not be read.".into()
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn render_control_history(&self, busy: bool, cx: &mut Context<Self>) -> Div {
        let state = &self.local_cli.history;
        let Some(rows) = &state.rows else {
            return div();
        };
        let mut panel = div()
            .id("ordinary.saved.cli.history")
            .flex()
            .flex_col()
            .gap_2()
            .max_h(px(250.))
            .overflow_y_scroll();
        if rows.is_empty() {
            panel = panel.child("No saved Muse requests for this chat.");
        }
        let uncertain = rows.iter().filter(|r| r.needs_review).count();
        let visible = if state.review_only { uncertain } else { rows.len() };
        if uncertain > 0 {
            panel = panel.child(format!("{uncertain} requests have no confirmed outcome. Reading this list sends nothing."))
                .child(Button::new("ordinary.saved.cli.history.filter")
                    .label(if state.review_only { "Show all saved requests" } else { "Show unconfirmed requests" })
                    .on_activate(busy, cx.listener(|this, _, _, cx| {
                        let history = &mut this.local_cli.history;
                        history.review_only = !history.review_only;
                        history.page = 0;
                        history.expanded = None;
                        cx.notify();
                    })));
        }
        if visible > 6 {
            panel = panel.child(format!("Requests {}–{} of {visible}", state.page*6+1, ((state.page+1)*6).min(visible)));
        }
        for (index, row) in rows.iter().enumerate()
            .filter(|(_,r)| !state.review_only || r.needs_review)
            .skip(state.page * 6).take(6) {
            panel = panel.child(format!(
                "{} · {} · {} · {}",
                row.kind, row.action, row.target, row.status
            ));
            if let Some(at) = &row.at { panel = panel.child(format!("Recorded {at}")); }
            if row.needs_review {
                panel = panel.child(match row.kind {
                    "Fork" => "Check the child session before starting another fork.",
                    "Question" => "Check the saved conversation for a confirmed answer.",
                    "Correction" => "Check the turn and paused queue before sending another correction.",
                    "Child" => "Inspect the child state before issuing another command.",
                    _ => "Check the session context before requesting another compaction.",
                });
            }
            if let Some(id) = &row.command {
                panel = panel.child(format!("Command {id}"));
            }
            if let Some(text) = &row.detail {
                let open = state.expanded == Some(index);
                panel = panel.child(
                    Button::new(SharedString::from(format!(
                        "ordinary.saved.cli.history.{index}"
                    )))
                    .label(if open {
                        "Hide saved details"
                    } else {
                        "Read saved details"
                    })
                    .on_activate(
                        busy,
                        cx.listener(move |this, _, _, cx| {
                            this.local_cli.history.expanded = (!open).then_some(index);
                            cx.notify();
                        }),
                    ),
                );
                if open {
                    panel = panel.child(text.clone());
                }
            }
        }
        let page = state.page;
        for (show, next, id, label) in [
            (
                page > 0,
                page.saturating_sub(1),
                "ordinary.saved.cli.history.previous",
                "Previous requests",
            ),
            (
                (page + 1) * 6 < visible,
                page + 1,
                "ordinary.saved.cli.history.next",
                "More requests",
            ),
        ] {
            if show {
                panel = panel.child(Button::new(id).label(label).on_activate(
                    busy,
                    cx.listener(move |this, _, _, cx| {
                        this.local_cli.history.page = next;
                        this.local_cli.history.expanded = None;
                        cx.notify();
                    }),
                ));
            }
        }
        panel = panel.child(
            Button::new("ordinary.saved.cli.history.close")
                .label("Close saved requests")
                .on_activate(
                    busy,
                    cx.listener(|this, _, _, cx| {
                        this.local_cli.history = Default::default();
                        cx.notify();
                    }),
                ),
        );
        div().child(panel)
    }
}
