use super::*;
use musebench_core::run_notifications::{
    NoticeDelivery, NotificationRunId, RunAlert, RunNotice, RunNotifier, RunObservation,
    RunPreferences,
};
use musebench_platform::{
    ordinary_profile::SavedRunNotifications,
    windows_run_notifications::{RunNoticeEvent, WindowsRunNotifications},
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::collections::VecDeque;
#[path = "ordinary_startup_activity_inbox.rs"]
mod inbox;
#[cfg(feature = "standalone")]
#[path = "ordinary_startup_completion_snooze.rs"]
mod snooze;

fn notice_owner_current<T>(expected: &Arc<T>, actual: &Arc<T>, closing: bool) -> bool {
    !closing && Arc::ptr_eq(expected, actual)
}

enum Job {
    Send(NotificationRunId, RunNotice),
    Record(NotificationRunId, NoticeDelivery),
}
struct PendingNotice {
    job: Job,
    attempts: u8,
}
#[derive(Default)]
pub(super) struct Pane {
    policy: RunNotifier,
    #[cfg(feature = "standalone")]
    snooze: snooze::CompletionSnooze,
    inbox: inbox::Inbox,
    shell: Option<WindowsRunNotifications>,
    pending: VecDeque<PendingNotice>,
    follow: Vec<(Selection, Instant)>,
    targets: Vec<(String, String)>,
    read_at: Option<Instant>,
}
impl Pane {
    pub(super) fn observe_live_receipt(&mut self, owner: &Selection, run: &str) {
        let Some(task) = owner.task_id.as_ref() else {
            return;
        };
        self.policy.mark_live_intent(NotificationRunId {
            project: owner.project_id.clone(),
            task: task.clone(),
            run: run.to_owned(),
        });
        self.follow.retain(|(old, _)| old != owner);
        if self.follow.len() >= 4 {
            self.follow.remove(0);
        }
        self.follow
            .push((owner.clone(), Instant::now() + Duration::from_secs(8)));
        self.read_at = None;
    }
    fn enqueue(&mut self, job: Job) {
        if self.pending.len() < 128 {
            self.pending.push_back(PendingNotice { job, attempts: 0 });
        }
    }
    fn observe(&mut self, row: RunObservation, prefs: RunPreferences, focused: bool) {
        if self.pending.len() >= 128 {
            // Do not consume the transition until it can be queued. Arrange a
            // fresh read even if this run is no longer active by then.
            self.read_at = None;
            return;
        }
        let Some(action) = self.policy.observe(&row, prefs, focused) else {
            return;
        };
        self.refresh_activity();
        self.enqueue(match action {
            RunAlert::Suppress => Job::Record(row.id, NoticeDelivery::Suppressed),
            RunAlert::Send { notice, .. } => Job::Send(row.id, notice),
        });
    }
}

impl OrdinaryStartupView {
    fn run_notice_preferences(&self) -> RunPreferences {
        let prefs = self.appearance
            .review
            .as_ref()
            .map(|r| RunPreferences {
                completion: r.value.notify_completion,
                attention: r.value.notify_attention,
                sound: r.value.notification_sound,
            })
            .unwrap_or_default();
        #[cfg(feature = "standalone")]
        let prefs = self.notices.snooze.apply(prefs, Instant::now());
        prefs
    }
    fn notice_targets(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Vec<(String, String)>> {
        let mut targets = Vec::new();
        if let Some(owner) = &self.selected {
            if let Some(task) = &owner.task_id {
                targets.push((owner.project_id.clone(), task.clone()));
            }
        }
        let held = self.held_chat_activity();
        self.observe_activity_requests(&held, window, cx);
        let active = held.iter().any(|row| row["runId"].is_string());
        for row in held {
            let (Some(project), Some(task)) = (row["projectId"].as_str(), row["taskId"].as_str())
            else {
                continue;
            };
            let key = (project.to_owned(), task.to_owned());
            if !targets.contains(&key) {
                targets.push(key);
            }
            if let (Some(run), Some("working")) = (row["runId"].as_str(), row["status"].as_str()) {
                // A fast accepted run can finish between reads of its persisted task.
                self.notices.policy.mark_live_intent(NotificationRunId {
                    project: project.into(),
                    task: task.into(),
                    run: run.into(),
                });
            }
        }
        self.notices
            .follow
            .retain(|(_, until)| *until > Instant::now());
        for (owner, _) in &self.notices.follow {
            if let Some(task) = &owner.task_id {
                let key = (owner.project_id.clone(), task.clone());
                if !targets.contains(&key) && targets.len() < 8 {
                    targets.push(key);
                }
            }
        }
        let alerts=self.run_notice_preferences();
        let tone=self.appearance.review.as_ref().filter(|_|alerts.sound && !self.closing && !window.is_window_active());
        if let Some(shell) = &mut self.notices.shell {
            for event in shell.poll_with_tone(|notice| {
                if let Some(prefs)=tone.as_ref() {
                    if (notice==RunNotice::Completed && alerts.completion)
                        || (notice!=RunNotice::Completed && alerts.attention) {
                        musebench_platform::windows_run_notifications::play_tone(&prefs.value);
                    }
                }
            }) {
                match event {
                    RunNoticeEvent::Receipt(id, delivery) => {
                        self.notices.enqueue(Job::Record(id, delivery))
                    }
                    RunNoticeEvent::Open(id) => {
                        #[cfg(feature="standalone")] if !self.open_tray_window(window,cx){continue;}
                        #[cfg(not(feature="standalone"))] window.activate_window();
                        let same = self.selected.as_ref().is_some_and(|s| {
                            s.project_id == id.project && s.task_id.as_deref() == Some(&id.task)
                        });
                        if same {
                            self.navigate_local_section(Section::Code, window, cx);
                        } else {
                            self.navigate_saved(
                                navigation::Action::Task(id.project, id.task),
                                window,
                                cx,
                            );
                        }
                    }
                }
            }
        }
        if self
            .notices
            .shell
            .as_ref()
            .is_some_and(WindowsRunNotifications::is_idle)
        {
            self.notices.shell.take();
        }
        let due = self.notices.targets != targets
            || self.notices.read_at.is_none_or(|last| {
                (active || !self.notices.follow.is_empty())
                    && last.elapsed() >= Duration::from_millis(450)
            });
        if !due {
            return None;
        }
        self.notices.targets = targets.clone();
        self.notices.read_at = Some(Instant::now());
        (!targets.is_empty()).then_some(targets)
    }
    fn show_run_notice(
        &mut self,
        id: NotificationRunId,
        notice: RunNotice,
        w: &mut Window,
    ) -> Option<NoticeDelivery> {
        let prefs = self.run_notice_preferences();
        if self.closing
            || self.has_full_view()
            || w.is_window_active()
            || !if notice == RunNotice::Completed {
                prefs.completion
            } else {
                prefs.attention
            }
        {
            return Some(NoticeDelivery::Suppressed);
        }
        if cfg!(test) {
            return Some(NoticeDelivery::Unsupported);
        }
        if self.notices.shell.is_none() {
            let Ok(RawWindowHandle::Win32(h)) = w.window_handle().map(|h| h.as_raw()) else {
                return Some(NoticeDelivery::Unsupported);
            };
            self.notices.shell = WindowsRunNotifications::attach(h.hwnd.get() as usize);
        }
        self.notices
            .shell
            .as_mut()
            .map_or(Some(NoticeDelivery::Unsupported), |shell| {
                let custom=self.appearance.review.as_ref().is_some_and(|r|r.value.notification_tone!="system");
                shell.submit_with_tone(id, notice, !prefs.sound, custom).err()
            })
    }
    pub(super) fn watch_run_notifications(&self, w: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(w, async move |view, cx| loop {
            let poll_ms = view
                .update(cx, |this, _| {
                    if !this.notices.inbox.opening()
                        && this.notices.pending.is_empty()
                        && this.notices.shell.is_none()
                        && this.notices.follow.is_empty()
                        && !this
                            .held_chat_activity()
                            .iter()
                            .any(|row| row["runId"].is_string())
                    {
                        1000
                    } else {
                        160
                    }
                })
                .unwrap_or(1000);
            cx.background_executor()
                .timer(Duration::from_millis(poll_ms))
                .await;
            let frame = view.update_in(cx, |this, w, cx| {
                if this.closing { return None; }
                if this.has_full_view() {
                    // The panel is temporary. Re-read after it closes instead
                    // of terminating this window's only notification watcher.
                    this.notices.read_at = None;
                    return Some(None);
                }
                #[cfg(feature = "standalone")]
                if this.notices.snooze.expire(Instant::now()) {
                    cx.notify();
                }
                self::inbox::poll(this, w, cx);
                let targets = this.notice_targets(w, cx);
                Some(Some((this.saved.profile.clone(), targets)))
            });
            let (profile, targets) = match frame {
                Ok(Some(Some(frame))) => frame,
                Ok(Some(None)) => continue,
                _ => break,
            };
            if let Some(targets) = targets {
                let source = profile.clone();
                let observed = cx
                    .background_executor()
                    .spawn(async move {
                        SavedRunNotifications::observe(
                            source,
                            &targets,
                            Instant::now() + Duration::from_millis(700),
                        )
                    })
                    .await;
                if let Ok(rows) = observed {
                    let _ = view.update_in(cx, |this, w, _| {
                        if this.closing || this.has_full_view()
                            || !Arc::ptr_eq(&profile, &this.saved.profile)
                        {
                            this.notices.read_at = None;
                            return;
                        }
                        let prefs = this.run_notice_preferences();
                        // A waiting row may also have an authenticated live question. Prefer its
                        // more specific state for this observation without exposing question text.
                        let held = this.held_chat_activity();
                        for mut row in rows {
                            if let Some(live) = held.iter().find(|v| {
                                v["projectId"] == row.id.project
                                    && v["taskId"] == row.id.task
                                    && v["runId"] == row.id.run
                            }) {
                                if matches!(live["status"].as_str(), Some("working" | "waiting"))
                                    && !matches!(
                                        row.status.as_str(),
                                        "completed" | "failed" | "interrupted"
                                    )
                                {
                                    row.status = live["status"].as_str().unwrap().into();
                                    row.input_pending = live["pendingKind"] == "input";
                                }
                            }
                            this.notices.observe(row, prefs, w.is_window_active());
                        }
                    });
                } else {
                    // A transient read error must not freeze an idle target
                    // indefinitely after notice_targets advanced its timestamp.
                    let _ = view.update(cx, |this, _| {
                        if Arc::ptr_eq(&profile, &this.saved.profile) {
                            this.notices.read_at = None;
                        }
                    });
                }
            }
            let Ok(Some((mut pending, owners))) = view.update(cx, |this, _| {
                if this.closing || this.has_full_view()
                    || !Arc::ptr_eq(&profile, &this.saved.profile)
                {
                    return None;
                }
                this.notices
                    .pending
                    .pop_front()
                    .map(|j| (j, this.navigation_owners()))
            }) else {
                continue;
            };
            let (id, delivery) = match &pending.job {
                Job::Send(id, _) => (id.clone(), NoticeDelivery::Submitted),
                Job::Record(id, delivery) => (id.clone(), *delivery),
            };
            let receipt_owner = profile.clone();
            let recorded = cx
                .background_executor()
                .spawn(async move {
                    SavedRunNotifications::record(
                        profile,
                        &id,
                        delivery,
                        &owners,
                        Instant::now() + Duration::from_secs(2),
                    )
                })
                .await;
            if let Err(error) = recorded {
                if !matches!(
                    error,
                    musebench_platform::ordinary_profile::ColdComposerError::Unknown
                ) && pending.attempts < 3
                {
                    pending.attempts += 1;
                    let _ = view.update(cx, |this, _| {
                        if notice_owner_current(&receipt_owner, &this.saved.profile, this.closing) {
                            this.notices.pending.push_front(pending);
                        }
                    });
                }
                continue;
            }
            if let Job::Send(id, notice) = pending.job {
                let _ = view.update_in(cx, |this, w, _| {
                    if !notice_owner_current(&receipt_owner, &this.saved.profile, this.closing) {
                        return;
                    }
                    if let Some(outcome) = this.show_run_notice(id.clone(), notice, w) {
                        this.notices.enqueue(Job::Record(id, outcome));
                    }
                });
            }
        })
        .detach();
    }
}

#[cfg(test)]
mod bounded_notice_tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn late_notice_receipts_require_the_original_open_profile() {
        let owner = Arc::new(());
        let same = owner.clone();
        let other = Arc::new(());
        assert!(notice_owner_current(&owner, &same, false));
        assert!(!notice_owner_current(&owner, &other, false));
        assert!(!notice_owner_current(&owner, &same, true));
    }

    #[::core::prelude::v1::test]
    fn full_queue_does_not_consume_terminal_transition() {
        let mut pane = Pane::default();
        let id = NotificationRunId { project: "project".into(), task: "task".into(), run: "run".into() };
        pane.policy.mark_live_intent(id.clone());
        for _ in 0..128 {
            pane.enqueue(Job::Record(id.clone(), NoticeDelivery::Suppressed));
        }
        pane.read_at = Some(Instant::now());
        let row = RunObservation { id: id.clone(), status: "completed".into(), input_pending: false };
        let prefs = RunPreferences { completion: true, attention: false, sound: false };
        pane.observe(row.clone(), prefs, false);
        assert_eq!(pane.pending.len(), 128);
        assert!(pane.read_at.is_none());
        pane.pending.pop_front();
        pane.observe(row, prefs, false);
        assert!(matches!(pane.pending.back(), Some(PendingNotice { job: Job::Send(saved, RunNotice::Completed), .. }) if saved == &id));
    }
}
