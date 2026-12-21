//! Bounded leaf mailbox for the existing host actor. Never starts a host, thread or store.
use crate::shared_budget::{Reservation, SharedBudget};
use musebench_core::work_protocol::{WorkRequest, WORK_INLINE_BYTES};
use serde_json::Value;
use std::{
    collections::{BTreeMap, VecDeque},
    sync::{Arc, Mutex, Weak},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkTicket {
    pub generation: String,
    pub id: u64,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WorkServiceError {
    Busy,
    Closed,
    Stale,
    Rejected,
    Unavailable,
    Unknown,
    #[allow(
        dead_code,
        reason = "Retained redacted error variant; current host classifies failures into bounded error kinds"
    )]
    Message(String),
}
impl std::fmt::Display for WorkServiceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unknown => write!(f, "Outcome unknown; refresh before taking another action."),
            Self::Unavailable => write!(
                f,
                "This Work capability is unavailable in the current host."
            ),
            // Raw source exceptions can contain native paths or provider details.
            Self::Message(_) => write!(
                f,
                "The Work operation failed. Refresh the library before trying again."
            ),
            other => write!(f, "Work service {other:?}"),
        }
    }
}
pub struct WorkCommand {
    pub wire_id: String,
    pub ticket: WorkTicket,
    pub request: WorkRequest,
}
pub enum WorkEvent {
    Completed {
        ticket: WorkTicket,
        result: Result<Value, WorkServiceError>,
    },
    Invalidated {
        generation: String,
        #[allow(
            dead_code,
            reason = "Retained invalidation revision; current consumers invalidate their complete local generation"
        )]
        revision: String,
    },
}
struct Pending {
    reservation: Reservation,
    dispatched: bool,
    mutation: bool,
    completion: Option<Result<Value, WorkServiceError>>,
}
struct State {
    budget: Arc<SharedBudget>,
    namespace: u64,
    consumers: Weak<()>,
    generation: String,
    next: u64,
    closed: bool,
    commands: VecDeque<WorkCommand>,
    pending: BTreeMap<u64, Pending>,
    invalidation: Option<String>,
}
#[derive(Clone)]
pub struct WorkServiceHandle {
    state: Arc<Mutex<State>>,
    _lifetime: Arc<()>,
    generation: String,
}
pub struct WorkServiceEndpoint {
    state: Arc<Mutex<State>>,
}
#[cfg(test)]
pub fn channel(generation: String) -> (WorkServiceHandle, WorkServiceEndpoint) {
    channel_with_budget(generation, SharedBudget::new())
}
pub fn channel_with_budget(
    generation: String,
    budget: Arc<SharedBudget>,
) -> (WorkServiceHandle, WorkServiceEndpoint) {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let namespace = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    assert!(namespace != u64::MAX, "Work channel identity exhausted");
    let lifetime = Arc::new(());
    let state = Arc::new(Mutex::new(State {
        budget,
        namespace,
        consumers: Arc::downgrade(&lifetime),
        generation: generation.clone(),
        next: 0,
        closed: false,
        commands: VecDeque::new(),
        pending: BTreeMap::new(),
        invalidation: None,
    }));
    (
        WorkServiceHandle {
            state: state.clone(),
            _lifetime: lifetime,
            generation,
        },
        WorkServiceEndpoint { state },
    )
}
impl State {
    fn abandon(&mut self) {
        self.closed = true;
        self.commands.clear();
        self.invalidation = None;
        // Only dispatched operations still need actual native settlement.
        self.pending
            .retain(|_, p| p.dispatched && p.completion.is_none());
    }
    fn reap_abandoned(&mut self) {
        if self.consumers.strong_count() == 0 {
            self.abandon();
        }
    }
}
impl Drop for WorkServiceHandle {
    fn drop(&mut self) {
        if Arc::strong_count(&self._lifetime) == 1 {
            match self.state.try_lock() {
                Ok(mut state) => state.abandon(),
                Err(std::sync::TryLockError::Poisoned(poisoned)) => poisoned.into_inner().abandon(),
                Err(std::sync::TryLockError::WouldBlock) => {}
            }
        }
    }
}
impl WorkServiceHandle {
    pub fn generation(&self) -> &str {
        &self.generation
    }
    pub fn try_request(&self, request: WorkRequest) -> Result<WorkTicket, WorkServiceError> {
        request.validate().map_err(|_| WorkServiceError::Rejected)?;
        let mut s = self.state.try_lock().map_err(|error| match error {
            std::sync::TryLockError::WouldBlock => WorkServiceError::Busy,
            std::sync::TryLockError::Poisoned(_) => WorkServiceError::Unavailable,
        })?;
        if s.closed {
            return Err(WorkServiceError::Closed);
        }
        if s.pending.len() >= 32 {
            return Err(WorkServiceError::Busy);
        }
        s.next = s.next.checked_add(1).ok_or(WorkServiceError::Closed)?;
        let ticket = WorkTicket {
            generation: s.generation.clone(),
            id: s.next,
        };
        let wire_id = format!("work-{}-{}", s.namespace, ticket.id);
        let bytes = serde_json::to_vec(&envelope(&ticket, &wire_id, &request))
            .map_err(|_| WorkServiceError::Rejected)?
            .len()
            + 4;
        let reservation = s
            .budget
            .try_reserve(bytes)
            .map_err(|_| WorkServiceError::Busy)?;
        // Conservatively classify command variants as mutations; unknown must never be retried automatically.
        let mutation = !matches!(
            &request,
            WorkRequest::LibraryRead(_)
                | WorkRequest::DocumentRead(_)
                | WorkRequest::DocumentReadChunk(_)
        );
        s.pending.insert(
            ticket.id,
            Pending {
                reservation,
                dispatched: false,
                mutation,
                completion: None,
            },
        );
        s.commands.push_back(WorkCommand {
            wire_id,
            ticket: ticket.clone(),
            request,
        });
        Ok(ticket)
    }
    pub fn poll(&self) -> Vec<WorkEvent> {
        self.try_poll().unwrap_or_default()
    }
    /// A successful drain differs from a busy or poisoned mailbox. Only the
    /// existing panel consumer may process these events; no observer is added.
    pub(crate) fn try_poll(&self) -> Option<Vec<WorkEvent>> {
        let Ok(mut s) = self.state.try_lock() else {
            return None;
        };
        let ids: Vec<_> = s
            .pending
            .iter()
            .filter_map(|(id, p)| p.completion.as_ref().map(|_| *id))
            .collect();
        let mut events = vec![];
        for id in ids {
            if let Some(p) = s.pending.remove(&id) {
                events.push(WorkEvent::Completed {
                    ticket: WorkTicket {
                        generation: s.generation.clone(),
                        id,
                    },
                    result: p.completion.unwrap(),
                });
            }
        }
        if let Some(revision) = s.invalidation.take() {
            events.push(WorkEvent::Invalidated {
                generation: s.generation.clone(),
                revision,
            });
        }
        Some(events)
    }
}
impl WorkServiceEndpoint {
    pub fn is_retired(&self) -> bool {
        self.state.try_lock().is_ok_and(|mut s| {
            s.reap_abandoned();
            s.consumers.strong_count() == 0 && s.pending.is_empty() && s.commands.is_empty()
        })
    }
    pub fn try_recv(&self) -> Option<WorkCommand> {
        let mut s = self.state.try_lock().ok()?;
        s.reap_abandoned();
        if s.closed {
            return None;
        }
        let c = s.commands.pop_front()?;
        s.pending.get_mut(&c.ticket.id)?.dispatched = true;
        Some(c)
    }
    #[cfg(test)]
    pub fn complete(
        &self,
        ticket: WorkTicket,
        result: Result<Value, WorkServiceError>,
    ) -> Result<(), WorkServiceError> {
        self.complete_framed(ticket, result, None)
    }
    /// Actor passes the exact validated wire size, including the frame prefix.
    pub fn complete_framed(
        &self,
        ticket: WorkTicket,
        result: Result<Value, WorkServiceError>,
        frame_bytes: Option<usize>,
    ) -> Result<(), WorkServiceError> {
        // Encode the actor-validated response before acquiring the mailbox.
        // The mailbox only needs the encoded length, and the same value is
        // used for both limit enforcement and retained-byte accounting. Do not
        // serialize a large result while other lanes wait for this lock.
        let encoded_len = match &result {
            Ok(value) => serde_json::to_vec(value).ok().map(|v| v.len()),
            _ => None,
        };
        let mut s = self.state.lock().map_err(|_| WorkServiceError::Unknown)?;
        if ticket.generation != s.generation {
            return Err(WorkServiceError::Stale);
        }
        let abandoned = s.consumers.strong_count() == 0;
        let p = s
            .pending
            .get_mut(&ticket.id)
            .ok_or(WorkServiceError::Stale)?;
        if !p.dispatched || p.completion.is_some() {
            return Err(WorkServiceError::Stale);
        }
        let oversized = match &result {
            Ok(_) => encoded_len.is_none_or(|len| len > WORK_INLINE_BYTES),
            Err(WorkServiceError::Message(message)) => message.len() > 4000,
            _ => false,
        };
        if abandoned {
            s.pending.remove(&ticket.id);
            if oversized {
                s.budget.close();
                return Err(WorkServiceError::Unknown);
            }
            return Ok(());
        }
        let result = if oversized {
            Err(if p.mutation {
                WorkServiceError::Unknown
            } else {
                WorkServiceError::Rejected
            })
        } else {
            result
        };
        let retained_bytes = match &result {
            Ok(_) => encoded_len.unwrap_or(WORK_INLINE_BYTES + 1) + 4,
            Err(WorkServiceError::Message(message)) => message.len() + 64,
            Err(_) => 64,
        };
        let bytes = frame_bytes.unwrap_or(retained_bytes).max(retained_bytes);
        if p.reservation.resize(bytes).is_err() {
            // Receipt could have applied. Preserve uncertainty and fence all lanes.
            p.reservation.resize(64).expect("shrinking reservation");
            p.completion = Some(Err(if p.mutation {
                WorkServiceError::Unknown
            } else {
                WorkServiceError::Rejected
            }));
            s.budget.close();
            return Err(WorkServiceError::Unknown);
        }
        p.completion = Some(result);
        if oversized {
            s.budget.close();
            return Err(WorkServiceError::Unknown);
        }
        Ok(())
    }
    pub fn invalidate(&self, revision: String) {
        if revision.len() > 20 || !revision.bytes().all(|c| c.is_ascii_digit()) {
            return;
        }
        if let Ok(mut s) = self.state.lock() {
            if !s.closed {
                s.invalidation = Some(revision);
            }
        }
    }
    pub fn close(&self) {
        if let Ok(mut s) = self.state.lock() {
            s.closed = true;
            s.commands.clear();
            s.invalidation = None;
            for p in s.pending.values_mut() {
                if p.completion.is_none() {
                    p.reservation.resize(64).expect("shrinking reservation");
                    p.completion = Some(Err(if p.dispatched && p.mutation {
                        WorkServiceError::Unknown
                    } else {
                        WorkServiceError::Closed
                    }));
                }
            }
        }
    }
}
impl Drop for WorkServiceEndpoint {
    fn drop(&mut self) {
        self.close();
    }
}

#[cfg(test)]
pub(crate) struct WorkMailboxTestLock(Arc<Mutex<State>>);

#[cfg(test)]
impl WorkMailboxTestLock {
    pub(crate) fn hold<R>(&self, f: impl FnOnce() -> R) -> R {
        let _guard = self.0.lock().unwrap();
        f()
    }
}

#[cfg(test)]
impl WorkServiceEndpoint {
    pub(crate) fn mailbox_for_test(&self) -> WorkMailboxTestLock {
        WorkMailboxTestLock(self.state.clone())
    }
}

/// Exact inherited-pipe envelope; callers cannot supply a wire method or domain.
pub fn envelope(ticket: &WorkTicket, wire_id: &str, request: &WorkRequest) -> Value {
    let mut value = serde_json::to_value(request).expect("typed Work request");
    let fields = value.as_object_mut().expect("tagged Work request");
    fields.insert("protocol".into(), 2.into());
    fields.insert("generation".into(), ticket.generation.clone().into());
    fields.insert("kind".into(), "domain.request".into());
    fields.insert("domain".into(), "work".into());
    fields.insert("requestId".into(), wire_id.into());
    value
}
#[cfg(test)]
mod nonblocking_retirement_tests {
    use super::*;
    #[test]
    fn request_distinguishes_contended_and_poisoned_mailbox() {
        let (handle, endpoint) = channel("fixture".into());
        let request = || serde_json::from_value(serde_json::json!({"method":"work.library.read","params":{}})).unwrap();
        let guard = endpoint.state.lock().unwrap();
        assert_eq!(handle.try_request(request()), Err(WorkServiceError::Busy));
        drop(guard);
        let state = endpoint.state.clone();
        let _ = std::thread::spawn(move || {
            let _guard = state.lock().unwrap();
            panic!("poison fixture");
        }).join();
        assert_eq!(handle.try_request(request()), Err(WorkServiceError::Unavailable));
    }
    #[test]
    fn try_poll_distinguishes_contention_and_retains_queued_invalidation() {
        let (handle, endpoint) = channel("g".into());
        endpoint.invalidate("3".into());
        let lock = endpoint.mailbox_for_test();
        lock.hold(|| {
            assert!(handle.try_poll().is_none());
            assert!(
                handle.poll().is_empty(),
                "ordinary polling keeps its prior busy behavior"
            );
        });
        let events = handle.try_poll().expect("unlocked mailbox must drain");
        assert!(
            matches!(events.as_slice(),[WorkEvent::Invalidated{generation,revision}] if generation=="g" && revision=="3")
        );
        assert!(handle.try_poll().unwrap().is_empty());
    }
    #[test]
    fn handle_clone_and_last_drop_finish_while_mailbox_is_held() {
        let (handle, endpoint) = channel_with_budget("held".into(), SharedBudget::new());
        let guard = endpoint.state.lock().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            let clone = handle.clone();
            drop(handle);
            drop(clone);
            tx.send(()).unwrap();
        });
        let finished = rx.recv_timeout(std::time::Duration::from_secs(1));
        drop(guard);
        worker.join().unwrap();
        assert_eq!(finished, Ok(()));
        assert!(endpoint.is_retired());
    }
    #[test]
    fn last_handle_reaps_queued_and_completed_reservations_once() {
        let budget = SharedBudget::new();
        let (handle, endpoint) = channel_with_budget("queued".into(), budget.clone());
        let request = serde_json::from_value(serde_json::json!({"method":"work.item.command","params":{"type":"rename","itemId":"item","expectedRevision":0,"title":"Queued"}})).unwrap();
        handle.try_request(request).unwrap();
        assert_eq!(budget.snapshot().0, 1);
        drop(handle);
        assert!(endpoint.is_retired());
        assert_eq!(budget.snapshot(), (0, 0));

        let (handle, endpoint) = channel_with_budget("completed".into(), budget.clone());
        let request = serde_json::from_value(serde_json::json!({"method":"work.item.command","params":{"type":"rename","itemId":"item","expectedRevision":0,"title":"Completed"}})).unwrap();
        handle.try_request(request).unwrap();
        let command = endpoint.try_recv().unwrap();
        endpoint
            .complete(command.ticket, Ok(serde_json::json!({"revision":1})))
            .unwrap();
        assert_eq!(budget.snapshot().0, 1);
        drop(handle);
        assert!(endpoint.is_retired());
        assert_eq!(budget.snapshot(), (0, 0));
    }
    #[test]
    fn contended_last_drop_keeps_dispatched_work_until_actor_settlement() {
        let budget = SharedBudget::new();
        let (handle, endpoint) = channel_with_budget("contended".into(), budget.clone());
        let read =
            serde_json::from_value(serde_json::json!({"method":"work.library.read","params":{}}))
                .unwrap();
        handle.try_request(read).unwrap();
        let completed = endpoint.try_recv().unwrap();
        endpoint
            .complete(completed.ticket, Ok(serde_json::json!({"items":[]})))
            .unwrap();
        let rename = |title| {
            serde_json::from_value(serde_json::json!({"method":"work.item.command","params":{"type":"rename","itemId":"item","expectedRevision":0,"title":title}})).unwrap()
        };
        handle.try_request(rename("Dispatched")).unwrap();
        let dispatched = endpoint.try_recv().unwrap();
        handle.try_request(rename("Queued")).unwrap();
        let retained = budget.snapshot();
        assert_eq!(retained.0, 3);

        let endpoint = Arc::new(endpoint);
        let guard = endpoint.state.lock().unwrap();
        let start = Arc::new(std::sync::Barrier::new(3));
        let (dropped_tx, dropped_rx) = std::sync::mpsc::channel();
        let drop_start = start.clone();
        let dropper = std::thread::spawn(move || {
            drop_start.wait();
            let clone = handle.clone();
            drop(handle);
            drop(clone);
            dropped_tx.send(()).unwrap();
        });
        let (pruned_tx, pruned_rx) = std::sync::mpsc::channel();
        let prune_start = start.clone();
        let prune_endpoint = endpoint.clone();
        let pruner = std::thread::spawn(move || {
            prune_start.wait();
            pruned_tx.send(prune_endpoint.is_retired()).unwrap();
        });
        start.wait();
        let dropped = dropped_rx.recv_timeout(std::time::Duration::from_secs(1));
        let pruned = pruned_rx.recv_timeout(std::time::Duration::from_secs(1));
        assert_eq!(
            budget.snapshot(),
            retained,
            "held mailbox still owns every byte"
        );
        drop(guard);
        dropper.join().unwrap();
        pruner.join().unwrap();
        assert_eq!(dropped, Ok(()));
        assert_eq!(pruned, Ok(false));
        assert!(!endpoint.is_retired());
        assert_eq!(
            budget.snapshot().0,
            1,
            "only dispatched Work stays retained"
        );
        endpoint
            .complete(dispatched.ticket, Ok(serde_json::json!({"revision":1})))
            .unwrap();
        assert!(endpoint.is_retired());
        assert_eq!(budget.snapshot(), (0, 0));
    }
    #[test]
    fn retirement_inspection_does_not_wait_for_work_mutex() {
        let (_handle, endpoint) = channel_with_budget("retirement".into(), SharedBudget::new());
        let endpoint = Arc::new(endpoint);
        let guard = endpoint.state.lock().unwrap();
        let target = endpoint.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || tx.send(target.is_retired()).unwrap());
        let result = rx.recv_timeout(std::time::Duration::from_secs(1));
        drop(guard);
        worker.join().unwrap();
        assert_eq!(
            result,
            Ok(false),
            "busy Work ownership cannot block or authorize pruning"
        );
    }
}
