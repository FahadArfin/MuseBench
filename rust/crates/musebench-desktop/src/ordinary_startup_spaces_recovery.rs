//! Private local and authenticated guest draft recovery.
use super::*;
#[path = "ordinary_startup_spaces_inventory.rs"]
mod inventory;
use musebench_platform::ordinary_profile::{GuestCheckpoint, SpacesDraftContent, SpacesDraftKey, SpacesDraftRecord, SpacesDraftRecovery};

pub(super) enum State {
    Busy,
    Working(Arc<()>),
    Inventory(inventory::Review),
    Review { key: SpacesDraftKey, records: Vec<SpacesDraftRecord>, store: SpacesDraftRecovery, review_id: Arc<()> },
    GuestReview { key: SpacesDraftKey, records: Vec<SpacesDraftRecord>, store: SpacesDraftRecovery, review_id: Arc<()>,
        _activation: gpui_kit::Subscription },
    GuestReplace { records: Vec<SpacesDraftRecord>, token: String, store: SpacesDraftRecovery, review_id: Arc<()>, _activation: gpui_kit::Subscription },
    GuestCleanup { counts: (usize, usize), store: SpacesDraftRecovery, review_id: Arc<()> },
    GuestEarlierBusy { cancelled: bool, review_id: Arc<()>, _activation: gpui_kit::Subscription },
    GuestEarlier { key: SpacesDraftKey, rows: Vec<(u64,usize,usize,String)>, offset: usize, total: usize, store: SpacesDraftRecovery,
        review_id: Arc<()>, _activation: gpui_kit::Subscription },
}

impl State {
    pub(super) fn busy(&self) -> bool { matches!(self, Self::Busy | Self::Working(_) | Self::GuestEarlierBusy { .. }) }
}

// Recovery runs on the background executor. Never wait indefinitely for a
// retiring owner: a busy or poisoned slot fails this attempt before the
// operation deadline is started. The caller can review again after it drains.
fn try_recovery_owner<T>(owner: &std::sync::Mutex<T>) -> Result<std::sync::MutexGuard<'_, T>, ()> {
    owner.try_lock().map_err(|_| ())
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn recovery_owner_admission_rejects_busy_and_poisoned_slots() {
    let owner = std::sync::Mutex::new(Some(1));
    let held = owner.lock().unwrap();
    assert!(try_recovery_owner(&owner).is_err());
    drop(held);
    assert_eq!(*try_recovery_owner(&owner).unwrap(), Some(1));
    let poisoned = std::sync::Arc::new(std::sync::Mutex::new(Some(2)));
    let worker = poisoned.clone();
    assert!(std::thread::spawn(move || {
        let _held = worker.lock().unwrap();
        panic!("disposable owner fixture");
    }).join().is_err());
    assert!(try_recovery_owner(&poisoned).is_err());
}

// Bind every action and activation callback to the review that created it.
fn guest_review_current(expected: &Arc<()>, actual: &Arc<()>) -> bool {
    Arc::ptr_eq(expected, actual)
}
fn close_guest_review(recovery: &mut Option<State>, expected: &Arc<()>) {
    if matches!(recovery.as_ref(), Some(State::GuestReview { review_id, .. })
        if guest_review_current(expected, review_id)) { *recovery = None; }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn stale_guest_review_close_preserves_busy_operation() {
    let mut recovery = Some(State::Busy);
    close_guest_review(&mut recovery, &Arc::new(()));
    assert!(matches!(recovery, Some(State::Busy)));
}
#[cfg(test)]
#[::core::prelude::v1::test]
fn guest_review_actions_are_bound_to_review_identity() {
    let first = Arc::new(());
    let second = Arc::new(());
    assert!(guest_review_current(&first, &first.clone()));
    assert!(!guest_review_current(&first, &second));
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn recovery_operation_identity_rejects_replaced_work() {
    let first = Arc::new(());
    let second = Arc::new(());
    let active = Some(State::Working(second.clone()));
    assert!(!matches!(active.as_ref(), Some(State::Working(current)) if Arc::ptr_eq(current, &first)));
    assert!(matches!(active.as_ref(), Some(State::Working(current)) if Arc::ptr_eq(current, &second)));
    assert!(active.as_ref().is_some_and(State::busy));
}
fn same_guest_cleanup_review(expected: &Arc<()>, current: &Arc<()>) -> bool {
    Arc::ptr_eq(expected, current)
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn guest_cleanup_confirmation_is_bound_to_one_review() {
    let original = Arc::new(());
    let same = original.clone();
    let replacement = Arc::new(());
    assert!(same_guest_cleanup_review(&original, &same));
    assert!(!same_guest_cleanup_review(&original, &replacement));
}

fn guest_replacement_current<T: PartialEq>(expected: &[T], actual: &[T], review: &Arc<()>, current: &Arc<()>) -> bool {
    !expected.is_empty() && expected == actual && Arc::ptr_eq(review, current)
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn guest_replacement_requires_same_review_and_exact_current_snapshot() {
    let review = Arc::new(());
    assert!(guest_replacement_current(&["draft"], &["draft"], &review, &review));
    assert!(!guest_replacement_current(&["draft"], &["new edit"], &review, &review));
    assert!(!guest_replacement_current(&["draft"], &["draft"], &review, &Arc::new(())));
    assert!(!guest_replacement_current::<&str>(&[], &[], &review, &review));
}

// This notice is static and does not reveal whether a protected record exists.
fn guest_older_recovery_notice() -> &'static str {
    "Earlier guest drafts can be reviewed for this authenticated membership and page. Copying is explicit and does not restore or send the draft."
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn guest_older_recovery_notice_is_static_and_discloses_no_record() {
    let notice = guest_older_recovery_notice();
    assert!(notice.contains("authenticated membership and page"));
    assert!(notice.contains("Copying is explicit"));
    assert!(notice.contains("does not restore or send"));
}

fn earlier_rows_valid(key:&SpacesDraftKey, rows:&[(u64,usize,usize,String)]) -> bool {
    let Some(current)=key.revision else{return false;};
    let mut seen=std::collections::BTreeSet::new();
    key.page.is_some() && rows.len()<=32 && rows.iter().all(|(revision,notes,comments,token)|
        *revision>0 && *revision<current && *notes<=32 && *comments<=32 && notes+comments>0
            && !token.is_empty() && token.len()<=256 && seen.insert(*revision))
}
fn earlier_guest_page_valid(key:&SpacesDraftKey, rows:&[(u64,usize,usize,String)], offset:usize, total:usize) -> bool {
    total<=32 && offset%2==0 && offset<=total && rows.len()==(total-offset).min(2)
        && earlier_rows_valid(key,rows)
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn earlier_guest_pages_are_bounded_and_complete() {
    let key=SpacesDraftKey {membership:"m".into(),room:"r".into(),member:"u".into(),
        created_at:"created".into(),joined_at:"joined".into(),role:"editor".into(),
        guest_grant:None,page:Some("p".into()),revision:Some(8)};
    let rows=vec![(2,1,0,"a".into()),(3,0,1,"b".into())];
    assert!(earlier_guest_page_valid(&key,&rows,0,3));
    assert!(earlier_guest_page_valid(&key,&rows[..1],2,3));
    assert!(!earlier_guest_page_valid(&key,&rows,2,3));
    assert!(!earlier_guest_page_valid(&key,&rows,1,3));
}

fn earlier_records_valid(key:&SpacesDraftKey, revision:u64, notes:usize, comments:usize, records:&[SpacesDraftRecord]) -> bool {
    let mut expected=key.clone();expected.revision=Some(revision);
    !records.is_empty() && records.len()==notes+comments && records.iter().all(|r|r.key==expected)
        && records.iter().filter(|r|matches!(&r.content,SpacesDraftContent::Note {..})).count()==notes
        && records.iter().filter(|r|matches!(&r.content,SpacesDraftContent::Comment {..})).count()==comments
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn earlier_guest_copy_requires_exact_page_revision_scope_and_counts() {
    let key=SpacesDraftKey {membership:"m".into(),room:"r".into(),member:"u".into(),
        created_at:"created".into(),joined_at:"joined".into(),role:"editor".into(),
        guest_grant:None,page:Some("p".into()),revision:Some(5)};
    let rows=vec![(2,1,0,"opaque".into())];
    assert!(earlier_rows_valid(&key,&rows));
    assert!(!earlier_rows_valid(&key,&[(5,1,0,"opaque".into())]));
    assert!(!earlier_rows_valid(&key,&[(2,1,0,"x".into()),(2,0,1,"y".into())]));
    let mut earlier=key.clone();earlier.revision=Some(2);
    let record=SpacesDraftRecord {key:earlier,content:SpacesDraftContent::Note {title:"t".into(),body:"body".into()}};
    assert!(earlier_records_valid(&key,2,1,0,&[record.clone()]));
    assert!(!earlier_records_valid(&key,3,1,0,&[record.clone()]));
    assert!(!earlier_records_valid(&key,2,0,1,&[record.clone()]));
    let mut other=key.clone();other.joined_at="new grant".into();
    assert!(!earlier_records_valid(&other,2,1,0,&[record]));
}

#[derive(Clone, Copy)]
enum Action { Copy, Restore, Discard }

#[derive(Clone, Copy)]
enum GuestFailure { RevokedCleared, Unverified }
fn guest_recovery_failure(actor: &mut OrdinaryLocalSpaces, store: &mut SpacesDraftRecovery,
    key: &SpacesDraftKey) -> GuestFailure {
    if matches!(actor.clear_revoked_guest_drafts(store, key, Instant::now() + Duration::from_secs(15)), Ok(true)) {
        GuestFailure::RevokedCleared
    } else { GuestFailure::Unverified }
}

impl StartupSpaces {
    pub(in crate::ordinary_startup_view) fn recovery_private_preview(&self, cx: &App) -> bool {
        self.recovery.is_some() || self.ui.private_draft_visible(cx)
    }
}

impl OrdinaryStartupView {
    fn recovery_panel_ready(&self) -> bool {
        self.section == Section::Spaces && !self.closing && !self.opening && !self.has_full_view()
            && self.spaces.as_ref().is_some_and(|spaces| !spaces.released && spaces.archive.is_none()
                && Arc::ptr_eq(&spaces.actor.profile, &self.saved.profile))
    }

    // Completion callbacks below await the worker before updating the view.
    // update_in can fail when the window or entity has gone away. There is no
    // live UI to notify in that case. Do not retry a possibly committed write:
    // reopening recovery reads the protected store again. Each live callback
    // checks its mount and operation identity before clearing pending state.
    fn checkpoint_parked_spaces(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.recovery_panel_ready() || !w.is_visible() || !w.is_window_active() { return; }
        let Some(spaces) = self.spaces.as_mut() else { return; };
        if spaces.recovery.is_some() || spaces.ui.composing(w, cx) { return; }
        let records = spaces.ui.draft_checkpoint(cx);
        if records.is_empty() {
            self.status = "No parked draft matches this local owner and current page revisions. Revisit its original page to review it.".into();
            cx.notify();
            return;
        }
        let profile = spaces.actor.profile.clone();
        let mount = spaces.ui.page_search.entity_id();
        let operation = Arc::new(());
        spaces.recovery = Some(State::Working(operation.clone()));
        let job = cx.background_executor().spawn(async move {
            let result = SpacesDraftRecovery::review(profile.clone())
                .and_then(|mut store| store.checkpoint(&profile, &records));
            (records, result)
        });
        cx.spawn_in(w, async move |this, cx| {
            let (records, result) = job.await;
            let _ = this.update_in(cx, |view, _, cx| {
                let Some(spaces) = view.spaces.as_mut().filter(|s| s.ui.page_search.entity_id() == mount) else { return; };
                if !matches!(spaces.recovery.as_ref(), Some(State::Working(current)) if Arc::ptr_eq(current, &operation)) { return; }
                spaces.recovery = None;
                view.status = match result {
                    Ok(()) => { spaces.ui.release_checkpointed(&records);
                    "Eligible parked drafts saved privately on this device. Open their matching page or new-note editor to review recovery."
                    }
                    Err(message) => message,
                }.into();
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn review_guest_cleanup(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.recovery_panel_ready() || !w.is_visible() || !w.is_window_active() { return; }
        let Some(spaces) = self.spaces.as_mut() else { return; };
        if spaces.recovery.is_some() || spaces.ui.composing(w, cx) { return; }
        let profile = spaces.actor.profile.clone();
        let mount = spaces.ui.page_search.entity_id();
        let operation = Arc::new(());
        spaces.recovery = Some(State::Working(operation.clone()));
        let job = cx.background_executor().spawn(async move {
            let mut store = SpacesDraftRecovery::review(profile.clone())?;
            let counts = store.review_guest_cleanup(&profile)?;
            Ok::<_, &'static str>((counts, store))
        });
        cx.spawn_in(w, async move |this, cx| {
            let result = job.await;
            let _ = this.update_in(cx, |view, w, cx| {
                let eligible = view.recovery_panel_ready() && w.is_visible() && w.is_window_active();
                let Some(spaces) = view.spaces.as_mut().filter(|s| s.ui.page_search.entity_id() == mount) else { return; };
                if !matches!(spaces.recovery.as_ref(), Some(State::Working(current)) if Arc::ptr_eq(current, &operation)) { return; }
                spaces.recovery = None;
                match result {
                    Ok((counts, store)) if eligible => spaces.recovery = Some(State::GuestCleanup { counts, store, review_id: Arc::new(()) }),
                    Ok(_) => view.status = "The Spaces cleanup review was closed. Review it again.".into(),
                    Err(_) => view.status = "Guest draft cleanup could not be reviewed.".into(),
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn discard_reviewed_guest_cleanup(&mut self, expected_review: &Arc<()>, w: &mut Window, cx: &mut Context<Self>) {
        if !self.recovery_panel_ready() || !w.is_visible() || !w.is_window_active() { return; }
        let Some(spaces) = self.spaces.as_mut() else { return; };
        if spaces.ui.composing(w, cx) { return; }
        if !matches!(spaces.recovery.as_ref(), Some(State::GuestCleanup { review_id, .. })
            if same_guest_cleanup_review(review_id, expected_review)) { return; }
        let Some(State::GuestCleanup { counts, mut store, .. }) = spaces.recovery.take() else { return; };
        if counts == (0, 0) { return; }
        let profile = spaces.actor.profile.clone();
        let mount = spaces.ui.page_search.entity_id();
        let operation = Arc::new(());
        spaces.recovery = Some(State::Working(operation.clone()));
        let job = cx.background_executor().spawn(async move {
            store.discard_reviewed_guest_drafts(&profile, counts)
        });
        cx.spawn_in(w, async move |this, cx| {
            let result = job.await;
            let _ = this.update_in(cx, |view, _, cx| {
                let Some(spaces) = view.spaces.as_mut().filter(|s| s.ui.page_search.entity_id() == mount) else { return; };
                if !matches!(spaces.recovery.as_ref(), Some(State::Working(current)) if Arc::ptr_eq(current, &operation)) { return; }
                spaces.recovery = None;
                view.status = if result.is_ok() { "All reviewed protected guest drafts were removed from this profile." }
                    else { "Guest draft cleanup was not confirmed. Review the current counts again." }.into();
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn checkpoint_guest_spaces(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.recovery_panel_ready() || !w.is_visible() || !w.is_window_active() { return; }
        let Some(spaces) = self.spaces.as_mut() else { return; };
        if spaces.recovery.is_some() || spaces.ui.composing(w, cx) { return; }
        let records = spaces.ui.guest_draft_checkpoint(cx);
        if records.is_empty() { self.status = "No unsent guest text matches the current grant and page revision.".into(); cx.notify(); return; }
        let profile = spaces.actor.profile.clone();
        let owner = spaces.actor.owner.clone();
        let mount = spaces.ui.page_search.entity_id();
        let operation = Arc::new(());
        spaces.recovery = Some(State::Working(operation.clone()));
        let job = cx.background_executor().spawn(async move {
            let result = (|| {
                let mut store = SpacesDraftRecovery::review(profile).map_err(|_| GuestFailure::Unverified)?;
                let mut slot = try_recovery_owner(&owner).map_err(|_| GuestFailure::Unverified)?;
                let actor = slot.as_mut().ok_or(GuestFailure::Unverified)?;
                actor.checkpoint_guest_drafts(&mut store, &records, Instant::now() + Duration::from_secs(15))
                    .map_err(|_| guest_recovery_failure(actor, &mut store, &records[0].key))
            })();
            (records, result)
        });
        cx.spawn_in(w, async move |this, cx| {
            let (records, result) = job.await;
            let _ = this.update_in(cx, |view, _, cx| {
                let Some(spaces) = view.spaces.as_mut().filter(|s| s.ui.page_search.entity_id() == mount) else { return; };
                if !matches!(spaces.recovery.as_ref(), Some(State::Working(current)) if Arc::ptr_eq(current, &operation)) { return; }
                spaces.recovery = None;
                view.status = match result {
                    Ok(GuestCheckpoint::Saved) if spaces.ui.guest_draft_checkpoint(cx) == records =>
                        "Guest draft saved privately. Reopen the same membership and page to review it.",
                    Ok(GuestCheckpoint::Saved) =>
                        "The earlier snapshot was saved. Your current edits may still be unsaved. Keep them open.",
                    Ok(GuestCheckpoint::Conflict) =>
                        "A different draft is already protected. Review and copy the saved draft before discarding it, then save your current edits again.",
                    Ok(GuestCheckpoint::Full) =>
                        "Protected draft storage is full. Keep your edits open or copy them before reviewing older drafts.",
                    Err(GuestFailure::RevokedCleared) => "Access was denied by the original host; protected drafts for that revoked grant were cleared. Current edits remain in this window.",
                    Err(GuestFailure::Unverified) => "Guest draft checkpoint could not be verified; the drafts remain in this window.",
                }.into();
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn review_guest_replacement(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.recovery_panel_ready() || !w.is_visible() || !w.is_window_active() { return; }
        let Some(spaces) = self.spaces.as_mut() else { return; };
        if spaces.recovery.is_some() || spaces.ui.composing(w, cx) { return; }
        let records = spaces.ui.guest_draft_checkpoint(cx);
        if records.is_empty() { return; }
        let profile = spaces.actor.profile.clone();
        let owner = spaces.actor.owner.clone();
        let expected_owner = owner.clone();
        let mount = spaces.ui.page_search.entity_id();
        let operation = Arc::new(());
        spaces.recovery = Some(State::Working(operation.clone()));
        let job = cx.background_executor().spawn(async move {
            let mut store = SpacesDraftRecovery::review(profile).map_err(|_| ())?;
            let mut slot = try_recovery_owner(&owner).map_err(|_| ())?;
            let actor = slot.as_mut().ok_or(())?;
            let token = actor.review_guest_draft_replacement(&mut store, &records, Instant::now() + Duration::from_secs(15)).map_err(|_| ())?;
            Ok::<_, ()>((records, token, store))
        });
        cx.spawn_in(w, async move |this, cx| {
            let result = job.await;
            let _ = this.update_in(cx, |view, w, cx| {
                let eligible = view.recovery_panel_ready() && w.is_visible() && w.is_window_active();
                let Some(spaces) = view.spaces.as_mut().filter(|s| s.ui.page_search.entity_id() == mount && Arc::ptr_eq(&s.actor.owner, &expected_owner)) else { return; };
                if !matches!(spaces.recovery.as_ref(), Some(State::Working(current)) if Arc::ptr_eq(current, &operation)) { return; }
                spaces.recovery = None;
                match result {
                    Ok((records, token, store)) if eligible && spaces.ui.guest_draft_checkpoint(cx) == records && !spaces.ui.composing(w, cx) => {
                        let review_id = Arc::new(());
                        let activation_id = review_id.clone();
                        let activation = cx.observe_window_activation(w, move |view, window, cx| {
                            if !window.is_window_active() {
                                if let Some(spaces) = view.spaces.as_mut() {
                                    if matches!(spaces.recovery.as_ref(), Some(State::GuestReplace { review_id, .. })
                                        if Arc::ptr_eq(review_id, &activation_id)) { spaces.recovery = None; }
                                }
                                cx.notify();
                            }
                        });
                        spaces.recovery = Some(State::GuestReplace { records, token, store, review_id, _activation: activation });
                    }
                    _ => view.status = "Replacement could not be reviewed or the draft changed. Keep your edits and review again.".into(),
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn confirm_guest_replacement(&mut self, review_id: &Arc<()>, w: &mut Window, cx: &mut Context<Self>) {
        if !self.recovery_panel_ready() || !w.is_visible() || !w.is_window_active() { return; }
        let Some(spaces) = self.spaces.as_mut() else { return; };
        if spaces.ui.composing(w, cx) { return; }
        // An old confirmation must not dismiss a newer review or an in-flight save.
        let Some(State::GuestReplace { records, review_id: current, .. }) = spaces.recovery.as_ref() else {
            return;
        };
        if !Arc::ptr_eq(current, review_id) {
            return;
        }
        if !guest_replacement_current(records, &spaces.ui.guest_draft_checkpoint(cx), current, review_id) {
            spaces.recovery = None;
            self.status = "The draft changed. Review replacement again.".into();
            cx.notify();
            return;
        }
        let Some(State::GuestReplace { records, token, mut store, .. }) = spaces.recovery.take() else { return; };
        let owner = spaces.actor.owner.clone();
        let expected_owner = owner.clone();
        let mount = spaces.ui.page_search.entity_id();
        let operation = Arc::new(());
        spaces.recovery = Some(State::Working(operation.clone()));
        let job = cx.background_executor().spawn(async move {
            let result = (|| {
                let mut slot = try_recovery_owner(&owner).map_err(|_| ())?;
                let actor = slot.as_mut().ok_or(())?;
                actor.replace_reviewed_guest_drafts(&mut store, &token, &records, Instant::now() + Duration::from_secs(15)).map_err(|_| ())
            })();
            (records, result)
        });
        cx.spawn_in(w, async move |this, cx| {
            let (records, result) = job.await;
            let _ = this.update_in(cx, |view, _, cx| {
                let Some(spaces) = view.spaces.as_mut().filter(|s| s.ui.page_search.entity_id() == mount && Arc::ptr_eq(&s.actor.owner, &expected_owner)) else { return; };
                if !matches!(spaces.recovery.as_ref(), Some(State::Working(current)) if Arc::ptr_eq(current, &operation)) { return; }
                spaces.recovery = None;
                view.status = match result {
                    Ok(()) if spaces.ui.guest_draft_checkpoint(cx) == records => "Reviewed guest snapshot replaced privately. The text remains in the editor.",
                    Ok(()) => "The reviewed earlier snapshot was saved. Your current edits may still be unsaved. Keep them open.",
                    Err(()) => "Replacement was not confirmed. Keep your edits open and review the protected draft again.",
                }.into();
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn earlier_guest_activation(w:&mut Window,cx:&mut Context<Self>,review_id:Arc<()>) -> gpui_kit::Subscription {
        cx.observe_window_activation(w,move |view,window,cx| {
            if !window.is_window_active() {
                if let Some(spaces)=view.spaces.as_mut() {
                    // Keep the release fence until the worker drains, even after focus returns.
                    match spaces.recovery.as_mut() {
                        Some(State::GuestEarlierBusy {review_id:id,cancelled,..})
                            if Arc::ptr_eq(id,&review_id) => *cancelled = true,
                        Some(State::GuestEarlier {review_id:id,..})
                            if Arc::ptr_eq(id,&review_id) => spaces.recovery = None,
                        _ => {}
                    }
                }
                cx.notify();
            }
        })
    }

    fn review_earlier_guest_recovery(&mut self,w:&mut Window,cx:&mut Context<Self>) {
        self.review_earlier_guest_page(0,None,w,cx);
    }

    fn review_earlier_guest_page(&mut self,offset:usize,expected:Option<&Arc<()>>,w:&mut Window,cx:&mut Context<Self>) {
        if !self.recovery_panel_ready() || !w.is_visible() || !w.is_window_active() {return;}
        let Some(spaces)=self.spaces.as_mut() else{return;};
        if spaces.ui.composing(w,cx) {return;}
        let Some(key)=spaces.ui.guest_draft_recovery_key(cx).filter(|k|k.page.is_some() && k.revision.is_some()) else{return;};
        match (expected,spaces.recovery.as_ref()) {
            (None,None) if offset==0=>(),
            (Some(expected),Some(State::GuestEarlier {key:review_key,review_id,offset:old,total,..}))
                if Arc::ptr_eq(expected,review_id) && *review_key==key
                    && (offset==old.saturating_add(2) && offset<*total || old.checked_sub(2)==Some(offset))=>(),
            _=>return,
        }
        let profile=spaces.actor.profile.clone();let owner=spaces.actor.owner.clone();
        let mount=spaces.ui.page_search.entity_id();let requested=key.clone();
        let review_id=Arc::new(());let activation_id=review_id.clone();
        let activation=Self::earlier_guest_activation(w,cx,activation_id);
        spaces.recovery=Some(State::GuestEarlierBusy {cancelled:false,review_id:review_id.clone(),_activation:activation});
        let job=cx.background_executor().spawn(async move {
            let mut store=SpacesDraftRecovery::review(profile).map_err(|_|())?;
            let mut slot=try_recovery_owner(&owner).map_err(|_|())?;let actor=slot.as_mut().ok_or(())?;
            let (rows,total)=actor.review_earlier_guest_drafts(&mut store,&requested,offset,Instant::now()+Duration::from_secs(15)).map_err(|_|())?;
            Ok::<_,()>((rows,total,store))
        });
        cx.spawn_in(w,async move |this,cx| {
            let result=job.await;
            let _=this.update_in(cx,|view,w,cx| {
                let eligible=view.recovery_panel_ready() && w.is_visible() && w.is_window_active();
                let Some(spaces)=view.spaces.as_mut().filter(|s|s.ui.page_search.entity_id()==mount) else{return;};
                let Some(State::GuestEarlierBusy { review_id: id, cancelled, .. }) = spaces.recovery.as_ref() else { return; };
                if !Arc::ptr_eq(id, &review_id) { return; }
                let eligible = eligible && !*cancelled;
                spaces.recovery=None;
                if eligible && spaces.ui.guest_draft_recovery_key(cx).as_ref()==Some(&key) && !spaces.ui.composing(w,cx) {
                    if let Ok((rows,total,store))=result {
                        if earlier_guest_page_valid(&key,&rows,offset,total) {
                            let activation=Self::earlier_guest_activation(w,cx,review_id.clone());
                            spaces.recovery=Some(State::GuestEarlier {key,rows,offset,total,store,review_id,_activation:activation});
                            cx.notify();return;
                        }
                    }
                }
                view.status="Earlier guest drafts could not be verified for this page. No text was shown.".into();cx.notify();
            });
        }).detach();cx.notify();
    }

    fn copy_earlier_guest_recovery(&mut self,expected:&Arc<()>,index:usize,w:&mut Window,cx:&mut Context<Self>) {
        if !self.recovery_panel_ready() || !w.is_visible() || !w.is_window_active() {return;}
        let Some(spaces)=self.spaces.as_mut() else{return;};
        if spaces.ui.composing(w,cx) {return;}
        let Some(State::GuestEarlier {key,rows,review_id,..})=spaces.recovery.as_ref() else{return;};
        if !Arc::ptr_eq(review_id,expected) || spaces.ui.guest_draft_recovery_key(cx).as_ref()!=Some(key)
            || !earlier_rows_valid(key,rows) || index>=rows.len() {return;}
        let Some(State::GuestEarlier {key,rows,mut store,review_id,..})=spaces.recovery.take() else{return;};
        let (revision,notes,comments,token)=rows[index].clone();let requested=key.clone();
        let owner=spaces.actor.owner.clone();let mount=spaces.ui.page_search.entity_id();
        let activation=Self::earlier_guest_activation(w,cx,review_id.clone());
        spaces.recovery=Some(State::GuestEarlierBusy {cancelled:false,review_id:review_id.clone(),_activation:activation});
        let job=cx.background_executor().spawn(async move {
            let mut slot=try_recovery_owner(&owner).map_err(|_|())?;let actor=slot.as_mut().ok_or(())?;
            actor.copy_earlier_guest_drafts(&mut store,&requested,revision,&token,Instant::now()+Duration::from_secs(15)).map_err(|_|())
        });
        cx.spawn_in(w,async move |this,cx| {
            let result=job.await;
            let _=this.update_in(cx,|view,w,cx| {
                let eligible=view.recovery_panel_ready() && w.is_visible() && w.is_window_active();
                let Some(spaces)=view.spaces.as_mut().filter(|s|s.ui.page_search.entity_id()==mount) else{return;};
                let Some(State::GuestEarlierBusy { review_id: id, cancelled, .. }) = spaces.recovery.as_ref() else { return; };
                if !Arc::ptr_eq(id, &review_id) { return; }
                let eligible = eligible && !*cancelled;
                spaces.recovery=None;
                view.status=match result {
                    Ok(records) if eligible && !spaces.ui.composing(w,cx)
                        && spaces.ui.guest_draft_recovery_key(cx).as_ref()==Some(&key)
                        && earlier_records_valid(&key,revision,notes,comments,&records) => {
                        let text=records.iter().map(|r|match &r.content {
                            SpacesDraftContent::Note {title,body}=>format!("{title}\n\n{body}"),
                            SpacesDraftContent::Comment {text}=>text.clone(),
                        }).collect::<Vec<_>>().join("\n\n");
                        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(text));
                        "Earlier guest draft copied. Nothing was restored or sent."
                    }
                    _=>"Earlier guest recovery changed or could not be verified. Nothing was copied.",
                }.into();cx.notify();
            });
        }).detach();cx.notify();
    }

    fn review_guest_spaces_recovery(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.recovery_panel_ready() || !w.is_visible() || !w.is_window_active() { return; }
        let Some(spaces) = self.spaces.as_mut() else { return; };
        if spaces.recovery.is_some() || spaces.ui.composing(w, cx) { return; }
        let Some(key) = spaces.ui.guest_draft_recovery_key(cx) else { return; };
        let profile = spaces.actor.profile.clone();
        let owner = spaces.actor.owner.clone();
        let mount = spaces.ui.page_search.entity_id();
        let operation = Arc::new(());
        spaces.recovery = Some(State::Working(operation.clone()));
        let requested = key.clone();
        let job = cx.background_executor().spawn(async move {
            let mut store = SpacesDraftRecovery::review(profile).map_err(|_| GuestFailure::Unverified)?;
            let mut slot = try_recovery_owner(&owner).map_err(|_| GuestFailure::Unverified)?;
            let actor = slot.as_mut().ok_or(GuestFailure::Unverified)?;
            let records = actor.restore_guest_drafts(&mut store, &requested, Instant::now() + Duration::from_secs(15))
                .map_err(|_| guest_recovery_failure(actor, &mut store, &requested))?;
            Ok::<_, GuestFailure>((records, store))
        });
        cx.spawn_in(w, async move |this, cx| {
            let result = job.await;
            let _ = this.update_in(cx, |view, w, cx| {
                let eligible = view.recovery_panel_ready() && w.is_visible() && w.is_window_active();
                let Some(spaces) = view.spaces.as_mut().filter(|s| s.ui.page_search.entity_id() == mount) else { return; };
                if !matches!(spaces.recovery.as_ref(), Some(State::Working(current)) if Arc::ptr_eq(current, &operation)) { return; }
                spaces.recovery = None;
                if !eligible || spaces.ui.guest_draft_recovery_key(cx).as_ref() != Some(&key) {
                    view.status = "The guest recovery selection changed. Review the matching page again.".into();
                } else {
                    match result {
                        Ok((records, store)) if !records.is_empty() && records.iter().all(|record| record.key == key) => {
                            let review_id = Arc::new(());
                            let activation_id = review_id.clone();
                            let activation = cx.observe_window_activation(w, move |view, window, cx| {
                                if !window.is_window_active() {
                                    if let Some(spaces) = view.spaces.as_mut() {
                                        close_guest_review(&mut spaces.recovery, &activation_id);
                                    }
                                    cx.notify();
                                }
                            });
                            spaces.recovery = Some(State::GuestReview { key, records, store, review_id, _activation: activation });
                        },
                        Ok(_) => view.status = "No saved guest draft matches this page and revision. You can separately review earlier drafts for this authenticated page.".into(),
                        Err(GuestFailure::RevokedCleared) => view.status = "Access was denied by the original host; protected drafts for that revoked grant were cleared.".into(),
                        Err(GuestFailure::Unverified) => view.status = "The original guest grant could not be verified for recovery.".into(),
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn review_spaces_recovery(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.recovery_panel_ready() || !w.is_visible() || !w.is_window_active() { return; }
        let Some(spaces) = self.spaces.as_mut() else { return; };
        if spaces.recovery.is_some() || spaces.ui.composing(w, cx) { return; }
        let Some(key) = spaces.ui.draft_recovery_key(cx) else { return; };
        let profile = spaces.actor.profile.clone();
        let mount = spaces.ui.page_search.entity_id();
        let operation = Arc::new(());
        spaces.recovery = Some(State::Working(operation.clone()));
        let requested = key.clone();
        let job = cx.background_executor().spawn(async move {
            let mut store = SpacesDraftRecovery::review(profile.clone())?;
            let records = store.restore(&profile, &requested)?;
            Ok::<_, &'static str>((records, store))
        });
        cx.spawn_in(w, async move |this, cx| {
            let result = job.await;
            let _ = this.update_in(cx, |view, w, cx| {
                let eligible = view.recovery_panel_ready() && w.is_visible() && w.is_window_active();
                let Some(spaces) = view.spaces.as_mut().filter(|s| s.ui.page_search.entity_id() == mount) else { return; };
                if !matches!(spaces.recovery.as_ref(), Some(State::Working(current)) if Arc::ptr_eq(current, &operation)) { return; }
                spaces.recovery = None;
                if !eligible || spaces.ui.draft_recovery_key(cx).as_ref() != Some(&key) {
                    view.status = "The Spaces recovery selection changed. Review the matching page again.".into();
                } else {
                    match result {
                        Ok((records, store)) if !records.is_empty() && records.iter().all(|record| record.key == key) => {
                            spaces.recovery = Some(State::Review { key, records, store, review_id: Arc::new(()) });
                        }
                        Ok(_) => view.status = "No saved private draft matches this page and revision.".into(),
                        Err(_) => view.status = "Private draft recovery could not be verified for this local owner and revision.".into(),
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn apply_spaces_recovery(&mut self, action: Action, expected: &Arc<()>, w: &mut Window, cx: &mut Context<Self>) {
        if !self.recovery_panel_ready() || !w.is_visible() || !w.is_window_active() { return; }
        let Some(spaces) = self.spaces.as_mut() else { return; };
        if spaces.ui.composing(w, cx) || matches!(action, Action::Restore) && spaces.ui.dirty(cx) { return; }
        let Some(State::Review { key, review_id, .. }) = spaces.recovery.as_ref() else { return; };
        if !guest_review_current(expected, review_id) { return; }
        if spaces.ui.draft_recovery_key(cx).as_ref() != Some(key) {
            spaces.recovery = None;
            self.status = "The recovery scope changed. Review the matching owner and revision again.".into();
            cx.notify();
            return;
        }
        let Some(State::Review { key, records, mut store, .. }) = spaces.recovery.take() else { return; };
        let profile = spaces.actor.profile.clone();
        let mount = spaces.ui.page_search.entity_id();
        let operation = Arc::new(());
        spaces.recovery = Some(State::Working(operation.clone()));
        let requested = key.clone();
        let job = cx.background_executor().spawn(async move {
            // Confirm the detached review still refers to the exact slot and current
            // local owner before copy, restore or discard. No network is involved.
            let result = store.restore(&profile, &requested).and_then(|current| {
                if current != records { return Err("The private draft recovery changed."); }
                if matches!(action, Action::Discard) { store.discard_scope(&profile, &requested)?; }
                Ok(records)
            });
            result
        });
        cx.spawn_in(w, async move |this, cx| {
            let result = job.await;
            let _ = this.update_in(cx, |view, w, cx| {
                let eligible = view.recovery_panel_ready() && w.is_visible() && w.is_window_active();
                let Some(spaces) = view.spaces.as_mut().filter(|s| s.ui.page_search.entity_id() == mount) else { return; };
                if !matches!(spaces.recovery.as_ref(), Some(State::Working(current)) if Arc::ptr_eq(current, &operation)) { return; }
                spaces.recovery = None;
                view.status = match result {
                    Ok(_) if matches!(action, Action::Discard) => "The reviewed private draft recovery was removed.".into(),
                    Ok(records) if eligible && spaces.ui.draft_recovery_key(cx).as_ref() == Some(&key) => {
                        match action {
                            Action::Copy => {
                                let text = records.iter().map(|record| match &record.content {
                                    SpacesDraftContent::Note { title, body } => format!("{title}\n\n{body}"),
                                    SpacesDraftContent::Comment { text } => text.clone(),
                                }).collect::<Vec<_>>().join("\n\n");
                                cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(text));
                                "Private recovery copied to the clipboard.".into()
                            }
                            Action::Restore if spaces.ui.restore_checkpointed(&key, &records, w, cx) =>
                                "Private recovery restored as unsent editor text. The local recovery remains available.".into(),
                            _ => "The editor changed. No recovery text was inserted.".into(),
                        }
                    }
                    Ok(_) => "The recovery scope changed. No recovery text was copied or inserted.".into(),
                    Err(_) => "The private recovery changed or could not be verified. Review it again.".into(),
                };
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn apply_guest_spaces_recovery(&mut self, action: Action, expected: &Arc<()>, w: &mut Window, cx: &mut Context<Self>) {
        if !self.recovery_panel_ready() || !w.is_visible() || !w.is_window_active() { return; }
        let Some(spaces) = self.spaces.as_mut() else { return; };
        if spaces.ui.composing(w, cx) || matches!(action, Action::Restore) && spaces.ui.dirty(cx) { return; }
        let Some(State::GuestReview { key, review_id, .. }) = spaces.recovery.as_ref() else { return; };
        if !guest_review_current(expected, review_id) { return; }
        if spaces.ui.guest_draft_recovery_key(cx).as_ref() != Some(key) {
            spaces.recovery = None; self.status = "The guest recovery scope changed.".into(); cx.notify(); return;
        }
        let Some(State::GuestReview { key, records, mut store, .. }) = spaces.recovery.take() else { return; };
        let owner = spaces.actor.owner.clone();
        let mount = spaces.ui.page_search.entity_id();
        let requested = key.clone();
        let operation = Arc::new(());
        spaces.recovery = Some(State::Working(operation.clone()));
        let job = cx.background_executor().spawn(async move {
            let mut slot = try_recovery_owner(&owner).map_err(|_| GuestFailure::Unverified)?;
            let actor = slot.as_mut().ok_or(GuestFailure::Unverified)?;
            let deadline = Instant::now() + Duration::from_secs(15);
            let current = actor.restore_guest_drafts(&mut store, &requested, deadline)
                .map_err(|_| guest_recovery_failure(actor, &mut store, &requested))?;
            if current != records { return Err(GuestFailure::Unverified); }
            if matches!(action, Action::Discard) {
                actor.discard_guest_drafts(&mut store, &requested, deadline)
                    .map_err(|_| guest_recovery_failure(actor, &mut store, &requested))?;
            }
            Ok::<_, GuestFailure>(records)
        });
        cx.spawn_in(w, async move |this, cx| {
            let result = job.await;
            let _ = this.update_in(cx, |view, w, cx| {
                let eligible = view.recovery_panel_ready() && w.is_visible() && w.is_window_active();
                let Some(spaces) = view.spaces.as_mut().filter(|s| s.ui.page_search.entity_id() == mount) else { return; };
                if !matches!(spaces.recovery.as_ref(), Some(State::Working(current)) if Arc::ptr_eq(current, &operation)) { return; }
                spaces.recovery = None;
                view.status = match result {
                    Ok(_) if matches!(action, Action::Discard) => "Reviewed guest recovery discarded.".into(),
                    Ok(records) if eligible && spaces.ui.guest_draft_recovery_key(cx).as_ref() == Some(&key) => match action {
                        Action::Copy => {
                            let text = records.iter().map(|record| match &record.content {
                                SpacesDraftContent::Note { title, body } => format!("{title}\n\n{body}"),
                                SpacesDraftContent::Comment { text } => text.clone(),
                            }).collect::<Vec<_>>().join("\n\n");
                            cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(text));
                            "Guest recovery copied to the clipboard.".into()
                        }
                        Action::Restore if spaces.ui.restore_checkpointed(&key, &records, w, cx) =>
                            "Guest recovery restored as unsent editor text. Nothing was sent.".into(),
                        _ => "The editor changed. No recovery text was inserted.".into(),
                    },
                    Ok(_) => "The guest recovery scope changed. No text was copied or inserted.".into(),
                    Err(GuestFailure::RevokedCleared) => "Access was denied by the original host; protected drafts for that revoked grant were cleared.".into(),
                    Err(GuestFailure::Unverified) => "The original guest grant or private recovery could not be verified.".into(),
                };
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    pub(super) fn spaces_recovery_controls(&self, mut panel: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        let Some(spaces) = &self.spaces else { return panel; };
        match spaces.recovery.as_ref() {
            Some(State::Busy | State::Working(_) | State::GuestEarlierBusy { .. }) => panel.child(div().id("ordinary.spaces.recovery.busy").role(Role::Status).child("Checking private local draft recovery…")),
            Some(State::GuestEarlier {key,rows,offset,total,review_id,..}) => {
                if !self.recovery_panel_ready() || spaces.ui.guest_draft_recovery_key(cx).as_ref()!=Some(key) || !earlier_guest_page_valid(key,rows,*offset,*total) {
                    return panel.child("The guest recovery scope changed. Close this review.")
                        .child(Button::new("ordinary.spaces.guest-earlier.stale").label("Close review")
                            .on_activate(false,cx.listener({let expected=review_id.clone(); move |this,_,_,cx| {
                                if let Some(s)=this.spaces.as_mut() {
                                    if matches!(s.recovery.as_ref(),Some(State::GuestEarlier {review_id,..}) if Arc::ptr_eq(review_id,&expected)) {s.recovery=None;}
                                } cx.notify();
                            }})));
                }
                panel=panel.child("Earlier protected guest drafts for this authenticated page. Only counts and revision numbers are shown. Copying requires a fresh check and never restores or sends text.");
                if rows.is_empty() {panel=panel.child(if *offset==0 {"No earlier protected drafts were found for this page."} else {"No drafts remain on this review page. Go back to refresh the list."});}
                else {panel=panel.child(format!("Showing {}–{} of {total}. Review is refreshed on each page.",offset+1,offset+rows.len()));}
                for (index,(revision,notes,comments,_)) in rows.iter().enumerate() {
                    let id=review_id.clone();
                    panel=panel.child(div().child(format!("Page revision {revision} · {notes} note drafts · {comments} comment drafts"))
                        .child(Button::new(("ordinary.spaces.guest-earlier.copy",index)).label("Copy this earlier draft")
                            .on_activate(false,cx.listener(move |this,_,w,cx|this.copy_earlier_guest_recovery(&id,index,w,cx)))));
                }
                let previous=review_id.clone(); let next=review_id.clone();
                let previous_offset=offset.saturating_sub(2); let next_offset=offset.saturating_add(2);
                panel=panel.child(Button::new("ordinary.spaces.guest-earlier.previous").label("Previous drafts")
                    .on_activate(*offset==0,cx.listener(move |this,_,w,cx|this.review_earlier_guest_page(previous_offset,Some(&previous),w,cx))))
                    .child(Button::new("ordinary.spaces.guest-earlier.next").label("Next drafts")
                    .on_activate(next_offset>=*total,cx.listener(move |this,_,w,cx|this.review_earlier_guest_page(next_offset,Some(&next),w,cx))));
                panel.child(Button::new("ordinary.spaces.guest-earlier.close").label("Close earlier drafts")
                    .on_activate(false,cx.listener({let expected=review_id.clone(); move |this,_,_,cx| {
                                if let Some(s)=this.spaces.as_mut() {
                                    if matches!(s.recovery.as_ref(),Some(State::GuestEarlier {review_id,..}) if Arc::ptr_eq(review_id,&expected)) {s.recovery=None;}
                                } cx.notify();
                            }})))
            },
            Some(State::Inventory(review)) => self.spaces_inventory_controls(panel, review, cx),
            Some(State::GuestCleanup { counts, review_id, .. }) => {
                let (notes, comments) = *counts;
                let review_id = review_id.clone();
                panel = panel.child(div().id("ordinary.spaces.guest-cleanup.review").role(Role::Group)
                    .child(format!("This profile has {notes} protected guest note drafts and {comments} protected guest comment drafts."))
                    .child("Confirming permanently removes every protected guest draft in this profile, including recoverable ones. Local-owner drafts are kept. No draft text is shown."));
                panel.child(Button::new("ordinary.spaces.guest-cleanup.confirm").label("Permanently remove all protected guest drafts")
                    .on_activate(!self.recovery_panel_ready() || counts == &(0, 0),
                        cx.listener(move |this, _, w, cx| this.discard_reviewed_guest_cleanup(&review_id, w, cx))))
                    .child(Button::new("ordinary.spaces.guest-cleanup.cancel").label("Keep guest drafts")
                        .on_activate(false, cx.listener(|this, _, _, cx| {
                            if let Some(spaces) = &mut this.spaces {
                                if matches!(spaces.recovery.as_ref(), Some(State::GuestCleanup { .. })) { spaces.recovery = None; }
                            }
                            cx.notify();
                        })))
            }
            Some(State::GuestReplace { records, review_id, .. }) => {
                let disabled = !self.recovery_panel_ready() || spaces.ui.guest_draft_checkpoint(cx) != *records;
                if disabled {
                    let expected = review_id.clone();
                    return panel.child("The guest draft or page changed. Close this review and review again.")
                        .child(Button::new("ordinary.spaces.guest-replace.close-stale").label("Close review")
                            .on_activate(false, cx.listener(move |this, _, _, cx| {
                                if let Some(spaces) = &mut this.spaces {
                                    if matches!(spaces.recovery.as_ref(), Some(State::GuestReplace { review_id, .. })
                                        if Arc::ptr_eq(review_id, &expected)) { spaces.recovery = None; }
                                }
                                cx.notify();
                            })));
                }
                let review_id = review_id.clone();
                let cancel_id = review_id.clone();
                panel = panel.child("Replace the protected guest draft for this exact page and draft type with the current editor snapshot. The previous protected text will be removed. To inspect it first, cancel and choose Review saved guest draft.");
                for record in records {
                    let preview = match &record.content {
                        SpacesDraftContent::Note { title, body } => format!("Note: {title}\n{body}"),
                        SpacesDraftContent::Comment { text } => format!("Comment: {text}"),
                    };
                    let mut excerpt: String = preview.chars().take(400).collect();
                    if preview.chars().count() > 400 { excerpt.push_str("…"); }
                    panel = panel.child(excerpt);
                }
                panel.child(Button::new("ordinary.spaces.guest-replace.confirm").label("Replace protected guest draft")
                    .on_activate(disabled, cx.listener(move |this, _, w, cx| this.confirm_guest_replacement(&review_id, w, cx))))
                    .child(Button::new("ordinary.spaces.guest-replace.cancel").label("Keep protected guest draft")
                        .on_activate(false, cx.listener(move |this, _, _, cx| {
                            if let Some(spaces) = &mut this.spaces {
                                if matches!(spaces.recovery.as_ref(), Some(State::GuestReplace { review_id, .. })
                                    if Arc::ptr_eq(review_id, &cancel_id)) { spaces.recovery = None; }
                            }
                            cx.notify();
                        })))
            }
            Some(State::GuestReview { key, records, review_id, .. }) => {
                let review_id = review_id.clone();
                let disabled = !self.recovery_panel_ready() || spaces.ui.guest_draft_recovery_key(cx).as_ref() != Some(key);
                if disabled {
                    return panel.child("The guest recovery scope changed. Close this review and open the matching page again.")
                        .child(Button::new("ordinary.spaces.guest-recovery.close-stale").label("Close review")
                            .on_activate(false, cx.listener(move |this, _, _, cx| {
                                if let Some(spaces) = &mut this.spaces {
                                    close_guest_review(&mut spaces.recovery, &review_id);
                                }
                                cx.notify();
                            })));
                }
                let has_edits = spaces.ui.dirty(cx);
                panel = panel.child("Review private guest draft for this authenticated membership and revision. Restoring does not send or save anything.");
                for record in records {
                    let preview = match &record.content {
                        SpacesDraftContent::Note { title, body } => format!("Note: {title}\n{body}"),
                        SpacesDraftContent::Comment { text } => format!("Comment: {text}"),
                    };
                    let mut excerpt: String = preview.chars().take(400).collect();
                    if preview.chars().count() > 400 { excerpt.push_str("…"); }
                    panel = panel.child(excerpt);
                }
                let copy_id = review_id.clone();
                let restore_id = review_id.clone();
                let discard_id = review_id.clone();
                panel.child(Button::new("ordinary.spaces.guest-recovery.copy").label("Copy reviewed guest draft")
                    .on_activate(disabled, cx.listener(move |this, _, w, cx| this.apply_guest_spaces_recovery(Action::Copy, &copy_id, w, cx))))
                    .child(Button::new("ordinary.spaces.guest-recovery.restore").label("Restore to editor")
                        .on_activate(disabled || has_edits, cx.listener(move |this, _, w, cx| this.apply_guest_spaces_recovery(Action::Restore, &restore_id, w, cx))))
                    .child(Button::new("ordinary.spaces.guest-recovery.discard").label("Discard reviewed guest recovery")
                        .on_activate(disabled, cx.listener(move |this, _, w, cx| this.apply_guest_spaces_recovery(Action::Discard, &discard_id, w, cx))))
                    .child(Button::new("ordinary.spaces.guest-recovery.cancel").label("Keep recovery and return")
                        .on_activate(false, cx.listener(move |this, _, _, cx| {
                            if let Some(spaces) = &mut this.spaces {
                                close_guest_review(&mut spaces.recovery, &review_id);
                            }
                            cx.notify();
                        })))
            }
            Some(State::Review { key, records, review_id, .. }) => {
                let disabled = !self.recovery_panel_ready() || spaces.ui.draft_recovery_key(cx).as_ref() != Some(key);
                let has_edits = spaces.ui.dirty(cx);
                panel = panel.child("Review private Spaces recovery for this owner and page revision. Restoring fills the local editor; it does not save a page or post a comment.");
                if has_edits {
                    panel = panel.child("The editor already contains unsent edits. Copy this recovery for comparison or keep it. Restore is available when the editor has no unsent edits.");
                }
                for record in records {
                    let preview = match &record.content {
                        SpacesDraftContent::Note { title, body } => format!("Note: {title}\n{body}"),
                        SpacesDraftContent::Comment { text } => format!("Comment: {text}"),
                    };
                    let mut excerpt: String = preview.chars().take(400).collect();
                    if preview.chars().count() > 400 { excerpt.push_str("…"); }
                    panel = panel.child(excerpt);
                }
                let copy_id = review_id.clone();
                let restore_id = review_id.clone();
                let discard_id = review_id.clone();
                let cancel_id = review_id.clone();
                panel.child(Button::new("ordinary.spaces.recovery.copy").label("Copy reviewed private draft")
                    .on_activate(disabled, cx.listener(move |this, _, w, cx| this.apply_spaces_recovery(Action::Copy, &copy_id, w, cx))))
                    .child(Button::new("ordinary.spaces.recovery.restore").label("Restore to editor")
                        .on_activate(disabled || has_edits, cx.listener(move |this, _, w, cx| this.apply_spaces_recovery(Action::Restore, &restore_id, w, cx))))
                    .child(Button::new("ordinary.spaces.recovery.discard").label("Discard this reviewed recovery")
                        .on_activate(disabled, cx.listener(move |this, _, w, cx| this.apply_spaces_recovery(Action::Discard, &discard_id, w, cx))))
                    .child(Button::new("ordinary.spaces.recovery.cancel").label("Keep recovery and return")
                        .on_activate(false, cx.listener(move |this, _, _, cx| {
                            if let Some(spaces) = &mut this.spaces {
                                if matches!(spaces.recovery.as_ref(), Some(State::Review { review_id, .. }) if guest_review_current(&cancel_id, review_id)) { spaces.recovery = None; }
                            }
                            cx.notify();
                        })))
            }
            None => {
                let disabled = !self.recovery_panel_ready() || spaces.ui.busy();
                if spaces.ui.can_checkpoint_drafts(cx) {
                    panel = panel.child(Button::new("ordinary.spaces.recovery.checkpoint").label("Save eligible parked drafts privately")
                        .on_activate(disabled, cx.listener(|this, _, w, cx| this.checkpoint_parked_spaces(w, cx))));
                }
                if !spaces.ui.guest_draft_checkpoint(cx).is_empty() {
                    panel = panel.child("The current guest draft is saved privately only by your request. Recovery requires the original authenticated membership.")
                        .child(Button::new("ordinary.spaces.guest-recovery.checkpoint").label("Save current guest draft privately")
                            .on_activate(disabled, cx.listener(|this, _, w, cx| this.checkpoint_guest_spaces(w, cx))))
                        .child(Button::new("ordinary.spaces.guest-replace.review").label("Review replacing protected guest draft")
                            .on_activate(disabled, cx.listener(|this, _, w, cx| this.review_guest_replacement(w, cx))));
                }
                if spaces.ui.guest_draft_recovery_key(cx).is_some() {
                    panel = panel.child(guest_older_recovery_notice())
                        .child(Button::new("ordinary.spaces.guest-recovery.review").label("Review saved guest draft")
                        .on_activate(disabled, cx.listener(|this, _, w, cx| this.review_guest_spaces_recovery(w, cx))))
                        .child(Button::new("ordinary.spaces.guest-earlier.review").label("Review earlier guest drafts")
                        .on_activate(disabled,cx.listener(|this,_,w,cx|this.review_earlier_guest_recovery(w,cx))));
                }
                panel = panel.child(Button::new("ordinary.spaces.guest-cleanup.review-button").label("Review removal of all protected guest drafts")
                    .on_activate(disabled, cx.listener(|this, _, w, cx| this.review_guest_cleanup(w, cx))));
                panel = panel.child(Button::new("ordinary.spaces.recovery.inventory").label("Review protected draft inventory")
                    .on_activate(disabled, cx.listener(|this, _, w, cx| this.review_draft_inventory(w, cx))));
                if spaces.ui.draft_recovery_key(cx).is_some() {
                    panel = panel.child(Button::new("ordinary.spaces.recovery.review").label("Review saved private draft")
                        .on_activate(disabled, cx.listener(|this, _, w, cx| this.review_spaces_recovery(w, cx))));
                }
                panel
            }
        }
    }
}
