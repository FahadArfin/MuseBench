//! Narrow Work half for the future combined prepared-local shell scheduler.
//! This module cannot admit a runtime, mint readiness/start, or replace an owner.
use super::*;
use crate::continuation_measurement_contract::ValidatedMeasurementPlan;
use crate::continuation_measurement_ledger::{MeasurementLedger, ReceiptBinding};
use crate::measurement_work_consumer::{PreparedWorkConsumer, WorkPoll};
use crate::measurement_work_finance_preparation::WorkFinancePreparation;
impl ContinuationShell {
    pub(super) fn measurement_work_can_attach(&self, window:&Window, cx:&App)->bool {
        self.route=="work" && self.window_visible && !self.visibility_unknown && !self.disposed && self.closing.is_none()
            && self.destination_closing.is_none() && self.measurement_work_consumer.is_none()
            && self.work.read(cx).measurement_can_attach(window)
    }
    pub(super) fn measurement_prepared_work_witness(&self, window:&Window, cx:&App)->Option<crate::continuation_measurement_work::WorkReadyWitness>{
        if !self.measurement_prepared_work_ready(window,cx){return None;}
        self.measurement_work_consumer.as_ref()?.readiness_witness(window,cx)
    }
    pub(super) fn measurement_attach_prepared_work(&mut self, preparation:Rc<WorkFinancePreparation>, plan:ValidatedMeasurementPlan, binding:ReceiptBinding, cx:&mut Context<Self>)->Result<bool,String>{
        let profile=self.bindings.work_profile.as_ref().ok_or("Work owned profile unavailable")?;
        if !preparation.owns_profile(profile){return Err("Work preparation belongs to another profile owner".into());}
        if let Some(existing)=&self.measurement_work_consumer {
            if !existing.owns(&self.work) || !existing.matches(&preparation,&plan,&binding){return Err("Work prepared consumer owner changed".into());}
            return Ok(true);
        }
        let close=self.work.read(cx).close_state();
        if close.unknown || close.dirty || self.disposed || self.closing.is_some() {return Err("Work preparation owner unavailable".into());}
        if close.pending!=0{return Ok(false);}
        self.measurement_work_consumer=Some(PreparedWorkConsumer::attach(&self.work,preparation,plan,binding,cx)?);
        Ok(true)
    }
    pub(super) fn measurement_show_prepared_work(&mut self, window:&mut Window, cx:&mut Context<Self>)->Result<bool,String>{
        if self.disposed || self.visibility_unknown || !self.window_visible || self.closing.is_some() || self.destination_closing.is_some(){return Err("prepared Work route unavailable".into());}
        if self.route!="work" {self.route("work",window,cx).map_err(str::to_owned)?;}
        let consumer=self.measurement_work_consumer.as_mut().ok_or("prepared Work consumer absent")?;
        if !consumer.owns(&self.work){return Err("prepared Work entity changed".into());}
        consumer.reveal(self.route_epoch,window,cx)
    }
    pub(super) fn measurement_prepared_work_ready(&self, window:&Window, cx:&App)->bool{
        self.route=="work" && self.window_visible && !self.visibility_unknown && self.closing.is_none()
            && self.measurement_work_consumer.as_ref().is_some_and(|consumer|consumer.owns(&self.work)&&consumer.is_ready(window,cx))
    }
    pub(super) fn measurement_poll_prepared_work(&mut self, now:u64, ledger:&mut MeasurementLedger, window:&mut Window, cx:&mut Context<Self>)->Result<WorkPoll,String>{
        if self.route!="work" || self.disposed || self.visibility_unknown || !self.window_visible || self.closing.is_some() || self.destination_closing.is_some(){return Err("prepared Work route not current".into());}
        let consumer=self.measurement_work_consumer.as_mut().ok_or("prepared Work consumer absent")?;
        if !consumer.owns(&self.work){return Err("prepared Work entity changed".into());}
        consumer.poll(now,ledger,window,cx)
    }
}
