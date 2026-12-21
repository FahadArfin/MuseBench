//! Retained offline Personal surface; window shutdown requires its positive close.
use super::*;
use crate::{personal_runtime::PersonalRuntime, continuation_shell::SurfaceClose, ordinary_code_actor::PersonalResourcesTicket};
use musebench_platform::{background::OwnerReceipt,process::OrdinaryPersonalResources};
use std::{sync::Arc,time::Instant};
const CLOSE_ID:&str="ordinary-personal-close";
fn confirmed(receipt:&OwnerReceipt)->bool {
    receipt.owner_id=="personal-library"&&receipt.persisted&&!receipt.dirty&&!receipt.busy&&receipt.confirmed&&!receipt.unknown
}
pub(super) struct OrdinaryPersonalUi {
    probe:Option<PersonalResourcesTicket>,
    resources:Option<Arc<OrdinaryPersonalResources>>,
    runtime:Option<Entity<PersonalRuntime>>,
    pub shown:bool,
    pub open_when_ready:bool,
    closing:Option<Instant>,
    pub parent_close:bool,
    unknown:bool,
    retired:bool,
    pub message:String,
}
impl OrdinaryPersonalUi {
    pub fn new(actor:&OrdinaryCodeActor)->Self {
        Self{probe:actor.personal_resources().ok(),resources:None,runtime:None,shown:false,open_when_ready:false,closing:None,parent_close:false,unknown:false,retired:false,message:String::new()}
    }
    pub fn available(&self)->bool { !self.retired&&!self.unknown&&self.closing.is_none()&&(self.resources.is_some()||self.runtime.is_some()) }
    pub fn active(&self)->bool {self.runtime.is_some()||self.resources.is_some()||self.probe.is_some()||self.unknown}
    pub fn entity(&self)->Option<Entity<PersonalRuntime>> {self.runtime.clone()}
    pub fn open(&mut self,actor:&OrdinaryCodeActor,window:&mut Window,cx:&mut Context<OrdinaryCodeView>){
        if !self.available(){return;}
        if self.runtime.is_none(){
            let Some(resources)=self.resources.as_ref().cloned()else{return;};
            let Ok(service)=actor.personal_channel()else{self.unknown=true;self.message="Personal ownership could not be confirmed. Keep this window open.".into();return;};
            if resources.generation()!=service.generation()||resources.revalidate().is_err(){
                service.mark_unknown();self.unknown=true;self.message="Personal profile ownership changed. No browser was opened.".into();return;
            }
            self.runtime=Some(cx.new(|cx|PersonalRuntime::new_ordinary(resources,service,window,cx)));
        }
        self.shown=true;
        if let Some(runtime)=&self.runtime {runtime.update(cx,|this,cx|this.set_visible(true,cx));}
    }
    pub fn hide(&mut self,cx:&mut Context<OrdinaryCodeView>){self.shown=false;if let Some(runtime)=&self.runtime {runtime.update(cx,|this,cx|this.set_visible(false,cx));}}
    pub fn request_close(&mut self,parent:bool,cx:&mut Context<OrdinaryCodeView>){
        self.parent_close|=parent;self.hide(cx);
        if self.closing.is_none(){self.closing=Some(Instant::now());if let Some(runtime)=&self.runtime{runtime.update(cx,|this,cx|this.close(SurfaceClose::Begin{request_id:CLOSE_ID.into()},cx));}}
    }
    pub fn poll(&mut self,cx:&mut Context<OrdinaryCodeView>)->bool {
        let mut changed=false;
        if let Some(ticket)=self.probe.take(){if let Some(result)=ticket.poll(){changed=true;match result{Ok(resources) if self.closing.is_none()=>self.resources=Some(resources),_=>{}}}else{self.probe=Some(ticket);}}
        if self.open_when_ready && self.probe.is_none() && self.resources.is_none() {
            self.open_when_ready=false;self.message="The offline Personal browser could not open for this workspace.".into();changed=true;
        }
        if self.closing.is_some()&&!self.unknown {
            if let Some(runtime)=&self.runtime{
                let receipt=runtime.update(cx,|this,cx|this.close(SurfaceClose::Poll{request_id:CLOSE_ID.into()},cx));
                if let Some(receipt)=receipt{
                    changed=true;if confirmed(&receipt){self.runtime=None;self.resources=None;self.retired=true;self.message="Personal saved and closed.".into();}
                    else{self.unknown=true;self.message="Personal save or browser shutdown is unconfirmed. Its owner is retained; keep this window open.".into();}
                }else if self.closing.is_some_and(|start|start.elapsed()>=Duration::from_secs(75)){
                    self.unknown=true;self.message="Personal close timed out. Its owner and unconfirmed work remain retained.".into();changed=true;
                }
            }else if self.probe.is_none(){self.resources=None;self.retired=true;}
        }
        changed
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    #[::core::prelude::v1::test]
    fn ordinary_personal_requires_original_positive_close(){
        let mut receipt=OwnerReceipt::confirmed("personal-library");assert!(confirmed(&receipt));
        receipt.owner_id="other".into();assert!(!confirmed(&receipt));receipt.owner_id="personal-library".into();
        receipt.busy=true;assert!(!confirmed(&receipt));receipt.busy=false;receipt.unknown=true;assert!(!confirmed(&receipt));
        receipt.unknown=false;receipt.persisted=false;assert!(!confirmed(&receipt));
    }
}
