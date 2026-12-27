//! Serialized history lane on the retained H3-accepted owner.
use super::*;
use serde::de::{Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};
use std::fmt;

use musebench_core::history_revision::{Disposition, HistoryConsumer};
const SCRATCH: usize = 3 * musebench_core::protocol::MAX_FRAME_BYTES + 8 + 16384;
#[cfg(test)]
const LEASE: &str = "11111111-1111-4111-8111-111111111111";
#[cfg(test)]
const OWNER: &str = "22222222-2222-4222-8222-222222222222";
#[cfg(test)]
const STORE: &str = "33333333-3333-4333-8333-333333333333";
struct Unique;
impl<'de> Deserialize<'de> for Unique {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Unique;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("unique JSON")
            }
            fn visit_bool<E: serde::de::Error>(self, _: bool) -> Result<Unique, E> {
                Ok(Unique)
            }
            fn visit_i64<E: serde::de::Error>(self, _: i64) -> Result<Unique, E> {
                Ok(Unique)
            }
            fn visit_u64<E: serde::de::Error>(self, _: u64) -> Result<Unique, E> {
                Ok(Unique)
            }
            fn visit_f64<E: serde::de::Error>(self, _: f64) -> Result<Unique, E> {
                Ok(Unique)
            }
            fn visit_str<E: serde::de::Error>(self, _: &str) -> Result<Unique, E> {
                Ok(Unique)
            }
            fn visit_string<E: serde::de::Error>(self, _: String) -> Result<Unique, E> {
                Ok(Unique)
            }
            fn visit_none<E: serde::de::Error>(self) -> Result<Unique, E> {
                Ok(Unique)
            }
            fn visit_unit<E: serde::de::Error>(self) -> Result<Unique, E> {
                Ok(Unique)
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut a: A) -> Result<Unique, A::Error> {
                while a.next_element::<Unique>()?.is_some() {}
                Ok(Unique)
            }
            fn visit_map<A: MapAccess<'de>>(self, mut a: A) -> Result<Unique, A::Error> {
                let mut keys = BTreeSet::new();
                while let Some((key, _)) = a.next_entry::<String, Unique>()? {
                    if !keys.insert(key) {
                        return Err(serde::de::Error::custom("duplicate member"));
                    }
                }
                Ok(Unique)
            }
        }
        d.deserialize_any(V)
    }
}
fn unique(raw: &[u8]) -> Result<(), HostError> {
    let mut d = serde_json::Deserializer::from_slice(raw);
    Unique::deserialize(&mut d).map_err(|_| HostError::Rejected)?;
    d.end().map_err(|_| HostError::Rejected)
}
struct Ack {
    id: String,
    serial: String,
    deadline: Instant,
}
pub(super) struct FixtureLane {
    consumer: Option<HistoryConsumer>,
    measurement_lease: Option<Value>,
    measurement_candidate: Option<MeasurementHistorySnapshot>,
    measurement_barrier: u64,
    measurement_last_ack: u64,
    lease: String,
    scratch: Option<Reservation>,
    aggregate: Option<Reservation>,
    ack_slot: Option<Reservation>,
    sizes: BTreeMap<u64, usize>,
    bytes: usize,
    next_id: u64,
    pending: Option<Ack>,
    request: Option<Value>,
    request_bytes: Option<Zeroizing<Vec<u8>>>,
    request_deadline: Option<Instant>,
    completed: Option<(String, Result<Value, HostError>)>,
    request_slot: Option<Reservation>,
    ticket_slot: Option<Reservation>,
    #[cfg(test)]
    observed_event: Option<Value>,
    uncertain: bool,
    transport_failed: bool,
    closed: bool,
    source_closed: bool,
    #[cfg(test)]
    peak: (usize, usize, usize),
}
fn same_measurement_history(old: &MeasurementHistorySnapshot, new: &MeasurementHistorySnapshot) -> bool {
    old.source_owner_id == new.source_owner_id && old.source_generation == new.source_generation
        && old.lease_id == new.lease_id && old.source_owner_epoch == new.source_owner_epoch
        && old.store_generation == new.store_generation && old.project_id == new.project_id
        && old.task_id == new.task_id && old.revision == new.revision
        && new.source_serial >= old.source_serial && new.barrier >= old.barrier
}
impl Actor {
    pub(super) fn h3_begin_measurement_bind(&mut self, admission: &MeasurementHistoryAdmission) -> Result<(), HostError> {
        self.h3_begin_request("bind", json!({"targets":[{"projectId":admission.project_id,"taskId":admission.task_id}]}))?;
        self.handle.shared.lock().map_err(|_|HostError::UnknownOutcome)?.measurement_history_enabled=true;
        Ok(())
    }
    fn h3_clear_measurement(&self) -> Result<(), HostError> {
        if self.measurement_history.is_some() {
            let mut state=self.handle.shared.lock().map_err(|_| HostError::UnknownOutcome)?;
            state.measurement_history = None;
            state.measurement_history_anchor = None;
            state.measurement_history_causal = None;
            if let Some(refresh)=state.measurement_refresh.as_mut() {
                if matches!(refresh.state,MeasurementRefreshState::Ready(_)) {refresh.state=MeasurementRefreshState::Failed;}
            }
        }
        Ok(())
    }
    fn h3_measurement_candidate(&mut self, value: &Value, is_bind: bool) -> Result<(), HostError> {
        let Some(admission) = self.measurement_history.as_ref() else { return Ok(()); };
        let h = self.h3_fixture.as_mut().ok_or(HostError::Rejected)?;
        if is_bind { h.measurement_lease = Some(value["lease"].clone()); }
        let lease = h.measurement_lease.as_ref().ok_or(HostError::Rejected)?;
        let row = value["observations"].as_array().and_then(|v| {
            v.iter().find(|row| row["target"]["projectId"] == admission.project_id && row["target"]["taskId"] == admission.task_id)
        }).ok_or(HostError::Rejected)?;
        h.measurement_barrier = h.measurement_barrier.checked_add(1).ok_or(HostError::UnknownOutcome)?;
        let stamp = &row["historyRevision"];
        if stamp["status"] != "current" || h.uncertain {
            h.measurement_candidate = None;
            return Ok(());
        }
        let field = |name: &str| lease[name].as_str().map(str::to_owned).ok_or(HostError::Rejected);
        h.measurement_candidate = Some(MeasurementHistorySnapshot {
            source_owner_id: admission.source_owner_id.clone(), source_generation: admission.source_generation.clone(),
            lease_id: field("leaseId")?, source_owner_epoch: field("sourceOwnerEpoch")?, store_generation: field("storeGeneration")?,
            project_id: admission.project_id.clone(), task_id: admission.task_id.clone(), revision: stamp.clone(),
            source_serial: value["sourceSerial"].as_str().and_then(|s|s.parse().ok()).ok_or(HostError::Rejected)?,
            code_revision: value.get("codeRevision").and_then(Value::as_str).or_else(|| (value["cause"]["kind"] == "code-event").then(||value["cause"]["codeRevision"].as_str()).flatten()).and_then(|s|s.parse().ok()),
            barrier: h.measurement_barrier,
        });
        Ok(())
    }
    pub(super) fn h3_measurement_drive(&mut self) -> Result<(), HostError> {
        if self.measurement_history.is_none() || self.h3_fixture.is_none() { return Ok(()); }
        let completed = self.h3_fixture.as_mut().and_then(|h|h.completed.take());
        if let Some((method,result)) = completed {
            if method != "bind" && method != "close" && method != "observe" && !matches!(method.as_str(),"idleStart"|"idleObserve"|"idleEnd") { return Err(HostError::UnknownOutcome); }
            if let Err(error)=&result {
                let kind=match method.as_str(){"bind"=>"bind","observe"=>"observe","close"=>"close",_=>"other"};
                let retained=self.h3_fixture.as_ref().map_or(0,|h|h.sizes.len());
                eprintln!("measurement-history: stage=completed-error method={kind} code={} retained={retained}",error.code());
                if let Ok(mut state)=self.handle.shared.lock() {if let Some(idle)=state.measurement_idle.as_mut(){idle.state=IdleRequestState::Failed;}}
                return Err(error.clone());
            }
            if matches!(method.as_str(),"idleStart"|"idleObserve"|"idleEnd") {
                let serial=result.as_ref().ok().and_then(|v|v["sourceSerial"].as_str()).and_then(|s|s.parse::<u64>().ok()).ok_or(HostError::Rejected)?;
                let mut state=self.handle.shared.lock().map_err(|_|HostError::UnknownOutcome)?;
                let idle=state.measurement_idle.as_mut().ok_or(HostError::Rejected)?;
                if idle.method.wire()!=method||!matches!(idle.state,IdleRequestState::Sent){return Err(HostError::Rejected);}
                idle.state=IdleRequestState::Observed(serial);
            }
            self.h3_fixture.as_mut().ok_or(HostError::Rejected)?.request_slot.as_mut().ok_or(HostError::Rejected)?.resize(0).map_err(|_|HostError::Rejected)?;
        }
        let h = self.h3_fixture.as_ref().ok_or(HostError::Rejected)?;
        if h.uncertain || h.transport_failed || h.closed { self.h3_clear_measurement()?; return Err(HostError::UnknownOutcome); }
        if h.source_closed { self.h3_clear_measurement()?; return Ok(()); }
        if h.pending.is_some() || h.request.is_some() { return Ok(()); }
        // Idle commands share the exact H3 request and ACK lane. Only the
        // typed consumer's acknowledged receipt becomes visible to the UI.
        let idle_command={
            let mut state=self.handle.shared.lock().map_err(|_|HostError::UnknownOutcome)?;
            if let Some(idle)=state.measurement_idle.as_mut(){
                if Instant::now()>idle.deadline && !matches!(idle.state,IdleRequestState::Ready(_)){idle.state=IdleRequestState::Failed;return Err(HostError::UnknownOutcome);}
                match &idle.state {
                    IdleRequestState::Requested(params)=>{let value=(idle.method,params.clone());idle.state=IdleRequestState::Sent;Some(value)},
                    IdleRequestState::Observed(serial)=>{
                        if let Some(receipt)=h.consumer.as_ref().and_then(|c|c.idle_receipt()).cloned() {
                            idle.state=IdleRequestState::Ready(IdleSourceObservation{receipt,serial:*serial});
                        } else {let serial=*serial;drop(state);return self.h3_ack_observation(&serial.to_string());}
                        None
                    },
                    IdleRequestState::Failed=>return Err(HostError::UnknownOutcome),
                    _=>None,
                }
            }else{None}
        };
        if let Some((method,params))=idle_command {return self.h3_begin_request(method.wire(),params);}
        // A requested observe cannot starve behind a continuous stream of
        // event ACKs. It remains one bounded request on the same lease.
        let mut observation_ack = None;
        let requested={
            let mut state=self.handle.shared.lock().map_err(|_|HostError::UnknownOutcome)?;
            let stopping=state.stop;
            if let Some(refresh)=state.measurement_refresh.as_mut() {
                if stopping && matches!(refresh.state,MeasurementRefreshState::Requested) {refresh.state=MeasurementRefreshState::Failed;return Ok(());}
                if Instant::now()>=refresh.deadline && !matches!(refresh.state,MeasurementRefreshState::Ready(_)) {refresh.state=MeasurementRefreshState::Failed;return Err(HostError::UnknownOutcome);}
                match &refresh.state {
                    MeasurementRefreshState::Requested=>{refresh.state=MeasurementRefreshState::Observing;true},
                    MeasurementRefreshState::Observed(observed) if h.measurement_last_ack == observed.source_serial => {
                        // A later known changed/pending history boundary must
                        // never be replaced by the earlier acknowledged proof.
                        let latest=h.measurement_candidate.as_ref().ok_or(HostError::UnknownOutcome)?;
                        if !same_measurement_history(observed, latest) {refresh.state=MeasurementRefreshState::Failed;return Err(HostError::UnknownOutcome);}
                        let current=observed.clone();
                        refresh.state=MeasurementRefreshState::Ready(current.clone());
                        state.measurement_history_anchor=Some(current.clone());
                        state.measurement_history=Some(current);
                        false
                    },
                    MeasurementRefreshState::Observed(observed) => {
                        // ACK the exact current observe before unrelated older
                        // retained events. Both peers retain/ACK individual
                        // serials; this does not acknowledge or discard them.
                        if h.sizes.contains_key(&observed.source_serial) {
                            observation_ack = Some(observed.source_serial);
                        }
                        false
                    },
                    MeasurementRefreshState::Ready(_) | MeasurementRefreshState::Failed=>false,
                    MeasurementRefreshState::Observing=>return Err(HostError::UnknownOutcome),
                }
            } else {
                let acknowledged = h.measurement_candidate.as_ref().filter(|candidate|
                    candidate.source_serial <= h.measurement_last_ack && !h.sizes.contains_key(&candidate.source_serial)
                ).cloned();
                if let Some(current) = &acknowledged {
                    state.measurement_history_anchor = Some(current.clone());
                }
                state.measurement_history = acknowledged;
                false
            }
        };
        if requested {return self.h3_begin_request("observe",json!({"codeWatermark":true})).map_err(|error|{eprintln!("measurement-history: stage=observe-send-error code={}",error.code());error});}
        if let Some(serial)=observation_ack.or_else(||h.sizes.keys().next().copied()) {return self.h3_ack_observation(&serial.to_string()).map_err(|error|{eprintln!("measurement-history: stage=ack-send-error code={}",error.code());error});}
        Ok(())
    }
    pub(super) fn h3_close_measurement(&mut self) -> Result<(), HostError> {
        if self.measurement_history.is_none() { return Ok(()); }
        self.h3_clear_measurement()?;
        let deadline = Instant::now() + OPERATION_TIMEOUT;
        loop {
            self.h3_measurement_drive()?;
            let h = self.h3_fixture.as_ref().ok_or(HostError::UnknownOutcome)?;
            if h.request.is_none() && h.pending.is_none() && h.sizes.is_empty() && h.consumer.is_some() { break; }
            if Instant::now() >= deadline { return Err(HostError::UnknownOutcome); }
            self.pump()?;
        }
        self.h3_begin_request("close", json!({}))?;
        loop {
            self.pump()?;
            if self.h3_fixture.as_ref().is_some_and(|h| h.source_closed && h.request.is_none()) { break; }
            if Instant::now() >= deadline { return Err(HostError::UnknownOutcome); }
        }
        self.h3_measurement_drive()?;
        self.h3_clear_measurement()
    }
    // No production caller exists until a separately reviewed actual owner producer.
    #[allow(dead_code)]
    fn h3_create_unregistered_lane(&mut self, binding: &str) -> Result<(), HostError> {
        if self.h3_fixture.is_some() || !self.negotiated || self.terminal_received {
            return Err(HostError::Rejected);
        }
        let consumer = HistoryConsumer::new(binding).map_err(|_| HostError::Rejected)?;
        let value: Value = serde_json::from_str(binding).map_err(|_| HostError::Rejected)?;
        if value["generation"].as_str() != Some(self.generation.as_str()) {
            return Err(HostError::Rejected);
        }
        let lease = value["lease"]["leaseId"]
            .as_str()
            .ok_or(HostError::Rejected)?
            .to_owned();
        let scratch = self
            .handle
            .budget
            .try_reserve(SCRATCH)
            .map_err(|_| HostError::Rejected)?;
        let aggregate = self
            .handle
            .budget
            .try_reserve(0)
            .map_err(|_| HostError::Rejected)?;
        let ack_slot = self
            .handle
            .budget
            .try_reserve(0)
            .map_err(|_| HostError::Rejected)?;
        self.h3_fixture = Some(FixtureLane {
            consumer: Some(consumer),
            measurement_lease: None,
            measurement_candidate: None,
            measurement_barrier: 0,
            measurement_last_ack: 0,
            lease,
            scratch: Some(scratch),
            aggregate: Some(aggregate),
            ack_slot: Some(ack_slot),
            sizes: BTreeMap::new(),
            bytes: 0,
            next_id: 0,
            pending: None,
            request: None,
            request_bytes: None,
            request_deadline: None,
            completed: None,
            request_slot: Some(
                self.handle
                    .budget
                    .try_reserve(0)
                    .map_err(|_| HostError::Rejected)?,
            ),
            ticket_slot: Some(
                self.handle
                    .budget
                    .try_reserve(3_145_728)
                    .map_err(|_| HostError::Rejected)?,
            ),
            #[cfg(test)]
            observed_event: None,
            uncertain: false,
            transport_failed: false,
            closed: false,
            source_closed: false,
            #[cfg(test)]
            peak: (0, 0, 0),
        });
        Ok(())
    }
    #[cfg(test)]
    pub(super) fn h3_fixture_admit(&mut self) -> Result<(), HostError> {
        let binding = json!({"generation":self.generation,"lease":{"leaseId":LEASE,"sourceOwnerEpoch":OWNER,"storeGeneration":STORE,"targets":[{"projectId":"project-a","taskId":"task-a"}]}});
        self.h3_create_unregistered_lane(&binding.to_string())
    }
    #[cfg(test)]
    pub(super) fn h3_fixture_state(&self) -> (Option<u64>, usize, bool, bool) {
        self.h3_fixture
            .as_ref()
            .map_or((None, 0, false, false), |h| {
                (
                    h.consumer.as_ref().and_then(HistoryConsumer::latest_serial),
                    h.sizes.len(),
                    h.uncertain,
                    h.closed,
                )
            })
    }
    #[cfg(test)]
    pub(super) fn h3_fixture_peak(&self) -> (usize, usize, usize) {
        self.h3_fixture.as_ref().map_or((0, 0, 0), |h| h.peak)
    }
    // Unregistered production path. Only a separately authorized owner producer
    // may ever call it; tests invoke it through the private fixture seam.
    #[allow(dead_code)]
    fn h3_begin_request(&mut self, method: &str, params: Value) -> Result<(), HostError> {
        if method == "bind" {
            if self.h3_fixture.is_some() || !self.negotiated || self.terminal_received {
                return Err(HostError::Rejected);
            }
            let scratch = self
                .handle
                .budget
                .try_reserve(SCRATCH)
                .map_err(|_| HostError::Rejected)?;
            let aggregate = self
                .handle
                .budget
                .try_reserve(0)
                .map_err(|_| HostError::Rejected)?;
            let ack_slot = self
                .handle
                .budget
                .try_reserve(0)
                .map_err(|_| HostError::Rejected)?;
            let request_slot = self
                .handle
                .budget
                .try_reserve(0)
                .map_err(|_| HostError::Rejected)?;
            let ticket_slot = self
                .handle
                .budget
                .try_reserve(3_145_728)
                .map_err(|_| HostError::Rejected)?;
            self.h3_fixture = Some(FixtureLane {
                consumer: None,
                measurement_lease: None,
                measurement_candidate: None,
                measurement_barrier: 0,
            measurement_last_ack: 0,
                lease: String::new(),
                scratch: Some(scratch),
                aggregate: Some(aggregate),
                ack_slot: Some(ack_slot),
                sizes: BTreeMap::new(),
                bytes: 0,
                next_id: 0,
                pending: None,
                request: None,
                request_bytes: None,
                request_deadline: None,
                completed: None,
                request_slot: Some(request_slot),
                ticket_slot: Some(ticket_slot),
                uncertain: false,
                transport_failed: false,
                closed: false,
                source_closed: false,
                #[cfg(test)]
                observed_event: None,
                #[cfg(test)]
                peak: (0, 0, 0),
            });
        }
        let h = self.h3_fixture.as_mut().ok_or(HostError::Rejected)?;
        if self.terminal_received
            || h.closed
            || h.source_closed
            || h.uncertain
            || h.transport_failed
            || h.pending.is_some()
            || h.request.is_some()
            || h.completed.is_some()
            || h.next_id >= 100_000
            || (method != "bind" && h.consumer.is_none())
            || (method == "bind" && h.consumer.is_some())
            || !matches!(
                method,
                "bind" | "observe" | "readPage" | "readBody" | "close" | "idleStart" | "idleObserve" | "idleEnd"
            )
        {
            return Err(HostError::Rejected);
        }
        h.next_id += 1;
        let mut request = json!({"protocol":2,"generation":self.generation,"contract":"native-code-history-v1","endpointVersion":1,"kind":"history.native.request","domain":"code-history","requestId":format!("h3-{}",h.next_id),"method":method,"params":params});
        if method != "bind" {
            request["leaseId"] = json!(h.lease);
        }
        if method == "bind" {
            HistoryConsumer::validate_bind_request_value(&request)
                .map_err(|_| HostError::Rejected)?;
        } else {
            h.consumer
                .as_ref()
                .ok_or(HostError::Rejected)?
                .validate_request_value(&request)
                .map_err(|_| HostError::Rejected)?;
        }
        // Value-first schema bounds the largest request (two 4096-unit tokens
        // with JSON escaping) below 64 KiB. Reserve for serialization body,
        // possible Vec growth and the simultaneous framed output before encoding.
        h.request_slot
            .as_mut()
            .ok_or(HostError::Rejected)?
            .resize(196_608)
            .map_err(|_| HostError::Rejected)?;
        let frame = encode_frame(&request)?;
        let frame_len = frame.len();
        h.request_bytes = Some(Zeroizing::new(frame[4..].to_vec()));
        h.request = Some(request);
        h.request_deadline = Some(Instant::now() + OPERATION_TIMEOUT);
        let sent = self.pipe.write(&frame);
        drop(frame);
        if sent.is_err() {
            self.h3_fixture_transport_failure();
            return Err(HostError::UnknownOutcome);
        }
        self.h3_fixture
            .as_mut()
            .ok_or(HostError::Rejected)?
            .request_slot
            .as_mut()
            .ok_or(HostError::Rejected)?
            .resize(frame_len)
            .map_err(|_| HostError::Rejected)?;
        Ok(())
    }
    #[cfg(test)]
    pub(super) fn h3_paired_request(
        &mut self,
        method: &str,
        params: Value,
    ) -> Result<(), HostError> {
        self.h3_begin_request(method, params)
    }
    #[cfg(test)]
    pub(super) fn h3_paired_take(&mut self, method: &str) -> Option<Result<Value, HostError>> {
        let h = self.h3_fixture.as_mut()?;
        if h.completed.as_ref().is_none_or(|(m, _)| m != method) {
            return None;
        }
        let (_, result) = h.completed.take()?;
        if h.request_slot.as_mut()?.resize(0).is_err() {
            h.uncertain = true;
            return Some(Err(HostError::UnknownOutcome));
        }
        Some(result)
    }
    #[cfg(test)]
    pub(super) fn h3_paired_event(&mut self) -> Option<Value> {
        self.h3_fixture.as_mut()?.observed_event.take()
    }
    fn h3_operation_response(&mut self, raw: &[u8], v: &Value) -> Result<(), HostError> {
        let tracing = self.measurement_history.is_some();
        if tracing {
            self.handle.shared.lock().map_err(|_|HostError::UnknownOutcome)?.measurement_history_validating=true;
        }
        self.h3_clear_measurement()?;
        let h = self.h3_fixture.as_mut().ok_or(HostError::Rejected)?;
        let req = h.request.as_ref().ok_or(HostError::Rejected)?;
        let method = req["method"]
            .as_str()
            .ok_or(HostError::Rejected)?
            .to_owned();
        let text = std::str::from_utf8(raw).map_err(|_| HostError::Rejected)?;
        let req_text = std::str::from_utf8(h.request_bytes.as_ref().ok_or(HostError::Rejected)?)
            .map_err(|_| HostError::Rejected)?;
        if v.get("error").is_some() {
            if method == "bind" {
                HistoryConsumer::validate_bind_error(req_text, text)
                    .map_err(|_| HostError::Rejected)?;
            } else {
                h.consumer
                    .as_ref()
                    .ok_or(HostError::Rejected)?
                    .validate_request_error(req_text, text)
                    .map_err(|_| HostError::Rejected)?;
            }
            if tracing {
                let category=match v["error"]["code"].as_str(){Some("invalid")=>"invalid",Some("unavailable")=>"unavailable",Some("pending")=>"pending",Some("stale")=>"stale",Some("unknown")=>"unknown",Some("capacity")=>"capacity",Some("closing")=>"closing",_=>"other"};
                let kind=match method.as_str(){"bind"=>"bind","observe"=>"observe","readPage"=>"read-page","readBody"=>"read-body","close"=>"close",_=>"other"};
                eprintln!("measurement-history: stage=source-error method={kind} category={category} retained={}",h.sizes.len());
            }
            let error = match v["error"]["code"].as_str() {
                Some("stale") => HostError::Stale,
                Some("unknown") => {
                    h.uncertain = true;
                    HostError::UnknownOutcome
                }
                _ => HostError::Rejected,
            };
            h.request = None;
            h.request_bytes = None;
            h.request_deadline = None;
            h.request_slot
                .as_mut()
                .ok_or(HostError::Rejected)?
                .resize(0)
                .map_err(|_| HostError::Rejected)?;
            h.completed = Some((method, Err(error)));
            return Ok(());
        }
        if method == "close" {
            h.consumer
                .as_ref()
                .ok_or(HostError::Rejected)?
                .validate_close_response(req_text, text)
                .map_err(|_| HostError::Rejected)?;
            h.source_closed = true;
        } else {
            let n = v["result"]["sourceSerial"]
                .as_str()
                .and_then(|s| s.parse::<u64>().ok())
                .ok_or(HostError::Rejected)?;
            let extra = if h.sizes.contains_key(&n) {
                0
            } else {
                raw.len().checked_add(4).ok_or(HostError::Rejected)?
            };
            let total = h.bytes.checked_add(extra).ok_or(HostError::Rejected)?;
            h.aggregate
                .as_mut()
                .ok_or(HostError::Rejected)?
                .resize(total)
                .map_err(|_| HostError::Rejected)?;
            let disposition = if method == "bind" {
                let consumer =
                    HistoryConsumer::from_bind(req_text, text).map_err(|_| HostError::Rejected)?;
                h.lease = v["result"]["lease"]["leaseId"]
                    .as_str()
                    .ok_or(HostError::Rejected)?
                    .to_owned();
                let unknown = consumer.unavailable()
                    || v["result"]["observations"].as_array().is_none_or(|rows| {
                        rows.iter()
                            .any(|row| row["historyRevision"]["status"] != "current")
                    });
                h.consumer = Some(consumer);
                if unknown {
                    Disposition::Unknown
                } else {
                    Disposition::Observed
                }
            } else {
                h.consumer
                    .as_mut()
                    .ok_or(HostError::Rejected)?
                    .ingest_response(req_text, text)
                    .map_err(|_| {
                        if tracing {
                            eprintln!("measurement-history: stage=response-typed-admission-rejected");
                        }
                        HostError::Rejected
                    })?
            };
            if extra != 0 {
                h.sizes.insert(n, extra);
                h.bytes = total;
            }
            if disposition == Disposition::Unknown {
                h.uncertain = true;
            }
        }
        h.request = None;
        h.request_bytes = None;
        h.request_deadline = None;
        h.request_slot
            .as_mut()
            .ok_or(HostError::Rejected)?
            .resize(raw.len().checked_add(4).ok_or(HostError::Rejected)?)
            .map_err(|_| HostError::Rejected)?;
        let is_bind = method == "bind";
        let is_observe = method == "observe";
        h.completed = Some((method, Ok(v["result"].clone())));
        if is_bind || is_observe { self.h3_measurement_candidate(&v["result"], is_bind)?; }
        if is_observe && self.measurement_history.is_some() {
            let observed=self.h3_fixture.as_ref().and_then(|h|h.measurement_candidate.clone()).ok_or(HostError::UnknownOutcome)?;
            let mut state=self.handle.shared.lock().map_err(|_|HostError::UnknownOutcome)?;
            let refresh=state.measurement_refresh.as_mut().ok_or(HostError::UnknownOutcome)?;
            if !matches!(refresh.state,MeasurementRefreshState::Observing) || !same_measurement_history(&refresh.baseline,&observed) {refresh.state=MeasurementRefreshState::Failed;return Err(HostError::UnknownOutcome);}
            refresh.state=MeasurementRefreshState::Observed(observed);
        }
        if self.measurement_history.is_some() {
            self.handle.shared.lock().map_err(|_|HostError::UnknownOutcome)?.measurement_history_validating=false;
        }
        Ok(())
    }
    pub(super) fn h3_fixture_transport_failure(&mut self) {
        let _ = self.h3_clear_measurement();
        if let Ok(mut state)=self.handle.shared.lock() {
            if let Some(refresh)=state.measurement_refresh.as_mut() { refresh.state=MeasurementRefreshState::Failed; }
        }
        if let Some(h) = self.h3_fixture.as_mut() {
            h.uncertain = true;
            h.transport_failed = true;
        }
    }
    #[allow(dead_code)]
    fn h3_fence_local(&mut self) -> Result<(), HostError> {
        let h = self.h3_fixture.as_mut().ok_or(HostError::Rejected)?;
        h.closed = true;
        if h.pending.is_some() || h.request.is_some() {
            h.uncertain = true;
            h.transport_failed = true;
            return Err(HostError::UnknownOutcome);
        }
        if h.uncertain {
            return Err(HostError::UnknownOutcome);
        }
        // A partial frame is an uncertain transport outcome, never a clean
        // discard. finish wipes its bytes but retains its allocation; keep the
        // reservation and sticky unknown until the owning Actor is destroyed.
        if self.decoder.finish().is_err() {
            h.uncertain = true;
            return Err(HostError::UnknownOutcome);
        }
        // Drop the old decoder (and its retained allocation) before scratch.
        drop(std::mem::take(&mut self.decoder));
        if let Some(consumer) = h.consumer.as_mut() {
            consumer.close();
        }
        h.sizes.clear();
        h.bytes = 0;
        h.aggregate.take();
        h.ack_slot.take();
        h.request_slot.take();
        h.ticket_slot.take();
        h.scratch.take();
        Ok(())
    }
    #[allow(dead_code)]
    fn h3_ack_observation(&mut self, serial: &str) -> Result<(), HostError> {
        let (id, lease) = {
            let h = self.h3_fixture.as_mut().ok_or(HostError::Rejected)?;
            let n = serial.parse::<u64>().map_err(|_| HostError::Rejected)?;
            if h.closed
                || h.source_closed
                || h.uncertain
                || h.pending.is_some()
                || h.request.is_some()
                || n.to_string() != serial
                || !h.sizes.contains_key(&n)
                || h.next_id >= 100_000
            {
                return Err(HostError::Rejected);
            }
            h.next_id += 1;
            (format!("h3-{}", h.next_id), h.lease.clone())
        };
        let request = json!({"protocol":2,"generation":self.generation,"contract":"native-code-history-v1","endpointVersion":1,"kind":"history.native.request","domain":"code-history","requestId":id,"method":"ack","params":{"sourceSerial":serial},"leaseId":lease});
        let frame = encode_frame(&request)?;
        {
            let h = self.h3_fixture.as_mut().ok_or(HostError::Rejected)?;
            h.ack_slot
                .as_mut()
                .ok_or(HostError::Rejected)?
                .resize(frame.len())
                .map_err(|_| HostError::Rejected)?;
            h.pending = Some(Ack {
                id: id.clone(),
                serial: serial.into(),
                deadline: Instant::now() + OPERATION_TIMEOUT,
            });
        }
        if self.pipe.write(&frame).is_err() {
            self.h3_fixture_transport_failure();
            return Err(HostError::UnknownOutcome);
        }
        Ok(())
    }
    #[cfg(test)]
    pub(super) fn h3_fixture_close(&mut self) -> Result<(), HostError> {
        self.h3_fence_local()
    }
    #[cfg(test)]
    pub(super) fn h3_fixture_ack(&mut self, serial: &str) -> Result<(), HostError> {
        self.h3_ack_observation(serial)
    }
    pub(super) fn h3_fixture_before_read(&mut self) -> Result<(), HostError> {
        if let Some(h) = self.h3_fixture.as_mut() {
            if h.closed || h.transport_failed {
                return Err(HostError::Rejected);
            }
            let now = Instant::now();
            if h.request_deadline.is_some_and(|deadline| now >= deadline)
                || h.pending.as_ref().is_some_and(|ack| now >= ack.deadline)
            {
                h.uncertain = true;
                h.transport_failed = true;
                return Err(HostError::UnknownOutcome);
            }
        }
        Ok(())
    }
    pub(super) fn h3_fixture_read(&mut self, input: &[u8]) -> Result<(), HostError> {
        let tracing = self.measurement_history.is_some();
        self.h3_fixture_before_read()?;
        if input.len() > 8192 {
            if tracing { eprintln!("measurement-history: stage=read-rejected category=chunk-capacity"); }
            self.h3_fixture_transport_failure();
            return Err(HostError::Rejected);
        }
        let mut rest = input;
        let mut batch: Vec<(Zeroizing<Vec<u8>>, Value)> = Vec::new();
        loop {
            if rest.is_empty() {
                break;
            }
            let one = match self.decoder.push_one(&mut rest) {
                Ok(v) => v,
                Err(e) => {
                    if tracing { eprintln!("measurement-history: stage=read-rejected category=frame-decode"); }
                    self.h3_fixture_transport_failure();
                    return Err(e);
                }
            };
            if self.decoder.buffered_capacity() > 1024 * 1024 {
                if tracing { eprintln!("measurement-history: stage=read-rejected category=decoder-capacity"); }
                self.h3_fixture_transport_failure();
                return Err(HostError::Rejected);
            }
            if let Some((raw, value)) = one {
                if raw.capacity() > 1024 * 1024 {
                    if tracing { eprintln!("measurement-history: stage=read-rejected category=frame-capacity"); }
                    self.h3_fixture_transport_failure();
                    return Err(HostError::Rejected);
                }
                batch.push((raw, value));
                continue;
            }
            #[cfg(test)]
            if let Some(first) = batch.first() {
                let charged = self.handle.budget.snapshot().1;
                if let Some(h) = self.h3_fixture.as_mut() {
                    h.peak = (
                        first.0.capacity(),
                        self.decoder.buffered_capacity(),
                        charged,
                    );
                }
            }
            break;
        }
        for (raw, _) in &batch {
            if let Err(e) = unique(raw) {
                if tracing { eprintln!("measurement-history: stage=read-rejected category=duplicate-field"); }
                self.h3_fixture_transport_failure();
                return Err(e);
            }
        }
        for (raw, value) in batch {
            // Finite labels only. Never log frame contents, IDs or paths.
            let category = match (value["kind"].as_str(), value["domain"].as_str()) {
                (Some("history.native.invalidated"), _) => "history-event",
                (Some("history.native.response"), _) => "history-response",
                (Some("state.invalidated"), Some("code")) => "code-invalidation",
                (Some("response"), _) => "code-response",
                (Some("semantic.request"), _) => "semantic-request",
                _ => "other-frame",
            };
            let response_method = match value["method"].as_str() {
                Some("bind") => "bind", Some("observe") => "observe",
                Some("readPage") => "read-page", Some("readBody") => "read-body",
                Some("ack") => "ack", Some("close") => "close", _ => "other",
            };
            let response_serial = value["result"]["sourceSerial"].as_str().and_then(|s|s.parse::<u64>().ok());
            let response_error = value.get("error").is_some();
            let result = match value["kind"].as_str() {
                Some("history.native.invalidated") => self.h3_fixture_event(&raw),
                Some("history.native.response") => self.h3_fixture_response(&raw, &value),
                _ => self.accept(value),
            };
            if let Err(e) = result {
                if tracing {
                    eprintln!("measurement-history: stage=read-rejected category={category} code={}", e.code());
                    if category == "history-response" {
                        // Fixed method labels and bounded counters only; never log owner,
                        // request, frame, message text, token, or filesystem identity.
                        if let Some(h) = self.h3_fixture.as_ref() {
                            let expected = match h.request.as_ref().and_then(|r| r["method"].as_str()) {
                                Some("bind") => "bind", Some("observe") => "observe",
                                Some("readPage") => "read-page", Some("readBody") => "read-body",
                                Some("close") => "close", _ => "none",
                            };
                            let serial = response_serial;
                            let ack_serial = h.pending.as_ref().and_then(|ack|ack.serial.parse::<u64>().ok());
                            let latest = h.consumer.as_ref().and_then(|consumer|consumer.latest_serial());
                            let error = response_error;
                            eprintln!("measurement-history: stage=response-context method={response_method} expected={expected} error={error} ack_pending={} retained={} serial={serial:?} ack_serial={ack_serial:?} latest={latest:?}", h.pending.is_some(), h.sizes.len());
                        }
                    }
                }
                self.h3_fixture_transport_failure();
                return Err(e);
            }
        }
        Ok(())
    }
    fn h3_fixture_event(&mut self, raw: &[u8]) -> Result<(), HostError> {
        let text = std::str::from_utf8(raw).map_err(|_| HostError::Rejected)?;
        let parsed: Value = serde_json::from_str(text).map_err(|_| HostError::Rejected)?;
        let n = parsed["sourceSerial"]
            .as_str()
            .and_then(|s| s.parse::<u64>().ok())
            .ok_or(HostError::Rejected)?;
        let h = self.h3_fixture.as_mut().ok_or(HostError::Rejected)?;
        if h.closed || h.source_closed || h.transport_failed {
            return Err(HostError::Rejected);
        }
        let extra = if h.sizes.contains_key(&n) {
            0
        } else {
            raw.len().checked_add(4).ok_or(HostError::Rejected)?
        };
        let total = h.bytes.checked_add(extra).ok_or(HostError::Rejected)?;
        h.aggregate
            .as_mut()
            .ok_or(HostError::Rejected)?
            .resize(total)
            .map_err(|_| HostError::Rejected)?;
        let disposition = match h.consumer.as_mut().ok_or(HostError::Rejected)?.ingest(text) {
            Ok(d) => d,
            Err(_) => {
                if self.measurement_history.is_some() { eprintln!("measurement-history: stage=event-rejected category=typed-admission"); }
                let _ = h
                    .aggregate
                    .as_mut()
                    .ok_or(HostError::Rejected)?
                    .resize(h.bytes);
                return Err(HostError::Rejected);
            }
        };
        if extra != 0 {
            h.sizes.insert(n, extra);
            h.bytes = total;
        }
        h.uncertain = if self.measurement_history.is_some() {
            h.uncertain || matches!(disposition, Disposition::Unknown | Disposition::Unlinked)
        } else { disposition == Disposition::Unknown };
        #[cfg(test)]
        { h.observed_event = Some(parsed.clone()); }
        self.h3_measurement_candidate(&parsed, false)?;
        if self.measurement_history.is_some() {
            let latest=self.h3_fixture.as_ref().and_then(|h|h.measurement_candidate.as_ref());
            let mut state=self.handle.shared.lock().map_err(|_|HostError::UnknownOutcome)?;
            // The refresh retains its pre-request baseline after the public
            // snapshot is cleared. A changed or unknown event is sticky even
            // if a subsequent event returns to the previous revision.
            let same = match (state.measurement_history.as_ref().or(state.measurement_history_anchor.as_ref()),latest) {
                (Some(old),Some(new))=>same_measurement_history(old,new),
                (None,_)=>true, _=>false,
            };
            if let Some(refresh)=state.measurement_refresh.as_mut() {
                if !latest.is_some_and(|new|same_measurement_history(&refresh.baseline,new)) {
                    refresh.state=MeasurementRefreshState::Failed;
                }
            }
            // Even an unchanged revision has a new source serial. Hide the
            // snapshot until its ACK, retaining only a compatible baseline.
            state.measurement_history = None;
            if !same {
                state.measurement_history_anchor = None;
                state.measurement_history_causal = None;
            }
            // Only an actual source-published Code event can extend the last
            // ACKed baseline. The event is delivered before its matching Code
            // invalidation on the same owned pipe; mere numeric equality is
            // not a source or owner witness.
            if parsed["cause"]["kind"] == "code-event" {
                let base = state.measurement_history_anchor.as_ref().or_else(||state.measurement_refresh.as_ref().map(|r|&r.baseline));
                let candidate = latest.filter(|new| new.code_revision.is_some() && base.is_some_and(|old|same_measurement_history(old,new))).cloned();
                state.measurement_history_causal = candidate;
            }
        }
        Ok(())
    }
    fn h3_fixture_response(&mut self, raw: &[u8], v: &Value) -> Result<(), HostError> {
        let tracing = self.measurement_history.is_some();
        if self
            .h3_fixture
            .as_ref()
            .is_some_and(|h| h.request.is_some())
        {
            return self.h3_operation_response(raw, v);
        }
        let h = self.h3_fixture.as_mut().ok_or(HostError::Rejected)?;
        let ack = h.pending.as_ref().ok_or(HostError::Rejected)?;
        exact(
            v,
            &[
                "protocol",
                "generation",
                "contract",
                "endpointVersion",
                "kind",
                "domain",
                "leaseId",
                "requestId",
                "method",
                "result",
            ],
        )?;
        if v["protocol"] != 2
            || v["generation"].as_str() != Some(self.generation.as_str())
            || v["contract"] != "native-code-history-v1"
            || v["endpointVersion"] != 1
            || v["kind"] != "history.native.response"
            || v["domain"] != "code-history"
            || v["leaseId"].as_str() != Some(h.lease.as_str())
            || v["requestId"].as_str() != Some(ack.id.as_str())
            || v["method"] != "ack"
        {
            return Err(HostError::Rejected);
        }
        exact(&v["result"], &["acknowledgedSourceSerial"])?;
        if v["result"]["acknowledgedSourceSerial"].as_str() != Some(ack.serial.as_str()) {
            return Err(HostError::Rejected);
        }
        h.ack_slot
            .as_mut()
            .ok_or(HostError::Rejected)?
            .resize(raw.len().checked_add(4).ok_or(HostError::Rejected)?)
            .map_err(|_| HostError::Rejected)?;
        let serial = ack.serial.clone();
        h.consumer
            .as_mut()
            .ok_or(HostError::Rejected)?
            .acknowledge(&serial)
            .map_err(|_| {
                if tracing {
                    eprintln!("measurement-history: stage=ack-consumer-rejected");
                }
                HostError::Rejected
            })?;
        let n = serial.parse::<u64>().map_err(|_| HostError::Rejected)?;
        let size = h.sizes.remove(&n).ok_or(HostError::Rejected)?;
        h.bytes -= size;
        h.aggregate
            .as_mut()
            .ok_or(HostError::Rejected)?
            .resize(h.bytes)
            .map_err(|_| HostError::Rejected)?;
        h.measurement_last_ack = h.measurement_last_ack.max(n);
        h.pending = None;
        h.ack_slot
            .as_mut()
            .ok_or(HostError::Rejected)?
            .resize(0)
            .map_err(|_| HostError::Rejected)?;
        Ok(())
    }
}
