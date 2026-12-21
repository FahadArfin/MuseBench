//! Retained leaf mailbox on the one inherited-pipe actor and shared 32/8 MiB budget.
use crate::shared_budget::{Reservation, SharedBudget};
use musebench_core::{
    retained_services_protocol::{method_params, RETAINED_FRAME_BYTES},
    retained_services_protocol::{RetainedContext, RetainedReply, RetainedRequest, RetainedStatus},
};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, VecDeque},
    rc::Rc,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex, Weak,
    },
};

pub trait RetainedTransport {
    fn submit(&self, request: RetainedRequest) -> Result<u64, RetainedStatus>;
    fn poll(&self, ticket: u64) -> Option<Result<RetainedReply, RetainedStatus>>;
}
#[derive(Clone)]
#[allow(
    dead_code,
    reason = "Retained transport binding for leaf service integrations; full retained service UI parity remains unaccepted"
)]
pub struct RetainedBinding {
    pub scope: Rc<dyn Fn() -> RetainedContext>,
    pub transport: Rc<dyn RetainedTransport>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RetainedTicket {
    pub generation: String,
    pub id: u64,
}
pub struct RetainedCommand {
    pub wire_id: String,
    pub ticket: RetainedTicket,
    pub method: &'static str,
    pub params: Value,
}
struct Pending {
    reservation: Reservation,
    dispatched: bool,
    settled: bool,
    timeout_notified: bool,
    timed_out: bool,
    mutation: bool,
    method: &'static str,
    expected_revision: Option<u64>,
    params: Value,
    completion: Option<Result<RetainedReply, RetainedStatus>>,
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
    commands: VecDeque<RetainedCommand>,
    pending: BTreeMap<u64, Pending>,
}
#[derive(Clone)]
pub struct RetainedServicesHandle {
    state: Arc<Mutex<State>>,
    _lifetime: Arc<()>,
    generation: String,
}
pub struct RetainedServicesEndpoint {
    state: Arc<Mutex<State>>,
}

pub fn channel_with_budget(
    generation: String,
    budget: Arc<SharedBudget>,
) -> (RetainedServicesHandle, RetainedServicesEndpoint) {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let namespace = NEXT.fetch_add(1, Ordering::Relaxed);
    assert!(
        namespace != u64::MAX,
        "retained_services channel identity exhausted"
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
        RetainedServicesHandle {
            state: state.clone(),
            _lifetime: lifetime,
            generation,
        },
        RetainedServicesEndpoint { state },
    )
}
impl RetainedServicesHandle {
    pub fn generation(&self) -> &str {
        &self.generation
    }
    /// Caller owns a real native scope closure. This does not launch or discover a host.
    #[allow(
        dead_code,
        reason = "Retained binding factory; current routes construct their finite bindings directly"
    )]
    pub fn binding(&self, scope: Rc<dyn Fn() -> RetainedContext>) -> RetainedBinding {
        RetainedBinding {
            scope,
            transport: Rc::new(self.clone()),
        }
    }
    pub fn submit_request(
        &self,
        request: RetainedRequest,
    ) -> Result<RetainedTicket, RetainedStatus> {
        let (method, params) =
            method_params(&request, &self.generation).ok_or(RetainedStatus::Denied)?;
        let mut state = self
            .state
            .try_lock()
            .map_err(|_| RetainedStatus::Unavailable)?;
        if state.closed || state.fenced {
            return Err(RetainedStatus::Unavailable);
        }
        if state.unknown && method != "snapshot" && method != "close" {
            return Err(RetainedStatus::Unknown);
        }
        if let RetainedRequest::Close { request_id } = &request {
            if let Some(id) = &state.close_id {
                if id == request_id {
                    return state
                        .close_ticket
                        .map(|ticket| RetainedTicket {
                            generation: self.generation.clone(),
                            id: ticket,
                        })
                        .ok_or(RetainedStatus::Unknown);
                }
                return Err(RetainedStatus::Unknown);
            }
        } else if state.close_id.is_some() {
            return Err(RetainedStatus::Unavailable);
        }
        state.next = state
            .next
            .checked_add(1)
            .ok_or(RetainedStatus::Unavailable)?;
        let ticket = RetainedTicket {
            generation: self.generation.clone(),
            id: state.next,
        };
        let command = RetainedCommand {
            wire_id: format!("retained-{}-{}", state.namespace, ticket.id),
            ticket: ticket.clone(),
            method,
            params,
        };
        let bytes = serde_json::to_vec(&envelope(&command))
            .map_err(|_| RetainedStatus::Denied)?
            .len()
            + 4;
        if bytes > RETAINED_FRAME_BYTES + 4 {
            return Err(RetainedStatus::Denied);
        }
        let reservation = state
            .budget
            .try_reserve(bytes)
            .map_err(|_| RetainedStatus::Unavailable)?;
        let expected_revision = match &request {
            RetainedRequest::Command { context, .. }
            | RetainedRequest::TextCommit { context, .. } => Some(context.revision),
            _ => None,
        };
        if let RetainedRequest::Close { request_id } = request {
            state.close_id = Some(request_id);
            state.close_ticket = Some(ticket.id);
        }
        state.pending.insert(
            ticket.id,
            Pending {
                reservation,
                dispatched: false,
                settled: false,
                timeout_notified: false,
                timed_out: false,
                mutation: method == "command" || method == "close" || method == "textCommit",
                method,
                expected_revision,
                params: json!({"service":command.params["service"],"context":command.params["context"],"id":command.params["id"],"index":command.params["index"],"offset":command.params["offset"],"path":command.params["path"],"bytes":command.params["bytes"],"sha256":command.params["sha256"],"baseHash":command.params["baseHash"],"chunkBytes":command.params["body"].as_str().map(|s| s.len()/4*3-s.bytes().rev().take_while(|b|*b==b'=').count())}),
                completion: None,
            },
        );
        state.commands.push_back(command);
        Ok(ticket)
    }
    pub fn poll_result(&self, ticket: u64) -> Option<Result<RetainedReply, RetainedStatus>> {
        let mut state = self.state.try_lock().ok()?;
        let pending = state.pending.get_mut(&ticket)?;
        if pending.timed_out && !pending.timeout_notified {
            pending.timeout_notified = true;
            return Some(Err(RetainedStatus::Unknown));
        }
        if !pending.settled {
            return None;
        }
        state.pending.remove(&ticket)?.completion
    }
}
impl RetainedTransport for RetainedServicesHandle {
    fn submit(&self, request: RetainedRequest) -> Result<u64, RetainedStatus> {
        self.submit_request(request).map(|t| t.id)
    }
    fn poll(&self, ticket: u64) -> Option<Result<RetainedReply, RetainedStatus>> {
        self.poll_result(ticket)
    }
}
impl RetainedServicesEndpoint {
    /// A deadline is uncertainty, not source completion. Keep the original slot
    /// and bytes until the actual response or confirmed host termination.
    // Called by the host actor. Mutex acquisition has no scheduler deadline.
    // Response decoding is outside the lock; timeout retains the reservation.
    pub fn timeout(&self, ticket: &RetainedTicket) {
        if let Ok(mut state) = self.state.lock() {
            if ticket.generation == state.generation {
                if let Some(p) = state.pending.get_mut(&ticket.id) {
                    if !p.settled {
                        p.timed_out = true;
                        state.unknown = true;
                    }
                }
            }
        }
    }
    pub fn disconnect_unknown(&self) {
        if let Ok(mut state) = self.state.lock() {
            state.fenced = true;
            state.unknown = true;
            state.commands.clear();
            for p in state.pending.values_mut() {
                if p.dispatched && !p.settled {
                    p.timed_out = true;
                } else if !p.dispatched {
                    p.settled = true;
                    p.completion = Some(Err(RetainedStatus::Unavailable));
                }
            }
        }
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
            state.commands.is_empty() && state.pending.values().all(|p| p.settled)
        })
    }
    pub fn is_retired(&self) -> bool {
        self.state.try_lock().is_ok_and(|mut state| {
            if state.consumers.strong_count() == 0 {
                state.commands.clear();
                state.pending.retain(|_, p| p.dispatched && !p.settled);
            }
            state.consumers.strong_count() == 0
                && state.commands.is_empty()
                && state.pending.is_empty()
        })
    }
    pub fn try_recv(&self) -> Option<RetainedCommand> {
        let mut state = self.state.try_lock().ok()?;
        if state.closed {
            return None;
        }
        if state.consumers.strong_count() == 0 {
            state.commands.clear();
            state.pending.retain(|_, p| p.dispatched && !p.settled);
            return None;
        }
        let command = state.commands.pop_front()?;
        state.pending.get_mut(&command.ticket.id)?.dispatched = true;
        Some(command)
    }
    pub fn complete_framed(
        &self,
        ticket: RetainedTicket,
        result: Result<Value, RetainedStatus>,
        frame_bytes: Option<usize>,
    ) -> Result<(), RetainedStatus> {
        let mut state = self.state.lock().map_err(|_| RetainedStatus::Unknown)?;
        if ticket.generation != state.generation {
            return Err(RetainedStatus::Stale);
        }
        let pending = state
            .pending
            .get_mut(&ticket.id)
            .ok_or(RetainedStatus::Stale)?;
        if !pending.dispatched || pending.settled {
            return Err(RetainedStatus::Stale);
        }
        if pending.timed_out {
            pending.settled = true;
            pending.completion = Some(Err(RetainedStatus::Unknown));
            let _ = pending.reservation.resize(64);
            if pending.timeout_notified {
                state.pending.remove(&ticket.id);
            }
            return Ok(());
        }
        let method = pending.method;
        let mutation = pending.mutation;
        let expected_revision = pending.expected_revision;
        let params = pending.params.clone();
        drop(state);
        let invalid = if mutation {
            RetainedStatus::Unknown
        } else {
            RetainedStatus::Unavailable
        };
        let parsed = result.and_then(|value| {
            let reply = serde_json::from_value::<RetainedReply>(value).map_err(|_| invalid)?;
            let valid =
                match (&reply, method) {
                    (RetainedReply::Snapshot(snapshot), "snapshot" | "command" | "textCommit") => {
                        snapshot.context.generation == ticket.generation
                            && json!(snapshot.service) == params["service"]
                            && (method == "snapshot"
                                || json!(snapshot.context.scope_id)
                                    == params["context"]["scopeId"])
                            && (method == "snapshot"
                                || expected_revision
                                    .is_some_and(|r| snapshot.context.revision > r))
                    }
                    (RetainedReply::File(file), "readFile") => {
                        file.context.generation == ticket.generation
                            && json!(file.context) == params["context"]
                            && json!(file.service) == params["service"]
                    }
                    (RetainedReply::Preview(preview), "preview" | "previewManifest") => {
                        preview.status == RetainedStatus::Completed
                            && (method == "preview"
                                || (json!(preview.preview.id) == params["id"]
                                    && json!(preview.preview.offset) == params["index"]))
                            && preview.context.generation == ticket.generation
                            && json!(preview.context) == params["context"]
                            && json!(preview.service) == params["service"]
                    }
                    (RetainedReply::PreviewChunk(preview), "previewChunk") => {
                        preview.status == RetainedStatus::Completed
                            && json!(preview.context) == params["context"]
                            && json!(preview.service) == params["service"]
                            && json!(preview.chunk.id) == params["id"]
                            && json!(preview.chunk.index) == params["index"]
                            && json!(preview.chunk.offset) == params["offset"]
                            && preview.chunk.body.len() <= 43692
                    }
                    (
                        RetainedReply::Text(reply),
                        "textRead" | "textReadChunk" | "textWrite" | "textWriteChunk",
                    ) => reply.status == RetainedStatus::Completed
                        && json!(reply.context) == params["context"]
                        && reply.service
                            == musebench_core::retained_services_protocol::RetainedService::Sites
                        && reply.text.bytes <= 5242880
                        && reply.text.offset <= reply.text.bytes
                        && reply.text.sha256.len() == 64
                        && reply.text.base_hash.len() == 64
                        && (if method == "textRead" {
                            json!(reply.text.path) == params["path"]
                                && reply.text.offset == 0
                        } else if method == "textWrite" {
                            json!(reply.text.path) == params["path"]
                                && json!(reply.text.bytes) == params["bytes"]
                                && json!(reply.text.sha256) == params["sha256"]
                                && json!(reply.text.base_hash) == params["baseHash"]
                                && reply.text.offset == 0
                        } else {
                            json!(reply.text.id) == params["id"]
                                && params["offset"].as_u64()
                                    .and_then(|offset| usize::try_from(offset).ok())
                                    .is_some_and(|offset| reply.text.offset >= offset)
                        })
                        && reply.body.as_ref().is_none_or(|body| body.len() <= 43692),
                    (RetainedReply::Outcome { status }, _) => *status != RetainedStatus::Completed,
                    (RetainedReply::Close(receipt), "close") => receipt.owner_id == "retained",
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
                    .map_err(|_| RetainedStatus::Unknown)?
                    .len()
                    + 4
            }
            Err(_) => 64,
        };
        let limit = if method.starts_with("text") || method.starts_with("preview") {
            65536
        } else {
            RETAINED_FRAME_BYTES + 4
        };
        // A timeout, close or duplicate response may have won while parsing.
        // Recheck under the lock before publishing or resizing the reservation.
        let mut state = self.state.lock().map_err(|_| RetainedStatus::Unknown)?;
        let pending = state.pending.get_mut(&ticket.id).ok_or(RetainedStatus::Stale)?;
        if !pending.dispatched || pending.settled {
            return Err(RetainedStatus::Stale);
        }
        if pending.timed_out {
            pending.settled = true;
            pending.completion = Some(Err(RetainedStatus::Unknown));
            let _ = pending.reservation.resize(64);
            if pending.timeout_notified {
                state.pending.remove(&ticket.id);
            }
            return Ok(());
        }
        pending.settled = true;
        let oversized = bytes > limit || frame_bytes.is_some_and(|n| n > limit);
        let poisoned = if oversized
            || pending
                .reservation
                .resize(frame_bytes.unwrap_or(bytes).max(bytes))
                .is_err()
        {
            let _ = pending.reservation.resize(64);
            pending.completion = Some(Err(if pending.mutation {
                RetainedStatus::Unknown
            } else {
                RetainedStatus::Unavailable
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
                Err(RetainedStatus::Unknown) => true,
                Ok(RetainedReply::Outcome { status }) => *status == RetainedStatus::Unknown,
                Ok(RetainedReply::Snapshot(snapshot)) => snapshot.status == RetainedStatus::Unknown,
                Ok(RetainedReply::Close(receipt)) => receipt.unknown || !receipt.confirmed,
                _ => false,
            });
        state.unknown |= terminal_unknown;
        if poisoned {
            state.budget.close();
            Err(RetainedStatus::Unknown)
        } else {
            Ok(())
        }
    }
    // Endpoint drop may call this on its owning thread. No I/O is performed.
    // Work is bounded by the shared reservation count; mutex scheduling has
    // no hard wall-clock guarantee. A dispatched mutation remains unknown.
    pub fn close(&self) {
        if let Ok(mut state) = self.state.lock() {
            state.closed = true;
            state.commands.clear();
            for pending in state.pending.values_mut() {
                if !pending.settled {
                    pending.settled = true;
                    pending.completion = Some(Err(if pending.dispatched && pending.mutation {
                        RetainedStatus::Unknown
                    } else {
                        RetainedStatus::Unavailable
                    }));
                    let _ = pending.reservation.resize(64);
                }
            }
        }
    }
}
impl Drop for RetainedServicesEndpoint {
    fn drop(&mut self) {
        self.close();
    }
}
pub fn envelope(command: &RetainedCommand) -> Value {
    json!({"protocol":2,"generation":command.ticket.generation,"kind":"retained.native.request","domain":"retained","requestId":command.wire_id,"method":command.method,"params":command.params})
}

#[cfg(test)]
mod tests {
    use super::*;
    use musebench_core::retained_services_protocol::{
        RetainedCommand as Input, RetainedService, SitesCommand,
    };
    fn edit() -> RetainedRequest {
        RetainedRequest::Command {
            context: RetainedContext {
                scope_id: "project".into(),
                generation: "host".into(),
                revision: 0,
                selection: None,
            },
            input: Input::Sites(SitesCommand::Create {
                title: "Fixture".into(),
                description: String::new(),
                template: "blank".into(),
            }),
        }
    }
    #[::core::prelude::v1::test]
    fn all_channels_share_32_reservations_and_unconsumed_replies_hold_their_slot() {
        let budget = SharedBudget::new();
        let (a, ea) = channel_with_budget("host".into(), budget.clone());
        let (b, _eb) = channel_with_budget("host".into(), budget.clone());
        for _ in 0..16 {
            a.submit_request(RetainedRequest::Snapshot {
                service: RetainedService::Sites,
            })
            .unwrap();
            b.submit_request(RetainedRequest::Snapshot {
                service: RetainedService::Mobile,
            })
            .unwrap();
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
        assert!(a.poll_result(command.ticket.id).unwrap().is_ok());
        assert_eq!(budget.snapshot().0, 31);
    }
    #[::core::prelude::v1::test]
    fn wrong_scope_receipt_is_unknown_and_never_retries_mutation() {
        let (handle, endpoint) = channel_with_budget("host".into(), SharedBudget::new());
        let ticket = handle.submit_request(edit()).unwrap();
        endpoint.try_recv().unwrap();
        endpoint.complete_framed(ticket.clone(),Ok(json!({"status":"completed","service":"sites","context":{"scopeId":"other","generation":"host","revision":1,"selection":null},"state":{},"capabilities":{}})),None).unwrap();
        assert!(matches!(
            handle.poll_result(ticket.id),
            Some(Err(RetainedStatus::Unknown))
        ));
        assert!(matches!(
            handle.submit_request(edit()),
            Err(RetainedStatus::Unknown)
        ));
        assert!(endpoint.try_recv().is_none());
    }
    #[::core::prelude::v1::test]
    fn owner_close_retains_admitted_mutation_as_unknown() {
        let budget = SharedBudget::new();
        let (handle, endpoint) = channel_with_budget("host".into(), budget.clone());
        let ticket = handle.submit_request(edit()).unwrap();
        endpoint.try_recv().unwrap();
        endpoint.close();
        assert_eq!(budget.snapshot().0, 1);
        assert!(matches!(
            handle.poll_result(ticket.id),
            Some(Err(RetainedStatus::Unknown))
        ));
        assert_eq!(budget.snapshot(), (0, 0));
    }
    #[::core::prelude::v1::test]
    fn deadline_notification_retains_reservation_until_original_receipt() {
        let budget = SharedBudget::new();
        let (handle, endpoint) = channel_with_budget("host".into(), budget.clone());
        let ticket = handle.submit_request(edit()).unwrap();
        endpoint.try_recv().unwrap();
        let before = budget.snapshot();
        endpoint.timeout(&ticket);
        assert!(matches!(
            handle.poll_result(ticket.id),
            Some(Err(RetainedStatus::Unknown))
        ));
        assert_eq!(budget.snapshot(), before);
        assert!(!endpoint.is_drained());
        assert!(handle.submit_request(edit()).is_err());
        endpoint
            .complete_framed(ticket, Ok(json!({"status":"unavailable"})), None)
            .unwrap();
        assert_eq!(budget.snapshot(), (0, 0));
        assert!(endpoint.is_drained());
    }
    #[::core::prelude::v1::test]
    fn duplicate_completion_cannot_republish_or_resize_a_consumed_ticket() {
        let budget = SharedBudget::new();
        let (handle, endpoint) = channel_with_budget("host".into(), budget.clone());
        let ticket = handle.submit_request(edit()).unwrap();
        endpoint.try_recv().unwrap();
        endpoint.complete_framed(ticket.clone(), Ok(json!({"status":"unavailable"})), None).unwrap();
        let held = budget.snapshot();
        assert!(matches!(
            endpoint.complete_framed(ticket.clone(), Ok(json!({"status":"unavailable"})), None),
            Err(RetainedStatus::Stale)
        ));
        assert_eq!(budget.snapshot(), held);
        assert!(handle.poll_result(ticket.id).is_some());
        assert_eq!(budget.snapshot(), (0, 0));
        assert!(matches!(
            endpoint.complete_framed(ticket, Ok(json!({"status":"unavailable"})), None),
            Err(RetainedStatus::Stale)
        ));
    }

}
