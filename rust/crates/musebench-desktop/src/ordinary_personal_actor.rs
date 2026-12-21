//! One optional offline Personal mailbox on the existing ordinary source owner.
use super::*;
use crate::personal_service::PersonalServiceHandle;
use musebench_platform::process::OrdinaryPersonalResources;
use std::sync::{Arc, atomic::Ordering};
#[path="ordinary_personal_pin_actor.rs"]
mod pins;
pub(super) use pins::PinAuthority;

pub struct PersonalResourcesTicket(Receiver<Result<Arc<OrdinaryPersonalResources>,HostError>>);
impl PersonalResourcesTicket {
    pub fn poll(&self)->Option<Result<Arc<OrdinaryPersonalResources>,HostError>> {
        match self.0.try_recv(){Ok(v)=>Some(v),Err(mpsc::TryRecvError::Empty)=>None,Err(_)=>Some(Err(HostError::UnknownOutcome))}
    }
}
fn admitted(value:&Value,generation:&str,id:&str)->bool {
    value.as_object().is_some_and(|o|o.len()==5)
        && value["protocol"]==1 && value["kind"]=="ordinary-personal-capability-response"
        && value["generation"]==generation && value["requestId"]==id
        && value["result"]==json!({"available":true,"offline":true})
}
impl OrdinaryCodeActor {
    pub fn personal_resources(&self)->Result<PersonalResourcesTicket,HostError>{
        let(tx,rx)=mpsc::sync_channel(1);self.tx.try_send(Command::PersonalResources(tx)).map_err(|_|HostError::Rejected)?;Ok(PersonalResourcesTicket(rx))
    }
    pub fn personal_channel(&self)->Result<PersonalServiceHandle,HostError>{
        if self.personal_busy.compare_exchange(false,true,Ordering::AcqRel,Ordering::Acquire).is_err(){return Err(HostError::Rejected);}
        let(handle,endpoint)=crate::personal_service::channel_with_budget(self.generation.clone(),crate::shared_budget::SharedBudget::new());
        if self.tx.try_send(Command::PersonalOpen(endpoint)).is_err() {
            // try_send returns the command on both full and disconnected queues,
            // so the actor could not have acquired this endpoint. Permit retry.
            self.personal_busy.store(false, Ordering::Release);
            return Err(HostError::Rejected);
        }
        Ok(handle)
    }
}
impl Lane {
    pub(super) fn personal_resources(&mut self)->Result<Arc<OrdinaryPersonalResources>,HostError>{
        let resources=Arc::new(self.worker.personal_resources().map_err(|_|HostError::Rejected)?);
        resources.revalidate().map_err(|_|HostError::Rejected)?;
        self.sequence=self.sequence.checked_add(1).ok_or(HostError::UnknownOutcome)?;
        let id=format!("ordinary-personal-capability-{}",self.sequence);let deadline=Instant::now()+TIMEOUT;
        let bytes=Zeroizing::new(encode_frame(&json!({"protocol":1,"kind":"ordinary-personal-capability","generation":self.generation,"requestId":id}))?);
        self.worker.write_frame(&bytes,deadline).map_err(|_|HostError::UnknownOutcome)?;
        let result=self.receive(deadline)?;
        if !admitted(&result,&self.generation,&id){
            let unavailable=json!({"protocol":1,"kind":"ordinary-personal-capability-response","generation":self.generation,"requestId":id,"result":{"available":false,"offline":true}});
            return Err(if result==unavailable{HostError::Rejected}else{HostError::UnknownOutcome});
        }
        resources.revalidate().map_err(|_|HostError::UnknownOutcome)?;
        self.personal_resources=Some(resources.clone());Ok(resources)
    }
    pub(super) fn pump_personal(&mut self)->Result<(),HostError>{
        let Some(endpoint)=self.personal.as_ref()else{return Ok(());};
        endpoint.check_deadlines().map_err(|_|HostError::UnknownOutcome)?;
        for _ in 0..32 {
            let Some(frame)=endpoint.try_recv()else{break;};
            self.personal_resources.as_ref().ok_or(HostError::UnknownOutcome)?.revalidate().map_err(|_|HostError::UnknownOutcome)?;
            self.personal_pins.from_window(&frame.value);
            let bytes=Zeroizing::new(encode_frame(&frame.value)?);
            self.worker.write_frame(&bytes,Instant::now()+TIMEOUT).map_err(|_|HostError::UnknownOutcome)?;
            // Keep callback/reservation ownership until the original pipe write settles.
            drop(frame);
        }
        Ok(())
    }
    pub(super) fn personal_frame(&mut self,value:&Value)->Result<bool,HostError>{
        if value["kind"]=="ordinary-personal-pins" {
            if self.shutting_down||self.personal.is_none(){return Err(HostError::UnknownOutcome);}
            let owner=self.personal_resources.as_ref().ok_or(HostError::UnknownOutcome)?;
            let result=self.personal_pins.apply(value,&self.generation,owner)?;
            let reply=json!({"protocol":1,"kind":"ordinary-personal-pins-result","generation":self.generation,"requestId":value["requestId"],"result":result});
            let bytes=Zeroizing::new(encode_frame(&reply)?);
            self.worker.write_frame(&bytes,Instant::now()+TIMEOUT).map_err(|_|HostError::UnknownOutcome)?;return Ok(true);
        }
        if !matches!(value["kind"].as_str(),Some("personal.native.response"|"personal.view.request")){return Ok(false);}
        self.personal.as_ref().ok_or(HostError::UnknownOutcome)?.accept(value.clone()).map_err(|_|HostError::UnknownOutcome)?;self.personal_pins.from_source(value);Ok(true)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn failed_personal_channel_admission_releases_reservation() {
        let (tx, _commands) = mpsc::sync_channel(0);
        let actor = OrdinaryCodeActor {
            tx, events: mpsc::sync_channel(1).1, stopped: mpsc::sync_channel(1).1,
            stopped_delivered: Default::default(), speech_tx: mpsc::sync_channel(1).0,
            speech_notices: Default::default(), speech_enabled: false, generation: "native".into(),
            personal_busy: Default::default(), editor_busy: Default::default(),
        };
        assert!(matches!(actor.personal_channel(), Err(HostError::Rejected)));
        assert!(!actor.personal_busy.load(Ordering::Acquire));
        assert!(matches!(actor.personal_channel(), Err(HostError::Rejected)));
        assert!(!actor.personal_busy.load(Ordering::Acquire));
    }
    #[test]
    fn personal_admission_requires_exact_offline_owner_receipt(){
        let mut v=json!({"protocol":1,"kind":"ordinary-personal-capability-response","generation":"g","requestId":"r","result":{"available":true,"offline":true}});
        assert!(admitted(&v,"g","r"));assert!(!admitted(&v,"other","r"));assert!(!admitted(&v,"g","other"));
        v["result"]["offline"]=json!(false);assert!(!admitted(&v,"g","r"));v["result"]["offline"]=json!(true);
        v["result"]["url"]=json!("https://example.test");assert!(!admitted(&v,"g","r"));
    }
    #[test]
    fn personal_shutdown_waits_for_consumed_positive_close(){
        let(h,e)=crate::personal_service::channel_with_budget("g".into(),crate::shared_budget::SharedBudget::new());
        assert!(!e.is_retired());let id=h.submit("close",json!({})).unwrap();let f=e.try_recv().unwrap();drop(f);
        e.accept(json!({"protocol":2,"generation":"g","kind":"personal.native.response","domain":"personal","requestId":id,"method":"close","result":{"persisted":true,"dirty":false,"confirmed":true,"unknown":false}})).unwrap();
        assert!(!e.is_retired());assert!(h.poll(&id).unwrap().is_ok());assert!(e.is_retired());
    }
}
