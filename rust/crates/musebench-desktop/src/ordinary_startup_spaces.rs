use super::*;
use crate::ordinary_code_actor::SpacesTicket;
use musebench_platform::ordinary_profile::SpacesRequestError;
use crate::ordinary_code_view::spaces::{SpacesControls, SpacesRequests, SpacesScreen, SpacesUi};
use gpui_kit::component::input::InputEvent;
use musebench_bridge::HostError;
use musebench_platform::ordinary_profile::{OrdinaryLocalSpaces, SpacesHosting};
use serde_json::Value;
#[path = "ordinary_startup_spaces_archive.rs"]
mod archive;
#[path = "ordinary_startup_spaces_recovery.rs"]
mod recovery;
use std::sync::{
    Mutex,
    atomic::{AtomicBool, Ordering},
    mpsc,
};

#[derive(Clone)]
pub(super) struct LocalSpaces {
    profile: Arc<OrdinaryProfile>,
    owner: Arc<Mutex<Option<OrdinaryLocalSpaces>>>,
    pending: Arc<AtomicBool>,
    executor: BackgroundExecutor,
    hosting: Arc<Mutex<Option<SpacesHosting>>>,
}
// Reserve the same request slot as interactive Spaces operations until
// the old owner is gone and the replacement workspace has finished starting.
#[cfg(not(feature = "standalone"))]
pub(super) struct SpacesHandoff(LocalSpaces);

#[cfg(not(feature = "standalone"))]
impl SpacesHandoff {
    pub(super) fn stop_owner(&self) -> bool {
        // Called on the workspace-opening background task. Refuse contention
        // before changing ownership; teardown can wait for the listener.
        let Ok(mut slot) = self.0.owner.try_lock() else { return false };
        let Ok(mut status) = self.0.hosting.try_lock() else { return false };
        let retired = slot.take();
        *status = Some(SpacesHosting::Unavailable);
        drop(status);
        drop(slot);
        drop(retired);
        true
    }
}

#[cfg(not(feature = "standalone"))]
impl Drop for SpacesHandoff {
    fn drop(&mut self) {
        self.0.pending.store(false, Ordering::Release);
    }
}

impl LocalSpaces {
    #[cfg(not(feature = "standalone"))]
    pub(super) fn reserve_handoff(&self) -> Option<SpacesHandoff> {
        // Sharing restoration can create an owner even without a mounted pane.
        let status = self.hosting.try_lock().ok()?;
        if status.is_none() || self.pending.swap(true, Ordering::AcqRel) {
            return None;
        }
        Some(SpacesHandoff(self.clone()))
    }

    pub(super) fn new(profile: Arc<OrdinaryProfile>, cx: &Context<OrdinaryStartupView>) -> Self {
        Self {
            profile,
            owner: Default::default(),
            pending: Default::default(),
            executor: cx.background_executor().clone(),
            hosting: Arc::new(Mutex::new(Some(SpacesHosting::NoOwnedSpaces))),
        }
    }

    #[cfg(test)]
    pub(super) fn fixture_sharing_port(&self) -> Option<u16> {
        match *self.hosting.lock().ok()? {
            Some(SpacesHosting::Listening(port)) => Some(port),
            _ => None,
        }
    }

    pub(super) fn restore_sharing(&self, cx: &mut Context<OrdinaryStartupView>) {
        let Ok(mut status) = self.hosting.lock() else { return };
        #[cfg(not(feature = "standalone"))]
        if self.pending.load(Ordering::Acquire) { return; }
        if status.is_none() { return; }
        *status = None;
        drop(status);
        let actor = self.clone();
        let job = self.executor.spawn(async move {
            if let Ok(mut slot) = actor.owner.try_lock() {
                let owner = match &mut *slot {
                    Some(owner) => Some(owner),
                    None => OrdinaryLocalSpaces::open(actor.profile).ok().map(|owner| slot.insert(owner)),
                };
                let result = owner.map_or(SpacesHosting::Unavailable, |owner| {
                    owner.restore_local_sharing(Instant::now() + Duration::from_secs(10))
                });
                if let Ok(mut status) = actor.hosting.lock() { *status = Some(result); }
            } else if let Ok(mut status) = actor.hosting.lock() {
                *status = Some(SpacesHosting::Unavailable);
            }
        });
        cx.spawn(async move |this, cx| {
            job.await;
            let _ = this.update(cx, |_, cx| cx.notify());
        }).detach();
    }
}
impl SpacesRequests for LocalSpaces {
    fn check_fenced_guest_access(&self, membership: String, serial: u64) -> Option<SpacesTicket> {
        if self.pending.swap(true, Ordering::AcqRel) { return None; }
        let owner = self.owner.clone();
        let pending = self.pending.clone();
        let (send, receive) = mpsc::sync_channel(1);
        let deadline = Instant::now() + Duration::from_secs(5);
        self.executor.spawn(async move {
            let result = owner.try_lock().map_err(|_| SpacesRequestError::Stale).and_then(|mut slot| {
                if Instant::now() >= deadline { return Err(SpacesRequestError::Stale); }
                slot.as_mut().ok_or(SpacesRequestError::Stale)?
                    .check_fenced_guest_access(&membership, serial, deadline).map(Value::Bool)
            });
            pending.store(false, Ordering::Release);
            let _ = send.try_send(result);
        }).detach();
        Some(SpacesTicket::Native(receive))
    }
    fn check_fenced_local_access(&self, membership: String, serial: u64) -> Option<SpacesTicket> {
        if self.pending.swap(true, Ordering::AcqRel) { return None; }
        let owner = self.owner.clone();
        let pending = self.pending.clone();
        let (send, receive) = mpsc::sync_channel(1);
        let deadline = Instant::now() + Duration::from_secs(5);
        self.executor.spawn(async move {
            let result = owner.try_lock().map_err(|_| SpacesRequestError::Stale).and_then(|mut slot| {
                if Instant::now() >= deadline { return Err(SpacesRequestError::Stale); }
                slot.as_mut().ok_or(SpacesRequestError::Stale)?
                    .check_fenced_local_access(&membership, serial, deadline).map(Value::Bool)
            });
            pending.store(false, Ordering::Release);
            let _ = send.try_send(result);
        }).detach();
        Some(SpacesTicket::Native(receive))
    }
    fn check_guest_access(&self, membership: String, serial: u64) -> Option<SpacesTicket> {
        if self.pending.swap(true, Ordering::AcqRel) { return None; }
        let owner = self.owner.clone();
        let pending = self.pending.clone();
        let (send, receive) = mpsc::sync_channel(1);
        let deadline = Instant::now() + Duration::from_secs(5);
        self.executor.spawn(async move {
            let result = owner.try_lock().map_err(|_| SpacesRequestError::Stale).and_then(|mut slot| {
                if Instant::now() >= deadline { return Err(SpacesRequestError::Stale); }
                slot.as_mut().ok_or(SpacesRequestError::Stale)?
                    .check_guest_access(&membership, serial, deadline)
                    .map(Value::Bool)
            });
            pending.store(false, Ordering::Release);
            let _ = send.try_send(result);
        }).detach();
        Some(SpacesTicket::Native(receive))
    }
    fn spaces_request(&self, params: Value) -> Result<SpacesTicket, HostError> {
        if self.pending.swap(true, Ordering::AcqRel) {
            return Err(HostError::Rejected);
        }
        let profile = self.profile.clone();
        let owner = self.owner.clone();
        let pending = self.pending.clone();
        let hosting = self.hosting.clone();
        let (send, receive) = mpsc::sync_channel(1);
        let deadline = Instant::now() + Duration::from_secs(30);
        self.executor
            .spawn(async move {
                let result = (|| {
                    let mut storage = owner.try_lock().map_err(|_| SpacesRequestError::Rejected)?;
                    if Instant::now() >= deadline { return Err(SpacesRequestError::Rejected); }
                    let owner = match &mut *storage {
                        Some(owner) => owner,
                        None => storage.insert(
                            OrdinaryLocalSpaces::open(profile).map_err(|_| SpacesRequestError::Rejected)?,
                        ),
                    };
                    let before = owner.sharing_port();
                    let result = owner.request(&params, deadline);
                    let after = owner.sharing_port();
                    if before != after {
                        if let Ok(mut slot) = hosting.lock() {
                            *slot = Some(after.map_or(SpacesHosting::Unavailable, SpacesHosting::Listening));
                        }
                    }
                    result
                })();
                pending.store(false, Ordering::Release);
                let _ = send.try_send(result);
            })
            .detach();
        Ok(SpacesTicket::Native(receive))
    }
}
pub(super) struct StartupSpaces {
    pub(super) ui: SpacesUi,
    actor: LocalSpaces,
    polling: bool,
    sync_scheduled: bool,
    released: bool,
    parked_release_review: Option<[u8; 32]>,
    management_open: bool,
    archive: Option<archive::State>,
    recovery: Option<recovery::State>,
    _inputs: Vec<Subscription>,
}
impl StartupSpaces {
    fn new(
        actor: LocalSpaces,
        window: &mut Window,
        cx: &mut Context<OrdinaryStartupView>,
    ) -> Self {
        let mut ui = SpacesUi::new(window, cx);
        let inputs = vec![
            cx.subscribe_in(&ui.work_search, window, |this, input, event,w,cx| {
                if !matches!(event, InputEvent::Change) {return;}
                let query=input.read(cx).value().to_string();
                let Some(pane)=this.spaces.as_ref().filter(|pane|&pane.ui.work_search==input) else{return;};
                let room=pane.ui.search_room().map(str::to_owned);
                let epoch=pane.ui.work_search_epoch();
                let field=input.entity_id();
                cx.notify();
                cx.spawn_in(w, async move |this,cx| {
                    cx.background_executor().timer(Duration::from_millis(180)).await;
                    let _=this.update(cx,|this,cx| {
                        if this.section!=Section::Spaces {return;}
                        if let Some(pane)=this.spaces.as_mut().filter(|pane|pane.ui.work_search.entity_id()==field) {
                            pane.ui.schedule_work_search(epoch,room.as_deref(),query,cx);
                            cx.notify();
                        }
                    });
                }).detach();
            }),
            cx.subscribe_in(&ui.page_search, window, |_, _, event, _, cx| { if matches!(event,InputEvent::Change) { cx.notify(); } }),
            cx.subscribe_in(&ui.discussion_search, window, |this, field, event, w, cx| {
                if matches!(event,InputEvent::PressEnter{secondary:false,shift:false})
                    && this.section==Section::Spaces && !this.closing && !this.opening && !this.has_full_view() {
                    if let Some(pane)=this.spaces.as_mut().filter(|pane|!pane.released && pane.archive.is_none() && &pane.ui.discussion_search==field) {
                        pane.ui.find_loaded_comments(w,cx);
                    }
                    cx.notify();
                } else if matches!(event,InputEvent::Change) { cx.notify(); }
            }),
            cx.subscribe_in(&ui.people_search, window, |this, _, event, _, cx| {
                if matches!(event, InputEvent::Change) {
                    if let Some(pane) = this.spaces.as_mut() {
                        pane.ui.directory_query_changed();
                    }
                    cx.notify();
                }
            }),
            cx.subscribe_in(ui.invitation_input(), window, |_,_,event,_,cx| {if matches!(event,InputEvent::Change){cx.notify()}}),
            cx.subscribe_in(&ui.description, window, |_,_,event,_,cx| {if matches!(event,InputEvent::Change){cx.notify()}}),
            cx.subscribe_in(&ui.name, window, |_,_,event,_,cx| {if matches!(event,InputEvent::Change){cx.notify()}}),
            cx.subscribe_in(&ui.display, window, |_,_,event,_,cx| {if matches!(event,InputEvent::Change){cx.notify()}}),
            cx.subscribe_in(&ui.title, window, |_, _, event, _, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify()
                }
            }),
            cx.subscribe_in(&ui.body, window, |_, _, event, _, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify()
                }
            }),
            cx.subscribe_in(&ui.comment, window, |_, _, event, _, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify()
                }
            }),
        ];
        ui.load(&actor);
        Self {
            ui,
            actor,
            polling: false,
            sync_scheduled: false,
            released: false,
            parked_release_review: None,
            management_open: false,
            archive: None,
            recovery: None,
            _inputs: inputs,
        }
    }
    pub(super) fn busy(&self) -> bool {
        self.ui.busy() || self.archive_busy() || self.recovery_busy()
    }
    pub(super) fn recovery_busy(&self) -> bool {
        self.recovery.as_ref().is_some_and(recovery::State::busy)
    }
    pub(super) fn archive_busy(&self)->bool {
        self.archive.as_ref().is_some_and(archive::State::busy)
    }
    pub(super) fn archive_private_preview(&self) -> bool {
        self.archive.as_ref().is_some_and(archive::State::private_preview)
    }
    #[cfg(not(feature = "standalone"))]
    pub(super) fn revoke_for_handoff(&mut self) {
        self.archive = None;
        self.recovery = None;
        self.released = true;
    }
}
impl SpacesScreen for OrdinaryStartupView {
    fn spaces_ui(&self) -> &SpacesUi {
        &self.spaces.as_ref().expect("initialized Spaces panel").ui
    }
    fn spaces_ui_mut(&mut self) -> &mut SpacesUi {
        &mut self.spaces.as_mut().expect("initialized Spaces panel").ui
    }
    fn spaces_parts(&mut self) -> (&mut SpacesUi, &dyn SpacesRequests) {
        let spaces = self.spaces.as_mut().expect("initialized Spaces panel");
        (&mut spaces.ui, &spaces.actor)
    }
    fn spaces_blocked(&self) -> bool {
        self.section != Section::Spaces || self.closing || self.opening || self.has_full_view()
            || self.spaces.as_ref().is_some_and(|spaces| spaces.archive.is_some() || spaces.recovery.is_some())
    }
    fn full_spaces(&self) -> bool {
        false
    }
}
impl OrdinaryStartupView {
    pub(super) fn review_space_edit(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.spaces.as_ref().and_then(|s| s.archive.as_ref()).is_some_and(archive::State::busy) {
            self.section = Section::Spaces;
            self.status = "Wait for the detached Spaces archive operation to finish.".into();
            cx.notify();
            return true;
        }
        if self.spaces.as_ref().and_then(|s| s.recovery.as_ref()).is_some_and(recovery::State::busy) {
            self.section = Section::Spaces;
            self.status = "Wait for private Spaces draft recovery to finish.".into();
            cx.notify();
            return true;
        }
        if let Some(spaces) = self.spaces.as_mut() { spaces.archive = None; spaces.recovery = None; }
        if self
            .spaces
            .as_ref()
            .is_some_and(|spaces| spaces.ui.dirty(cx) || spaces.ui.composing(window, cx))
        {
            self.section = Section::Spaces;
            self.status = "Save or discard Spaces edits before leaving.".into();
            cx.notify();
            return true;
        }
        false
    }
    /// Run only before releasing the window/profile owner, not on normal
    /// room, project or section navigation.
    pub(super) fn review_parked_spaces_release(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(spaces) = &self.spaces else { return false; };
        if spaces.recovery_busy() {
            self.section = Section::Spaces;
            self.status = "Wait for private Spaces draft recovery to finish.".into();
            cx.notify();
            return true;
        }
        let (notes, comments) = spaces.ui.parked_draft_counts();
        if notes == 0 && comments == 0 { return false; }
        self.section = Section::Spaces;
        self.status = "Parked Spaces drafts remain in this window. Save eligible local drafts, reopen their pages or review discarding them before closing.".into();
        cx.notify();
        true
    }

    fn parked_spaces_controls(&self, mut panel: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        let Some(spaces) = &self.spaces else { return panel; };
        let (notes, comments) = spaces.ui.parked_draft_counts();
        if notes == 0 && comments == 0 { return panel; }
        let busy = self.spaces_blocked() || spaces.ui.busy();
        panel = panel.child(div().id("ordinary.spaces.parked.warning").role(Role::Status).child(format!(
            "Parked private drafts · {notes} notes · {comments} comments. Save eligible drafts privately on this device, or revisit their pages before closing.")));
        if let Some(review) = spaces.parked_release_review {
            panel.child("Discard all parked Spaces drafts? Revisit their original rooms and pages first if you want to finish them.")
                .child(Button::new("ordinary.spaces.parked.cancel").label("Keep parked drafts")
                    .on_activate(busy, cx.listener(|this, _, _, cx| {
                        if let Some(spaces) = &mut this.spaces { spaces.parked_release_review = None; }
                        cx.notify();
                    })))
                .child(Button::new("ordinary.spaces.parked.discard").label("Confirm discard parked drafts")
                    .on_activate(busy, cx.listener(move |this, _, w, cx| {
                        if this.spaces_blocked() { return; }
                        let Some(spaces) = &mut this.spaces else { return; };
                        if spaces.ui.composing(w, cx) || spaces.parked_release_review != Some(review) { return; }
                        spaces.parked_release_review = None;
                        this.status = if spaces.ui.discard_reviewed_parked_drafts(review) {
                            "Parked Spaces drafts discarded.".into()
                        } else {
                            "Parked drafts changed. Review them again before discarding.".into()
                        };
                        cx.notify();
                    })))
        } else {
            panel.child(Button::new("ordinary.spaces.parked.review").label("Review discarding parked drafts")
                .on_activate(busy, cx.listener(|this, _, w, cx| {
                    if this.spaces_blocked() { return; }
                    if let Some(spaces) = &mut this.spaces {
                        if !spaces.ui.busy() && !spaces.ui.composing(w, cx) {
                            spaces.parked_release_review = spaces.ui.parked_draft_review();
                        }
                    }
                    cx.notify();
                })))
        }
    }

    pub(super) fn render_spaces(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        if self.spaces.as_ref().is_none_or(|s| s.released) {
            self.spaces = Some(StartupSpaces::new(self.spaces_actor.clone(), window, cx));
        }
        let spaces = self.spaces.as_mut().expect("initialized Spaces panel");
        if spaces.archive.is_none() { spaces.ui.search_private_work(&spaces.actor,cx); }
        if !spaces.sync_scheduled {
            spaces.sync_scheduled=true;
            let mount=spaces.ui.page_search.entity_id();
            cx.spawn_in(window,async move |view,cx| {
                cx.background_executor().timer(Duration::from_secs(5)).await;
                let _=view.update_in(cx,|this,window,cx| {
                    let visible=!this.spaces_blocked();
                    if let Some(pane)=this.spaces.as_mut().filter(|p|p.ui.page_search.entity_id()==mount){
                        pane.sync_scheduled=false;
                        if visible && !pane.released {
                            pane.ui.sync_open_room(&pane.actor,window,cx);
                            cx.notify();
                        }
                    }
                });
            }).detach();
        }
        if spaces.ui.busy() && !spaces.polling {
            spaces.polling = true;
            cx.spawn_in(window, async move |view, cx| {
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(25))
                        .await;
                    let pending = view.update_in(cx, |this, window, cx| {
                        let Some(spaces) = &mut this.spaces else {
                            return false;
                        };
                        let changed = spaces.ui.poll(window, cx);
                        spaces.polling = spaces.ui.busy();
                        let pending = spaces.polling;
                        if changed {
                            cx.notify();
                        }
                        pending
                    });
                    if !matches!(pending, Ok(true)) {
                        break;
                    }
                }
            })
            .detach();
        }
        let panel = div()
            .id("ordinary.native.spaces")
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap_4()
            .px_4().py_5()
            .overflow_y_scroll();
        let mut panel = panel;
        let sharing = self.spaces_actor.hosting.lock().ok().and_then(|slot| *slot);
        let label = match sharing {
            Some(SpacesHosting::NoOwnedSpaces) => None,
            Some(SpacesHosting::Listening(_)) => None,
            Some(SpacesHosting::AddressInUse(port)) => Some(format!("Port {port} is in use. Close the other host, then retry sharing.")),
            Some(SpacesHosting::Unavailable) => Some("Local sharing could not start. Review your saved Spaces and retry.".into()),
            None => None,
        };
        if let Some(label) = label {
            panel = panel.child(div().id("ordinary.spaces.sharing.status").role(Role::Status)
                .aria_label(label.clone()).text_sm().text_color(cx.theme().muted_foreground).child(label));
        }
        if matches!(sharing, Some(SpacesHosting::AddressInUse(_) | SpacesHosting::Unavailable)) {
            panel = panel.child(Button::new("ordinary.spaces.sharing.retry").label("Retry local sharing")
                .on_activate(self.busy(), cx.listener(|this, _, _, cx| this.spaces_actor.restore_sharing(cx))));
        }
        if self.spaces.as_ref().is_some_and(|spaces| spaces.archive.is_some()) {
            return self.spaces_archive_controls(panel, cx);
        }
        if self.spaces.as_ref().is_some_and(|spaces| spaces.recovery.is_some()) {
            return self.spaces_recovery_controls(panel, cx);
        }
        let panel = self.spaces_controls(panel, cx);
        let open = self.spaces.as_ref().is_some_and(|spaces| spaces.management_open);
        let panel = panel.child(div().w_full().flex().justify_center().child(
            div().w_full().max_w(px(960.)).flex().flex_col().items_start().gap_2()
                .child(Button::new("ordinary.spaces.management.toggle").ghost()
                    .icon(if open { gpui_kit::assets::IconName::ChevronUp } else { gpui_kit::assets::IconName::ChevronDown })
                    .label("Draft recovery and library tools")
                    .on_activate(self.busy(), cx.listener(move |this, _, _, cx| {
                        if this.spaces_blocked() || this.busy() { return; }
                        if let Some(spaces) = &mut this.spaces { spaces.management_open = !open; }
                        cx.notify();
                    })))));
        if !open { return panel; }
        let management = div().id("ordinary.spaces.management").role(Role::Group)
            .aria_label("Spaces management").w_full().rounded(px(14.)).border_1()
            .border_color(cx.theme().border).p_3().flex().flex_col().items_start().gap_2()
            .child(div().text_sm().text_color(cx.theme().muted_foreground)
                .child("Review protected drafts, import or export detached Spaces content."));
        let management = self.parked_spaces_controls(management, cx);
        let management = self.spaces_recovery_controls(management, cx);
        let mut management = self.spaces_archive_button(management, cx);
        if self.saved.inputs.worker().is_some() {
            management = management.child(Button::new("ordinary.native.spaces.full").ghost()
                .label("Open full Spaces workspace")
                .on_activate(self.busy(), cx.listener(|this, _, window, cx| {
                    this.open_group(Some(ToolGroup::Spaces), window, cx)
                })));
        }
        panel.child(div().w_full().flex().justify_center().child(div().w_full().max_w(px(960.)).child(management)))
    }
}

#[cfg(test)]
mod spaces_owner_contention_tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn spaces_owner_try_lock_rejects_contention_without_releasing_owner() {
        let owner = Mutex::new(Some(17));
        let held = owner.lock().unwrap();
        assert!(owner.try_lock().is_err());
        assert_eq!(*held, Some(17));
        drop(held);
        assert_eq!(owner.try_lock().unwrap().take(), Some(17));
    }
}
