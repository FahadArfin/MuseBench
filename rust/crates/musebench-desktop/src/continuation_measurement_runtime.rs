//! Private measurement owner. Production guarded construction retains the original
//! prepared source owner, ledger, profile, fixed-slot worker and startup clock.
#[path = "measurement_idle_runtime.rs"]
mod idle_runtime;
#[path = "measurement_workspace_phase.rs"]
mod workspace_phase;
use crate::continuation_measurement_ledger::MeasurementLedger;
use crate::continuation_measurement_transport::{MeasurementTransport, State};
use musebench_platform::profile::{PhaseReceiptSlot, PilotProfile};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum OwnerOutcome {
    Pending,
    Failed,
    Unknown,
}

// Local owns no Code source worker. Unknown snapshot is a fail-closed
// sentinel for guarded-only paths; local lifecycle branches never admit it.
enum MeasurementSource {
    Guarded(MeasurementTransport),
    PreparedLocal,
}
impl MeasurementSource {
    fn guarded_mut(&mut self) -> Result<&mut MeasurementTransport, &'static str> {
        match self {
            Self::Guarded(t) => Ok(t),
            Self::PreparedLocal => Err("guarded source unavailable"),
        }
    }
    fn snapshot(&self) -> crate::continuation_measurement_transport::Snapshot {
        match self {
            Self::Guarded(t) => t.snapshot(),
            Self::PreparedLocal => crate::continuation_measurement_transport::Snapshot {
                state: State::Unknown,
                operation_pending: false,
                retains_worker: false,
                source_sequence: 0,
                future_count: 0,
            },
        }
    }
    fn admitted_source_hash(&self, slot: PhaseReceiptSlot) -> Option<String> {
        match self {
            Self::Guarded(t) => t.admitted_source_hash(slot),
            Self::PreparedLocal => None,
        }
    }
    fn ended_committed(&self) -> bool {
        match self {
            Self::Guarded(t) => t.ended_committed(),
            Self::PreparedLocal => false,
        }
    }
    fn poll(&mut self, now: Instant) -> Result<(), &'static str> {
        self.guarded_mut()?.poll(now)
    }
    fn stop(&mut self) {
        if let Self::Guarded(t) = self {
            t.stop();
        }
    }
    fn retire(&mut self) -> Result<bool, &'static str> {
        self.guarded_mut()?.retire()
    }
    fn try_read(
        &mut self,
        slot: PhaseReceiptSlot,
        now: Instant,
        deadline: Instant,
    ) -> Result<u64, &'static str> {
        self.guarded_mut()?.try_read(slot, now, deadline)
    }
    fn try_publish_started(
        &mut self,
        hash: &str,
        now: Instant,
        deadline: Instant,
    ) -> Result<u64, &'static str> {
        self.guarded_mut()?.try_publish_started(hash, now, deadline)
    }
    fn try_publish_ended(
        &mut self,
        hash: &str,
        now: Instant,
        deadline: Instant,
    ) -> Result<u64, &'static str> {
        self.guarded_mut()?.try_publish_ended(hash, now, deadline)
    }
    #[cfg(test)]
    fn settle_fixture(&mut self, now: Instant, limit: Duration) -> Result<(), &'static str> {
        self.guarded_mut()?.settle_fixture(now, limit)
    }
    #[cfg(test)]
    fn gate_next_fixture(
        &mut self,
        entered: std::sync::mpsc::SyncSender<()>,
        release: std::sync::mpsc::Receiver<()>,
    ) {
        if let Ok(t) = self.guarded_mut() {
            t.gate_next_fixture(entered, release);
        }
    }
    #[cfg(test)]
    fn fault_next_fixture(
        &mut self,
        fault: crate::continuation_measurement_transport::FixtureWorkerFault,
    ) {
        if let Ok(t) = self.guarded_mut() {
            t.fault_next_fixture(fault);
        }
    }
    #[cfg(test)]
    fn pending_deadline_fixture(&self) -> Option<Instant> {
        match self {
            Self::Guarded(t) => t.pending_deadline_fixture(),
            Self::PreparedLocal => None,
        }
    }
    #[cfg(test)]
    fn worker_join_failed_fixture(&self) -> bool {
        match self {
            Self::Guarded(t) => t.worker_join_failed_fixture(),
            Self::PreparedLocal => false,
        }
    }
    #[cfg(test)]
    fn worker_finished_fixture(&self) -> bool {
        match self {
            Self::Guarded(t) => t.worker_finished_fixture(),
            Self::PreparedLocal => false,
        }
    }
    #[cfg(test)]
    fn publish_captured_ready_fixture(
        &mut self,
        raw: &[u8],
        now: Instant,
        deadline: Instant,
    ) -> Result<u64, &'static str> {
        self.guarded_mut()?
            .publish_captured_ready_fixture(raw, now, deadline)
    }
    #[cfg(test)]
    fn publish_captured_started_fixture(
        &mut self,
        raw: &[u8],
        now: Instant,
        deadline: Instant,
    ) -> Result<u64, &'static str> {
        self.guarded_mut()?
            .publish_captured_started_fixture(raw, now, deadline)
    }
    #[cfg(test)]
    fn publish_captured_ended_fixture(
        &mut self,
        raw: &[u8],
        now: Instant,
        deadline: Instant,
    ) -> Result<u64, &'static str> {
        self.guarded_mut()?
            .publish_captured_ended_fixture(raw, now, deadline)
    }
    #[cfg(test)]
    fn try_publish_ready_fixture(
        &mut self,
        hash: &str,
        now: Instant,
        deadline: Instant,
    ) -> Result<u64, &'static str> {
        self.guarded_mut()?
            .try_publish_ready_fixture(hash, now, deadline)
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PreparedEditorTarget {
    pub item_id: String, pub kind: String, pub revision: u64, pub document_sha256: String,
}
// Verify the source-owned preparation and its actual profile inventory before
// retaining the fixed Design target. The later Editor observer checks content.
pub(crate) fn measurement_verify_prepared_target(profile: &PilotProfile, preparation_sha256: &str) -> Result<PreparedEditorTarget, String> {
    use crate::continuation_measurement_contract::{digest, valid_hash};
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Receipt { schema_version: u64, scope: String, profile: String, closed: bool, owner_receipts: Vec<Owner>, observed: Observed, files: Vec<File> }
    #[derive(serde::Deserialize)]
    struct Owner { name: String, status: String }
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Observed { library: Library, editor_target: Target }
    #[derive(serde::Deserialize)]
    struct Library { count: u64 }
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    struct Target { item_id: String, kind: String, revision: u64, document_sha256: String }
    #[derive(serde::Deserialize)]
    struct File { relative: String, sha256: String }
    if !valid_hash(preparation_sha256) { return Err("invalid preparation hash".into()); }
    let bytes = profile.read_continuation_preparation().map_err(|error| error.to_string())?;
    if digest(&bytes) != preparation_sha256 { return Err("preparation hash mismatch".into()); }
    let receipt: Receipt = serde_json::from_slice(&bytes).map_err(|_| "invalid preparation receipt")?;
    let receipt_profile = std::fs::canonicalize(&receipt.profile).map_err(|_| "invalid preparation profile")?;
    if receipt.schema_version != 1 || receipt.scope != "source-backed-prelaunch-not-runtime-evidence"
        || !receipt.closed || receipt_profile != profile.data_dir || receipt.observed.library.count != 200
        || receipt.owner_receipts.len() < 2 || receipt.owner_receipts.len() > 8
        || receipt.owner_receipts.iter().any(|owner| owner.status != "closed")
        || !receipt.owner_receipts.iter().any(|owner| owner.name == "work")
        || !receipt.owner_receipts.iter().any(|owner| owner.name == "controller")
        || receipt.files.is_empty() || receipt.files.len() > 4096 { return Err("preparation ownership or inventory invalid".into()); }
    let mut names = std::collections::BTreeSet::new();
    let mut members = Vec::with_capacity(receipt.files.len());
    for file in &receipt.files {
        if !names.insert(file.relative.as_str()) || !valid_hash(&file.sha256) {
            return Err("prepared source inventory changed".into());
        }
        members.push((file.relative.as_str(), file.sha256.as_str()));
    }
    profile.verify_continuation_files(&members).map_err(|error| error.to_string())?;
    let paths: Vec<String> = receipt.files.iter().map(|file| file.relative.clone()).collect();
    profile.verify_continuation_inventory(&paths).map_err(|error| error.to_string())?;
    let target = receipt.observed.editor_target;
    if target.item_id != "20261106-0000-4000-8000-000000000000" || target.kind != "design"
        || target.revision != 0 || !valid_hash(&target.document_sha256) { return Err("prepared editor target invalid".into()); }
    Ok(PreparedEditorTarget { item_id: target.item_id, kind: target.kind, revision: target.revision, document_sha256: target.document_sha256 })
}
// Present only after the real original broker bootstrap was adopted. Local
// fixtures/mixed owners have no authority to assert this source's retirement.
struct PreparedWorkspaceSource {
    owner_id: String,
    generation: String,
    pid: u32,
    drained: bool,
    phase: Option<workspace_phase::WorkspacePhase>,
}
pub(crate) struct MeasurementRunOwner {
    _profile: Arc<PilotProfile>,
    #[cfg(windows)]
    _prepared_source: Option<crate::measurement_source_owner::PreparedSourceOwner>,
    prepared_editor_target: Option<PreparedEditorTarget>,
    idle: Option<idle_runtime::IdleRun>,
    workspace_source: Option<PreparedWorkspaceSource>,
    transport: MeasurementSource,
    ledger: MeasurementLedger,
    pre_spawn: Instant,
    last_clock: Instant,
    startup_failed: bool,
    ui_origin: Option<Instant>,
    action_fenced: bool,
    close_requested: bool,
    local_finished: bool,
    source_terminal: Option<String>,
    next_failure_probe: Option<Instant>,
    source_closed: Option<String>,
    close_observation_deadline: Option<Instant>,
    close_observation_last: Option<Instant>,
    phase_start_receipt: Option<Vec<u8>>,
    phase_end_receipt: Option<Vec<u8>>,
    outcome: OwnerOutcome,
}
impl MeasurementRunOwner {
    #[cfg(test)]
    pub(crate) fn new_fixture(
        profile: Arc<PilotProfile>,
        transport: MeasurementTransport,
        ledger: MeasurementLedger,
        pre_spawn: Instant,
    ) -> Self {
        Self {
            _profile: profile,
            #[cfg(windows)]
            _prepared_source: None,
            prepared_editor_target: None,
            idle: None,
            workspace_source: None,
            transport: MeasurementSource::Guarded(transport),
            ledger,
            pre_spawn,
            last_clock: pre_spawn,
            startup_failed: false,
            ui_origin: None,
            action_fenced: false,
            close_requested: false,
            local_finished: false,
            source_terminal: None,
            next_failure_probe: None,
            source_closed: None,
            close_observation_deadline: None,
            close_observation_last: None,
            phase_start_receipt: None,
            phase_end_receipt: None,
            outcome: OwnerOutcome::Pending,
        }
    }
    #[cfg(windows)]
    pub(crate) fn new_guarded(profile: Arc<PilotProfile>, mut prepared: crate::measurement_source_owner::PreparedSourceOwner, ready: &musebench_platform::process::MeasurementReady) -> Result<Self, (crate::measurement_source_owner::PreparedSourceOwner, &'static str)> {
        let (plan, binding) = match prepared.guarded_binding(&profile, &ready.source_owner_id, &ready.source_generation, ready.child_pid, &ready.plan_sha256, &ready.phase_id) {
            Ok(value) => value, Err(error) => return Err((prepared, error))
        };
        let ledger = match prepared.take_run_ledger() { Ok(value) => value, Err(error) => return Err((prepared, error)) };
        if matches!(plan.profile_id(),"code-idle120"|"work-finance-active120") && plan.phase_source()==crate::continuation_measurement_contract::PhaseSource::PreparedLocal {
            let pre_spawn=prepared.started();
            let workspace_source=(plan.profile_id()=="work-finance-active120").then(||PreparedWorkspaceSource {
                owner_id:ready.source_owner_id.clone(),generation:ready.source_generation.clone(),pid:ready.child_pid,drained:false,
                phase:profile.workspace_phase_directory_present().unwrap_or(false).then(||
                    workspace_phase::WorkspacePhase::new(&binding,plan.preparation_sha256())),
            });
            let idle=(plan.profile_id()=="code-idle120").then(||idle_runtime::IdleRun::new(plan,binding,pre_spawn));
            return Ok(Self{_profile:profile,_prepared_source:Some(prepared),prepared_editor_target:None,idle,workspace_source,
                transport:MeasurementSource::PreparedLocal,ledger,pre_spawn,last_clock:pre_spawn,startup_failed:false,ui_origin:None,action_fenced:false,close_requested:false,local_finished:false,source_terminal:None,next_failure_probe:None,source_closed:None,close_observation_deadline:None,close_observation_last:None,phase_start_receipt:None,phase_end_receipt:None,outcome:OwnerOutcome::Pending});
        }
        let transport = match MeasurementTransport::new_guarded(profile.clone(), plan, binding) {
            Ok(value) => value, Err(error) => { prepared.restore_run_ledger(ledger); return Err((prepared, error)); }
        };
        let pre_spawn=prepared.started();
        Ok(Self { _profile:profile, _prepared_source:Some(prepared), prepared_editor_target:None,idle:None,workspace_source:None,
            transport:MeasurementSource::Guarded(transport),ledger,pre_spawn,last_clock:pre_spawn,startup_failed:false,ui_origin:None,action_fenced:false,close_requested:false,local_finished:false,source_terminal:None,next_failure_probe:None,source_closed:None,close_observation_deadline:None,close_observation_last:None,phase_start_receipt:None,phase_end_receipt:None,outcome:OwnerOutcome::Pending })
    }
    // Snapshot only: cleanup and whole-run acceptance are decided by the root
    // after it has independently observed the retained host and worker drain.
    pub(crate) fn measurement_report(&self) -> serde_json::Value {
        use crate::continuation_measurement_ledger::LedgerStatus;
        let snapshot=self.ledger.snapshot();
        let binding=self.ledger.binding();
        let status=match snapshot.status {LedgerStatus::Waiting=>"waiting",LedgerStatus::Running=>"running",LedgerStatus::Complete=>"complete",LedgerStatus::Failed=>"failed"};
        let outcome=match self.outcome {OwnerOutcome::Pending=>"pending",OwnerOutcome::Failed=>"failed",OwnerOutcome::Unknown=>"unknown"};
        let start=self.phase_start_receipt.as_ref().and_then(|bytes|serde_json::from_slice::<serde_json::Value>(bytes).ok());
        let end=self.phase_end_receipt.as_ref().and_then(|bytes|serde_json::from_slice::<serde_json::Value>(bytes).ok());
        serde_json::json!({"status":status,"ownerOutcome":outcome,"failure":snapshot.failure,"actionsCompleted":snapshot.actions_completed,"bucketsCompleted":snapshot.buckets_completed,
            "activeWindowDurationMs":snapshot.active_window_duration_ms,"endObservationElapsedMs":snapshot.end_observation_elapsed_ms,
            "binding":{"sessionId":binding.session_id,"target":binding.target,"planSha256":binding.plan_sha256,"ownerId":binding.owner.id,"ownerGeneration":binding.owner.generation,"phaseId":binding.owner.phase_id},
            "phaseStart":start,"phaseEnd":end,"sourceTerminalSha256":self.source_terminal,"sourceClosedSha256":self.source_closed,
            "sourceState":format!("{:?}",self.transport.snapshot().state),"retainsWorker":self.transport.snapshot().retains_worker,
            "idle":self.idle.as_ref().map(|i|i.report()),
            "workspaceSource":self.workspace_source.as_ref().map(|source|serde_json::json!({"ownerId":source.owner_id,"generation":source.generation,"pid":source.pid,
                "drainConfirmed":source.drained,"drainScope":"original-owned-host-and-source","guardedTransportWorker":false,
                "phase":source.phase.as_ref().map(workspace_phase::WorkspacePhase::report)})),
            "runtimeAcceptance":false,"presentationVerified":false})
    }
    pub(crate) fn measurement_is_guarded(&self) -> bool {matches!(self.transport, MeasurementSource::Guarded(_))}
    pub(crate) fn guarded_failure_report(&self) -> Option<(Arc<PilotProfile>, Vec<u8>)> {
        if !(self.measurement_is_guarded() || self.measurement_is_idle() || self.measurement_is_work_finance()) || self.outcome == OwnerOutcome::Pending { return None; }
        let mut report=self.measurement_report();
        report["schemaVersion"]=serde_json::json!(3);
        report["scope"]=serde_json::json!(if self.measurement_is_idle(){"native-prepared-idle-measurement"}else if self.measurement_is_work_finance(){"native-prepared-work-finance-measurement"}else{"native-guarded-measurement"});
        report["hostCleanupConfirmed"]=serde_json::json!(false);
        report["shellCloseConfirmed"]=serde_json::json!(false);
        report["sourceWorkerJoined"]=serde_json::json!(false);
        Some((self._profile.clone(),serde_json::to_vec(&report).ok()?))
    }
    // A failed action is separate from joining its original worker. Only the
    // actual confirmed host drain permits this fixture-only cleanup path.
    pub(crate) fn retire_failed_guarded_after_host_drain(&mut self, now:Instant, host_drain_confirmed:bool) -> Result<bool, &'static str> {
        if !self.measurement_is_guarded() || self.outcome==OwnerOutcome::Pending || !host_drain_confirmed {
            return Err("failed fixture host drain not confirmed");
        }
        self.fence_actions_for_close();
        self.transport.stop();
        if self.transport.snapshot().operation_pending {
            if self.transport.poll(now).is_err() { self.fence(OwnerOutcome::Unknown,"worker settlement unknown"); }
            if self.transport.snapshot().operation_pending { return Ok(false); }
            // A stop command may not have been enqueued while an operation was pending.
            self.transport.stop();
        }
        self.retire_worker()
    }
    pub(crate) fn measurement_is_work_finance(&self)->bool {
        matches!(self.transport,MeasurementSource::PreparedLocal) && self.ledger.prepared_work_finance_plan().is_some()
    }
    pub(crate) fn retire_prepared_workspace_after_host_drain(&mut self, now:Instant, cleanup:&crate::host_service::Cleanup)->Result<bool,&'static str>{
        if !self.measurement_is_work_finance() {return Err("prepared workspace retirement unavailable");}
        if !cleanup.fully_confirmed() {return Ok(false);}
        #[cfg(windows)]
        let retained_source=self._prepared_source.is_some();
        #[cfg(not(windows))]
        let retained_source=false;
        if !retained_source || self.workspace_source.as_ref().is_none_or(|source|source.owner_id.is_empty()||source.generation.is_empty()||source.pid==0) {
            return Err("prepared workspace original source absent");
        }
        self.fence_actions_for_close();
        if now < self.last_clock {self.fence(OwnerOutcome::Unknown,"workspace close clock rollback");}
        if now > self.pre_spawn + Duration::from_secs(195) {self.fence(OwnerOutcome::Unknown,"workspace close deadline exceeded");}
        if self.outcome==OwnerOutcome::Pending && (!self.local_finished || self.ledger.snapshot().status!=crate::continuation_measurement_ledger::LedgerStatus::Complete) {
            self.fence(OwnerOutcome::Unknown,"workspace closed before phase completed");
        }
        // There is no guarded transport worker in this mode. The actual host
        // cleanup covers the original source Job; post-GPUI still joins that
        // same HostOwner actor before the final report. Cleanup never clears
        // the failed/unknown measurement outcome.
        self.last_clock=self.last_clock.max(now);
        let source=self.workspace_source.as_mut().ok_or("prepared workspace source absent")?;
        source.drained=true;
        Ok(source.phase.as_mut().is_none_or(|phase|phase.drained(now)))
    }
    pub(crate) fn workspace_binding(&self)->Option<crate::continuation_measurement_ledger::ReceiptBinding>{
        self.measurement_is_work_finance().then(||self.ledger.binding())
    }
    pub(crate) fn start_prepared_workspace(
        &mut self, now:Instant, proof:&crate::continuation_measurement_code::CodeStartupProof,
        continuity:&crate::continuation_measurement_code::CodeStartupContinuity,
        work:&(crate::continuation_measurement_ledger::ViewIdentity,String,u64),
        finance:&(crate::continuation_measurement_ledger::ViewIdentity,String,u64),
    )->Result<(),String>{
        use crate::continuation_measurement_ledger::{OwnerRecord,ReadyReceipt,StartReceipt,PhaseAdmission};
        if !self.measurement_is_work_finance() || !self.measurement_startup_active() || !continuity.matches(proof) {
            return Err("prepared workspace startup ownership changed".into());
        }
        let at=self.project_startup(now).map_err(str::to_owned)?;
        let input=proof.evidence();
        if proof.origin()!=self.pre_spawn || input.handler_elapsed_ms>input.update_elapsed_ms || input.update_elapsed_ms>at ||
           input.text_sha256!=crate::continuation_measurement_contract::digest(crate::continuation_measurement_code::STARTUP_INPUT.as_bytes()){
            return Err("prepared workspace startup input mismatch".into());
        }
        let preparation=self.ledger.prepared_work_finance_plan().ok_or("workspace plan absent")?.preparation_sha256().to_owned();
        let ready=self.ledger.prepare_owner_record(OwnerRecord::Startup(proof))?;
        self.ledger.admit_ready(at,ReadyReceipt{observation:ready.observation(),view:input.owner.view.clone(),
            committed:true,trusted:true,visible:true,focused:true,editable:true}).map_err(|e|e.to_string())?;
        self.ledger.commit_owner_record(ready)?;
        let start=self.ledger.prepare_owner_record(OwnerRecord::PreparedWorkspaceStart{preparation:&preparation,work,finance})?;
        let observation=start.observation();
        self.start_prepared_local(now,StartReceipt{observation:observation.clone(),admission:PhaseAdmission::PreparedLocal}).map_err(str::to_owned)?;
        self.ledger.commit_owner_record(start)?;
        if let Some(phase)=self.workspace_source.as_mut().and_then(|source|source.phase.as_mut()){
            if let Some(origin)=self.ledger.snapshot().phase_origin_ms {
                phase.started(&self._profile,origin,&observation,now);
            }
        }
        Ok(())
    }
    pub(crate) fn measurement_startup_active(&self) -> bool {
        if self.measurement_is_idle() || self.measurement_is_work_finance() {return self.ui_origin.is_none() && self.outcome==OwnerOutcome::Pending && !self.close_requested && !self.action_fenced;}
        if self.measurement_is_guarded() {
            self.measurement_guarded_attachable() && self.admitted_armed_hash().is_some() && !self.transport.snapshot().operation_pending && match &self.transport {MeasurementSource::Guarded(t)=>!t.ready_committed(),_=>false}
        } else {self.measurement_operator_startup_active()}
    }
    pub(crate) fn measurement_startup_configuration(&mut self, now:Instant) -> Result<(crate::continuation_measurement_contract::ValidatedMeasurementPlan,Instant), &'static str> {
        if self.measurement_is_work_finance(){
            self.check_startup(now)?;
            return Ok((self.ledger.prepared_work_finance_plan().ok_or("prepared Work and Finance plan unavailable")?.clone(),self.pre_spawn));
        }
        if self.measurement_is_idle() {self.check_startup(now)?;Ok((self.idle.as_ref().unwrap().plan.clone(),self.pre_spawn))} else if self.measurement_is_guarded() {self.measurement_guarded_configuration(now)} else {self.measurement_mixed_startup_configuration(now)}
    }
    pub(crate) fn measurement_guarded_attachable(&self) -> bool {
        matches!(self.transport, MeasurementSource::Guarded(_)) && self.outcome==OwnerOutcome::Pending && self.ui_origin.is_none() && !self.action_fenced && !self.close_requested
    }
    pub(crate) fn measurement_guarded_run_configuration(&self) -> Result<(crate::continuation_measurement_contract::ValidatedMeasurementPlan,Instant,u64), &'static str> {
        if self.outcome!=OwnerOutcome::Pending || self.close_requested || self.ui_origin.is_none() || self.transport.snapshot().state!=State::Running || self.transport.snapshot().operation_pending {return Err("guarded run unavailable");}
        let origin=self.ledger.snapshot().phase_origin_ms.ok_or("guarded phase origin unavailable")?;
        match &self.transport {MeasurementSource::Guarded(t)=>Ok((t.plan_clone(),self.pre_spawn,origin)),_=>Err("guarded run unavailable")}
    }
    pub(crate) fn measurement_guarded_configuration(&mut self, now:Instant) -> Result<(crate::continuation_measurement_contract::ValidatedMeasurementPlan,Instant), &'static str> {
        if !self.measurement_guarded_attachable() {return Err("guarded startup unavailable");}
        self.check_startup(now)?;
        match &self.transport { MeasurementSource::Guarded(t)=>Ok((t.plan_clone(),self.pre_spawn)), _=>Err("guarded startup unavailable") }
    }
    // Advance the actual fixed-slot worker without blocking the UI. A true result
    // indicates a newly admitted ARMED record; it cannot be replayed.
    pub(crate) fn measurement_guarded_source_tick(&mut self, now:Instant) -> Result<bool, &'static str> {
        if !self.measurement_guarded_attachable() {return Err("guarded startup unavailable");}
        let had=self.admitted_armed_hash().is_some();
        self.poll_startup(now)?;
        self.sync_source()?;
        if !had && self.admitted_armed_hash().is_some() {return Ok(true);}
        let snapshot=self.transport.snapshot();
        if !had && !snapshot.operation_pending {
            let deadline=self.pre_spawn.checked_add(Duration::from_secs(60)).ok_or("deadline overflow")?;
            if self.transport.try_read(PhaseReceiptSlot::Armed,now,deadline).is_err(){self.fence(OwnerOutcome::Unknown,"armed read unavailable");return Err("armed read unavailable");}
        }
        Ok(false)
    }
    pub(crate) fn measurement_guarded_ready(&mut self, now:Instant, proof:&crate::continuation_measurement_code::CodeStartupProof, continuity:&crate::continuation_measurement_code::CodeStartupContinuity) -> Result<(), String> {
        use crate::continuation_measurement_ledger::{OwnerRecord,ReadyReceipt};
        if !self.measurement_guarded_attachable() || self.admitted_armed_hash().is_none() || self.transport.snapshot().operation_pending {return Err("guarded ARMED unavailable".into());}
        let now=Instant::now().max(now);
        let at=self.project_startup(now).map_err(str::to_owned)?;
        let input=proof.evidence();
        if proof.origin()!=self.pre_spawn || !continuity.matches(proof) || input.handler_elapsed_ms>input.update_elapsed_ms || input.update_elapsed_ms>at || input.action_id!="startup" || input.text_sha256!=crate::continuation_measurement_contract::digest(crate::continuation_measurement_code::STARTUP_INPUT.as_bytes()) {self.measurement_mixed_startup_failed();return Err("guarded startup proof invalid".into());}
        let prepared=match self.ledger.prepare_owner_record(OwnerRecord::Startup(proof)) {Ok(value)=>value,Err(error)=>{self.measurement_mixed_startup_failed();return Err(error);}};
        let ready=ReadyReceipt{observation:prepared.observation(),view:input.owner.view.clone(),trusted:true,committed:true,visible:true,focused:true,editable:true};
        if let Err(error)=self.ledger.admit_ready(at,ready){self.measurement_mixed_startup_failed();return Err(error.to_string());}
        let hash=prepared.observation().receipt_sha256.clone();
        if let Err(error)=self.ledger.commit_owner_record(prepared){self.measurement_mixed_startup_failed();return Err(error);}
        let deadline=self.pre_spawn.checked_add(Duration::from_secs(60)).ok_or("deadline overflow")?;
        if self.transport.guarded_mut().and_then(|t|t.try_publish_ready(&hash,now,deadline)).is_err(){self.measurement_mixed_startup_failed();return Err("guarded READY publication unavailable".into());}
        Ok(())
    }
    pub(crate) fn measurement_guarded_active_tick(&mut self, now:Instant) -> Result<bool, &'static str> {
        if !matches!(self.transport,MeasurementSource::Guarded(_)) || self.outcome!=OwnerOutcome::Pending {return Err("guarded startup unavailable");}
        self.poll_startup(now)?;self.sync_source()?;
        let snapshot=self.transport.snapshot();
        if self.ui_origin.is_some() {
            let deadline=self.pre_spawn.checked_add(Duration::from_secs(60)).ok_or("deadline overflow")?;
            if now >= deadline && (snapshot.operation_pending || snapshot.state!=State::Running) {self.fence(OwnerOutcome::Unknown,"START commit deadline exceeded");return Err("START commit deadline exceeded");}
            return Ok(!snapshot.operation_pending && snapshot.state==State::Running);
        }
        if snapshot.operation_pending {return Ok(false);}
        let deadline=self.pre_spawn.checked_add(Duration::from_secs(60)).ok_or("deadline overflow")?;
        if self.admitted_active_hash().is_some() {self.start_active(now,deadline)?;return Ok(false);}
        if !self.transport.guarded_mut()?.ready_committed() {return Err("guarded READY unavailable");}
        if self.transport.try_read(PhaseReceiptSlot::Active,now,deadline).is_err(){self.fence(OwnerOutcome::Unknown,"active read unavailable");return Err("active read unavailable");}
        Ok(false)
    }
    // No Code transport or source worker exists on this closed profile.
    fn new_prepared_local(
        profile: Arc<PilotProfile>,
        ledger: MeasurementLedger,
        pre_spawn: Instant,
    ) -> Option<Self> {
        if !ledger.mixed_prepared_local()
            || ledger.snapshot().status
                != crate::continuation_measurement_ledger::LedgerStatus::Waiting
            || ledger.snapshot().phase_origin_ms.is_some()
            || ledger.snapshot().event_count != 0
        {
            return None;
        }
        Some(Self {
            _profile: profile,
            #[cfg(windows)]
            _prepared_source: None,
            prepared_editor_target: None,
            idle: None,
            workspace_source: None,
            transport: MeasurementSource::PreparedLocal,
            ledger,
            pre_spawn,
            last_clock: pre_spawn,
            startup_failed: false,
            ui_origin: None,
            action_fenced: false,
            close_requested: false,
            local_finished: false,
            source_terminal: None,
            next_failure_probe: None,
            source_closed: None,
            close_observation_deadline: None,
            close_observation_last: None,
            phase_start_receipt: None,
            phase_end_receipt: None,
            outcome: OwnerOutcome::Pending,
        })
    }
    // Production construction derives the target from the exact owned profile
    // and the validated plan, before any mixed workload source operation.
    pub(crate) fn new_prepared_local_verified(profile: Arc<PilotProfile>, ledger: MeasurementLedger, pre_spawn: Instant) -> Result<Self, String> {
        let preparation = ledger.mixed_preparation_sha256().ok_or("mixed prepared plan required")?;
        let target = measurement_verify_prepared_target(&profile, preparation)?;
        let mut owner = Self::new_prepared_local(profile, ledger, pre_spawn).ok_or("mixed local owner unavailable")?;
        owner.check_startup(Instant::now()).map_err(str::to_owned)?;
        owner.prepared_editor_target = Some(target);
        Ok(owner)
    }
    pub(crate) fn prepared_editor_target(&self) -> Option<&PreparedEditorTarget> { self.prepared_editor_target.as_ref() }
    #[cfg(test)]
    pub(crate) fn new_prepared_local_fixture(
        profile: Arc<PilotProfile>,
        ledger: MeasurementLedger,
        pre_spawn: Instant,
    ) -> Option<Self> {
        Self::new_prepared_local(profile, ledger, pre_spawn)
    }
    fn start_prepared_local(
        &mut self,
        now: Instant,
        receipt: crate::continuation_measurement_ledger::StartReceipt,
    ) -> Result<(), &'static str> {
        if !matches!(self.transport, MeasurementSource::PreparedLocal)
            || !(self.ledger.mixed_prepared_local() || self.measurement_is_work_finance())
            || self.ui_origin.is_some()
            || self.action_fenced
            || self.outcome != OwnerOutcome::Pending
            || !matches!(
                receipt.admission,
                crate::continuation_measurement_ledger::PhaseAdmission::PreparedLocal
            )
        {
            return Err("PreparedLocal start fenced");
        }
        let at = self.project_startup(now)?;
        let start = match self.ledger.start_phase(at, receipt) {
            Ok(start) => start,
            Err(_) => {
                self.fence(OwnerOutcome::Failed, "PreparedLocal ledger start");
                return Err("PreparedLocal ledger start");
            }
        };
        if start.into_guarded_receipt().is_some() {
            self.fence(OwnerOutcome::Unknown, "unexpected guarded receipt");
            return Err("unexpected guarded receipt");
        }
        self.ui_origin = Some(now);
        Ok(())
    }
    #[cfg(test)]
    pub(crate) fn start_prepared_local_fixture(
        &mut self,
        now: Instant,
    ) -> Result<(), &'static str> {
        use crate::continuation_measurement_ledger::{Observation, PhaseAdmission, StartReceipt};
        let receipt = StartReceipt {
            observation: Observation {
                binding: self.ledger.binding(),
                observation_id: "synthetic-local-start".into(),
                sequence: 2,
                unknown: false,
                receipt_sha256: "d".repeat(64),
            },
            admission: PhaseAdmission::PreparedLocal,
        };
        self.start_prepared_local(now, receipt)
    }
    fn fence(&mut self, outcome: OwnerOutcome, reason: &'static str) {
        if let Some(idle)=&mut self.idle {idle.mark_failed();}
        if self.outcome == OwnerOutcome::Pending {
            self.outcome = outcome;
        }
        self.action_fenced = true;
        let _ = self.ledger.fail(reason);
    }
    // Lend the same owner-held ledger only during its original active window.
    pub(crate) fn with_mixed_active<R>(&mut self, now: Instant, run: impl FnOnce(u64, &mut MeasurementLedger) -> Result<R, String>) -> Result<Option<R>, String> {
        if !self.ledger.mixed_prepared_local(){return Err("mixed active owner unavailable".into());}
        self.with_prepared_active(now,run)
    }
    pub(crate) fn with_prepared_active<R>(&mut self,now:Instant,run:impl FnOnce(u64,&mut MeasurementLedger)->Result<R,String>)->Result<Option<R>,String>{
        if !matches!(self.transport, MeasurementSource::PreparedLocal) || !(self.ledger.mixed_prepared_local() || self.measurement_is_work_finance()) || self.outcome != OwnerOutcome::Pending || self.close_requested || self.ui_origin.is_none() { return Err("mixed active owner unavailable".into()); }
        if !self.within_action_window(now).map_err(str::to_owned)? { return Ok(None); }
        let projected = match now.checked_duration_since(self.pre_spawn).and_then(|d| u64::try_from(d.as_millis()).ok()) {
            Some(value) => value,
            None => { self.fence(OwnerOutcome::Unknown, "mixed clock projection unavailable"); return Err("mixed clock projection unavailable".into()); }
        };
        match run(projected, &mut self.ledger) {
            Ok(value) => {
                if let Some(phase)=self.workspace_source.as_mut().and_then(|source|source.phase.as_mut()){
                    phase.last_action(&self._profile,&self.ledger,now);
                }
                Ok(Some(value))
            },
            Err(error) => { self.fence(OwnerOutcome::Unknown, "mixed action consumer unresolved"); Err(error) }
        }
    }
    pub(crate) fn with_guarded_active<R>(&mut self, now: Instant, run: impl FnOnce(u64, &mut MeasurementLedger) -> Result<R, String>) -> Result<Option<R>, String> {
        if !matches!(self.transport, MeasurementSource::Guarded(_)) || self.outcome != OwnerOutcome::Pending || self.close_requested || self.ui_origin.is_none() {return Err("guarded active owner unavailable".into());}
        self.poll_startup(now).map_err(str::to_owned)?;
        // A just-admitted source failure must fence with its actual outcome
        // before the generic running-state guard examines the transport.
        self.sync_source().map_err(str::to_owned)?;
        if !self.within_action_window(now).map_err(str::to_owned)? {return Ok(None);}
        let projected=match now.checked_duration_since(self.pre_spawn).and_then(|d|u64::try_from(d.as_millis()).ok()) {Some(value)=>value,None=>{self.fence(OwnerOutcome::Unknown,"guarded clock projection unavailable");return Err("guarded clock projection unavailable".into());}};
        match run(projected,&mut self.ledger) {Ok(value)=>Ok(Some(value)),Err(error)=>{self.fence(OwnerOutcome::Unknown,"guarded action consumer unresolved");Err(error)}}
    }
    // Poll the next fixed checkpoint in source order. Source reads share the
    // worker but never block due UI actions; terminal has the original UI bound.
    pub(crate) fn measurement_guarded_progress_tick(&mut self, now:Instant) -> Result<bool, &'static str> {
        if !matches!(self.transport,MeasurementSource::Guarded(_)) || self.outcome!=OwnerOutcome::Pending {return Err("guarded progress unavailable");}
        self.poll_startup(now)?;self.sync_source()?;
        let origin=self.ui_origin.ok_or("guarded origin unavailable")?;
        let elapsed=now.checked_duration_since(origin).ok_or("clock rollback")?;
        let duration=self.ledger.snapshot().active_window_duration_ms;
        let deadline=duration.checked_add(5000).and_then(|ms|origin.checked_add(Duration::from_millis(ms))).ok_or("phase deadline overflow")?;
        if now>deadline && self.transport.snapshot().state!=State::Terminal {self.fence(OwnerOutcome::Unknown,"source terminal deadline");return Err("source terminal deadline");}
        let snapshot=self.transport.snapshot();
        if snapshot.state==State::Terminal {return Ok(true);}
        if snapshot.operation_pending {return Ok(false);}
        for index in 0..(duration/10000) {
            let slot=PhaseReceiptSlot::Checkpoint(index as u8);
            if elapsed>=Duration::from_millis((index+1)*10000) && self.transport.admitted_source_hash(slot).is_none() {
                if self.transport.try_read(slot,now,deadline).is_err(){self.fence(OwnerOutcome::Unknown,"checkpoint read unavailable");return Err("checkpoint read unavailable");}
                return Ok(false);
            }
        }
        if snapshot.state==State::Running && elapsed<Duration::from_millis(duration) && self.next_failure_probe.is_none_or(|next|now>=next) {
            self.next_failure_probe=now.checked_add(Duration::from_secs(1));
            if self.next_failure_probe.is_none() {self.fence(OwnerOutcome::Unknown,"failure probe clock overflow");return Err("failure probe clock overflow");}
            if self.transport.try_read(PhaseReceiptSlot::Failure,now,deadline).is_err(){self.fence(OwnerOutcome::Unknown,"failure read unavailable");return Err("failure read unavailable");}
            return Ok(false);
        }
        if snapshot.state==State::AwaitTerminal {
            let slot=if self.transport.admitted_source_hash(PhaseReceiptSlot::Guard).is_none(){PhaseReceiptSlot::Guard}else{PhaseReceiptSlot::Terminal};
            if self.transport.try_read(slot,now,deadline).is_err(){self.fence(OwnerOutcome::Unknown,"terminal read unavailable");return Err("terminal read unavailable");}
        }
        Ok(false)
    }
    pub(crate) fn measurement_guarded_finish(&mut self, now:Instant) -> Result<bool, &'static str> {
        if !matches!(self.transport, MeasurementSource::Guarded(_)) {return Err("guarded finish unavailable");}
        self.poll_startup(now)?;self.sync_source()?;
        if self.phase_end_receipt.is_some() {return Ok(true);}
        if self.transport.snapshot().operation_pending {return Ok(false);}
        let origin=self.ui_origin.ok_or("guarded origin unavailable")?;
        let deadline=self.ledger.snapshot().active_window_duration_ms.checked_add(5000).and_then(|ms|origin.checked_add(Duration::from_millis(ms))).ok_or("phase deadline overflow")?;
        self.finish_phase(now,deadline)
    }
    // Controlled ledger used only by shell integration tests, not production readiness.
    #[cfg(test)]
    pub(crate) fn measurement_seed_running_input_fixture(&mut self, ledger: MeasurementLedger) {
        self.ledger = ledger; self.ui_origin = self.pre_spawn.checked_add(Duration::from_millis(2)); self.last_clock = self.pre_spawn;
    }
    // Startup diagnostic is applicable only before the original local phase origin.
    pub(crate) fn measurement_operator_startup_active(&self) -> bool {
        matches!(self.transport, MeasurementSource::PreparedLocal) && self.ledger.mixed_prepared_local() && self.ui_origin.is_none() && self.outcome == OwnerOutcome::Pending && !self.action_fenced && !self.close_requested
    }
    // A diagnostic caller may query only the already-started retained local owner.
    pub(crate) fn measurement_operator_active(&self) -> bool {
        matches!(self.transport, MeasurementSource::PreparedLocal) && self.ledger.mixed_prepared_local() && self.ui_origin.is_some() && self.outcome == OwnerOutcome::Pending && !self.action_fenced && !self.close_requested
    }
    pub(crate) fn measurement_mixed_attachable(&self) -> bool {
        matches!(self.transport, MeasurementSource::PreparedLocal) && self.ledger.mixed_prepared_local() && self.outcome == OwnerOutcome::Pending && self.ui_origin.is_none() && !self.action_fenced && !self.close_requested
    }
    // Once an acquired startup route fails, no inspection or retry can rearm it.
    pub(crate) fn measurement_consumer_failed(&mut self, reason: &'static str) {
        self.fence(OwnerOutcome::Unknown, reason);
    }
    pub(crate) fn measurement_mixed_startup_failed(&mut self) {
        self.startup_failed = true;
        self.fence(OwnerOutcome::Unknown, "mixed startup route failed");
    }
    // Configuration comes from this same retained owner and original clock.
    pub(crate) fn measurement_mixed_startup_configuration(&mut self, now: Instant)
        -> Result<(crate::continuation_measurement_contract::ValidatedMeasurementPlan, Instant), &'static str> {
        if !self.measurement_mixed_attachable() { return Err("mixed startup owner unavailable"); }
        self.check_startup(now)?;
        let plan = self.ledger.measurement_mixed_startup_plan().ok_or("mixed startup plan unavailable")?;
        Ok((plan, self.pre_spawn))
    }
    // Derive the pre-origin Work route only from this validated owner and plan.
    pub(crate) fn measurement_mixed_editor_preparation(&mut self, now: Instant) -> Result<(crate::continuation_measurement_contract::MeasurementAction, crate::continuation_measurement_ledger::ReceiptBinding, PreparedEditorTarget), &'static str> {
        if !self.measurement_mixed_attachable() { return Err("mixed startup owner unavailable"); }
        self.check_startup(now)?;
        let action = self.ledger.measurement_mixed_startup_plan().and_then(|plan| plan.actions().first().cloned()).ok_or("mixed editor action unavailable")?;
        if action.operation != crate::continuation_measurement_contract::MeasurementOperation::EditorOpen { return Err("mixed editor action mismatch"); }
        let target = self.prepared_editor_target.clone().ok_or("verified prepared target unavailable")?;
        Ok((action, self.ledger.binding(), target))
    }
    // The caller supplies a synchronous, source-backed recheck of all required
    // current surfaces; no ledger transition occurs while they are still pending.
    pub(crate) fn measurement_mixed_start<F>(&mut self, now: Instant,
        proof: &crate::continuation_measurement_code::CodeStartupProof, witness: F) -> Result<bool, String>
    where F: FnOnce() -> Result<Option<(crate::continuation_measurement_ledger::MixedStartWitness, crate::continuation_measurement_code::CodeStartupContinuity)>, String> {
        use crate::continuation_measurement_ledger::{OwnerRecord, PhaseAdmission, ReadyReceipt, StartReceipt};
        if !self.measurement_mixed_attachable() { return Err("mixed startup owner unavailable".into()); }
        self.check_startup(now).map_err(str::to_owned)?;
        if proof.origin() != self.pre_spawn { self.measurement_mixed_startup_failed(); return Err("mixed startup proof clock mismatch".into()); }
        let checked = witness();
        // The original startup deadline also covers the source recheck itself.
        let at_instant = Instant::now().max(now);
        let at = self.project_startup(at_instant).map_err(str::to_owned)?;
        let (witness, continuity) = match checked {
            Ok(Some(pair)) => pair,
            Ok(None) => return Ok(false),
            Err(error) => { self.measurement_mixed_startup_failed(); return Err(error); }
        };
        if !continuity.matches(proof) || !witness.valid() { self.measurement_mixed_startup_failed(); return Err("invalid current mixed startup witness".into()); }
        let editor = witness.editor.facts();
        let first_action = self.ledger.measurement_mixed_startup_plan().and_then(|plan| plan.actions().first().cloned());
        if editor.phase != self.ledger.binding() || first_action.as_ref().is_none_or(|action|
            action.id != editor.action_id || action.operation != crate::continuation_measurement_contract::MeasurementOperation::EditorOpen) {
            self.measurement_mixed_startup_failed(); return Err("prepared editor phase or action mismatch".into());
        }
        let matches_prepared = self.prepared_editor_target.as_ref().is_some_and(|target|
            target.item_id == editor.item_id && target.kind == editor.kind && target.revision == editor.saved_revision
                && target.document_sha256 == editor.document_sha256);
        if !matches_prepared { self.measurement_mixed_startup_failed(); return Err("current editor differs from prepared target".into()); }
        let input = proof.evidence();
        if proof.origin() != self.pre_spawn || input.handler_elapsed_ms > input.update_elapsed_ms || input.update_elapsed_ms > at
            || input.action_id != "startup" || input.text_sha256 != crate::continuation_measurement_contract::digest(crate::continuation_measurement_code::STARTUP_INPUT.as_bytes()) {
            self.measurement_mixed_startup_failed(); return Err("mixed startup proof does not match original clock".into());
        }
        let prepared = match self.ledger.prepare_owner_record(OwnerRecord::Startup(proof)) {
            Ok(value) => value, Err(error) => { self.measurement_mixed_startup_failed(); return Err(error); }
        };
        let ready = ReadyReceipt { observation: prepared.observation(), view: input.owner.view.clone(),
            trusted: true, committed: true, visible: true, focused: true, editable: true };
        if let Err(error) = self.ledger.admit_ready(at, ready) { self.measurement_mixed_startup_failed(); return Err(error.to_string()); }
        if let Err(error) = self.ledger.commit_owner_record(prepared) { self.measurement_mixed_startup_failed(); return Err(error); }
        let prepared = match self.ledger.prepare_owner_record(OwnerRecord::PreparedLocalStart(&witness)) {
            Ok(value) => value, Err(error) => { self.measurement_mixed_startup_failed(); return Err(error); }
        };
        let start = StartReceipt { observation: prepared.observation(), admission: PhaseAdmission::PreparedLocal };
        if let Err(error) = self.start_prepared_local(at_instant, start) { self.measurement_mixed_startup_failed(); return Err(error.into()); }
        if let Err(error) = self.ledger.commit_owner_record(prepared) { self.measurement_mixed_startup_failed(); return Err(error); }
        Ok(true)
    }
    pub(crate) fn measurement_mixed_prepare<F>(&mut self, now: Instant, prepare: F) -> Result<bool, String>
    where F: FnOnce() -> Result<bool, String> {
        if !self.measurement_mixed_attachable() { return Err("mixed preparation owner unavailable".into()); }
        self.check_startup(now).map_err(str::to_owned)?;
        match prepare() {
            Ok(ready) => Ok(ready),
            Err(error) => { self.fence(OwnerOutcome::Unknown, "mixed preparation outcome unknown"); Err(error) }
        }
    }
    pub(crate) fn check_startup(&mut self, now: Instant) -> Result<(), &'static str> {
        if self.startup_failed {
            return Err("startup fenced");
        }
        let elapsed = match now.checked_duration_since(self.pre_spawn) {
            Some(value) if now >= self.last_clock => value,
            _ => {
                self.startup_failed = true;
                self.fence(OwnerOutcome::Unknown, "clock rollback");
                return Err("clock rollback");
            }
        };
        self.last_clock = now;
        if elapsed > Duration::from_secs(60) {
            self.startup_failed = true;
            self.fence(OwnerOutcome::Unknown, "startup deadline exceeded");
            return Err("startup deadline exceeded");
        }
        Ok(())
    }
    #[cfg(test)]
    pub(crate) fn read_armed_fixture(
        &mut self,
        now: Instant,
        deadline: Instant,
    ) -> Result<(), &'static str> {
        self.check_startup(now)?;
        let fixed_deadline = self
            .pre_spawn
            .checked_add(Duration::from_secs(60))
            .ok_or("deadline overflow")?;
        self.transport
            .try_read(PhaseReceiptSlot::Armed, now, deadline.min(fixed_deadline))?;
        self.transport.settle_fixture(now, Duration::from_secs(2))
    }
    pub(crate) fn admitted_armed_hash(&self) -> Option<String> {
        self.transport.admitted_source_hash(PhaseReceiptSlot::Armed)
    }
    #[cfg(test)]
    pub(crate) fn new_fixture_late(
        profile: Arc<PilotProfile>,
        transport: MeasurementTransport,
        plan: crate::continuation_measurement_contract::ValidatedMeasurementPlan,
        phase: crate::continuation_measurement_ledger::PhaseOwner,
        pre_spawn: Instant,
        _constructed: Instant,
    ) -> Result<Self, &'static str> {
        let ledger = MeasurementLedger::new(plan, phase, 0).map_err(|_| "ledger construction")?;
        let mut owner = Self::new_fixture(profile, transport, ledger, pre_spawn);
        owner.check_startup(_constructed)?;
        Ok(owner)
    }
    #[cfg(test)]
    pub(crate) fn admit_ready_fixture(&mut self, now: Instant) -> Result<(), &'static str> {
        use crate::continuation_measurement_ledger::{Observation, ReadyReceipt, ViewIdentity};
        let at = self.project_startup(now)?;
        // Synthetic fixture facts do not confer real OS input authority.
        let receipt = ReadyReceipt {
            observation: Observation {
                binding: self.ledger.binding(),
                observation_id: "synthetic-startup".into(),
                sequence: 1,
                unknown: false,
                receipt_sha256: "c".repeat(64),
            },
            view: ViewIdentity {
                id: "code-history-composer".into(),
                epoch: 7,
            },
            trusted: true,
            committed: true,
            visible: true,
            focused: true,
            editable: true,
        };
        self.ledger
            .admit_ready(at, receipt)
            .map_err(|_| "ledger readiness")
    }
    fn project_startup(&mut self, now: Instant) -> Result<u64, &'static str> {
        self.check_startup(now)?;
        let duration = now
            .checked_duration_since(self.pre_spawn)
            .ok_or("clock rollback")?;
        u64::try_from(duration.as_millis()).map_err(|_| "clock projection overflow")
    }
    #[cfg(test)]
    pub(crate) fn ledger_projection_fixture(&mut self, now: Instant) -> Result<u64, &'static str> {
        self.project_startup(now)
    }
    // Fixture controls enqueue the real worker; the owner poll is still unavailable.
    #[cfg(test)]
    pub(crate) fn gate_next_fixture(
        &mut self,
        entered: std::sync::mpsc::SyncSender<()>,
        release: std::sync::mpsc::Receiver<()>,
    ) {
        self.transport.gate_next_fixture(entered, release);
    }
    #[cfg(test)]
    pub(crate) fn begin_armed_fixture(
        &mut self,
        now: Instant,
        deadline: Instant,
    ) -> Result<(), &'static str> {
        self.transport
            .try_read(PhaseReceiptSlot::Armed, now, deadline)
            .map(|_| ())
    }
    #[cfg(test)]
    pub(crate) fn worker_snapshot_fixture(
        &self,
    ) -> crate::continuation_measurement_transport::Snapshot {
        self.transport.snapshot()
    }
    fn poll_startup(&mut self, now: Instant) -> Result<(), &'static str> {
        if matches!(self.transport, MeasurementSource::PreparedLocal) {
            if let Some(origin) = self.ui_origin {
                let elapsed = match now
                    .checked_duration_since(origin)
                    .filter(|_| now >= self.last_clock)
                {
                    Some(value) => value,
                    None => {
                        self.fence(OwnerOutcome::Unknown, "clock rollback");
                        return Err("clock rollback");
                    }
                };
                self.last_clock = now;
                if !self.local_finished
                    && elapsed
                        > Duration::from_millis(
                            self.ledger
                                .snapshot()
                                .active_window_duration_ms
                                .saturating_add(5000),
                        )
                {
                    self.fence(OwnerOutcome::Unknown, "phase observation deadline");
                    return Err("phase observation deadline");
                }
                return Ok(());
            }
            return self.check_startup(now);
        }
        let clock = if let Some(origin) = self.ui_origin {
            match now.checked_duration_since(origin) {
                Some(elapsed) if now >= self.last_clock => {
                    self.last_clock = now;
                    // The END request is only committed after the actual worker
                    // succeeds and the transport validates the published bytes.
                    let end_committed = self.transport.ended_committed();
                    let allowance = self
                        .ledger
                        .snapshot()
                        .active_window_duration_ms
                        .checked_add(5000);
                    // Source/host drain have their own original deadlines, not the UI-END bound.
                    if end_committed
                        || allowance.is_some_and(|ms| elapsed <= Duration::from_millis(ms))
                    {
                        Ok(())
                    } else {
                        self.fence(OwnerOutcome::Unknown, "phase observation deadline");
                        Err("phase observation deadline")
                    }
                }
                _ => {
                    self.fence(OwnerOutcome::Unknown, "clock rollback");
                    Err("clock rollback")
                }
            }
        } else {
            self.check_startup(now)
        };
        // Poll even on deadline failure: retain and account for the actual pending worker.
        let worker = self.transport.poll(now);
        if worker.is_err() {
            self.fence(OwnerOutcome::Unknown, "worker outcome unknown");
        }
        clock.and(worker)
    }
    #[cfg(test)]
    pub(crate) fn poll_owner_fixture(&mut self, now: Instant) -> Result<(), &'static str> {
        self.poll_startup(now)
    }
    pub(crate) fn admitted_active_hash(&self) -> Option<String> {
        self.transport
            .admitted_source_hash(PhaseReceiptSlot::Active)
    }
    #[cfg(test)]
    pub(crate) fn publish_captured_ready_fixture(
        &mut self,
        bytes: &[u8],
        now: Instant,
        deadline: Instant,
    ) -> Result<(), &'static str> {
        self.transport
            .publish_captured_ready_fixture(bytes, now, deadline)?;
        self.transport.settle_fixture(now, Duration::from_secs(2))
    }
    #[cfg(test)]
    pub(crate) fn read_active_fixture(
        &mut self,
        now: Instant,
        deadline: Instant,
    ) -> Result<(), &'static str> {
        self.transport
            .try_read(PhaseReceiptSlot::Active, now, deadline)?;
        self.transport.settle_fixture(now, Duration::from_secs(2))
    }
    fn start_active(&mut self, now: Instant, deadline: Instant) -> Result<(), &'static str> {
        use crate::continuation_measurement_ledger::{Observation, PhaseAdmission, StartReceipt};
        if self.ui_origin.is_some() || self.outcome != OwnerOutcome::Pending {
            return Err("start fenced");
        }
        let snapshot = self.transport.snapshot();
        if snapshot.state != State::AwaitActive || snapshot.operation_pending {
            return Err("ACTIVE unavailable");
        }
        let active = self.admitted_active_hash().ok_or("ACTIVE unavailable")?;
        let at = self.project_startup(now)?;
        let fixed_deadline = self
            .pre_spawn
            .checked_add(Duration::from_secs(60))
            .ok_or("deadline overflow")?;
        let receipt = StartReceipt {
            observation: Observation {
                binding: self.ledger.binding(),
                observation_id: "admitted-source-active".into(),
                sequence: 2,
                unknown: false,
                receipt_sha256: active.clone(),
            },
            admission: PhaseAdmission::GuardedCodeActive {
                active_sha256: active.clone(),
                first_payloads: 4,
            },
        };
        let started = match self.ledger.start_phase(at, receipt) {
            Ok(started) => started,
            Err(_) => {
                self.fence(OwnerOutcome::Failed, "ledger start failed");
                return Err("ledger start");
            }
        };
        let bytes = match started.into_guarded_receipt() {
            Some(bytes) => bytes,
            None => {
                self.fence(OwnerOutcome::Failed, "guarded receipt absent");
                return Err("guarded receipt absent");
            }
        };
        let receipt_hash = crate::continuation_measurement_contract::digest(&bytes);
        self.phase_start_receipt = Some(bytes);
        if self
            .transport
            .try_publish_started(&receipt_hash, now, deadline.min(fixed_deadline))
            .is_err()
        {
            self.fence(OwnerOutcome::Failed, "started publication failed");
            return Err("started publication failed");
        }
        self.ui_origin = Some(now);
        Ok(())
    }
    #[cfg(test)]
    pub(crate) fn start_active_fixture(
        &mut self,
        now: Instant,
        deadline: Instant,
    ) -> Result<(), &'static str> {
        self.start_active(now, deadline)
    }
    #[cfg(test)]
    pub(crate) fn settle_started_fixture(&mut self, now: Instant) -> Result<(), &'static str> {
        let result = self.transport.settle_fixture(now, Duration::from_secs(2));
        if result.is_err() {
            self.fence(OwnerOutcome::Unknown, "started result unknown");
        }
        result
    }
    #[cfg(test)]
    pub(crate) fn ledger_snapshot_fixture(
        &self,
    ) -> crate::continuation_measurement_ledger::LedgerSnapshot {
        self.ledger.snapshot()
    }
    fn within_action_window(&mut self, now: Instant) -> Result<bool, &'static str> {
        if self.outcome != OwnerOutcome::Pending {
            return Err("owner fenced");
        }
        if !matches!(self.transport, MeasurementSource::PreparedLocal) {
            let snapshot = self.transport.snapshot();
            if snapshot.state != State::Running {
                return Err("STARTED not committed");
            }
        }
        let origin = self.ui_origin.ok_or("ACTIVE unavailable")?;
        let elapsed = match now.checked_duration_since(origin) {
            Some(value) if now >= self.last_clock => value,
            _ => {
                self.fence(OwnerOutcome::Unknown, "clock rollback");
                return Err("clock rollback");
            }
        };
        self.last_clock = now;
        if elapsed >= Duration::from_millis(self.ledger.snapshot().active_window_duration_ms) {
            self.action_fenced = true;
        }
        Ok(!self.action_fenced)
    }
    #[cfg(test)]
    pub(crate) fn within_action_window_fixture(
        &mut self,
        now: Instant,
    ) -> Result<bool, &'static str> {
        self.within_action_window(now)
    }
    #[cfg(test)]
    pub(crate) fn read_slot_fixture(
        &mut self,
        slot: PhaseReceiptSlot,
        now: Instant,
        deadline: Instant,
    ) -> Result<(), &'static str> {
        self.transport.try_read(slot, now, deadline)?;
        self.transport.settle_fixture(now, Duration::from_secs(2))
    }
    #[cfg(test)]
    pub(crate) fn captured_started_fixture(
        &mut self,
        raw: &[u8],
        now: Instant,
        deadline: Instant,
    ) -> Result<(), &'static str> {
        self.transport
            .publish_captured_started_fixture(raw, now, deadline)?;
        self.transport.settle_fixture(now, Duration::from_secs(2))
    }
    #[cfg(test)]
    pub(crate) fn captured_ended_fixture(
        &mut self,
        raw: &[u8],
        now: Instant,
        deadline: Instant,
    ) -> Result<(), &'static str> {
        self.transport
            .publish_captured_ended_fixture(raw, now, deadline)?;
        self.transport.settle_fixture(now, Duration::from_secs(2))
    }
    // The caller is the existing lifecycle owner; this does not admit identity or readiness.
    pub(crate) fn begin_source_close_observation(
        &mut self,
        now: Instant,
        deadline: Instant,
    ) -> Result<(), &'static str> {
        if now < self.last_clock {
            self.fence(OwnerOutcome::Unknown, "source close clock rollback");
            return Err("source close clock rollback");
        }
        if self.outcome != OwnerOutcome::Pending
            || self.close_observation_deadline.is_some()
            || self.transport.snapshot().state != State::Terminal
            || self.transport.snapshot().operation_pending
            || self.source_closed.is_some()
        {
            return Err("source close observation unavailable");
        }
        if deadline < now {
            self.fence(OwnerOutcome::Unknown, "source close deadline");
            return Err("source close deadline");
        }
        self.fence_actions_for_close();
        self.last_clock = now;
        self.close_observation_deadline = Some(deadline);
        self.close_observation_last = Some(now);
        Ok(())
    }
    // One bounded poll or enqueue per call. A completed Pending read yields to a later tick.
    pub(crate) fn poll_source_close_observation(
        &mut self,
        now: Instant,
    ) -> Result<(), &'static str> {
        let deadline = self
            .close_observation_deadline
            .ok_or("source close observation unavailable")?;
        let rollback =
            now < self.last_clock || self.close_observation_last.is_some_and(|last| now < last);
        // Once admitted, source evidence does not expire, although clocks must remain monotonic.
        let timed_out = self.source_closed.is_none() && now > deadline;
        if rollback || timed_out {
            self.fence(
                OwnerOutcome::Unknown,
                if rollback {
                    "source close clock rollback"
                } else {
                    "source close deadline"
                },
            );
        } else {
            self.last_clock = now;
            self.close_observation_last = Some(now);
        }
        if self.transport.snapshot().operation_pending {
            let worker = self.transport.poll(now);
            let source = self.sync_source();
            if worker.is_err() {
                self.fence(OwnerOutcome::Unknown, "source close worker unknown");
            }
            if self.outcome != OwnerOutcome::Pending {
                return Err("source close observation unresolved");
            }
            return worker.and(source);
        }
        if self.outcome != OwnerOutcome::Pending {
            return Err("source close observation unresolved");
        }
        if self.source_closed.is_some() {
            return Ok(());
        }
        if self.transport.snapshot().state != State::Terminal {
            return Err("source close source unavailable");
        }
        if self
            .transport
            .try_read(PhaseReceiptSlot::SourceClosed, now, deadline)
            .is_err()
        {
            let _ = self.sync_source();
            self.fence(OwnerOutcome::Unknown, "source close worker unavailable");
            return Err("source close worker unavailable");
        }
        Ok(())
    }
    #[cfg(test)]
    pub(crate) fn begin_source_close_fixture(
        &mut self,
        now: Instant,
        deadline: Instant,
    ) -> Result<(), &'static str> {
        self.begin_source_close_observation(now, deadline)
    }
    #[cfg(test)]
    pub(crate) fn poll_source_close_fixture(&mut self, now: Instant) -> Result<(), &'static str> {
        self.poll_source_close_observation(now)
    }
    // Fence actions independently of source drain: SourceClosed still uses this worker.
    pub(crate) fn fence_actions_for_close(&mut self) {
        self.close_requested = true;
        self.action_fenced = true;
    }
    // Nonblocking. Source terminal alone cannot authorize worker stop.
    pub(crate) fn retire_after_source_drain(&mut self, now: Instant) -> Result<bool, &'static str> {
        self.fence_actions_for_close();
        if let Some(idle)=&self.idle {return Ok(idle.drain_confirmed());}
        if self.measurement_is_work_finance() {return Ok(self.workspace_source.as_ref().is_some_and(|source|source.drained));}
        if matches!(self.transport, MeasurementSource::PreparedLocal) {
            if now < self.last_clock {
                self.fence(OwnerOutcome::Unknown, "local close clock rollback");
                return Err("local close clock rollback");
            }
            self.last_clock = now;
            return if self.outcome == OwnerOutcome::Pending {
                Ok(true)
            } else {
                Err("measurement outcome unresolved")
            };
        }
        let _ = self.sync_source();
        let state = self.transport.snapshot().state;
        if self.source_closed.is_none()
            && self.outcome == OwnerOutcome::Pending
            && !matches!(state, State::Failed | State::Unknown | State::Stopped)
        {
            return Ok(false);
        }
        self.transport.stop();
        if self.transport.snapshot().operation_pending {
            if self.transport.poll(now).is_err() {
                self.fence(OwnerOutcome::Unknown, "worker settlement unknown");
            }
            if self.transport.snapshot().operation_pending {
                return Ok(false);
            }
        }
        let joined = self.retire_worker()?;
        if self.outcome != OwnerOutcome::Pending {
            return Err("measurement outcome unresolved");
        }
        Ok(joined)
    }
    fn sync_source(&mut self) -> Result<(), &'static str> {
        // Source observations remain separate from overall disposition and cleanup.
        let terminal = self
            .transport
            .admitted_source_hash(PhaseReceiptSlot::Terminal);
        let closed = self
            .transport
            .admitted_source_hash(PhaseReceiptSlot::SourceClosed);
        if terminal
            .as_ref()
            .zip(self.source_terminal.as_ref())
            .is_some_and(|(a, b)| a != b)
            || closed
                .as_ref()
                .zip(self.source_closed.as_ref())
                .is_some_and(|(a, b)| a != b)
        {
            self.fence(OwnerOutcome::Failed, "source observation changed");
            return Err("source observation changed");
        }
        if terminal.is_some() {
            self.source_terminal = terminal;
        }
        if closed.is_some() {
            self.source_closed = closed;
        }
        match self.transport.snapshot().state {
            State::Failed => {
                self.fence(OwnerOutcome::Failed, "source failed");
                Err("source failed")
            }
            State::Unknown => {
                self.fence(OwnerOutcome::Unknown, "source unknown");
                Err("source unknown")
            }
            _ => Ok(()),
        }
    }
    #[cfg(test)]
    pub(crate) fn sync_source_fixture(&mut self) -> Result<(), &'static str> {
        self.sync_source()
    }
    #[cfg(test)]
    pub(crate) fn source_terminal_fixture(&self) -> Option<String> {
        self.source_terminal.clone()
    }
    #[cfg(test)]
    pub(crate) fn overall_pending_fixture(&self) -> bool {
        self.outcome == OwnerOutcome::Pending
    }
    #[cfg(test)]
    pub(crate) fn action_fenced_fixture(&self) -> bool {
        self.action_fenced
    }
    #[cfg(test)]
    pub(crate) fn stop_owner_fixture(&mut self) {
        self.action_fenced = true;
        self.transport.stop();
    }
    #[cfg(test)]
    pub(crate) fn wrong_id_next_worker_fixture(&mut self) {
        self.transport.fault_next_fixture(
            crate::continuation_measurement_transport::FixtureWorkerFault::WrongId,
        );
    }
    #[cfg(test)]
    pub(crate) fn outcome_fixture(&self) -> &'static str {
        match self.outcome {
            OwnerOutcome::Pending => "pending",
            OwnerOutcome::Failed => "failed",
            OwnerOutcome::Unknown => "unknown",
        }
    }
    #[cfg(test)]
    pub(crate) fn phase_start_receipt_fixture(&self) -> Option<&[u8]> {
        self.phase_start_receipt.as_deref()
    }
    #[cfg(test)]
    pub(crate) fn ledger_mut_fixture(&mut self) -> &mut MeasurementLedger {
        &mut self.ledger
    }
    pub(crate) fn measurement_mixed_finish(&mut self, now: Instant) -> Result<bool, &'static str> {
        if !matches!(self.transport, MeasurementSource::PreparedLocal) || !(self.ledger.mixed_prepared_local() || self.measurement_is_work_finance()) {
            return Err("prepared local finish unavailable");
        }
        let origin = self.ui_origin.ok_or("local origin unavailable")?;
        let deadline = match self.ledger.snapshot().active_window_duration_ms.checked_add(5000)
            .and_then(|ms| origin.checked_add(Duration::from_millis(ms))) {
                Some(deadline) => deadline,
                None => { self.fence(OwnerOutcome::Unknown, "phase deadline overflow"); return Err("phase deadline overflow"); }
            };
        self.finish_phase(now, deadline)
    }
    fn finish_phase(
        &mut self,
        now: Instant,
        requested_deadline: Instant,
    ) -> Result<bool, &'static str> {
        if self.outcome != OwnerOutcome::Pending || self.phase_end_receipt.is_some() {
            return Err("end fenced");
        }
        if matches!(self.transport, MeasurementSource::PreparedLocal) {
            if self.local_finished || self.close_requested {
                return Err("local end fenced");
            }
            let origin = self.ui_origin.ok_or("local origin unavailable")?;
            let elapsed = match now
                .checked_duration_since(origin)
                .filter(|_| now >= self.last_clock)
            {
                Some(value) => value,
                None => {
                    self.fence(OwnerOutcome::Unknown, "clock rollback");
                    return Err("clock rollback");
                }
            };
            if elapsed < Duration::from_millis(self.ledger.snapshot().active_window_duration_ms) {
                return Ok(false);
            }
            let allowance = self
                .ledger
                .snapshot()
                .active_window_duration_ms
                .checked_add(5000)
                .and_then(|ms| origin.checked_add(Duration::from_millis(ms)));
            let fixed_deadline = match allowance {
                Some(value) => value,
                None => {
                    self.fence(OwnerOutcome::Unknown, "phase deadline overflow");
                    return Err("phase deadline overflow");
                }
            };
            if now > requested_deadline.min(fixed_deadline) {
                self.fence(OwnerOutcome::Unknown, "phase observation deadline");
                return Err("phase observation deadline");
            }
            let projected = now
                .checked_duration_since(self.pre_spawn)
                .and_then(|d| u64::try_from(d.as_millis()).ok())
                .ok_or("clock projection unavailable")?;
            self.last_clock = now;
            self.action_fenced = true;
            if let Some(phase)=self.workspace_source.as_mut().and_then(|source|source.phase.as_mut()){
                phase.before_end(now);
            }
            return match self.ledger.request_finish(projected) {
                Ok(crate::continuation_measurement_ledger::FinishState::Complete { .. }) => {
                    self.local_finished = true;
                    if let Some(phase)=self.workspace_source.as_mut().and_then(|source|source.phase.as_mut()){
                        phase.ended(&self._profile,self.ledger.snapshot(),now);
                    }
                    Ok(true)
                }
                Ok(_) => Ok(false),
                Err(_) => {
                    self.fence(OwnerOutcome::Failed, "local ledger end failed");
                    Err("local ledger end failed")
                }
            };
        }
        let snapshot = self.transport.snapshot();
        if snapshot.state != State::Running || snapshot.operation_pending {
            return Err("worker not ready for end");
        }
        let origin = self.ui_origin.ok_or("ACTIVE unavailable")?;
        let elapsed = match now.checked_duration_since(origin) {
            Some(value) if now >= self.last_clock => value,
            _ => {
                self.fence(OwnerOutcome::Unknown, "clock rollback");
                return Err("clock rollback");
            }
        };
        self.last_clock = now;
        let duration_ms = self.ledger.snapshot().active_window_duration_ms;
        let allowance_ms = match duration_ms.checked_add(5000) {
            Some(value) => value,
            None => {
                self.fence(OwnerOutcome::Unknown, "phase deadline overflow");
                return Err("phase deadline overflow");
            }
        };
        if elapsed < Duration::from_millis(duration_ms) {
            return Ok(false);
        }
        self.action_fenced = true;
        if elapsed > Duration::from_millis(allowance_ms) {
            self.fence(OwnerOutcome::Unknown, "phase observation deadline");
            return Err("phase observation deadline");
        }
        let fixed_deadline = match origin.checked_add(Duration::from_millis(allowance_ms)) {
            Some(value) => value,
            None => {
                self.fence(OwnerOutcome::Unknown, "phase deadline overflow");
                return Err("phase deadline overflow");
            }
        };
        let projected = match now
            .checked_duration_since(self.pre_spawn)
            .and_then(|d| u64::try_from(d.as_millis()).ok())
        {
            Some(value) => value,
            None => {
                self.fence(OwnerOutcome::Unknown, "clock projection unavailable");
                return Err("clock projection unavailable");
            }
        };
        let bytes = match self.ledger.finish_guarded_once(projected) {
            Ok(Some(bytes)) => bytes,
            Ok(None) => {
                self.fence(OwnerOutcome::Unknown, "ledger end projection mismatch");
                return Err("ledger end projection mismatch");
            }
            Err(_) => {
                self.fence(OwnerOutcome::Failed, "ledger end failed");
                return Err("ledger end failed");
            }
        };
        let receipt_hash = crate::continuation_measurement_contract::digest(&bytes);
        self.phase_end_receipt = Some(bytes);
        if self
            .transport
            .try_publish_ended(&receipt_hash, now, requested_deadline.min(fixed_deadline))
            .is_err()
        {
            self.fence(OwnerOutcome::Failed, "ended publication failed");
            return Err("ended publication failed");
        }
        Ok(true)
    }
    #[cfg(test)]
    pub(crate) fn finish_phase_fixture(
        &mut self,
        now: Instant,
        deadline: Instant,
    ) -> Result<bool, &'static str> {
        self.finish_phase(now, deadline)
    }
    #[cfg(test)]
    pub(crate) fn phase_end_receipt_fixture(&self) -> Option<&[u8]> {
        self.phase_end_receipt.as_deref()
    }
    #[cfg(test)]
    pub(crate) fn settle_ended_fixture(&mut self, now: Instant) -> Result<(), &'static str> {
        let result = self.transport.settle_fixture(now, Duration::from_secs(2));
        if result.is_err() {
            self.fence(OwnerOutcome::Unknown, "ended result unknown");
        }
        result
    }
    #[cfg(test)]
    pub(crate) fn pending_deadline_fixture(&self) -> Option<Instant> {
        self.transport.pending_deadline_fixture()
    }
    #[cfg(test)]
    pub(crate) fn worker_join_failed_fixture(&self) -> bool {
        self.transport.worker_join_failed_fixture()
    }
    #[cfg(test)]
    pub(crate) fn worker_finished_fixture(&self) -> bool {
        self.transport.worker_finished_fixture()
    }
    fn retire_worker(&mut self) -> Result<bool, &'static str> {
        let result = self.transport.retire();
        if result.is_err() {
            self.fence(OwnerOutcome::Unknown, "worker join failed");
        }
        result
    }
    #[cfg(test)]
    pub(crate) fn retire_fixture(&mut self) -> Result<bool, &'static str> {
        self.retire_worker()
    }
    #[cfg(test)]
    pub(crate) fn panic_after_send_next_fixture(&mut self) {
        self.transport.fault_next_fixture(
            crate::continuation_measurement_transport::FixtureWorkerFault::PanicAfterSend,
        );
    }
    // Capture-only: same synthetic readiness fact admitted to the actual ledger;
    // the actual transport builder and fixed worker publish its request bytes.
    #[cfg(test)]
    pub(crate) fn publish_generated_ready_fixture(
        &mut self,
        now: Instant,
        deadline: Instant,
    ) -> Result<(), &'static str> {
        self.transport
            .try_publish_ready_fixture(&"c".repeat(64), now, deadline)?;
        self.transport.settle_fixture(now, Duration::from_secs(5))
    }
    #[cfg(test)]
    pub(crate) fn source_closed_fixture(&self) -> Option<String> {
        self.source_closed.clone()
    }
    // Test teardown only: retain the actual worker until it settles and joins.
    #[cfg(test)]
    pub(crate) fn finish_fixture(&mut self) {
        self.transport.stop();
        if self.transport.snapshot().operation_pending {
            let _ = self
                .transport
                .settle_fixture(Instant::now(), Duration::from_secs(2));
            self.transport.stop();
        }
        let limit = Instant::now() + Duration::from_secs(2);
        while Instant::now() < limit {
            match self.retire_worker() {
                Ok(true) | Err(_) => return,
                Ok(false) => {}
            }
            std::thread::yield_now();
        }
    }
}

#[cfg(test)]
mod workspace_retirement_tests {
    use super::*;
    use sha2::{Digest, Sha256};

    // Negative authority fixture only: a local ledger is not an original
    // broker/source, and a copied cleanup shape cannot make it one.
    #[test]
    fn workspace_failure_stays_bound_and_fixture_or_forced_cleanup_cannot_retire_source() {
        use crate::continuation_measurement_contract::{
            TrustedMeasurementBinding, ValidatedMeasurementPlan,
        };
        use crate::continuation_measurement_ledger::{MeasurementLedger, PhaseOwner};
        let corpus: serde_json::Value = serde_json::from_str(include_str!(
            "../tests/fixtures/continuation_measurement_contract2.json"
        ))
        .unwrap();
        let ledger = |id: &str| {
            let raw = corpus["runs"]
                .as_array()
                .unwrap()
                .iter()
                .find(|run| run["id"] == id)
                .unwrap()["canonicalPlan"]
                .as_str()
                .unwrap();
            let trust = TrustedMeasurementBinding {
                session_id: "20261109-0000-4000-8000-000000000001".into(),
                target: "native".into(),
                source_sha256: "a".repeat(64),
                artifact_sha256: "b".repeat(64),
                corpus_sha256: "c".repeat(64),
                preparation_sha256: "d".repeat(64),
                plan_sha256: format!("{:x}", Sha256::digest(raw.as_bytes())),
            };
            MeasurementLedger::new(
                ValidatedMeasurementPlan::parse(raw.as_bytes(), &trust).unwrap(),
                PhaseOwner {
                    id: "synthetic-app".into(),
                    generation: "synthetic-generation".into(),
                    phase_id: "synthetic-phase".into(),
                },
                0,
            )
            .unwrap()
        };
        let temp = std::env::temp_dir().canonicalize().unwrap();
        let root = temp.join(format!(
            "muse-workspace-close-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let data = root.join("profiles/run");
        std::fs::create_dir_all(&data).unwrap();
        std::fs::write(root.join(".musebench-rust-pilot-fixture.json"),br#"{"schemaVersion":1,"purpose":"MuseBench disposable Rust migration fixture","seed":20261105}"#).unwrap();
        let profile = Arc::new(PilotProfile::open(&root, &data).unwrap());
        let now = Instant::now();
        let mut owner = MeasurementRunOwner::new_prepared_local(
            profile,
            ledger("full120s-mixed-edit-personal120"),
            now,
        )
        .unwrap();
        owner.ledger = ledger("full120s-work-finance-active120");
        owner.measurement_consumer_failed("workspace-startup-deadline");
        let (_, bytes) = owner
            .guarded_failure_report()
            .expect("Work/Finance failure must be reportable");
        let report: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(report["scope"], "native-prepared-work-finance-measurement");
        assert_eq!(report["status"], "failed");
        assert_eq!(report["ownerOutcome"], "unknown");
        assert_eq!(report["failure"], "workspace-startup-deadline");
        assert_eq!(
            report["binding"]["planSha256"],
            owner.ledger.binding().plan_sha256
        );
        for key in [
            "hostCleanupConfirmed",
            "shellCloseConfirmed",
            "sourceWorkerJoined",
        ] {
            assert_eq!(report[key], false);
        }
        assert!(report["workspaceSource"].is_null());
        assert!(!owner.retire_after_source_drain(now).unwrap());
        let mut cleanup = crate::host_service::Cleanup {
            persistence_drained: true,
            confirmed: true,
            normal_exit: false,
            error: None,
        };
        assert!(!owner
            .retire_prepared_workspace_after_host_drain(now, &cleanup)
            .unwrap());
        cleanup.normal_exit = true;
        assert_eq!(
            owner.retire_prepared_workspace_after_host_drain(now, &cleanup),
            Err("prepared workspace original source absent")
        );
        assert!(!owner.retire_after_source_drain(now).unwrap());
        assert_eq!(owner.measurement_report()["ownerOutcome"], "unknown");
        drop(owner);
        let owned = root.canonicalize().unwrap();
        assert_eq!(owned.parent(), Some(temp.as_path()));
        assert!(owned
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("muse-workspace-close-"));
        std::fs::remove_dir_all(owned).unwrap();
    }
}
