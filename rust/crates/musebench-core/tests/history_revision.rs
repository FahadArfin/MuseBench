//! Synthetic, unregistered parser/state tests. This is not native owner evidence.
use musebench_core::history_revision::{self, Disposition, HistoryConsumer};
use serde_json::{json, Value};
const LEASE: &str = "11111111-1111-4111-8111-111111111111";
const OWNER: &str = "22222222-2222-4222-8222-222222222222";
const STORE: &str = "33333333-3333-4333-8333-333333333333";
fn binding() -> String {
    json!({"generation":"fixture-generation","lease":{"leaseId":LEASE,"sourceOwnerEpoch":OWNER,"storeGeneration":STORE,"targets":[{"projectId":"project-a","taskId":"task-a"}]}}).to_string()
}
fn consumer() -> HistoryConsumer {
    HistoryConsumer::new(&binding()).unwrap()
}
fn frame(n: u64, cause: Value) -> Value {
    json!({"protocol":2,"generation":"fixture-generation","contract":"native-code-history-v1","endpointVersion":1,"kind":"history.native.invalidated","domain":"code-history","leaseId":LEASE,"sourceSerial":n.to_string(),"cause":cause,"observations":[{"target":{"projectId":"project-a","taskId":"task-a"},"historyRevision":{"status":"current","storeGeneration":STORE,"taskId":"task-a","taskRevision":0,"databaseEpoch":0}}]})
}
fn observe(n: u64) -> Value {
    frame(n, json!({"kind":"history-observation"}))
}
fn retry(n: u64, prev: &str) -> Value {
    frame(
        n,
        json!({"kind":"history-retry","version":1,"previousSourceSerial":prev,"codeRevision":"0"}),
    )
}
fn ingest(c: &mut HistoryConsumer, v: &Value) -> Result<Disposition, history_revision::Rejected> {
    c.ingest(&v.to_string())
}
#[test]
fn actual_retry_shape_is_observation_only_and_never_code_authority() {
    let mut c = consumer();
    assert_eq!(ingest(&mut c, &observe(1)), Ok(Disposition::Observed));
    assert_eq!(ingest(&mut c, &retry(2, "1")), Ok(Disposition::Observed));
    assert_eq!(c.latest_serial(), Some(2));
    assert!(!c.permits_code_preservation());
    assert!(c.acknowledge("2").is_ok());
}
#[test]
fn duplicate_json_members_are_rejected_before_value_collapse_at_all_depths() {
    let raw = observe(1).to_string();
    let cases = [
        raw.replacen("\"protocol\":2", "\"protocol\":2,\"protocol\":2", 1),
        raw.replacen(
            "\"kind\":\"history-observation\"",
            "\"kind\":\"history-observation\",\"kind\":\"history-observation\"",
            1,
        ),
        raw.replacen(
            "\"taskRevision\":0",
            "\"taskRevision\":0,\"taskRevision\":0",
            1,
        ),
    ];
    for case in cases {
        assert!(consumer().ingest(&case).is_err());
    }
}
#[test]
fn malformed_retry_and_foreign_binding_are_rejected_exactly() {
    for prev in ["0", "02", "2", "3", "18446744073709551616"] {
        assert!(ingest(&mut consumer(), &retry(2, prev)).is_err(), "{prev}");
    }
    for mutate in 0..8 {
        let mut v = retry(2, "1");
        match mutate {
            0 => v["cause"]["version"] = json!(2),
            1 => v["cause"]["extra"] = json!(true),
            2 => v["generation"] = json!("foreign"),
            3 => v["leaseId"] = json!("44444444-4444-4444-8444-444444444444"),
            4 => v["observations"][0]["target"]["taskId"] = json!("foreign"),
            5 => {
                v["observations"][0]["historyRevision"]["storeGeneration"] =
                    json!("44444444-4444-4444-8444-444444444444")
            }
            6 => {
                v["observations"][0]["historyRevision"]["taskRevision"] = json!(9007199254740992u64)
            }
            _ => v["unknown"] = json!(true),
        };
        assert!(ingest(&mut consumer(), &v).is_err(), "case {mutate}");
    }
}
#[test]
fn retry_lineage_replay_and_missing_parent_remain_bounded_observation_only() {
    let mut c = consumer();
    assert_eq!(ingest(&mut c, &observe(1)), Ok(Disposition::Observed));
    assert_eq!(ingest(&mut c, &retry(2, "1")), Ok(Disposition::Observed));
    assert_eq!(ingest(&mut c, &retry(3, "2")), Ok(Disposition::Observed));
    assert_eq!(ingest(&mut c, &retry(3, "2")), Ok(Disposition::Duplicate));
    let mut altered = retry(3, "2");
    altered["cause"]["codeRevision"] = json!("1");
    assert!(ingest(&mut c, &altered).is_err());
    assert_eq!(ingest(&mut c, &retry(5, "4")), Ok(Disposition::Unlinked));
    assert_eq!(c.latest_serial(), Some(5));
    assert!(ingest(&mut c, &observe(4)).is_err());
    assert!(!c.permits_code_preservation());
}
#[test]
fn exact_ack_retention_capacity_and_last_duplicate_are_not_cumulative() {
    let mut c = consumer();
    for n in 1..=64 {
        assert_eq!(ingest(&mut c, &observe(n)), Ok(Disposition::Observed));
    }
    assert!(ingest(&mut c, &observe(65)).is_err());
    assert!(c.acknowledge("0").is_err());
    assert!(c.acknowledge("1").is_ok());
    assert!(c.acknowledge("1").is_ok());
    assert_eq!(ingest(&mut c, &observe(65)), Ok(Disposition::Observed));
    assert!(c.acknowledge("64").is_ok());
    assert!(c.acknowledge("1").is_err());
    assert!(c.acknowledge("65").is_ok());
    assert!(c.acknowledge("63").is_ok());
}
#[test]
fn unknown_is_sticky_and_close_cannot_reopen_or_ack_late_frames() {
    let mut c = consumer();
    assert_eq!(ingest(&mut c, &observe(1)), Ok(Disposition::Observed));
    let mut v = observe(2);
    v["observations"][0]["historyRevision"] = json!({"status":"unknown","storeGeneration":STORE,"taskId":"task-a","databaseEpoch":0,"reason":"write-outcome-unknown"});
    assert_eq!(ingest(&mut c, &v), Ok(Disposition::Unknown));
    assert!(!c.permits_code_preservation());
    assert_eq!(ingest(&mut c, &observe(3)), Ok(Disposition::Unknown));
    c.close();
    assert!(ingest(&mut c, &observe(4)).is_err());
    assert!(c.acknowledge("2").is_err());
    assert!(!c.permits_code_preservation());
}
#[test]
fn synthetic_binding_is_strict_and_does_not_confer_owner_authority() {
    let mut v: Value = serde_json::from_str(&binding()).unwrap();
    v["lease"]["sourceOwnerEpoch"] = json!("not-a-v4-uuid");
    assert!(HistoryConsumer::new(&v.to_string()).is_err());
    let mut v: Value = serde_json::from_str(&binding()).unwrap();
    v["lease"]["targets"]
        .as_array_mut()
        .unwrap()
        .push(json!({"projectId":"different","taskId":"task-a"}));
    assert!(HistoryConsumer::new(&v.to_string()).is_err());
    assert!(!consumer().permits_code_preservation());
}
#[test]
fn equivalent_object_member_order_is_duplicate_but_serial_overflow_is_invalid() {
    let mut c = consumer();
    let v = observe(1);
    assert_eq!(ingest(&mut c, &v), Ok(Disposition::Observed));
    let mut reordered = v.clone();
    let map = reordered.as_object_mut().unwrap();
    let generation = map.remove("generation").unwrap();
    map.insert("generation".into(), generation);
    assert_eq!(ingest(&mut c, &reordered), Ok(Disposition::Duplicate));
    let mut max = observe(u64::MAX);
    assert_eq!(ingest(&mut c, &max), Ok(Disposition::Observed));
    max["sourceSerial"] = json!("18446744073709551616");
    assert!(ingest(&mut c, &max).is_err());
    assert_eq!(c.latest_serial(), Some(u64::MAX));
}
#[test]
fn pending_observation_is_not_current_and_cannot_preserve_code() {
    let mut c = consumer();
    let mut v = observe(1);
    v["observations"][0]["historyRevision"] = json!({"status":"pending","storeGeneration":STORE,"taskId":"task-a","databaseEpoch":0,"reason":"history-transaction-unsettled"});
    assert_eq!(ingest(&mut c, &v), Ok(Disposition::Unknown));
    assert!(!c.permits_code_preservation());
}
#[test]
fn json_numeric_spellings_match_javascript_safe_integer_semantics() {
    let mut c = consumer();
    assert_eq!(ingest(&mut c, &observe(1)), Ok(Disposition::Observed));
    let raw = retry(2, "1").to_string();
    let equivalent = raw
        .replacen("\"endpointVersion\":1", "\"endpointVersion\":1.0", 1)
        .replacen("\"version\":1", "\"version\":1e0", 1)
        .replacen("\"taskRevision\":0", "\"taskRevision\":0.0", 1);
    assert_ne!(raw, equivalent);
    assert_eq!(c.ingest(&equivalent), Ok(Disposition::Observed));
    assert_eq!(c.ingest(&raw), Ok(Disposition::Duplicate));
    for bad in [
        raw.replacen("\"endpointVersion\":1", "\"endpointVersion\":1.5", 1),
        raw.replacen(
            "\"taskRevision\":0",
            "\"taskRevision\":9007199254740992.0",
            1,
        ),
        raw.replacen("\"taskRevision\":0", "\"taskRevision\":1e400", 1),
        raw.replacen("\"taskRevision\":0", "\"taskRevision\":NaN", 1),
    ] {
        assert!(consumer().ingest(&bad).is_err());
    }
}
#[test]
fn older_retained_retry_parent_is_unlinked_when_a_newer_event_intervened() {
    let mut c = consumer();
    assert_eq!(ingest(&mut c, &observe(1)), Ok(Disposition::Observed));
    assert_eq!(ingest(&mut c, &observe(2)), Ok(Disposition::Observed));
    assert_eq!(
        ingest(&mut c, &retry(3, "1")),
        Ok(Disposition::Unlinked),
        "older retained parent does not prove immediate lineage"
    );
    assert_eq!(c.latest_serial(), Some(3));
    assert!(!c.permits_code_preservation());
    let mut direct = consumer();
    assert_eq!(ingest(&mut direct, &observe(1)), Ok(Disposition::Observed));
    assert_eq!(ingest(&mut direct, &observe(2)), Ok(Disposition::Observed));
    assert_eq!(
        ingest(&mut direct, &retry(3, "2")),
        Ok(Disposition::Observed)
    );
}

// Synthetic schema vectors only: this test adapter cannot admit an owner.
// The production implementation supplies inherent methods with these signatures.
trait UnifiedLedgerUnavailable {
    fn from_bind(request: &str, response: &str) -> Result<Self, history_revision::Rejected>
    where
        Self: Sized;
    fn ingest_response(
        &mut self,
        request: &str,
        response: &str,
    ) -> Result<Disposition, history_revision::Rejected>;
    fn unavailable(&self) -> bool;
}
impl UnifiedLedgerUnavailable for HistoryConsumer {
    fn from_bind(_: &str, _: &str) -> Result<Self, history_revision::Rejected> {
        Err(history_revision::Rejected)
    }
    fn ingest_response(
        &mut self,
        _: &str,
        _: &str,
    ) -> Result<Disposition, history_revision::Rejected> {
        Err(history_revision::Rejected)
    }
    fn unavailable(&self) -> bool {
        false
    }
}
fn vector(name: &str) -> Value {
    // The shared corpus intentionally contains invalid lone-surrogate cases.
    // Extract the one named positive object before JSON decoding, leaving all
    // malformed cases and the production raw parser completely unchanged.
    let corpus = include_str!("../../../../test/fixtures/native-history-revision-v1.json");
    let newline = if corpus.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let marker = format!("    {{{newline}      \"name\": \"{name}\",");
    let mut matches = corpus.match_indices(&marker);
    let (start, _) = matches.next().expect("named positive vector exists");
    assert!(matches.next().is_none(), "named vector must be unique");
    let tail = &corpus[start..];
    let boundary = format!("{newline}    }},{newline}    {{");
    let end = tail.find(&boundary).expect("positive vector boundary") + newline.len() + 5;
    let item: Value = serde_json::from_str(&tail[..end]).expect("positive vector is valid JSON");
    assert_eq!(item["name"], name);
    assert_eq!(item["valid"], true);
    item["value"].clone()
}
fn bound_vector_consumer() -> HistoryConsumer {
    HistoryConsumer::from_bind(
        &vector("request-bind").to_string(),
        &vector("response-bind").to_string(),
    )
    .unwrap()
}
#[test]
fn unified_source_vectors_share_one_ledger_and_exact_ack() {
    let mut c = bound_vector_consumer();
    assert_eq!(c.latest_serial(), Some(1));
    assert!(c.acknowledge("1").is_ok());
    for (method, serial) in [("observe", 2), ("readPage", 3)] {
        let req = vector(&format!("request-{method}"));
        let res = vector(&format!("response-{method}"));
        assert_eq!(
            c.ingest_response(&req.to_string(), &res.to_string()),
            Ok(Disposition::Observed)
        );
        assert_eq!(c.latest_serial(), Some(serial));
        assert!(c.acknowledge(&serial.to_string()).is_ok());
    }
    let mut event = observe(4);
    event["generation"] = json!("ordinary-history-source");
    assert_eq!(ingest(&mut c, &event), Ok(Disposition::Observed));
    assert_eq!(ingest(&mut c, &event), Ok(Disposition::Duplicate));
    assert!(c.acknowledge("4").is_ok());
    assert!(!c.permits_code_preservation());
}
#[test]
fn unified_rejects_foreign_response_and_duplicate_members_before_collapse() {
    let req = vector("request-observe");
    for field in ["requestId", "method", "generation", "leaseId"] {
        let mut c = bound_vector_consumer();
        let mut res = vector("response-observe");
        res[field] = json!("foreign");
        assert!(
            c.ingest_response(&req.to_string(), &res.to_string())
                .is_err(),
            "{field}"
        );
        assert_eq!(c.latest_serial(), Some(1));
    }
    let mut c = bound_vector_consumer();
    let raw = vector("response-observe").to_string().replacen(
        "\"sourceSerial\":\"2\"",
        "\"sourceSerial\":\"2\",\"sourceSerial\":\"2\"",
        1,
    );
    assert!(c.ingest_response(&req.to_string(), &raw).is_err());
}
#[test]
fn unified_late_unseen_serial_fences_without_rollback_or_ack() {
    let mut c = bound_vector_consumer();
    let page_req = vector("request-readPage");
    let page_res = vector("response-readPage");
    assert_eq!(
        c.ingest_response(&page_req.to_string(), &page_res.to_string()),
        Ok(Disposition::Observed)
    );
    let req = vector("request-observe");
    let res = vector("response-observe");
    assert!(c
        .ingest_response(&req.to_string(), &res.to_string())
        .is_err());
    assert_eq!(c.latest_serial(), Some(3));
    assert!(c.unavailable());
    assert!(c.acknowledge("2").is_err());
    assert!(!c.permits_code_preservation());
}

// The vector corpus contains independent page and body examples; make this
// pair consistent without claiming it was emitted by a real source.
fn synthetic_ticket_pair() -> (HistoryConsumer, Value, Value) {
    let mut c = bound_vector_consumer();
    let page_req = vector("request-readPage");
    let mut page = vector("response-readPage");
    page["result"]["page"]["messages"][0]["textPreview"] = json!("actual body");
    page["result"]["page"]["messages"][0]["previewIncomplete"] = json!(true);
    page["result"]["page"]["messages"][0]["totalUtf16Length"] = json!(12);
    assert_eq!(
        c.ingest_response(&page_req.to_string(), &page.to_string()),
        Ok(Disposition::Observed)
    );
    let req = vector("request-readBody");
    let mut first = vector("response-readBody");
    first["result"]["chunk"]["totalUtf16Length"] = json!(12);
    first["result"]["chunk"]["nextCursor"] = json!("cursor-1");
    (c, req, first)
}
#[test]
fn body_reply_must_match_issued_reference_stamp_and_binding() {
    for field in ["bodyBindingSha256", "totalUtf16Length", "offset"] {
        let (mut c, req, mut res) = synthetic_ticket_pair();
        match field {
            "bodyBindingSha256" => res["result"]["chunk"][field] = json!("b".repeat(64)),
            "totalUtf16Length" => res["result"]["chunk"][field] = json!(13),
            _ => {
                res["result"]["chunk"][field] = json!(1);
                res["result"]["chunk"]["nextCursor"] = Value::Null;
            }
        }
        assert!(
            c.ingest_response(&req.to_string(), &res.to_string())
                .is_err(),
            "{field}"
        );
        assert_eq!(c.latest_serial(), Some(3));
    }
    let (mut c, mut req, res) = synthetic_ticket_pair();
    req["params"]["bodyRef"] = json!("different-issued-reference");
    assert!(c
        .ingest_response(&req.to_string(), &res.to_string())
        .is_err());
}
#[test]
fn body_cursor_and_utf16_offset_follow_the_last_accepted_chunk() {
    let (mut c, req, first) = synthetic_ticket_pair();
    assert_eq!(
        c.ingest_response(&req.to_string(), &first.to_string()),
        Ok(Disposition::Observed)
    );
    let mut next_req = req.clone();
    next_req["requestId"] = json!("request-readBody-2");
    next_req["params"]["cursor"] = json!("wrong-cursor");
    let mut next = first.clone();
    next["requestId"] = json!("request-readBody-2");
    next["result"]["sourceSerial"] = json!("5");
    next["result"]["chunk"]["offset"] = json!(11);
    next["result"]["chunk"]["text"] = json!("x");
    next["result"]["chunk"]["nextCursor"] = Value::Null;
    next["result"]["chunk"]["chunkSha256"] =
        json!("2d711642b726b04401627ca9fbac32f5c8530fb1903cc4db02258717921a4881");
    assert!(c
        .ingest_response(&next_req.to_string(), &next.to_string())
        .is_err());
    next_req["params"]["cursor"] = json!("cursor-1");
    assert_eq!(
        c.ingest_response(&next_req.to_string(), &next.to_string()),
        Ok(Disposition::Observed)
    );
    assert_eq!(c.latest_serial(), Some(5));
}
#[test]
fn newer_source_observation_invalidates_old_page_body_ticket() {
    let (mut c, req, mut body) = synthetic_ticket_pair();
    let mut event = observe(4);
    event["generation"] = json!("ordinary-history-source");
    event["observations"][0]["historyRevision"]["taskRevision"] = json!(1);
    assert_eq!(ingest(&mut c, &event), Ok(Disposition::Observed));
    body["result"]["sourceSerial"] = json!("5");
    assert!(c
        .ingest_response(&req.to_string(), &body.to_string())
        .is_err());
    assert_eq!(c.latest_serial(), Some(4));
    assert!(c.acknowledge("5").is_err());
}
#[test]
fn later_serial_with_lower_h2_revision_fences_without_rollback() {
    let mut c = bound_vector_consumer();
    let mut newer = observe(2);
    newer["generation"] = json!("ordinary-history-source");
    newer["observations"][0]["historyRevision"]["taskRevision"] = json!(2);
    assert_eq!(ingest(&mut c, &newer), Ok(Disposition::Observed));
    let mut pending = observe(3);
    pending["generation"] = json!("ordinary-history-source");
    pending["observations"][0]["historyRevision"] = json!({"status":"pending","storeGeneration":STORE,"taskId":"task-a","databaseEpoch":0,"reason":"history-transaction-unsettled"});
    assert_eq!(ingest(&mut c, &pending), Ok(Disposition::Unknown));
    let mut older = observe(4);
    older["generation"] = json!("ordinary-history-source");
    older["observations"][0]["historyRevision"]["taskRevision"] = json!(1);
    assert!(ingest(&mut c, &older).is_err());
    assert_eq!(c.latest_serial(), Some(3));
    assert!(c.unavailable());
    assert!(c.acknowledge("4").is_err());
}

#[test]
fn idle_source_receipts_require_original_lease_exact_ack_and_immutable_session() {
    let target = json!({"projectId":"fixture-project-history","taskId":"fixture-history"});
    let generation = "fixture-generation";
    let stamp = json!({"status":"current","storeGeneration":STORE,"taskId":"fixture-history","taskRevision":0,"databaseEpoch":0});
    let request = |method: &str, n: u64, params: Value| json!({"protocol":2,"generation":generation,"contract":"native-code-history-v1","endpointVersion":1,"kind":"history.native.request","domain":"code-history","requestId":format!("idle-{n}"),"method":method,"leaseId":LEASE,"params":params});
    let response = |req: &Value, serial: u64, idle: Value| json!({"protocol":2,"generation":generation,"contract":"native-code-history-v1","endpointVersion":1,"kind":"history.native.response","domain":"code-history","requestId":req["requestId"],"method":req["method"],"leaseId":LEASE,"result":{"sourceSerial":serial.to_string(),"codeRevision":"0","idle":idle}});
    let binding = json!({"generation":generation,"lease":{"leaseId":LEASE,"sourceOwnerEpoch":OWNER,"storeGeneration":STORE,"targets":[target.clone()]}});
    let mut c = HistoryConsumer::new(&binding.to_string()).unwrap();
    let initial = json!({"protocol":2,"generation":generation,"contract":"native-code-history-v1","endpointVersion":1,"kind":"history.native.invalidated","domain":"code-history","leaseId":LEASE,"sourceSerial":"1","cause":{"kind":"history-observation"},"observations":[{"target":target,"historyRevision":stamp}]});
    c.ingest(&initial.to_string()).unwrap();
    c.acknowledge("1").unwrap();
    let start = request(
        "idleStart",
        2,
        json!({"target":target,"expectedHistoryRevision":stamp,"expectedCodeRevision":"0","loadedIdsSha256":"a".repeat(64),"loadedContentSha256":"b".repeat(64)}),
    );
    let started = json!({
        "sessionId":"44444444-4444-4444-8444-444444444444","state":"started",
        "sourceOwner":{"id":"original-source","generation":generation,"pid":123},
        "leaseId":LEASE,"sourceOwnerEpoch":OWNER,"target":target,"historyRevision":stamp,"codeRevision":"0",
        "planSha256":"c".repeat(64),"phaseId":"idle-phase","selection":"original-selection",
        "retainedCount":10000,"ordinalScope":"sealed-corpus-zero-based","firstOrdinal":0,"lastOrdinal":9999,
        "corpusSha256":"d".repeat(64),"retainedContentSha256":"e".repeat(64),
        "loadedCount":600,"loadedFirstId":"message-09400","loadedLastId":"message-09999","loadedIdsSha256":"a".repeat(64),"loadedContentSha256":"b".repeat(64),
        "activeRuntimeCount":0,"controllerStreamTasks":0,"startedAtMs":1000,"observedAtMs":1000,"elapsedMs":0,"durationMs":120000
    });
    assert!(c.validate_request_value(&start).is_ok());
    for (key, value) in [
        ("loadedCount", json!(599)),
        ("activeRuntimeCount", json!(1)),
        ("leaseId", json!("55555555-5555-4555-8555-555555555555")),
        ("extraAuthority", json!(true)),
    ] {
        let mut bad = started.clone();
        bad[key] = value;
        assert!(c
            .ingest_response(&start.to_string(), &response(&start, 2, bad).to_string())
            .is_err());
    }
    assert_eq!(
        c.ingest_response(
            &start.to_string(),
            &response(&start, 2, started.clone()).to_string()
        ),
        Ok(Disposition::Observed)
    );
    assert!(c.idle_receipt().is_none(), "response is not an ACK");
    c.acknowledge("2").unwrap();
    assert_eq!(
        c.idle_receipt().unwrap().state,
        history_revision::IdleSourceState::Started
    );
    let mut unrelated = initial.clone();
    unrelated["sourceSerial"] = json!("3");
    c.ingest(&unrelated.to_string()).unwrap();
    c.acknowledge("3").unwrap();
    assert!(
        c.idle_receipt().is_some(),
        "unrelated H3 ACK does not revoke acknowledged idle receipt"
    );
    assert!(
        c.validate_request_value(&start).is_err(),
        "second start is refused"
    );
    let wrong = request(
        "idleObserve",
        3,
        json!({"sessionId":"55555555-5555-4555-8555-555555555555"}),
    );
    assert!(c.validate_request_value(&wrong).is_err());
    let observe = request("idleObserve", 3, json!({"sessionId":started["sessionId"]}));
    let mut observed = started.clone();
    observed["state"] = json!("observed");
    observed["observedAtMs"] = json!(120999);
    observed["elapsedMs"] = json!(119999);
    let mut changed = observed.clone();
    changed["loadedContentSha256"] = json!("f".repeat(64));
    assert!(c
        .ingest_response(
            &observe.to_string(),
            &response(&observe, 4, changed).to_string()
        )
        .is_err());
    assert_eq!(
        c.ingest_response(
            &observe.to_string(),
            &response(&observe, 4, observed.clone()).to_string()
        ),
        Ok(Disposition::Observed)
    );
    assert!(c.idle_receipt().is_none());
    c.acknowledge("4").unwrap();
    let end = request("idleEnd", 4, json!({"sessionId":started["sessionId"]}));
    let mut ended = observed;
    ended["state"] = json!("ended");
    assert!(
        c.ingest_response(
            &end.to_string(),
            &response(&end, 5, ended.clone()).to_string()
        )
        .is_err(),
        "source time threshold enforced"
    );
    ended["observedAtMs"] = json!(121000);
    ended["elapsedMs"] = json!(120000);
    assert_eq!(
        c.ingest_response(&end.to_string(), &response(&end, 5, ended).to_string()),
        Ok(Disposition::Observed)
    );
    c.acknowledge("5").unwrap();
    assert_eq!(
        c.idle_receipt().unwrap().state,
        history_revision::IdleSourceState::Ended
    );
    assert!(
        c.validate_request_value(&observe).is_err(),
        "ended session cannot observe again"
    );
}
