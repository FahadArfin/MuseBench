use super::*;
use musebench_platform::ordinary_profile::StoredMessageSource;

#[derive(Default)]
pub(super) struct Sources {
    owner: Option<Selection>,
    rows: Vec<StoredMessageSource>,
    index: usize,
    open: bool,
    request: Option<Arc<()>>,
}
impl Sources {
    fn finish_request(&mut self, request: &Arc<()>) -> bool {
        if !self.request.as_ref().is_some_and(|active| Arc::ptr_eq(active, request)) { return false; }
        self.request = None;
        true
    }
}

impl OrdinaryStartupView {
    fn read_message_sources(&mut self, cx: &mut Context<Self>) {
        if self.busy() || self.history_tools.sources.request.is_some() || self.workspace_read_pending() {
            return;
        }
        let Some(owner) = self.history_owner() else {
            return;
        };
        let Some(task) = owner.task_id.clone() else {
            return;
        };
        let profile = self.saved.profile.clone();
        let generation = self.saved.generation.clone();
        let project = owner.project_id.clone();
        let request = Arc::new(());
        self.history_tools.sources.request = Some(request.clone());
        let job = cx.background_executor().spawn(async move {
            Transcript::saved_sources(
                profile,
                &project,
                &task,
                Instant::now() + Duration::from_secs(5),
            )
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                if !this.history_tools.sources.finish_request(&request) { return; }
                if this.saved.generation != generation || this.history_owner() != Some(owner.clone()) {
                    cx.notify();
                    return;
                }
                match result {
                    Ok(rows) => {
                        this.history_tools.sources = Sources {
                            owner: Some(owner),
                            rows,
                            index: 0,
                            open: true,
                            request: None,
                        }
                    }
                    Err(_) => {
                        this.history_tools.sources = Sources::default();
                        this.history_tools.notice =
                            "Saved file contents could not be verified for this chat.".into();
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    pub(super) fn message_source_controls(&self, busy: bool, cx: &mut Context<Self>) -> Div {
        let state = &self.history_tools.sources;
        let expanded = state.open && state.owner.is_some() && state.owner == self.history_owner();
        let mut panel = div().flex().flex_col().gap_2().child(
            Button::new("ordinary.saved.history.sources")
                .label(if expanded {
                    "Hide saved file snapshots"
                } else {
                    "Read saved file snapshots"
                })
                .on_activate(
                    busy || state.request.is_some(),
                    cx.listener(|this, _, _, cx| {
                        if this.history_tools.sources.open
                            && this.history_tools.sources.owner == this.history_owner()
                        {
                            this.history_tools.sources = Sources::default();
                            cx.notify();
                        } else {
                            this.read_message_sources(cx);
                        }
                    }),
                ),
        );
        if !expanded {
            return panel;
        }
        let Some(row) = state.rows.get(state.index) else {
            return panel.child("No file snapshots in this chat’s retained messages.");
        };
        panel = panel
            .child(format!(
                "{} of {} · {}",
                state.index + 1,
                state.rows.len(),
                row.path
            ))
            .child(format!("Message · {}", row.caption))
            .child(format!("SHA-256 · {}", row.hash))
            .child(
                div()
                    .id("ordinary.saved.history.source-content")
                    .max_h(px(220.))
                    .overflow_y_scroll()
                    .child(row.text.clone()),
            );
        panel
            .child(
                Button::new("ordinary.saved.history.source-previous")
                    .label("Previous snapshot")
                    .on_activate(
                        busy || state.index == 0,
                        cx.listener(|this, _, _, cx| {
                            this.history_tools.sources.index =
                                this.history_tools.sources.index.saturating_sub(1);
                            cx.notify();
                        }),
                    ),
            )
            .child(
                Button::new("ordinary.saved.history.source-next")
                    .label("Next snapshot")
                    .on_activate(
                        busy || state.index + 1 >= state.rows.len(),
                        cx.listener(|this, _, _, cx| {
                            this.history_tools.sources.index += 1;
                            cx.notify();
                        }),
                    ),
            )
    }
}

#[cfg(test)]
mod request_tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn stale_source_completion_cannot_clear_a_new_request() {
        let old = Arc::new(());
        let current = Arc::new(());
        let mut sources = Sources { request: Some(current.clone()), ..Default::default() };
        assert!(!sources.finish_request(&old));
        assert!(sources.finish_request(&current));
        assert!(!sources.finish_request(&current));
    }
}
