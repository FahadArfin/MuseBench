//! Native Work half of the admitted full prepared-local Work/Finance plan.
//! No clock, startup/phase authority, provider or second source is created here.
use crate::continuation_measurement_contract::{MeasurementAction, MeasurementOperation, MeasurementOwner, PhaseSource, ValidatedMeasurementPlan};
use crate::continuation_measurement_ledger::{ActionReceipt, ActivityOwnerFacts, ActivityReceipt, InputReceipt, InputRequest, LedgerStatus, MeasurementLedger, Observation, OwnerRecord, ReceiptBinding, ViewIdentity};
use crate::continuation_measurement_work::{WorkActionEvidence, WorkInputFacts, WorkObservation};
use crate::measurement_work_finance_preparation::WorkFinancePreparation;
use crate::work::WorkPanel;
use gpui_kit::{App, Entity, Window};
use std::rc::Rc;

pub(crate) enum WorkPoll {
    Pending,
    Input { request: InputRequest, text: String },
    Completed(String),
    OtherOwner,
}
pub(crate) struct PreparedWorkConsumer {
    panel: Entity<WorkPanel>,
    preparation: Rc<WorkFinancePreparation>,
    plan: ValidatedMeasurementPlan,
    binding: ReceiptBinding,
    view: ViewIdentity,
    pending: Option<MeasurementAction>,
    armed_input: Option<InputRequest>,
    input_admitted: bool,
    last_action: Option<(WorkActionEvidence, Observation)>,
    last_poll: Option<u64>,
    last_wait: Option<&'static str>,
    wait_budget: u16,
}
fn error(e: crate::continuation_measurement_contract::MeasurementError) -> String {
    // Only fixed contract messages can reach this diagnostic.
    eprintln!("measurement-work: rejected={}", e.0);
    e.to_string()
}
// A committed route is not proof that the retained Work owner has revealed.
pub(crate) fn work_reveal_pending(route: &str, deactivated: bool) -> bool { route != "work" || deactivated }
fn action_matches(action: &MeasurementAction, facts: &WorkActionEvidence, view: &ViewIdentity) -> bool {
    if action.operation.owner() != MeasurementOwner::WorkLibrary || facts.action_id != action.id
        || &facts.view != view || facts.source_id != "native-work-library" || facts.layout_epoch == 0
        || facts.revision < facts.baseline_revision { return false; }
    match &action.operation {
        MeasurementOperation::LibraryQuery(text) => facts.input_serial.is_some()
            && facts.content_sha256.as_deref() == Some(crate::continuation_measurement_contract::digest(text.as_bytes()).as_str())
            && facts.target_id.is_some() && facts.selected_item_id.is_none(),
        MeasurementOperation::LibraryScroll(index) => facts.target_id.as_deref() == Some(format!("20261106-0000-4000-8000-{index:012}").as_str()) && facts.selected_item_id.is_none(),
        MeasurementOperation::LibrarySelectOnly(index) => {
            let expected = format!("20261106-0000-4000-8000-{index:012}");
            facts.target_id.as_deref() == Some(expected.as_str()) && facts.selected_item_id.as_deref() == Some(expected.as_str())
        }
        _ => false,
    }
}
impl PreparedWorkConsumer {
    pub(crate) fn attach(panel: &Entity<WorkPanel>, preparation: Rc<WorkFinancePreparation>, plan: ValidatedMeasurementPlan, binding: ReceiptBinding, cx: &mut App) -> Result<Self, String> {
        if plan.profile_id() != "work-finance-active120" || plan.phase_source() != PhaseSource::PreparedLocal
            || plan.duration_ms() != 120000 || plan.bucket_count() != 12 || binding.target != "native"
            || binding.plan_sha256 != plan.plan_sha256() || binding.session_id != plan.binding.session_id
            || binding.owner.id.is_empty() || binding.owner.generation.is_empty() || binding.owner.phase_id.is_empty() {
            return Err("Work full prepared-local plan/binding required".into());
        }
        let view = ViewIdentity { id: format!("native-work-library-{}", panel.entity_id()), epoch: 1 };
        panel.update(cx, |panel, cx| {
            panel.measurement_attach_prepared(&plan, &preparation, view.clone()).map_err(error)?;
            cx.notify(); Ok::<_, String>(())
        })?;
        Ok(Self { panel:panel.clone(), preparation, plan, binding, view, pending:None, armed_input:None, input_admitted:false, last_action:None, last_poll:None, last_wait:None, wait_budget:192 })
    }
    pub(crate) fn owns(&self, panel: &Entity<WorkPanel>) -> bool { self.panel.entity_id() == panel.entity_id() }
    pub(crate) fn matches(&self, preparation:&Rc<WorkFinancePreparation>, plan:&ValidatedMeasurementPlan, binding:&ReceiptBinding) -> bool {
        Rc::ptr_eq(&self.preparation, preparation) && self.plan.plan_sha256() == plan.plan_sha256() && &self.binding == binding
    }
    pub(crate) fn is_ready(&self, window:&Window, cx:&App) -> bool { self.panel.read(cx).measurement_ready(window,cx) }
    pub(crate) fn readiness_witness(&self, window:&Window, cx:&App)->Option<crate::continuation_measurement_work::WorkReadyWitness>{
        self.panel.read(cx).measurement_ready_witness(window,cx)
    }
    fn wait(&mut self, reason:&'static str, window:&Window, cx:&App) {
        if self.wait_budget==0 || self.last_wait==Some(reason){return;}
        self.last_wait=Some(reason);self.wait_budget-=1;
        let (_,layout,request_layout,input_paint)=self.panel.read(cx).measurement_wait_state(window,cx);
        eprintln!("measurement-work: wait={reason} view_epoch={} action_index={} window_visible={} window_active={} input_layout={layout} request_layout={request_layout} input_paint={input_paint}",self.view.epoch,self.pending.as_ref().map_or(0,|action|action.index),window.is_visible(),window.is_window_active());
    }
    pub(crate) fn reveal(&mut self, epoch:u64, window:&Window, cx:&mut App) -> Result<bool,String> {
        if !window.is_visible() || !window.is_window_active() { self.wait("reveal-window-inactive",window,cx);return Ok(false); }
        if !self.panel.read(cx).measurement_is_deactivated() { return Ok(self.is_ready(window,cx)); }
        if self.pending.is_some() || self.armed_input.is_some() || epoch <= self.view.epoch { return Err("Work reveal pending or stale owner".into()); }
        let view = ViewIdentity {id:self.view.id.clone(),epoch};
        self.panel.update(cx,|panel,cx| {panel.measurement_reveal(view.clone()).map_err(error)?;cx.notify();Ok::<_,String>(())})?;
        self.view=view; self.last_action=None;
        self.wait("revealed-await-search-paint",window,cx);
        Ok(false) // Actual new route/search paint is still required.
    }
    fn admit_input(&mut self, now:u64, ledger:&mut MeasurementLedger, facts:&WorkInputFacts) -> Result<(),String> {
        let request=self.armed_input.as_ref().ok_or("Work input arm absent")?;
        let event=&facts.event;
        if self.input_admitted || event.action_id != request.action_id || event.view != request.view
            || event.source_id != request.source_id || event.input_serial != request.input_serial
            || facts.handler_layout_epoch <= request.layout_epoch || facts.layout_epoch <= facts.handler_layout_epoch {
            return Err("Work input handler/paint lineage differs".into());
        }
        let prepared=ledger.prepare_owner_record(OwnerRecord::WorkInput(facts))?;
        ledger.admit_input(now, InputReceipt {observation:prepared.observation(),action_id:event.action_id.clone(),view:event.view.clone(),source_id:event.source_id.clone(),revision:event.revision,input_serial:event.input_serial,content_sha256:crate::continuation_measurement_contract::digest(event.text.as_bytes()),layout_epoch:facts.layout_epoch,handler_observed:event.handler_observed,visible:event.visible,focused:event.focused,editable:event.editable}).map_err(error)?;
        ledger.commit_owner_record(prepared)?; self.input_admitted=true; Ok(())
    }
    fn admit_activity(&mut self,now:u64,ledger:&mut MeasurementLedger,window:&Window,cx:&App)->Result<(),String>{
        let snapshot=ledger.snapshot(); let Some(origin)=snapshot.phase_origin_ms else{return Ok(());};
        let Some(elapsed)=now.checked_sub(origin) else{return Err("Work phase clock rollback".into());};
        let bucket=snapshot.buckets_completed;
        if snapshot.status!=LedgerStatus::Running || bucket>=self.plan.bucket_count() || self.plan.activity_owner(bucket)!=MeasurementOwner::WorkLibrary
            || elapsed/10000!=bucket as u64 {return Ok(());}
        let Some((facts,observation))=&self.last_action else{return Ok(());};
        let Some(paint)=self.panel.read(cx).measurement_activity_paint(&facts.view,&facts.source_id,window) else{return Ok(());};
        if !ledger.measurement_activity_paint_is_fresh(&facts.view,paint){return Ok(());}
        let activity=ActivityOwnerFacts{action_id:facts.action_id.clone(),action_observation:observation.clone(),bucket,progress:snapshot.actions_completed as u64,view:facts.view.clone(),source_id:facts.source_id.clone(),paint_serial:paint};
        let prepared=ledger.prepare_owner_record(OwnerRecord::Activity(&activity))?;
        ledger.admit_activity(now,ActivityReceipt{observation:prepared.observation(),bucket_index:bucket,progress:activity.progress,owner:MeasurementOwner::WorkLibrary,view:facts.view.clone(),layout_epoch:paint}).map_err(error)?;
        ledger.commit_owner_record(prepared)
    }
    pub(crate) fn poll(&mut self,now:u64,ledger:&mut MeasurementLedger,window:&mut Window,cx:&mut App)->Result<WorkPoll,String>{
        if ledger.binding()!=self.binding || self.last_poll.is_some_and(|last|now<last){return Err("Work ledger binding/clock differs".into());}
        self.last_poll=Some(now);
        // Advance the original ledger clock even while waiting on native input
        // or source/layout delivery; a pending action cannot hide its deadline.
        let due = ledger.due_action(now).map_err(error)?;
        if self.pending.as_ref().is_some_and(|pending| due.as_ref() != Some(pending)) { return Err("Work pending canonical action changed".into()); }
        if self.panel.read(cx).measurement_is_deactivated(){self.wait("route-deactivated",window,cx);return Ok(WorkPoll::Pending);}
        if !window.is_visible() || !window.is_window_active(){self.wait("action-window-inactive",window,cx);return Ok(WorkPoll::Pending);}
        self.admit_activity(now,ledger,window,cx)?;
        let newly_pending=self.pending.is_none();
        if newly_pending {
            let Some(action)=due else{return Ok(WorkPoll::Pending);};
            if action.operation.owner()!=MeasurementOwner::WorkLibrary{return Ok(WorkPoll::OtherOwner);}
            if self.plan.actions().get(ledger.snapshot().actions_completed)!=Some(&action){return Err("Work canonical action differs".into());}
            self.pending=Some(action);self.last_wait=None;
        }
        let action=self.pending.clone().ok_or("Work pending action absent")?;
        let result=self.panel.update(cx,|panel,cx|{
            let changed=panel.poll(); let result=panel.measurement_action(&action).map_err(error);
            if changed || newly_pending {cx.notify();} result
        })?;
        if let Some(request)=self.panel.read(cx).measurement_input_request() {
            if self.armed_input.is_none(){ledger.arm_input(now,request.clone()).map_err(error)?;self.armed_input=Some(request);}
        }
        if !self.input_admitted {
            if let Some(facts)=self.panel.read(cx).measurement_input_facts(window,cx){self.admit_input(now,ledger,&facts)?;}
        }
        if let WorkObservation::Complete(facts)=result {
            if !action_matches(&action,&facts,&self.view){return Err("Work actual action/target differs".into());}
            if action.operation.input_text().is_some() && !self.input_admitted{return Ok(WorkPoll::Pending);}
            let prepared=ledger.prepare_owner_record(OwnerRecord::WorkAction(&facts))?;let observation=prepared.observation();
            ledger.admit_action(now,ActionReceipt{observation:observation.clone(),action_id:action.id.clone(),operation:action.operation.clone(),owner:MeasurementOwner::WorkLibrary,view:facts.view.clone(),source_id:facts.source_id.clone(),baseline_revision:facts.baseline_revision,revision:facts.revision,layout_epoch:facts.layout_epoch}).map_err(error)?;
            ledger.commit_owner_record(prepared)?;
            self.last_action=Some((facts,observation));self.pending=None;self.armed_input=None;self.input_admitted=false;
            self.panel.update(cx,|_,cx|cx.notify()); // Later activity requires another actual row prepaint.
            return Ok(WorkPoll::Completed(action.id));
        }
        if let Some(request)=self.armed_input.clone() {
            if !self.input_admitted && self.panel.update(cx,|panel,cx|panel.measurement_focus_query(window,cx)) {
                self.wait("input-instruction-ready",window,cx);
                return Ok(WorkPoll::Input{request,text:action.operation.input_text().ok_or("Work input text absent")?.into()});
            }
        }
        let reason=self.panel.read(cx).measurement_wait_state(window,cx).0;
        self.wait(reason,window,cx);
        Ok(WorkPoll::Pending)
    }
}
