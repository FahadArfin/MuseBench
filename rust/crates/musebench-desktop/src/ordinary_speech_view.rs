//! Explicit speech-for-review gesture, with native focus revocation.
use super::*;
use crate::ordinary_code_actor::{SpeechBinding,SpeechMethod,SpeechNotice,SpeechTicket};
use raw_window_handle::{HasWindowHandle,RawWindowHandle};

#[derive(Default)]
pub(super) struct SpeechUi {
    binding:Option<SpeechBinding>, start:Option<SpeechTicket>, stop:Option<SpeechTicket>,
    requested:bool, stopping:bool, unknown:bool, sequence:u64, pub(super) message:String, terminal:Option<(bool,bool)>, stop_race:bool,
}
impl SpeechUi {pub(super) fn busy(&self)->bool{self.requested||self.binding.is_some()||self.start.is_some()||self.stop.is_some()}}
impl OrdinaryCodeView {
    pub(super) fn request_speech(&mut self,window:&mut Window,cx:&mut Context<Self>){
        if self.retirement_ticket.is_some()||self.retirement_unknown||!self.actor.speech_available()||self.speech.busy()||self.speech.unknown||self.closing||self.stale||self.actor_stopped||self.pending.is_some()||!self.editable{return;}
        window.focus(&self.input.read(cx).focus_handle(cx),cx);
        self.speech.requested=true;self.speech.message="Checking the focused draft…".into();cx.notify();
    }
    pub(super) fn stop_speech(&mut self,cx:&mut Context<Self>){
        self.speech.requested=false;self.speech.stopping=true;self.speech.message="Stopping and saving speech for review…".into();cx.notify();
    }
    fn speech_focus(&mut self,window:&mut Window,cx:&mut Context<Self>)->bool {
        !self.closing&&!self.stale&&!self.actor_stopped&&self.editable&&window.is_visible()&&window.is_window_active()
            &&self.input.read(cx).focus_handle(cx).is_focused(window)
            &&!self.input.update(cx,|input,cx|input.marked_text_range(window,cx).is_some())
    }
    pub(super) fn poll_speech(&mut self,window:&mut Window,cx:&mut Context<Self>){
        let mut changed=false;
        if let Some(notice)=self.actor.take_speech_notice(){
            match notice {
                SpeechNotice::Retained{binding}=>{if self.active().is_some_and(|t|t.project_id==binding.project_id&&t.task_id==binding.task_id){self.recovery_text=None;self.recovery_message=Some("Speech has been saved for this chat. Review it before insertion.".into());changed=true;}},
                SpeechNotice::Terminal{binding,failed,retained}=>{if self.speech.binding.as_ref()==Some(&binding){self.speech.terminal=Some((failed,retained));changed=true;}},
            }
        }
        if let Some(ticket)=self.speech.start.take(){
            if let Some(result)=ticket.poll(){changed=true;match result{
                Ok(reply) if reply.completed=>self.speech.message=if self.speech.stopping{"Stopping and saving speech for review…"}else{"Recording speech for review. Moving focus stops recording."}.into(),
                Err(musebench_bridge::HostError::Rejected)=>{self.speech.binding=None;self.speech.message="Recording unavailable: review existing recovery or finish the current operation first.".into();},
                Ok(reply) if !reply.unknown=>{if self.speech.stop.is_none(){self.speech.binding=None;}self.speech.message="Recording did not start. Check microphone availability in Windows.".into();},
                _=>{self.speech.unknown=true;self.speech.stopping=true;self.speech.message="Recording could not be confirmed. Keep this window open; retained words remain available.".into();},
            }}else{self.speech.start=Some(ticket);}
        }
        if let Some(ticket)=self.speech.stop.take(){
            if let Some(result)=ticket.poll(){changed=true;match result{
                Ok(reply) if reply.completed=>{self.speech.binding=None;self.speech.stopping=false;self.speech.message="Recording stopped. Review recovered speech before inserting it.".into();},
                Ok(reply) if !reply.completed&&!reply.unknown=>{if !self.speech.unknown{self.speech.stop_race=true;}self.speech.unknown=true;self.speech.message="Recording shutdown was not confirmed. Keep this window open; retained words remain available.".into();},
                Err(musebench_bridge::HostError::Rejected)=>{if !self.speech.unknown{self.speech.stop_race=true;}self.speech.unknown=true;self.speech.message="Recording shutdown was not confirmed. Keep this window open; retained words remain available.".into();},
                _=>{self.speech.unknown=true;self.speech.stop_race=false;self.speech.message="Recording shutdown was not confirmed. Keep this window open; retained words remain available.".into();},
            }}else{self.speech.stop=Some(ticket);}
        }
        if self.speech.start.is_none()&&self.speech.stop.is_none(){
            if let Some((failed,retained))=self.speech.terminal.take(){
                self.speech.stopping=false;
                if failed{self.speech.unknown=true;self.speech.message="Recording failed. Keep this window open; retained words remain available for review.".into();}
                else{if self.speech.stop_race{self.speech.unknown=false;self.speech.stop_race=false;}self.speech.binding=None;self.speech.message="Recording stopped. Review recovered speech before inserting it.".into();}
                if retained{self.recovery_text=None;self.recovery_message=Some("Speech has been saved for this chat. Review it before insertion.".into());}
                changed=true;
            }
        }
        if self.speech.requested {
            self.speech.requested=false;changed=true;
            if self.pending.is_none()&&self.speech_focus(window,cx) {
                let hwnd=HasWindowHandle::window_handle(window).ok().and_then(|h|if let RawWindowHandle::Win32(h)=h.as_raw(){Some(h.hwnd.get().to_string())}else{None});
                if let(Some(target),Some(window_id))=(self.active(),hwnd){
                    if let Some(sequence)=self.speech.sequence.checked_add(1){
                        self.speech.sequence=sequence;
                        let binding=SpeechBinding{project_id:target.project_id,task_id:target.task_id,view_id:"ordinary-code-editor".into(),focus_nonce:format!("speech-focus-{sequence}"),focus_epoch:self.event_epoch,window_id};
                        match self.actor.speech(SpeechMethod::Start,binding.clone()){
                            Ok(ticket)=>{self.speech.binding=Some(binding);self.speech.start=Some(ticket);self.speech.stopping=false;self.speech.message="Starting speech recording…".into();},
                            Err(_)=>self.speech.message="Recording is unavailable. Your draft is unchanged.".into(),
                        }
                    }
                }
            }else{self.speech.message="Focus the draft and finish composing before recording.".into();}
        }
        if let Some(binding)=self.speech.binding.clone(){
            let same=self.active().is_some_and(|t|t.project_id==binding.project_id&&t.task_id==binding.task_id)&&self.event_epoch==binding.focus_epoch;
            let focused=same&&self.speech_focus(window,cx);if !focused{self.speech.stopping=true;}
            if self.speech.stopping&&self.speech.stop.is_none()&&!self.speech.unknown {
                match self.actor.speech(if focused{SpeechMethod::Stop}else{SpeechMethod::Revoke},binding){
                    Ok(ticket)=>{self.speech.stop=Some(ticket);self.speech.message="Stopping and saving speech for review…".into();changed=true;},
                    Err(musebench_bridge::HostError::Rejected)=>{}, // Definite pre-enqueue refusal: retry the same stop intent.
                    Err(_)=>{self.speech.unknown=true;self.speech.message="Speech owner unavailable; retain this window.".into();changed=true;},
                }
            }
        }
        if changed{cx.notify();}
    }
    pub(super) fn speech_controls(&self,mut content:Stateful<Div>,cx:&mut Context<Self>)->Stateful<Div>{
        if self.actor.speech_available(){
            content=content.child(Button::new("ordinary.speech.start").label("Record speech for review").disabled(self.retirement_ticket.is_some()||self.retirement_unknown||self.speech.busy()||self.speech.unknown||self.closing||self.stale||self.actor_stopped||self.pending.is_some()||!self.editable||self.active().is_none()).on_click(cx.listener(|this,_,window,cx|this.request_speech(window,cx))))
                .child(Button::new("ordinary.speech.stop").label("Stop recording").disabled(!self.speech.busy()||self.speech.stopping||self.speech.unknown).on_click(cx.listener(|this,_,_,cx|this.stop_speech(cx))));
            if !self.speech.message.is_empty(){content=content.child(div().id("ordinary.speech.status").role(Role::Status).aria_label(self.speech.message.clone()).child(self.speech.message.clone()));}
        }
        content
    }
}
