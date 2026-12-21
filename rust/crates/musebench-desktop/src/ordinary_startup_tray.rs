use super::*;
#[cfg(test)]
#[path = "ordinary_startup_tray_private_test.rs"]
mod private_test;
use musebench_platform::{
    background::TrayCommand,
    native_background::NativeAction,
    ordinary_profile::{SavedBackgroundPreference, SavedTraySnapshot},
    ordinary_tray::{set_window_open, OrdinaryTray, TrayEvent},
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

#[derive(Default)]
pub(super) struct Pane {
    shell: Option<OrdinaryTray>,
    ready: bool,
    initialized: bool,
    close_requested: bool,
    startup_close_timer: bool,
    hidden: bool,
    quitting: bool,
    draining: bool,
    retirement_started: Option<Instant>,
    discard_exit: bool,
    writing: bool,
    marking: bool,
    retry_close: Option<Instant>,
    loading: bool,
    preference: Option<Arc<SavedBackgroundPreference>>,
    menu_generation: u64,
    snapshots: std::collections::VecDeque<(u64, Arc<SavedTraySnapshot>)>,
    opened: Option<(Arc<SavedTraySnapshot>, String, Vec<String>, Option<u64>)>,
    queued_chat: Option<(Arc<SavedTraySnapshot>, String, Vec<String>)>,
    next: Option<Instant>,
    message: String,
}
impl Pane {
    pub(super) fn refresh_activity(&mut self) { self.next = None; }
    pub(super) fn cancel_quit(&mut self) {
        self.quitting = false;
        self.retry_close = None;
    }
    fn enabled(&self) -> bool {
        self.ready && self.preference.as_ref().is_some_and(|p| p.enabled)
    }
    // A close deadline can win the race with the background preference read.
    // Once it wins, that read must never start a shell for the closing window.
    fn expire_startup_close(&mut self) -> bool {
        self.startup_close_timer = false;
        if !self.initialized && self.close_requested {
            self.initialized = true;
            self.close_requested = false;
            true
        } else {
            false
        }
    }
    fn finish_preference_read(&mut self, preference: Option<Arc<SavedBackgroundPreference>>, closing: bool) -> bool {
        let timed_out = self.initialized;
        self.initialized = true;
        self.preference = preference;
        !closing && !timed_out
    }
    fn finish_mark(&mut self, succeeded: bool) -> bool {
        self.marking = false;
        if !succeeded && self.quitting {
            // A failed receipt needs a visible review before an automatic exit.
            self.cancel_quit();
            self.draining = false;
            self.discard_exit = false;
            self.close_requested = false;
            return true;
        }
        false
    }
    fn cleanup_outcome_unknown(&self, now: Instant) -> bool {
        self.retirement_started.is_some_and(|at| now.saturating_duration_since(at) >= Duration::from_secs(5))
    }
    fn remember_snapshot(&mut self, generation: u64, snapshot: Arc<SavedTraySnapshot>) {
        self.snapshots.push_back((generation, snapshot));
        while self.snapshots.len() > 32 { self.snapshots.pop_front(); }
    }
    fn menu_snapshot(&self, generation: u64) -> Option<Arc<SavedTraySnapshot>> {
        self.snapshots.iter().find(|(id, _)| *id == generation).map(|(_, value)| value.clone())
    }
    fn supersede_open_chat(&mut self) {
        self.opened = None;
        self.queued_chat = None;
    }
    fn take_queued_chat(&mut self, navigation_busy: bool) -> Option<(Arc<SavedTraySnapshot>, String, Vec<String>)> {
        if navigation_busy { return None; }
        self.queued_chat.take()
    }
    fn take_markable(&mut self, navigation_busy: bool) -> Option<(Arc<SavedTraySnapshot>, String, Vec<String>, Option<u64>)> {
        if self.marking || navigation_busy { return None; }
        self.opened.take()
    }
}
fn visible(window: &Window, open: bool) -> bool {
    let Ok(RawWindowHandle::Win32(handle)) =
        HasWindowHandle::window_handle(window).map(|h| h.as_raw())
    else {
        return false;
    };
    set_window_open(handle.hwnd.get() as usize, open)
}
impl OrdinaryStartupView {
    pub(super) fn ordinary_window_open(&self) -> bool {
        !self.tray.hidden
    }
    pub(super) fn tray_status(&self) -> serde_json::Value {
        serde_json::json!({"enabled":self.tray.enabled(),"running":!self.closing&&!self.tray.draining,"windowOpen":self.ordinary_window_open(),"trayAvailable":self.tray.ready&&!self.tray.draining})
    }
    pub(super) fn resume_window_close_after_personal(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        // The tray poll owns an already deferred close/hide or quit request.
        // Do not consume it a second time from the browser cleanup watcher.
        if self.tray.close_requested || self.tray.draining
            || self.tray.quitting && self.tray.retry_close.is_some()
        {
            return false;
        }
        self.close_or_hide(w, cx)
    }

    pub(super) fn close_or_hide(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.tray.initialized
            || (self.tray.shell.is_some() && !self.tray.ready && !self.tray.draining)
        {
            self.tray.close_requested = true;
            if !self.tray.initialized && !self.tray.startup_close_timer {
                self.tray.startup_close_timer = true;
                cx.spawn_in(w, async move |view, cx| {
                    cx.background_executor().timer(Duration::from_secs(2)).await;
                    let _ = view.update_in(cx, |this, w, cx| {
                        if this.tray.expire_startup_close() {
                            if this.close_or_hide(w, cx) { w.remove_window(); }
                        }
                    });
                }).detach();
            }
            return false;
        }
        if self.tray.writing {
            self.status = "Waiting for the background setting to finish saving.".into();
            cx.notify();
            return false;
        }
        if !self.tray.quitting && self.tray.enabled() && !self.closing {
            if !self.ready_to_hide_window(w, cx) {
                self.tray.close_requested = true;
                return false;
            }
            if visible(w, false) {
                self.tray.hidden = true;
                cx.notify();
                return false;
            }
        }
        self.allow_native_close(w, cx)
    }
    pub(super) fn tray_after_explicit_discard(&mut self) -> bool {
        self.tray.discard_exit = true;
        self.retire_tray()
    }
    pub(super) fn retire_tray(&mut self) -> bool {
        if self.tray.writing || self.tray.marking {
            self.tray.draining = true;
            self.tray.quitting = true;
            return false;
        }
        if let Some(shell) = &mut self.tray.shell {
            shell.request_close();
            self.tray.draining = true;
            self.tray.quitting = true;
            self.tray.retirement_started.get_or_insert_with(Instant::now);
            if !shell.joined() {
                return false;
            }
            if !shell.cleanup_confirmed() {
                self.tray.message = "Windows tray cleanup could not be confirmed.".into();
                eprintln!("Windows tray cleanup could not be confirmed.");
            }
            self.tray.shell = None;
            self.tray.retirement_started = None;
        }
        true
    }
    pub(super) fn open_tray_window(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.tray.hidden && !visible(w, true) {
            return false;
        }
        self.tray.hidden = false;
        self.personal_browser
            .show_section(self.section == Section::Personal, cx);
        w.activate_window();
        true
    }
    pub(super) fn start_workspace_tray(&self, w: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(w, async move |view, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(300))
                .await;
            let Ok(profile) = view.update(cx, |this, _| this.saved.profile.clone()) else {
                return;
            };
            let setting = cx
                .background_executor()
                .spawn(async move { SavedBackgroundPreference::read(profile) })
                .await;
            if view
                .update(cx, |this, cx| {
                    let start = this.tray.finish_preference_read(setting.ok().map(Arc::new), this.closing);
                    if !cfg!(test) && start {
                        this.tray.shell = OrdinaryTray::start();
                    }
                    cx.notify();
                })
                .is_err()
            {
                return;
            }
            loop {
                let Ok(keep) = view.update_in(cx, |this, w, cx| this.poll_workspace_tray(w, cx))
                else {
                    break;
                };
                if !keep {
                    break;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(180))
                    .await;
            }
        })
        .detach();
    }
    fn poll_workspace_tray(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.tray.draining {
            if !self.retire_tray() {
                if self.tray.cleanup_outcome_unknown(Instant::now())
                    && self.status != "Waiting for Windows tray cleanup; its outcome is not yet known."
                {
                    self.status = "Waiting for Windows tray cleanup; its outcome is not yet known.".into();
                    cx.notify();
                }
                return true;
            }
            let late_finance_owner = self.tray.discard_exit && (self.finance.stop_muse()
                || self.finance.modal_active() || self.finance.is_busy() || self.finance.is_writing());
            if late_finance_owner {
                self.section = Section::Finance;
                self.status = "Wait for the Finance operation to finish before closing.".into();
                cx.notify();
            }
            if self.tray.discard_exit && (late_finance_owner || self.review_finance_csv_close(w, cx)
                || self.review_space_edit(w, cx) || self.review_parked_spaces_release(cx)) {
                // A Code draft discard cannot authorize losing a late Finance or Spaces edit.
                // Keep the window usable and require a new close request.
                self.tray.discard_exit = false;
                self.tray.draining = false;
                self.tray.ready = false;
                self.tray.retry_close = None;
                self.tray.close_requested = false;
                return true;
            }
            if self.tray.discard_exit || self.allow_native_close(w, cx) {
                if self.tray.discard_exit { self.close_mobile_listener(); }
                w.remove_window();
                return false;
            }
            return true;
        }
        if self.tray.quitting && self.tray.retry_close.is_some_and(|at| Instant::now() >= at) {
            self.tray.retry_close = None;
            if self.allow_native_close(w, cx) {
                w.remove_window();
                return false;
            }
            self.defer_busy_tray_exit();
        }
        if self.tray.close_requested && (self.tray.ready || self.tray.shell.is_none()) {
            self.tray.close_requested = false;
            if self.close_or_hide(w, cx) {
                w.remove_window();
                return false;
            }
        }
        if self.tray.shell.is_none() {
            return self.tray.writing || self.tray.marking || self.tray.retry_close.is_some();
        }
        for _ in 0..8 {
            let Some(event) = self.tray.shell.as_ref().and_then(OrdinaryTray::poll) else {
                break;
            };
            match event {
                TrayEvent::Ready => {
                    self.tray.ready = true;
                    self.tray.next = None;
                    cx.notify();
                }
                TrayEvent::Unavailable => {
                    self.tray.ready = false;
                    if self.tray.hidden && !self.open_tray_window(w, cx) {
                        return true;
                    }
                    if let Some(shell) = self.tray.shell.as_mut() {
                        shell.request_close();
                        if !shell.joined() {
                            return true;
                        }
                        if !shell.cleanup_confirmed() {
                            eprintln!("Windows tray cleanup could not be confirmed.");
                        }
                    }
                    self.tray.shell.take();
                    self.tray.message =
                        "The Windows tray is unavailable. Closing this window will exit MuseBench."
                            .into();
                    cx.notify();
                    return self.tray.close_requested || self.tray.writing || self.tray.marking;
                }
                TrayEvent::Action { generation, action } => {
                    self.handle_tray_action(action, generation, w, cx);
                    if self.tray.draining {
                        return true;
                    }
                }
            }
        }
        if let Some((snapshot, task, ids)) = self.tray.take_queued_chat(
            self.opening || self.workspace_read_pending() || self.navigation.writing
        ) {
            self.open_tray_chat(snapshot, task, ids, w, cx);
        }
        // Keep at most one unread acknowledgement in flight: retirement uses
        // the marking flag as its receipt fence.
        if let Some((snapshot, task, ids, pending)) = self.tray.take_markable(self.opening || self.workspace_read_pending() || self.navigation.writing) {
            if self.selected.as_ref().is_some_and(|s| {
                s.task_id.as_ref() == Some(&task)
                    && Some(s.project_id.as_str()) == snapshot.project(&task)
                    && self.activity_chat_open(s, pending)
            }) {
                self.tray.marking = true;
                let owners = self.navigation_owners();
                let profile = self.saved.profile.clone();
                cx.spawn_in(w, async move |view, cx| {
                    let marked = cx
                        .background_executor()
                        .spawn(async move {
                            snapshot.mark_opened(
                                profile,
                                &task,
                                &ids,
                                &owners,
                                Instant::now() + Duration::from_secs(3),
                            )
                        })
                        .await;
                    let _ = view.update(cx, |this, cx| {
                        let cancelled_quit = this.tray.finish_mark(marked.is_ok());
                        this.notices.refresh_activity();
                        if cancelled_quit {
                            this.status = "Unread activity could not be confirmed. Review it before closing.".into();
                        } else if marked.is_err() {
                            this.status =
                                "Chat opened. Its unread activity could not be confirmed.".into();
                        }
                        this.tray.next = None;
                        cx.notify();
                    });
                })
                .detach();
            }
        }
        if self.tray.ready
            && !self.tray.loading
            && !self.tray.writing
            && self.tray.next.is_none_or(|tick| Instant::now() >= tick)
        {
            self.tray.loading = true;
            self.tray.next = Some(Instant::now() + Duration::from_secs(15));
            let profile = self.saved.profile.clone();
            let enabled = self.tray.enabled();
            cx.spawn_in(w, async move |view, cx| {
                let snapshot = cx
                    .background_executor()
                    .spawn(async move {
                        SavedTraySnapshot::read(
                            profile,
                            enabled,
                            Instant::now() + Duration::from_secs(2),
                        )
                    })
                    .await;
                let _ = view.update(cx, |this, _| {
                    this.tray.loading = false;
                    if this.tray.ready && !this.tray.draining {
                        let available = snapshot.is_ok();
                        let mut snapshot = snapshot.unwrap_or_default();
                        snapshot.menu.background_enabled = this.tray.enabled();
                        if let Some(generation) = this.tray.menu_generation.checked_add(1) {
                            if let Some(shell) = &this.tray.shell {
                                shell.update(generation, snapshot.menu.clone(), available);
                                this.tray.menu_generation = generation;
                                this.tray.remember_snapshot(generation, Arc::new(snapshot));
                            }
                        }
                    }
                });
            })
            .detach();
        }
        true
    }
    fn defer_busy_tray_exit(&mut self) {
        if !self.tray.draining
            && !self.composer.reviewing_close()
            && (self.local_cli.busy()
                || self.workspace_read_pending()
                || self.navigation.writing
                || self.appearance.writing
                || self.composer.saving()
                || self.schedule_pane.pending
                || self.finance.is_writing()
                || self.finance.is_busy()
                || self.finance.modal_active()
                || self.work.is_busy()
                || self.background_writes_active()
                || self.tray.writing
                || self.tray.marking)
        {
            self.tray.retry_close = Some(Instant::now() + Duration::from_secs(1));
        }
    }
    fn handle_tray_action(&mut self, action: NativeAction, generation: u64, w: &mut Window, cx: &mut Context<Self>) {
        if self.closing || self.tray.draining {
            return;
        }
        match action {
            NativeAction::OpenWindow => {
                self.open_tray_window(w, cx);
            }
            NativeAction::Quit => {
                if !self.open_tray_window(w, cx) {
                    return;
                }
                self.tray.quitting = true;
                if self.allow_native_close(w, cx) {
                    w.remove_window();
                } else {
                    self.defer_busy_tray_exit();
                }
            }
            NativeAction::SetBackground { enabled } => {
                if enabled || self.open_tray_window(w, cx) {
                    self.set_background_mode(enabled, w, cx);
                }
            }
            NativeAction::Tray { command } => {
                if !self.open_tray_window(w, cx) {
                    return;
                }
                match command {
                    TrayCommand::Settings => {
                        self.select_settings_category("notifications", w, cx);
                    }
                    TrayCommand::NewChat => {
                        if self.selected.is_some()
                            && self.navigate_local_section(Section::Code, w, cx)
                        {
                            self.navigation.show_new_chat(w, cx);
                        }
                    }
                    TrayCommand::Feedback => {
                        if self.feedback.is_some() {
                            self.focus_local_feedback(w, cx);
                        } else if self.select_settings_category("general", w, cx) {
                            match self.prepare_local_feedback("", w, cx) {
                                Ok(()) => self.focus_local_feedback(w, cx),
                                Err(message) => self.tray.message = message.into(),
                            }
                        }
                    }
                    TrayCommand::OpenChat {
                        task_id,
                        activity_ids,
                    } => {
                        // A newer click supersedes both queued navigation and unread receipts.
                        self.tray.supersede_open_chat();
                        let Some(snapshot) = self.tray.menu_snapshot(generation) else {
                            self.status = "The tray menu changed. Choose the chat again.".into();
                            cx.notify();
                            return;
                        };
                        if snapshot.project(&task_id).is_none() {
                            self.status = "The chat is no longer available from this tray menu. Choose it again.".into();
                            cx.notify();
                            return;
                        }
                        if self.opening || self.workspace_read_pending() || self.navigation.writing {
                            self.tray.queued_chat = Some((snapshot, task_id, activity_ids));
                            self.status = "Chat queued until the workspace change finishes.".into();
                            cx.notify();
                            return;
                        }
                        self.open_tray_chat(snapshot, task_id, activity_ids, w, cx);
                    }
                }
            }
        }
        cx.notify();
    }
    fn open_tray_chat(
        &mut self, snapshot: Arc<SavedTraySnapshot>, task_id: String, activity_ids: Vec<String>,
        w: &mut Window, cx: &mut Context<Self>,
    ) {
        let Some(project) = snapshot.project(&task_id).map(str::to_owned) else {
            self.status = "The chat is no longer available from this tray menu. Choose it again.".into();
            cx.notify();
            return;
        };
        let same = self.selected.as_ref().is_some_and(|s| {
            s.project_id == project && s.task_id.as_ref() == Some(&task_id)
        });
        if same {
            if !self.navigate_local_section(Section::Code, w, cx) {
                self.status = "The chat could not be opened. Finish the current operation and choose it again.".into();
                cx.notify();
                return;
            }
        } else {
            self.navigate_saved(navigation::Action::Task(project, task_id.clone()), w, cx);
            if !self.navigation.writing {
                self.status = "The chat could not be opened. Finish the current operation and choose it again.".into();
                cx.notify();
                return;
            }
        }
        if !activity_ids.is_empty() {
            let pending = (!same).then(|| self.notices.history_serial());
            self.tray.opened = Some((snapshot, task_id, activity_ids, pending));
        }
    }
    fn set_background_mode(&mut self, enabled: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.tray.writing || self.tray.draining || (enabled && !self.tray.ready) {
            return;
        }
        let Some(review) = self.tray.preference.clone() else {
            return;
        };
        if self.tray.hidden && !self.open_tray_window(w, cx) {
            return;
        }
        self.tray.writing = true;
        cx.spawn_in(w,async move|view,cx|{
            let value=cx.background_executor().spawn(async move{review.save(enabled)}).await;
            let _=view.update(cx,|this,cx|{
                this.tray.writing=false;this.tray.next=None;
                match value{Ok(next)=>{this.tray.preference=Some(Arc::new(next));this.tray.message="Background setting saved.".into();},
                    Err(_)=>{this.tray.preference=None;this.tray.message="The saved background setting changed or could not be verified. Reopen the workspace to review it.".into();}}
                cx.notify();
            });
        }).detach();
    }
    pub(super) fn background_settings(&self, busy: bool, cx: &mut Context<Self>) -> Div {
        let enabled = self.tray.enabled();
        let mut panel = div()
            .flex()
            .flex_col()
            .gap_2()
            .child("Background activity")
            .child(
                Button::new("ordinary.settings.general.background")
                    .label(format!(
                        "Keep running when the window closes · {}",
                        if enabled { "On" } else { "Off" }
                    ))
                    .on_activate(
                        busy || self.tray.writing
                            || self.tray.preference.is_none()
                            || (!enabled && !self.tray.ready),
                        cx.listener(move |this, _, w, cx| {
                            this.set_background_mode(!enabled, w, cx)
                        }),
                    ),
            );
        if !self.tray.ready {
            panel = panel
                .child("The Windows tray is unavailable. Closing this window exits MuseBench.");
        }
        if !self.tray.message.is_empty() {
            panel = panel.child(self.tray.message.clone());
        }
        panel
    }
}

#[cfg(test)]
mod unread_receipt_tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn newer_open_chat_cancels_queued_receipt_while_busy() {
        let mut pane = Pane::default();
        pane.marking = true;
        pane.opened = Some((Arc::new(SavedTraySnapshot::default()), "old".into(), vec!["activity".into()], None));
        pane.supersede_open_chat();
        pane.marking = false;
        assert!(pane.take_markable(false).is_none());
    }
    #[::core::prelude::v1::test]
    fn busy_tray_chat_is_taken_once_and_new_click_supersedes_it() {
        let mut pane = Pane::default();
        let snapshot = Arc::new(SavedTraySnapshot::default());
        pane.queued_chat = Some((snapshot.clone(), "first".into(), vec!["a".into()]));
        assert!(pane.take_queued_chat(true).is_none());
        pane.supersede_open_chat();
        assert!(pane.take_queued_chat(false).is_none());
        pane.queued_chat = Some((snapshot, "second".into(), vec!["b".into()]));
        let (_, task, ids) = pane.take_queued_chat(false).unwrap();
        assert_eq!(task, "second");
        assert_eq!(ids, vec!["b"]);
        assert!(pane.take_queued_chat(false).is_none());
    }
    #[::core::prelude::v1::test]
    fn pending_mark_waits_for_previous_receipt() {
        let mut pane = Pane::default();
        pane.marking = true;
        pane.opened = Some((Arc::new(SavedTraySnapshot::default()), "task".into(), vec!["activity".into()], None));
        assert!(pane.take_markable(false).is_none());
        assert!(pane.opened.is_some());
        pane.marking = false;
        assert!(pane.take_markable(true).is_none());
        assert!(pane.take_markable(false).is_some());
        assert!(pane.take_markable(false).is_none());
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn tray_snapshot_keeps_original_generation_and_evicts_oldest() {
    let mut pane = Pane::default();
    let first = Arc::new(SavedTraySnapshot::default());
    let second = Arc::new(SavedTraySnapshot::default());
    pane.remember_snapshot(1, first.clone());
    pane.remember_snapshot(2, second.clone());
    assert!(Arc::ptr_eq(&pane.menu_snapshot(1).unwrap(), &first));
    assert!(Arc::ptr_eq(&pane.menu_snapshot(2).unwrap(), &second));
    for generation in 3..=33 { pane.remember_snapshot(generation, Arc::new(SavedTraySnapshot::default())); }
    assert!(pane.menu_snapshot(1).is_none());
    assert!(Arc::ptr_eq(&pane.menu_snapshot(2).unwrap(), &second));
}

#[cfg(test)]
mod tray_lifecycle_tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn close_deadline_and_preference_completion_cannot_start_a_late_tray() {
        let mut before = Pane::default();
        before.close_requested = true;
        before.startup_close_timer = true;
        assert!(before.expire_startup_close());
        assert!(!before.finish_preference_read(None, false));
        assert!(before.shell.is_none());
        assert!(!before.expire_startup_close());

        let mut after = Pane::default();
        after.close_requested = true;
        after.startup_close_timer = true;
        assert!(after.finish_preference_read(None, false));
        assert!(!after.expire_startup_close());
        assert!(after.initialized);

        let mut closing = Pane::default();
        assert!(!closing.finish_preference_read(None, true));
    }

    #[::core::prelude::v1::test]
    fn failed_unread_receipt_cancels_draining_quit_and_retains_review() {
        let mut pane = Pane::default();
        pane.marking = true;
        pane.quitting = true;
        pane.draining = true;
        pane.discard_exit = true;
        pane.retry_close = Some(Instant::now());
        assert!(pane.finish_mark(false));
        assert!(!pane.marking && !pane.quitting && !pane.draining && !pane.discard_exit);
        assert!(pane.retry_close.is_none());

        pane.marking = true;
        pane.quitting = true;
        pane.draining = true;
        assert!(!pane.finish_mark(true));
        assert!(pane.quitting && pane.draining);
    }

    #[::core::prelude::v1::test]
    fn stalled_retirement_reports_unknown_without_releasing_shell() {
        let start = Instant::now();
        let mut pane = Pane::default();
        pane.retirement_started = Some(start);
        pane.draining = true;
        assert!(!pane.cleanup_outcome_unknown(start + Duration::from_secs(4)));
        assert!(pane.cleanup_outcome_unknown(start + Duration::from_secs(5)));
        assert!(pane.cleanup_outcome_unknown(start + Duration::from_secs(30)));
        assert_eq!(pane.retirement_started, Some(start));
        assert!(pane.draining);
    }
}

#[cfg(test)]
mod transition_regressions {
    use super::*;

    #[::core::prelude::v1::test]
    fn startup_close_prevents_late_preference_start() {
        let mut pane = Pane::default();
        pane.close_requested = true;
        assert!(pane.expire_startup_close());
        assert!(!pane.finish_preference_read(None, false));
        assert!(!pane.expire_startup_close());
        let mut normal = Pane::default();
        assert!(normal.finish_preference_read(None, false));
        let mut closing = Pane::default();
        assert!(!closing.finish_preference_read(None, true));
    }

    #[::core::prelude::v1::test]
    fn retirement_deadline_does_not_discard_owner() {
        let now = Instant::now();
        let mut pane = Pane::default();
        pane.retirement_started = Some(now);
        assert!(!pane.cleanup_outcome_unknown(now + Duration::from_secs(4)));
        assert!(pane.cleanup_outcome_unknown(now + Duration::from_secs(5)));
        assert_eq!(pane.retirement_started, Some(now));
    }

    #[::core::prelude::v1::test]
    fn failed_mark_cancels_quit_and_clears_receipt_fence() {
        let mut pane = Pane::default();
        pane.marking = true;
        pane.quitting = true;
        pane.draining = true;
        pane.discard_exit = true;
        assert!(pane.finish_mark(false));
        assert!(!pane.marking && !pane.quitting && !pane.draining && !pane.discard_exit);
        assert!(!pane.finish_mark(true));
    }

    #[::core::prelude::v1::test]
    fn queued_chat_waits_for_navigation_and_is_consumed_once() {
        let mut pane = Pane::default();
        pane.queued_chat = Some((Arc::new(SavedTraySnapshot::default()), "task".into(), vec![]));
        assert!(pane.take_queued_chat(true).is_none());
        assert!(pane.take_queued_chat(false).is_some());
        assert!(pane.take_queued_chat(false).is_none());
    }
}
