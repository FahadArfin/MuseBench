//! Typed Code lane for the single protocol-2 host. The parent transport owns
//! the process, global byte/count budget, decoder, and other domain routing.
#[path = "code_response_binding.rs"]
mod response_binding;
use crate::HostError;
use musebench_core::code_protocol::*;
use musebench_core::protocol::{Revision, MAX_IN_FLIGHT, MAX_QUEUE_BYTES};
use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CodeAccounting {
    pub pending_requests: usize,
    pub retained_responses: usize,
    pub pending_bytes: usize,
    pub retained_bytes: usize,
}
impl CodeAccounting {
    pub fn total_bytes(self) -> usize {
        self.pending_bytes + self.retained_bytes
    }
    pub fn total_reservations(self) -> usize {
        self.pending_requests + self.retained_responses
    }
}
#[derive(Debug, Clone)]
pub struct CodeReservation {
    pub request: CodeRequest,
    pub encoded_bytes: usize,
}
struct Pending {
    minimum_revision: Revision,
    request: CodeRequest,
    bytes: usize,
    dispatched: bool,
}
struct Completed {
    response: Result<CodeResponse, HostError>,
    bytes: usize,
}

pub struct CodeSession {
    generation: String,
    next_id: u64,
    seen: BTreeSet<String>,
    pending: BTreeMap<String, Pending>,
    completed: BTreeMap<String, Completed>,
    invalidation: Option<CodeInvalidation>,
    last_revision: Revision,
    disconnected: bool,
}
impl CodeSession {
    pub fn new(generation: String) -> Result<Self, HostError> {
        if !musebench_core::protocol::valid_identifier(&generation) {
            return Err(HostError::Rejected);
        }
        Ok(Self {
            generation,
            next_id: 0,
            seen: BTreeSet::new(),
            pending: BTreeMap::new(),
            completed: BTreeMap::new(),
            invalidation: None,
            last_revision: Revision(0),
            disconnected: false,
        })
    }
    pub fn generation(&self) -> &str {
        &self.generation
    }
    pub fn accounting(&self) -> CodeAccounting {
        CodeAccounting {
            pending_requests: self.pending.len(),
            retained_responses: self.completed.len(),
            pending_bytes: self.pending.values().map(|p| p.bytes).sum(),
            retained_bytes: self.completed.values().map(|r| r.bytes).sum(),
        }
    }
    pub fn next_request(&mut self, operation: CodeOperation) -> Result<CodeRequest, HostError> {
        self.next_id = self.next_id.checked_add(1).ok_or(HostError::Rejected)?;
        CodeRequest::new(
            self.generation.clone(),
            format!("code-{}", self.next_id),
            operation,
        )
        .map_err(|_| HostError::Rejected)
    }
    /// Reserve before dispatch. Parent adds this lane's accounting delta to its
    /// single global budget. On global rejection, cancel_before_dispatch releases it.
    pub fn enqueue(&mut self, request: CodeRequest) -> Result<CodeReservation, HostError> {
        request.validate().map_err(|_| HostError::Rejected)?;
        if self.disconnected {
            return Err(HostError::Disconnected);
        }
        if request.generation != self.generation
            || self.seen.contains(&request.request_id)
            || self.seen.len() >= 100_000
        {
            return Err(HostError::Rejected);
        }
        let bytes = crate::SensitiveBytes(crate::encode_frame(&request)?)
            .0
            .len();
        let accounting = self.accounting();
        if accounting.total_reservations() >= MAX_IN_FLIGHT
            || accounting
                .total_bytes()
                .checked_add(bytes)
                .is_none_or(|n| n > MAX_QUEUE_BYTES)
        {
            return Err(HostError::Rejected);
        }
        self.seen.insert(request.request_id.clone());
        self.pending.insert(
            request.request_id.clone(),
            Pending {
                minimum_revision: self.last_revision,
                request: request.clone(),
                bytes,
                dispatched: false,
            },
        );
        Ok(CodeReservation {
            request,
            encoded_bytes: bytes,
        })
    }
    pub fn cancel_before_dispatch(&mut self, id: &str) -> Result<(), HostError> {
        if self.pending.get(id).is_none_or(|p| p.dispatched) {
            return Err(HostError::Rejected);
        }
        self.pending.remove(id);
        Ok(())
    }
    /// Mark before attempting a transport write; an interrupted/partial write is
    /// already an unknown mutation, never a reason to replay.
    pub fn mark_dispatched(&mut self, id: &str) -> Result<(), HostError> {
        let p = self.pending.get_mut(id).ok_or(HostError::Rejected)?;
        if p.dispatched {
            return Err(HostError::Rejected);
        }
        p.dispatched = true;
        Ok(())
    }
    /// Bounded, content-free diagnostic for a fixture response rejection.
    pub fn response_rejection_stage(&self, response: &CodeResponse) -> &'static str {
        let Some(pending) = self.pending.get(&response.request_id) else { return "missing-pending"; };
        if !pending.dispatched { return "not-dispatched"; }
        if response.protocol != 2 || response.kind != "response" || response.generation != self.generation { return "envelope"; }
        if response.method != pending.request.operation.method() || response.result.as_ref().is_some_and(|r| r.method() != response.method) { return "method"; }
        if response.result.is_some() == response.error.is_some() { return "result-shape"; }
        if !response_binding::matches(&pending.request, response, pending.minimum_revision) { return "request-binding"; }
        "mutation-or-capacity"
    }
    pub fn accept(&mut self, response: CodeResponse) -> Result<(), HostError> {
        let valid = self
            .pending
            .get(&response.request_id)
            .is_some_and(|pending| {
                pending.dispatched
                    && response.protocol == 2
                    && response.kind == "response"
                    && response.generation == self.generation
                    && response.method == pending.request.operation.method()
                    && response
                        .result
                        .as_ref()
                        .is_none_or(|r| r.method() == response.method)
                    && response.result.is_some() != response.error.is_some()
                    && response_binding::matches(&pending.request,&response,pending.minimum_revision)
                && response.result.as_ref().is_none_or(|result| {
                    let Some(musebench_core::code_protocol::CodeMutationIdentity {operation_id:id,method,target,outcome,has_value,has_error})=result.mutation_identity() else {return !pending.request.operation.method().is_mutation();};
                    if id!=pending.request.request_id || method!=pending.request.operation.method() || match outcome {CodeOutcome::Applied=>!has_value||has_error,CodeOutcome::Rejected|CodeOutcome::Unknown=>has_value||!has_error} {return false;}
                    let Ok(operation)=serde_json::to_value(&pending.request.operation) else{return false;};let params=&operation["params"];
                    let expected=params.get("target").or_else(||params.get("owner")).cloned().unwrap_or_else(||params.get("projectId").map_or(serde_json::Value::Null,|project|serde_json::json!({"projectId":project,"taskId":params.get("taskId").unwrap_or(&serde_json::Value::Null)})));
                    serde_json::to_value(target).is_ok_and(|actual|actual==expected)
                })
            });
        if !valid {
            self.disconnect();
            return Err(HostError::Rejected);
        }
        let bytes = crate::serialized_len(&response)? + 4;
        let reserved = self
            .pending
            .get(&response.request_id)
            .map_or(0, |p| p.bytes);
        if self
            .accounting()
            .total_bytes()
            .saturating_sub(reserved)
            .saturating_add(bytes)
            > MAX_QUEUE_BYTES
        {
            self.disconnect();
            return Err(HostError::Rejected);
        }
        let id = response.request_id.clone();
        self.pending.remove(&id);
        self.completed.insert(
            id,
            Completed {
                response: Ok(response),
                bytes,
            },
        );
        Ok(())
    }
    pub fn accept_invalidation(&mut self, event: CodeInvalidation) -> Result<(), HostError> {
        if event.revision < self.last_revision
            || event.changed_task_ids.len() > 100
            || event
                .changed_task_ids
                .iter()
                .any(|id| !musebench_core::protocol::valid_identifier(id))
        {
            self.disconnect();
            return Err(HostError::Rejected);
        }
        self.last_revision = event.revision;
        self.invalidation = Some(CodeInvalidation {
            resync: event.resync || self.invalidation.is_some(),
            ..event
        });
        Ok(())
    }
    pub fn take_response(&mut self, id: &str) -> Option<Result<CodeResponse, HostError>> {
        self.completed.remove(id).map(|c| c.response)
    }
    pub fn take_invalidation(&mut self) -> Option<CodeInvalidation> {
        self.invalidation.take()
    }
    pub fn disconnect(&mut self) {
        self.disconnected = true;
        for (id, p) in std::mem::take(&mut self.pending) {
            let error = if p.dispatched && p.request.operation.method().is_mutation() {
                HostError::UnknownOutcome
            } else {
                HostError::Disconnected
            };
            self.completed.insert(
                id,
                Completed {
                    response: Err(error),
                    bytes: 0,
                },
            );
        }
    }
    pub fn is_disconnected(&self) -> bool {
        self.disconnected
    }
}

pub enum CodeTransportEvent {
    Response(Box<CodeResponse>),
    Invalidation(CodeInvalidation),
    OtherDomainHandled,
}
/// Internal integration seam, never a wire endpoint. The implementation validates
/// and pumps the other closed domains while maintaining one process/global budget.
pub trait CodeTransport {
    fn generation(&self) -> &str;
    fn write_code(&mut self, request: &CodeRequest) -> Result<(), HostError>;
    fn read_code_event(
        &mut self,
        timeout: Duration,
    ) -> Result<Option<CodeTransportEvent>, HostError>;
    fn abort_owned(&mut self) -> Result<(), HostError>;
    fn cleanup_confirmed(&self) -> bool;
}
// A rejected handshake is safe to report as rejected only after the owned
// transport confirms cleanup. Otherwise callers must retain the unknown outcome.
fn reject_handshake(transport: &mut impl CodeTransport) -> HostError {
    let cleanup = transport.abort_owned();
    if cleanup.is_ok() && transport.cleanup_confirmed() {
        HostError::Rejected
    } else {
        HostError::UnknownOutcome
    }
}

pub struct CodeClient<T: CodeTransport> {
    transport: T,
    session: CodeSession,
    timeout: Duration,
}
impl<T: CodeTransport> CodeClient<T> {
    pub fn connect(transport: T, timeout: Duration) -> Result<Self, HostError> {
        if timeout.is_zero() || timeout > Duration::from_secs(60) {
            return Err(HostError::Rejected);
        }
        let session = CodeSession::new(transport.generation().to_owned())?;
        let mut client = Self {
            transport,
            session,
            timeout,
        };
        let request = client
            .session
            .next_request(CodeOperation::Hello(HelloParams {
                capabilities: vec![HelloParamsCapabilitiesItem::CodeFixtureV1],
            }))?;
        let response = client.request(request)?;
        match response.result {
            Some(CodeResult::Hello(CodeData::Inline(hello)))
                if hello.protocol == 2
                    && hello.generation == client.session.generation
                    && hello.capabilities.fixture
                    && !hello.capabilities.real_providers => {}
            _ => {
                return Err(reject_handshake(&mut client.transport));
            }
        }
        Ok(client)
    }
    pub fn session(&self) -> &CodeSession {
        &self.session
    }
    pub fn next_request(&mut self, operation: CodeOperation) -> Result<CodeRequest, HostError> {
        self.session.next_request(operation)
    }
    pub fn begin_request(&mut self, request: CodeRequest) -> Result<String, HostError> {
        let reservation = self.session.enqueue(request)?;
        let id = reservation.request.request_id.clone();
        self.session.mark_dispatched(&id)?;
        if self.transport.write_code(&reservation.request).is_err() {
            self.session.disconnect();
            let _ = self.transport.abort_owned();
        }
        Ok(id)
    }
    pub fn request(&mut self, request: CodeRequest) -> Result<CodeResponse, HostError> {
        let id = self.begin_request(request)?;
        self.receive(&id)
    }
    pub fn receive(&mut self, id: &str) -> Result<CodeResponse, HostError> {
        if !self.session.pending.contains_key(id) && !self.session.completed.contains_key(id) {
            return Err(HostError::Rejected);
        }
        let deadline = Instant::now() + self.timeout;
        loop {
            if let Some(result) = self.session.take_response(id) {
                return result;
            }
            if Instant::now() >= deadline {
                self.session.disconnect();
                let _ = self.transport.abort_owned();
                return self
                    .session
                    .take_response(id)
                    .unwrap_or(Err(HostError::Disconnected));
            }
            let event = self
                .transport
                .read_code_event(deadline.saturating_duration_since(Instant::now()));
            let accepted = match event {
                Ok(Some(CodeTransportEvent::Response(response))) => self.session.accept(*response),
                Ok(Some(CodeTransportEvent::Invalidation(event))) => {
                    self.session.accept_invalidation(event)
                }
                Ok(Some(CodeTransportEvent::OtherDomainHandled)) | Ok(None) => Ok(()),
                Err(error) => Err(error),
            };
            if accepted.is_err() {
                self.session.disconnect();
                let _ = self.transport.abort_owned();
            }
            if self.session.is_disconnected() && !self.session.completed.contains_key(id) {
                return Err(HostError::Disconnected);
            }
        }
    }
    pub fn take_invalidation(&mut self) -> Option<CodeInvalidation> {
        self.session.take_invalidation()
    }
    pub fn cleanup_confirmed(&self) -> bool {
        self.transport.cleanup_confirmed()
    }
    pub fn abort_owned(&mut self) -> Result<(), HostError> {
        self.session.disconnect();
        self.transport.abort_owned()
    }
    pub fn into_transport(self) -> T {
        self.transport
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn request(id: &str, method: &str, params: serde_json::Value) -> CodeRequest {
        serde_json::from_value(serde_json::json!({"protocol":2,"generation":"fixture","kind":"request","requestId":id,"method":method,"params":params})).unwrap()
    }
    #[test]
    fn invalidation_cannot_replace_a_retained_receipt() {
        let mut s = CodeSession::new("fixture".into()).unwrap();
        let r = request("one", "state.ack", serde_json::json!({"revision":"0"}));
        s.enqueue(r).unwrap();
        s.mark_dispatched("one").unwrap();
        let response:CodeResponse=serde_json::from_value(serde_json::json!({"protocol":2,"generation":"fixture","kind":"response","requestId":"one","method":"state.ack","result":{"acknowledgedRevision":"0"}})).unwrap();
        s.accept(response).unwrap();
        s.accept_invalidation(CodeInvalidation {
            revision: Revision(1),
            changed_task_ids: vec![],
            resync: false,
        })
        .unwrap();
        s.accept_invalidation(CodeInvalidation {
            revision: Revision(2),
            changed_task_ids: vec![],
            resync: false,
        })
        .unwrap();
        assert_eq!(s.accounting().retained_responses, 1);
        assert!(s.accounting().retained_bytes > 0);
        assert!(s.take_invalidation().unwrap().resync);
        assert!(s.take_response("one").unwrap().is_ok());
        assert_eq!(s.accounting().total_bytes(), 0);
    }
    #[test]
    fn disconnect_marks_only_dispatched_mutations_unknown() {
        let mut s = CodeSession::new("fixture".into()).unwrap();
        let params = serde_json::json!({"target":{"projectId":"p","taskId":"t"},"expected":{"selection":"opaque"},"text":"Memory"});
        s.enqueue(request("mutation", "code.memories.set", params.clone()))
            .unwrap();
        s.mark_dispatched("mutation").unwrap();
        s.enqueue(request("unwritten", "code.memories.set", params))
            .unwrap();
        s.enqueue(request("read", "code.snapshot", serde_json::json!({})))
            .unwrap();
        s.mark_dispatched("read").unwrap();
        s.disconnect();
        assert_eq!(
            s.take_response("mutation").unwrap().unwrap_err(),
            HostError::UnknownOutcome
        );
        assert_eq!(
            s.take_response("unwritten").unwrap().unwrap_err(),
            HostError::Disconnected
        );
        assert_eq!(
            s.take_response("read").unwrap().unwrap_err(),
            HostError::Disconnected
        );
    }
    #[test]
    fn shared_budget_tracks_completed_unconsumed_reservations() {
        let mut s = CodeSession::new("fixture".into()).unwrap();
        for i in 0..32 {
            s.enqueue(request(
                &format!("r{i}"),
                "code.snapshot",
                serde_json::json!({}),
            ))
            .unwrap();
        }
        assert!(s
            .enqueue(request("overflow", "code.snapshot", serde_json::json!({})))
            .is_err());
        s.cancel_before_dispatch("r0").unwrap();
        assert_eq!(s.accounting().pending_requests, 31);
        assert!(s
            .enqueue(request("r0", "code.snapshot", serde_json::json!({})))
            .is_err());
    }
    #[test]
    fn corrupted_mutation_receipt_cannot_be_applied_or_replayed() {
        let mut s = CodeSession::new("fixture".into()).unwrap();
        s.enqueue(request("mutation","code.memories.set",serde_json::json!({"target":{"projectId":"p","taskId":"t"},"expected":{"selection":"opaque"},"text":"Memory"}))).unwrap();
        s.mark_dispatched("mutation").unwrap();
        let forged:CodeResponse=serde_json::from_value(serde_json::json!({"protocol":2,"generation":"fixture","kind":"response","requestId":"mutation","method":"code.memories.set","result":{"operationId":"different","method":"code.memories.set","target":{"projectId":"p","taskId":"t"},"outcome":"applied","stateRevision":"1","value":{"text":"Memory"}}})).unwrap();
        assert!(s.accept(forged).is_err());
        assert_eq!(
            s.take_response("mutation").unwrap().unwrap_err(),
            HostError::UnknownOutcome
        );
        assert!(s.is_disconnected());
    }
    fn captured_cases() -> Vec<serde_json::Value> {
        serde_json::from_str(include_str!(
            "../../../../test/fixtures/rust-code-responses.json"
        ))
        .unwrap()
    }
    #[test]
    fn actual_response_corpus_preserves_request_specific_bindings() {
        let mut failures = Vec::new();
        for case in captured_cases() {
            let request: CodeRequest = serde_json::from_value(case["request"].clone()).unwrap();
            let response: CodeResponse = serde_json::from_value(case["response"].clone()).unwrap();
            let mut session = CodeSession::new(request.generation.clone()).unwrap();
            let id = request.request_id.clone();
            session.enqueue(request).unwrap();
            session.mark_dispatched(&id).unwrap();
            if session.accept(response).is_err() {
                failures.push(case["request"]["method"].clone());
            }
        }
        assert!(failures.is_empty(), "Rejected valid corpus: {failures:?}");
    }
    #[test]
    fn forged_read_owners_sections_and_mutation_evidence_are_rejected() {
        let corpus = captured_cases();
        for (method, paths) in [
            (
                "code.task.read",
                vec!["/result/target/taskId", "/result/section"],
            ),
            (
                "code.review.mark",
                vec![
                    "/result/value/taskId",
                    "/result/value/runId",
                    "/result/value/revision",
                    "/result/value/path",
                ],
            ),
            (
                "code.child.send",
                vec![
                    "/result/value/taskId",
                    "/result/value/sessionId",
                    "/result/value/itemId",
                    "/result/value/revision",
                    "/result/value/action",
                ],
            ),
            (
                "code.child.retry",
                vec!["/result/value/childId", "/result/value/attempt"],
            ),
            (
                "code.child.inspect",
                vec![
                    "/result/value/sessionId",
                    "/result/value/itemId",
                    "/result/value/revision",
                    "/result/value/data/session/sessionId",
                ],
            ),
            (
                "code.runtime.input",
                vec![
                    "/result/value/userInputId",
                    "/result/value/turnId",
                    "/result/value/operation",
                ],
            ),
            ("code.queue.send", vec!["/result/value/queuedId"]),
            ("code.draft.save", vec!["/result/value/draft/text"]),
            ("code.draft.transfer", vec!["/result/value/draft/text"]),
            (
                "code.review.filePage",
                vec!["/result/path", "/result/revision"],
            ),
            ("code.review.run", vec!["/result/taskId", "/result/runId"]),
            (
                "code.actions.run",
                vec!["/result/value/actionId", "/result/value/definitionRevision"],
            ),
            ("code.work.stop", vec!["/result/value/controlId"]),
        ] {
            let case = corpus
                .iter()
                .find(|c| {
                    c["request"]["method"] == method
                        && (c["response"]["result"]["outcome"].is_null()
                            || c["response"]["result"]["outcome"] == "applied")
                })
                .unwrap();
            for path in paths {
                let request: CodeRequest = serde_json::from_value(case["request"].clone()).unwrap();
                let mutation = request.operation.method().is_mutation();
                let mut forged = case["response"].clone();
                let field = forged.pointer_mut(path).unwrap();
                *field = if field.is_number() {
                    serde_json::json!(field.as_u64().unwrap() + 1)
                } else {
                    serde_json::json!(if path.ends_with("/section") {
                        if field == "summary" {
                            "runtime"
                        } else {
                            "summary"
                        }
                    } else {
                        "forged"
                    })
                };
                let response: CodeResponse = serde_json::from_value(forged).unwrap();
                let mut session = CodeSession::new(request.generation.clone()).unwrap();
                let id = request.request_id.clone();
                session.enqueue(request).unwrap();
                session.mark_dispatched(&id).unwrap();
                assert!(
                    session.accept(response).is_err(),
                    "{method} accepted {path}"
                );
                assert_eq!(
                    session.take_response(&id).unwrap().unwrap_err(),
                    if mutation {
                        HostError::UnknownOutcome
                    } else {
                        HostError::Disconnected
                    }
                );
            }
        }
    }
    #[test]
    fn retained_chunks_reject_wrong_hash_offset_and_continuation() {
        let corpus = captured_cases();
        for method in ["code.image.read", "messageText.read"] {
            let case = corpus
                .iter()
                .find(|c| {
                    c["request"]["method"] == method
                        && c["request"]["params"]["cursor"].is_string()
                        && c["response"]["result"]["hash"].is_string()
                })
                .unwrap();
            for path in ["/result/hash", "/result/offset", "/result/nextCursor"] {
                let request: CodeRequest = serde_json::from_value(case["request"].clone()).unwrap();
                let mut value = case["response"].clone();
                *value.pointer_mut(path).unwrap() = match path {
                    "/result/hash" => serde_json::json!("f".repeat(64)),
                    "/result/offset" => {
                        serde_json::json!(value["result"]["offset"].as_u64().unwrap() - 1)
                    }
                    _ => case["request"]["params"]["cursor"].clone(),
                };
                let response: CodeResponse = serde_json::from_value(value).unwrap();
                let mut session = CodeSession::new(request.generation.clone()).unwrap();
                let id = request.request_id.clone();
                session.enqueue(request).unwrap();
                session.mark_dispatched(&id).unwrap();
                assert!(
                    session.accept(response).is_err(),
                    "{method} accepted {path}"
                );
                assert_eq!(
                    session.take_response(&id).unwrap().unwrap_err(),
                    HostError::Disconnected
                );
            }
        }
    }
    #[test]
    fn mutation_cannot_claim_a_state_revision_older_than_admission() {
        let case = captured_cases()
            .into_iter()
            .find(|c| {
                c["request"]["method"] == "code.plan.update"
                    && c["response"]["result"]["outcome"] == "applied"
            })
            .unwrap();
        let request: CodeRequest = serde_json::from_value(case["request"].clone()).unwrap();
        let mut value = case["response"].clone();
        value["result"]["stateRevision"] = serde_json::json!("0");
        let mut session = CodeSession::new(request.generation.clone()).unwrap();
        let id = request.request_id.clone();
        session
            .accept_invalidation(CodeInvalidation {
                revision: Revision(5),
                changed_task_ids: vec![],
                resync: false,
            })
            .unwrap();
        session.enqueue(request).unwrap();
        session.mark_dispatched(&id).unwrap();
        assert!(session
            .accept(serde_json::from_value(value).unwrap())
            .is_err());
        assert_eq!(
            session.take_response(&id).unwrap().unwrap_err(),
            HostError::UnknownOutcome
        );
    }
    #[test]
    fn remaining_echoed_read_identities_reject_forged_actual_responses() {
        let corpus = captured_cases();
        let mut accepted = vec![];
        for (method, path) in [
            ("code.mcp.read", "/result/sessionId"),
            ("code.import.read", "/result/messages/0/id"),
            ("code.import.read", "/result/messages/0/offset"),
            ("messageText.read", "/result/recordRevision"),
            ("code.discovery.inspect", "/result/ownerId"),
            ("code.review.checkpoint", "/result/files/0/checkpointId"),
            ("code.review.checkpoint", "/result/files/0/revision"),
            ("code.context.inspect", "/result/attachments/0/path"),
            ("code.context.inspect", "/result/attachments/0/hash"),
        ] {
            let case = corpus
                .iter()
                .find(|c| {
                    c["request"]["method"] == method
                        && c["response"].pointer(path).is_some()
                        && (method != "code.import.read"
                            || c["request"]["params"]["messageId"].is_string())
                })
                .unwrap();
            let request: CodeRequest = serde_json::from_value(case["request"].clone()).unwrap();
            let mut forged = case["response"].clone();
            *forged.pointer_mut(path).unwrap() = if path.ends_with("/offset") {
                serde_json::json!(999)
            } else {
                serde_json::json!("forged-identity")
            };
            let response: CodeResponse = serde_json::from_value(forged).unwrap();
            let mut session = CodeSession::new(request.generation.clone()).unwrap();
            let id = request.request_id.clone();
            session.enqueue(request).unwrap();
            session.mark_dispatched(&id).unwrap();
            if session.accept(response).is_ok() {
                accepted.push((method, path));
            } else {
                assert_eq!(
                    session.take_response(&id).unwrap().unwrap_err(),
                    HostError::Disconnected
                );
            }
        }
        assert!(
            accepted.is_empty(),
            "Accepted forged read evidence: {accepted:?}"
        );
    }
    #[test]
    fn history_body_references_must_belong_to_the_requested_chat() {
        let case = captured_cases()
            .into_iter()
            .find(|c| {
                c["request"]["method"] == "history.read"
                    && c["response"]["result"]["messages"]
                        .as_array()
                        .is_some_and(|rows| !rows.is_empty())
            })
            .unwrap();
        let mut request = case["request"].clone();
        request["params"]["taskId"] = serde_json::json!("another-chat");
        let request: CodeRequest = serde_json::from_value(request).unwrap();
        let response: CodeResponse = serde_json::from_value(case["response"].clone()).unwrap();
        let mut session = CodeSession::new(request.generation.clone()).unwrap();
        let id = request.request_id.clone();
        session.enqueue(request).unwrap();
        session.mark_dispatched(&id).unwrap();
        assert!(session.accept(response).is_err());
        assert_eq!(
            session.take_response(&id).unwrap().unwrap_err(),
            HostError::Disconnected
        );
    }
    struct DeadlineTransport {
        aborts: usize,
    }
    impl CodeTransport for DeadlineTransport {
        fn generation(&self) -> &str {
            "fixture"
        }
        fn write_code(&mut self, _: &CodeRequest) -> Result<(), HostError> {
            Ok(())
        }
        fn read_code_event(
            &mut self,
            _: Duration,
        ) -> Result<Option<CodeTransportEvent>, HostError> {
            panic!("unknown or consumed receive ID must not touch transport")
        }
        fn abort_owned(&mut self) -> Result<(), HostError> {
            self.aborts += 1;
            assert!(self.aborts <= 1, "timeout must terminate after one abort");
            Ok(())
        }
        fn cleanup_confirmed(&self) -> bool {
            true
        }
    }
    #[test]
    fn rejected_handshake_reports_unconfirmed_cleanup() {
        struct CleanupTransport { confirmed: bool, failed: bool, aborts: usize }
        impl CodeTransport for CleanupTransport {
            fn generation(&self) -> &str { "fixture" }
            fn write_code(&mut self, _: &CodeRequest) -> Result<(), HostError> { unreachable!() }
            fn read_code_event(&mut self, _: Duration) -> Result<Option<CodeTransportEvent>, HostError> { unreachable!() }
            fn abort_owned(&mut self) -> Result<(), HostError> {
                self.aborts += 1;
                if self.failed { Err(HostError::Disconnected) } else { Ok(()) }
            }
            fn cleanup_confirmed(&self) -> bool { self.confirmed }
        }
        for (confirmed, failed, expected) in [
            (true, false, HostError::Rejected),
            (false, false, HostError::UnknownOutcome),
            (true, true, HostError::UnknownOutcome),
        ] {
            let mut transport = CleanupTransport { confirmed, failed, aborts: 0 };
            assert_eq!(reject_handshake(&mut transport), expected);
            assert_eq!(transport.aborts, 1);
        }
    }

    #[test]
    fn receive_unknown_and_consumed_ids_reject_without_transport_or_spin() {
        let mut client = CodeClient {
            transport: DeadlineTransport { aborts: 0 },
            session: CodeSession::new("fixture".into()).unwrap(),
            timeout: Duration::from_secs(1),
        };
        assert_eq!(client.receive("unknown").unwrap_err(), HostError::Rejected);
        let request = request("once", "state.ack", serde_json::json!({"revision":"0"}));
        client.session.enqueue(request).unwrap();
        client.session.mark_dispatched("once").unwrap();
        client.session.accept(serde_json::from_value(serde_json::json!({"protocol":2,"generation":"fixture","kind":"response","requestId":"once","method":"state.ack","result":{"acknowledgedRevision":"0"}})).unwrap()).unwrap();
        assert!(client.receive("once").is_ok());
        assert_eq!(client.receive("once").unwrap_err(), HostError::Rejected);
        assert_eq!(client.transport.aborts, 0);
    }
    #[test]
    fn expired_receive_returns_single_terminal_unknown_without_abort_loop() {
        let mut client = CodeClient {
            transport: DeadlineTransport { aborts: 0 },
            session: CodeSession::new("fixture".into()).unwrap(),
            timeout: Duration::ZERO,
        };
        let request = request(
            "late",
            "code.memories.set",
            serde_json::json!({"target":{"projectId":"p","taskId":"t"},"expected":{"selection":"s"},"text":"owned"}),
        );
        client.begin_request(request).unwrap();
        assert_eq!(
            client.receive("late").unwrap_err(),
            HostError::UnknownOutcome
        );
        assert_eq!(client.transport.aborts, 1);
        assert_eq!(client.receive("late").unwrap_err(), HostError::Rejected);
    }
}
