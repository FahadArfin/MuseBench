// Explicitly synthetic test-only H3 admission. It confers no process or source authority.
// The unavailable trait lets tests compile; eventual reviewed inherent test seams
// take precedence and must drive this Actor, real decoder, pipe and SharedBudget.
trait HistoryFixtureUnavailable {
    fn h3_fixture_admit(&mut self) -> Result<(), HostError>;
    fn h3_fixture_ack(&mut self, serial: &str) -> Result<(), HostError>;
    fn h3_fixture_close(&mut self) -> Result<(), HostError>;
    fn h3_fixture_state(&self) -> (Option<u64>, usize, bool, bool);
    fn h3_fixture_peak(&self) -> (usize, usize, usize);
}
impl HistoryFixtureUnavailable for Actor {
    fn h3_fixture_admit(&mut self) -> Result<(), HostError> {
        Ok(())
    }
    fn h3_fixture_ack(&mut self, _serial: &str) -> Result<(), HostError> {
        Err(HostError::Rejected)
    }
    fn h3_fixture_close(&mut self) -> Result<(), HostError> {
        Err(HostError::Rejected)
    }
    fn h3_fixture_state(&self) -> (Option<u64>, usize, bool, bool) {
        (None, 0, false, false)
    }
    fn h3_fixture_peak(&self) -> (usize, usize, usize) {
        (0, 0, 0)
    }
}
const H3_LEASE: &str = "11111111-1111-4111-8111-111111111111";
const H3_STORE: &str = "33333333-3333-4333-8333-333333333333";
struct HistoryTestPipe {
    incoming: Arc<Mutex<VecDeque<Result<Vec<u8>, HostError>>>>,
    writes: Arc<Mutex<Vec<Vec<u8>>>>,
}
impl Pipe for HistoryTestPipe {
    fn write(&mut self, frame: &[u8]) -> Result<(), HostError> {
        self.writes.lock().unwrap().push(frame.to_vec());
        Ok(())
    }
    fn read(&mut self, _: Duration) -> Result<Option<Vec<u8>>, HostError> {
        self.incoming.lock().unwrap().pop_front().transpose()
    }
    fn confirm_normal_exit(&mut self) -> Result<(), HostError> {
        Ok(())
    }
    fn abort_fenced(&mut self) {}
}
fn history_actor() -> (
    Actor,
    Arc<Mutex<VecDeque<Result<Vec<u8>, HostError>>>>,
    Arc<Mutex<Vec<Vec<u8>>>>,
) {
    let (mut actor, _, _) = actor();
    let incoming = Arc::new(Mutex::new(VecDeque::new()));
    let writes = Arc::new(Mutex::new(Vec::new()));
    actor.pipe = Box::new(HistoryTestPipe {
        incoming: incoming.clone(),
        writes: writes.clone(),
    });
    actor.negotiated = true;
    (actor, incoming, writes)
}
fn h3_wire(body: &str) -> Vec<u8> {
    let mut b = (body.len() as u32).to_le_bytes().to_vec();
    b.extend_from_slice(body.as_bytes());
    b
}
fn h3_event(serial: u64) -> Value {
    json!({"protocol":2,"generation":"generation","contract":"native-code-history-v1","endpointVersion":1,"kind":"history.native.invalidated","domain":"code-history","leaseId":H3_LEASE,"sourceSerial":serial.to_string(),"cause":{"kind":"history-observation"},"observations":[{"target":{"projectId":"project-a","taskId":"task-a"},"historyRevision":{"status":"current","storeGeneration":H3_STORE,"taskId":"task-a","taskRevision":0,"databaseEpoch":0}}]})
}
fn h3_push(q: &Arc<Mutex<VecDeque<Result<Vec<u8>, HostError>>>>, value: &Value) {
    q.lock().unwrap().push_back(Ok(h3_wire(&value.to_string())));
}
fn h3_start() -> (
    Actor,
    Arc<Mutex<VecDeque<Result<Vec<u8>, HostError>>>>,
    Arc<Mutex<Vec<Vec<u8>>>>,
) {
    let (mut a, q, w) = history_actor();
    a.h3_fixture_admit().unwrap();
    (a, q, w)
}
#[test]
fn h3_actor_default_denies_unsolicited_synthetic_event() {
    let (mut a, q, _) = history_actor();
    h3_push(&q, &h3_event(1));
    assert!(a.pump().is_err());
    assert_eq!(a.h3_fixture_state().0, None);
}
#[test]
fn h3_actor_raw_batch_is_atomic_when_valid_then_malformed_share_one_read() {
    let (mut a, q, _) = h3_start();
    let mut bytes = h3_wire(&h3_event(1).to_string());
    bytes.extend(h3_wire("{"));
    q.lock().unwrap().push_back(Ok(bytes));
    assert!(a.pump().is_err());
    assert_eq!(
        a.h3_fixture_state().0,
        None,
        "valid earlier frame must not be admitted from a malformed batch"
    );
}
#[test]
fn h3_actor_rejects_duplicate_members_from_actual_raw_pipe_before_value_collapse() {
    let (mut a, q, _) = h3_start();
    let raw = h3_event(1).to_string().replacen(
        "\"sourceSerial\":\"1\"",
        "\"sourceSerial\":\"1\",\"sourceSerial\":\"1\"",
        1,
    );
    assert!(raw.matches("\"sourceSerial\"").count() == 2);
    q.lock().unwrap().push_back(Ok(h3_wire(&raw)));
    assert!(a.pump().is_err());
    assert_eq!(a.h3_fixture_state().0, None);
}
#[test]
fn h3_actor_exact_ack_is_retained_until_matching_actual_pipe_response() {
    let (mut a, q, w) = h3_start();
    h3_push(&q, &h3_event(1));
    a.pump().unwrap();
    assert_eq!(a.h3_fixture_state().0, Some(1));
    assert_eq!(a.h3_fixture_state().1, 1);
    a.h3_fixture_ack("1").unwrap();
    a.pump().unwrap();
    let wire = w.lock().unwrap().last().cloned().expect("actual pipe ACK");
    let request: Value = serde_json::from_slice(&wire[4..]).unwrap();
    assert_eq!(request["kind"], "history.native.request");
    assert_eq!(request["method"], "ack");
    assert_eq!(request["params"]["sourceSerial"], "1");
    assert_eq!(
        a.h3_fixture_state().1,
        1,
        "pipe write alone is not source ACK"
    );
    let response = json!({"protocol":2,"generation":"generation","contract":"native-code-history-v1","endpointVersion":1,"kind":"history.native.response","domain":"code-history","leaseId":H3_LEASE,"requestId":request["requestId"],"method":"ack","result":{"acknowledgedSourceSerial":"1"}});
    h3_push(&q, &response);
    a.pump().unwrap();
    assert_eq!(a.h3_fixture_state().1, 0);
}
#[test]
fn h3_actor_dispatched_ack_disconnect_is_sticky_unknown_and_close_fences_admission() {
    let (mut a, q, _) = h3_start();
    h3_push(&q, &h3_event(1));
    a.pump().unwrap();
    a.h3_fixture_ack("1").unwrap();
    a.pump().unwrap();
    q.lock().unwrap().push_back(Err(HostError::Disconnected));
    assert!(a.pump().is_err());
    assert!(
        a.h3_fixture_state().2,
        "lost source ACK response is unknown"
    );
    let _ = a.h3_fixture_close();
    assert!(a.h3_fixture_state().3);
    assert!(a.h3_fixture_ack("1").is_err());
}
#[test]
fn h3_actor_second_max_frame_and_live_input_are_reserved_before_allocation() {
    const MAX: usize = 1024 * 1024;
    let (mut a, q, _) = h3_start();
    let prefix = b"{\"kind\":\"unknown\",\"pad\":\"";
    let suffix = b"\"}";
    let mut body = prefix.to_vec();
    body.extend(std::iter::repeat(b'x').take(MAX - prefix.len() - suffix.len()));
    body.extend(suffix);
    assert_eq!(body.len(), MAX);
    let mut wire = (MAX as u32).to_le_bytes().to_vec();
    wire.extend(body);
    let split = wire.len() - 1;
    for part in wire[..split].chunks(8192) {
        q.lock().unwrap().push_back(Ok(part.to_vec()));
        a.pump().unwrap();
    }
    let mut final_chunk = vec![wire[split]];
    final_chunk.extend_from_slice(&(MAX as u32).to_le_bytes());
    q.lock().unwrap().push_back(Ok(final_chunk));
    let _ = a.pump();
    let (first, next, charged) = a.h3_fixture_peak();
    assert!(
        first >= MAX && next >= MAX,
        "previous raw and next decoder frame must coexist"
    );
    assert!(
        charged >= 2 * (MAX + 4) + 16384,
        "both frame buffers and input/copy scratch must be charged"
    );
}
#[test]
fn h3_actor_admission_refuses_when_shared_scratch_cannot_be_reserved() {
    let (mut a, _, _) = history_actor();
    let before = a.handle.budget.snapshot();
    let held = a
        .handle
        .budget
        .try_reserve(8 * 1024 * 1024 - before.1 - 1024)
        .unwrap();
    assert!(
        a.h3_fixture_admit().is_err(),
        "synthetic lane must reserve scratch and ACK before reading"
    );
    drop(held);
    assert_eq!(a.handle.budget.snapshot(), before);
}
#[test]
fn h3_actor_pending_or_unknown_h2_never_restores_code_authority() {
    let (mut a, q, _) = h3_start();
    let mut pending = h3_event(1);
    pending["observations"][0]["historyRevision"] = json!({"status":"pending","storeGeneration":H3_STORE,"taskId":"task-a","databaseEpoch":0,"reason":"history-transaction-unsettled"});
    h3_push(&q, &pending);
    a.pump().unwrap();
    assert!(a.h3_fixture_state().2);
    let mut unknown = h3_event(2);
    unknown["observations"][0]["historyRevision"] = json!({"status":"unknown","storeGeneration":H3_STORE,"taskId":"task-a","databaseEpoch":0,"reason":"write-outcome-unknown"});
    h3_push(&q, &unknown);
    a.pump().unwrap();
    h3_push(&q, &h3_event(3));
    a.pump().unwrap();
    assert!(a.h3_fixture_state().2, "source unknown is sticky");
}
#[test]
fn h3_actor_mismatched_ack_response_cannot_retire_an_event() {
    let (mut a, q, w) = h3_start();
    h3_push(&q, &h3_event(1));
    a.pump().unwrap();
    a.h3_fixture_ack("1").unwrap();
    a.pump().unwrap();
    let wire = w.lock().unwrap().last().cloned().unwrap();
    let request: Value = serde_json::from_slice(&wire[4..]).unwrap();
    let wrong = json!({"protocol":2,"generation":"generation","contract":"native-code-history-v1","endpointVersion":1,"kind":"history.native.response","domain":"code-history","leaseId":H3_LEASE,"requestId":request["requestId"],"method":"ack","result":{"acknowledgedSourceSerial":"2"}});
    h3_push(&q, &wrong);
    assert!(a.pump().is_err());
    assert_eq!(a.h3_fixture_state().1, 1);
    assert!(a.h3_fixture_state().2);
}
#[test]
fn h3_actor_clean_fence_keeps_partial_decoder_allocation_accounted_until_wiped() {
    let (mut a, q, _) = history_actor();
    let baseline = a.handle.budget.snapshot();
    a.h3_fixture_admit().unwrap();
    let reserved = a.handle.budget.snapshot();
    q.lock()
        .unwrap()
        .push_back(Ok((1024u32 * 1024).to_le_bytes().to_vec()));
    a.pump().unwrap();
    assert!(a.decoder.buffered_capacity() >= 1024 * 1024);
    if a.h3_fixture_close().is_ok() {
        assert_eq!(
            a.decoder.buffered_capacity(),
            0,
            "successful local fence must wipe/release decoder first"
        );
        assert_eq!(a.handle.budget.snapshot(), baseline);
    } else {
        assert!(a.decoder.buffered_capacity() >= 1024 * 1024);
        assert!(
            a.handle.budget.snapshot().1 >= reserved.1,
            "refused fence must retain scratch while partial frame remains"
        );
    }
}
#[test]
fn h3_actor_lifecycle_encoding_is_accounted_or_not_dispatched_while_raw_buffers_overlap() {
    const MAX: usize = 1024 * 1024;
    let (mut a, q, _) = h3_start();
    let prefix=b"{\"protocol\":2,\"generation\":\"generation\",\"kind\":\"response\",\"requestId\":\"lifecycle-invalid\",\"payload\":\"";
    let suffix = b"\"}";
    let mut body = prefix.to_vec();
    body.extend(std::iter::repeat(b'x').take(MAX - prefix.len() - suffix.len()));
    body.extend(suffix);
    assert_eq!(body.len(), MAX);
    let mut wire = (MAX as u32).to_le_bytes().to_vec();
    wire.extend(body);
    let split = wire.len() - 1;
    for part in wire[..split].chunks(8192) {
        q.lock().unwrap().push_back(Ok(part.to_vec()));
        a.pump().unwrap();
    }
    let mut last = vec![wire[split]];
    last.extend_from_slice(&(MAX as u32).to_le_bytes());
    q.lock().unwrap().push_back(Ok(last));
    let result = a.pump();
    let (first, next, _) = a.h3_fixture_peak();
    assert!(
        first >= MAX && next >= MAX,
        "both actual raw buffers must coexist before dispatch"
    );
    if let Some(charged) = a.h3_lifecycle_serialization_budget {
        assert!(
            result.is_err(),
            "malformed lifecycle DTO must reject after its real encode path"
        );
        assert!(charged>=3*(MAX+4)+MAX+16384,"raw buffers, input scratch and simultaneous serialized body plus framed Vec must all be charged at actual encode boundary");
    } else {
        assert!(
            result.is_ok(),
            "failure without entering actual encode is not proof of deferred dispatch"
        );
        assert!(
            a.decoder.buffered_capacity() >= MAX,
            "deferred path must still retain and account the second partial frame"
        );
    }
}
#[test]
fn h3_actor_clean_fence_rejects_later_input_before_decoder_allocation() {
    let (mut a, q, _) = h3_start();
    a.h3_fixture_close().unwrap();
    let baseline = a.handle.budget.snapshot();
    assert_eq!(a.decoder.buffered_capacity(), 0);
    q.lock()
        .unwrap()
        .push_back(Ok((1024u32 * 1024).to_le_bytes().to_vec()));
    assert!(
        a.pump().is_err(),
        "closed lane must reject before decoding any later input"
    );
    assert_eq!(
        a.decoder.buffered_capacity(),
        0,
        "closed lane must not allocate an unreserved frame"
    );
    assert_eq!(a.handle.budget.snapshot(), baseline);
    assert!(a.h3_fixture_admit().is_err());
    assert!(a.h3_fixture_ack("1").is_err());
}
#[test]
fn h3_actor_close_after_dispatched_ack_stays_unknown_after_late_exact_response() {
    let (mut a, q, w) = h3_start();
    h3_push(&q, &h3_event(1));
    a.pump().unwrap();
    a.h3_fixture_ack("1").unwrap();
    a.pump().unwrap();
    let wire = w.lock().unwrap().last().cloned().unwrap();
    let request: Value = serde_json::from_slice(&wire[4..]).unwrap();
    assert!(a.h3_fixture_close().is_err());
    assert!(
        a.h3_fixture_state().2,
        "close after dispatched ACK must mark unknown immediately"
    );
    let response = json!({"protocol":2,"generation":"generation","contract":"native-code-history-v1","endpointVersion":1,"kind":"history.native.response","domain":"code-history","leaseId":H3_LEASE,"requestId":request["requestId"],"method":"ack","result":{"acknowledgedSourceSerial":"1"}});
    h3_push(&q, &response);
    let _ = a.pump();
    assert!(
        a.h3_fixture_state().2,
        "late matching response cannot turn a close-after-dispatch unknown clean"
    );
    assert!(a.h3_fixture_close().is_err());
    assert!(a.h3_fixture_ack("1").is_err());
}

#[test]
fn measurement_history_snapshot_waits_for_exact_ack_and_invalidates_on_event() {
    let (mut actor, queue, writes) = history_actor();
    let admission = MeasurementHistoryAdmission { source_owner_id: "source-accepted".into(), source_generation: "generation".into(), project_id: "project-a".into(), task_id: "task-a".into() };
    actor.measurement_history = Some(admission.clone());
    actor.h3_begin_measurement_bind(&admission).unwrap();
    let bind: Value = serde_json::from_slice(&writes.lock().unwrap()[0][4..]).unwrap();
    let binding = json!({"protocol":2,"generation":"generation","contract":"native-code-history-v1","endpointVersion":1,"kind":"history.native.response","domain":"code-history","requestId":bind["requestId"],"method":"bind","result":{"lease":{"leaseId":H3_LEASE,"sourceOwnerEpoch":"22222222-2222-4222-8222-222222222222","storeGeneration":H3_STORE,"targets":[{"projectId":"project-a","taskId":"task-a"}]},"sourceSerial":"1","observations":[{"target":{"projectId":"project-a","taskId":"task-a"},"historyRevision":{"status":"current","storeGeneration":H3_STORE,"taskId":"task-a","taskRevision":0,"databaseEpoch":0}}]}});
    h3_push(&queue, &binding);
    actor.pump().unwrap();
    assert!(actor.handle.measurement_history_snapshot().unwrap().is_none());
    actor.pump().unwrap();
    let ack: Value = serde_json::from_slice(&writes.lock().unwrap().last().unwrap()[4..]).unwrap();
    assert_eq!(ack["method"], "ack");
    assert!(actor.handle.measurement_history_snapshot().unwrap().is_none());
    let response = json!({"protocol":2,"generation":"generation","contract":"native-code-history-v1","endpointVersion":1,"kind":"history.native.response","domain":"code-history","leaseId":H3_LEASE,"requestId":ack["requestId"],"method":"ack","result":{"acknowledgedSourceSerial":"1"}});
    h3_push(&queue, &response);
    actor.pump().unwrap();
    actor.pump().unwrap();
    let initial = actor.handle.measurement_history_snapshot().unwrap().unwrap();
    assert_eq!(initial.revision["taskRevision"], 0);
    h3_push(&queue, &h3_event(2));
    actor.pump().unwrap();
    assert!(actor.handle.measurement_history_snapshot().unwrap().is_none());
    actor.pump().unwrap();
    let ack: Value = serde_json::from_slice(&writes.lock().unwrap().last().unwrap()[4..]).unwrap();
    let response = json!({"protocol":2,"generation":"generation","contract":"native-code-history-v1","endpointVersion":1,"kind":"history.native.response","domain":"code-history","leaseId":H3_LEASE,"requestId":ack["requestId"],"method":"ack","result":{"acknowledgedSourceSerial":"2"}});
    h3_push(&queue, &response);
    actor.pump().unwrap();
    actor.pump().unwrap();
    let current = actor.handle.measurement_history_snapshot().unwrap().unwrap();
    assert_eq!(current.revision, initial.revision);
    assert!(current.barrier > initial.barrier);
    queue.lock().unwrap().push_back(Err(HostError::Disconnected));
    assert!(actor.pump().is_err());
    assert!(actor.handle.measurement_history_snapshot().unwrap().is_none());
}
