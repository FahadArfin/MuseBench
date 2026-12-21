//! Explicit detached local content export. The existing native Spaces owner
//! captures eligible rooms and checks the same reviewed bytes again immediately
//! before writing to a new, Windows-granted JSON file.
use super::*;
use crate::platform_runtime::{NativeModalUi, PlatformRuntime, RuntimeReply};
use musebench_platform::{
    ordinary_profile::SpacesRequestError,
    services::{FileFilter, FilePurpose, PlatformError, PlatformOutcome, PlatformRequest},
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{fs::File, sync::atomic::AtomicU64};

type Operation = Arc<AtomicBool>;

pub(super) struct State {
    operation: Operation,
    phase: Phase,
}
enum Phase {
    Preparing,
    Review(Review),
    Saving,
    ImportPicking,
    ImportReview(ImportReview),
    ImportApplying,
}
impl State {
    pub(super) fn busy(&self) -> bool {
        matches!(self.phase, Phase::Preparing | Phase::Saving | Phase::ImportPicking | Phase::ImportApplying)
    }
    pub(super) fn private_preview(&self) -> bool {
        matches!(self.phase, Phase::ImportReview(_))
    }
    fn operation(&self) -> &Operation {
        &self.operation
    }
}
impl Drop for State {
    fn drop(&mut self) { self.operation.store(false,Ordering::Release); }
}

pub(super) struct Review {
    binding: Value,
    digest: String,
    summary: String,
    bytes: usize,
    expires: Instant,
}

struct Pending<'a>(&'a AtomicBool);
impl Drop for Pending<'_> {
    fn drop(&mut self) { self.0.store(false, Ordering::Release); }
}

impl LocalSpaces {
    fn archive_capture(&self, deadline: Instant) -> Result<(String, String, usize), SpacesRequestError> {
        if self.pending.swap(true, Ordering::AcqRel) { return Err(SpacesRequestError::Rejected); }
        let _pending = Pending(&self.pending);
        let owner = spaces_lock_before(&self.owner, deadline).ok_or(SpacesRequestError::Stale)?;
        // Use the existing loaded owner, never create or select a room here.
        let (digest, summary, bytes) = owner.as_ref().ok_or(SpacesRequestError::Stale)?
            .archive_owned_content(deadline)?;
        let bytes = zeroize::Zeroizing::new(bytes);
        Ok((digest, summary, bytes.len()))
    }

    fn archive_write(
        &self, review: &Review, file: &mut File, current: impl Fn() -> bool,
    ) -> Result<usize, SpacesRequestError> {
        if !current() || Instant::now() >= review.expires
            || self.pending.swap(true, Ordering::AcqRel) {
            return Err(SpacesRequestError::Rejected);
        }
        let _pending = Pending(&self.pending);
        let deadline = review.expires.min(Instant::now() + Duration::from_secs(30));
        let owner = spaces_lock_before(&self.owner, deadline).ok_or(SpacesRequestError::Stale)?;
        owner.as_ref().ok_or(SpacesRequestError::Stale)?.write_owned_content_archive(
            &review.digest, &review.summary, review.bytes, file,
            || current() && Instant::now() < review.expires,
            deadline,
        )
    }
}

impl OrdinaryStartupView {
    fn archive_context(&self, cx: &App) -> Option<(LocalSpaces, Value)> {
        if self.section != Section::Spaces || self.closing || self.opening || self.has_full_view() {
            return None;
        }
        let spaces = self.spaces.as_ref().filter(|s| !s.released)?;
        if !Arc::ptr_eq(&spaces.actor.profile, &self.saved.profile) { return None; }
        Some((spaces.actor.clone(), spaces.ui.owned_archive_binding(cx)?))
    }

    fn archive_current(
        &self, actor: &LocalSpaces, binding: &Value, operation: &Operation, cx: &App,
    ) -> bool {
        operation.load(Ordering::Acquire) && self.spaces.as_ref().and_then(|s| s.archive.as_ref())
            .is_some_and(|state| Arc::ptr_eq(state.operation(), operation))
            && self.archive_context(cx).is_some_and(|(now, selected)| {
                Arc::ptr_eq(&now.profile, &actor.profile) && Arc::ptr_eq(&now.owner, &actor.owner)
                    && &selected == binding
            })
    }

    pub(super) fn spaces_archive_button(
        &self, panel: Stateful<Div>, cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let panel = self.spaces_import_button(panel, cx);
        if self.archive_context(cx).is_none() { return panel; }
        panel.child(Button::new("ordinary.spaces.archive.review")
            .label("Review detached local Spaces archive…")
            .on_activate(self.busy(), cx.listener(|v, _, w, cx| v.review_spaces_archive(w, cx))))
    }

    fn review_spaces_archive(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !w.is_visible() || !w.is_window_active() || self.busy() || self.spaces.as_ref().is_some_and(|s| s.archive.is_some()) { return; }
        let Some((actor, binding)) = self.archive_context(cx) else { return; };
        let Some(spaces) = self.spaces.as_mut() else { return; };
        if spaces.ui.composing(w, cx) { return; }
        let operation = Arc::new(AtomicBool::new(true));
        spaces.archive = Some(State{operation:operation.clone(),phase:Phase::Preparing});
        let source = actor.clone();
        let job = cx.background_executor().spawn(async move {
            source.archive_capture(Instant::now() + Duration::from_secs(30))
        });
        cx.spawn_in(w, async move |this, cx| {
            let result = job.await;
            let _ = this.update_in(cx, |v,w,cx| {
                let current = w.is_visible() && v.archive_current(&actor, &binding, &operation, cx);
                let Some(spaces) = v.spaces.as_mut() else { return; };
                if !spaces.archive.as_ref().is_some_and(|state|matches!(state.phase,Phase::Preparing)
                    && Arc::ptr_eq(state.operation(),&operation)) {
                    return;
                }
                if !current {
                    spaces.archive=None;
                    v.status = "The local Spaces selection changed. Start a new archive review.".into();
                } else {
                    match result {
                        Ok((digest, summary, bytes)) => {
                            if let Some(state)=&mut spaces.archive {
                                state.phase=Phase::Review(Review{binding,digest,summary,bytes,
                                    expires:Instant::now()+Duration::from_secs(300)});
                            }
                        }
                        Err(_) => {
                            spaces.archive=None;
                            v.status = "The locally owned Spaces content could not be verified within archive limits.".into();
                        }
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn save_spaces_archive(&mut self, token: Operation, w: &mut Window, cx: &mut Context<Self>) {
        if !w.is_visible() || !w.is_window_active() || !token.load(Ordering::Acquire) || self.busy() { return; }
        let Some((actor, binding)) = self.archive_context(cx) else { return; };
        let Some(spaces) = self.spaces.as_mut() else { return; };
        if spaces.ui.composing(w, cx)
            || !spaces.archive.as_ref().is_some_and(|state|matches!(state.phase,Phase::Review(_))
                && Arc::ptr_eq(state.operation(),&token)) {
            return;
        }
        let Some(state)=spaces.archive.as_mut() else{return};
        let Phase::Review(review)=&state.phase else{return};
        if review.binding != binding || Instant::now() >= review.expires {
            spaces.archive=None;
            self.status = "The archive review changed or expired. Review it again before saving.".into();
            cx.notify();
            return;
        }
        let hwnd = match w.window_handle().map(|h| h.as_raw()) {
            Ok(RawWindowHandle::Win32(h)) => h.hwnd.get() as usize,
            _ => {
                self.status = "The Windows save dialog is unavailable.".into();
                cx.notify();
                return;
            }
        };
        let Phase::Review(review)=std::mem::replace(&mut state.phase,Phase::Saving) else{return};
        let source = actor.clone();
        let expires = review.expires;
        let cutoff = expires.min(Instant::now() + Duration::from_secs(30));
        let job = cx.background_executor().spawn(async move { source.archive_capture(cutoff) });
        cx.spawn_in(w, async move |this, cx| {
            let finish = |notice: &str, this: &WeakEntity<Self>, cx: &mut AsyncWindowContext| {
                let _ = this.update(cx, |v, cx| {
                    if let Some(spaces) = v.spaces.as_mut().filter(|s| {
                        s.archive.as_ref().is_some_and(|state|matches!(state.phase,Phase::Saving)
                            && Arc::ptr_eq(state.operation(),&token))
                    }) {
                        spaces.archive = None;
                        v.status = notice.to_owned();
                        cx.notify();
                    }
                });
            };
            let current = |this: &WeakEntity<Self>, cx: &mut AsyncWindowContext| {
                let valid=token.load(Ordering::Acquire) && Instant::now()<expires && this.update_in(cx,|v,w,cx| {
                    // The owner's modal legitimately has foreground. Require
                    // visibility and identity, not parent keyboard focus.
                    w.is_visible() && v.archive_current(&actor,&binding,&token,cx)
                }).unwrap_or(false);
                if !valid {token.store(false,Ordering::Release);}
                valid
            };
            let Ok((digest, summary, bytes)) = job.await else {
                finish("The saved Spaces content could not be verified. Review again.", &this, cx);
                return;
            };
            if digest != review.digest || summary != review.summary || bytes != review.bytes
                || !current(&this, cx) {
                finish("The reviewed Spaces content or access changed. Review again.", &this, cx);
                return;
            }

            static NEXT: AtomicU64 = AtomicU64::new(1);
            let serial = NEXT.fetch_add(1, Ordering::Relaxed);
            let Ok(mut runtime) = PlatformRuntime::new(hwnd, serial, format!("spaces-content-export-{serial}")) else {
                finish("The Windows save dialog is unavailable.", &this, cx);
                return;
            };
            let request = PlatformRequest::PickSave {
                purpose: FilePurpose::SpacesContentExport,
                suggested_name: "MuseBench-spaces-content.json".into(),
                filters: vec![FileFilter {
                    name: "Detached Spaces content (JSON)".into(), extensions: vec!["json".into()],
                }],
            };
            let opened = this.update_in(cx, |v,w,cx| {
                if !w.is_visible() || !w.is_window_active() || Instant::now()>=expires
                    || !v.archive_current(&actor,&binding,&token,cx) {return Err(PlatformError::Denied);}
                NativeModalUi::begin(&mut runtime,request,1,w,cx,None)
            });
            let Ok(Ok(modal)) = opened else {
                runtime.revoke();
                finish("The Windows save dialog could not open.", &this, cx);
                return;
            };
            let (accepted, reply) = loop {
                let valid = current(&this, cx);
                if !valid { let _ = runtime.set_document_epoch(2); }
                match modal.request.reply.poll() {
                    Ok(None) => cx.background_executor().timer(Duration::from_millis(40)).await,
                    r => break (valid, r),
                }
            };
            let accepted=accepted && current(&this,cx);
            let restored = this.update_in(cx, |v,w,cx| {
                let valid=accepted && w.is_visible() && Instant::now()<expires
                    && v.archive_current(&actor,&binding,&token,cx);
                modal.finish(&mut runtime, if valid { 1 } else { 2 }, w, cx)
            }).is_ok_and(|r| r.is_ok_and(|m| m.current));
            let result = async {
                if !accepted || !restored || !current(&this, cx) { return Err("Detached archive export cancelled."); }
                let Ok(Some(PlatformOutcome::Completed(RuntimeReply::FileGrant(grant)))) = reply else {
                    return Err("Detached archive export cancelled.");
                };
                let pending = runtime.consume_spaces_content_export(grant.clone())
                    .map_err(|_| "Choose an available new JSON destination.")?;
                let mut cancelled=false;
                let mut file = loop {
                    if !cancelled && !current(&this,cx) {
                        cancelled=true;
                        let _=runtime.set_document_epoch(2);
                    }
                    match pending.poll() {
                        Ok(None) => cx.background_executor().timer(Duration::from_millis(30)).await,
                        Ok(Some(Ok(file))) if !cancelled => break file,
                        _ if cancelled => return Err("Detached archive export cancelled. A new empty destination may remain."),
                        _ => return Err("The archive destination is unavailable. A new empty destination may remain."),
                    }
                };
                if !grant.is_current() || !current(&this, cx) {
                    let _=runtime.set_document_epoch(2);
                    return Err("The reviewed export or save destination changed. A new empty destination may remain.");
                }
                let source = actor.clone();
                let writing_token=token.clone();
                let writing=cx.background_executor().spawn(async move {
                    source.archive_write(&review,&mut file,||writing_token.load(Ordering::Acquire)&&grant.is_current())
                });
                let mut writing=std::pin::pin!(writing);
                let result=loop {
                    if !cancelled && !current(&this,cx) {
                        cancelled=true;
                        let _=runtime.set_document_epoch(2);
                    }
                    use std::{future::Future,task::Poll};
                    let mut timer=std::pin::pin!(cx.background_executor().timer(Duration::from_millis(30)));
                    if let Some(result)=std::future::poll_fn(|context| {
                        if let Poll::Ready(result)=writing.as_mut().poll(context){return Poll::Ready(Some(result));}
                        if timer.as_mut().poll(context).is_ready(){return Poll::Ready(None);}
                        Poll::Pending
                    }).await {break result;}
                };
                if cancelled || !current(&this,cx) {
                    let _=runtime.set_document_epoch(2);
                    return Err(if matches!(result,Ok(_) | Err(SpacesRequestError::UnknownOutcome)) {
                        "The export context changed during the write. Check the chosen destination before trying again."
                    } else {"Detached archive export cancelled. A new empty destination may remain."});
                }
                match result {
                    Ok(bytes) => Ok(format!("Saved {bytes} bytes of detached local Spaces content.")),
                    Err(SpacesRequestError::UnknownOutcome) =>
                        Err("The archive write could not be confirmed. Check the chosen destination before trying again."),
                    Err(_) => Err("The saved content, ownership or destination changed. Review again. A new empty destination may remain."),
                }
            }.await;
            runtime.revoke();
            while matches!(runtime.poll_closed(), Ok(false)) {
                cx.background_executor().timer(Duration::from_millis(35)).await;
            }
            match result {
                Ok(notice) => finish(&notice, &this, cx),
                Err(notice) => finish(notice, &this, cx),
            }
        }).detach();
        cx.notify();
    }

    pub(super) fn spaces_archive_controls(&self, mut panel: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        let Some(state) = self.spaces.as_ref().and_then(|s| s.archive.as_ref()) else { return panel; };
        if matches!(state.phase, Phase::ImportPicking | Phase::ImportReview(_) | Phase::ImportApplying) {
            return self.spaces_import_controls(panel, state, cx);
        }
        panel = panel.child(div().id("ordinary.spaces.archive.heading").role(Role::Heading)
            .child("Detached local Spaces content"));
        let Phase::Review(review) = &state.phase else {
            return panel.child(div().id("ordinary.spaces.archive.status").role(Role::Status).child(
                if matches!(state.phase,Phase::Preparing) {
                    "Checking locally owned rooms and retained content…"
                } else { "Saving the reviewed archive…" }
            ));
        };
        let token = state.operation().clone();
        let discard=token.clone();
        let can_save = self.archive_context(cx).is_some_and(|(_, binding)| binding == review.binding)
            && Instant::now() < review.expires;
        if !can_save {
            panel = panel.child(div().id("ordinary.spaces.archive.stale").role(Role::Status)
                .child("This archive review expired or its source selection changed. Discard it and review the current content again."));
        }
        panel.child(div().id("ordinary.spaces.archive.summary").role(Role::Label).child(review.summary.clone()))
            .child(format!("{} bytes · SHA-256 {}", review.bytes, review.digest))
            .child("Exports all eligible locally hosted rooms that you own, including saved pages, retained revisions, comments and supported shared artifacts. Historical author display names and content identifiers are included. The JSON is unencrypted.")
            .child("This detached file contains content for local inspection. Guest rooms, member identities, invitations, connection credentials, provider jobs, unsent and protected drafts, and sharing authority are excluded.")
            .child("The review counts saved local connections that do not qualify for the current host and owner grant; guest and remote room counts are not included. Rows rejected by archive validation stop the archive; none are silently skipped. Save requires a new file. If the room or grant changes, review again before saving.")
            .child(Button::new("ordinary.spaces.archive.save").label("Save reviewed JSON…")
                .on_activate(self.busy() || !can_save, cx.listener(move |v, _, w, cx| v.save_spaces_archive(token.clone(), w, cx))))
            .child(Button::new("ordinary.spaces.archive.discard").label("Discard archive review")
                .on_activate(self.busy(), cx.listener(move|v, _, _, cx| {
                    if let Some(spaces) = v.spaces.as_mut() {
                        if spaces.archive.as_ref().is_some_and(|state|matches!(state.phase,Phase::Review(_))
                            && Arc::ptr_eq(state.operation(),&discard)) { spaces.archive = None; }
                    }
                    cx.notify();
                })))
    }
}

include!("ordinary_startup_spaces_archive_import.rs");
// Wait only on the background executor. A deadline bounds mutex contention;
// it cannot interrupt an OS operation already holding the mutex.
fn spaces_lock_before<T>(lock: &std::sync::Mutex<T>, deadline: Instant) -> Option<std::sync::MutexGuard<'_, T>> {
    loop {
        let now = Instant::now();
        if now >= deadline { return None; }
        match lock.try_lock() {
            Ok(guard) => return Some(guard),
            Err(std::sync::TryLockError::Poisoned(_)) => return None,
            Err(std::sync::TryLockError::WouldBlock) => {
                std::thread::sleep((deadline - now).min(std::time::Duration::from_millis(10)));
            }
        }
    }
}

#[cfg(test)]
mod spaces_lock_tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn spaces_lock_refuses_expired_or_contended_deadline() {
        let lock = std::sync::Mutex::new(7);
        assert!(spaces_lock_before(&lock, Instant::now()).is_none());
        let held = lock.lock().unwrap();
        assert!(spaces_lock_before(&lock, Instant::now() + std::time::Duration::from_millis(1)).is_none());
        drop(held);
        assert_eq!(*spaces_lock_before(&lock, Instant::now() + std::time::Duration::from_secs(1)).unwrap(), 7);
    }
}
