//! Actual prepared-local idle session on the original H3 host. No second source.
use super::*;
use crate::continuation_measurement_contract::{ValidatedMeasurementPlan, digest};
use crate::continuation_measurement_ledger::{
    OwnerRecord, PhaseAdmission, ReadyReceipt, StartReceipt,
};
use crate::continuation_measurement_transport::PhaseBinding;
use crate::host_service::{HostHandle, IdleMethod, IdleSourceObservation};
use musebench_core::history_revision::IdleSourceState;
use musebench_platform::profile::UiRequestSlot;
use serde_json::{Value, json};

fn canonical(mut value: Value) -> Value {
    match &mut value {
        Value::Object(map) => {
            for child in map.values_mut() {
                *child = canonical(child.take());
            }
            map.sort_keys();
        }
        Value::Array(values) => {
            for child in values {
                *child = canonical(child.take());
            }
        }
        _ => {}
    }
    value
}
fn canonical_receipt(o: &IdleSourceObservation) -> Result<Value, String> {
    Ok(canonical(
        serde_json::to_value(o.receipt()).map_err(|_| "idle source encode")?,
    ))
}
fn receipt_hash(o: &IdleSourceObservation) -> Result<String, String> {
    Ok(digest(
        &serde_json::to_vec(&canonical_receipt(o)?).map_err(|_| "idle source encode")?,
    ))
}
pub(super) struct IdleRun {
    pub(super) plan: ValidatedMeasurementPlan,
    binding: PhaseBinding,
    overall_deadline: Instant,
    writer: Option<std::thread::JoinHandle<Result<(), String>>>,
    writer_deadline: Option<Instant>,
    pending_publication: Option<(UiRequestSlot, Vec<u8>)>,
    committed: u8,
    records: Vec<Value>,
    retained_view: Option<
        std::rc::Rc<std::cell::RefCell<crate::code_context::measurement_idle::IdleCodeViewOwner>>,
    >,
    predecessor: Option<String>,
    pub(super) token: Option<u64>,
    method: Option<IdleMethod>,
    observations: Vec<IdleSourceObservation>,
    next_observe: Option<Instant>,
    ui: Option<Value>,
    failed: bool,
    source_drained: bool,
}
impl IdleRun {
    pub(super) fn new(
        plan: ValidatedMeasurementPlan,
        binding: PhaseBinding,
        pre_spawn: Instant,
    ) -> Self {
        Self {
            plan,
            binding,
            overall_deadline: pre_spawn + Duration::from_secs(195),
            writer: None,
            writer_deadline: None,
            pending_publication: None,
            committed: 0,
            records: vec![],
            retained_view: None,
            predecessor: None,
            token: None,
            method: None,
            observations: vec![],
            next_observe: None,
            ui: None,
            failed: false,
            source_drained: false,
        }
    }
    pub(super) fn drain_confirmed(&self) -> bool {
        self.source_drained && self.writer.is_none()
    }
    pub(super) fn mark_failed(&mut self) {
        self.failed = true;
    }
    pub(super) fn report(&self) -> Value {
        json!({"scope":"native-prepared-idle-code-v3","phasePublicationsCommitted":self.committed,
            "phaseRecords":self.records,"sourceObservations":self.observations.iter().map(|o|json!({"sourceSerial":o.serial(),"receipt":o.receipt()})).collect::<Vec<_>>(),
            "ui":self.ui,"sourceDrainConfirmed":self.source_drained,"failed":self.failed,
            "sourceZeroStreamsConfirmed":!self.observations.is_empty()&&self.observations.iter().all(|o|o.receipt().active_runtime_count==0&&o.receipt().controller_stream_tasks==0),
            "sourceSessionEnded":self.observations.last().is_some_and(|o|o.receipt().state==IdleSourceState::Ended),
            "runtimeAcceptance":false,"presentationVerified":false})
    }
    fn publish(
        &mut self,
        profile: Arc<PilotProfile>,
        slot: UiRequestSlot,
        payload: Value,
        now: Instant,
    ) -> Result<(), String> {
        if self.failed || self.writer.is_some() || self.pending_publication.is_some() {
            return Err("idle publication busy/fenced".into());
        }
        let (kind, sequence) = match slot {
            UiRequestSlot::Ready => ("ui-ready", 1),
            UiRequestSlot::Started => ("ui-started", 2),
            UiRequestSlot::Ended => ("ui-ended", 3),
        };
        if self.committed + 1 != sequence {
            return Err("idle publication order".into());
        }
        // Guard4 source policy is intentionally absent: this is a distinct
        // prepared-local receipt chain, never a four-stream coordinator receipt.
        let b = &self.binding;
        let binding = json!({"contractId":b.contract_id,"contractSha256":b.contract_sha256,"sessionId":b.session_id,"target":b.target,"phaseId":b.phase_id,
            "planSha256":b.plan_sha256,"planFileSha256":b.plan_file_sha256,"sourceOwnerId":b.source_owner_id,"sourceGeneration":b.source_generation,"sourcePid":b.source_pid,
            "appOwnerId":b.app_owner_id,"appGeneration":b.app_generation,"appPid":b.app_pid,"appCreatedAt":b.app_created_at});
        let raw=serde_json::to_vec(&json!({"schemaVersion":1,"scope":"continuation-idle-ui-phase-v3","kind":kind,"sequence":sequence,"predecessorSha256":self.predecessor,"binding":binding,"payload":payload})).map_err(|_|"idle publication encode")?;
        if raw.len() > 16384 {
            return Err("idle publication capacity".into());
        }
        self.writer_deadline = Some(
            now.checked_add(Duration::from_secs(5))
                .ok_or("idle write deadline")?
                .min(self.overall_deadline),
        );
        self.pending_publication = Some((slot, raw.clone()));
        self.writer = Some(std::thread::spawn(move || {
            profile
                .publish_measurement_phase(slot, &raw)
                .map_err(|e| e.to_string())
        }));
        Ok(())
    }
    fn poll_writer(&mut self, now: Instant) -> Result<bool, String> {
        if self.failed {
            return Err("idle writer fenced".into());
        }
        let Some(writer) = &self.writer else {
            return Ok(true);
        };
        if now > self.writer_deadline.ok_or("idle writer deadline absent")? {
            self.failed = true;
            return Err("idle publication unknown".into());
        }
        if !writer.is_finished() {
            return Ok(false);
        }
        let result = match self.writer.take().ok_or("idle writer absent")?.join() {
            Ok(result) => result,
            Err(_) => {
                self.failed = true;
                return Err("idle writer panicked".into());
            }
        };
        if result.is_err() {
            self.failed = true;
            return Err("idle publication failed".into());
        }
        let (slot, raw) = self
            .pending_publication
            .take()
            .ok_or("idle publication absent")?;
        let sha = digest(&raw);
        self.records.push(json!({"kind":match slot{UiRequestSlot::Ready=>"ui-ready",UiRequestSlot::Started=>"ui-started",UiRequestSlot::Ended=>"ui-ended"},"sha256":sha}));
        self.predecessor = Some(sha);
        self.committed += 1;
        self.writer_deadline = None;
        Ok(true)
    }
    fn observe_reply(&mut self, host: &HostHandle) -> Result<Option<IdleMethod>, String> {
        let Some(token) = self.token else {
            return Ok(None);
        };
        let Some(value) = host
            .take_measurement_idle(token)
            .map_err(|e| e.to_string())?
        else {
            return Ok(None);
        };
        let method = self.method.ok_or("idle method absent")?;
        let r = value.receipt();
        let b = &self.binding;
        if r.source_owner.id != b.source_owner_id
            || r.source_owner.generation != b.source_generation
            || r.source_owner.pid != b.source_pid
            || r.plan_sha256 != b.plan_sha256
            || r.phase_id != b.phase_id
            || self.observations.len() >= 32
            || self.observations.last().is_some_and(|old| {
                value.serial() <= old.serial() || r.session_id != old.receipt().session_id
            })
            || r.state
                != match method {
                    IdleMethod::Start => IdleSourceState::Started,
                    IdleMethod::Observe => IdleSourceState::Observed,
                    IdleMethod::End => IdleSourceState::Ended,
                }
        {
            self.failed = true;
            return Err("idle source binding/lineage mismatch".into());
        }
        self.observations.push(value);
        self.token = None;
        self.method = None;
        Ok(Some(method))
    }
    fn request(
        &mut self,
        host: &HostHandle,
        method: IdleMethod,
        params: Value,
    ) -> Result<(), String> {
        if self.failed || self.token.is_some() {
            return Err("idle request busy/fenced".into());
        }
        self.token = Some(
            host.request_measurement_idle(method, params)
                .map_err(|e| e.to_string())?,
        );
        self.method = Some(method);
        Ok(())
    }
}
impl Drop for IdleRun {
    fn drop(&mut self) {
        if let Some(writer) = self.writer.take() {
            if writer.is_finished() {
                let _ = writer.join();
            } else {
                std::mem::forget(writer);
            }
        }
    }
}

impl MeasurementRunOwner {
    pub(crate) fn measurement_is_idle(&self) -> bool {
        self.idle.is_some()
    }
    pub(crate) fn retain_idle_view(
        &mut self,
        view: std::rc::Rc<
            std::cell::RefCell<crate::code_context::measurement_idle::IdleCodeViewOwner>,
        >,
    ) -> Result<(), String> {
        let idle = self.idle.as_mut().ok_or("idle unavailable")?;
        if idle.retained_view.is_some() {
            return Err("idle view already retained".into());
        }
        idle.retained_view = Some(view);
        Ok(())
    }

    pub(crate) fn idle_ready(
        &mut self,
        now: Instant,
        proof: &crate::continuation_measurement_code::CodeStartupProof,
        ui: Value,
    ) -> Result<(), String> {
        let at = self.project_startup(now).map_err(str::to_owned)?;
        let e = proof.evidence();
        if self
            .idle
            .as_ref()
            .is_none_or(|i| i.committed != 0 || i.writer.is_some())
            || proof.origin() != self.pre_spawn
            || e.update_elapsed_ms > at
            || e.handler_elapsed_ms > e.update_elapsed_ms
            || e.action_id != "startup"
            || e.text_sha256
                != digest(crate::continuation_measurement_code::STARTUP_INPUT.as_bytes())
        {
            return Err("idle startup proof unavailable".into());
        }
        let record = self
            .ledger
            .prepare_owner_record(OwnerRecord::Startup(proof))?;
        self.ledger
            .admit_ready(
                at,
                ReadyReceipt {
                    observation: record.observation(),
                    view: e.owner.view.clone(),
                    trusted: true,
                    committed: true,
                    visible: true,
                    focused: true,
                    editable: true,
                },
            )
            .map_err(|e| e.to_string())?;
        self.ledger.commit_owner_record(record)?;
        let idle = self.idle.as_mut().unwrap();
        idle.ui = Some(ui.clone());
        idle.publish(self._profile.clone(),UiRequestSlot::Ready,json!({"atMs":at,"activeWindowDurationMs":120000,"originMs":Value::Null,"endObservationElapsedMs":Value::Null,"ui":ui,
            "startup":{"handlerElapsedMs":e.handler_elapsed_ms,"updateElapsedMs":e.update_elapsed_ms,"textSha256":e.text_sha256,"ownerId":e.owner.id,"viewId":e.owner.view.id,"viewEpoch":e.owner.view.epoch,"selectionEpoch":e.owner.selection_epoch,"generation":e.owner.generation,"sourceId":e.owner.source_id,"layoutEpoch":e.layout_epoch}}),now)
    }
    pub(crate) fn idle_source_start(
        &mut self,
        now: Instant,
        host: &HostHandle,
        params: Value,
    ) -> Result<bool, String> {
        self.check_startup(now).map_err(str::to_owned)?;
        let idle = self.idle.as_mut().ok_or("idle unavailable")?;
        if !idle.poll_writer(now)? {
            return Ok(false);
        }
        if idle.committed != 1 {
            return Err("idle READY not committed".into());
        }
        if idle.observations.is_empty() {
            if idle.token.is_none() {
                idle.request(host, IdleMethod::Start, params)?;
                return Ok(false);
            }
            idle.observe_reply(host)?;
        }
        Ok(!idle.observations.is_empty() && idle.token.is_none())
    }
    pub(crate) fn idle_start_ui(&mut self, origin_ms: u64, ui: Value) -> Result<(), String> {
        let origin = self
            .pre_spawn
            .checked_add(Duration::from_millis(origin_ms))
            .ok_or("idle origin overflow")?;
        let now = Instant::now();
        self.check_startup(now).map_err(str::to_owned)?;
        let observed = now
            .checked_duration_since(self.pre_spawn)
            .ok_or("idle clock rollback")?
            .as_millis();
        if u128::from(origin_ms) > observed || observed - u128::from(origin_ms) > 5 {
            return Err("idle origin handoff stale".into());
        }
        if self.ui_origin.is_some() || self.outcome != OwnerOutcome::Pending {
            return Err("idle start fenced".into());
        }
        let idle = self.idle.as_mut().ok_or("idle unavailable")?;
        let observation = idle.observations.first().ok_or("idle source not started")?;
        let record = self
            .ledger
            .prepare_owner_record(OwnerRecord::IdleStart(observation))?;
        self.ledger
            .start_phase(
                origin_ms,
                StartReceipt {
                    observation: record.observation(),
                    admission: PhaseAdmission::PreparedLocal,
                },
            )
            .map_err(|e| e.to_string())?;
        self.ledger.commit_owner_record(record)?;
        self.ui_origin = Some(origin);
        self.last_clock = now;
        idle.next_observe = Some(now + Duration::from_secs(5));
        idle.ui = Some(ui.clone());
        let payload = json!({"atMs":origin_ms,"originMs":origin_ms,"activeWindowDurationMs":120000,"endObservationElapsedMs":Value::Null,
            "sourceSerial":observation.serial(),"sourceReceipt":canonical_receipt(observation)?,"sourceReceiptSha256":receipt_hash(observation)?,"ui":ui});
        idle.publish(self._profile.clone(), UiRequestSlot::Started, payload, now)?;
        self.phase_start_receipt = idle
            .pending_publication
            .as_ref()
            .map(|(_, bytes)| bytes.clone());
        Ok(())
    }
    /// Raw UI end callback is admitted before waiting for source END or disk I/O.
    pub(crate) fn idle_progress(
        &mut self,
        now: Instant,
        host: &HostHandle,
        ui: Value,
        ui_complete: bool,
    ) -> Result<bool, String> {
        if self.outcome != OwnerOutcome::Pending || self.close_requested {
            return Err("idle progress fenced".into());
        }
        let origin = self.ui_origin.ok_or("idle origin absent")?;
        if now > self.pre_spawn + Duration::from_secs(195) {
            return Err("idle overall deadline exceeded".into());
        }
        if now < self.last_clock {
            return Err("idle clock rollback".into());
        }
        self.last_clock = now;
        let idle = self.idle.as_mut().ok_or("idle unavailable")?;
        let events = self
            .ledger
            .snapshot()
            .event_count
            .checked_add(idle.observations.len())
            .and_then(|n| n.checked_add(idle.records.len() + 1))
            .ok_or("idle event overflow")?;
        if events >= idle.plan.event_budget() || events >= 512 {
            return Err("idle wrapper event budget exhausted".into());
        }
        idle.ui = Some(ui.clone());
        if ui_complete && !self.local_finished {
            let raw = ui["endObservationElapsedMs"]
                .as_u64()
                .ok_or("idle UI end absent")?;
            let origin_ms = self
                .ledger
                .snapshot()
                .phase_origin_ms
                .ok_or("idle phase origin absent")?;
            self.ledger
                .request_finish(origin_ms.checked_add(raw).ok_or("idle end overflow")?)
                .map_err(|e| e.to_string())?;
            self.local_finished = true;
            self.action_fenced = true;
        }
        idle.poll_writer(now)?;
        if idle.token.is_some() {
            idle.observe_reply(host)?;
            if idle.token.is_some() {
                return Ok(false);
            }
        }
        if idle
            .observations
            .last()
            .is_some_and(|o| o.receipt().state == IdleSourceState::Ended)
        {
            if idle.committed == 2 && idle.writer.is_none() {
                let last = idle.observations.last().ok_or("idle observation absent")?;
                let origin_ms = self.ledger.snapshot().phase_origin_ms.ok_or("idle phase origin absent")?;
                let end_ms = origin_ms.checked_add(ui["endObservationElapsedMs"].as_u64().ok_or("idle end absent")?)
                    .ok_or("idle end overflow")?;
                let payload = json!({"atMs":end_ms,"originMs":origin_ms,"activeWindowDurationMs":120000,"endObservationElapsedMs":ui["endObservationElapsedMs"],
                    "sourceSerial":last.serial(),"sourceReceipt":canonical_receipt(last)?,"sourceReceiptSha256":receipt_hash(last)?,"ui":ui});
                idle.publish(self._profile.clone(), UiRequestSlot::Ended, payload, now)?;
                self.phase_end_receipt = idle.pending_publication.as_ref().map(|(_, b)| b.clone());
            }
            return Ok(idle.committed == 3 && idle.writer.is_none());
        }
        let session = idle
            .observations
            .first()
            .ok_or("idle session absent")?
            .receipt()
            .session_id
            .clone();
        if self.local_finished {
            idle.request(host, IdleMethod::End, json!({"sessionId":session}))?;
        } else if now >= idle.next_observe.ok_or("idle cadence absent")? {
            // No catch-up or synthetic observations for a missed cadence.
            if now.duration_since(origin) > Duration::from_secs(125) {
                return Err("idle phase overdue".into());
            }
            idle.next_observe = Some(now + Duration::from_secs(5));
            idle.request(host, IdleMethod::Observe, json!({"sessionId":session}))?;
        }
        Ok(false)
    }
    pub(crate) fn idle_check_close_admission(&self, now: Instant) -> Result<(), String> {
        let idle = self.idle.as_ref().ok_or("idle unavailable")?;
        if now < self.last_clock { return Err("idle close clock rollback".into()); }
        if now > idle.overall_deadline { return Err("idle close admission deadline exceeded".into()); }
        Ok(())
    }
    pub(crate) fn idle_retire_after_host_drain(
        &mut self,
        now: Instant,
        confirmed: bool,
    ) -> Result<bool, &'static str> {
        if !confirmed || !self.measurement_is_idle() {
            return Ok(false);
        }
        self.fence_actions_for_close();
        if now > self.pre_spawn + Duration::from_secs(195) {
            self.fence(
                OwnerOutcome::Unknown,
                "idle overall close deadline exceeded",
            );
        }
        let idle = self.idle.as_mut().unwrap();
        // Cleanup and failed-run classification remain independent. A pending
        // publisher stays retained even after source/Job cleanup is confirmed.
        if idle.writer.as_ref().is_some_and(|w| !w.is_finished()) {
            return Ok(false);
        }
        if let Some(worker) = idle.writer.take() {
            if !matches!(worker.join(), Ok(Ok(()))) {
                idle.failed = true;
            }
        }
        if now < self.last_clock {
            return Err("idle close clock rollback");
        }
        idle.source_drained = true;
        self.last_clock = now;
        Ok(true)
    }
}
