//! Private bounded phase-file transport constructed from an admitted source binding.
//! A later lifecycle owner must retain this value, its original profile and join until actual settlement;
//! dropping a live owner is not cleanup or proof of lease release.
use crate::continuation_measurement_contract::PhaseSource;
use crate::continuation_measurement_contract::{digest, valid_hash, ValidatedMeasurementPlan};
use musebench_platform::profile::{PhaseRead, PhaseReceiptSlot, PilotProfile, UiRequestSlot};
use serde::{
    de::{MapAccess, SeqAccess, Visitor},
    Deserialize, Deserializer, Serialize,
};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fmt,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, SyncSender, TryRecvError},
        Arc,
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};
use std::{sync::mpsc, thread};

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PhaseBinding {
    pub contract_id: String,
    pub contract_sha256: String,
    pub source_policy_id: String,
    pub source_policy_sha256: String,
    pub session_id: String,
    pub target: String,
    pub phase_id: String,
    pub plan_sha256: String,
    pub plan_file_sha256: String,
    pub source_owner_id: String,
    pub source_generation: String,
    pub source_pid: u64,
    pub app_owner_id: String,
    pub app_generation: String,
    pub app_pid: u64,
    pub app_created_at: String,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum State {
    AwaitArmed,
    AwaitActive,
    Running,
    AwaitTerminal,
    Terminal,
    Failed,
    Unknown,
    Stopped,
}
#[derive(Clone, Debug)]
pub(crate) struct Snapshot {
    pub state: State,
    pub operation_pending: bool,
    pub retains_worker: bool,
    pub source_sequence: u64,
    pub future_count: usize,
}
type R<T> = Result<T, &'static str>;
const SCOPE: &str = "continuation-source-phase-v3";
const POLICY: &str = "code-source-v3-guard4-cadence250-policy-1";
const POLICY_HASH: &str = "f179b320c2c24052d9c7e3067499f7e7c5393dcf3874b994082372ccf377ebe3";
const CONTRACT: &str = "continuation-measurement-v3-contract-2";
const CONTRACT_HASH: &str = "8990826feec9b51da304b315a2e71b606e6d56dd9e2bcfbdacb64f98f141ec1e";
const MAX_SAFE: u64 = 9007199254740991;
fn source_text(s: &str) -> bool {
    !s.is_empty()
        && s.encode_utf16().count() <= 160
        && !s
            .chars()
            .any(|c| matches!(c, '\u{0000}'..='\u{001f}' | '\u{007f}'))
}
fn text(v: &Value) -> bool {
    v.as_str().is_some_and(source_text)
}
fn hash(v: &Value) -> bool {
    v.as_str().is_some_and(valid_hash)
}
fn finite(v: &Value) -> bool {
    v.as_f64().is_some_and(|n| n.is_finite() && n >= 0.0)
}
fn count(v: &Value) -> bool {
    v.as_u64().is_some_and(|n| n <= MAX_SAFE)
}
fn exact(v: &Value, keys: &[&str]) -> bool {
    v.as_object()
        .is_some_and(|o| o.len() == keys.len() && keys.iter().all(|k| o.contains_key(*k)))
}
fn history(v: &Value) -> bool {
    exact(v, &["status", "reason"])
        && v["status"] == "unavailable"
        && v["reason"] == "task-specific-history-revision-unavailable"
}
fn iso_millis(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() != 24
        || b[4] != b'-'
        || b[7] != b'-'
        || b[10] != b'T'
        || b[13] != b':'
        || b[16] != b':'
        || b[19] != b'.'
        || b[23] != b'Z'
    {
        return false;
    }
    let number = |start: usize, end: usize| -> Option<u32> {
        let mut n = 0u32;
        for &c in &b[start..end] {
            if !c.is_ascii_digit() {
                return None;
            }
            n = n * 10 + u32::from(c - b'0');
        }
        Some(n)
    };
    let (Some(y), Some(m), Some(d), Some(h), Some(min), Some(sec), Some(_ms)) = (
        number(0, 4),
        number(5, 7),
        number(8, 10),
        number(11, 13),
        number(14, 16),
        number(17, 19),
        number(20, 23),
    ) else {
        return false;
    };
    let leap = y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    let days = match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return false,
    };
    d >= 1 && d <= days && h < 24 && min < 60 && sec < 60
}
fn slot_name(slot: PhaseReceiptSlot) -> R<String> {
    Ok(match slot {
        PhaseReceiptSlot::Armed => "armed".into(),
        PhaseReceiptSlot::Active => "active".into(),
        PhaseReceiptSlot::Checkpoint(n) if n <= 11 => format!("checkpoint-{n:02}"),
        PhaseReceiptSlot::Checkpoint(_) => return Err("checkpoint"),
        PhaseReceiptSlot::Guard => "guard".into(),
        PhaseReceiptSlot::Terminal => "terminal".into(),
        PhaseReceiptSlot::Failure => "failure".into(),
        PhaseReceiptSlot::SourceClosed => "source-closed".into(),
        PhaseReceiptSlot::LateCloseObservation => "late-close-observation".into(),
    })
}

// Duplicate-aware JSON visitor. Finite fractional times are preserved; counters are
// validated per field. serde_json's default Value deserializer accepts duplicate keys.
struct Unique(Value);
impl<'de> Deserialize<'de> for Unique {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Unique;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("duplicate-free JSON")
            }
            fn visit_bool<E: serde::de::Error>(self, v: bool) -> Result<Unique, E> {
                Ok(Unique(json!(v)))
            }
            fn visit_i64<E: serde::de::Error>(self, v: i64) -> Result<Unique, E> {
                Ok(Unique(json!(v)))
            }
            fn visit_u64<E: serde::de::Error>(self, v: u64) -> Result<Unique, E> {
                Ok(Unique(json!(v)))
            }
            fn visit_f64<E: serde::de::Error>(self, v: f64) -> Result<Unique, E> {
                if !v.is_finite() {
                    return Err(E::custom("nonfinite"));
                }
                Ok(Unique(json!(v)))
            }
            fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<Unique, E> {
                Ok(Unique(json!(v)))
            }
            fn visit_string<E: serde::de::Error>(self, v: String) -> Result<Unique, E> {
                Ok(Unique(json!(v)))
            }
            fn visit_unit<E: serde::de::Error>(self) -> Result<Unique, E> {
                Ok(Unique(Value::Null))
            }
            fn visit_none<E: serde::de::Error>(self) -> Result<Unique, E> {
                Ok(Unique(Value::Null))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut a: A) -> Result<Unique, A::Error> {
                let mut out = Vec::new();
                while let Some(Unique(v)) = a.next_element()? {
                    out.push(v)
                }
                Ok(Unique(Value::Array(out)))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut a: A) -> Result<Unique, A::Error> {
                let mut out = serde_json::Map::new();
                while let Some((k, Unique(v))) = a.next_entry::<String, Unique>()? {
                    if out.insert(k, v).is_some() {
                        return Err(serde::de::Error::custom("duplicate"));
                    }
                }
                Ok(Unique(Value::Object(out)))
            }
        }
        d.deserialize_any(V)
    }
}
fn parse(raw: &[u8]) -> R<Value> {
    if raw.len() > 16384 || std::str::from_utf8(raw).is_err() {
        return Err("wire bound");
    }
    let Unique(v) = serde_json::from_slice(raw).map_err(|_| "wire JSON")?;
    Ok(v)
}
fn streams(v: &Value) -> bool {
    let Some(rows) = v.as_array() else {
        return false;
    };
    rows.len() == 4
        && rows.iter().enumerate().all(|(i, r)| {
            exact(
                r,
                &[
                    "taskId",
                    "bodyId",
                    "chunks",
                    "firstPayloadAtMs",
                    "lastPayloadAtMs",
                    "maxGapMs",
                    "textSha256",
                    "utf8Bytes",
                    "recordRevision",
                ],
            ) && r["taskId"] == format!("fixture-stream-{i}")
                && r["bodyId"] == format!("runtime:stream-chat-{i}")
                && count(&r["chunks"])
                && r["chunks"].as_u64().unwrap_or(0) > 0
                && finite(&r["firstPayloadAtMs"])
                && finite(&r["lastPayloadAtMs"])
                && r["firstPayloadAtMs"].as_f64() <= r["lastPayloadAtMs"].as_f64()
                && finite(&r["maxGapMs"])
                && r["maxGapMs"].as_f64().is_some_and(|n| n <= 250.0)
                && hash(&r["textSha256"])
                && count(&r["utf8Bytes"])
                && r["utf8Bytes"].as_u64().unwrap_or(0) > 0
                && hash(&r["recordRevision"])
        })
}
fn payload(kind: &str, p: &Value, duration: u64) -> bool {
    match kind {
        "armed" => {
            exact(
                p,
                &[
                    "streamTaskIds",
                    "emittedChunks",
                    "fixedHistoryBinding",
                    "runtimeAcceptance",
                ],
            ) && p["streamTaskIds"]
                == json!([
                    "fixture-stream-0",
                    "fixture-stream-1",
                    "fixture-stream-2",
                    "fixture-stream-3"
                ])
                && p["emittedChunks"] == json!([0, 0, 0, 0])
                && history(&p["fixedHistoryBinding"])
                && p["runtimeAcceptance"] == false
        }
        "active" => {
            exact(
                p,
                &[
                    "readyRequestSha256",
                    "firstPayloadAtMs",
                    "streams",
                    "fixedHistoryBinding",
                ],
            ) && hash(&p["readyRequestSha256"])
                && p["firstPayloadAtMs"]
                    .as_array()
                    .is_some_and(|a| a.len() == 4 && a.iter().all(finite))
                && streams(&p["streams"])
                && history(&p["fixedHistoryBinding"])
        }
        "failure" => {
            exact(p, &["reason", "pending", "runtimeAcceptance"])
                && text(&p["reason"])
                && p["runtimeAcceptance"] == false
                && (p["pending"].is_null()
                    || exact(&p["pending"], &["operation", "startedAtMs"])
                        && text(&p["pending"]["operation"])
                        && finite(&p["pending"]["startedAtMs"]))
        }
        "source-closed" | "late-close-observation" => {
            exact(
                p,
                &[
                    "sourceDrain",
                    "hostDrainReceiptSha256",
                    "operationId",
                    "leaseRelease",
                    "closeOriginMs",
                    "observedAtMs",
                ],
            ) && p["sourceDrain"]
                == (if kind == "source-closed" {
                    "confirmed"
                } else {
                    "observed-late"
                })
                && hash(&p["hostDrainReceiptSha256"])
                && text(&p["operationId"])
                && p["leaseRelease"] == "pending"
                && finite(&p["closeOriginMs"])
                && finite(&p["observedAtMs"])
                && p["closeOriginMs"]
                    .as_f64()
                    .zip(p["observedAtMs"].as_f64())
                    .is_some_and(|(origin, observed)| {
                        observed >= origin
                            && (kind != "source-closed" || observed - origin < 5000.0)
                    })
        }
        "guard" => {
            exact(
                p,
                &[
                    "startMs",
                    "endMs",
                    "observedThroughMs",
                    "cumulativeSamples",
                    "observationDigest",
                    "lastObservationAtMs",
                    "streams",
                ],
            ) && p["startMs"] == duration
                && p["endMs"] == duration + 4000
                && finite(&p["observedThroughMs"])
                && count(&p["cumulativeSamples"])
                && hash(&p["observationDigest"])
                && finite(&p["lastObservationAtMs"])
                && streams(&p["streams"])
        }
        "terminal" => {
            exact(
                p,
                &[
                    "status",
                    "endedRequestSha256",
                    "checkpoints",
                    "samples",
                    "observationDigest",
                    "lastObservationAtMs",
                    "streams",
                    "fixedHistoryBinding",
                    "sourceDrain",
                    "leaseRelease",
                    "runtimeAcceptance",
                    "presentationVerified",
                ],
            ) && p["status"] == "source-complete"
                && hash(&p["endedRequestSha256"])
                && p["checkpoints"] == duration / 10000
                && count(&p["samples"])
                && hash(&p["observationDigest"])
                && finite(&p["lastObservationAtMs"])
                && streams(&p["streams"])
                && history(&p["fixedHistoryBinding"])
                && p["sourceDrain"] == "pending"
                && p["leaseRelease"] == "pending"
                && p["runtimeAcceptance"] == false
                && p["presentationVerified"] == false
        }
        name if name.starts_with("checkpoint-") => {
            let Ok(i) = name[11..].parse::<u64>() else {
                return false;
            };
            exact(
                p,
                &[
                    "index",
                    "startMs",
                    "endMs",
                    "observedThroughMs",
                    "cumulativeSamples",
                    "observationDigest",
                    "lastObservationAtMs",
                    "streams",
                    "fixedHistoryBinding",
                ],
            ) && i < duration / 10000
                && p["index"] == i
                && p["startMs"] == i * 10000
                && p["endMs"] == (i + 1) * 10000
                && finite(&p["observedThroughMs"])
                && count(&p["cumulativeSamples"])
                && hash(&p["observationDigest"])
                && finite(&p["lastObservationAtMs"])
                && streams(&p["streams"])
                && history(&p["fixedHistoryBinding"])
        }
        _ => false,
    }
}

struct Record {
    slot: String,
    value: Value,
    raw: Vec<u8>,
}
enum Job {
    Read(PhaseReceiptSlot),
    Publish(UiRequestSlot, Vec<u8>),
    Stop,
}
struct Command {
    id: u64,
    job: Job,
    #[cfg(test)]
    gate: Option<(SyncSender<()>, Receiver<()>)>,
    #[cfg(test)]
    fault: Option<FixtureWorkerFault>,
}
struct Completion {
    id: u64,
    result: R<PhaseRead>,
    slot: Option<PhaseReceiptSlot>,
    publish: Option<(UiRequestSlot, Vec<u8>)>,
}
struct Pending {
    id: u64,
    deadline: Instant,
}
#[cfg(test)]
#[derive(Clone, Copy, Debug)]
pub(crate) enum FixtureWorkerFault {
    WrongId,
    Panic,
    LostResult,
    DuplicateResult,
    PanicAfterSend,
}
#[must_use = "retain this owner and its worker until actual settlement"]
pub(crate) struct MeasurementTransport {
    owner: Arc<PilotProfile>,
    plan: ValidatedMeasurementPlan,
    binding: PhaseBinding,
    tx: SyncSender<Command>,
    rx: Receiver<Completion>,
    join: Option<JoinHandle<()>>,
    join_failed: bool,
    stopped: Arc<AtomicBool>,
    pending: Option<Pending>,
    next_id: u64,
    last_poll: Option<Instant>,
    state: State,
    source_seq: u64,
    source_hash: Option<String>,
    released: bool,
    last_source_elapsed: Option<f64>,
    last_streams: Option<Value>,
    last_samples: Option<u64>,
    admitted: BTreeMap<String, Vec<u8>>,
    future: BTreeMap<u64, Record>,
    ui_seq: u64,
    ui_hash: Option<String>,
    ready_hash: Option<String>,
    active_hash: Option<String>,
    ended_hash: Option<String>,
    origin: Option<Instant>,
    #[cfg(test)]
    gate: Option<(SyncSender<()>, Receiver<()>)>,
    #[cfg(test)]
    fixture_fault: Option<FixtureWorkerFault>,
}
impl MeasurementTransport {
    pub(crate) fn new_guarded(
        owner: Arc<PilotProfile>,
        plan: ValidatedMeasurementPlan,
        binding: PhaseBinding,
    ) -> R<Self> {
        if !matches!(plan.phase_source(),PhaseSource::GuardedCode{source_duration_ms} if source_duration_ms==plan.duration_ms()+4000)
            || !iso_millis(&binding.app_created_at)
            || plan.profile_id() != "code-active120"
            || !matches!(plan.duration_ms(), 30000 | 120000)
            || binding.contract_id != CONTRACT
            || binding.contract_sha256 != CONTRACT_HASH
            || binding.source_policy_id != POLICY
            || binding.source_policy_sha256 != POLICY_HASH
            || binding.target != "native"
            || binding.session_id != plan.binding.session_id
            || binding.plan_sha256 != plan.plan_sha256()
            || !valid_hash(&binding.plan_file_sha256)
            || binding.source_pid == 0
            || binding.source_pid > MAX_SAFE
            || binding.app_pid == 0
            || binding.app_pid > MAX_SAFE
            || [
                &binding.phase_id,
                &binding.source_owner_id,
                &binding.source_generation,
                &binding.app_owner_id,
                &binding.app_generation,
            ]
            .iter()
            .any(|s| !source_text(s))
        {
            return Err("binding");
        }
        let (tx, commands) = mpsc::sync_channel::<Command>(1);
        let (results, rx) = mpsc::sync_channel(1);
        let stopped = Arc::new(AtomicBool::new(false));
        let worker_stopped = stopped.clone();
        let retained = owner.clone();
        let join = thread::spawn(move || {
            while let Ok(command) = commands.recv() {
                if matches!(command.job, Job::Stop) {
                    break;
                }
                #[cfg(test)]
                if let Some((entered, release)) = command.gate {
                    let _ = entered.send(());
                    let _ = release.recv();
                }
                let (result, slot, publish) = match command.job {
                    Job::Read(slot) => (
                        retained
                            .read_measurement_phase(slot)
                            .map_err(|_| "read failed"),
                        Some(slot),
                        None,
                    ),
                    Job::Publish(slot, bytes) => {
                        let result = retained
                            .publish_measurement_phase(slot, &bytes)
                            .map(|_| PhaseRead::Pending)
                            .map_err(|_| "publish failed");
                        (result, None, Some((slot, bytes)))
                    }
                    Job::Stop => break,
                };
                #[cfg(test)]
                if matches!(command.fault, Some(FixtureWorkerFault::Panic)) {
                    panic!("fixture worker fault");
                }
                #[cfg(test)]
                if matches!(command.fault, Some(FixtureWorkerFault::LostResult)) {
                    break;
                }
                #[cfg(test)]
                let completion_id = if matches!(command.fault, Some(FixtureWorkerFault::WrongId)) {
                    command.id.saturating_add(1)
                } else {
                    command.id
                };
                #[cfg(not(test))]
                let completion_id = command.id;
                if results
                    .send(Completion {
                        id: completion_id,
                        result,
                        slot,
                        publish,
                    })
                    .is_err()
                {
                    break;
                }
                #[cfg(test)]
                if matches!(command.fault, Some(FixtureWorkerFault::PanicAfterSend)) {
                    panic!("fixture worker fault after completion send");
                }
                #[cfg(test)]
                if matches!(command.fault, Some(FixtureWorkerFault::DuplicateResult))
                    && results
                        .send(Completion {
                            id: command.id,
                            result: Ok(PhaseRead::Pending),
                            slot: None,
                            publish: None,
                        })
                        .is_err()
                {
                    break;
                }
                if worker_stopped.load(Ordering::Acquire) {
                    break;
                }
            }
        });
        Ok(Self {
            owner,
            plan,
            binding,
            tx,
            rx,
            join: Some(join),
            join_failed: false,
            stopped,
            pending: None,
            next_id: 0,
            last_poll: None,
            state: State::AwaitArmed,
            source_seq: 0,
            source_hash: None,
            released: false,
            last_source_elapsed: None,
            last_streams: None,
            last_samples: None,
            admitted: BTreeMap::new(),
            future: BTreeMap::new(),
            ui_seq: 0,
            ui_hash: None,
            ready_hash: None,
            active_hash: None,
            ended_hash: None,
            origin: None,
            #[cfg(test)]
            gate: None,
            #[cfg(test)]
            fixture_fault: None,
        })
    }
    #[cfg(test)]
    pub(crate) fn synthetic(owner: Arc<PilotProfile>, plan: ValidatedMeasurementPlan, binding: PhaseBinding) -> R<Self> {
        Self::new_guarded(owner, plan, binding)
    }
    pub(crate) fn plan_clone(&self) -> ValidatedMeasurementPlan { self.plan.clone() }
    pub(crate) fn ready_committed(&self) -> bool { self.ready_hash.is_some() }
    fn fail<T>(&mut self, reason: &'static str) -> R<T> {
        if !matches!(self.state, State::Unknown | State::Stopped) {
            self.state = State::Failed
        }
        Err(reason)
    }
    fn enqueue(&mut self, job: Job, now: Instant, deadline: Instant) -> R<u64> {
        // Only the fixed source-close observation may run after terminal.
        // The worker still owns the original profile and one-operation slot;
        // this does not reopen UI publication or authorize owner release.
        let terminal_close = self.state == State::Terminal
            && matches!(&job, Job::Read(PhaseReceiptSlot::SourceClosed));
        if self.pending.is_some()
            || matches!(self.state, State::Failed | State::Unknown | State::Stopped)
            || (self.state == State::Terminal && !terminal_close)
            || deadline < now
        {
            return self.fail("operation unavailable");
        }
        let id = self.next_id.checked_add(1).ok_or("operation overflow")?;
        self.next_id = id;
        let command = Command {
            id,
            job,
            #[cfg(test)]
            gate: self.gate.take(),
            #[cfg(test)]
            fault: self.fixture_fault.take(),
        };
        if self.tx.try_send(command).is_err() {
            self.state = State::Unknown;
            return Err("worker handoff");
        }
        self.pending = Some(Pending { id, deadline });
        Ok(id)
    }
    pub(crate) fn try_read(
        &mut self,
        slot: PhaseReceiptSlot,
        now: Instant,
        deadline: Instant,
    ) -> R<u64> {
        slot_name(slot)?;
        self.enqueue(Job::Read(slot), now, deadline)
    }
    fn complete(&mut self, c: Completion) -> R<()> {
        let Some(p) = self.pending.take() else {
            self.state = State::Unknown;
            return Err("unexpected completion");
        };
        if c.id != p.id {
            self.state = State::Unknown;
            return Err("completion id");
        }
        let late = matches!(self.state, State::Unknown | State::Stopped | State::Failed);
        let result = c.result;
        if late {
            return result.map(|_| ());
        }
        match result {
            Err(e) => {
                self.state = State::Unknown;
                Err(e)
            }
            Ok(read) => {
                if let Some(slot) = c.slot {
                    match read {
                        PhaseRead::Pending => self.observe(slot, None),
                        PhaseRead::Present(bytes) => self.observe(slot, Some(&bytes)),
                    }
                } else if let Some((slot, bytes)) = c.publish {
                    self.commit_ui(slot, &bytes)
                } else {
                    self.state = State::Unknown;
                    Err("completion shape")
                }
            }
        }
    }
    fn disconnected(&mut self) -> R<()> {
        // A stopped, settled worker normally closes its result sender. The
        // retained join must still be retired; this is not cleanup evidence.
        if self.state == State::Stopped
            && self.stopped.load(Ordering::Acquire)
            && self.pending.is_none()
        {
            return Ok(());
        }
        // An outstanding or already-unknown result remains unknown.
        self.state = State::Unknown;
        Err("worker disconnected")
    }
    pub(crate) fn poll(&mut self, now: Instant) -> R<()> {
        if self.last_poll.is_some_and(|previous| now < previous) {
            self.state = State::Unknown;
            return Err("clock rollback");
        };
        self.last_poll = Some(now);
        let timed_out = self.pending.as_ref().is_some_and(|p| now > p.deadline);
        if timed_out {
            self.state = State::Unknown;
        }
        let result = match self.rx.try_recv() {
            Ok(c) => self.complete(c),
            Err(TryRecvError::Empty) => Ok(()),
            Err(TryRecvError::Disconnected) => self.disconnected(),
        };
        if timed_out {
            Err("operation timeout")
        } else {
            result
        }
    }
    pub(crate) fn stop(&mut self) {
        self.stopped.store(true, Ordering::Release);
        if self.state != State::Unknown && self.state != State::Failed {
            self.state = State::Stopped
        };
        if self.pending.is_none() {
            let _ = self.tx.try_send(Command {
                id: 0,
                job: Job::Stop,
                #[cfg(test)]
                gate: None,
                #[cfg(test)]
                fault: None,
            });
        }
    }
    // The lifecycle owner may poll this only after stop; it never waits on live I/O.
    pub(crate) fn retire(&mut self) -> R<bool> {
        if self.join_failed {
            return Err("worker panic");
        }
        if !self.stopped.load(Ordering::Acquire) || self.pending.is_some() {
            return Ok(false);
        }
        if self.join.as_ref().is_some_and(JoinHandle::is_finished) {
            let worker = self.join.take().ok_or("worker join missing")?;
            if worker.join().is_err() {
                self.join_failed = true;
                if self.state != State::Failed {
                    self.state = State::Unknown;
                }
                return Err("worker panic");
            }
            return Ok(true);
        }
        Ok(self.join.is_none())
    }
    pub(crate) fn snapshot(&self) -> Snapshot {
        Snapshot {
            state: self.state,
            operation_pending: self.pending.is_some(),
            retains_worker: self.join.is_some(),
            source_sequence: self.source_seq,
            future_count: self.future.len(),
        }
    }
    // Fixed-slot evidence is exposed only after the shared parser admitted it.
    // The raw record and profile authority remain held by this transport.
    pub(crate) fn admitted_source_hash(&self, slot: PhaseReceiptSlot) -> Option<String> {
        let name = slot_name(slot).ok()?;
        self.admitted.get(&name).map(|bytes| digest(bytes))
    }
    #[cfg(test)]
    pub(crate) fn pending_deadline_fixture(&self) -> Option<Instant> {
        self.pending.as_ref().map(|p| p.deadline)
    }
    // Set only by successful END commit, not by request construction/enqueue.
    // This immutable evidence survives later stop and does not imply drain.
    pub(crate) fn ended_committed(&self) -> bool {
        self.ended_hash.is_some()
    }
    #[cfg(test)]
    pub(crate) fn worker_join_failed_fixture(&self) -> bool {
        self.join_failed
    }
    #[cfg(test)]
    pub(crate) fn worker_finished_fixture(&self) -> bool {
        self.join.as_ref().is_some_and(JoinHandle::is_finished)
    }
    // Finite test-owned perturbation of the actual worker result path.
    #[cfg(test)]
    pub(crate) fn fault_next_fixture(&mut self, fault: FixtureWorkerFault) {
        self.fixture_fault = Some(fault);
    }
    #[cfg(test)]
    pub(crate) fn gate_next_fixture(&mut self, entered: SyncSender<()>, release: Receiver<()>) {
        self.gate = Some((entered, release));
    }
    #[cfg(test)]
    pub(crate) fn settle_fixture(&mut self, _now: Instant, limit: Duration) -> R<()> {
        match self.rx.recv_timeout(limit) {
            Ok(c) => self.complete(c),
            Err(mpsc::RecvTimeoutError::Timeout) => Err("fixture timeout"),
            Err(mpsc::RecvTimeoutError::Disconnected) => self.disconnected(),
        }
    }
    fn observe(&mut self, slot: PhaseReceiptSlot, bytes: Option<&[u8]>) -> R<()> {
        let name = slot_name(slot)?;
        if matches!(slot,PhaseReceiptSlot::Checkpoint(n) if u64::from(n)>=self.plan.duration_ms()/10000)
            && bytes.is_some()
        {
            return self.fail("inactive checkpoint");
        }
        let Some(raw) = bytes else {
            if self.admitted.contains_key(&name) || self.future.values().any(|v| v.slot == name) {
                return self.fail("admitted marker missing");
            }
            return Ok(());
        };
        if let Some(existing) = self.admitted.get(&name) {
            if existing == raw {
                return Ok(());
            }
            return self.fail("admitted bytes changed");
        }
        if let Some(existing) = self.future.values().find(|v| v.slot == name) {
            if existing.raw == raw {
                return Ok(());
            }
            return self.fail("future bytes changed");
        }
        let v = match parse(raw) {
            Ok(v) => v,
            Err(e) => return self.fail(e),
        };
        if !exact(
            &v,
            &[
                "schemaVersion",
                "scope",
                "kind",
                "binding",
                "sequence",
                "predecessorSha256",
                "sourceElapsedMs",
                "payload",
            ],
        ) || v["schemaVersion"] != 1
            || v["scope"] != SCOPE
            || v["kind"] != name
            || serde_json::to_value(&self.binding).ok().as_ref() != Some(&v["binding"])
            || !count(&v["sequence"])
            || v["sequence"].as_u64() == Some(0)
            || !(v["predecessorSha256"].is_null() || hash(&v["predecessorSha256"]))
            || !(v["sourceElapsedMs"].is_null() || finite(&v["sourceElapsedMs"]))
            || !payload(&name, &v["payload"], self.plan.duration_ms())
        {
            return self.fail("source schema");
        }
        if matches!(name.as_str(), "active" | "guard" | "terminal")
            || name.starts_with("checkpoint-")
        {
            let Some(elapsed) = v["sourceElapsedMs"].as_f64() else {
                return self.fail("released source elapsed missing");
            };
            let rows = v["payload"]["streams"].as_array().ok_or("stream shape")?;
            if rows
                .iter()
                .any(|row| row["lastPayloadAtMs"].as_f64().is_none_or(|n| n > elapsed))
            {
                return self.fail("stream exceeds source elapsed");
            }
            if name == "active" {
                let first = v["payload"]["firstPayloadAtMs"]
                    .as_array()
                    .ok_or("first payload")?;
                if first
                    .iter()
                    .zip(rows)
                    .any(|(time, row)| *time != row["firstPayloadAtMs"])
                {
                    return self.fail("first payload mismatch");
                }
            } else {
                let last = v["payload"]["lastObservationAtMs"]
                    .as_f64()
                    .ok_or("last observation")?;
                if last > elapsed
                    || rows
                        .iter()
                        .any(|row| row["lastPayloadAtMs"].as_f64().is_none_or(|n| n > last))
                {
                    return self.fail("observation chronology");
                }
                if name == "guard" || name.starts_with("checkpoint-") {
                    let through = v["payload"]["observedThroughMs"]
                        .as_f64()
                        .ok_or("observed through")?;
                    let end = v["payload"]["endMs"].as_f64().ok_or("end")?;
                    if through < end
                        || through > self.plan.duration_ms() as f64 + 4000.0
                        || through > elapsed
                    {
                        return self.fail("observed range");
                    }
                }
            }
        }
        let seq = v["sequence"].as_u64().ok_or("sequence")?;
        if seq <= self.source_seq
            || seq > 19
            || self.future.contains_key(&seq)
            || self.future.len() >= 19
        {
            return self.fail("source sequence");
        }
        self.future.insert(
            seq,
            Record {
                slot: name,
                value: v,
                raw: raw.to_vec(),
            },
        );
        while let Some(next) = self.future.remove(&(self.source_seq + 1)) {
            self.admit(next)?;
        }
        Ok(())
    }
    fn admit(&mut self, r: Record) -> R<()> {
        let v = &r.value;
        if v["predecessorSha256"].as_str() != self.source_hash.as_deref()
            || (self.source_seq == 0 && r.slot != "armed")
            || (r.slot == "armed" && (self.source_seq != 0 || !v["sourceElapsedMs"].is_null()))
            || (self.released && v["sourceElapsedMs"].is_null())
        {
            return self.fail("source lineage");
        }
        if let Some(elapsed) = v["sourceElapsedMs"].as_f64() {
            if self
                .last_source_elapsed
                .is_some_and(|previous| elapsed < previous)
            {
                return self.fail("source elapsed rollback");
            }
            self.released = true;
            self.last_source_elapsed = Some(elapsed);
        }
        if self.state == State::Failed
            && !matches!(r.slot.as_str(), "source-closed" | "late-close-observation")
        {
            return self.fail("source already failed");
        }
        if let Some(current) = v["payload"]["streams"].as_array() {
            if let Some(previous) = self.last_streams.as_ref().and_then(Value::as_array) {
                for (old, new) in previous.iter().zip(current) {
                    let old_chunks = old["chunks"].as_u64().ok_or("prior chunks")?;
                    let new_chunks = new["chunks"].as_u64().ok_or("new chunks")?;
                    if new_chunks < old_chunks
                        || new["utf8Bytes"].as_u64() < old["utf8Bytes"].as_u64()
                        || new["lastPayloadAtMs"].as_f64() < old["lastPayloadAtMs"].as_f64()
                        || new["maxGapMs"].as_f64() < old["maxGapMs"].as_f64()
                        || new["firstPayloadAtMs"] != old["firstPayloadAtMs"]
                        || (new_chunks == old_chunks && new != old)
                    {
                        return self.fail("source stream regressed");
                    }
                }
            }
            self.last_streams = Some(v["payload"]["streams"].clone());
        }
        let sample_value = if r.slot.starts_with("checkpoint-") || r.slot == "guard" {
            Some(&v["payload"]["cumulativeSamples"])
        } else if r.slot == "terminal" {
            Some(&v["payload"]["samples"])
        } else {
            None
        };
        if let Some(value) = sample_value {
            let n = value.as_u64().ok_or("sample count")?;
            if n == 0 || self.last_samples.is_some_and(|previous| n < previous) {
                return self.fail("source samples regressed");
            }
            self.last_samples = Some(n);
        }
        match r.slot.as_str() {
            "armed" => {
                if self.state != State::AwaitArmed {
                    return self.fail("armed order");
                }
                self.state = State::AwaitActive;
            }
            "active" => {
                if self.state != State::AwaitActive
                    || self.ready_hash.as_deref() != v["payload"]["readyRequestSha256"].as_str()
                    || v["sourceElapsedMs"].is_null()
                {
                    return self.fail("active lineage");
                }
                self.active_hash = Some(digest(&r.raw));
            }
            "failure" => {
                if !matches!(self.state, State::Unknown | State::Stopped) {
                    self.state = State::Failed;
                }
            }
            "source-closed" | "late-close-observation" => {
                if !matches!(
                    self.state,
                    State::Terminal | State::Unknown | State::Stopped
                ) {
                    self.state = State::Failed;
                }
            }
            "terminal" => {
                if self
                    .future
                    .values()
                    .any(|pending| pending.slot == "failure")
                    || self.state != State::AwaitTerminal
                    || self.ended_hash.as_deref() != v["payload"]["endedRequestSha256"].as_str()
                    || !self.admitted.contains_key("guard")
                    || (0..self.plan.duration_ms() / 10000)
                        .any(|i| !self.admitted.contains_key(&format!("checkpoint-{i:02}")))
                {
                    return self.fail("terminal lineage");
                }
                self.state = State::Terminal;
            }
            "guard" => {
                if self.active_hash.is_none()
                    || (0..self.plan.duration_ms() / 10000)
                        .any(|i| !self.admitted.contains_key(&format!("checkpoint-{i:02}")))
                {
                    return self.fail("guard order");
                }
            }
            name if name.starts_with("checkpoint-") => {
                let index = v["payload"]["index"].as_u64().ok_or("checkpoint index")?;
                if self.active_hash.is_none()
                    || (0..index)
                        .any(|i| !self.admitted.contains_key(&format!("checkpoint-{i:02}")))
                    || self.admitted.contains_key("guard")
                {
                    return self.fail("checkpoint order");
                }
            }
            _ => {}
        }
        self.source_seq += 1;
        self.source_hash = Some(digest(&r.raw));
        self.admitted.insert(r.slot, r.raw);
        Ok(())
    }
    #[cfg(test)]
    pub(crate) fn observe_fixture(
        &mut self,
        slot: PhaseReceiptSlot,
        bytes: Option<&[u8]>,
    ) -> R<()> {
        self.observe(slot, bytes)
    }
    fn build_ui(&self, slot: UiRequestSlot, receipt: &str, elapsed: Option<f64>) -> R<Vec<u8>> {
        if !valid_hash(receipt)
            || matches!(
                self.state,
                State::Failed | State::Unknown | State::Stopped | State::Terminal
            )
        {
            return Err("UI fenced");
        }
        let (kind, seq, source, payload) = match slot {
            UiRequestSlot::Ready => {
                if self.state != State::AwaitActive
                    || self.ui_seq != 0
                    || self.future.values().any(|r| r.slot == "failure")
                {
                    return Err("ready order");
                }
                (
                    "ui-ready",
                    1,
                    self.source_hash.as_ref().ok_or("armed missing")?,
                    json!({"readinessReceiptSha256":receipt}),
                )
            }
            UiRequestSlot::Started => {
                if self.state != State::AwaitActive || self.ui_seq != 1 {
                    return Err("started order");
                }
                (
                    "ui-started",
                    2,
                    self.active_hash.as_ref().ok_or("active missing")?,
                    json!({"phaseStartReceiptSha256":receipt,"uiElapsedMs":0}),
                )
            }
            UiRequestSlot::Ended => {
                if self.state != State::Running || self.ui_seq != 2 {
                    return Err("ended order");
                }
                (
                    "ui-ended",
                    3,
                    self.active_hash.as_ref().ok_or("active missing")?,
                    json!({"phaseEndReceiptSha256":receipt,"uiElapsedMs":elapsed.ok_or("elapsed")?}),
                )
            }
        };
        let mut bytes=serde_json::to_vec(&json!({"schemaVersion":1,"scope":SCOPE,"kind":kind,"binding":self.binding,"sequence":seq,"predecessorSha256":self.ui_hash,"sourceReceiptSha256":source,"payload":payload})).map_err(|_|"serialize")?;
        bytes.push(b'\n');
        if bytes.len() > 16384 {
            return Err("UI bound");
        }
        Ok(bytes)
    }
    fn commit_ui(&mut self, slot: UiRequestSlot, bytes: &[u8]) -> R<()> {
        let v = parse(bytes)?;
        let (kind, seq, source) = match slot {
            UiRequestSlot::Ready => ("ui-ready", 1, self.source_hash.as_ref()),
            UiRequestSlot::Started => ("ui-started", 2, self.active_hash.as_ref()),
            UiRequestSlot::Ended => ("ui-ended", 3, self.active_hash.as_ref()),
        };
        let keys = match slot {
            UiRequestSlot::Ready => vec!["readinessReceiptSha256"],
            UiRequestSlot::Started => vec!["phaseStartReceiptSha256", "uiElapsedMs"],
            UiRequestSlot::Ended => vec!["phaseEndReceiptSha256", "uiElapsedMs"],
        };
        if !exact(
            &v,
            &[
                "schemaVersion",
                "scope",
                "kind",
                "binding",
                "sequence",
                "predecessorSha256",
                "sourceReceiptSha256",
                "payload",
            ],
        ) || v["schemaVersion"] != 1
            || v["scope"] != SCOPE
            || v["kind"] != kind
            || v["sequence"] != seq
            || self.ui_seq + 1 != seq
            || v["predecessorSha256"].as_str() != self.ui_hash.as_deref()
            || v["sourceReceiptSha256"].as_str() != source.map(String::as_str)
            || serde_json::to_value(&self.binding).ok().as_ref() != Some(&v["binding"])
            || !exact(&v["payload"], &keys)
            || !hash(&v["payload"][keys[0]])
        {
            return self.fail("UI lineage");
        }
        let h = digest(bytes);
        self.ui_seq = seq;
        self.ui_hash = Some(h.clone());
        match slot {
            UiRequestSlot::Ready => self.ready_hash = Some(h),
            UiRequestSlot::Started => self.state = State::Running,
            UiRequestSlot::Ended => {
                self.ended_hash = Some(h);
                self.state = State::AwaitTerminal
            }
        }
        Ok(())
    }
    // These typed methods only construct fixed UI records; the future lifecycle owner
    // must supply receipt hashes from its own verified observations and retain this owner.
    pub(crate) fn try_publish_ready(
        &mut self,
        receipt: &str,
        now: Instant,
        deadline: Instant,
    ) -> R<u64> {
        let bytes = self.build_ui(UiRequestSlot::Ready, receipt, None)?;
        self.enqueue(Job::Publish(UiRequestSlot::Ready, bytes), now, deadline)
    }
    pub(crate) fn try_publish_started(
        &mut self,
        receipt: &str,
        origin: Instant,
        deadline: Instant,
    ) -> R<u64> {
        if self.origin.is_some() {
            return self.fail("origin repeated");
        }
        let bytes = self.build_ui(UiRequestSlot::Started, receipt, None)?;
        let id = self.enqueue(
            Job::Publish(UiRequestSlot::Started, bytes),
            origin,
            deadline,
        )?;
        self.origin = Some(origin);
        Ok(id)
    }
    pub(crate) fn try_publish_ended(
        &mut self,
        receipt: &str,
        now: Instant,
        deadline: Instant,
    ) -> R<u64> {
        let elapsed = now
            .checked_duration_since(self.origin.ok_or("origin")?)
            .ok_or("clock rollback")?;
        if elapsed < Duration::from_millis(self.plan.duration_ms())
            || elapsed > Duration::from_millis(self.plan.duration_ms() + 5000)
        {
            return self.fail("end deadline");
        }
        let bytes = self.build_ui(
            UiRequestSlot::Ended,
            receipt,
            Some(elapsed.as_secs_f64() * 1000.0),
        )?;
        self.enqueue(Job::Publish(UiRequestSlot::Ended, bytes), now, deadline)
    }
    #[cfg(test)]
    pub(crate) fn ready_fixture(&mut self, hash: &str) -> R<Vec<u8>> {
        let bytes = self.build_ui(UiRequestSlot::Ready, hash, None)?;
        self.commit_ui(UiRequestSlot::Ready, &bytes)?;
        Ok(bytes)
    }
    #[cfg(test)]
    pub(crate) fn start_fixture(&mut self, origin: Instant, hash: &str) -> R<Vec<u8>> {
        if self.origin.is_some() {
            return self.fail("origin repeated");
        }
        let bytes = self.build_ui(UiRequestSlot::Started, hash, None)?;
        self.commit_ui(UiRequestSlot::Started, &bytes)?;
        self.origin = Some(origin);
        Ok(bytes)
    }
    #[cfg(test)]
    pub(crate) fn end_fixture(&mut self, now: Instant, hash: &str) -> R<Vec<u8>> {
        let elapsed = now
            .checked_duration_since(self.origin.ok_or("origin")?)
            .ok_or("clock rollback")?;
        if elapsed < Duration::from_millis(self.plan.duration_ms())
            || elapsed > Duration::from_millis(self.plan.duration_ms() + 5000)
        {
            return self.fail("end deadline");
        }
        let bytes = self.build_ui(
            UiRequestSlot::Ended,
            hash,
            Some(elapsed.as_secs_f64() * 1000.0),
        )?;
        self.commit_ui(UiRequestSlot::Ended, &bytes)?;
        Ok(bytes)
    }
    #[cfg(test)]
    pub(crate) fn action_fixture(&mut self, now: Instant) -> R<()> {
        let elapsed = now
            .checked_duration_since(self.origin.ok_or("origin")?)
            .ok_or("clock rollback")?;
        if self.state != State::Running || elapsed >= Duration::from_millis(self.plan.duration_ms())
        {
            return self.fail("action fenced");
        }
        Ok(())
    }
    #[cfg(test)]
    pub(crate) fn try_publish_ready_fixture(
        &mut self,
        hash: &str,
        now: Instant,
        deadline: Instant,
    ) -> R<u64> {
        self.try_publish_ready(hash, now, deadline)
    }
    // Captured request seams test exact 3C2 evidence via the same private builder,
    // request validator and actual worker; no production caller can provide raw JSON.
    #[cfg(test)]
    pub(crate) fn publish_captured_started_fixture(
        &mut self,
        bytes: &[u8],
        origin: Instant,
        deadline: Instant,
    ) -> R<u64> {
        if self.origin.is_some() {
            return self.fail("origin repeated");
        }
        let expected = self.build_ui(UiRequestSlot::Started, &"d".repeat(64), None)?;
        if parse(bytes)? != parse(&expected)? {
            return Err("captured started mismatch");
        }
        let id = self.enqueue(
            Job::Publish(UiRequestSlot::Started, bytes.to_vec()),
            origin,
            deadline,
        )?;
        self.origin = Some(origin);
        Ok(id)
    }
    #[cfg(test)]
    pub(crate) fn publish_captured_ended_fixture(
        &mut self,
        bytes: &[u8],
        now: Instant,
        deadline: Instant,
    ) -> R<u64> {
        let elapsed = now
            .checked_duration_since(self.origin.ok_or("origin")?)
            .ok_or("clock rollback")?;
        if elapsed < Duration::from_millis(self.plan.duration_ms())
            || elapsed > Duration::from_millis(self.plan.duration_ms() + 5000)
        {
            return self.fail("end deadline");
        }
        let expected = self.build_ui(
            UiRequestSlot::Ended,
            &"e".repeat(64),
            Some(elapsed.as_secs_f64() * 1000.0),
        )?;
        let actual = parse(bytes)?;
        let mut normalized = parse(&expected)?;
        if actual["payload"]["uiElapsedMs"].as_f64() != Some(elapsed.as_secs_f64() * 1000.0) {
            return Err("captured elapsed mismatch");
        }
        normalized["payload"]["uiElapsedMs"] = actual["payload"]["uiElapsedMs"].clone();
        if actual != normalized {
            return Err("captured ended mismatch");
        }
        self.enqueue(
            Job::Publish(UiRequestSlot::Ended, bytes.to_vec()),
            now,
            deadline,
        )
    }
    #[cfg(test)]
    pub(crate) fn publish_captured_ready_fixture(
        &mut self,
        bytes: &[u8],
        now: Instant,
        deadline: Instant,
    ) -> R<u64> {
        let expected = self.build_ui(UiRequestSlot::Ready, &"c".repeat(64), None)?;
        if parse(bytes)? != parse(&expected)? {
            return Err("captured ready mismatch");
        }
        self.enqueue(
            Job::Publish(UiRequestSlot::Ready, bytes.to_vec()),
            now,
            deadline,
        )
    }
}
