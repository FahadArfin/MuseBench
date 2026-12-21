// The plain field editor owns one encrypted checkpoint independently of
// the rich block editor. Restore/dismiss are explicit and text-only.
use super::*;
use musebench_platform::ordinary_profile::WorkPlainRecovery;
use std::sync::{TryLockError, atomic::{AtomicU64, Ordering}};

type Ticket = Option<Arc<Mutex<WorkPlainRecovery>>>;
const INTERVAL: std::time::Duration = std::time::Duration::from_millis(650);
const BUSY_RETRIES: usize = 8;
const BUSY: &str = "Local recovery is unavailable. Close other recovery sessions and try again.";
const UNAVAILABLE: &str = "Recovery is unavailable. Save the field before closing.";
const READY: &str = "Local text recovery is ready. Save to create a revision.";
const PENDING: &str = "Changes pending local recovery…";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Choice { Check, CopyEarlier, CopyCurrent, KeepRecovery, Restore, Dismiss, Offline, Leave, Retry, Discard }
#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase { Checking, Failed, Matching, Other, Editing }

pub(super) struct Recovery {
    key: Option<String>,
    phase: Phase,
    pub(super) status: &'static str,
    ticket: Ticket,
    timer: Option<Task<()>>,
    sequence: Arc<AtomicU64>,
    dirty: bool,
    paused: bool,
}
impl Recovery {
    pub(super) fn new(key: Option<String>) -> Self {
        Self {
            phase:if key.is_some(){Phase::Checking}else{Phase::Editing},
            status:if key.is_some(){""}else{"This field does not have a local recovery checkpoint. Save before closing."},
            key,ticket:None,timer:None,sequence:Arc::new(AtomicU64::new(0)),dirty:false,paused:false,
        }
    }
    pub(super) fn editing(&self) -> bool { self.phase == Phase::Editing }
    pub(super) fn needs_check(&self) -> bool { self.phase == Phase::Checking }
    pub(super) fn stop(&mut self) -> Ticket {
        self.timer = None;
        self.sequence.fetch_add(1,Ordering::SeqCst);
        self.dirty=false;
        self.ticket.clone()
    }
}
impl Drop for Recovery {
    fn drop(&mut self) { self.stop(); }
}

// Recovery I/O runs on the background executor. Avoid waiting indefinitely for
// a competing ticket holder while also holding the library owner lock.
fn recovery_lock<T>(lock: &Mutex<T>) -> Result<std::sync::MutexGuard<'_, T>, &'static str> {
    lock.try_lock().map_err(|error| match error {
        TryLockError::WouldBlock => BUSY,
        TryLockError::Poisoned(_) => UNAVAILABLE,
    })
}

pub(super) fn checkpoint(ticket:&Ticket, library:&OrdinaryWorkLibrary, text:&str) -> Result<bool,&'static str> {
    ticket.as_ref().map_or(Ok(false), |session| {
        recovery_lock(session)?.checkpoint(library,text)
    })
}
pub(super) fn clear(ticket:&Ticket, library:&OrdinaryWorkLibrary) -> Result<(),&'static str> {
    ticket.as_ref().map_or(Ok(()), |session| recovery_lock(session)?.clear(library))
}

fn checkpoint_failure(result:Option<Result<bool,&'static str>>) -> Option<&'static str> {
    match result { None => Some("No encrypted recovery checkpoint is available."),
        Some(Err(reason)) => Some(reason), Some(Ok(_)) => None }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn failed_save_checkpoint_reports_missing_or_failed_recovery() {
    assert!(checkpoint_failure(None).is_some());
    assert_eq!(checkpoint_failure(Some(Err("unavailable"))),Some("unavailable"));
    assert_eq!(checkpoint_failure(Some(Ok(true))),None);
    assert_eq!(checkpoint_failure(Some(Ok(false))),None);
}

impl Edit {
    pub(super) fn retry_failed_checkpoint(&mut self, result:Option<Result<bool,&'static str>>,
        allowed:bool, window:&mut Window, cx:&mut Context<OrdinaryStartupView>) -> Option<&'static str> {
        let Some(reason)=checkpoint_failure(result) else {
            self.recovery.status=if matches!(result,Some(Ok(true))) {
                "Encrypted text recovery updated. Save to create a revision."
            } else { READY };
            return None;
        };
        if allowed && self.recovery.ticket.is_some() && self.recovery.editing() && !self.recovery.paused {
            self.schedule_plain_recovery(window,cx);
        } else {
            self.recovery.status="The latest encrypted recovery could not be confirmed. Copy the draft before closing.";
        }
        Some(reason)
    }
    pub(super) fn schedule_plain_recovery(&mut self, window:&mut Window, cx:&mut Context<OrdinaryStartupView>) {
        let Some(ticket) = self.recovery.ticket.clone() else {return;};
        if !self.recovery.editing() || self.recovery.paused { return; }
        self.recovery.dirty=true;
        if self.recovery.timer.is_some() { return; }
        let token=self.token.clone();
        let sequence=self.recovery.sequence.clone();
        let version=sequence.load(Ordering::SeqCst);
        self.recovery.status=PENDING;
        self.recovery.timer=Some(cx.spawn_in(window,async move |view,cx| {
            let mut retries=0;
            loop {
                cx.background_executor().timer(INTERVAL).await;
                let Ok(Some(capture))=view.update_in(cx,|v,window,cx| {
                    if sequence.load(Ordering::SeqCst)!=version {return None;}
                    let edit=v.work.edit.as_mut().filter(|e|Arc::ptr_eq(&e.token,&token))?;
                    if v.work.fenced {return Some(Err(UNAVAILABLE));}
                    if v.work.busy || edit.input.composing(window,cx) {return Some(Err(BUSY));}
                    edit.recovery.dirty=false;
                    Some(Ok((v.work.owner.clone(),edit.input.value(cx))))
                }) else {return;};
                let result=match capture {
                    Ok((owner,text))=>{
                        let current=sequence.clone();let ticket=ticket.clone();
                        cx.background_executor().spawn(async move {
                            let owner=owner.try_lock().map_err(|e|match e {
                                TryLockError::WouldBlock=>BUSY,TryLockError::Poisoned(_)=>UNAVAILABLE,
                            })?;
                            if current.load(Ordering::SeqCst)!=version {return Err(UNAVAILABLE);}
                            let library=owner.as_ref().ok_or(UNAVAILABLE)?;
                            let mut session=recovery_lock(&ticket)?;
                            session.checkpoint(library,&text)
                        }).await
                    }
                    Err(message)=>Err(message),
                };
                if result==Err(BUSY){retries+=1;}else{retries=0;}
                let Ok(again)=view.update_in(cx,|v,_,cx|{
                    let Some(edit)=v.work.edit.as_mut().filter(|e|Arc::ptr_eq(&e.token,&token)) else {return false;};
                    if sequence.load(Ordering::SeqCst)!=version {return false;}
                    let recovery=&mut edit.recovery;
                    let again=match result {
                        Ok(written)=>{
                            recovery.status=if recovery.dirty{PENDING}else if written{
                                "Encrypted text recovery updated. Save to create a revision."
                            }else{READY};
                            recovery.dirty
                        }
                        Err(BUSY)=>{
                            recovery.dirty=true;
                            if retries<BUSY_RETRIES {recovery.status=PENDING;true}else{
                                recovery.status="Recovery was deferred. Refresh recovery or save the field.";
                                false
                            }
                        }
                        Err(message)=>{
                            recovery.status=message;
                            recovery.dirty=true;
                            recovery.paused=true;
                            false
                        }
                    };
                    if !again {recovery.timer=None;}
                    cx.notify();again
                }) else {return;};
                if !again{return;}
            }
        }));
    }
}

impl WorkBrowse {
    pub(super) fn plain_recovery_action(&mut self, choice:Choice, window:&mut Window, cx:&mut Context<OrdinaryStartupView>) {
        if self.busy {return;}
        let Some(edit)=&mut self.edit else{return;};
        let phase=edit.recovery.phase;
        if edit.input.composing(window,cx){return;}
        match choice {
            Choice::CopyCurrent if phase==Phase::Editing && edit.review_required
                && window.is_window_active() && window.is_visible() => {
                let text=edit.input.value(cx);
                if text.len()>1_048_576 {
                    edit.recovery.status="The draft exceeds the clipboard limit. Copy it in parts before closing.";
                } else {
                    cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(text));
                    edit.recovery.status="Visible draft text copied. The encrypted recovery copy is unchanged.";
                }
                cx.notify();return;
            }
            Choice::KeepRecovery if phase==Phase::Editing && edit.review_required => {
                self.edit=None;
                self.notice=Some("Field editor closed. Any encrypted recovery copy is retained and may be older than the visible draft.".into());
                cx.notify();return;
            }
            Choice::Leave if matches!(phase,Phase::Matching|Phase::Other|Phase::Failed)=>{
                self.edit=None;cx.notify();return;
            }
            Choice::Offline if matches!(phase,Phase::Other|Phase::Failed)=>{
                edit.recovery.ticket=None;
                edit.recovery.phase=Phase::Editing;
                edit.recovery.status="Editing without recovery. The other recovery copy remains untouched.";
                cx.notify();return;
            }
            Choice::Retry if phase==Phase::Editing && !self.fenced=>{
                edit.recovery.paused=false;
                edit.schedule_plain_recovery(window,cx);
                cx.notify();return;
            }
            Choice::Check if matches!(phase,Phase::Checking|Phase::Failed)=>(),
            Choice::CopyEarlier if phase==Phase::Other && window.is_window_active() && window.is_visible()=>(),
            Choice::Restore if phase==Phase::Matching=>(),
            Choice::Dismiss if matches!(phase,Phase::Matching|Phase::Other)=>(),
            Choice::Discard if phase==Phase::Editing=>(),
            _=>return,
        }
        if self.fenced && choice!=Choice::Discard{return;}
        let ticket=edit.recovery.stop();
        if choice==Choice::Discard && ticket.is_none(){self.edit=None;cx.notify();return;}
        let item=edit.item.clone();let revision=edit.revision;let original=edit.original.clone();
        let key=edit.recovery.key.clone();let token=edit.token.clone();
        let generation=self.generation;let owner=self.owner.clone();
        self.busy=true;
        let job=cx.background_executor().spawn(async move{
            let slot=recovery_lock(&owner)?;
            let library=slot.as_ref().ok_or(UNAVAILABLE)?;
            let mut ticket=ticket;
            let mut phase=Phase::Editing;let mut restored=None;
            match choice {
                Choice::Check=>{
                    let session=library.review_plain_recovery(&item,revision,&key.ok_or(UNAVAILABLE)?,&original)?;
                    if session.occupied(){
                        phase=if session.other_source(){Phase::Other}else{Phase::Matching};
                    }
                    ticket=Some(Arc::new(Mutex::new(session)));
                }
                Choice::CopyEarlier=>{
                    restored=Some(ticket.as_ref().ok_or(UNAVAILABLE)?.try_lock().map_err(|error| match error { TryLockError::WouldBlock => BUSY, TryLockError::Poisoned(_) => UNAVAILABLE })?.earlier_text_for_copy(library)?);
                    phase=Phase::Other;
                }
                Choice::Restore=>{
                    restored=Some(ticket.as_ref().ok_or(UNAVAILABLE)?.try_lock().map_err(|error| match error { TryLockError::WouldBlock => BUSY, TryLockError::Poisoned(_) => UNAVAILABLE })?.restore(library)?);
                }
                Choice::Dismiss=>{
                    let mut session=ticket.as_ref().ok_or(UNAVAILABLE)?.try_lock().map_err(|error| match error { TryLockError::WouldBlock => BUSY, TryLockError::Poisoned(_) => UNAVAILABLE })?;
                    if session.other_source(){session.discard_other(library)?;}else{session.clear(library)?;}
                }
                Choice::Discard=>clear(&ticket,library)?,
                _=>return Err(UNAVAILABLE),
            }
            Ok((ticket,phase,restored))
        });
        cx.spawn_in(window,async move|view,cx|{
            let result=job.await;
            let _=view.update_in(cx,|v,window,cx|{
                let work=&mut v.work;
                if work.generation!=generation{return;}
                work.busy=false;
                let Some(edit)=work.edit.as_mut().filter(|e|Arc::ptr_eq(&e.token,&token)) else {cx.notify();return;};
                match result {
                    Err(_) if choice==Choice::Discard=>{
                        work.notice=Some("The field was closed, but its encrypted recovery copy could not be cleared. Review it next time.".into());
                        work.edit=None;
                    }
                    Err(message)=>{
                        edit.recovery.status=message;
                        if choice==Choice::Check{edit.recovery.phase=Phase::Failed;}
                    }
                    Ok(_) if choice==Choice::Discard=>work.edit=None,
                    Ok((ticket,phase,restored))=>{
                        if choice==Choice::CopyEarlier {
                            edit.recovery.status=if let Some(text)=restored.filter(|_|window.is_window_active() && window.is_visible() && !work.fenced) {
                                cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(text));
                                "Earlier draft text copied. The encrypted copy is unchanged."
                            }else{"Copy cancelled because the window or item changed."};
                            cx.notify();
                            return;
                        }
                        if let Some(text)=restored {
                            let previous=edit.input.value(cx);
                            edit.input.set_value(&text,window,cx);
                            if edit.input.value(cx)!=text {
                                edit.input.set_value(&previous,window,cx);
                                edit.recovery.status="The native field could not preserve this text. The encrypted copy remains available.";
                                cx.notify();return;
                            }
                        }
                        edit.recovery.ticket=ticket;
                        edit.recovery.phase=phase;
                        if phase==Phase::Editing { edit.input.focus(window,cx); }
                        edit.recovery.status=if choice==Choice::Restore{
                            "Recovered text opened for review. Save to create a revision."
                        }else if phase==Phase::Editing{READY}else{""};
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    pub(super) fn plain_recovery_controls(&self, edit:&Edit, cx:&mut Context<OrdinaryStartupView>)->Div{
        let recovery=&edit.recovery;
        let mut body=div().flex().flex_col().gap_1();
        let button=|id:&'static str,label:&'static str,choice:Choice|{
            let token=edit.token.clone();
            Button::new(id).label(label).on_activate(self.busy||self.fenced
                && !matches!(choice,Choice::Leave|Choice::CopyCurrent|Choice::KeepRecovery),
                cx.listener(move|v,_,w,cx|{
                    if v.work.edit.as_ref().is_some_and(|current|Arc::ptr_eq(&current.token,&token)){
                        v.work.plain_recovery_action(choice,w,cx);
                    }
                }))
        };
        match recovery.phase {
            Phase::Checking=>body=body.child("Checking for an encrypted recovery copy…"),
            Phase::Matching=>{
                body=body.child("An encrypted draft matches this exact saved field and revision. Restore its text for review or dismiss the saved recovery.")
                    .child(button("work.plain.restore","Restore field text",Choice::Restore))
                    .child(button("work.plain.dismiss","Dismiss recovery copy",Choice::Dismiss))
                    .child(button("work.plain.leave","Close without changes",Choice::Leave));
            }
            Phase::Other=>{
                body=body.child("Another field or revision has a recovery copy. Keep that copy and edit without recovery, or explicitly dismiss it.")
                    .child(button("work.plain.copy.earlier","Copy earlier draft from this item to clipboard",Choice::CopyEarlier))
                    .child(button("work.plain.offline.other","Keep recovery and edit without recovery",Choice::Offline))
                    .child(button("work.plain.dismiss.other","Dismiss other recovery copy",Choice::Dismiss))
                    .child(button("work.plain.leave","Close without changes",Choice::Leave));
            }
            Phase::Failed=>{
                body=body.child(button("work.plain.check","Check recovery again",Choice::Check))
                    .child(button("work.plain.offline","Edit without recovery",Choice::Offline))
                    .child(button("work.plain.leave","Close without changes",Choice::Leave));
            }
            Phase::Editing=>{
                if recovery.ticket.is_some() && recovery.status!=PENDING && recovery.status!=READY {
                    body=body.child(button("work.plain.retry","Refresh recovery copy",Choice::Retry));
                }
                if edit.review_required {
                    body=body.child("The encrypted recovery copy may be older than the visible draft. Copy the current text before closing.")
                        .child(button("work.plain.copy.current","Copy current draft text",Choice::CopyCurrent))
                        .child(button("work.plain.keep.recovery","Close editor and keep recovery copy",Choice::KeepRecovery));
                }
            }
        }
        if !recovery.status.is_empty(){
            body=body.child(div().id("work.plain.recovery.status").role(Role::Status).child(recovery.status));
        }
        if matches!(&edit.target,Target::Document{marks:Some(_),..}) {
            body=body.child("Recovery stores field text only. Save formatting changes to retain them.");
        }
        body
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn plain_recovery_lock_reports_contention_without_waiting() {
    let lock = Mutex::new(7);
    let held = recovery_lock(&lock).unwrap();
    assert_eq!(recovery_lock(&lock).unwrap_err(), BUSY);
    drop(held);
    assert_eq!(*recovery_lock(&lock).unwrap(), 7);
}
