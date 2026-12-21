// Controlled frames exercise the real actor/decoder/typed H3 ACK lane.
// They do not stand in for a running source, 120s, or physical input.
fn idle_test_bind(
    actor: &mut Actor,
    incoming: &Arc<Mutex<VecDeque<Result<Vec<u8>, HostError>>>>,
    writes: &Arc<Mutex<Vec<Vec<u8>>>>,
) -> Value {
    let admission = MeasurementHistoryAdmission {
        source_owner_id: "source".into(),
        source_generation: "generation".into(),
        project_id: "fixture-project-history".into(),
        task_id: "fixture-history".into(),
    };
    actor.measurement_history = Some(admission.clone());
    actor.handle.shared.lock().unwrap().ready = true;
    actor.h3_begin_measurement_bind(&admission).unwrap();
    let req: Value = serde_json::from_slice(&writes.lock().unwrap().last().unwrap()[4..]).unwrap();
    let stamp = json!({"status":"current","storeGeneration":H3_STORE,"taskId":"fixture-history","taskRevision":0,"databaseEpoch":0});
    let target = json!({"projectId":"fixture-project-history","taskId":"fixture-history"});
    // Bind has no Code watermark. Production obtains it from a later
    // observe(codeWatermark:true), before the prepared UI starts its session.
    h3_push(
        incoming,
        &json!({"protocol":2,"generation":"generation","contract":"native-code-history-v1","endpointVersion":1,"kind":"history.native.response","domain":"code-history","requestId":req["requestId"],"method":"bind","result":{"lease":{"leaseId":H3_LEASE,"sourceOwnerEpoch":"22222222-2222-4222-8222-222222222222","storeGeneration":H3_STORE,"targets":[target]},"sourceSerial":"1","observations":[{"target":target,"historyRevision":stamp}]}}),
    );
    actor.pump().unwrap();
    actor.pump().unwrap();
    idle_test_ack(actor, incoming, writes, "1");
    stamp
}
fn idle_test_ack(
    actor: &mut Actor,
    incoming: &Arc<Mutex<VecDeque<Result<Vec<u8>, HostError>>>>,
    writes: &Arc<Mutex<Vec<Vec<u8>>>>,
    serial: &str,
) {
    let req: Value = serde_json::from_slice(&writes.lock().unwrap().last().unwrap()[4..]).unwrap();
    assert_eq!(req["method"], "ack");
    h3_push(
        incoming,
        &json!({"protocol":2,"generation":"generation","contract":"native-code-history-v1","endpointVersion":1,"kind":"history.native.response","domain":"code-history","leaseId":H3_LEASE,"requestId":req["requestId"],"method":"ack","result":{"acknowledgedSourceSerial":serial}}),
    );
    actor.pump().unwrap();
    actor.pump().unwrap();
}
#[::core::prelude::v1::test]
fn idle_source_receipt_waits_for_exact_ack_and_is_taken_once() {
    let (mut actor, incoming, writes) = history_actor();
    let stamp = idle_test_bind(&mut actor, &incoming, &writes);
    let params = json!({"target":{"projectId":"fixture-project-history","taskId":"fixture-history"},"expectedHistoryRevision":stamp,"expectedCodeRevision":"0","loadedIdsSha256":"a".repeat(64),"loadedContentSha256":"b".repeat(64)});
    let token = actor
        .handle
        .request_measurement_idle(IdleMethod::Start, params)
        .unwrap();
    actor.pump().unwrap();
    let req: Value = serde_json::from_slice(&writes.lock().unwrap().last().unwrap()[4..]).unwrap();
    assert_eq!(req["method"], "idleStart");
    let receipt = json!({"sessionId":"44444444-4444-4444-8444-444444444444","state":"started","sourceOwner":{"id":"source","generation":"generation","pid":42},"leaseId":H3_LEASE,"sourceOwnerEpoch":"22222222-2222-4222-8222-222222222222","target":req["params"]["target"],"historyRevision":stamp,"codeRevision":"0","planSha256":"c".repeat(64),"phaseId":"phase-test","selection":"fixture-history","retainedCount":10000,"ordinalScope":"sealed-corpus-zero-based","firstOrdinal":0,"lastOrdinal":9999,"corpusSha256":"d".repeat(64),"retainedContentSha256":"e".repeat(64),"loadedCount":600,"loadedFirstId":"message-09400","loadedLastId":"message-09999","loadedIdsSha256":"a".repeat(64),"loadedContentSha256":"b".repeat(64),"activeRuntimeCount":0,"controllerStreamTasks":0,"startedAtMs":100,"observedAtMs":100,"elapsedMs":0,"durationMs":120000});
    h3_push(
        &incoming,
        &json!({"protocol":2,"generation":"generation","contract":"native-code-history-v1","endpointVersion":1,"kind":"history.native.response","domain":"code-history","leaseId":H3_LEASE,"requestId":req["requestId"],"method":"idleStart","result":{"sourceSerial":"2","codeRevision":"0","idle":receipt}}),
    );
    actor.pump().unwrap();
    actor.pump().unwrap();
    assert!(
        actor.handle.take_measurement_idle(token).unwrap().is_none(),
        "unacknowledged source reply is not a receipt"
    );
    assert!(
        actor.handle.take_measurement_idle(token + 1).is_err(),
        "wrong token cannot consume it"
    );
    idle_test_ack(&mut actor, &incoming, &writes, "2");
    let actual = actor
        .handle
        .take_measurement_idle(token)
        .unwrap()
        .expect("exact ACK releases original receipt");
    assert_eq!(actual.serial(), 2);
    assert_eq!(
        actual.receipt().state,
        musebench_core::history_revision::IdleSourceState::Started
    );
    assert_eq!(serde_json::to_value(actual.receipt()).unwrap(), receipt);
    assert!(actor.handle.take_measurement_idle(token).is_err());
}
#[::core::prelude::v1::test]
fn idle_request_is_single_pending_bounded_and_stopped_owner_cannot_admit() {
    let (mut actor, incoming, writes) = history_actor();
    idle_test_bind(&mut actor, &incoming, &writes);
    let token = actor
        .handle
        .request_measurement_idle(
            IdleMethod::Observe,
            json!({"sessionId":"44444444-4444-4444-8444-444444444444"}),
        )
        .unwrap();
    assert!(
        actor
            .handle
            .request_measurement_idle(IdleMethod::Observe, json!({}))
            .is_err()
    );
    assert!(actor.handle.take_measurement_idle(token).unwrap().is_none());
    {
        let mut state = actor.handle.shared.lock().unwrap();
        state.stop = true;
    }
    assert!(actor.handle.take_measurement_idle(token).is_err());
    assert!(
        actor
            .handle
            .request_measurement_idle(IdleMethod::End, json!({}))
            .is_err()
    );
}
#[::core::prelude::v1::test]
fn idle_timeout_is_sticky_and_keeps_original_pending_request() {
    let (mut actor, incoming, writes) = history_actor();
    idle_test_bind(&mut actor, &incoming, &writes);
    let token = actor
        .handle
        .request_measurement_idle(
            IdleMethod::Observe,
            json!({"sessionId":"44444444-4444-4444-8444-444444444444"}),
        )
        .unwrap();
    actor
        .handle
        .shared
        .lock()
        .unwrap()
        .measurement_idle
        .as_mut()
        .unwrap()
        .deadline = Instant::now() - Duration::from_millis(1);
    assert!(matches!(
        actor.handle.take_measurement_idle(token),
        Err(HostError::UnknownOutcome)
    ));
    let state = actor.handle.shared.lock().unwrap();
    let original = state.measurement_idle.as_ref().unwrap();
    assert_eq!(original.token, token);
    assert!(matches!(original.state, IdleRequestState::Failed));
}
