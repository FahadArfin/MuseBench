//! Schedules leaf mailbox on the one inherited-pipe actor and shared 32/8 MiB budget.
use crate::shared_budget::{Reservation, SharedBudget};
use musebench_core::{
    schedules_protocol::{method_params, SCHEDULES_FRAME_BYTES},
    schedules_protocol::{SchedulesReply, SchedulesRequest, SchedulesStatus},
};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, VecDeque},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex, Weak,
    },
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SchedulesTicket {
    pub generation: String,
    pub id: u64,
}
pub struct SchedulesCommand {
    pub wire_id: String,
    pub ticket: SchedulesTicket,
    pub method: &'static str,
    pub params: Value,
}
struct Pending {
    reservation: Reservation,
    dispatched: bool,
    mutation: bool,
    method: &'static str,
    expected_revision: Option<u64>,
    params: Value,
    completion: Option<Result<SchedulesReply, SchedulesStatus>>,
}
struct State {
    budget: Arc<SharedBudget>,
    consumers: Weak<()>,
    generation: String,
    namespace: u64,
    next: u64,
    closed: bool,
    fenced: bool,
    unknown: bool,
    close_id: Option<String>,
    close_ticket: Option<u64>,
    commands: VecDeque<SchedulesCommand>,
    pending: BTreeMap<u64, Pending>,
}
#[derive(Clone)]
pub struct SchedulesServiceHandle {
    state: Arc<Mutex<State>>,
    _lifetime: Arc<()>,
    generation: String,
}
pub struct SchedulesServiceEndpoint {
    state: Arc<Mutex<State>>,
}

pub fn channel_with_budget(
    generation: String,
    budget: Arc<SharedBudget>,
) -> (SchedulesServiceHandle, SchedulesServiceEndpoint) {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let namespace = NEXT.fetch_add(1, Ordering::Relaxed);
    assert!(
        namespace != u64::MAX,
        "schedules_services channel identity exhausted"
    );
    let lifetime = Arc::new(());
    let state = Arc::new(Mutex::new(State {
        budget,
        consumers: Arc::downgrade(&lifetime),
        generation: generation.clone(),
        namespace,
        next: 0,
        closed: false,
        fenced: false,
        unknown: false,
        close_id: None,
        close_ticket: None,
        commands: VecDeque::new(),
        pending: BTreeMap::new(),
    }));
    (
        SchedulesServiceHandle {
            state: state.clone(),
            _lifetime: lifetime,
            generation,
        },
        SchedulesServiceEndpoint { state },
    )
}
impl SchedulesServiceHandle {
    pub fn generation(&self) -> &str {
        &self.generation
    }
    pub fn submit_request(
        &self,
        request: SchedulesRequest,
    ) -> Result<SchedulesTicket, SchedulesStatus> {
        let (method, params) =
            method_params(&request, &self.generation).ok_or(SchedulesStatus::Denied)?;
        let mut state = self
            .state
            .try_lock()
            .map_err(|_| SchedulesStatus::Unavailable)?;
        if state.closed || state.fenced {
            return Err(SchedulesStatus::Unavailable);
        }
        if state.unknown && method != "snapshot" && method != "close" {
            return Err(SchedulesStatus::Unknown);
        }
        if let SchedulesRequest::Close { request_id } = &request {
            if let Some(id) = &state.close_id {
                if id == request_id {
                    return state
                        .close_ticket
                        .map(|ticket| SchedulesTicket {
                            generation: self.generation.clone(),
                            id: ticket,
                        })
                        .ok_or(SchedulesStatus::Unknown);
                }
                return Err(SchedulesStatus::Unknown);
            }
        } else if state.close_id.is_some() {
            return Err(SchedulesStatus::Unavailable);
        }
        state.next = state
            .next
            .checked_add(1)
            .ok_or(SchedulesStatus::Unavailable)?;
        let ticket = SchedulesTicket {
            generation: self.generation.clone(),
            id: state.next,
        };
        let command = SchedulesCommand {
            wire_id: format!("schedules-{}-{}", state.namespace, ticket.id),
            ticket: ticket.clone(),
            method,
            params,
        };
        let bytes = serde_json::to_vec(&envelope(&command))
            .map_err(|_| SchedulesStatus::Denied)?
            .len()
            + 4;
        if bytes > SCHEDULES_FRAME_BYTES + 4 {
            return Err(SchedulesStatus::Denied);
        }
        let reservation = state
            .budget
            .try_reserve(bytes)
            .map_err(|_| SchedulesStatus::Unavailable)?;
        let expected_revision = match &request {
            SchedulesRequest::Command { context, .. } => Some(context.revision),
            _ => None,
        };
        if let SchedulesRequest::Close { request_id } = request {
            state.close_id = Some(request_id);
            state.close_ticket = Some(ticket.id);
        }
        state.pending.insert(
            ticket.id,
            Pending {
                reservation,
                dispatched: false,
                mutation: method == "command" || method == "close",
                method,
                expected_revision,
                params: command.params.clone(),
                completion: None,
            },
        );
        state.commands.push_back(command);
        Ok(ticket)
    }
    pub fn poll_result(&self, ticket: u64) -> Option<Result<SchedulesReply, SchedulesStatus>> {
        let mut state = self.state.try_lock().ok()?;
        let pending = state.pending.get(&ticket)?;
        pending.completion.as_ref()?;
        state.pending.remove(&ticket)?.completion
    }
}
impl SchedulesServiceEndpoint {
    pub fn has_unknown(&self) -> bool {
        self.state.try_lock().map_or(true, |state| state.unknown)
    }
    pub fn fence_admission(&self) {
        if let Ok(mut state) = self.state.lock() {
            state.fenced = true;
        }
    }
    pub fn resume_admission(&self) {
        if let Ok(mut state) = self.state.lock() {
            if !state.closed {
                state.fenced = false;
            }
        }
    }
    pub fn is_drained(&self) -> bool {
        self.state.try_lock().is_ok_and(|state| {
            !state.unknown
                && state.commands.is_empty()
                && state.pending.values().all(|p| p.completion.is_some())
        })
    }
    pub fn is_retired(&self) -> bool {
        self.state.try_lock().is_ok_and(|mut state| {
            if state.consumers.strong_count() == 0 {
                state.commands.clear();
                state
                    .pending
                    .retain(|_, p| p.dispatched && p.completion.is_none());
            }
            !state.unknown
                && state.consumers.strong_count() == 0
                && state.commands.is_empty()
                && state.pending.is_empty()
        })
    }
    pub fn try_recv(&self) -> Option<SchedulesCommand> {
        let mut state = self.state.try_lock().ok()?;
        if state.closed {
            return None;
        }
        if state.consumers.strong_count() == 0 {
            state.commands.clear();
            state
                .pending
                .retain(|_, p| p.dispatched && p.completion.is_none());
            return None;
        }
        let command = state.commands.pop_front()?;
        state.pending.get_mut(&command.ticket.id)?.dispatched = true;
        Some(command)
    }
    pub fn complete_framed(
        &self,
        ticket: SchedulesTicket,
        result: Result<Value, SchedulesStatus>,
        frame_bytes: Option<usize>,
    ) -> Result<(), SchedulesStatus> {
        let mut state = self.state.lock().map_err(|_| SchedulesStatus::Unknown)?;
        if ticket.generation != state.generation {
            return Err(SchedulesStatus::Stale);
        }
        let pending = state
            .pending
            .get_mut(&ticket.id)
            .ok_or(SchedulesStatus::Stale)?;
        if !pending.dispatched || pending.completion.is_some() {
            return Err(SchedulesStatus::Stale);
        }
        let invalid = if pending.mutation {
            SchedulesStatus::Unknown
        } else {
            SchedulesStatus::Unavailable
        };
        let parsed = result.and_then(|value| {
            let reply = serde_json::from_value::<SchedulesReply>(value).map_err(|_| invalid)?;
            let valid = match (&reply, pending.method) {
                (SchedulesReply::Snapshot(snapshot), "snapshot" | "command") => {
                    snapshot.status == SchedulesStatus::Completed
                        && snapshot.generation == ticket.generation
                        && snapshot.revision > 0
                        && snapshot.rows.len() <= 50
                        && (pending.method == "snapshot"
                            || json!(snapshot.scope_id) == pending.params["context"]["scopeId"])
                        && (pending.method == "snapshot"
                            || pending
                                .expected_revision
                                .is_some_and(|r| snapshot.revision > r))
                }
                (SchedulesReply::Outcome { status }, _) => *status != SchedulesStatus::Completed,
                (SchedulesReply::Close(receipt), "close") => receipt.owner_id == "schedules",
                _ => false,
            };
            if valid {
                Ok(reply)
            } else {
                Err(invalid)
            }
        });
        let bytes = match &parsed {
            Ok(reply) => {
                serde_json::to_vec(reply)
                    .map_err(|_| SchedulesStatus::Unknown)?
                    .len()
                    + 4
            }
            Err(_) => 64,
        };
        let oversized = bytes > SCHEDULES_FRAME_BYTES + 4
            || frame_bytes.is_some_and(|n| n > SCHEDULES_FRAME_BYTES + 4);
        let poisoned = if oversized
            || pending
                .reservation
                .resize(frame_bytes.unwrap_or(bytes).max(bytes))
                .is_err()
        {
            let _ = pending.reservation.resize(64);
            pending.completion = Some(Err(if pending.mutation {
                SchedulesStatus::Unknown
            } else {
                SchedulesStatus::Unavailable
            }));
            true
        } else {
            pending.completion = Some(parsed);
            false
        };
        let terminal_unknown = pending
            .completion
            .as_ref()
            .is_some_and(|result| match result {
                Err(SchedulesStatus::Unknown) => true,
                Ok(SchedulesReply::Outcome { status }) => *status == SchedulesStatus::Unknown,
                Ok(SchedulesReply::Snapshot(snapshot)) => {
                    snapshot.status == SchedulesStatus::Unknown
                }
                Ok(SchedulesReply::Close(receipt)) => receipt.unknown || !receipt.confirmed,
                _ => false,
            });
        state.unknown |= terminal_unknown;
        if poisoned {
            state.budget.close();
            Err(SchedulesStatus::Unknown)
        } else {
            Ok(())
        }
    }
    pub fn close(&self) {
        if let Ok(mut state) = self.state.lock() {
            state.closed = true;
            state.unknown |= state
                .pending
                .values()
                .any(|p| p.dispatched && p.mutation && p.completion.is_none());
            state.commands.clear();
            for pending in state.pending.values_mut() {
                if pending.completion.is_none() {
                    pending.completion = Some(Err(if pending.dispatched && pending.mutation {
                        SchedulesStatus::Unknown
                    } else {
                        SchedulesStatus::Unavailable
                    }));
                    let _ = pending.reservation.resize(64);
                }
            }
        }
    }
}
impl Drop for SchedulesServiceEndpoint {
    fn drop(&mut self) {
        self.close();
    }
}
pub fn envelope(command: &SchedulesCommand) -> Value {
    json!({"protocol":2,"generation":command.ticket.generation,"kind":"schedules.native.request","domain":"schedules","requestId":command.wire_id,"method":command.method,"params":command.params})
}

#[cfg(test)]
mod tests {
    use super::*;
    use musebench_core::schedules_protocol::{ScheduleAction, SchedulesContext};
    fn edit() -> SchedulesRequest {
        SchedulesRequest::Command {
            context: SchedulesContext {
                scope_id: "controller".into(),
                generation: "g1".into(),
                revision: 1,
            },
            input: Box::new(ScheduleAction::Pause {
                id: "schedule".into(),
                expected_revision: 1,
            }),
        }
    }
    #[test]
    fn admission_fence_preserves_dispatched_unknown_on_close() {
        let (handle, endpoint) = channel_with_budget("g1".into(), SharedBudget::new());
        let sent = handle.submit_request(edit()).unwrap();
        let queued = handle.submit_request(SchedulesRequest::Snapshot).unwrap();
        assert_eq!(endpoint.try_recv().unwrap().ticket, sent);
        endpoint.fence_admission();
        assert!(matches!(handle.submit_request(SchedulesRequest::Snapshot), Err(SchedulesStatus::Unavailable)));
        endpoint.close();
        assert!(matches!(handle.poll_result(sent.id), Some(Err(SchedulesStatus::Unknown))));
        assert!(matches!(handle.poll_result(queued.id), Some(Err(SchedulesStatus::Unavailable))));
        assert!(endpoint.has_unknown());
        endpoint.resume_admission();
        assert!(matches!(handle.submit_request(SchedulesRequest::Snapshot), Err(SchedulesStatus::Unavailable)));
        assert!(!endpoint.is_drained());
    }
    #[test]
    fn native_callbacks_never_wait_for_actor_state() {
        let (h, _e) = channel_with_budget("g1".into(), SharedBudget::new());
        let state = h.state.lock().unwrap();
        let start = std::time::Instant::now();
        assert!(h.submit_request(SchedulesRequest::Snapshot).is_err());
        assert!(h.poll_result(1).is_none());
        assert!(start.elapsed() < std::time::Duration::from_millis(50));
        drop(state);
    }
    #[test]
    fn all_channels_share_global_capacity_and_wrong_scope_receipt_sticks_unknown() {
        let budget = SharedBudget::new();
        let (a, ea) = channel_with_budget("g1".into(), budget.clone());
        let (b, _eb) = channel_with_budget("g1".into(), budget.clone());
        for _ in 0..16 {
            a.submit_request(SchedulesRequest::Snapshot).unwrap();
            b.submit_request(SchedulesRequest::Snapshot).unwrap();
        }
        assert_eq!(budget.snapshot().0, 32);
        assert!(a.submit_request(edit()).is_err());
        let command = ea.try_recv().unwrap();
        ea.complete_framed(
            command.ticket.clone(),
            Ok(json!({"status":"unavailable"})),
            None,
        )
        .unwrap();
        assert_eq!(budget.snapshot().0, 32);
        a.poll_result(command.ticket.id).unwrap().unwrap();
        assert_eq!(budget.snapshot().0, 31);
        let (h, e) = channel_with_budget("g1".into(), SharedBudget::new());
        let ticket = h.submit_request(edit()).unwrap();
        e.try_recv().unwrap();
        e.complete_framed(ticket.clone(),Ok(json!({"status":"completed","scopeId":"wrong","generation":"g1","revision":2,"available":true,"timezone":"UTC","suggestedStartAt":"2026-12-01T12:00:00Z","projects":[],"rows":[]})),None).unwrap();
        assert!(matches!(
            h.poll_result(ticket.id),
            Some(Err(SchedulesStatus::Unknown))
        ));
        assert!(matches!(
            h.submit_request(edit()),
            Err(SchedulesStatus::Unknown)
        ));
        assert!(!e.is_drained());
        drop(h);
        assert!(!e.is_retired());
    }
    #[test]
    fn shared_schedule_budget_retains_unread_receipts_and_fences_exact_generation() {
        let budget = SharedBudget::new();
        let (handle, endpoint) = channel_with_budget("g1".into(), budget.clone());
        let ticket = handle
            .submit_request(SchedulesRequest::Snapshot)
            .expect("read admitted");
        let command = endpoint.try_recv().unwrap();
        assert_eq!(command.method, "snapshot");
        assert_eq!(budget.snapshot().0, 1);
        let wrong = SchedulesTicket {
            generation: "old".into(),
            id: ticket.id,
        };
        assert_eq!(
            endpoint.complete_framed(wrong, Ok(json!({"status":"unavailable"})), None),
            Err(SchedulesStatus::Stale)
        );
        endpoint
            .complete_framed(ticket.clone(), Ok(json!({"status":"unavailable"})), None)
            .unwrap();
        assert_eq!(budget.snapshot().0, 1);
        assert!(handle.poll_result(ticket.id).is_some());
        assert_eq!(budget.snapshot(), (0, 0));
        drop(handle);
        assert!(endpoint.is_retired());
    }
    #[test]
    fn close_outcome_unknown_never_retries_or_retires_as_clean() {
        let (handle, endpoint) = channel_with_budget("g1".into(), SharedBudget::new());
        let request = SchedulesRequest::Close {
            request_id: "close-1".into(),
        };
        let ticket = handle.submit_request(request.clone()).unwrap();
        assert_eq!(handle.submit_request(request).unwrap(), ticket);
        endpoint.try_recv().unwrap();
        endpoint.complete_framed(ticket.clone(),Ok(json!({"ownerId":"wrong","persisted":true,"dirty":false,"busy":false,"confirmed":true,"unknown":false})),None).unwrap();
        assert!(matches!(
            handle.poll_result(ticket.id),
            Some(Err(SchedulesStatus::Unknown))
        ));
        assert!(endpoint.try_recv().is_none());
        assert!(handle
            .submit_request(SchedulesRequest::Close {
                request_id: "close-2".into()
            })
            .is_err());
    }
}
