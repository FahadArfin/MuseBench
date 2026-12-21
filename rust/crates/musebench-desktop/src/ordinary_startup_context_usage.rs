use super::*;
use musebench_platform::{
    native_context_usage::SavedContextUsage, process::InteractiveContextUsage,
};

#[derive(Default)]
pub(super) struct ContextUi {
    pub(super) pending: Option<InteractiveContextUsage>,
    pub(super) current: Option<SavedContextUsage>,
    previous: Option<SavedContextUsage>,
    review: Option<DraftReview>,
}
include!("ordinary_startup_context_review.rs");

fn context_headroom(used: u64, window: u64) -> String {
    if used >= window {
        "The reading reached the reported window. Review the draft and available compaction options before sending.".into()
    } else {
        format!("At most {} tokens remained at this reading. The next prompt, tools and reply also need space.", window - used)
    }
}

#[cfg(test)]
mod context_headroom_tests {
    #[::core::prelude::v1::test]
    fn context_headroom_is_an_upper_bound() {
        assert!(super::context_headroom(80, 100).contains("At most 20"));
        assert!(super::context_headroom(101, 100).contains("reached"));
        assert!(super::context_headroom(100, 100).contains("reached"));
    }
}
impl OrdinaryStartupView {
    pub(super) fn reconcile_usage(&mut self, attempt: u64, cx: &mut Context<Self>) -> bool {
        let Some(cli) = self.connection_runtime_mut(attempt) else {
            return false;
        };
        let Some(owner) = cli.live.owners.clone() else {
            return false;
        };
        let Some(update) = cli.live.usage.pending.take() else {
            return false;
        };
        let target = Selection {
            project_id: owner.peer.opened().project.clone(),
            task_id: Some(owner.peer.opened().task.clone()),
        };
        cli.running = true;
        let job = cx.background_executor().spawn(async move {
            let deadline = Instant::now() + Duration::from_secs(8);
            let mut s = owner.saved_until(deadline).ok()?;
            s.observe_context_usage(
                &owner.peer,
                &update,
                deadline,
            )
            .ok()
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                let visible = this.local_cli.attempt == attempt
                    && this.cli_target().as_ref() == Some(&target);
                if let Some(cli) = this.connection_runtime_mut(attempt) {
                    cli.running = false;
                    let usage = &mut cli.live.usage;
                    let next = result.clone().flatten();
                    match (&usage.current, &next) {
                        (Some(old), Some(new)) if old.connected && new.connected
                            && old.session_id == new.session_id => {
                            if old.view_cursor != new.view_cursor {
                                usage.previous = Some(old.clone());
                            }
                        }
                        _ => usage.previous = None,
                    }
                    usage.current = next;
                }
                if visible {
                    if let Some(reading) = result {
                        this.saved_context = Some(target).zip(reading.map(|mut r| {
                            r.connected = false;
                            r
                        }));
                    }
                }
                cx.notify();
            });
        })
        .detach();
        true
    }
    pub(in crate::ordinary_startup_view) fn context_usage_controls(
        &self,
        cx: &mut Context<Self>,
    ) -> Div {
        let live = &self.local_cli.live;
        let observed = live
            .owners
            .as_ref()
            .filter(|owner| {
                live.stopped.is_none()
                    && !owner.needs_recovery
                    && self.cli_target().is_some_and(|t| {
                        t.project_id == owner.peer.opened().project
                            && t.task_id.as_ref() == Some(&owner.peer.opened().task)
                    })
            })
            .and_then(|_| live.usage.current.as_ref());
        let cached = self
            .saved_context
            .as_ref()
            .filter(|(s, _)| Some(s) == self.selected.as_ref())
            .map(|(_, r)| r);
        let mut panel = div().flex().flex_col().gap_1();
        if self.cli_target().is_some() {
            panel = panel.child(
                Button::new("ordinary.context.review")
                    .label("Review saved draft context")
                    .on_activate(
                        self.context_review_blocked(),
                        cx.listener(|view, _, _, cx| view.inspect_saved_context(cx)),
                    ),
            );
        }
        let Some(reading) = observed.or(cached) else {
            return panel;
        };
        let connected = observed.is_some_and(|r| r.connected);
        let mut label = reading.label();
        if !connected {
            label.push_str(" · Saved");
        }
        let open = self
            .usage_details
            .as_ref()
            .is_some_and(|s| Some(s) == self.selected.as_ref());
        panel = panel.child(
            Button::new("ordinary.context.occupancy")
                .label(label)
                .on_activate(
                    false,
                    cx.listener(move |v, _, _, cx| {
                        v.usage_details = if open { None } else { v.selected.clone() };
                        cx.notify();
                    }),
                ),
        );
        if open {
            let mut tokens = reading.tokens();
            if reading.window_tokens.is_none() {
                tokens.push_str(" · Window not reported");
            }
            if let Some(window) = reading.window_tokens.filter(|n| *n > 0) {
                panel = panel.child(context_headroom(reading.used_tokens, window));
            }
            if let Some(previous) = live.usage.previous.as_ref().filter(|prior| {
                connected && prior.session_id == reading.session_id
                    && prior.view_cursor != reading.view_cursor
            }) {
                let delta = i128::from(reading.used_tokens) - i128::from(previous.used_tokens);
                panel = panel.child(format!("Change in reported occupancy · {delta:+} tokens since {}", previous.observed_at));
                if previous.window_tokens != reading.window_tokens {
                    panel = panel.child("The reported window changed between readings. Percentages use different limits.");
                }
            }
            let state = if connected {
                "Connected"
            } else {
                "Saved reading"
            };
            let source = if reading.source == "restored" {
                "Restored snapshot"
            } else {
                "Native event"
            };
            let cursor = if reading.view_cursor.is_empty() {
                "Snapshot start"
            } else {
                reading.view_cursor.as_str()
            };
            panel=panel.child(tokens).child(format!("{state} · {source} · {}",reading.observed_at))
                .child(format!("Reported pressure: {} · Session: {} · Cursor: {cursor}",reading.pressure,reading.session_id))
                .child("This reading reports the minimum occupied context at the time Muse observed it.");
        }
        panel
    }
}
