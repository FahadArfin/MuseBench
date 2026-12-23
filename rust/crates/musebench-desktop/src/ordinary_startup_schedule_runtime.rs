use super::*;
use crate::muse_image_picker::{FilePoll, MuseImagePicker};
use musebench_core::schedules_protocol::ScheduleSpec;
use musebench_platform::{
    ordinary_profile::{
        ColdComposerError, OrdinarySavedSchedules, SavedScheduleRuntime, SavedScheduleStatus,
    },
    windows_services::VerifiedMuseExecutable,
};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn scheduled_permission_summary(spec: &ScheduleSpec) -> String {
    let options = &spec.run_options;
    format!("Project ID · {}\nModel · {} · {} reasoning · approval {} · full access {}\nPrompt · {}",
        spec.project_id, options.model.as_deref().unwrap_or("Muse default"), options.reasoning,
        options.approval, if spec.full_access { "on" } else { "off" }, spec.prompt)
}

#[cfg(test)]
mod permission_tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn preview_includes_project_prompt_and_saved_permissions() {
        let spec = ScheduleSpec {
            title: "Review".into(), project_id: "project-1".into(), prompt: "Inspect changes".into(),
            start_at: "2030-01-01T00:00:00Z".into(), interval_minutes: 60, max_runs: 3,
            run_options: musebench_core::schedules_protocol::RunOptions {
                budget: "standard".into(), model: Some("model-1".into()), reasoning: "high".into(), approval: "ask".into(),
            }, full_access: false,
        };
        let preview = scheduled_permission_summary(&spec);
        for expected in ["project-1", "Inspect changes", "model-1", "approval ask", "full access off"] {
            assert!(preview.contains(expected), "missing {expected}");
        }
    }
}

#[cfg(all(test, feature="standalone", debug_assertions))]
#[path="ordinary_schedule_wake_private_test.rs"]
pub(in crate::ordinary_startup_view) mod private_wake;

struct Review {
    page: Arc<OrdinarySavedSchedules>,
    index: usize,
    selection: Selection,
    spec: ScheduleSpec,
    title: String,
    due: Option<String>,
    attempts: u64,
    consent: bool,
    resume: bool,
}
struct Selected {
    image: Arc<VerifiedMuseExecutable>,
    selection: String,
    picker: MuseImagePicker,
}
#[derive(Default)]
pub(in crate::ordinary_startup_view) struct ScheduleRuntimeUi {
    review: Option<Review>,
    picker: Option<MuseImagePicker>,
    chosen: Option<Selected>,
    picker_selection: String,
    serial: u64,
    arming: bool,
    timer: Option<Arc<SavedScheduleRuntime>>,
    timer_picker: Option<MuseImagePicker>,
    ticking: bool,
    pausing: bool,
    draining: bool,
    paused_for_drain: bool,
    drain_done: bool,
    paused: bool,
    unknown: bool,
    message: String,
}
impl ScheduleRuntimeUi {
    pub(super) fn require_reopen(&mut self, message: &str) {
        self.unknown = true;
        self.message = message.into();
    }
    pub(in crate::ordinary_startup_view) fn present(&self) -> bool {
        self.timer.is_some() || self.arming || self.picker.is_some() || self.unknown
    }
    pub(super) fn timer_for(&self, id: &str) -> Option<&SavedScheduleRuntime> {
        self.timer.as_deref().filter(|timer| timer.id() == id)
    }
    fn busy(&self) -> bool {
        self.arming || self.picker.is_some() || self.pausing
    }
    pub(super) fn review_current(&self, view: &OrdinaryStartupView) -> bool {
        self.review.as_ref().is_some_and(|review| {
            view.selected.as_ref() == Some(&review.selection)
                && view.saved.sidebar.active.as_ref() == Some(&review.selection)
                && view.schedule_pane.shown
                && view.schedule_pane.overview.is_none()
                && !view.schedule_pane.editor_active()
                && view.schedule_pane.index == review.index
                && view
                    .schedule_pane
                    .page
                    .as_ref()
                    .is_some_and(|page| Arc::ptr_eq(page, &review.page))
        })
    }
    pub(super) fn cancel_review(&mut self) {
        if let Some(picker) = self.picker.as_mut() {
            picker.revoke();
        }
        if self.review.take().is_some() && !self.unknown {
            self.message.clear();
        }
        self.chosen = None;
    }
}
impl Drop for ScheduleRuntimeUi {
    fn drop(&mut self) {
        if let Some(picker) = self.picker.as_mut() {
            picker.revoke();
        }
        if let Some(runtime) = &self.timer {
            runtime.stop();
        }
    }
}
impl OrdinaryStartupView {
    fn refresh_schedule_after_tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pane = &mut self.schedule_pane;
        if !pane.shown
            || pane.pending
            || pane.editor_active()
            || pane.selection != self.selected
            || self.selected != self.saved.sidebar.active
        {
            return;
        }
        let Some(selection) = pane.selection.clone() else {
            return;
        };
        let index = pane.index;
        let current = pane.page.as_ref().and_then(|page| page.rows().get(index))
            .map(|row| row.id().to_owned());
        let profile = self.saved.profile.clone();
        let expected_profile = profile.clone();
        let token = pane.token.clone();
        pane.pending = true;
        let job = cx.background_executor().spawn({
            let selection = selection.clone();
            async move {
                OrdinarySavedSchedules::open(
                    profile,
                    &selection.project_id,
                    selection.task_id.as_deref(),
                    Instant::now() + READ_BUDGET,
                )
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = job.await;
            let _ = this.update_in(cx, |this, _, cx| {
                if !Arc::ptr_eq(&token, &this.schedule_pane.token)
                    || !Arc::ptr_eq(&expected_profile, &this.saved.profile) { return; }
                let pane = &mut this.schedule_pane;
                // This token owns the refresh. Release its pending flag even
                // when the selection moved while the background read ran.
                if !pane.pending || pane.editor_active() { return; }
                pane.pending = false;
                if pane.selection == Some(selection.clone())
                    && this.selected == Some(selection)
                    && this.selected == this.saved.sidebar.active
                    && pane.index == index
                {
                    match result {
                        Ok(page) => {
                            pane.index = current.as_deref()
                                .and_then(|id| page.rows().iter().position(|r| r.id() == id))
                                .unwrap_or_default();
                            pane.confirm_remove = false;
                            pane.prompt_expanded = false;
                            pane.page = Some(Arc::new(page));
                            pane.details = history::Details::default();
                        }
                        Err(_) => {
                            pane.status =
                                "The updated schedule could not be read. Refresh to review it."
                                    .into()
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
    pub(super) fn schedule_runtime_review(&mut self, cx: &mut Context<Self>) {
        if self.busy()
            || self.schedule_pane.overview.is_some()
            || self.schedule_pane.editor_active()
            || self.schedule_runtime.timer.is_some()
            || self.schedule_runtime.unknown
            || self.schedule_runtime.busy()
        {
            return;
        }
        let Some(selection) = self
            .selected
            .clone()
            .filter(|s| Some(s) == self.saved.sidebar.active.as_ref())
        else {
            return;
        };
        let Some(page) = self.schedule_pane.page.as_ref().cloned() else {
            return;
        };
        let index = self.schedule_pane.index;
        let (Some(spec), Some(row)) = (page.spec(index).cloned(), page.rows().get(index)) else {
            return;
        };
        if !page.armable(index) || self.schedule_pane.confirm_remove {
            return;
        }
        self.schedule_runtime.review = Some(Review {
            page: page.clone(),
            index,
            selection,
            spec,
            title: row.title.clone(),
            due: row.next_at.clone(),
            attempts: row.attempts,
            consent: false,
            resume: row.enabled,
        });
        self.schedule_runtime.chosen = None;
        self.schedule_runtime.message.clear();
        cx.notify();
    }
    fn schedule_runtime_choose(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy()
            || !self.schedule_runtime.review_current(self)
            || self.schedule_runtime.busy()
        {
            return;
        }
        self.schedule_runtime.chosen = None;
        self.schedule_runtime.serial = self.schedule_runtime.serial.wrapping_add(1);
        let selection = format!("scheduled-muse-{}", self.schedule_runtime.serial);
        match MuseImagePicker::begin(&selection, window, cx) {
            Ok(picker) => {
                self.schedule_runtime.picker = Some(picker);
                self.schedule_runtime.picker_selection = selection;
                self.schedule_runtime.message = "Select the Muse CLI executable.".into();
            }
            Err(_) => {
                self.schedule_runtime.message = "The Muse CLI picker could not open.".into();
                cx.notify();
                return;
            }
        }
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(40))
                    .await;
                if !this
                    .update_in(cx, |this, w, cx| this.schedule_runtime_poll_picker(w, cx))
                    .unwrap_or(false)
                {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }
    fn schedule_runtime_poll_picker(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let current = !self.closing
            && self.schedule_runtime.review_current(self)
            && self.schedule_runtime.timer.is_none();
        let Some(mut picker) = self.schedule_runtime.picker.take() else {
            return false;
        };
        match picker.poll(current, window, cx) {
            FilePoll::Waiting | FilePoll::Verifying => {
                self.schedule_runtime.picker = Some(picker);
                cx.notify();
                true
            }
            FilePoll::Ready(image) if current => {
                self.schedule_runtime.chosen = Some(Selected {
                    image: Arc::new(image),
                    selection: self.schedule_runtime.picker_selection.clone(),
                    picker,
                });
                self.schedule_runtime.message =
                    "Muse CLI selected. Confirm the review to enable.".into();
                cx.notify();
                false
            }
            FilePoll::Cancelled => {
                self.schedule_runtime.message = "Muse CLI selection cancelled.".into();
                cx.notify();
                false
            }
            _ => {
                self.schedule_runtime.message = picker.failure_notice().into();
                cx.notify();
                false
            }
        }
    }
    fn schedule_runtime_enable(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy()
            || !self.schedule_runtime.review_current(self)
            || self.schedule_runtime.busy()
            || self.schedule_runtime.timer.is_some()
        {
            return;
        }
        let Some(review) = self.schedule_runtime.review.take() else {
            return;
        };
        if !review.consent {
            self.schedule_runtime.review = Some(review);
            return;
        }
        let Some(chosen) = self.schedule_runtime.chosen.take() else {
            self.schedule_runtime.review = Some(review);
            return;
        };
        if !chosen.image.is_current_for(&chosen.selection) {
            self.schedule_runtime.review = Some(review);
            self.schedule_runtime.message = "Muse CLI selection expired or changed. Choose the CLI again before enabling the schedule.".into();
            cx.notify();
            return;
        }
        let page = review.page;
        let index = review.index;
        let image = chosen.image;
        let selection = chosen.selection;
        self.schedule_runtime.timer_picker = Some(chosen.picker);
        self.schedule_runtime.arming = true;
        self.schedule_runtime.message = if review.resume {
            "Verifying the selected Muse CLI and resuming the saved schedule…"
        } else {
            "Verifying and enabling the reviewed schedule…"
        }.into();
        let serial=self.schedule_runtime.serial;
        let chosen_selection=selection.clone();
        let (progress,notices)=async_channel::bounded::<&'static str>(8);
        let task = cx.background_executor().spawn(async move {
            let mut failure = None;
            let result = page.arm_with_readiness_progress(
                index,
                image,
                &selection,
                Instant::now() + Duration::from_secs(15),
                |reason| failure = Some(reason),
                |stage| {let _=progress.try_send(stage);},
            );
            (result, failure)
        });
        cx.spawn_in(window,async move|this,cx|{
            while let Ok(stage)=notices.recv().await {
                let _=this.update_in(cx,|v,_,cx|{
                    if v.schedule_runtime.arming && !v.schedule_runtime.unknown
                        && v.schedule_runtime.serial==serial
                        && v.schedule_runtime.picker_selection==chosen_selection {
                        v.schedule_runtime.message=stage.into();
                        cx.notify();
                    }
                });
            }
            let (result, failure)=task.await;let _=this.update_in(cx,|this,w,cx|{
            this.schedule_runtime.arming=false;
            match result {
                Ok(runtime)=>{this.schedule_runtime.paused=false;this.schedule_runtime.message=format!("Restricted CLI startup checks passed. {} is enabled in this window. Each run still requires its own admission.",runtime.title());this.schedule_runtime.timer=Some(runtime);this.start_schedule_timer(w,cx);},
                Err(ColdComposerError::Unknown)=>{
                    this.schedule_runtime.timer_picker=None;this.schedule_runtime.unknown=true;
                    let guidance="Enabling could not be confirmed. Close and reopen this workspace to review the saved schedule; the compatibility worker is unavailable in this session.";
                    this.schedule_runtime.message=if let Some(reason)=failure {
                        format!("{reason} {guidance}")
                    } else {guidance.into()};
                },
                Err(ColdComposerError::Stale)=>{this.schedule_runtime.timer_picker=None;this.schedule_runtime.message="The schedule or selected CLI changed. Review both again.".into();},
                Err(ColdComposerError::Unsupported)=>{
                    this.schedule_runtime.timer_picker=None;
                    this.schedule_runtime.message=if let Some(reason)=failure {
                        format!("{reason} No schedule was enabled by this attempt. Review the CLI and schedule again.")
                    }else{
                        "The reviewed schedule or Muse startup checks could not be completed. Check the CLI connection and sandbox before reviewing again.".into()
                    };
                },
            }cx.notify();
        });}).detach();
        cx.notify();
    }
    fn start_schedule_timer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(bound) = self.schedule_runtime.timer.clone() else {
            return;
        };
        let observed_runtime = Arc::clone(&bound);
        cx.spawn_in(window, async move |this, cx| {
            let mut previous: Option<String> = None;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
                let current = observed_runtime.current_run();
                let changed = current != previous;
                previous = current;
                if !this
                    .update_in(cx, |this, _, cx| {
                        let same = this
                            .schedule_runtime
                            .timer
                            .as_ref()
                            .is_some_and(|runtime| Arc::ptr_eq(runtime, &observed_runtime));
                        if same && changed {
                            cx.notify();
                        }
                        same
                    })
                    .unwrap_or(false)
                {
                    break;
                }
            }
        })
        .detach();
        cx.spawn_in(window,async move|this,cx|{
          let mut first=true;
          loop{
            let just_enabled = first;
            if !first {cx.background_executor().timer(Duration::from_secs(15)).await;}
            first=false;
            let runtime=this.update_in(cx,|this,_,cx|{
                let state=&mut this.schedule_runtime;
                if state.draining||state.paused||!state.timer.as_ref().is_some_and(|current|Arc::ptr_eq(current,&bound)){return None;}
                if state.ticking||state.pausing{return Some(None);}
                state.ticking=true;cx.notify();Some(state.timer.clone())
            }).ok().flatten();
            let Some(runtime)=runtime else{break;};let Some(runtime)=runtime else{continue;};
            let job=cx.background_executor().spawn({let runtime=runtime.clone();async move{runtime.tick()}});
            let result=job.await;
            if !this.update_in(cx,|this,w,cx|{
                let state=&mut this.schedule_runtime;state.ticking=false;
                if !state.timer.as_ref().is_some_and(|current|Arc::ptr_eq(current,&runtime)){return false;}
                if matches!(&result, Ok(SavedScheduleStatus::Uncertain) | Err(_)) {
                    state.unknown = true;
                    state.message = "The scheduled outcome needs review. Stopping and pausing this grant…".into();
                    this.schedule_runtime_begin_drain(w,cx);
                    cx.notify();
                    return false;
                }
                if state.draining { cx.notify(); return false; }
                if state.paused && !runtime.running()
                    && matches!(&result, Ok(SavedScheduleStatus::Waiting | SavedScheduleStatus::Paused)) {
                    state.timer=None;state.timer_picker=None;state.message="Schedule paused.".into();
                    this.refresh_schedule_after_tick(w,cx);
                    cx.notify();return false;
                }
                let changed = !matches!(&result, Ok(SavedScheduleStatus::Waiting));
                let mut keep_timer=true;
                match result {
                    Ok(SavedScheduleStatus::Waiting)=>(),
                    Ok(SavedScheduleStatus::Skipped)=>state.message=if runtime.finished() {
                        "The occurrence was recorded as skipped. Review run history for the reason. No future occurrence is scheduled."
                    } else {
                        "The occurrence was recorded as skipped. Review run history for the reason. The next interval is still scheduled."
                    }.into(),
                    Ok(SavedScheduleStatus::Completed) => {
                        state.message = format!("“{}” completed.{}", runtime.title(),
                            if runtime.finished() { " No further runs are enabled." } else { "" });
                    }
                    Ok(outcome @ (SavedScheduleStatus::Failed | SavedScheduleStatus::Stopped
                        | SavedScheduleStatus::TimedOut | SavedScheduleStatus::Paused)) => {
                        let detail = match outcome {
                            SavedScheduleStatus::Failed => "failed. Review the run history before enabling future runs.",
                            SavedScheduleStatus::Stopped => "stopped. Future runs are paused.",
                            SavedScheduleStatus::TimedOut => "reached its time limit. Future runs are paused.",
                            _ => "is paused.",
                        };
                        state.message = format!("“{}” {detail}", runtime.title());
                        state.paused=true;
                        if !state.draining && !runtime.running(){state.timer=None;state.timer_picker=None;keep_timer=false;}
                    },
                    Ok(SavedScheduleStatus::Uncertain)|Err(_)=>unreachable!("handled before transition"),
                }
                if keep_timer && runtime.finished() {
                    state.timer=None;
                    state.timer_picker=None;
                    state.paused=true;
                    keep_timer=false;
                }
                // The initial waiting tick already follows an enable commit.
                // Re-read its persisted status and any advanced recurring time.
                if changed || just_enabled {this.refresh_schedule_after_tick(w,cx);}
                cx.notify();keep_timer
            }).unwrap_or(false){break;}
        }}).detach();
    }
    fn schedule_runtime_begin_drain(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.schedule_runtime.draining {
            return;
        }
        self.schedule_runtime.cancel_review();
        let Some(runtime) = self.schedule_runtime.timer.clone() else {
            return;
        };
        runtime.stop();
        let already_pausing = self.schedule_runtime.pausing;
        self.schedule_runtime.draining = true;
        self.schedule_runtime.pausing = true;
        self.schedule_runtime.paused_for_drain = false;
        self.schedule_runtime.drain_done = false;
        if already_pausing {
            self.schedule_runtime.message =
                "Stopping the current run and waiting for pause confirmation.".into();
            cx.notify();
            return;
        }
        if self.schedule_runtime.paused {
            self.schedule_runtime.pausing = false;
            self.schedule_runtime.paused_for_drain = true;
            self.schedule_runtime.drain_done = true;
            cx.notify();
            return;
        }
        let job = cx.background_executor().spawn({
            let runtime = runtime.clone();
            async move { runtime.pause() }
        });
        cx.spawn_in(window,async move|this,cx|{let result=job.await;let _=this.update_in(cx,|this,_,cx|{
            let state=&mut this.schedule_runtime;state.pausing=false;
            if state.timer.as_ref().is_some_and(|current|Arc::ptr_eq(current,&runtime)){
                state.paused_for_drain=result.is_ok();state.drain_done=true;if result.is_err(){state.unknown=true;}
                state.message=if result.is_ok(){"Schedule paused. Waiting for any current run to stop."}else{"Pause or cleanup could not be confirmed. Once the owned run stops, reopen the workspace to review the saved schedule."}.into();
            }
            cx.notify();
        });}).detach();
        cx.notify();
    }
    fn schedule_runtime_allows_transition(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.schedule_runtime.picker.is_some() {
            self.schedule_runtime.cancel_review();
            self.schedule_runtime.message = "Closing the Muse CLI picker…".into();
            cx.notify();
            return false;
        }
        if self.schedule_runtime.arming {
            self.schedule_runtime.message = "Waiting for schedule enablement to finish.".into();
            cx.notify();
            return false;
        }
        if self.schedule_runtime.timer.is_none() {
            self.schedule_runtime.cancel_review();
            return true;
        }
        if self.schedule_runtime.pausing && !self.schedule_runtime.draining {
            if let Some(runtime) = &self.schedule_runtime.timer {
                runtime.stop();
            }
            self.schedule_runtime.message =
                "Stopping the current run and waiting for pause confirmation.".into();
            cx.notify();
            return false;
        }
        if !self.schedule_runtime.draining {
            self.schedule_runtime_begin_drain(window, cx);
            return false;
        }
        let done = self.schedule_runtime.drain_done
            && !self.schedule_runtime.pausing
            && !self.schedule_runtime.ticking
            && self
                .schedule_runtime
                .timer
                .as_ref()
                .is_some_and(|r| !r.running());
        if done {
            if !self.schedule_runtime.paused_for_drain || self.schedule_runtime.unknown {
                self.status="The scheduled outcome or pause is unconfirmed. Reopen this workspace to review it.".into();
            }
            self.schedule_runtime.timer = None;
            self.schedule_runtime.timer_picker = None;
            self.schedule_runtime.draining = false;
            self.schedule_runtime.paused_for_drain = false;
            self.schedule_runtime.drain_done = false;
            self.schedule_runtime.paused = false;
            return true;
        }
        cx.notify();
        false
    }
    pub(in crate::ordinary_startup_view) fn schedule_runtime_allows_close(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.schedule_runtime_allows_transition(window, cx)
    }
    pub(in crate::ordinary_startup_view) fn schedule_runtime_allows_handoff(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.schedule_runtime_allows_transition(window, cx) {
            return false;
        }
        if self.schedule_runtime.unknown {
            let message = "A schedule outcome or pause is unconfirmed. Close and reopen this workspace to review it; the compatibility worker is unavailable in this session.";
            self.schedule_runtime.message = message.into();
            self.status = message.into();
            cx.notify();
            return false;
        }
        true
    }
    fn schedule_runtime_pause(&mut self, window: &mut Window, cx: &mut Context<Self>, kill: bool) {
        if self.schedule_runtime.pausing || self.schedule_runtime.draining {
            return;
        }
        let Some(runtime) = self.schedule_runtime.timer.clone() else {
            return;
        };
        if kill {
            runtime.stop_and_fence();
            self.schedule_runtime.message = "Stopping this schedule's current run and pausing future runs…".into();
        }
        self.schedule_runtime.pausing = true;
        let task = cx.background_executor().spawn({
            let runtime = runtime.clone();
            async move { runtime.pause() }
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let state = &mut this.schedule_runtime;
                state.pausing = false;
                if state.draining {
                    state.drain_done = true;
                    state.paused_for_drain = result.is_ok();
                    if result.is_err() { state.unknown = true; }
                    state.message = if result.is_ok() { "Schedule paused. Waiting for any current run to stop." } else { "Pause could not be confirmed. Once the owned run stops, reopen to review the saved schedule." }.into();
                    cx.notify();
                    return;
                }
                if result.is_ok() {
                    // The tick may already have delivered its confirmed result
                    // and detached this timer while pause was committing.
                    if !state.timer.as_ref().is_some_and(|current| Arc::ptr_eq(current, &runtime)) {
                        cx.notify();
                        return;
                    }
                    state.paused = true;
                    state.message = if kill {
                        "Future scheduled runs are paused. Any current run is stopping."
                    } else {
                        "Future scheduled runs are paused. A current run continues until stopped."
                    }.into();
                    if !state.ticking && !runtime.running() {
                        state.timer = None;
                        state.timer_picker = None;
                        this.refresh_schedule_after_tick(window, cx);
                    }
                } else {
                    runtime.stop();
                    state.unknown = true;
                    state.draining = true;
                    state.drain_done = true;
                    state.paused_for_drain = false;
                    state.message = "Pause could not be confirmed. The current run is stopping; reopen to review the saved schedule.".into();
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    pub(in crate::ordinary_startup_view) fn schedule_runtime_controls(
        &self,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let state = &self.schedule_runtime;
        let mut panel = div().flex().flex_col().gap_2();
        if let Some(runtime) = &state.timer {
            let displayed_runtime = Arc::clone(runtime);
            let kill_runtime = Arc::clone(runtime);
            let displayed_run = runtime.current_run();
            let stop_disabled = displayed_run.is_none();
            panel = panel
                .child(format!("Window schedule: {}", runtime.title()))
                .child(
                    Button::new("ordinary.schedules.runtime.pause")
                        .label("Pause future runs")
                        .on_activate(
                            busy || state.pausing || state.draining,
                            cx.listener(|this, _, w, cx| this.schedule_runtime_pause(w, cx, false)),
                        ),
                )
                .child(
                    Button::new("ordinary.schedules.runtime.kill")
                        .label("Kill switch: stop run and pause this schedule")
                        .on_activate(
                            state.pausing || state.draining,
                            cx.listener(move |this, _, w, cx| {
                                if this.schedule_runtime.timer.as_ref().is_some_and(|current| Arc::ptr_eq(current, &kill_runtime)) {
                                    this.schedule_runtime_pause(w, cx, true);
                                }
                            }),
                        ),
                )
                .child(
                    Button::new("ordinary.schedules.runtime.stop")
                        .label("Stop current run")
                        .on_activate(
                            stop_disabled,
                            cx.listener(move |this, _, _, cx| {
                                let stopped = displayed_run.as_deref().is_some_and(|run| {
                                    this.schedule_runtime.timer.as_ref().is_some_and(|current| {
                                        Arc::ptr_eq(current, &displayed_runtime)
                                            && current.stop_run(run)
                                    })
                                });
                                this.schedule_runtime.message = if stopped {
                                    "Stopping the selected scheduled run…"
                                } else {
                                    "That scheduled run has already finished or changed."
                                }
                                .into();
                                cx.notify();
                            }),
                        ),
                );
        } else if let Some(page) = &self.schedule_pane.page {
            if !state.unknown
                && !self.schedule_pane.editor_active()
                && self.schedule_pane.overview.is_none()
                && !self.schedule_pane.confirm_remove
                && !state.review_current(self)
                && page.armable(self.schedule_pane.index)
            {
                panel = panel.child(
                    Button::new("ordinary.schedules.runtime.review")
                        .label(if page.rows()[self.schedule_pane.index].enabled {
                            "Review resuming in this window"
                        } else {
                            "Review enabling in this window"
                        })
                        .on_activate(
                            busy || state.busy(),
                            cx.listener(|this, _, _, cx| this.schedule_runtime_review(cx)),
                        ),
                );
            }
        }
        if state.review_current(self) {
            if let Some(review) = &state.review {
                let due = review
                    .due
                    .as_deref()
                    .map(|value| {
                        chrono::DateTime::parse_from_rfc3339(value)
                            .map(|d| {
                                d.with_timezone(&chrono::Local)
                                    .format("%Y-%m-%d %H:%M %:z")
                                    .to_string()
                            })
                            .unwrap_or_else(|_| value.to_owned())
                    })
                    .unwrap_or_else(|| "Unavailable".into());
                let timezone = review
                    .page
                    .timezone
                    .as_deref()
                    .unwrap_or("this computer’s local time zone");
                let action=if review.resume {"Resume"}else{"Enable"};
                let options = &review.spec.run_options;
                let left = u64::from(review.spec.max_runs).saturating_sub(review.attempts);
                let interval = match review.spec.interval_minutes {
                    0 => "Once".to_owned(),
                    minutes => format!("Every {minutes} minutes"),
                };
                panel = panel.child(format!("Permission preview · {action} “{}”", review.title))
                    .child(format!("Project folder · {}", review.page.project_root()))
                    .child(format!("Saved time · {due} · {timezone} · {interval}"))
                    .child(format!("{left} attempts left of {} · {}", review.spec.max_runs, budget_label(&options.budget)))
                    .child(scheduled_permission_summary(&review.spec))
                    .child("Each occurrence sends this prompt to the configured provider and may incur usage. This native session uses approved Chat with full access off, approval set to ask, and standalone shell disabled. Its tools are read_file, search, write_file, and web_search; extra workspace tool opt-ins are off. Closing this window requests stop for a current run and pauses future occurrences; if pause cannot be confirmed, reopen to review. Reopening the full desktop follows the schedule’s saved original access settings. Re-review and re-arm it for each native session.")
                    .child(Button::new("ordinary.schedules.runtime.consent").label(if review.consent{"Acknowledged · change"}else{"I acknowledge these scheduled runs"}).on_activate(busy||state.busy(),cx.listener(|this,_,_,cx|{if let Some(review)=this.schedule_runtime.review.as_mut(){review.consent=!review.consent;}cx.notify();})))
                    .child(Button::new("ordinary.schedules.runtime.pick").label(if state.chosen.is_some(){"Choose a different Muse CLI"}else{"Choose Muse CLI"}).on_activate(busy||state.busy(),cx.listener(|this,_,w,cx|this.schedule_runtime_choose(w,cx))))
                    .child(Button::new("ordinary.schedules.runtime.enable").label(if review.resume{"Resume reviewed schedule in this window"}else{"Enable reviewed schedule in this window"}).on_activate(busy||state.busy()||!review.consent||state.chosen.is_none(),cx.listener(|this,_,w,cx|this.schedule_runtime_enable(w,cx))))
                    .child(Button::new("ordinary.schedules.runtime.cancel").label(if review.resume {"Cancel resume review"}else{"Keep paused"}).on_activate(busy||state.busy(),cx.listener(|this,_,_,cx|{this.schedule_runtime.cancel_review();cx.notify();})));
            }
        }
        if !state.message.is_empty() {
            panel = panel.child(state.message.clone());
        }
        panel
    }
}
