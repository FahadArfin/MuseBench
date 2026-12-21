use super::*;

const PAUSE: Duration = Duration::from_secs(30 * 60);

#[derive(Default)]
pub(super) struct CompletionSnooze {
    until: Option<Instant>,
}

impl CompletionSnooze {
    fn active(&self, now: Instant) -> bool {
        self.until.is_some_and(|until| now < until)
    }

    pub(super) fn apply(&self, mut prefs: RunPreferences, now: Instant) -> RunPreferences {
        prefs.completion &= !self.active(now);
        prefs
    }

    pub(super) fn expire(&mut self, now: Instant) -> bool {
        self.until.take_if(|until| now >= *until).is_some()
    }
}

impl OrdinaryStartupView {
    pub(in crate::ordinary_startup_view) fn completion_snooze_action(
        &self,
    ) -> Option<(&'static str, bool)> {
        if self.notices.snooze.active(Instant::now()) {
            Some(("Resume completion alerts", false))
        } else if self
            .appearance
            .review
            .as_ref()
            .is_some_and(|r| r.value.notify_completion)
        {
            Some(("Snooze completion alerts for 30 minutes", true))
        } else {
            None
        }
    }

    pub(in crate::ordinary_startup_view) fn set_completion_snooze(
        &mut self,
        pause: bool,
        cx: &mut Context<Self>,
    ) {
        if !self
            .completion_snooze_action()
            .is_some_and(|(_, available)| available == pause)
        {
            return;
        }
        self.notices.snooze.until = pause.then(|| Instant::now() + PAUSE);
        cx.notify();
    }

    pub(in crate::ordinary_startup_view) fn completion_snooze_controls(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let (label, pause) = self.completion_snooze_action()?;
        let status = if pause {
            "Snooze affects only completion alerts in this session. Attention alerts keep their current setting."
        } else {
            "Completion alerts are snoozed for this session until the timer ends. Missed alerts will not replay."
        };
        Some(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    Button::new("ordinary.settings.notifications.snooze")
                        .accessibility_id("ordinary.settings.notifications.snooze")
                        .accessibility_label(label)
                        .label(label)
                        .on_activate(
                            false,
                            cx.listener(move |view, _, _, cx| {
                                view.set_completion_snooze(pause, cx)
                            }),
                        ),
                )
                .child(
                    div()
                        .id("ordinary.settings.notifications.snooze-status")
                        .role(Role::Status)
                        .aria_label(status)
                        .child(status),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn preferences() -> RunPreferences {
        RunPreferences {
            completion: true,
            attention: true,
            sound: true,
        }
    }

    #[::core::prelude::v1::test]
    fn completion_snooze_expires_without_enabling_disabled_preferences() {
        let now = Instant::now();
        let mut timer = CompletionSnooze {
            until: Some(now + PAUSE),
        };
        assert!(!timer.expire(now));
        assert!(!timer.apply(preferences(), now).completion);
        assert!(timer.apply(preferences(), now + PAUSE).completion);
        assert!(timer.expire(now + PAUSE));
        assert!(!timer.expire(now + PAUSE));
        assert!(
            !timer
                .apply(RunPreferences::default(), now + PAUSE)
                .completion
        );
    }

    #[::core::prelude::v1::test]
    fn snoozed_completion_is_consumed_and_attention_remains_eligible() {
        let now = Instant::now();
        let timer = CompletionSnooze {
            until: Some(now + PAUSE),
        };
        let paused = timer.apply(preferences(), now);
        for (status, input_pending, expected) in [
            ("waiting", true, RunNotice::Question),
            ("waiting", false, RunNotice::Attention),
            ("failed", false, RunNotice::Stopped),
            ("completed", false, RunNotice::Completed),
        ] {
            let mut policy = RunNotifier::default();
            let row = RunObservation {
                id: NotificationRunId {
                    project: "p".into(),
                    task: "t".into(),
                    run: "r".into(),
                },
                status: status.into(),
                input_pending,
            };
            policy.mark_live_intent(row.id.clone());
            let expected = if expected == RunNotice::Completed {
                RunAlert::Suppress
            } else {
                RunAlert::Send {
                    notice: expected,
                    silent: false,
                }
            };
            assert_eq!(policy.observe(&row, paused, false), Some(expected));
            assert_eq!(policy.observe(&row, preferences(), false), None);
        }
    }
}
