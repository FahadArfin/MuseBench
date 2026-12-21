use super::*;
use musebench_platform::ordinary_profile::WorkLayoutRecovery;
use std::sync::{Arc, Mutex, atomic::{AtomicBool, Ordering}};
use std::time::Duration;

pub(in super::super) type Ticket = Arc<Mutex<WorkLayoutRecovery>>;
const RETRIES: usize = 3;
const BUSY: &str = "Layout recovery is busy.";
const UNAVAILABLE: &str = "Layout recovery is unavailable. Your editor values remain visible.";

fn recovery_lock<T>(mutex: &Mutex<T>) -> Result<std::sync::MutexGuard<'_, T>, &'static str> {
    mutex.try_lock().map_err(|e| match e {
        std::sync::TryLockError::WouldBlock => BUSY,
        std::sync::TryLockError::Poisoned(_) => UNAVAILABLE,
    })
}

#[cfg(test)]
mod recovery_lock_tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn recovery_lock_reports_contention_without_waiting() {
        let mutex = Mutex::new(());
        let held = mutex.lock().unwrap();
        assert_eq!(recovery_lock(&mutex).err(), Some(BUSY));
        drop(held);
        assert!(recovery_lock(&mutex).is_ok());
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Phase { Checking, Matching, Other, Failed, Editing }
#[derive(Clone, Copy, PartialEq)]
enum Choice { Check, Restore, Dismiss, Offline, Leave, Discard, Retry, Keep, CloseUnverified }

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ImageFlags {
    flip_x: bool,
    flip_y: bool,
    cover: bool,
    mask: u8,
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Values {
    inputs: Vec<String>,
    locked_aspect: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    image: Option<ImageFlags>,
}

pub(super) struct Recovery {
    item: String,
    revision: u64,
    key: String,
    original: String,
    token: Arc<()>,
    active: Arc<AtomicBool>,
    phase: Phase,
    ticket: Option<Ticket>,
    status: &'static str,
}
impl Drop for Recovery {
    fn drop(&mut self) { self.active.store(false, Ordering::SeqCst); }
}
impl Recovery {
    fn stop(&mut self) { self.active.store(false, Ordering::SeqCst); }
    pub(super) fn editing(&self) -> bool { self.phase == Phase::Editing }
}

impl Draft {
    fn values(&self, cx: &App) -> Values {
        Values {
            inputs: self.inputs.iter().map(|i| i.read(cx).value().to_string()).collect(),
            image: match &self.target {
                Target::Image { settings, .. } => Some(ImageFlags { flip_x:settings.flip_x,flip_y:settings.flip_y,cover:settings.cover,mask:settings.mask }),
                _=>None,
            },
            locked_aspect: match self.target {
                Target::Board { locked_aspect, .. } => Some(locked_aspect),
                _ => None,
            },
        }
    }
    fn snapshot(&self, cx: &App) -> String {
        serde_json::to_string(&self.values(cx)).expect("layout values serialize")
    }
    fn restore_values(&mut self, text: &str, window: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> bool {
        let Ok(values) = serde_json::from_str::<Values>(text) else { return false; };
        let previous = self.values(cx);
        if values.inputs.len() != self.inputs.len()
            || values.locked_aspect.is_some() != previous.locked_aspect.is_some()
            || values.image.is_some() != previous.image.is_some()
            || values.image.as_ref().is_some_and(|flags|flags.mask>2)
            || values.inputs.iter().any(|s| match self.target {
                Target::BoardProperty(..) => s.encode_utf16().count() > 240 || s.contains('\0'),
                _ => s.len() > 32 || !s.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'-' | b'+' | b'e' | b'E')),
            })
        { return false; }
        for (input, value) in self.inputs.iter().zip(&values.inputs) {
            input.update(cx, |i,cx| i.set_value(value.clone(), window, cx));
        }
        if self.values(cx).inputs != values.inputs {
            for (input, value) in self.inputs.iter().zip(previous.inputs) {
                input.update(cx, |i,cx| i.set_value(value, window, cx));
            }
            return false;
        }
        if let (Target::Board { locked_aspect, .. }, Some(value)) = (&mut self.target, values.locked_aspect) {
            *locked_aspect = value;
        }
        if let (Target::Image { settings, .. }, Some(flags))=(&mut self.target,values.image){
            settings.flip_x=flags.flip_x;settings.flip_y=flags.flip_y;settings.cover=flags.cover;settings.mask=flags.mask;
        }
        true
    }
    pub(super) fn begin_recovery(&mut self, binding: &(String,u64), cx: &App) {
        let key = match &self.target {
            Target::Curve { surface,id,point } => serde_json::json!(["curve",surface,id,point]),
            Target::Layer { surface, id } => serde_json::json!(["layer", surface, id]),
            Target::Board { surface, .. } => serde_json::json!(["board", surface, "dimensions"]),
            Target::BoardProperty(surface, field) => serde_json::json!(["board", surface, match field {
                BoardField::Name => "name", BoardField::Background => "background", BoardField::SafeArea => "safeArea",
            }]),
            Target::Image { surface,id,.. } => serde_json::json!(["image",surface,id]),
        };
        self.recovery = Some(Recovery {
            item: binding.0.clone(), revision: binding.1, key: key.to_string(), original: self.snapshot(cx),
            token: self.token.clone(), active: Arc::new(AtomicBool::new(false)),
            phase: Phase::Checking, ticket: None, status: "",
        });
    }
    pub(super) fn editing(&self) -> bool {
        self.recovery.as_ref().is_none_or(Recovery::editing)
    }
    pub(in super::super) fn recovery_after_failed_save(&mut self) {
        if let Some(r)=self.recovery.as_mut(){
            r.stop();
            r.status="The latest recovery copy must be checked before closing this editor.";
        }
    }
    pub(super) fn recovery_controls(&self, busy: bool, cx: &mut Context<OrdinaryStartupView>) -> Div {
        let Some(recovery) = &self.recovery else {return div();};
        let token = recovery.token.clone();
        let button = |id: &'static str, label: &'static str, choice: Choice| {
            let token = token.clone();
            Button::new(id).label(label).on_activate(busy, cx.listener(move |v,_,w,cx| {
                if v.work.objects.as_ref().and_then(|p|p.layout.as_ref()).and_then(|d|d.recovery.as_ref())
                    .is_some_and(|r|Arc::ptr_eq(&r.token,&token)) {
                    action(v, choice, w, cx);
                }
            }))
        };
        let mut body=div().flex().flex_col().gap_1();
        match recovery.phase {
            Phase::Checking => body=body.child("Checking encrypted layout recovery…"),
            Phase::Matching => body=body.child("An encrypted draft matches this exact layout and revision. Restore it into the editor for review.")
                .child(button("work.layout.restore","Restore layout draft",Choice::Restore))
                .child(button("work.layout.dismiss","Discard recovery copy",Choice::Dismiss))
                .child(button("work.layout.leave","Close without changes",Choice::Leave)),
            Phase::Other => body=body.child("A different layout or revision has an encrypted draft.")
                .child(button("work.layout.offline.other","Keep recovery and edit without recovery",Choice::Offline))
                .child(button("work.layout.dismiss.other","Discard other recovery copy",Choice::Dismiss))
                .child(button("work.layout.other.leave","Close without changes",Choice::Leave)),
            Phase::Failed => body=body.child(button("work.layout.check","Check recovery again",Choice::Check))
                .child(button("work.layout.offline","Edit without recovery",Choice::Offline))
                .child(button("work.layout.failed.leave","Close without changes",Choice::Leave)),
            Phase::Editing => {
                if recovery.ticket.is_some() && photo::recovery_action_eligible(self) {
                    body=body.child(button("work.layout.retry","Retry latest recovery checkpoint",Choice::Retry));
                    if self.review {
                        body=body.child(button("work.layout.keep","Verify recovery and close editor",Choice::Keep));
                    }
                }
                if self.review {
                    body=body.child("Review the current saved revision before applying any further layout changes. You can leave existing recovery untouched, but the latest editor values might be lost.")
                        .child(button("work.layout.keep.unverified","Close editor without verifying latest values",Choice::CloseUnverified));
                }
            }
        }
        if matches!(self.target,Target::Image{..}) {body=body.child("Recovery retains crop and appearance for the saved source. Replacement images, cutout strokes and preview state are excluded.");}
        if !recovery.status.is_empty() { body=body.child(div().id("work.layout.recovery.status").role(Role::Status).child(recovery.status)); }
        body
    }
    pub(in super::super) fn save_recovery(&mut self, cx: &App) -> Option<(Ticket, String)> {
        let eligible=photo::recovery_eligible(self);
        let text = self.snapshot(cx);
        let recovery = self.recovery.as_mut()?;
        recovery.stop();
        if !eligible{return None;}
        Some((recovery.ticket.clone()?, text))
    }
}

pub(super) fn check(view: &mut OrdinaryStartupView, window: &mut Window, cx: &mut Context<OrdinaryStartupView>) {
    action(view, Choice::Check, window, cx);
}
pub(super) fn cancel(view: &mut OrdinaryStartupView, window: &mut Window, cx: &mut Context<OrdinaryStartupView>) {
    if view.work.busy {return;}
    if view.work.objects.as_ref().and_then(|p|p.layout.as_ref()).is_some_and(|d|d.recovery.is_some()) {
        action(view, Choice::Discard, window, cx);
    } else if let Some(p)=&mut view.work.objects {
        p.layout=None;
        view.work.notice=None;
        cx.notify();
    }
}

fn action(view: &mut OrdinaryStartupView, choice: Choice, window: &mut Window, cx: &mut Context<OrdinaryStartupView>) {
    let work=&mut view.work;
    if work.busy || work.fenced && !matches!(choice,Choice::Leave|Choice::Discard|Choice::Keep|Choice::Retry|Choice::CloseUnverified) {return;}
    let Some(draft)=work.objects.as_mut().and_then(|p|p.layout.as_mut()) else {return;};
    let capture=if matches!(choice,Choice::Retry|Choice::Keep) {
        if !photo::recovery_action_eligible(draft) || draft.inputs.iter().any(|i|i.update(cx,|i,cx|i.marked_text_range(window,cx).is_some())) {return;}
        Some(draft.snapshot(cx))
    }else{None};
    let Some(r)=draft.recovery.as_mut() else {return;};
    if work.selected.as_ref().is_none_or(|(id,rev,_)|id!=&r.item || *rev!=r.revision) {return;}
    match choice {
        Choice::Check if matches!(r.phase, Phase::Checking|Phase::Failed) => {},
        Choice::Restore if r.phase==Phase::Matching => {},
        Choice::Dismiss if matches!(r.phase,Phase::Matching|Phase::Other) => {},
        Choice::Discard if r.phase==Phase::Editing => {},
        Choice::Retry if r.phase==Phase::Editing && r.ticket.is_some()=>{},
        Choice::Keep if r.phase==Phase::Editing && draft.review && r.ticket.is_some()=>{},
        Choice::CloseUnverified if r.phase==Phase::Editing && draft.review=>{
            work.objects.as_mut().unwrap().layout=None;
            work.notice=Some("Editor closed. Any existing recovery copy was left untouched; latest values were not verified. Reopen the saved item or workspace to review its revision.".into());
            cx.notify();return;
        }
        Choice::Leave if matches!(r.phase,Phase::Matching|Phase::Other|Phase::Failed) => {
            work.objects.as_mut().unwrap().layout=None;cx.notify();return;
        }
        Choice::Offline if matches!(r.phase,Phase::Other|Phase::Failed) => {
            r.phase=Phase::Editing;r.ticket=None;r.status="Editing without encrypted recovery.";
            if matches!(draft.target,Target::Image{..}){photo::open(view,window,cx);}
            cx.notify();return;
        }
        _=>return,
    }
    r.stop();
    let token=r.token.clone();
    let (item,revision,key,original)=(r.item.clone(),r.revision,r.key.clone(),r.original.clone());
    let ticket=r.ticket.clone();
    if choice==Choice::Discard && ticket.is_none() {
        work.objects.as_mut().unwrap().layout=None;cx.notify();return;
    }
    let owner=work.owner.clone();
    let generation=work.generation;
    let reviewed=capture.clone();
    work.busy=true;
    let job=cx.background_executor().spawn(async move {
        let slot=recovery_lock(&owner)?;
        let library=slot.as_ref().ok_or(UNAVAILABLE)?;
        let mut phase=Phase::Editing;
        let mut restored=None;
        let mut checkpoint=None;
        let ticket=match choice {
            Choice::Check=>{
                let session=library.review_layout_recovery(&item,revision,&key,&original)?;
                if session.occupied(){phase=if session.other_source(){Phase::Other}else{Phase::Matching};}
                Arc::new(Mutex::new(session))
            }
            Choice::Restore|Choice::Dismiss|Choice::Discard|Choice::Retry|Choice::Keep=>{
                let ticket=ticket.ok_or(UNAVAILABLE)?;
                {
                    let mut s=recovery_lock(&ticket)?;
                    match choice {
                        Choice::Restore=>restored=Some(s.restore(library)?),
                        Choice::Keep|Choice::Retry=>{
                            let text=capture.as_ref().ok_or(UNAVAILABLE)?;
                            let written=s.checkpoint(library,text)?;
                            // The reviewed current copy must round-trip before the UI claims
                            // that these exact values can be reopened for review.
                            if written && s.restore(library)?!=*text{return Err(UNAVAILABLE);}
                            checkpoint=Some(written);
                        }
                        Choice::Dismiss if s.other_source()=>s.discard_other(library)?,
                        _=>s.clear(library)?,
                    }
                }
                ticket
            }
            _=>return Err(UNAVAILABLE),
        };
        Ok((ticket,phase,restored,checkpoint))
    });
    cx.spawn_in(window,async move |view,cx|{
        let result=job.await;
        let _=view.update_in(cx,|v,window,cx|{
            let work=&mut v.work;
            if work.generation!=generation{return;}
            work.busy=false;
            let Some(draft)=work.objects.as_mut().and_then(|p|p.layout.as_mut())
                .filter(|d|d.recovery.as_ref().is_some_and(|r|Arc::ptr_eq(&r.token,&token))) else {cx.notify();return;};
            match result {
                Err(message)=>{
                    let r=draft.recovery.as_mut().unwrap();
                    r.status=message;
                    if choice==Choice::Check{r.phase=Phase::Failed;}
                    if r.editing() && r.ticket.is_some() && !draft.review && !work.fenced {
                        monitor(v,window,cx,None);
                    }
                }
                Ok(_) if choice==Choice::Discard=>{
                    work.objects.as_mut().unwrap().layout=None;
                    work.notice=None;
                }
                Ok((_,_,_,Some(_))) if reviewed.as_ref()!=Some(&draft.snapshot(cx))
                    || !photo::recovery_action_eligible(draft)
                    || draft.inputs.iter().any(|i|i.update(cx,|i,cx|i.marked_text_range(window,cx).is_some())) =>{
                    draft.recovery.as_mut().unwrap().status="Values changed during verification. Review the current layout and retry recovery.";
                    if !draft.review && !work.fenced { monitor(v,window,cx,reviewed); }
                }
                Ok((_,_,_,Some(written))) if choice==Choice::Keep=>{
                    work.objects.as_mut().unwrap().layout=None;
                    work.notice=Some(if written {
                        "Exact layout values were verified in encrypted recovery. Reopen the same saved revision for recovery review."
                    }else{
                        "The editor matches its original values. No layout checkpoint was needed. Reopen the saved item to review its revision."
                    }.into());
                }
                Ok((ticket,phase,restored,checkpoint))=>{
                    if let Some(text)=restored {
                        if !draft.restore_values(&text,window,cx){
                            draft.recovery.as_mut().unwrap().status="The editor could not preserve this recovered layout. The encrypted copy remains available.";
                            cx.notify();return;
                        }
                    }
                    let r=draft.recovery.as_mut().unwrap();
                    r.ticket=Some(ticket);r.phase=phase;
                    r.status=if choice==Choice::Restore{"Recovered values opened for review. Apply changes to create a revision."}
                        else if let Some(written)=checkpoint {
                            if written {"The latest layout values were verified in encrypted recovery."}
                            else {"The values match the original layout. No recovery copy is needed."}
                        }else if phase==Phase::Editing{"Encrypted recovery is enabled for this layout."}else{""};
                    if phase==Phase::Editing {
                        let previous=checkpoint.map(|_|draft.snapshot(cx));
                        let restart=!draft.review && !work.fenced;
                        let open_photo=matches!(draft.target,Target::Image{..}) && draft.photo.is_none();
                        if open_photo{photo::open(v,window,cx);}
                        if restart {monitor(v,window,cx,previous);}
                    }
                }
            }
            cx.notify();
        });
    }).detach();
    cx.notify();
}

fn monitor(view: &mut OrdinaryStartupView, window:&mut Window, cx:&mut Context<OrdinaryStartupView>, mut previous:Option<String>) {
    let Some(r)=view.work.objects.as_mut().and_then(|p|p.layout.as_mut()).and_then(|d|d.recovery.as_mut()) else{return;};
    let Some(ticket)=r.ticket.clone() else{return;};
    let token=r.token.clone();
    r.active=Arc::new(AtomicBool::new(true));
    let active=r.active.clone();
    let generation=view.work.generation;
    let owner=view.work.owner.clone();
    cx.spawn_in(window,async move |view,cx|{
        let mut attempted=None;
        let mut failures=0;
        loop {
            cx.background_executor().timer(Duration::from_millis(850)).await;
            if !active.load(Ordering::SeqCst){return;}
            let Ok(capture)=view.update_in(cx,|v,window,cx|{
                let work=&mut v.work;
                if work.generation!=generation || work.fenced{return Err(());}
                let draft=work.objects.as_ref().and_then(|p|p.layout.as_ref()).ok_or(())?;
                let r=draft.recovery.as_ref().filter(|r|Arc::ptr_eq(&r.token,&token) && r.editing()).ok_or(())?;
                if work.selected.as_ref().is_none_or(|(id,rev,_)|id!=&r.item || *rev!=r.revision){return Err(());}
                if work.busy || !photo::recovery_eligible(draft) || draft.inputs.iter().any(|i|i.update(cx,|i,cx|i.marked_text_range(window,cx).is_some())) {return Ok(None);}
                Ok(Some(draft.snapshot(cx)))
            }) else{return;};
            let Ok(capture)=capture else{return;};
            let Some(text)=capture else{continue;};
            if attempted.as_ref()!=Some(&text) {
                attempted=Some(text.clone());
                failures=0;
            }
            if previous.as_ref()==Some(&text) || failures>=RETRIES{continue;}
            let owner=owner.clone();let ticket=ticket.clone();let flag=active.clone();let snapshot=text.clone();
            let result=cx.background_executor().spawn(async move{
                let slot=owner.try_lock().map_err(|e|match e {
                    std::sync::TryLockError::WouldBlock=>BUSY,
                    std::sync::TryLockError::Poisoned(_)=>UNAVAILABLE,
                })?;
                if !flag.load(Ordering::SeqCst){return Err(UNAVAILABLE);}
                let library=slot.as_ref().ok_or(UNAVAILABLE)?;
                recovery_lock(&ticket)?.checkpoint(library,&snapshot)
            }).await;
            if !active.load(Ordering::SeqCst){return;}
            match result {
                Ok(_) => {previous=Some(text);failures=0;}
                Err(_) => {previous=None;failures+=1;}
            }
            let _=view.update_in(cx,|v,_,cx|{
                if let Some(r)=v.work.objects.as_mut().and_then(|p|p.layout.as_mut()).and_then(|d|d.recovery.as_mut())
                    .filter(|r|Arc::ptr_eq(&r.token,&token)) {
                    r.status=match result {
                        Ok(true)=>"Encrypted layout recovery updated. Apply changes to create a revision.",
                        Ok(false)=>"Encrypted recovery is enabled for this layout.",
                        Err(_) if failures>=RETRIES=>"Latest checkpoint could not be confirmed. Retry recovery or change a field.",
                        Err(message)=>message,
                    };
                    cx.notify();
                }
            });
        }
    }).detach();
}
