//! Bounded leaf mailbox for the existing host actor. Never starts a host, thread or store.
use crate::shared_budget::{Reservation, SharedBudget};
use musebench_core::finance_protocol::{
    CsvOptions, FinanceRequest, QuestionRequest, FINANCE_INLINE_BYTES,
};
use serde_json::Value;
use std::{
    collections::{BTreeMap, VecDeque},
    sync::{Arc, Mutex, Weak},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FinanceTicket {
    pub generation: String,
    pub id: u64,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FinanceServiceError {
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
impl std::fmt::Display for FinanceServiceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unknown => write!(f, "Outcome unknown; refresh before taking another action."),
            Self::Unavailable => write!(
                f,
                "This Finance capability is unavailable in the current host."
            ),
            // Raw source exceptions can contain native paths or provider details.
            Self::Message(_) => write!(
                f,
                "The Finance operation failed. Refresh the library before trying again."
            ),
            other => write!(f, "Finance service {other:?}"),
        }
    }
}
pub struct FinanceCommand {
    pub wire_id: String,
    pub ticket: FinanceTicket,
    pub operation: FinanceOperation,
}
/// Constructed only by native callbacks. Never deserialize these from public IPC.
pub enum FinanceUiIntent {
    /// Fixture-only constructor; ordinary Finance source endpoints deny it.
    PreparationBind {
        plan_sha256: String,
    },
    PrepareFixture {
        grant: String,
        plan_sha256: String,
    },
    /// Fixed private V3 source preparation, admitted only by the disposable host.
    PrepareFixtureV3 { plan_sha256: String, nonce: String },
    ConfirmQuestion(QuestionRequest),
    #[allow(
        dead_code,
        reason = "Fixture/compatibility intent retained; actual picker authority is provided by FinanceFiles"
    )]
    PickCsv {
        revision: u64,
        options: CsvOptions,
    },
    SecureSetup {
        #[allow(
            dead_code,
            reason = "Secure setup remains unavailable; retain the revision-bound native intent shape"
        )]
        revision: u64,
    },
    RevokeOwner,
}
pub enum FinanceOperation {
    Request(FinanceRequest),
    Native(FinanceUiIntent),
}

pub enum FinanceEvent {
    Completed {
        ticket: FinanceTicket,
        result: Result<Value, FinanceServiceError>,
    },
    Invalidated {
        #[allow(
            dead_code,
            reason = "Retained invalidation identity; current consumers invalidate their complete local generation"
        )]
        generation: String,
        #[allow(
            dead_code,
            reason = "Retained invalidation revision; current consumers invalidate their complete local generation"
        )]
        revision: String,
    },
}
// Count serialized receipts before acquiring the mailbox mutex. Stop at the
// protocol limit without allocating a second copy of a potentially large value.
fn receipt_bytes(value: &Value) -> Option<usize> {
    struct Counter(usize);
    impl std::io::Write for Counter {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            let next = self.0.checked_add(bytes.len())
                .filter(|n| *n <= FINANCE_INLINE_BYTES)
                .ok_or_else(|| std::io::Error::other("Finance receipt exceeds limit"))?;
            self.0 = next;
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> { Ok(()) }
    }
    let mut count = Counter(0);
    serde_json::to_writer(&mut count, value).ok()?;
    Some(count.0)
}

struct Pending {
    reservation: Reservation,
    protection: Option<Reservation>,
    protection_active: bool,
    dispatched: bool,
    mutation: bool,
    cleanup: bool,
    completion: Option<Result<Value, FinanceServiceError>>,
}
struct State {
    budget: Arc<SharedBudget>,
    namespace: u64,
    consumers: Weak<()>,
    generation: String,
    next: u64,
    closed: bool,
    close_requested: bool,
    revoke_sent: bool,
    revoke_id: Option<u64>,
    revoke_settled: bool,
    revoke_confirmed: bool,
    close_failed: bool,
    close_unknown: bool,
    cleanup_receipt_id: u64,
    cleanup_unconfirmed: bool,
    commands: VecDeque<FinanceCommand>,
    pending: BTreeMap<u64, Pending>,
    invalidation: Option<String>,
}
/// Durable bounded owner evidence, independent of the sole event consumer.
/// An empty mailbox alone never proves persistence or private revocation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FinanceCloseStatus {
    pub requested: bool,
    pub outstanding: usize,
    pub revoke_settled: bool,
    pub revoke_confirmed: bool,
    pub failed: bool,
    pub unknown: bool,
    pub disconnected: bool,
}
impl FinanceCloseStatus {
    pub fn persistence_drained(&self) -> bool {
        self.requested
            && self.outstanding == 0
            && self.revoke_confirmed
            && !self.failed
            && !self.unknown
    }
    pub fn settled(&self) -> bool {
        self.requested && self.outstanding == 0 && (self.revoke_settled || self.disconnected)
    }
}
impl State {
    fn reap_abandoned(&mut self) {
        if self.consumers.strong_count() == 0 && !self.close_requested {
            self.request_close();
        }
    }
    fn request_close(&mut self) {
        self.close_requested = true;
        self.commands.clear();
        self.invalidation = None;
        // Completion evidence is already durable; retain only actual lifetimes.
        self.pending
            .retain(|_, p| p.dispatched && p.completion.is_none());
    }
    fn close_status(&self) -> FinanceCloseStatus {
        FinanceCloseStatus {
            requested: self.close_requested,
            outstanding: self
                .pending
                .values()
                .filter(|p| p.completion.is_none() || p.protection_active)
                .count(),
            revoke_settled: self.revoke_settled,
            revoke_confirmed: self.revoke_confirmed,
            failed: self.close_failed || self.cleanup_unconfirmed,
            unknown: self.close_unknown,
            disconnected: self.closed,
        }
    }
    fn record_completion(&mut self, id: u64, result: &Result<Value, FinanceServiceError>) {
        if let Err(error) = result {
            self.close_failed = true;
            self.close_unknown |= matches!(error, FinanceServiceError::Unknown);
        }
        if self.pending.get(&id).is_some_and(|p| p.cleanup) && id >= self.cleanup_receipt_id {
            self.cleanup_receipt_id = id;
            self.cleanup_unconfirmed = !result.as_ref().is_ok_and(|v| v["stopped"] == true);
        }
        if self.revoke_id == Some(id) {
            self.revoke_settled = true;
            self.revoke_confirmed = result.as_ref().is_ok_and(|v| {
                v.as_object()
                    .is_some_and(|o| o.len() == 1 && o.get("revoked") == Some(&Value::Bool(true)))
            });
            if !self.revoke_confirmed {
                self.close_failed = true;
                self.close_unknown = true;
            }
        }
    }
}
#[derive(Clone)]
pub struct FinanceServiceHandle {
    state: Arc<Mutex<State>>,
    _lifetime: Arc<()>,
    generation: String,
}
pub struct FinanceServiceEndpoint {
    state: Arc<Mutex<State>>,
}
impl Drop for FinanceServiceHandle {
    fn drop(&mut self) {
        if Arc::strong_count(&self._lifetime) == 1 {
            match self.state.try_lock() {
                Ok(mut state) => state.request_close(),
                Err(std::sync::TryLockError::Poisoned(poisoned)) => {
                    poisoned.into_inner().request_close()
                }
                Err(std::sync::TryLockError::WouldBlock) => {}
            }
        }
    }
}
#[cfg(test)]
pub fn channel(generation: String) -> (FinanceServiceHandle, FinanceServiceEndpoint) {
    channel_with_budget(generation, SharedBudget::new())
}
pub fn channel_with_budget(
    generation: String,
    budget: Arc<SharedBudget>,
) -> (FinanceServiceHandle, FinanceServiceEndpoint) {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let namespace = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    assert!(namespace != u64::MAX, "Finance channel identity exhausted");
    let lifetime = Arc::new(());
    let state = Arc::new(Mutex::new(State {
        budget,
        namespace,
        consumers: Arc::downgrade(&lifetime),
        generation: generation.clone(),
        next: 0,
        closed: false,
        close_requested: false,
        revoke_sent: false,
        revoke_id: None,
        revoke_settled: false,
        revoke_confirmed: false,
        close_failed: false,
        close_unknown: false,
        cleanup_receipt_id: 0,
        cleanup_unconfirmed: false,
        commands: VecDeque::new(),
        pending: BTreeMap::new(),
        invalidation: None,
    }));
    (
        FinanceServiceHandle {
            state: state.clone(),
            _lifetime: lifetime,
            generation,
        },
        FinanceServiceEndpoint { state },
    )
}
impl FinanceServiceHandle {
    /// Stops admission now. Actor revokes only after dispatched work settles.
    pub fn close(&self) {
        let mut s = self.state.lock().unwrap_or_else(|p| p.into_inner());
        s.request_close();
    }
    /// GPUI never waits for a mutex or consumes another owner's events.
    pub fn try_begin_close(&self) -> bool {
        let Ok(mut s) = self.state.try_lock() else {
            return false;
        };
        if !s.close_requested {
            s.request_close();
        }
        true
    }
    pub fn close_status(&self) -> Option<FinanceCloseStatus> {
        self.state.try_lock().ok().map(|s| s.close_status())
    }
    pub fn generation(&self) -> &str {
        &self.generation
    }
    /// Host-private mailbox identity, never derived from browser input.
    pub fn namespace(&self) -> Option<u64> {
        self.state.try_lock().ok().map(|state| state.namespace)
    }
    pub fn try_request(
        &self,
        request: FinanceRequest,
    ) -> Result<FinanceTicket, FinanceServiceError> {
        request
            .validate()
            .map_err(|_| FinanceServiceError::Rejected)?;
        self.enqueue(FinanceOperation::Request(request))
    }
    pub fn try_native(
        &self,
        intent: FinanceUiIntent,
    ) -> Result<FinanceTicket, FinanceServiceError> {
        match &intent {
            FinanceUiIntent::PreparationBind { plan_sha256 }
            | FinanceUiIntent::PrepareFixture { plan_sha256, .. }
            | FinanceUiIntent::PrepareFixtureV3 { plan_sha256, .. }
                if plan_sha256.len() != 64
                    || !plan_sha256
                        .bytes()
                        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) =>
            {
                return Err(FinanceServiceError::Rejected)
            }
            FinanceUiIntent::PrepareFixtureV3 { nonce, .. }
                if nonce.len() != 36 || !nonce.bytes().enumerate().all(|(i,b)|
                    if [8,13,18,23].contains(&i) { b == b'-' }
                    else { b.is_ascii_digit() || (b'a'..=b'f').contains(&b) }) =>
            { return Err(FinanceServiceError::Rejected) }
            FinanceUiIntent::PrepareFixture { grant, .. }
                if grant.is_empty()
                    || grant.len() > 128
                    || !grant
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') =>
            {
                return Err(FinanceServiceError::Rejected)
            }
            _ => {}
        }
        if let FinanceUiIntent::ConfirmQuestion(q) = &intent {
            FinanceRequest::Question(q.clone())
                .validate()
                .map_err(|_| FinanceServiceError::Rejected)?;
        }
        self.enqueue(FinanceOperation::Native(intent))
    }
    fn enqueue(&self, operation: FinanceOperation) -> Result<FinanceTicket, FinanceServiceError> {
        let mut s = self
            .state
            .try_lock()
            .map_err(|_| FinanceServiceError::Busy)?;
        if s.closed || s.close_requested {
            return Err(FinanceServiceError::Closed);
        }
        if s.pending.len() >= 32 {
            return Err(FinanceServiceError::Busy);
        }
        s.next = s.next.checked_add(1).ok_or(FinanceServiceError::Closed)?;
        let ticket = FinanceTicket {
            generation: s.generation.clone(),
            id: s.next,
        };
        let wire_id = format!("finance-{}-{}", s.namespace, ticket.id);
        let bytes = serde_json::to_vec(&envelope(&ticket, &wire_id, &operation))
            .map_err(|_| FinanceServiceError::Rejected)?
            .len()
            + 4;
        let reservation = s
            .budget
            .try_reserve(bytes)
            .map_err(|_| FinanceServiceError::Busy)?;
        // This parent owns one fixed subordinate private-protection permit.
        // It survives normal budget closure without admitting unrelated work.
        let protection = Some(
            s.budget
                .try_reserve(8192)
                .map_err(|_| FinanceServiceError::Busy)?,
        );
        let mutation = match &operation {
            FinanceOperation::Request(r) => r.mutation(),
            FinanceOperation::Native(_) => true,
        };
        let cleanup = matches!(
            &operation,
            FinanceOperation::Request(FinanceRequest::Command(
                musebench_core::finance_protocol::CommandRequest {
                    command: musebench_core::finance_protocol::FinanceCommand::StopQuestion,
                    ..
                }
            ))
        );
        s.pending.insert(
            ticket.id,
            Pending {
                reservation,
                protection,
                protection_active: false,
                dispatched: false,
                mutation,
                cleanup,
                completion: None,
            },
        );
        s.commands.push_back(FinanceCommand {
            wire_id,
            ticket: ticket.clone(),
            operation,
        });
        Ok(ticket)
    }
    pub fn poll(&self) -> Vec<FinanceEvent> {
        let Ok(mut s) = self.state.try_lock() else {
            return vec![];
        };
        let ids: Vec<_> = s
            .pending
            .iter()
            .filter_map(|(id, p)| p.completion.as_ref().map(|_| *id))
            .collect();
        let mut events = vec![];
        for id in ids {
            if let Some(p) = s.pending.remove(&id) {
                events.push(FinanceEvent::Completed {
                    ticket: FinanceTicket {
                        generation: s.generation.clone(),
                        id,
                    },
                    result: p.completion.unwrap(),
                });
            }
        }
        if let Some(revision) = s.invalidation.take() {
            events.push(FinanceEvent::Invalidated {
                generation: s.generation.clone(),
                revision,
            });
        }
        events
    }
}
impl FinanceServiceEndpoint {
    pub fn is_retired(&self) -> bool {
        self.state.try_lock().is_ok_and(|mut s| {
            s.reap_abandoned();
            s.close_status().persistence_drained()
        })
    }
    pub fn try_recv(&self) -> Option<FinanceCommand> {
        let mut s = self.state.try_lock().ok()?;
        s.reap_abandoned();
        if s.closed {
            return None;
        }
        if s.close_requested && !s.revoke_sent && s.pending.is_empty() {
            let id = s.next.checked_add(1)?;
            let ticket = FinanceTicket {
                generation: s.generation.clone(),
                id,
            };
            let wire_id = format!("finance-{}-{}", s.namespace, id);
            let operation = FinanceOperation::Native(FinanceUiIntent::RevokeOwner);
            let bytes = serde_json::to_vec(&envelope(&ticket, &wire_id, &operation))
                .ok()?
                .len()
                + 4;
            // Owner revocation is cleanup, so it must remain admissible after
            // a transport fault has closed normal shared-budget admission.
            let reservation = s.budget.try_reserve_cleanup(bytes).ok()?;
            s.next = id;
            s.revoke_sent = true;
            s.revoke_id = Some(id);
            s.pending.insert(
                id,
                Pending {
                    reservation,
                    protection: None,
                    protection_active: false,
                    dispatched: false,
                    mutation: true,
                    cleanup: false,
                    completion: None,
                },
            );
            s.commands.push_back(FinanceCommand {
                wire_id,
                ticket,
                operation,
            });
        }
        let c = s.commands.pop_front()?;
        s.pending.get_mut(&c.ticket.id)?.dispatched = true;
        Some(c)
    }
    #[cfg(test)]
    pub fn complete(
        &self,
        ticket: FinanceTicket,
        result: Result<Value, FinanceServiceError>,
    ) -> Result<(), FinanceServiceError> {
        self.complete_framed(ticket, result, None)
    }
    /// Actor passes the exact validated wire size, including the frame prefix.
    pub fn complete_framed(
        &self,
        ticket: FinanceTicket,
        result: Result<Value, FinanceServiceError>,
        frame_bytes: Option<usize>,
    ) -> Result<(), FinanceServiceError> {
        // The actor can serialize a bounded receipt without holding the
        // mailbox lock needed by shutdown and protection transitions.
        let receipt_size = result.as_ref().ok().and_then(receipt_bytes);
        let mut s = self
            .state
            .lock()
            .map_err(|_| FinanceServiceError::Unknown)?;
        if ticket.generation != s.generation {
            return Err(FinanceServiceError::Stale);
        }
        let abandoned = s.consumers.strong_count() == 0 || s.close_requested;
        let p = s
            .pending
            .get(&ticket.id)
            .ok_or(FinanceServiceError::Stale)?;
        if !p.dispatched || p.completion.is_some() || p.protection_active {
            return Err(FinanceServiceError::Stale);
        }
        let oversized = match &result {
            Ok(_) => receipt_size.is_none(),
            Err(FinanceServiceError::Message(message)) => message.len() > 4000,
            _ => false,
        };
        let result = if oversized {
            Err(if p.mutation {
                FinanceServiceError::Unknown
            } else {
                FinanceServiceError::Rejected
            })
        } else {
            result
        };
        s.record_completion(ticket.id, &result);
        if abandoned {
            s.pending.remove(&ticket.id);
            if oversized {
                s.budget.close();
                return Err(FinanceServiceError::Unknown);
            }
            return Ok(());
        }
        let p = s
            .pending
            .get_mut(&ticket.id)
            .expect("validated pending Finance lifetime");
        p.protection.take();
        let retained_bytes = match &result {
            Ok(_) => receipt_size.expect("validated receipt size") + 4,
            Err(FinanceServiceError::Message(message)) => message.len() + 64,
            Err(_) => 64,
        };
        let bytes = frame_bytes.unwrap_or(retained_bytes).max(retained_bytes);
        if p.reservation.resize(bytes).is_err() {
            // Receipt could have applied. Preserve uncertainty and fence all lanes.
            p.reservation.resize(64).expect("shrinking reservation");
            p.completion = Some(Err(if p.mutation {
                FinanceServiceError::Unknown
            } else {
                FinanceServiceError::Rejected
            }));
            let error = p.completion.as_ref().expect("terminal result").clone();
            s.record_completion(ticket.id, &error);
            s.budget.close();
            return Err(FinanceServiceError::Unknown);
        }
        p.completion = Some(result);
        if oversized {
            s.budget.close();
            return Err(FinanceServiceError::Unknown);
        }
        Ok(())
    }
    pub fn protection_begin(
        &self,
        ticket: &FinanceTicket,
        bytes: usize,
    ) -> Result<(), FinanceServiceError> {
        let mut s = self
            .state
            .lock()
            .map_err(|_| FinanceServiceError::Unknown)?;
        if ticket.generation != s.generation || bytes > 8192 {
            return Err(FinanceServiceError::Rejected);
        }
        let p = s
            .pending
            .get_mut(&ticket.id)
            .ok_or(FinanceServiceError::Stale)?;
        if !p.dispatched || p.completion.is_some() || p.protection_active {
            return Err(FinanceServiceError::Rejected);
        }
        p.protection
            .as_mut()
            .ok_or(FinanceServiceError::Rejected)?
            .resize(8192)
            .map_err(|_| FinanceServiceError::Busy)?;
        p.protection_active = true;
        Ok(())
    }
    pub fn protection_end(&self, ticket: &FinanceTicket) -> Result<(), FinanceServiceError> {
        let mut s = self
            .state
            .lock()
            .map_err(|_| FinanceServiceError::Unknown)?;
        if ticket.generation != s.generation {
            return Err(FinanceServiceError::Stale);
        }
        let p = s
            .pending
            .get_mut(&ticket.id)
            .ok_or(FinanceServiceError::Stale)?;
        if !p.protection_active {
            return Err(FinanceServiceError::Rejected);
        }
        p.protection
            .as_mut()
            .ok_or(FinanceServiceError::Rejected)?
            .resize(8192)
            .map_err(|_| FinanceServiceError::Unknown)?;
        p.protection_active = false;
        Ok(())
    }
    pub fn invalidate(&self, revision: String) {
        if revision.is_empty() || revision.len() > 20 || !revision.bytes().all(|c| c.is_ascii_digit()) {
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
            // Transport loss is not a positive owner-revoke receipt, even if
            // polling later empties every terminal error from the mailbox.
            if !s.revoke_confirmed {
                s.close_failed = true;
                s.close_unknown = true;
            }
            s.closed = true;
            s.commands.clear();
            s.invalidation = None;
            let mut failed = false;
            let mut unknown = false;
            for p in s.pending.values_mut() {
                if p.completion.is_none() {
                    failed = true;
                    unknown |= p.dispatched && p.mutation;
                    p.protection.take();
                    p.protection_active = false;
                    p.reservation.resize(64).expect("shrinking reservation");
                    p.completion = Some(Err(if p.dispatched && p.mutation {
                        FinanceServiceError::Unknown
                    } else {
                        FinanceServiceError::Closed
                    }));
                }
            }
            s.close_failed |= failed;
            s.close_unknown |= unknown;
        }
    }
}
impl Drop for FinanceServiceEndpoint {
    fn drop(&mut self) {
        self.close();
    }
}

/// Exact inherited-pipe envelope; callers cannot supply a wire method or domain.
pub fn envelope(ticket: &FinanceTicket, wire_id: &str, operation: &FinanceOperation) -> Value {
    let (kind, mut value) = match operation {
        FinanceOperation::Native(FinanceUiIntent::PreparationBind { plan_sha256 }) => (
            "finance.native.request",
            serde_json::json!({"method":"preparationBind","params":{"planSha256":plan_sha256}}),
        ),
        FinanceOperation::Native(FinanceUiIntent::PrepareFixture { grant, plan_sha256 }) => (
            "finance.native.request",
            serde_json::json!({"method":"prepareFixture","params":{"grant":grant,"planSha256":plan_sha256}}),
        ),
        FinanceOperation::Native(FinanceUiIntent::PrepareFixtureV3 { plan_sha256, nonce }) => (
            "finance.native.request",
            serde_json::json!({"method":"prepareFixtureV3","params":{"planSha256":plan_sha256,"nonce":nonce}}),
        ),
        FinanceOperation::Request(request) => (
            "domain.request",
            serde_json::to_value(request).expect("typed Finance request"),
        ),
        FinanceOperation::Native(FinanceUiIntent::ConfirmQuestion(q)) => (
            "finance.native.request",
            serde_json::json!({"method":"confirmQuestion","params":q}),
        ),
        FinanceOperation::Native(FinanceUiIntent::RevokeOwner) => (
            "finance.native.request",
            serde_json::json!({"method":"revokeOwner","params":{}}),
        ),
        FinanceOperation::Native(FinanceUiIntent::PickCsv { .. }) => (
            "finance.native.request",
            serde_json::json!({"method":"pickCsv","params":{}}),
        ),
        FinanceOperation::Native(FinanceUiIntent::SecureSetup { .. }) => (
            "finance.native.request",
            serde_json::json!({"method":"secureSetup","params":{}}),
        ),
    };
    let fields = value.as_object_mut().expect("Finance operation");
    fields.insert("protocol".into(), 2.into());
    fields.insert("generation".into(), ticket.generation.clone().into());
    fields.insert("kind".into(), kind.into());
    fields.insert("domain".into(), "finance".into());
    fields.insert("requestId".into(), wire_id.into());
    value
}
#[cfg(test)]
mod tests {
    use super::*;
    use musebench_core::finance_protocol::{
        CommandRequest, FinanceCommand as Command, SummaryRequest,
    };
    fn read() -> FinanceRequest {
        FinanceRequest::Summary(SummaryRequest {
            month: "2026-11".into(),
            currency: "USD".into(),
            sample: None,
        })
    }
    #[test]
    fn bounded_completed_mailbox_and_stale_generation() {
        let (h, e) = channel("g".into());
        for _ in 0..31 {
            h.try_request(read()).unwrap();
            let c = e.try_recv().unwrap();
            e.complete(c.ticket, Ok(serde_json::json!({}))).unwrap();
        }
        assert!(matches!(
            h.try_request(read()),
            Err(FinanceServiceError::Busy)
        ));
        assert_eq!(h.poll().len(), 31);
        let t = h.try_request(read()).unwrap();
        let _ = e.try_recv();
        assert!(matches!(
            e.complete(
                FinanceTicket {
                    generation: "old".into(),
                    id: t.id
                },
                Ok(Value::Null)
            ),
            Err(FinanceServiceError::Stale)
        ));
    }
    #[test]
    fn dispatched_mutation_becomes_unknown_on_close() {
        let (h, e) = channel("g".into());
        h.try_request(FinanceRequest::Command(CommandRequest {
            revision: 0,
            command: Command::Forget,
        }))
        .unwrap();
        e.try_recv().unwrap();
        e.close();
        assert!(matches!(
            h.poll().as_slice(),
            [FinanceEvent::Completed {
                result: Err(FinanceServiceError::Unknown),
                ..
            }]
        ));
        assert!(matches!(
            h.try_request(read()),
            Err(FinanceServiceError::Closed)
        ));
    }
    #[test]
    fn owner_revoke_runs_after_normal_budget_admission_closes() {
        let budget = SharedBudget::new();
        let (handle, endpoint) = channel_with_budget("closed-budget".into(), budget.clone());
        budget.close();
        assert!(handle.try_request(read()).is_err());
        handle.close();
        let revoke = endpoint.try_recv().expect("cleanup admission survives budget close");
        assert!(matches!(revoke.operation, FinanceOperation::Native(FinanceUiIntent::RevokeOwner)));
        endpoint.complete(revoke.ticket, Ok(serde_json::json!({"revoked":true}))).unwrap();
        assert!(endpoint.is_retired());
        assert_eq!(budget.snapshot(), (0, 0));
    }

    #[test]
    fn owner_revoke_waits_for_budget_capacity_after_close() {
        let budget = SharedBudget::new();
        let held = budget.try_reserve(crate::shared_budget::MAX_RETAINED_BYTES).unwrap();
        let (handle, endpoint) = channel_with_budget("full-closed-budget".into(), budget.clone());
        budget.close();
        handle.close();
        assert!(endpoint.try_recv().is_none());
        assert!(!endpoint.is_retired());
        drop(held);
        let revoke = endpoint.try_recv().expect("cleanup retries after capacity returns");
        assert!(matches!(revoke.operation, FinanceOperation::Native(FinanceUiIntent::RevokeOwner)));
        endpoint.complete(revoke.ticket, Ok(serde_json::json!({"revoked":true}))).unwrap();
        assert!(endpoint.is_retired());
        assert!(endpoint.try_recv().is_none());
        assert_eq!(budget.snapshot(), (0, 0));
    }

    #[test]
    fn native_close_never_retires_failed_or_malformed_revoke() {
        for result in [
            Err(FinanceServiceError::Unknown),
            Err(FinanceServiceError::Unavailable),
            Ok(serde_json::json!({"revoked":false})),
            Ok(serde_json::json!({"revoked":true,"extra":true})),
        ] {
            let (h, e) = channel("g".into());
            h.close();
            let revoke = e.try_recv().unwrap();
            e.complete(revoke.ticket, result).unwrap();
            h.poll();
            assert!(
                !e.is_retired(),
                "empty mailbox is not confirmed native owner revocation"
            );
        }
    }
    #[test]
    fn native_close_preserves_consumed_unknown_mutation() {
        let (h, e) = channel("g".into());
        h.try_request(FinanceRequest::Command(CommandRequest {
            revision: 0,
            command: Command::Forget,
        }))
        .unwrap();
        let command = e.try_recv().unwrap();
        e.complete(command.ticket, Err(FinanceServiceError::Unknown))
            .unwrap();
        h.poll();
        h.close();
        let revoke = e.try_recv().unwrap();
        e.complete(revoke.ticket, Ok(serde_json::json!({"revoked":true})))
            .unwrap();
        assert!(
            !e.is_retired(),
            "consuming an unknown mutation must not turn it into a clean close"
        );
    }
    #[test]
    fn native_close_snapshot_and_begin_never_wait_for_a_busy_actor_mutex() {
        let (h, _e) = channel("g".into());
        let held = h.state.lock().unwrap();
        assert!(!h.try_begin_close());
        assert!(h.close_status().is_none());
        drop(held);
        assert!(h.try_begin_close());
        assert!(h.close_status().unwrap().requested);
    }
    #[test]
    fn protection_end_rejects_stale_generation() {
        let (h, e) = channel("current".into());
        h.try_request(read()).unwrap();
        let command = e.try_recv().unwrap();
        e.protection_begin(&command.ticket, 64).unwrap();
        let mut stale = command.ticket.clone();
        stale.generation = "old".into();
        assert_eq!(e.protection_end(&stale), Err(FinanceServiceError::Stale));
        assert_eq!(e.complete(command.ticket.clone(), Ok(Value::Null)), Err(FinanceServiceError::Stale));
        e.protection_end(&command.ticket).unwrap();
        e.complete(command.ticket, Ok(Value::Null)).unwrap();
    }
    #[test]
    fn native_close_protection_permit_outlives_close_until_real_parent_completion() {
        let (h, e) = channel("g".into());
        h.try_request(read()).unwrap();
        let command = e.try_recv().unwrap();
        e.protection_begin(&command.ticket, 64).unwrap();
        assert!(h.try_begin_close());
        assert_eq!(h.close_status().unwrap().outstanding, 1);
        assert!(e.try_recv().is_none());
        assert_eq!(
            e.complete(command.ticket.clone(), Ok(serde_json::json!({}))),
            Err(FinanceServiceError::Stale)
        );
        e.protection_end(&command.ticket).unwrap();
        assert_eq!(h.close_status().unwrap().outstanding, 1);
        e.complete(command.ticket, Ok(serde_json::json!({})))
            .unwrap();
        let revoke = e.try_recv().unwrap();
        let mut stale = revoke.ticket.clone();
        stale.generation = "old".into();
        assert_eq!(
            e.complete(stale, Ok(serde_json::json!({"revoked":true}))),
            Err(FinanceServiceError::Stale)
        );
        assert!(!h.close_status().unwrap().persistence_drained());
        e.complete(revoke.ticket, Ok(serde_json::json!({"revoked":true})))
            .unwrap();
        assert!(h.close_status().unwrap().persistence_drained());
    }
}
/// Transport receipt shape validation; source modules own financial rules.
pub fn valid_result(
    method: &str,
    params: &Value,
    value: &Value,
    generation: &str,
    owner: &str,
) -> bool {
    fn keys(v: &Value, ks: &[&str]) -> bool {
        v.as_object()
            .is_some_and(|o| o.len() == ks.len() && ks.iter().all(|k| o.contains_key(*k)))
    }
    fn revision(v: &Value) -> bool {
        v.as_u64().is_some_and(|n| n <= 9_007_199_254_740_991)
    }
    fn text(v: &Value, max: usize) -> bool {
        v.as_str().is_some_and(|s| s.encode_utf16().count() <= max)
    }
    fn optional_text(v: &Value, max: usize) -> bool {
        v.is_null() || text(v, max)
    }
    fn item(v: &Value) -> bool {
        keys(v, &["id", "source", "institution", "status", "lastSync"])
            && text(&v["id"], 250)
            && text(&v["source"], 30)
            && text(&v["institution"], 180)
            && text(&v["status"], 100)
            && optional_text(&v["lastSync"], 100)
    }
    fn account(v: &Value) -> bool {
        keys(
            v,
            &[
                "id",
                "itemId",
                "name",
                "mask",
                "type",
                "currency",
                "balanceMinor",
                "balanceAt",
            ],
        ) && text(&v["id"], 510)
            && text(&v["itemId"], 250)
            && text(&v["name"], 180)
            && text(&v["mask"], 30)
            && text(&v["type"], 80)
            && v["currency"]
                .as_str()
                .is_some_and(|s| s.len() == 3 && s.bytes().all(|b| b.is_ascii_uppercase()))
            && (v["balanceMinor"].is_null()
                || v["balanceMinor"]
                    .as_i64()
                    .is_some_and(|n| n.unsigned_abs() <= 100_000_000_000))
            && optional_text(&v["balanceAt"], 100)
    }
    fn state(v: &Value) -> bool {
        revision(&v["revision"])
            && v["configured"].is_boolean()
            && v["protectedStorage"].is_boolean()
            && v["busy"].is_boolean()
            && (v["environment"].is_null()
                || matches!(v["environment"].as_str(), Some("sandbox" | "production")))
            && (v["link"].is_null()
                || (keys(&v["link"], &["expiresAt", "reconnect", "uncertain"])
                    && text(&v["link"]["expiresAt"], 100)
                    && v["link"]["reconnect"].is_boolean()
                    && v["link"]["uncertain"].is_boolean()))
            && (v["error"].is_null() || text(&v["error"], 4000))
            && v["items"]
                .as_array()
                .is_some_and(|a| a.len() <= 16 && a.iter().all(item))
            && v["accounts"]
                .as_array()
                .is_some_and(|a| a.len() <= 100 && a.iter().all(account))
            && v["budgets"].as_object().is_some_and(|o| {
                o.len() <= 100
                    && o.values()
                        .all(|v| v.as_u64().is_some_and(|n| n <= 1_000_000_000_000))
            })
    }
    const STATE: &[&str] = &[
        "revision",
        "configured",
        "environment",
        "protectedStorage",
        "busy",
        "link",
        "items",
        "accounts",
        "budgets",
        "error",
    ];
    match method {
        "preparationBind" => {
            keys(params, &["planSha256"])
                && keys(value, &["revision", "preparation", "planSha256"])
                && value["revision"] == 0
                && value["preparation"] == true
                && value["planSha256"] == params["planSha256"]
                && params["planSha256"].as_str().is_some_and(|s| {
                    s.len() == 64
                        && s.bytes()
                            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
                })
        }
        "prepareFixtureV3" => {
            keys(params, &["planSha256", "nonce"])
                && keys(value, &["status", "receipt", "runtimeAuthority"])
                && value["status"] == "local-owner-closed-awaiting-parent"
                && value["runtimeAuthority"] == false
                && keys(&value["receipt"], &["schemaVersion", "scope", "binding", "attemptId", "phase", "nonce", "kind", "identity", "bytes", "sha256"])
                && value["receipt"]["schemaVersion"] == 3
                && value["receipt"]["scope"] == "continuation-v3-file-receipt"
                && value["receipt"]["phase"] == "finance"
                && value["receipt"]["kind"] == "finance-reopened"
                && value["receipt"]["nonce"] == params["nonce"]
                && value["receipt"]["binding"]["target"] == "native"
                && value["receipt"]["binding"]["planSha256"] == params["planSha256"]
                && value["receipt"]["bytes"].as_u64().is_some_and(|n| n <= 16 * 1024 * 1024)
                && serde_json::to_vec(value).is_ok_and(|bytes| bytes.len() <= 8192)
        }
        "prepareFixture" => {
            let hash = |v: &Value| {
                v.as_str().is_some_and(|s| {
                    s.len() == 64
                        && s.bytes()
                            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
                })
            };
            keys(params, &["grant", "planSha256"])
                && params["grant"].as_str().is_some_and(|s| {
                    !s.is_empty()
                        && s.len() <= 128
                        && s.bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
                })
                && keys(
                    value,
                    &["schemaVersion", "planSha256", "target", "owner", "observed"],
                )
                && value["schemaVersion"] == 1
                && value["target"] == "native"
                && hash(&params["planSha256"])
                && value["planSha256"] == params["planSha256"]
                && keys(&value["owner"], &["name", "status"])
                && value["owner"]["name"] == "finance-preparer"
                && value["owner"]["status"] == "closed"
                && keys(
                    &value["observed"],
                    &[
                        "count",
                        "rowsSha256",
                        "currency",
                        "summary",
                        "budgets",
                        "revision",
                    ],
                )
                && value["observed"]["count"] == 10000
                && hash(&value["observed"]["rowsSha256"])
                && value["observed"]["currency"] == "USD"
                && revision(&value["observed"]["revision"])
                && value["observed"]["revision"]
                    .as_u64()
                    .is_some_and(|r| r > 0)
                && value["observed"]["summary"].is_object()
                && value["observed"]["budgets"].is_object()
                && serde_json::to_vec(value).is_ok_and(|bytes| bytes.len() <= 64 * 1024)
        }
        "confirmQuestion" => {
            use sha2::{Digest, Sha256};
            let Ok(c) = serde_json::from_value::<musebench_core::finance_protocol::FinanceConsent>(
                value.clone(),
            ) else {
                return false;
            };
            c.generation == generation
                && c.owner_id == owner
                && !c.id.is_empty()
                && c.id.len() <= 256
                && c.summary_revision == params["revision"].as_u64().unwrap_or(u64::MAX)
                && Some(c.month.as_str()) == params["month"].as_str()
                && Some(c.currency.as_str()) == params["currency"].as_str()
                && params["question"].as_str().is_some_and(|q| {
                    c.question_hash == format!("{:x}", Sha256::digest(q.trim().as_bytes()))
                })
        }
        "revokeOwner" => keys(value, &["revoked"]) && value["revoked"] == true,
        "finance.question.submit" => {
            keys(value, &["answer", "sample"])
                && text(&value["answer"], 100_000)
                && value["sample"].as_bool() == Some(params["mode"] == "sample")
        }
        "finance.command" => match params["command"]["type"].as_str() {
            Some("stopQuestion") => {
                keys(value, &["revision", "stopped"])
                    && revision(&value["revision"])
                    && value["stopped"].is_boolean()
            }
            Some("importPreview") => {
                keys(value, &["revision", "preview"])
                    && revision(&value["revision"])
                    && value["preview"]["id"]
                        .as_str()
                        .is_some_and(|s| !s.is_empty() && s.len() <= 256)
            }
            _ => {
                keys(value, STATE)
                    && state(value)
                    && value["revision"].as_u64() >= params["revision"].as_u64()
            }
        },
        "finance.summary.read" => {
            let mut ks = STATE.to_vec();
            ks.extend(["sample", "currencyDigits", "summary"]);
            keys(value, &ks)
                && state(value)
                && value["sample"].as_bool() == Some(params["sample"].as_bool().unwrap_or(false))
                && value["currencyDigits"].as_u64().is_some_and(|n| n <= 6)
                && value["summary"]["month"] == params["month"]
                && value["summary"]["currency"] == params["currency"]
        }
        "finance.transactions.read" => {
            keys(value, &["revision", "rows", "nextCursor", "total"])
                && revision(&value["revision"])
                && value["revision"] == params["revision"]
                && value["rows"].as_array().is_some_and(|a| a.len() <= 100)
                && value["total"].as_u64().is_some_and(|n| n <= 25_000)
                && (value["nextCursor"].is_null()
                    || value["nextCursor"]
                        .as_str()
                        .is_some_and(|s| !s.is_empty() && s.len() <= 256))
        }
        _ => false,
    }
}
#[cfg(test)]
mod preparation_contract_tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn private_preparation_receipts_are_plan_bound_and_do_not_loosen_ordinary_finance() {
        let params = json!({"planSha256":"a".repeat(64)});
        let binding = json!({"revision":0,"preparation":true,"planSha256":"a".repeat(64)});
        assert!(valid_result(
            "preparationBind",
            &params,
            &binding,
            "g",
            "native-finance-1"
        ));
        assert!(!valid_result(
            "finance.summary.read",
            &json!({"month":"2026-11","currency":"USD"}),
            &binding,
            "g",
            "native-finance-1"
        ));
        let receipt = json!({"schemaVersion":1,"planSha256":"a".repeat(64),"target":"native","owner":{"name":"finance-preparer","status":"closed"},"observed":{"count":10000,"rowsSha256":"b".repeat(64),"currency":"USD","summary":{},"budgets":{},"revision":2}});
        let preparation_params = json!({"grant":"opaque-grant","planSha256":"a".repeat(64)});
        assert!(valid_result(
            "prepareFixture",
            &preparation_params,
            &receipt,
            "g",
            "native-finance-1"
        ));
        assert!(!valid_result(
            "finance.command",
            &json!({"revision":0,"command":{"type":"importPreview"}}),
            &receipt,
            "g",
            "native-finance-1"
        ));
        for field in ["plan", "owner", "count", "extra"] {
            let mut changed = receipt.clone();
            match field {
                "plan" => changed["planSha256"] = json!("c".repeat(64)),
                "owner" => changed["owner"]["status"] = json!("open"),
                "count" => changed["observed"]["count"] = json!(9999),
                _ => changed["unexpected"] = json!(true),
            }
            assert!(!valid_result(
                "prepareFixture",
                &preparation_params,
                &changed,
                "g",
                "native-finance-1"
            ));
        }
    }
    #[test]
    fn malformed_private_preparation_admission_never_reaches_the_host() {
        let (handle, endpoint) = channel("g".into());
        assert!(matches!(
            handle.try_native(FinanceUiIntent::PreparationBind {
                plan_sha256: "bad".into()
            }),
            Err(FinanceServiceError::Rejected)
        ));
        assert!(matches!(
            handle.try_native(FinanceUiIntent::PrepareFixture {
                plan_sha256: "a".repeat(64),
                grant: String::new()
            }),
            Err(FinanceServiceError::Rejected)
        ));
        assert!(endpoint.try_recv().is_none());
    }
}
#[cfg(test)]
mod nonblocking_retirement_tests {
    use super::*;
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
        assert!(
            endpoint.try_recv().is_some(),
            "abandonment must request native revoke"
        );
    }
    #[test]
    fn last_handle_keeps_dispatched_protection_until_receipt_and_revoke() {
        let budget = SharedBudget::new();
        let (handle, endpoint) = channel_with_budget("pending".into(), budget.clone());
        handle
            .try_request(FinanceRequest::Summary(
                musebench_core::finance_protocol::SummaryRequest {
                    month: "2026-11".into(),
                    currency: "USD".into(),
                    sample: None,
                },
            ))
            .unwrap();
        let command = endpoint.try_recv().unwrap();
        assert_eq!(budget.snapshot().0, 2);
        drop(handle);
        assert!(!endpoint.is_retired());
        endpoint
            .complete(command.ticket, Ok(serde_json::json!({})))
            .unwrap();
        let revoke = endpoint.try_recv().unwrap();
        assert_eq!(budget.snapshot().0, 1);
        endpoint
            .complete(revoke.ticket, Ok(serde_json::json!({"revoked":true})))
            .unwrap();
        assert!(endpoint.is_retired());
        assert_eq!(budget.snapshot(), (0, 0));
    }
    #[test]
    fn contended_last_drop_preserves_dispatched_protection_and_native_revoke() {
        let budget = SharedBudget::new();
        let (handle, endpoint) = channel_with_budget("contended".into(), budget.clone());
        let read = || {
            FinanceRequest::Summary(musebench_core::finance_protocol::SummaryRequest {
                month: "2026-11".into(),
                currency: "USD".into(),
                sample: None,
            })
        };
        handle.try_request(read()).unwrap();
        let completed = endpoint.try_recv().unwrap();
        endpoint
            .complete(completed.ticket, Ok(serde_json::json!({})))
            .unwrap();
        handle.try_request(read()).unwrap();
        let dispatched = endpoint.try_recv().unwrap();
        handle.try_request(read()).unwrap();
        let retained = budget.snapshot();
        assert_eq!(retained.0, 5);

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
            "held mailbox retains every byte"
        );
        drop(guard);
        dropper.join().unwrap();
        pruner.join().unwrap();
        assert_eq!(dropped, Ok(()));
        assert_eq!(pruned, Ok(false));
        assert!(!endpoint.is_retired());
        assert_eq!(
            budget.snapshot().0,
            2,
            "dispatched parent and protection stay owned"
        );
        endpoint
            .complete(dispatched.ticket, Ok(serde_json::json!({})))
            .unwrap();
        let revoke = endpoint.try_recv().unwrap();
        assert_eq!(budget.snapshot().0, 1, "native revoke owns its own permit");
        endpoint
            .complete(revoke.ticket, Ok(serde_json::json!({"revoked":true})))
            .unwrap();
        assert!(endpoint.is_retired());
        assert_eq!(budget.snapshot(), (0, 0));
    }
    #[test]
    fn retirement_inspection_does_not_wait_for_finance_mutex() {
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
            "busy lifetime evidence cannot block or authorize pruning"
        );
    }
}
#[cfg(test)]
mod unicode_tests {
    use super::*;
    #[test]
    fn source_receipts_preserve_valid_unicode_account_and_institution_names() {
        let value = serde_json::json!({"revision":1,"configured":false,"environment":null,"protectedStorage":true,"busy":false,"link":null,"error":null,"budgets":{},"items":[{"id":"synthetic","source":"csv","institution":"\u{9280}".repeat(180),"status":"imported","lastSync":null}],"accounts":[{"id":"synthetic-account","itemId":"synthetic","name":"\u{9280}".repeat(180),"mask":"","type":"imported","currency":"USD","balanceMinor":null,"balanceAt":null}]});
        assert!(valid_result(
            "finance.command",
            &serde_json::json!({"revision":0,"command":{"type":"budget"}}),
            &value,
            "g",
            "native-finance-1"
        ));
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn finance_receipt_count_respects_inline_limit() {
    let small = serde_json::json!({"message": "\u{e9}"});
    assert_eq!(receipt_bytes(&small), Some(serde_json::to_vec(&small).unwrap().len()));
    assert_eq!(receipt_bytes(&Value::String("a".repeat(FINANCE_INLINE_BYTES - 2))), Some(FINANCE_INLINE_BYTES));
    assert_eq!(receipt_bytes(&Value::String("a".repeat(FINANCE_INLINE_BYTES - 1))), None);
    assert_eq!(receipt_bytes(&Value::String("\n".repeat(FINANCE_INLINE_BYTES))), None);
}
