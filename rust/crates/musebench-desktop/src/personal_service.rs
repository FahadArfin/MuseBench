//! One leaf mailbox; the parent actor alone reads/writes the inherited pipe.
//! UI calls never wait for host locks. Reservations survive dispatched work,
//! asynchronous WebView callbacks, and completed but unconsumed receipts.
use crate::shared_budget::{Reservation, SharedBudget};
use musebench_core::personal_protocol::{ViewOperation, PERSONAL_FRAME_BYTES};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
        mpsc::{sync_channel, Receiver, SyncSender},
        Arc, Mutex,
    },
};
pub type PersonalResult = Result<Value, &'static str>;
struct Pending {
    reservation: Reservation,
    method: String,
    result: Option<PersonalResult>,
    started: std::time::Instant,
}
struct State {
    next: u64,
    pending: BTreeMap<String, Pending>,
}
struct Shared {
    generation: String,
    namespace: u64,
    budget: Arc<SharedBudget>,
    closed: AtomicBool,
    unknown: AtomicBool,
    retired: AtomicBool,
    native_live: AtomicUsize,
    state: Mutex<State>,
}
struct NativeLease(Arc<Shared>);
impl Drop for NativeLease {
    fn drop(&mut self) {
        self.0.native_live.fetch_sub(1, Ordering::AcqRel);
    }
}
pub struct PersonalFrame {
    pub value: Value,
    _reservation: Option<Arc<Reservation>>,
    _native: Option<Arc<NativeLease>>,
}
pub struct PersonalViewRequest {
    pub request_id: String,
    pub operation: ViewOperation,
    reservation: Arc<Reservation>,
    native: Arc<NativeLease>,
}
/// Owns the existing operation allowance while COM or its returned payload lives.
/// Dropping without terminal consumption is an unknown cancellation, not proof
/// that native work drained. Keep the bounded permit until process retirement.
pub struct PersonalCallbackLease {
    retained: Option<(Arc<Reservation>, Arc<NativeLease>)>,
}
impl PersonalCallbackLease {
    pub fn consume(mut self) {
        self.retained.take();
    }
}
impl Drop for PersonalCallbackLease {
    fn drop(&mut self) {
        if let Some((reservation, native)) = self.retained.take() {
            native.0.unknown.store(true, Ordering::Release);
            std::mem::forget((reservation, native));
        }
    }
}
impl PersonalViewRequest {
    pub fn callback_lease(&self) -> PersonalCallbackLease {
        PersonalCallbackLease {
            retained: Some((self.reservation.clone(), self.native.clone())),
        }
    }

    /// Reserve sealed script text and its bounded native result before execution.
    pub fn reserve_work_bytes(&mut self, bytes: usize) -> Result<(), &'static str> {
        Arc::get_mut(&mut self.reservation)
            .ok_or("busy")?
            .resize(bytes)
            .map_err(|_| "busy")
    }
}
#[derive(Clone)]
pub struct PersonalServiceHandle {
    shared: Arc<Shared>,
    out: SyncSender<PersonalFrame>,
    views: Arc<Mutex<Receiver<PersonalViewRequest>>>,
}
pub struct PersonalServiceEndpoint {
    shared: Arc<Shared>,
    out: Mutex<Receiver<PersonalFrame>>,
    views: SyncSender<PersonalViewRequest>,
    seen: Mutex<BTreeSet<String>>,
}
pub fn channel_with_budget(
    generation: String,
    budget: Arc<SharedBudget>,
) -> (PersonalServiceHandle, PersonalServiceEndpoint) {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let namespace = NEXT.fetch_add(1, Ordering::Relaxed);
    let shared = Arc::new(Shared {
        generation,
        namespace,
        budget,
        closed: AtomicBool::new(false),
        unknown: AtomicBool::new(false),
        retired: AtomicBool::new(false),
        native_live: AtomicUsize::new(0),
        state: Mutex::new(State {
            next: 0,
            pending: BTreeMap::new(),
        }),
    });
    let (tx, rx) = sync_channel(32);
    let (vtx, vrx) = sync_channel(32);
    (
        PersonalServiceHandle {
            shared: shared.clone(),
            out: tx,
            views: Arc::new(Mutex::new(vrx)),
        },
        PersonalServiceEndpoint {
            shared,
            out: Mutex::new(rx),
            views: vtx,
            seen: Mutex::new(BTreeSet::new()),
        },
    )
}
// Count directly into a bounded sink. Oversized values stop serialization
// without allocating a second copy of their JSON representation.
fn bytes(value: &Value) -> Result<usize, &'static str> {
    struct Counter(usize);
    impl std::io::Write for Counter {
        fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
            self.0 = self.0.checked_add(data.len())
                .filter(|n| *n <= PERSONAL_FRAME_BYTES)
                .ok_or_else(|| std::io::Error::other("frame too large"))?;
            Ok(data.len())
        }
        fn flush(&mut self) -> std::io::Result<()> { Ok(()) }
    }
    let mut counter = Counter(0);
    serde_json::to_writer(&mut counter, value).map_err(|_| "denied")?;
    Ok(counter.0 + 4)
}
impl PersonalServiceHandle {
    pub fn generation(&self) -> &str {
        &self.shared.generation
    }
    pub fn submit(&self, method: &str, params: Value) -> Result<String, &'static str> {
        if ![
            "fixture",
            "snapshot",
            "command",
            "occlusion",
            "status",
            "flush",
            "stop",
            "close",
        ]
        .contains(&method)
        {
            return Err("denied");
        }
        if self.shared.closed.load(Ordering::Acquire)
            || self.shared.retired.load(Ordering::Acquire)
            || self.shared.unknown.load(Ordering::Acquire)
                && !["snapshot", "status", "close"].contains(&method)
        {
            return Err("unknown");
        }
        let id = {
            let mut state = self.shared.state.try_lock().map_err(|_| "busy")?;
            state.next = state.next.checked_add(1).ok_or("unknown")?;
            format!("personal-{}-{}", self.shared.namespace, state.next)
        };
        // Encoding and budget admission can touch the whole request. Keep
        // both outside the actor's pending-state mutex.
        let value = json!({"protocol":2,"generation":self.generation(),"kind":"personal.native.request","domain":"personal","requestId":id,"method":method,"params":params});
        let reservation = self.shared.budget.try_reserve(bytes(&value)?)
            .map_err(|_| "busy")?;
        let mut state = self.shared.state.try_lock().map_err(|_| "busy")?;
        // Closing or retiring can occur while the frame is being prepared.
        if self.shared.closed.load(Ordering::Acquire)
            || self.shared.retired.load(Ordering::Acquire)
            || self.shared.unknown.load(Ordering::Acquire)
                && !["snapshot", "status", "close"].contains(&method)
        {
            return Err("unknown");
        }
        state.pending.insert(
            id.clone(),
            Pending {
                reservation,
                method: method.into(),
                result: None,
                started: std::time::Instant::now(),
            },
        );
        if self
            .out
            .try_send(PersonalFrame {
                value,
                _reservation: None,
                _native: None,
            })
            .is_err()
        {
            state.pending.remove(&id);
            return Err("busy");
        }
        Ok(id)
    }
    pub fn poll(&self, id: &str) -> Option<PersonalResult> {
        let mut s = self.shared.state.try_lock().ok()?;
        s.pending.get(id)?.result.as_ref()?;
        let pending = s.pending.remove(id)?;
        if pending.method == "close" && pending.result.as_ref().is_some_and(|result| matches!(result,Ok(v) if v["persisted"] == true && v["dirty"] == false && v["confirmed"] == true && v["unknown"] == false)) {
            self.shared.retired.store(true, Ordering::Release);
        }
        pending.result
    }
    pub fn try_view(&self) -> Option<PersonalViewRequest> {
        self.views.try_lock().ok()?.try_recv().ok()
    }
    pub fn complete_view(
        &self,
        mut request: PersonalViewRequest,
        result: PersonalResult,
    ) -> Result<(), &'static str> {
        let mut value = json!({"protocol":2,"generation":self.generation(),"kind":"personal.view.response","requestId":request.request_id,"method":request.operation.method()});
        match result {
            Ok(result) => value["result"] = result,
            Err(code) => {
                if code == "unknown" {
                    self.shared.unknown.store(true, Ordering::Release)
                }
                value["error"] = json!({"code":code});
            }
        }
        let required = bytes(&value).map_err(|_| {
            self.mark_unknown();
            "unknown"
        })?;
        // A pending callback shares the original full script/result allowance.
        // Do not shrink it merely because a stale semantic reply is now small.
        if let Some(reservation) = Arc::get_mut(&mut request.reservation) {
            reservation.resize(required).map_err(|_| {
                self.mark_unknown();
                "unknown"
            })?;
        }
        self.out
            .try_send(PersonalFrame {
                value,
                _reservation: Some(request.reservation),
                _native: Some(request.native),
            })
            .map_err(|_| { self.mark_unknown(); "unknown" })
    }
    pub fn event(&self, view_id: &str, event: &str, fields: Value) -> Result<(), &'static str> {
        let mut value = json!({"protocol":2,"generation":self.generation(),"kind":"personal.view.event","viewId":view_id,"event":event});
        for (k, v) in fields.as_object().ok_or("denied")? {
            if value.get(k).is_some() {
                return Err("denied");
            }
            value[k] = v.clone();
        }
        let reservation = self
            .shared
            .budget
            .try_reserve(bytes(&value)?)
            .map_err(|_| "unknown")?;
        self.shared.native_live.fetch_add(1, Ordering::AcqRel);
        self.out
            .try_send(PersonalFrame {
                value,
                _reservation: Some(Arc::new(reservation)),
                _native: Some(Arc::new(NativeLease(self.shared.clone()))),
            })
            .map_err(|_| "unknown")
    }
    pub fn failed(&self) -> bool {
        self.shared.closed.load(Ordering::Acquire) || self.shared.unknown.load(Ordering::Acquire)
    }
    pub fn mark_unknown(&self) {
        self.shared.unknown.store(true, Ordering::Release);
    }
}
impl PersonalServiceEndpoint {
    pub fn is_retired(&self) -> bool {
        self.shared.retired.load(Ordering::Acquire)
            && !self.shared.unknown.load(Ordering::Acquire)
            && self.shared.native_live.load(Ordering::Acquire) == 0
            && self
                .shared
                .state
                .try_lock()
                .is_ok_and(|state| state.pending.is_empty())
    }

    /// Actor calls each turn. Timeout requires retiring the inherited host;
    /// retain reservations and unknown mutations until its owner closes.
    pub fn check_deadlines(&self) -> Result<(), &'static str> {
        let state = self.shared.state.lock().map_err(|_| "unknown")?;
        if state.pending.values().any(|p| {
            p.result.is_none()
                && p.started.elapsed().as_secs()
                    > if ["flush", "stop", "close"].contains(&p.method.as_str()) {
                        65
                    } else {
                        30
                    }
        }) {
            self.shared.unknown.store(true, Ordering::Release);
            Err("unknown")
        } else {
            Ok(())
        }
    }
    pub fn try_recv(&self) -> Option<PersonalFrame> {
        self.out.lock().ok()?.try_recv().ok()
    }
    pub fn accept(&self, value: Value) -> Result<(), &'static str> {
        let n = bytes(&value)?;
        if self.shared.closed.load(Ordering::Acquire)
            || value["protocol"] != 2
            || value["generation"] != self.shared.generation
        {
            return Err("stale");
        }
        match value["kind"].as_str() {
            Some("personal.native.response") => {
                let id = value["requestId"].as_str().ok_or("denied")?;
                // Clone the bounded result before taking the pending lock.
                let result = value.get("result").cloned();
                let mut state = self.shared.state.lock().map_err(|_| "unknown")?;
                let p = state.pending.get_mut(id).ok_or("stale")?;
                if value["method"] != p.method
                    || value["domain"] != "personal"
                    || p.result.is_some()
                    || value.as_object().is_none_or(|v| v.len() != 7)
                    || value.get("result").is_some() == value.get("error").is_some()
                {
                    return Err("denied");
                }
                p.reservation.resize(n).map_err(|_| "unknown")?;
                p.result = Some(if let Some(result) = result {
                    Ok(result)
                } else {
                    self.shared.unknown.store(true, Ordering::Release);
                    Err("unknown")
                });
                Ok(())
            }
            Some("personal.view.request") => {
                if value.as_object().is_none_or(|v| v.len() != 6) {
                    return Err("denied");
                };
                let id = value["requestId"]
                    .as_str()
                    .filter(|s| s.starts_with("personal-view-") && s.len() < 128)
                    .ok_or("denied")?
                    .to_owned();
                let op: ViewOperation = serde_json::from_value(
                    json!({"method":value["method"],"params":value["params"]}),
                )
                .map_err(|_| "denied")?;
                if !op.validate(&self.shared.generation) {
                    return Err("denied");
                }
                let mut seen = self.seen.lock().map_err(|_| "unknown")?;
                if seen.len() >= 100_000 || seen.contains(&id) {
                    return Err("stale");
                }
                let reservation = self.shared.budget.try_reserve(n).map_err(|_| "busy")?;
                seen.insert(id.clone());
                self.shared.native_live.fetch_add(1, Ordering::AcqRel);
                self.views
                    .try_send(PersonalViewRequest {
                        request_id: id,
                        operation: op,
                        reservation: Arc::new(reservation),
                        native: Arc::new(NativeLease(self.shared.clone())),
                    })
                    .map_err(|_| "busy")
            }
            _ => Err("denied"),
        }
    }
    pub fn close(&self) {
        self.shared.closed.store(true, Ordering::Release);
        self.shared.unknown.store(true, Ordering::Release);
        if let Ok(mut s) = self.shared.state.lock() {
            for p in s.pending.values_mut() {
                if p.result.is_none() {
                    p.result = Some(Err("unknown"));
                }
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn retained_reverse_receipts_share_capacity_until_actor_consumption() {
        let budget = SharedBudget::new();
        let (h, e) = channel_with_budget("g".into(), budget.clone());
        let frame = json!({"protocol":2,"generation":"g","kind":"personal.view.request","requestId":"personal-view-1","method":"close","params":{"viewId":"v"}});
        e.accept(frame).unwrap();
        assert_eq!(budget.snapshot().0, 1);
        let req = h.try_view().unwrap();
        assert_eq!(budget.snapshot().0, 1);
        h.complete_view(req, Ok(json!({"confirmed":true}))).unwrap();
        assert_eq!(budget.snapshot().0, 1);
        let reply = e.try_recv().unwrap();
        assert_eq!(budget.snapshot().0, 1);
        drop(reply);
        assert_eq!(budget.snapshot(), (0, 0));
    }
    #[test]
    fn forward_reply_retains_capacity_until_ui_consumption() {
        let budget = SharedBudget::new();
        let (h, e) = channel_with_budget("g".into(), budget.clone());
        let id = h.submit("snapshot", json!({})).unwrap();
        drop(e.try_recv());
        e.accept(json!({"protocol":2,"generation":"g","kind":"personal.native.response","domain":"personal","requestId":id,"method":"snapshot","result":{"generation":"g"}})).unwrap();
        assert_eq!(budget.snapshot().0, 1);
        assert!(h.poll(&id).unwrap().is_ok());
        assert_eq!(budget.snapshot(), (0, 0));
    }
}

#[cfg(test)]
mod callback_fix1_tests {
    use super::*;
    #[test]
    fn unobserved_callback_destruction_is_unknown_and_retains_native_capacity() {
        let budget = SharedBudget::new();
        let (handle, endpoint) = channel_with_budget("g".into(), budget.clone());
        endpoint.accept(json!({"protocol":2,"generation":"g","kind":"personal.view.request","requestId":"personal-view-held","method":"close","params":{"viewId":"v"}})).unwrap();
        let mut request = handle.try_view().unwrap();
        request.reserve_work_bytes(3 * 1024 * 1024).unwrap();
        let callback = request.callback_lease();
        handle.complete_view(request, Err("stale")).unwrap();
        drop(endpoint.try_recv().unwrap());
        drop(callback);
        assert!(handle.failed());
        assert!(!endpoint.is_retired());
        assert_eq!(budget.snapshot(), (1, 3 * 1024 * 1024));
    }
}

#[cfg(test)]
mod completion_failure_tests {
    use super::*;

    #[test]
    fn oversized_view_response_marks_service_unknown() {
        let (handle, endpoint) = channel_with_budget("g".into(), SharedBudget::new());
        endpoint.accept(json!({"protocol":2,"generation":"g","kind":"personal.view.request","requestId":"personal-view-large","method":"close","params":{"viewId":"v"}})).unwrap();
        let request = handle.try_view().unwrap();
        let result = handle.complete_view(request, Ok(json!({"payload":"x".repeat(PERSONAL_FRAME_BYTES + 1)})));
        assert_eq!(result, Err("unknown"));
        assert!(handle.failed());
    }
}
#[cfg(test)]
mod completion_queue_failure_tests {
    use super::*;

    #[test]
    fn full_output_queue_marks_service_unknown() {
        let (handle, endpoint) = channel_with_budget("g".into(), SharedBudget::new());
        endpoint.accept(json!({"protocol":2,"generation":"g","kind":"personal.view.request","requestId":"personal-view-full","method":"close","params":{"viewId":"v"}})).unwrap();
        let request = handle.try_view().unwrap();
        for _ in 0..32 {
            handle.out.try_send(PersonalFrame { value: Value::Null, _reservation: None, _native: None }).ok().unwrap();
        }
        assert_eq!(handle.complete_view(request, Ok(json!({}))), Err("unknown"));
        assert!(handle.failed());
    }
}
#[cfg(test)]
mod bounded_frame_tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn oversized_submission_does_not_reserve_or_enqueue() {
        let budget = SharedBudget::new();
        let (handle, endpoint) = channel_with_budget("g".into(), budget.clone());
        assert_eq!(handle.submit("command", json!({"text":"x".repeat(PERSONAL_FRAME_BYTES)})), Err("denied"));
        assert!(endpoint.try_recv().is_none());
        assert_eq!(budget.snapshot(), (0, 0));
        let id = handle.submit("status", json!({})).unwrap();
        assert!(endpoint.try_recv().is_some());
        endpoint.close();
        assert_eq!(handle.poll(&id).unwrap(), Err("unknown"));
    }
}
