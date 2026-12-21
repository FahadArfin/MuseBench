use super::*;
use crate::muse_image_picker::{FilePoll, MuseImagePicker};
use musebench_platform::{
    ordinary_profile::{LegacyPromptReview, SavedExecResult, WorkSaveError},
    process::{OrdinaryWorker, SavedTurnError, SavedTurnProgress},
    windows_services::VerifiedMuseExecutable,
};
use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

// The user can stop before a reviewed request acquires the Work owner. No
// request is dispatched and no saved receipt is implied in that case.
fn work_owner_until_cancelled<'a, T>(owner: &'a std::sync::Mutex<T>, cancel: &AtomicBool)
    -> Result<Option<std::sync::MutexGuard<'a, T>>, SavedTurnError>
{
    work_owner_before(owner, cancel, Instant::now() + Duration::from_secs(10))
}

fn work_owner_before<'a, T>(owner: &'a std::sync::Mutex<T>, cancel: &AtomicBool, deadline: Instant)
    -> Result<Option<std::sync::MutexGuard<'a, T>>, SavedTurnError>
{
    loop {
        if cancel.load(Ordering::Acquire) { return Ok(None); }
        if Instant::now() >= deadline { return Err(SavedTurnError::Stale); }
        match owner.try_lock() {
            Ok(guard) => return Ok(Some(guard)),
            Err(std::sync::TryLockError::Poisoned(_)) => return Err(SavedTurnError::Unconfirmed),
            Err(std::sync::TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(10)),
        }
    }
}
struct Chosen {
    image: Arc<VerifiedMuseExecutable>,
    selection: String,
    _picker: MuseImagePicker,
}
#[derive(Default)]
pub(super) struct WorkRun {
    review: Option<LegacyPromptReview>,
    choosing: Option<(MuseImagePicker, String)>,
    chosen: Option<Chosen>,
    cancel: Option<Arc<AtomicBool>>,
    receipt: Option<(String, String)>,
    attempt: u64,
}
impl Drop for WorkRun {
    fn drop(&mut self) {
        if let Some(flag) = &self.cancel {
            flag.store(true, Ordering::Release);
        }
    }
}
fn describe(run: &SavedExecResult) -> String {
    format!(
        "Work request {} · {} · acceptance {} · cleanup {}",
        run.prompt_id,
        run.result,
        run.acceptance,
        if run.cleanup_confirmed {
            "confirmed"
        } else {
            "unconfirmed"
        }
    )
}
fn receipt_display(result: Option<Result<Option<SavedExecResult>, WorkSaveError>>) -> (String, bool) {
    match result {
        Some(Ok(Some(receipt))) => (describe(&receipt), false),
        Some(Ok(None)) => ("This Work task has no saved execution receipt.".into(), false),
        Some(Err(WorkSaveError::Unknown)) => (
            "The Work recovery outcome could not be confirmed. Reopen the workspace and review its saved state before retrying.".into(), true,
        ),
        _ => ("The selected Work task and its latest receipt could not be verified.".into(), false),
    }
}

impl WorkBrowse {
    pub(in super::super) fn stop_legacy_run(&mut self) -> bool {
        if let Some(flag) = &self.runtime.cancel {
            flag.store(true, Ordering::Release);
            true
        } else {
            false
        }
    }
    pub(super) fn legacy_send_controls(&self, cx: &mut Context<OrdinaryStartupView>) -> Div {
        let mut controls = div().flex().flex_col().gap_2();
        let Some(panel) = self.sources.as_ref() else {
            return controls;
        };
        if let Some((id, label)) = &self.runtime.receipt {
            if id == &panel.workspace.id {
                controls = controls.child(
                    div()
                        .id("work.run.receipt")
                        .role(Role::Status)
                        .aria_label(label.clone())
                        .child(label.clone()),
                );
            }
        }
        if self.runtime.cancel.is_some() {
            return controls.child(
                Button::new("work.run.stop")
                    .label("Stop Work request")
                    .on_activate(
                        false,
                        cx.listener(|v, _, _, cx| {
                            v.work.stop_legacy_run();
                            v.work.notice = Some("Stopping this Work request…".into());
                            cx.notify();
                        }),
                    ),
            );
        }
        if !panel.workspace.active {
            return controls.child(
                Button::new("work.run.select")
                    .label("Use this Work task")
                    .on_activate(
                        self.busy || self.fenced,
                        cx.listener(|v, _, w, cx| v.select_work_request(w, cx)),
                    ),
            );
        }
        let picking = self.runtime.choosing.is_some();
        controls = controls.child(
            Button::new("work.run.read")
                .label("Read latest Work receipt")
                .on_activate(
                    self.busy || picking || self.fenced,
                    cx.listener(|v, _, w, cx| v.read_work_receipt(w, cx)),
                ),
        );
        let Some(review) = panel.review(cx) else {
            return controls;
        };
        controls
            .child(
                Button::new("work.run.pick")
                    .label("Choose Muse CLI for Work")
                    .on_activate(
                        self.busy || picking || self.fenced,
                        cx.listener(|v, _, w, cx| v.pick_work_runtime(w, cx)),
                    ),
            )
            .child(
                Button::new("work.run.send")
                    .label("Send reviewed Work request")
                    .on_activate(
                        self.busy
                            || picking
                            || self.fenced
                            || self.runtime.chosen.is_none()
                            || self.runtime.review.as_ref() != Some(&review),
                        cx.listener(|v, _, w, cx| v.send_work_request(w, cx)),
                    ),
            )
    }
}
impl OrdinaryStartupView {
    fn select_work_request(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.work.busy || self.work.fenced {
            return;
        }
        let Some(issued) = self.work.sources.as_ref().map(|p| p.workspace.clone()) else {
            return;
        };
        if issued.active {
            return;
        }
        let owner = self.work.owner.clone();
        self.work.busy = true;
        let generation = self.work.generation;
        let task = cx.background_executor().spawn(async move {
            let mut state = owner.try_lock().map_err(|_| WorkSaveError::Rejected)?;
            let library = state.as_mut().ok_or(WorkSaveError::Rejected)?;
            let selected = library
                .select_legacy_request(&issued, Instant::now() + Duration::from_secs(10))?;
            // Selection has committed; a failed refresh must not invite replay.
            let refreshed = library.refresh_legacy_item(&selected.id, false)
                .map_err(|_| WorkSaveError::Unknown)?;
            let workspace = library.legacy_sources(&selected.id)
                .map_err(|_| WorkSaveError::Unknown)?;
            Ok::<_, WorkSaveError>((workspace, refreshed.warning))
        });
        cx.spawn_in(w,async move|v,cx|{
            let result=task.await;let _=v.update_in(cx,|v,_,cx|{
                if v.work.generation!=generation{return}
                v.work.busy=false;
                match result {
                    Ok((workspace, warning)) => {
                        if let Some(panel) = &mut v.work.sources {
                            panel.accept_attachment(workspace);
                        }
                        v.work.notice = warning;
                    }
                    Err(WorkSaveError::Unknown) => {
                        v.work.fenced = true;
                        v.work.notice = Some("The Work task selection could not be confirmed. Reopen the workspace to review its saved state before retrying.".into());
                    }
                    Err(_) => {
                        v.work.notice = Some("Could not select the current Work task. Reopen the library to check its saved state.".into());
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
    fn pick_work_runtime(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.work.busy || self.work.fenced || self.work.runtime.choosing.is_some() {
            return;
        }
        let Some(review) = self.reviewed_legacy_work_prompt(cx) else {
            return;
        };
        if self
            .work
            .sources
            .as_mut()
            .is_some_and(|p| p.composing(w, cx))
        {
            return;
        }
        let state = &mut self.work.runtime;
        state.chosen = None;
        state.attempt = state.attempt.wrapping_add(1);
        let selection = format!("work-request-{}-{}", review.workspace().id, state.attempt);
        let Ok(picker) = MuseImagePicker::begin(&selection, w, cx) else {
            self.work.notice = Some("The Muse CLI picker could not open.".into());
            cx.notify();
            return;
        };
        state.review = Some(review);
        state.choosing = Some((picker, selection));
        let generation = self.work.generation;
        cx.spawn_in(w, async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(40))
                .await;
            if !this
                .update_in(cx, |v, w, cx| v.poll_work_runtime(generation, w, cx))
                .unwrap_or(false)
            {
                break;
            }
        })
        .detach();
        cx.notify();
    }
    fn poll_work_runtime(
        &mut self,
        generation: u64,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let current = !self.closing
            && self.section == super::super::Section::Work
            && self.work.generation == generation
            && self
                .work
                .runtime
                .review
                .as_ref()
                .is_some_and(|r| self.reviewed_legacy_work_prompt(cx).as_ref() == Some(r));
        let Some((mut picker, selection)) = self.work.runtime.choosing.take() else {
            return false;
        };
        match picker.poll(current, w, cx) {
            FilePoll::Waiting | FilePoll::Verifying => {
                self.work.runtime.choosing = Some((picker, selection));
                true
            }
            FilePoll::Ready(image) if current => {
                self.work.runtime.chosen = Some(Chosen {
                    image: Arc::new(image),
                    selection,
                    _picker: picker,
                });
                self.work.notice = Some("Muse CLI verified for the reviewed Work request.".into());
                cx.notify();
                false
            }
            FilePoll::Cancelled => {
                self.work.runtime.review = None;
                self.work.notice = Some("Work CLI selection cancelled.".into());
                cx.notify();
                false
            }
            _ => {
                self.work.runtime.review = None;
                self.work.notice = Some(picker.failure_notice().into());
                cx.notify();
                false
            }
        }
    }
    fn read_work_receipt(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.work.busy || self.work.fenced {
            return;
        }
        let Some(id) = self.work.sources.as_ref().map(|p| p.workspace.id.clone()) else {
            return;
        };
        let owner = self.work.owner.clone();
        let selected = id.clone();
        self.work.busy = true;
        let generation = self.work.generation;
        let check = cx.background_executor().spawn(async move {
            let mut state = owner.try_lock().ok()?;
            let library = state.as_mut()?;
            Some(library.latest_legacy_run(&selected, Instant::now() + Duration::from_secs(8)))
        });
        cx.spawn_in(w, async move |v, cx| {
            let result = check.await;
            let _ = v.update_in(cx, |v, _, cx| {
                if v.work.generation != generation {
                    return;
                }
                v.work.busy = false;
                let (label, uncertain) = receipt_display(result);
                if uncertain { v.work.fenced = true; }
                v.work.runtime.receipt = Some((id, label));
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    fn send_work_request(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.work.busy
            || self.work.fenced
            || self
                .work
                .sources
                .as_mut()
                .is_some_and(|p| p.composing(w, cx))
        {
            return;
        }
        let Some(review) = self.reviewed_legacy_work_prompt(cx) else {
            return;
        };
        if self.work.runtime.review.as_ref() != Some(&review) {
            return;
        }
        let Some(Chosen {
            image,
            selection,
            _picker: picker,
        }) = self.work.runtime.chosen.take()
        else {
            return;
        };
        if !image.is_current_for(&selection) {
            self.work.notice = Some("Muse CLI selection expired or changed. Choose the CLI again before sending.".into());
            cx.notify();
            return;
        }
        self.work.runtime.review = None;
        let generation = self.work.generation;
        let owner = self.work.owner.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        self.work.runtime.cancel = Some(cancel.clone());
        self.work.busy = true;
        self.work.notice = Some("Starting the reviewed Work request…".into());
        let id = review.workspace().id.clone();
        let item = id.clone();
        let running = cancel.clone();
        // Only fixed admission stages cross this channel. Streaming content stays with the worker.
        let (progress, notices) = async_channel::bounded::<&'static str>(8);
        let job = cx.background_executor().spawn(async move {
            let Some(mut state) = work_owner_until_cancelled(&owner, &cancel)? else {
                return Ok((Err(SavedTurnError::Invalid), None, None,
                    Some(("Work request stopped before it was started.", false))));
            };
            let library = state.as_mut().ok_or(SavedTurnError::Stale)?;
            // The terminal reason must survive progress channel draining
            // or saturation, separately from the transient notice.
            let mut readiness_failure = None;
            let result = OrdinaryWorker::run_legacy_work(
                library,
                &review,
                image,
                &selection,
                &cancel,
                |event| {
                    let message = match event {
                        SavedTurnProgress::Probe(message) => message,
                        SavedTurnProgress::ReadinessFailed { message, cleanup_unknown } => {
                            readiness_failure = Some((message, cleanup_unknown));
                            message
                        }
                        SavedTurnProgress::Started => "Muse CLI started. Waiting for acceptance…",
                        SavedTurnProgress::Accepted => "Muse accepted the Work request. Waiting for output…",
                        _ => return,
                    };
                    let _ = progress.try_send(message);
                },
            );
            let (warning, workspace) = if let Ok(receipt) = &result {
                let refreshed = library.refresh_legacy_item(&item, receipt.result == "completed");
                let warning = match refreshed {
                    Ok(changed) => changed.warning,
                    Err(_) => Some("The saved Work output could not be refreshed.".into()),
                };
                (warning, library.legacy_sources(&item).ok())
            } else {
                (None, None)
            };
            Ok::<_, SavedTurnError>((result, warning, workspace, readiness_failure))
        });
        cx.spawn_in(w,async move|v,cx|{
            while let Ok(message) = notices.recv().await {
                let _ = v.update_in(cx, |v, _, cx| {
                    if v.work.generation == generation && !running.load(Ordering::Acquire)
                        && v.work.runtime.cancel.as_ref().is_some_and(|c| Arc::ptr_eq(c, &running)) {
                        v.work.notice = Some(message.into());
                        cx.notify();
                    }
                });
            }
            let result=job.await;drop(picker);
            let _=v.update_in(cx,|v,_,cx|{
                if v.work.generation!=generation{return}
                v.work.runtime.cancel=None;v.work.busy=false;
                match result{
                    Ok((Ok(receipt),warning,workspace,_))=>{
                        v.work.runtime.receipt=Some((id,describe(&receipt)));
                        v.work.notice=warning;
                        if let Some(ws)=workspace{if receipt.acceptance=="accepted"{v.work.sources=Some(sources::Panel::new(ws));}else if let Some(panel)=&mut v.work.sources{panel.accept_attachment(ws);}}
                    }
                    Ok((Err(SavedTurnError::Unconfirmed),_,_,Some((reason, cleanup_unknown)))) => {
                        let followup = if cleanup_unknown {
                            "Cleanup could not be confirmed. Review the last Work attempt before taking another action."
                        } else {
                            "The last Work attempt remains unconfirmed. Review it before taking another action."
                        };
                        v.work.notice = Some(format!("{reason} {followup}"));
                    }
                    Ok((Err(SavedTurnError::Unconfirmed),_,_,None))|Err(SavedTurnError::Unconfirmed)=>v.work.notice=Some("Work delivery or cleanup is unconfirmed. Read the latest receipt before taking another action.".into()),
                    Ok((Err(SavedTurnError::Invalid),_,_,Some((reason,_))))=>v.work.notice=Some(reason.into()),
                    _=>v.work.notice=Some("The reviewed Work request, project, or restricted CLI could not be admitted.".into()),
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn cancelling_a_waiting_work_request_does_not_acquire_or_dispatch() {
    let owner = Arc::new(std::sync::Mutex::new(7));
    let held = owner.lock().unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    let (started, ready) = std::sync::mpsc::channel();
    let worker_owner = owner.clone();
    let worker_cancel = cancel.clone();
    let (finished, result) = std::sync::mpsc::channel();
    let worker = std::thread::spawn(move || {
        started.send(()).unwrap();
        let cancelled = matches!(work_owner_until_cancelled(&worker_owner, &worker_cancel), Ok(None));
        let _ = finished.send(cancelled);
    });
    ready.recv().unwrap();
    cancel.store(true, Ordering::Release);
    let cancelled = result.recv_timeout(Duration::from_secs(1));
    assert_eq!(*held, 7);
    drop(held);
    worker.join().unwrap();
    assert_eq!(cancelled, Ok(true));
}
#[cfg(test)]
#[::core::prelude::v1::test]
fn receipt_unknown_fences_but_absent_and_rejected_do_not() {
    let (unknown, fenced) = receipt_display(Some(Err(WorkSaveError::Unknown)));
    assert!(fenced && unknown.contains("could not be confirmed"));
    let (absent, fenced) = receipt_display(Some(Ok(None)));
    assert!(!fenced && absent.contains("no saved execution receipt"));
    let (_, fenced) = receipt_display(Some(Err(WorkSaveError::Rejected)));
    assert!(!fenced);
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn work_owner_wait_rejects_expired_admission_without_dispatch() {
    let owner = std::sync::Mutex::new(());
    let _held = owner.lock().unwrap();
    assert!(matches!(work_owner_before(&owner, &AtomicBool::new(false), Instant::now()), Err(SavedTurnError::Stale)));
}
