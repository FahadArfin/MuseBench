//! Synthetic leaf fixtures only: no trusted producer, native UI, or runtime acceptance.
#[path = "../src/continuation_measurement_contract.rs"]
mod continuation_measurement_contract;
#[path = "../src/continuation_measurement_transport.rs"]
mod continuation_measurement_transport;
use continuation_measurement_contract::{TrustedMeasurementBinding, ValidatedMeasurementPlan};
use continuation_measurement_transport::{MeasurementTransport, PhaseBinding, State};
use musebench_platform::profile::{PhaseReceiptSlot as Slot, PilotProfile};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::PathBuf,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn plan(id: &str) -> ValidatedMeasurementPlan {
    let values: Value = serde_json::from_str(include_str!(
        "fixtures/continuation_measurement_contract2.json"
    ))
    .unwrap();
    let text = values["runs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["id"] == id)
        .unwrap()["canonicalPlan"]
        .as_str()
        .unwrap();
    let trust = TrustedMeasurementBinding {
        session_id: "20261109-0000-4000-8000-000000000001".into(),
        target: "native".into(),
        source_sha256: "a".repeat(64),
        artifact_sha256: "b".repeat(64),
        corpus_sha256: "c".repeat(64),
        preparation_sha256: "d".repeat(64),
        plan_sha256: hash(text.as_bytes()),
    };
    ValidatedMeasurementPlan::parse(text.as_bytes(), &trust).unwrap()
}
fn binding(p: &ValidatedMeasurementPlan) -> PhaseBinding {
    PhaseBinding {
        contract_id: "continuation-measurement-v3-contract-2".into(),
        contract_sha256: "8990826feec9b51da304b315a2e71b606e6d56dd9e2bcfbdacb64f98f141ec1e".into(),
        source_policy_id: "code-source-v3-guard4-cadence250-policy-1".into(),
        source_policy_sha256: "f179b320c2c24052d9c7e3067499f7e7c5393dcf3874b994082372ccf377ebe3"
            .into(),
        session_id: "20261109-0000-4000-8000-000000000001".into(),
        target: "native".into(),
        phase_id: "synthetic-phase".into(),
        plan_sha256: p.plan_sha256().into(),
        plan_file_sha256: "994b45f8217d38c5d0bc41e973c7f727698ef9a9e848554baf6de50fd94f4063".into(),
        source_owner_id: "synthetic-source".into(),
        source_generation: "synthetic-source-generation".into(),
        source_pid: 6712,
        app_owner_id: "synthetic-app".into(),
        app_generation: "synthetic-app-generation".into(),
        app_pid: 456,
        app_created_at: "2026-11-10T00:00:00.000Z".into(),
    }
}
struct Fixture {
    root: PathBuf,
    data: PathBuf,
    phase: PathBuf,
}
impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "muse-transport-{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let data = root.join("profiles/run");
        fs::create_dir_all(&data).unwrap();
        fs::write(root.join(".musebench-rust-pilot-fixture.json"),br#"{"schemaVersion":1,"purpose":"MuseBench disposable Rust migration fixture","seed":20261105}"#).unwrap();
        let phase = data.join("continuation-phase-v3");
        fs::create_dir(&phase).unwrap();
        Self { root, data, phase }
    }
    fn owner(&self) -> Arc<PilotProfile> {
        Arc::new(PilotProfile::open(&self.root, &self.data).unwrap())
    }
    fn source(&self, name: &str, bytes: &[u8]) {
        fs::write(self.phase.join(format!("{name}.json")), bytes).unwrap();
        fs::write(self.phase.join(format!("{name}.json.ready")), []).unwrap();
    }
}
fn wire(
    binding: &PhaseBinding,
    kind: &str,
    seq: u64,
    previous: Option<&str>,
    elapsed: Value,
    payload: Value,
) -> Vec<u8> {
    let mut bytes=serde_json::to_vec(&json!({"schemaVersion":1,"scope":"continuation-source-phase-v3","kind":kind,"binding":binding,"sequence":seq,"predecessorSha256":previous,"sourceElapsedMs":elapsed,"payload":payload})).unwrap();
    bytes.push(b'\n');
    bytes
}
fn history() -> Value {
    json!({"status":"unavailable","reason":"task-specific-history-revision-unavailable"})
}
fn armed(b: &PhaseBinding) -> Vec<u8> {
    wire(
        b,
        "armed",
        1,
        None,
        Value::Null,
        json!({"streamTaskIds":["fixture-stream-0","fixture-stream-1","fixture-stream-2","fixture-stream-3"],"emittedChunks":[0,0,0,0],"fixedHistoryBinding":history(),"runtimeAcceptance":false}),
    )
}
const CAPTURE_ARMED: &str = concat!(
    r#"{"schemaVersion":1,"scope":"continuation-source-phase-v3","kind":"armed","binding":{"contractId":"continuation-measurement-v3-contract-2","contractSha256":"8990826feec9b51da304b315a2e71b606e6d56dd9e2bcfbdacb64f98f141ec1e","sourcePolicyId":"code-source-v3-guard4-cadence250-policy-1","sourcePolicySha256":"f179b320c2c24052d9c7e3067499f7e7c5393dcf3874b994082372ccf377ebe3","sessionId":"20261109-0000-4000-8000-000000000001","target":"native","phaseId":"synthetic-phase","planSha256":"00941b18e8c5ff07dc55148e999c2bf307fcdac6fab379089b8f92e6ab870ee9","planFileSha256":"994b45f8217d38c5d0bc41e973c7f727698ef9a9e848554baf6de50fd94f4063","sourceOwnerId":"synthetic-source","sourceGeneration":"synthetic-source-generation","sourcePid":6712,"appOwnerId":"synthetic-app","appGeneration":"synthetic-app-generation","appPid":456,"appCreatedAt":"2026-11-10T00:00:00.000Z"},"sequence":1,"predecessorSha256":null,"sourceElapsedMs":null,"payload":{"streamTaskIds":["fixture-stream-0","fixture-stream-1","fixture-stream-2","fixture-stream-3"],"emittedChunks":[0,0,0,0],"fixedHistoryBinding":{"status":"unavailable","reason":"task-specific-history-revision-unavailable"},"runtimeAcceptance":false}}"#,
    "\n"
);
const CAPTURE_READY: &str = concat!(
    r#"{"schemaVersion":1,"scope":"continuation-source-phase-v3","kind":"ui-ready","binding":{"contractId":"continuation-measurement-v3-contract-2","contractSha256":"8990826feec9b51da304b315a2e71b606e6d56dd9e2bcfbdacb64f98f141ec1e","sourcePolicyId":"code-source-v3-guard4-cadence250-policy-1","sourcePolicySha256":"f179b320c2c24052d9c7e3067499f7e7c5393dcf3874b994082372ccf377ebe3","sessionId":"20261109-0000-4000-8000-000000000001","target":"native","phaseId":"synthetic-phase","planSha256":"00941b18e8c5ff07dc55148e999c2bf307fcdac6fab379089b8f92e6ab870ee9","planFileSha256":"994b45f8217d38c5d0bc41e973c7f727698ef9a9e848554baf6de50fd94f4063","sourceOwnerId":"synthetic-source","sourceGeneration":"synthetic-source-generation","sourcePid":6712,"appOwnerId":"synthetic-app","appGeneration":"synthetic-app-generation","appPid":456,"appCreatedAt":"2026-11-10T00:00:00.000Z"},"sequence":1,"predecessorSha256":null,"sourceReceiptSha256":"37bcb92bab46d89ed3d57f1dcffa7870491283c9672ae60532e11b78e76ef7ba","payload":{"readinessReceiptSha256":"cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc"}}"#,
    "\n"
);
const CAPTURE_ACTIVE: &str = concat!(
    r#"{"schemaVersion":1,"scope":"continuation-source-phase-v3","kind":"active","binding":{"contractId":"continuation-measurement-v3-contract-2","contractSha256":"8990826feec9b51da304b315a2e71b606e6d56dd9e2bcfbdacb64f98f141ec1e","sourcePolicyId":"code-source-v3-guard4-cadence250-policy-1","sourcePolicySha256":"f179b320c2c24052d9c7e3067499f7e7c5393dcf3874b994082372ccf377ebe3","sessionId":"20261109-0000-4000-8000-000000000001","target":"native","phaseId":"synthetic-phase","planSha256":"00941b18e8c5ff07dc55148e999c2bf307fcdac6fab379089b8f92e6ab870ee9","planFileSha256":"994b45f8217d38c5d0bc41e973c7f727698ef9a9e848554baf6de50fd94f4063","sourceOwnerId":"synthetic-source","sourceGeneration":"synthetic-source-generation","sourcePid":6712,"appOwnerId":"synthetic-app","appGeneration":"synthetic-app-generation","appPid":456,"appCreatedAt":"2026-11-10T00:00:00.000Z"},"sequence":2,"predecessorSha256":"37bcb92bab46d89ed3d57f1dcffa7870491283c9672ae60532e11b78e76ef7ba","sourceElapsedMs":100.25,"payload":{"readyRequestSha256":"9ec5814f0947e2d9b0161c195644a84b52f34a49b23da8c5163a3c1cae71ec43","firstPayloadAtMs":[0,100.25,100.25,100.25],"streams":[{"taskId":"fixture-stream-0","bodyId":"runtime:stream-chat-0","chunks":2,"firstPayloadAtMs":0,"lastPayloadAtMs":100.25,"maxGapMs":100.25,"textSha256":"003e49c67495cb1f0fd11a791d36220690fb337d2e493f8275bbf365b036fceb","utf8Bytes":62,"recordRevision":"8b4efeaa77be66698e105f9ccd96943f4f59ab6d8e529a5810cf379d7f190f3c"},{"taskId":"fixture-stream-1","bodyId":"runtime:stream-chat-1","chunks":1,"firstPayloadAtMs":100.25,"lastPayloadAtMs":100.25,"maxGapMs":100.25,"textSha256":"7f17d055f8d82d1ac396da7ad28901d94d2decca0a0f9ed7fde92c0b97b6bd18","utf8Bytes":81,"recordRevision":"a3ddd31bd051011efb5af358f47e5c47392f9cc742fe7420039d7a884f4708b3"},{"taskId":"fixture-stream-2","bodyId":"runtime:stream-chat-2","chunks":1,"firstPayloadAtMs":100.25,"lastPayloadAtMs":100.25,"maxGapMs":100.25,"textSha256":"d5ca490deef9dcad9e7b92e5588de974105c15306a32c383c40446fa814a7567","utf8Bytes":81,"recordRevision":"c3c96a3b196d653d1347e7a426f2177818ec1010f93f1c6092719abbe203d2ba"},{"taskId":"fixture-stream-3","bodyId":"runtime:stream-chat-3","chunks":1,"firstPayloadAtMs":100.25,"lastPayloadAtMs":100.25,"maxGapMs":100.25,"textSha256":"9800702482237528260fd37836a6b840cffd94f91c89041f8411b34021ac493d","utf8Bytes":126,"recordRevision":"83e406a4c929f565c348a063d74fba4aca103f152cbd6d729c830d81d9d095e9"}],"fixedHistoryBinding":{"status":"unavailable","reason":"task-specific-history-revision-unavailable"}}}"#,
    "\n"
);
// Derived synthetic variations retain the real source-captured stream payload; only binding/lineage is adapted.
fn streams() -> Value {
    serde_json::from_str::<Value>(CAPTURE_ACTIVE).unwrap()["payload"]["streams"].clone()
}
fn active(b: &PhaseBinding, predecessor: &str, ready_hash: &str) -> Vec<u8> {
    wire(
        b,
        "active",
        2,
        Some(predecessor),
        json!(100.25),
        json!({"readyRequestSha256":ready_hash,"firstPayloadAtMs":[0,100.25,100.25,100.25],"streams":streams(),"fixedHistoryBinding":history()}),
    )
}
fn driver(
    id: &str,
) -> (
    Fixture,
    Arc<PilotProfile>,
    PhaseBinding,
    MeasurementTransport,
) {
    let f = Fixture::new();
    let owner = f.owner();
    let p = plan(id);
    let b = binding(&p);
    let t = MeasurementTransport::synthetic(owner.clone(), p, b.clone()).unwrap();
    (f, owner, b, t)
}
fn to_running(
    id: &str,
) -> (
    Fixture,
    Arc<PilotProfile>,
    PhaseBinding,
    MeasurementTransport,
    Instant,
    Vec<u8>,
) {
    let (f, owner, b, mut t) = driver(id);
    let a = armed(&b);
    t.observe_fixture(Slot::Armed, Some(&a)).unwrap();
    let ready = t.ready_fixture(&"c".repeat(64)).unwrap();
    let active = active(&b, &hash(&a), &hash(&ready));
    t.observe_fixture(Slot::Active, Some(&active)).unwrap();
    let origin = Instant::now();
    let started = t.start_fixture(origin, &"d".repeat(64)).unwrap();
    (f, owner, b, t, origin, started)
}

#[test]
fn guarded_plan_only_and_binding_must_match_closed_policy() {
    let f = Fixture::new();
    let owner = f.owner();
    let p = plan("full120s-code-idle120");
    assert!(MeasurementTransport::synthetic(owner.clone(), p.clone(), binding(&p)).is_err());
    let p = plan("full120s-code-active120");
    let mut b = binding(&p);
    b.source_policy_sha256 = "0".repeat(64);
    assert!(MeasurementTransport::synthetic(owner, p, b).is_err());
}
#[test]
fn armed_ready_active_and_start_have_exact_causal_hash_lineage() {
    let (_f, _owner, _b, mut t) = driver("full120s-code-active120");
    assert!(t.ready_fixture(&"c".repeat(64)).is_err());
    let (_f, _owner, b, mut t) = driver("full120s-code-active120");
    let a = armed(&b);
    t.observe_fixture(Slot::Armed, Some(&a)).unwrap();
    let ready = t.ready_fixture(&"c".repeat(64)).unwrap();
    let r: Value = serde_json::from_slice(&ready).unwrap();
    assert_eq!(r["sourceReceiptSha256"], hash(&a));
    assert_eq!(r["payload"]["readinessReceiptSha256"], "c".repeat(64));
    let active = active(&b, &hash(&a), &hash(&ready));
    t.observe_fixture(Slot::Active, Some(&active)).unwrap();
    let origin = Instant::now();
    let started = t.start_fixture(origin, &"d".repeat(64)).unwrap();
    let s: Value = serde_json::from_slice(&started).unwrap();
    assert_eq!(s["sourceReceiptSha256"], hash(&active));
    assert_eq!(s["predecessorSha256"], hash(&ready));
    assert_eq!(s["payload"]["uiElapsedMs"], 0);
    assert!(t.start_fixture(origin, &"d".repeat(64)).is_err());
}
#[test]
fn end_uses_full_precision_deadline_and_actual_elapsed() {
    for (id, ms) in [
        ("full120s-code-active120", 125000u64),
        ("diagnostic30s-code-active120", 35000u64),
    ] {
        let (_f, _o, _b, mut t, origin, started) = to_running(id);
        let ended = t
            .end_fixture(origin + Duration::from_millis(ms), &"e".repeat(64))
            .unwrap();
        let v: Value = serde_json::from_slice(&ended).unwrap();
        assert_eq!(v["predecessorSha256"], hash(&started));
        assert_eq!(v["payload"]["uiElapsedMs"].as_f64(), Some(ms as f64));
        let (_f, _o, _b, mut late, origin, _) = to_running(id);
        assert!(late
            .end_fixture(
                origin + Duration::from_millis(ms) + Duration::from_nanos(1),
                &"e".repeat(64)
            )
            .is_err());
    }
}
#[test]
fn leaf_action_fence_uses_exact_cutoff_without_claiming_ledger_integration() {
    let (_f, _o, _b, mut t, origin, _) = to_running("diagnostic30s-code-active120");
    assert!(t
        .action_fixture(origin + Duration::from_millis(29999))
        .is_ok());
    assert!(t
        .action_fixture(origin + Duration::from_millis(30000))
        .is_err());
    assert!(t
        .action_fixture(origin + Duration::from_millis(30001))
        .is_err());
}

#[test]
fn rejects_duplicate_unknown_binding_and_malformed_armed_fields() {
    let (_f, _owner, b, _) = driver("full120s-code-active120");
    let original = armed(&b);
    let text = String::from_utf8(original.clone()).unwrap();
    let duplicate = text
        .replacen(
            "\"schemaVersion\":1",
            "\"schemaVersion\":1,\"schemaVersion\":1",
            1,
        )
        .into_bytes();
    let mut extra: Value = serde_json::from_slice(&original).unwrap();
    extra["payload"]["unexpected"] = json!(true);
    let mut wrong: Value = serde_json::from_slice(&original).unwrap();
    wrong["binding"]["sourcePid"] = json!(999);
    let mut bad_array: Value = serde_json::from_slice(&original).unwrap();
    bad_array["payload"]["emittedChunks"] = json!([0, 0, 0]);
    let mut nonnull: Value = serde_json::from_slice(&original).unwrap();
    nonnull["sourceElapsedMs"] = json!(0.0);
    for bytes in [
        duplicate,
        serde_json::to_vec(&extra).unwrap(),
        serde_json::to_vec(&wrong).unwrap(),
        serde_json::to_vec(&bad_array).unwrap(),
        serde_json::to_vec(&nonnull).unwrap(),
    ] {
        let (_f, _o, _b, mut t) = driver("full120s-code-active120");
        assert!(t.observe_fixture(Slot::Armed, Some(&bytes)).is_err());
        assert_eq!(t.snapshot().state, State::Failed);
    }
}
#[test]
fn admitted_bytes_and_marker_are_immutable() {
    let (_f, _o, b, mut t) = driver("full120s-code-active120");
    let a = armed(&b);
    t.observe_fixture(Slot::Armed, Some(&a)).unwrap();
    t.observe_fixture(Slot::Armed, Some(&a)).unwrap();
    assert!(t.observe_fixture(Slot::Armed, None).is_err());
    assert_eq!(t.snapshot().state, State::Failed);
    let (_f, _o, b, mut t) = driver("full120s-code-active120");
    let a = armed(&b);
    t.observe_fixture(Slot::Armed, Some(&a)).unwrap();
    let mut altered = a.clone();
    altered.push(b' ');
    assert!(t.observe_fixture(Slot::Armed, Some(&altered)).is_err());
}
#[test]
fn null_pre_release_failure_is_preserved_and_never_accepts_later_success() {
    let (_f, _o, b, mut t) = driver("full120s-code-active120");
    let a = armed(&b);
    t.observe_fixture(Slot::Armed, Some(&a)).unwrap();
    let fail = wire(
        &b,
        "failure",
        2,
        Some(&hash(&a)),
        Value::Null,
        json!({"reason":"fixture failure","pending":null,"runtimeAcceptance":false}),
    );
    t.observe_fixture(Slot::Failure, Some(&fail)).unwrap();
    assert_eq!(t.snapshot().state, State::Failed);
    assert!(t.ready_fixture(&"c".repeat(64)).is_err());
}
#[test]
fn future_sequence_stays_bounded_pending_and_conflicts_fail() {
    let (_f, _o, b, mut t) = driver("diagnostic30s-code-active120");
    let a = armed(&b);
    let future = wire(
        &b,
        "failure",
        2,
        Some(&hash(&a)),
        Value::Null,
        json!({"reason":"fixture failure","pending":null,"runtimeAcceptance":false}),
    );
    t.observe_fixture(Slot::Failure, Some(&future)).unwrap();
    assert_eq!(t.snapshot().source_sequence, 0);
    assert_eq!(t.snapshot().future_count, 1);
    t.observe_fixture(Slot::Armed, Some(&a)).unwrap();
    assert_eq!(t.snapshot().state, State::Failed);
    assert_eq!(t.snapshot().source_sequence, 2);
    let (_f, _o, b, mut t) = driver("diagnostic30s-code-active120");
    let a = armed(&b);
    let bad = wire(
        &b,
        "failure",
        2,
        Some(&"0".repeat(64)),
        Value::Null,
        json!({"reason":"fixture failure","pending":null,"runtimeAcceptance":false}),
    );
    t.observe_fixture(Slot::Failure, Some(&bad)).unwrap();
    assert!(t.observe_fixture(Slot::Armed, Some(&a)).is_err());
}
#[test]
fn actual_worker_reads_fixed_platform_files_and_keeps_the_profile_lease() {
    let (f, owner, b, mut t) = driver("full120s-code-active120");
    let a = armed(&b);
    f.source("armed", &a);
    let now = Instant::now();
    assert!(t
        .try_read(Slot::Armed, now, now + Duration::from_secs(2))
        .is_ok());
    t.settle_fixture(now, Duration::from_secs(5)).unwrap();
    assert_eq!(t.snapshot().state, State::AwaitActive);
    assert_eq!(t.snapshot().source_sequence, 1);
    assert!(PilotProfile::open(&f.root, &f.data).is_err());
    assert!(Arc::strong_count(&owner) >= 2);
}
#[test]
fn stop_fences_new_operations_and_retains_owner() {
    let (f, owner, _b, mut t) = driver("full120s-code-active120");
    t.stop();
    let now = Instant::now();
    assert!(t
        .try_read(Slot::Armed, now, now + Duration::from_secs(1))
        .is_err());
    assert_eq!(t.snapshot().state, State::Stopped);
    assert!(Arc::strong_count(&owner) >= 2);
    assert!(PilotProfile::open(&f.root, &f.data).is_err());
}

#[test]
fn exact_json_byte_bound_is_applied_before_parsing() {
    let (_f, _o, b, mut t) = driver("full120s-code-active120");
    let mut a = armed(&b);
    a.pop();
    a.resize(16383, b' ');
    a.push(b'\n');
    assert_eq!(a.len(), 16384);
    t.observe_fixture(Slot::Armed, Some(&a)).unwrap();
    assert_eq!(t.snapshot().source_sequence, 1);
    let (_f, _o, _b, mut t) = driver("full120s-code-active120");
    a.push(b' ');
    assert!(t.observe_fixture(Slot::Armed, Some(&a)).is_err());
}
#[test]
fn active_requires_four_observed_streams_and_released_null_is_rejected() {
    let (_f, _o, b, mut t) = driver("full120s-code-active120");
    let a = armed(&b);
    t.observe_fixture(Slot::Armed, Some(&a)).unwrap();
    let ready = t.ready_fixture(&"c".repeat(64)).unwrap();
    let bytes = active(&b, &hash(&a), &hash(&ready));
    let mut bad: Value = serde_json::from_slice(&bytes).unwrap();
    bad["payload"]["streams"][3]["textSha256"] = Value::Null;
    assert!(t
        .observe_fixture(Slot::Active, Some(&serde_json::to_vec(&bad).unwrap()))
        .is_err());
    let (_f, _o, b, mut t) = driver("full120s-code-active120");
    let a = armed(&b);
    t.observe_fixture(Slot::Armed, Some(&a)).unwrap();
    let ready = t.ready_fixture(&"c".repeat(64)).unwrap();
    let act = active(&b, &hash(&a), &hash(&ready));
    t.observe_fixture(Slot::Active, Some(&act)).unwrap();
    let failure = wire(
        &b,
        "failure",
        3,
        Some(&hash(&act)),
        Value::Null,
        json!({"reason":"late failure","pending":null,"runtimeAcceptance":false}),
    );
    assert!(t.observe_fixture(Slot::Failure, Some(&failure)).is_err());
}
#[test]
fn held_worker_timeout_and_stop_retain_actual_operation_and_owner() {
    use std::sync::mpsc::sync_channel;
    let (f, owner, b, mut t) = driver("full120s-code-active120");
    f.source("armed", &armed(&b));
    let (entered_tx, entered_rx) = sync_channel(1);
    let (release_tx, release_rx) = sync_channel(1);
    struct ReleaseOnDrop(Option<std::sync::mpsc::SyncSender<()>>);
    impl Drop for ReleaseOnDrop {
        fn drop(&mut self) {
            if let Some(tx) = self.0.take() {
                let _ = tx.try_send(());
            }
        }
    }
    let mut release_guard = ReleaseOnDrop(Some(release_tx));
    t.gate_next_fixture(entered_tx, release_rx);
    let origin = Instant::now();
    let deadline = origin + Duration::from_millis(10);
    t.try_read(Slot::Armed, origin, deadline).unwrap();
    entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(t.snapshot().operation_pending);
    assert!(t.snapshot().retains_worker);
    assert!(t.poll(deadline).is_ok());
    assert!(t.poll(deadline + Duration::from_nanos(1)).is_err());
    assert_eq!(t.snapshot().state, State::Unknown);
    assert!(t.snapshot().operation_pending);
    t.stop();
    assert!(t
        .try_read(Slot::Active, deadline, deadline + Duration::from_secs(1))
        .is_err());
    assert!(Arc::strong_count(&owner) >= 2);
    assert!(PilotProfile::open(&f.root, &f.data).is_err());
    release_guard.0.take().unwrap().try_send(()).unwrap();
    let _ = t.settle_fixture(deadline + Duration::from_secs(1), Duration::from_secs(5));
    assert_eq!(t.snapshot().state, State::Unknown);
    assert!(!t.snapshot().operation_pending);
    assert!(Arc::strong_count(&owner) >= 2);
}

#[test]
fn actual_worker_publishes_ready_through_fixed_platform_slot() {
    let (f, _owner, b, mut t) = driver("full120s-code-active120");
    let a = armed(&b);
    t.observe_fixture(Slot::Armed, Some(&a)).unwrap();
    let now = Instant::now();
    t.try_publish_ready_fixture(&"c".repeat(64), now, now + Duration::from_secs(2))
        .unwrap();
    t.settle_fixture(now, Duration::from_secs(5)).unwrap();
    let raw = fs::read(f.phase.join("ui-ready.json")).unwrap();
    let value: Value = serde_json::from_slice(&raw).unwrap();
    assert_eq!(
        value,
        json!({"schemaVersion":1,"scope":"continuation-source-phase-v3","kind":"ui-ready","binding":b,"sequence":1,"predecessorSha256":null,"sourceReceiptSha256":hash(&a),"payload":{"readinessReceiptSha256":"c".repeat(64)}})
    );
    assert!(!raw.is_empty() && raw.len() <= 16384 && raw.ends_with(b"\n"));
    assert_eq!(
        fs::metadata(f.phase.join("ui-ready.json.ready"))
            .unwrap()
            .len(),
        0
    );
}
#[test]
fn diagnostic_later_checkpoint_is_never_repurposed() {
    let (_f, _o, b, mut t) = driver("diagnostic30s-code-active120");
    let bytes = wire(
        &b,
        "checkpoint-03",
        4,
        Some(&"a".repeat(64)),
        json!(40000.25),
        json!({"index":3,"startMs":30000,"endMs":40000,"observedThroughMs":40000,"cumulativeSamples":1,"observationDigest":"a".repeat(64),"lastObservationAtMs":40000.0,"streams":streams(),"fixedHistoryBinding":history()}),
    );
    assert!(t
        .observe_fixture(Slot::Checkpoint(3), Some(&bytes))
        .is_err());
    assert_eq!(t.snapshot().state, State::Failed);
}

#[test]
fn actual_worker_consumes_exact_captured_source_records_and_captured_ready_lineage() {
    let (f, _owner, b, mut t) = driver("full120s-code-active120");
    assert_eq!(
        hash(CAPTURE_ARMED.as_bytes()),
        "37bcb92bab46d89ed3d57f1dcffa7870491283c9672ae60532e11b78e76ef7ba"
    );
    assert_eq!(
        hash(CAPTURE_READY.as_bytes()),
        "9ec5814f0947e2d9b0161c195644a84b52f34a49b23da8c5163a3c1cae71ec43"
    );
    assert_eq!(
        hash(CAPTURE_ACTIVE.as_bytes()),
        "e461f597021f3487e69c068dba14bcee3dc6b301fee03b83829a99af1798493c"
    );
    let captured: Value = serde_json::from_str(CAPTURE_ARMED).unwrap();
    assert_eq!(captured["binding"], serde_json::to_value(&b).unwrap());
    f.source("armed", CAPTURE_ARMED.as_bytes());
    let now = Instant::now();
    let deadline = now + Duration::from_secs(2);
    t.try_read(Slot::Armed, now, deadline).unwrap();
    t.settle_fixture(now, Duration::from_secs(5)).unwrap();
    assert_eq!(t.snapshot().state, State::AwaitActive);
    // Test-only seam uses the real fixed-file worker and the same request parser/state;
    // the bytes and PID are captured synthetic evidence, not trusted production input.
    t.publish_captured_ready_fixture(CAPTURE_READY.as_bytes(), now, deadline)
        .unwrap();
    t.settle_fixture(now, Duration::from_secs(5)).unwrap();
    assert_eq!(
        fs::read(f.phase.join("ui-ready.json")).unwrap(),
        CAPTURE_READY.as_bytes()
    );
    assert_eq!(
        fs::metadata(f.phase.join("ui-ready.json.ready"))
            .unwrap()
            .len(),
        0
    );
    f.source("active", CAPTURE_ACTIVE.as_bytes());
    t.try_read(Slot::Active, now, deadline).unwrap();
    t.settle_fixture(now, Duration::from_secs(5)).unwrap();
    assert_eq!(t.snapshot().source_sequence, 2);
    let origin = Instant::now();
    let started = t.start_fixture(origin, &"d".repeat(64)).unwrap();
    let v: Value = serde_json::from_slice(&started).unwrap();
    assert_eq!(v["sourceReceiptSha256"], hash(CAPTURE_ACTIVE.as_bytes()));
    assert_eq!(v["predecessorSha256"], hash(CAPTURE_READY.as_bytes()));
    assert_eq!(v["payload"]["uiElapsedMs"], 0);
}

#[test]
fn field_order_is_not_identity_but_predecessor_hashes_raw_bytes() {
    let (_f, _o, _b, mut first) = driver("full120s-code-active120");
    let (_f, _o, _b, mut second) = driver("full120s-code-active120");
    let original = CAPTURE_ARMED.as_bytes();
    let reordered = CAPTURE_ARMED
        .replacen(
            "{\"schemaVersion\":1,\"scope\":\"continuation-source-phase-v3\",",
            "{\"scope\":\"continuation-source-phase-v3\",\"schemaVersion\":1,",
            1,
        )
        .into_bytes();
    assert_eq!(
        serde_json::from_slice::<Value>(original).unwrap(),
        serde_json::from_slice::<Value>(&reordered).unwrap()
    );
    assert_ne!(hash(original), hash(&reordered));
    first.observe_fixture(Slot::Armed, Some(original)).unwrap();
    second
        .observe_fixture(Slot::Armed, Some(&reordered))
        .unwrap();
    let first_ready = first.ready_fixture(&"c".repeat(64)).unwrap();
    let second_ready = second.ready_fixture(&"c".repeat(64)).unwrap();
    let a: Value = serde_json::from_slice(&first_ready).unwrap();
    let b: Value = serde_json::from_slice(&second_ready).unwrap();
    assert_eq!(a["sourceReceiptSha256"], hash(original));
    assert_eq!(b["sourceReceiptSha256"], hash(&reordered));
}

#[test]
fn actual_worker_reobservation_rejects_removed_admitted_marker() {
    let (f, _o, _b, mut t) = driver("full120s-code-active120");
    f.source("armed", CAPTURE_ARMED.as_bytes());
    let now = Instant::now();
    let deadline = now + Duration::from_secs(2);
    t.try_read(Slot::Armed, now, deadline).unwrap();
    t.settle_fixture(now, Duration::from_secs(5)).unwrap();
    fs::remove_file(f.phase.join("armed.json.ready")).unwrap();
    t.try_read(Slot::Armed, now, deadline).unwrap();
    assert!(t.settle_fixture(now, Duration::from_secs(5)).is_err());
    assert_eq!(t.snapshot().state, State::Failed);
    assert_eq!(
        fs::read(f.phase.join("armed.json")).unwrap(),
        CAPTURE_ARMED.as_bytes()
    );
}

#[test]
fn second_inflight_operation_is_refused_without_losing_first_owner() {
    use std::sync::mpsc::sync_channel;
    let (f, owner, _b, mut t) = driver("full120s-code-active120");
    f.source("armed", CAPTURE_ARMED.as_bytes());
    let (entered_tx, entered_rx) = sync_channel(1);
    let (release_tx, release_rx) = sync_channel(1);
    struct ReleaseOnDrop(Option<std::sync::mpsc::SyncSender<()>>);
    impl Drop for ReleaseOnDrop {
        fn drop(&mut self) {
            if let Some(tx) = self.0.take() {
                let _ = tx.try_send(());
            }
        }
    }
    let mut release = ReleaseOnDrop(Some(release_tx));
    t.gate_next_fixture(entered_tx, release_rx);
    let now = Instant::now();
    let deadline = now + Duration::from_secs(2);
    let id = t.try_read(Slot::Armed, now, deadline).unwrap();
    entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(t.try_read(Slot::Active, now, deadline).is_err());
    assert!(matches!(t.snapshot().state, State::Failed | State::Unknown));
    assert!(t.snapshot().operation_pending);
    assert!(t.snapshot().retains_worker);
    assert!(Arc::strong_count(&owner) >= 2);
    assert!(PilotProfile::open(&f.root, &f.data).is_err());
    t.stop();
    release.0.take().unwrap().try_send(()).unwrap();
    let _ = t.settle_fixture(now, Duration::from_secs(5));
    assert!(!t.snapshot().operation_pending);
    assert!(id > 0);
    assert!(matches!(t.snapshot().state, State::Failed | State::Unknown));
}

#[test]
fn full_and_diagnostic_end_approval_does_not_round_late_millisecond() {
    for (id, limit) in [
        ("full120s-code-active120", 125001u64),
        ("diagnostic30s-code-active120", 35001u64),
    ] {
        let (_f, _o, _b, mut t, origin, _) = to_running(id);
        assert!(t
            .end_fixture(origin + Duration::from_millis(limit), &"e".repeat(64))
            .is_err());
    }
}

#[test]
fn gated_late_started_and_ended_completion_cannot_reverse_sticky_failure() {
    use std::sync::mpsc::sync_channel;
    struct ReleaseOnDrop(Option<std::sync::mpsc::SyncSender<()>>);
    impl Drop for ReleaseOnDrop {
        fn drop(&mut self) {
            if let Some(tx) = self.0.take() {
                let _ = tx.try_send(());
            }
        }
    }
    for is_end in [false, true] {
        // STARTED requires an independent owner still awaiting the one start.
        let (f, owner, b, mut t, at) = if is_end {
            let (f, owner, b, t, origin, _started) = to_running("diagnostic30s-code-active120");
            (f, owner, b, t, origin + Duration::from_millis(30000))
        } else {
            let (f, owner, b, mut t) = driver("diagnostic30s-code-active120");
            let a = armed(&b);
            t.observe_fixture(Slot::Armed, Some(&a)).unwrap();
            let ready = t.ready_fixture(&"c".repeat(64)).unwrap();
            let source = active(&b, &hash(&a), &hash(&ready));
            t.observe_fixture(Slot::Active, Some(&source)).unwrap();
            (f, owner, b, t, Instant::now())
        };
        let _ = b;
        let (entered_tx, entered_rx) = sync_channel(1);
        let (release_tx, release_rx) = sync_channel(1);
        let mut release = ReleaseOnDrop(Some(release_tx));
        t.gate_next_fixture(entered_tx, release_rx);
        let deadline = at + Duration::from_secs(2);
        if is_end {
            t.try_publish_ended(&"e".repeat(64), at, deadline).unwrap();
        } else {
            t.try_publish_started(&"d".repeat(64), at, deadline)
                .unwrap();
        }
        entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(t.try_read(Slot::Armed, at, deadline).is_err());
        assert_eq!(t.snapshot().state, State::Failed);
        assert!(t.snapshot().operation_pending);
        assert!(PilotProfile::open(&f.root, &f.data).is_err());
        assert!(Arc::strong_count(&owner) >= 2);
        release.0.take().unwrap().try_send(()).unwrap();
        let _ = t.settle_fixture(at, Duration::from_secs(5));
        assert!(!t.snapshot().operation_pending);
        assert_eq!(t.snapshot().state, State::Failed);
        assert!(t.try_read(Slot::Active, at, deadline).is_err());
        t.stop();
    }
}

#[test]
fn source_closed_before_terminal_fences_all_later_ui_admission() {
    let (_f, _o, b, mut t) = driver("full120s-code-active120");
    let a = armed(&b);
    t.observe_fixture(Slot::Armed, Some(&a)).unwrap();
    let close = wire(
        &b,
        "source-closed",
        2,
        Some(&hash(&a)),
        Value::Null,
        json!({"sourceDrain":"confirmed","hostDrainReceiptSha256":"a".repeat(64),"operationId":"synthetic-close","leaseRelease":"pending","closeOriginMs":10.25,"observedAtMs":10.5}),
    );
    let _ = t.observe_fixture(Slot::SourceClosed, Some(&close));
    assert!(matches!(
        t.snapshot().state,
        State::Failed | State::Unknown | State::Stopped
    ));
    assert!(t.ready_fixture(&"c".repeat(64)).is_err());
}

#[test]
fn source_text_uses_javascript_utf16_length_and_ascii_control_policy() {
    for value in ["é".repeat(100), format!("generation{}accepted", '\u{0085}')] {
        let f = Fixture::new();
        let owner = f.owner();
        let p = plan("full120s-code-active120");
        let mut b = binding(&p);
        b.source_owner_id = value.clone();
        let mut t =
            MeasurementTransport::synthetic(owner, p, b.clone()).expect("source-valid identity");
        let a = armed(&b);
        t.observe_fixture(Slot::Armed, Some(&a)).unwrap();
        let failure = wire(
            &b,
            "failure",
            2,
            Some(&hash(&a)),
            Value::Null,
            json!({"reason":value,"pending":null,"runtimeAcceptance":false}),
        );
        t.observe_fixture(Slot::Failure, Some(&failure))
            .expect("source-valid reason");
        assert_eq!(t.snapshot().state, State::Failed);
    }
    for value in [
        "x".repeat(161),
        "🧭".repeat(81),
        format!("bad{}control", '\u{007f}'),
    ] {
        let f = Fixture::new();
        let p = plan("full120s-code-active120");
        let mut b = binding(&p);
        b.source_owner_id = value;
        assert!(MeasurementTransport::synthetic(f.owner(), p, b).is_err());
    }
}

// Captured unchanged from actual synthetic 3C2 source; PID remains fixture data.
const DIAG_ARMED: &str = concat!(
    r#"{"schemaVersion":1,"scope":"continuation-source-phase-v3","kind":"armed","binding":{"contractId":"continuation-measurement-v3-contract-2","contractSha256":"8990826feec9b51da304b315a2e71b606e6d56dd9e2bcfbdacb64f98f141ec1e","sourcePolicyId":"code-source-v3-guard4-cadence250-policy-1","sourcePolicySha256":"f179b320c2c24052d9c7e3067499f7e7c5393dcf3874b994082372ccf377ebe3","sessionId":"20261109-0000-4000-8000-000000000001","target":"native","phaseId":"synthetic-phase","planSha256":"20871e343b44675ad8d55d00e8dcff4c8936f599d5052f7ee8a66e1ba03c9c82","planFileSha256":"cfaa5d93ca880b1cc6b80ada068fc24abcf1840def91cb9c5b51f62562d0932c","sourceOwnerId":"synthetic-source","sourceGeneration":"synthetic-source-generation","sourcePid":51488,"appOwnerId":"synthetic-app","appGeneration":"synthetic-app-generation","appPid":456,"appCreatedAt":"2026-11-10T00:00:00.000Z"},"sequence":1,"predecessorSha256":null,"sourceElapsedMs":null,"payload":{"streamTaskIds":["fixture-stream-0","fixture-stream-1","fixture-stream-2","fixture-stream-3"],"emittedChunks":[0,0,0,0],"fixedHistoryBinding":{"status":"unavailable","reason":"task-specific-history-revision-unavailable"},"runtimeAcceptance":false}}"#,
    "\n"
);
const DIAG_READY: &str = concat!(
    r#"{"schemaVersion":1,"scope":"continuation-source-phase-v3","kind":"ui-ready","binding":{"contractId":"continuation-measurement-v3-contract-2","contractSha256":"8990826feec9b51da304b315a2e71b606e6d56dd9e2bcfbdacb64f98f141ec1e","sourcePolicyId":"code-source-v3-guard4-cadence250-policy-1","sourcePolicySha256":"f179b320c2c24052d9c7e3067499f7e7c5393dcf3874b994082372ccf377ebe3","sessionId":"20261109-0000-4000-8000-000000000001","target":"native","phaseId":"synthetic-phase","planSha256":"20871e343b44675ad8d55d00e8dcff4c8936f599d5052f7ee8a66e1ba03c9c82","planFileSha256":"cfaa5d93ca880b1cc6b80ada068fc24abcf1840def91cb9c5b51f62562d0932c","sourceOwnerId":"synthetic-source","sourceGeneration":"synthetic-source-generation","sourcePid":51488,"appOwnerId":"synthetic-app","appGeneration":"synthetic-app-generation","appPid":456,"appCreatedAt":"2026-11-10T00:00:00.000Z"},"sequence":1,"predecessorSha256":null,"sourceReceiptSha256":"17c60bcd8add91b8316457571d6141917b6f9d7fed18e03c5e15f3ea4d9f4a31","payload":{"readinessReceiptSha256":"cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc"}}"#,
    "\n"
);
const DIAG_ACTIVE: &str = concat!(
    r#"{"schemaVersion":1,"scope":"continuation-source-phase-v3","kind":"active","binding":{"contractId":"continuation-measurement-v3-contract-2","contractSha256":"8990826feec9b51da304b315a2e71b606e6d56dd9e2bcfbdacb64f98f141ec1e","sourcePolicyId":"code-source-v3-guard4-cadence250-policy-1","sourcePolicySha256":"f179b320c2c24052d9c7e3067499f7e7c5393dcf3874b994082372ccf377ebe3","sessionId":"20261109-0000-4000-8000-000000000001","target":"native","phaseId":"synthetic-phase","planSha256":"20871e343b44675ad8d55d00e8dcff4c8936f599d5052f7ee8a66e1ba03c9c82","planFileSha256":"cfaa5d93ca880b1cc6b80ada068fc24abcf1840def91cb9c5b51f62562d0932c","sourceOwnerId":"synthetic-source","sourceGeneration":"synthetic-source-generation","sourcePid":51488,"appOwnerId":"synthetic-app","appGeneration":"synthetic-app-generation","appPid":456,"appCreatedAt":"2026-11-10T00:00:00.000Z"},"sequence":2,"predecessorSha256":"17c60bcd8add91b8316457571d6141917b6f9d7fed18e03c5e15f3ea4d9f4a31","sourceElapsedMs":100.25,"payload":{"readyRequestSha256":"f593626a3a27ce2a3d6b731f3686d2b040342e0390f3d82c949a0e307b2d5f1c","firstPayloadAtMs":[0,100.25,100.25,100.25],"streams":[{"taskId":"fixture-stream-0","bodyId":"runtime:stream-chat-0","chunks":2,"firstPayloadAtMs":0,"lastPayloadAtMs":100.25,"maxGapMs":100.25,"textSha256":"003e49c67495cb1f0fd11a791d36220690fb337d2e493f8275bbf365b036fceb","utf8Bytes":62,"recordRevision":"60552977967d8b84e52fc8057a6bc8d1c0c8765e1f5f0efc9741f31277902f58"},{"taskId":"fixture-stream-1","bodyId":"runtime:stream-chat-1","chunks":1,"firstPayloadAtMs":100.25,"lastPayloadAtMs":100.25,"maxGapMs":100.25,"textSha256":"7f17d055f8d82d1ac396da7ad28901d94d2decca0a0f9ed7fde92c0b97b6bd18","utf8Bytes":81,"recordRevision":"bbc27c66da8eb6c36e7cdb9df8eb50c1f2af24ecc74b72cf92c672046df5f08b"},{"taskId":"fixture-stream-2","bodyId":"runtime:stream-chat-2","chunks":1,"firstPayloadAtMs":100.25,"lastPayloadAtMs":100.25,"maxGapMs":100.25,"textSha256":"d5ca490deef9dcad9e7b92e5588de974105c15306a32c383c40446fa814a7567","utf8Bytes":81,"recordRevision":"4c0e8083d3b5b2c9b5ed751c82054f0465bfaa77d22e19eb361c52164335a893"},{"taskId":"fixture-stream-3","bodyId":"runtime:stream-chat-3","chunks":1,"firstPayloadAtMs":100.25,"lastPayloadAtMs":100.25,"maxGapMs":100.25,"textSha256":"9800702482237528260fd37836a6b840cffd94f91c89041f8411b34021ac493d","utf8Bytes":126,"recordRevision":"e481a2e2696c844554cabb224f135b10ff22c6acdf00fd88c292fb950755ce83"}],"fixedHistoryBinding":{"status":"unavailable","reason":"task-specific-history-revision-unavailable"}}}"#,
    "\n"
);
const DIAG_CHECK0: &str = concat!(
    r#"{"schemaVersion":1,"scope":"continuation-source-phase-v3","kind":"checkpoint-00","binding":{"contractId":"continuation-measurement-v3-contract-2","contractSha256":"8990826feec9b51da304b315a2e71b606e6d56dd9e2bcfbdacb64f98f141ec1e","sourcePolicyId":"code-source-v3-guard4-cadence250-policy-1","sourcePolicySha256":"f179b320c2c24052d9c7e3067499f7e7c5393dcf3874b994082372ccf377ebe3","sessionId":"20261109-0000-4000-8000-000000000001","target":"native","phaseId":"synthetic-phase","planSha256":"20871e343b44675ad8d55d00e8dcff4c8936f599d5052f7ee8a66e1ba03c9c82","planFileSha256":"cfaa5d93ca880b1cc6b80ada068fc24abcf1840def91cb9c5b51f62562d0932c","sourceOwnerId":"synthetic-source","sourceGeneration":"synthetic-source-generation","sourcePid":51488,"appOwnerId":"synthetic-app","appGeneration":"synthetic-app-generation","appPid":456,"appCreatedAt":"2026-11-10T00:00:00.000Z"},"sequence":3,"predecessorSha256":"dd6beb62714583e5894ed2e6171ba334b2d51eadf73072973bc435994e23ac02","sourceElapsedMs":10000.25,"payload":{"index":0,"startMs":0,"endMs":10000,"observedThroughMs":10000.25,"cumulativeSamples":101,"observationDigest":"5d9968af3415fd3f8cfead66b28fa835b2a8a2ee97c7530160e150fd55d58246","lastObservationAtMs":10000.25,"streams":[{"taskId":"fixture-stream-0","bodyId":"runtime:stream-chat-0","chunks":101,"firstPayloadAtMs":0,"lastPayloadAtMs":10000.25,"maxGapMs":100.25,"textSha256":"3e2e368af0f3fcc8bc6359d33cf6cae539426586f059805c96436a1bc74ad40d","utf8Bytes":1269,"recordRevision":"32ee3e6138b346d101881f77fb39193f811cf3b0208f7f66f54c21f6821281c1"},{"taskId":"fixture-stream-1","bodyId":"runtime:stream-chat-1","chunks":100,"firstPayloadAtMs":100.25,"lastPayloadAtMs":10000.25,"maxGapMs":100.25,"textSha256":"ad1cb65e9f010b6ce47e027ad7690fe86d38898d54a0c1167ceef54e04a0cc99","utf8Bytes":1235,"recordRevision":"d6222614dc71a4fc2db576785e632446bef436efc7d7bb611e25b66520126f76"},{"taskId":"fixture-stream-2","bodyId":"runtime:stream-chat-2","chunks":100,"firstPayloadAtMs":100.25,"lastPayloadAtMs":10000.25,"maxGapMs":100.25,"textSha256":"cb6cf8af3053b9f7d2631f207777bd381798729ea6f6bd15c9ca8728b422c27b","utf8Bytes":1235,"recordRevision":"0dc69410c95fa404789eb5f42d3db2fce97600ce9ccd70a292eb180c1e8d5290"},{"taskId":"fixture-stream-3","bodyId":"runtime:stream-chat-3","chunks":100,"firstPayloadAtMs":100.25,"lastPayloadAtMs":10000.25,"maxGapMs":100.25,"textSha256":"c160ded72af8da9568c72c5c381c078b4e353e5af7e23b7ad3a0aa97929e8f62","utf8Bytes":1235,"recordRevision":"827d129c384b3ad67204427004215f860c8836b87a0f9904c20dd001254121af"}],"fixedHistoryBinding":{"status":"unavailable","reason":"task-specific-history-revision-unavailable"}}}"#,
    "\n"
);
const DIAG_CHECK1: &str = concat!(
    r#"{"schemaVersion":1,"scope":"continuation-source-phase-v3","kind":"checkpoint-01","binding":{"contractId":"continuation-measurement-v3-contract-2","contractSha256":"8990826feec9b51da304b315a2e71b606e6d56dd9e2bcfbdacb64f98f141ec1e","sourcePolicyId":"code-source-v3-guard4-cadence250-policy-1","sourcePolicySha256":"f179b320c2c24052d9c7e3067499f7e7c5393dcf3874b994082372ccf377ebe3","sessionId":"20261109-0000-4000-8000-000000000001","target":"native","phaseId":"synthetic-phase","planSha256":"20871e343b44675ad8d55d00e8dcff4c8936f599d5052f7ee8a66e1ba03c9c82","planFileSha256":"cfaa5d93ca880b1cc6b80ada068fc24abcf1840def91cb9c5b51f62562d0932c","sourceOwnerId":"synthetic-source","sourceGeneration":"synthetic-source-generation","sourcePid":51488,"appOwnerId":"synthetic-app","appGeneration":"synthetic-app-generation","appPid":456,"appCreatedAt":"2026-11-10T00:00:00.000Z"},"sequence":4,"predecessorSha256":"c78e4c3f5d63876066586964c453b1a70d3c31fe59f7d5af26e8cccff8a5e3c6","sourceElapsedMs":20000.25,"payload":{"index":1,"startMs":10000,"endMs":20000,"observedThroughMs":20000.25,"cumulativeSamples":201,"observationDigest":"aeef747e8e4035e818c6a22487c906d83e97531cafb8c9e9849402349adaff69","lastObservationAtMs":20000.25,"streams":[{"taskId":"fixture-stream-0","bodyId":"runtime:stream-chat-0","chunks":201,"firstPayloadAtMs":0,"lastPayloadAtMs":20000.25,"maxGapMs":100.25,"textSha256":"46df0a8a8d53734100575151261886e4df5447f15df1e98c4ef7566df10701ab","utf8Bytes":2590,"recordRevision":"8bb83dce1f9cf3da8f2fee80ff16984c3af0e33bdc7bf74edf0ff08eb9983f4e"},{"taskId":"fixture-stream-1","bodyId":"runtime:stream-chat-1","chunks":200,"firstPayloadAtMs":100.25,"lastPayloadAtMs":20000.25,"maxGapMs":100.25,"textSha256":"6b2975ffc685c951ef6a3eae7f8b3f1f084eb8bbfacfa5f90d71bc5a265310c1","utf8Bytes":2556,"recordRevision":"98d7a13cfed555efb9f57e17ede685ac6117ddf18a4697ab4809dcbcbdb260a7"},{"taskId":"fixture-stream-2","bodyId":"runtime:stream-chat-2","chunks":200,"firstPayloadAtMs":100.25,"lastPayloadAtMs":20000.25,"maxGapMs":100.25,"textSha256":"3c6adbe11aceab9157afd5f59a298736a0e13c98d120d21bc7f0db3248055772","utf8Bytes":2556,"recordRevision":"88b8234ccfa043ceb560516359783d34611cdd544052241184c2f51c79db9e0b"},{"taskId":"fixture-stream-3","bodyId":"runtime:stream-chat-3","chunks":200,"firstPayloadAtMs":100.25,"lastPayloadAtMs":20000.25,"maxGapMs":100.25,"textSha256":"e39ce26faf5e1ecc38e1073826da276b8fa48d5f1ee7b026530cc83572f1e3da","utf8Bytes":2556,"recordRevision":"bfa51323c50a4f88b3fa72947e92edf22eb70efc2812b4289b1d096bc45aec12"}],"fixedHistoryBinding":{"status":"unavailable","reason":"task-specific-history-revision-unavailable"}}}"#,
    "\n"
);
const DIAG_CHECK2: &str = concat!(
    r#"{"schemaVersion":1,"scope":"continuation-source-phase-v3","kind":"checkpoint-02","binding":{"contractId":"continuation-measurement-v3-contract-2","contractSha256":"8990826feec9b51da304b315a2e71b606e6d56dd9e2bcfbdacb64f98f141ec1e","sourcePolicyId":"code-source-v3-guard4-cadence250-policy-1","sourcePolicySha256":"f179b320c2c24052d9c7e3067499f7e7c5393dcf3874b994082372ccf377ebe3","sessionId":"20261109-0000-4000-8000-000000000001","target":"native","phaseId":"synthetic-phase","planSha256":"20871e343b44675ad8d55d00e8dcff4c8936f599d5052f7ee8a66e1ba03c9c82","planFileSha256":"cfaa5d93ca880b1cc6b80ada068fc24abcf1840def91cb9c5b51f62562d0932c","sourceOwnerId":"synthetic-source","sourceGeneration":"synthetic-source-generation","sourcePid":51488,"appOwnerId":"synthetic-app","appGeneration":"synthetic-app-generation","appPid":456,"appCreatedAt":"2026-11-10T00:00:00.000Z"},"sequence":5,"predecessorSha256":"c26a876fc7560e15dd1cf169f88dcf1300b84ce22d2c2c2e525247634fce5be2","sourceElapsedMs":30000.25,"payload":{"index":2,"startMs":20000,"endMs":30000,"observedThroughMs":30000.25,"cumulativeSamples":301,"observationDigest":"465cfd9457bf1c68553deef82c2105758ee75f634214316924be1a9a43f07624","lastObservationAtMs":30000.25,"streams":[{"taskId":"fixture-stream-0","bodyId":"runtime:stream-chat-0","chunks":301,"firstPayloadAtMs":0,"lastPayloadAtMs":30000.25,"maxGapMs":100.25,"textSha256":"1ef344a2b4d728ef36e0f6421244ba282e3b205c43a1ac76d5076671722a46df","utf8Bytes":3911,"recordRevision":"e7b7daf6f8ee7599f271cb8407889dafb85e57476594cd4ac0cf6478b8e015d7"},{"taskId":"fixture-stream-1","bodyId":"runtime:stream-chat-1","chunks":300,"firstPayloadAtMs":100.25,"lastPayloadAtMs":30000.25,"maxGapMs":100.25,"textSha256":"3ff4daece3a4e8c87567872683d76386391d872f5869b033b6e4726aaf544785","utf8Bytes":3877,"recordRevision":"77e070a6092f71e4f51a17540eb5877ffbe024d03da73e42b07e8c8a5618f624"},{"taskId":"fixture-stream-2","bodyId":"runtime:stream-chat-2","chunks":300,"firstPayloadAtMs":100.25,"lastPayloadAtMs":30000.25,"maxGapMs":100.25,"textSha256":"16f3c01779c0e4bc9b98bc91c4c4f83414893b93ace39f92868109f0fca232aa","utf8Bytes":3877,"recordRevision":"d3b1571b36766bac860414958291f5f27912948bed985a6d96712480c6ba2a36"},{"taskId":"fixture-stream-3","bodyId":"runtime:stream-chat-3","chunks":300,"firstPayloadAtMs":100.25,"lastPayloadAtMs":30000.25,"maxGapMs":100.25,"textSha256":"40a8e9fe33c00c0c28a3d4a29b97a66215e2b90960a06adf23da7f330193139f","utf8Bytes":3877,"recordRevision":"c93053c9735425c330999d409337ab4c2cde6c597bc71970c4b7bdca63616fcf"}],"fixedHistoryBinding":{"status":"unavailable","reason":"task-specific-history-revision-unavailable"}}}"#,
    "\n"
);
const DIAG_GUARD: &str = concat!(
    r#"{"schemaVersion":1,"scope":"continuation-source-phase-v3","kind":"guard","binding":{"contractId":"continuation-measurement-v3-contract-2","contractSha256":"8990826feec9b51da304b315a2e71b606e6d56dd9e2bcfbdacb64f98f141ec1e","sourcePolicyId":"code-source-v3-guard4-cadence250-policy-1","sourcePolicySha256":"f179b320c2c24052d9c7e3067499f7e7c5393dcf3874b994082372ccf377ebe3","sessionId":"20261109-0000-4000-8000-000000000001","target":"native","phaseId":"synthetic-phase","planSha256":"20871e343b44675ad8d55d00e8dcff4c8936f599d5052f7ee8a66e1ba03c9c82","planFileSha256":"cfaa5d93ca880b1cc6b80ada068fc24abcf1840def91cb9c5b51f62562d0932c","sourceOwnerId":"synthetic-source","sourceGeneration":"synthetic-source-generation","sourcePid":51488,"appOwnerId":"synthetic-app","appGeneration":"synthetic-app-generation","appPid":456,"appCreatedAt":"2026-11-10T00:00:00.000Z"},"sequence":6,"predecessorSha256":"a999e656b153f4e1d9bc0a9ac2604a78e45d10bbd2fa5524f618ffc449f679bb","sourceElapsedMs":34000.25,"payload":{"startMs":30000,"endMs":34000,"observedThroughMs":34000,"cumulativeSamples":341,"observationDigest":"757b638997ad571c97a24e7e9d0241957dbeb0b5a3e12a32ed2ae60784aae154","lastObservationAtMs":34000.25,"streams":[{"taskId":"fixture-stream-0","bodyId":"runtime:stream-chat-0","chunks":341,"firstPayloadAtMs":0,"lastPayloadAtMs":34000.25,"maxGapMs":100.25,"textSha256":"155da9b34ba414b61657a56db4d8e69eaffe746c3386a12ed29e7d8c8286c8ab","utf8Bytes":4402,"recordRevision":"f3428c31e17c701198b371f4e117cc48093a5b3126a878906db5ab68663fde6a"},{"taskId":"fixture-stream-1","bodyId":"runtime:stream-chat-1","chunks":340,"firstPayloadAtMs":100.25,"lastPayloadAtMs":34000.25,"maxGapMs":100.25,"textSha256":"37eefb5715e600f1c3df15c16c45a57336ab387514c87f0e540eb0e29e0cad99","utf8Bytes":4419,"recordRevision":"a9688ca5b15ac36b3a42f223badf264d43aa935b4eeb5c1897f6fa7b2d707a15"},{"taskId":"fixture-stream-2","bodyId":"runtime:stream-chat-2","chunks":340,"firstPayloadAtMs":100.25,"lastPayloadAtMs":34000.25,"maxGapMs":100.25,"textSha256":"dca1ba8bda0041bfa655ec4d70b22d65eb22b630f79896dfa7c2d68b390ee3e7","utf8Bytes":4464,"recordRevision":"186d145159ff839688b5fd88f73b210fa88fd28cbb015ccd9b4858c0d25aa4bf"},{"taskId":"fixture-stream-3","bodyId":"runtime:stream-chat-3","chunks":340,"firstPayloadAtMs":100.25,"lastPayloadAtMs":34000.25,"maxGapMs":100.25,"textSha256":"b38cf694011399935e8b3a76bb8bd80109794349d71c0a49f20e9874f74e19d4","utf8Bytes":4436,"recordRevision":"971d90ad76d6a9d9b7f74ea707f41d445641429d2038da46bf6652437143c89c"}]}}"#,
    "\n"
);
const DIAG_TERMINAL: &str = concat!(
    r#"{"schemaVersion":1,"scope":"continuation-source-phase-v3","kind":"terminal","binding":{"contractId":"continuation-measurement-v3-contract-2","contractSha256":"8990826feec9b51da304b315a2e71b606e6d56dd9e2bcfbdacb64f98f141ec1e","sourcePolicyId":"code-source-v3-guard4-cadence250-policy-1","sourcePolicySha256":"f179b320c2c24052d9c7e3067499f7e7c5393dcf3874b994082372ccf377ebe3","sessionId":"20261109-0000-4000-8000-000000000001","target":"native","phaseId":"synthetic-phase","planSha256":"20871e343b44675ad8d55d00e8dcff4c8936f599d5052f7ee8a66e1ba03c9c82","planFileSha256":"cfaa5d93ca880b1cc6b80ada068fc24abcf1840def91cb9c5b51f62562d0932c","sourceOwnerId":"synthetic-source","sourceGeneration":"synthetic-source-generation","sourcePid":51488,"appOwnerId":"synthetic-app","appGeneration":"synthetic-app-generation","appPid":456,"appCreatedAt":"2026-11-10T00:00:00.000Z"},"sequence":7,"predecessorSha256":"f366c5d7989ea46a34b573b656ff3748cb1fd1075ef5c96abbfb636972194c14","sourceElapsedMs":34000.25,"payload":{"status":"source-complete","endedRequestSha256":"37e4787d1993a86c96beb34c61b9c04e56fce4eaf446cd71ebcf3fe3f607b76b","checkpoints":3,"samples":341,"observationDigest":"757b638997ad571c97a24e7e9d0241957dbeb0b5a3e12a32ed2ae60784aae154","lastObservationAtMs":34000.25,"streams":[{"taskId":"fixture-stream-0","bodyId":"runtime:stream-chat-0","chunks":341,"firstPayloadAtMs":0,"lastPayloadAtMs":34000.25,"maxGapMs":100.25,"textSha256":"155da9b34ba414b61657a56db4d8e69eaffe746c3386a12ed29e7d8c8286c8ab","utf8Bytes":4402,"recordRevision":"f3428c31e17c701198b371f4e117cc48093a5b3126a878906db5ab68663fde6a"},{"taskId":"fixture-stream-1","bodyId":"runtime:stream-chat-1","chunks":340,"firstPayloadAtMs":100.25,"lastPayloadAtMs":34000.25,"maxGapMs":100.25,"textSha256":"37eefb5715e600f1c3df15c16c45a57336ab387514c87f0e540eb0e29e0cad99","utf8Bytes":4419,"recordRevision":"a9688ca5b15ac36b3a42f223badf264d43aa935b4eeb5c1897f6fa7b2d707a15"},{"taskId":"fixture-stream-2","bodyId":"runtime:stream-chat-2","chunks":340,"firstPayloadAtMs":100.25,"lastPayloadAtMs":34000.25,"maxGapMs":100.25,"textSha256":"dca1ba8bda0041bfa655ec4d70b22d65eb22b630f79896dfa7c2d68b390ee3e7","utf8Bytes":4464,"recordRevision":"186d145159ff839688b5fd88f73b210fa88fd28cbb015ccd9b4858c0d25aa4bf"},{"taskId":"fixture-stream-3","bodyId":"runtime:stream-chat-3","chunks":340,"firstPayloadAtMs":100.25,"lastPayloadAtMs":34000.25,"maxGapMs":100.25,"textSha256":"b38cf694011399935e8b3a76bb8bd80109794349d71c0a49f20e9874f74e19d4","utf8Bytes":4436,"recordRevision":"971d90ad76d6a9d9b7f74ea707f41d445641429d2038da46bf6652437143c89c"}],"fixedHistoryBinding":{"status":"unavailable","reason":"task-specific-history-revision-unavailable"},"sourceDrain":"pending","leaseRelease":"pending","runtimeAcceptance":false,"presentationVerified":false}}"#,
    "\n"
);

fn diagnostic_capture_running() -> (
    Fixture,
    Arc<PilotProfile>,
    PhaseBinding,
    MeasurementTransport,
    Instant,
) {
    let f = Fixture::new();
    let owner = f.owner();
    let p = plan("diagnostic30s-code-active120");
    let mut b = binding(&p);
    b.source_pid = 51488;
    b.plan_file_sha256 = "cfaa5d93ca880b1cc6b80ada068fc24abcf1840def91cb9c5b51f62562d0932c".into();
    assert_eq!(
        serde_json::from_str::<Value>(DIAG_ARMED).unwrap()["binding"],
        serde_json::to_value(&b).unwrap()
    );
    let mut t = MeasurementTransport::synthetic(owner.clone(), p, b.clone()).unwrap();
    t.observe_fixture(Slot::Armed, Some(DIAG_ARMED.as_bytes()))
        .unwrap();
    let now = Instant::now();
    t.publish_captured_ready_fixture(DIAG_READY.as_bytes(), now, now + Duration::from_secs(2))
        .unwrap();
    t.settle_fixture(now, Duration::from_secs(5)).unwrap();
    t.observe_fixture(Slot::Active, Some(DIAG_ACTIVE.as_bytes()))
        .unwrap();
    let origin = Instant::now();
    t.start_fixture(origin, &"d".repeat(64)).unwrap();
    (f, owner, b, t, origin)
}
fn altered_record(raw: &str, key: &str, value: Value) -> Vec<u8> {
    let mut v: Value = serde_json::from_str(raw).unwrap();
    v["payload"][key] = value;
    let mut out = serde_json::to_vec(&v).unwrap();
    out.push(b'\n');
    out
}

#[test]
fn outstanding_future_failure_cannot_be_hidden_by_contiguous_terminal() {
    let (_f, _o, b, mut t, origin) = diagnostic_capture_running();
    let ended = t
        .end_fixture(origin + Duration::from_millis(30000), &"e".repeat(64))
        .unwrap();
    // Sequence 8 remains unseen. The marked sequence 9 failure remains bounded pending.
    let failure = wire(
        &b,
        "failure",
        9,
        Some(&"a".repeat(64)),
        json!(34001.25),
        json!({"reason":"synthetic observed failure","pending":null,"runtimeAcceptance":false}),
    );
    t.observe_fixture(Slot::Failure, Some(&failure)).unwrap();
    assert_eq!(t.snapshot().future_count, 1);
    for (slot, raw) in [
        (Slot::Checkpoint(0), DIAG_CHECK0),
        (Slot::Checkpoint(1), DIAG_CHECK1),
        (Slot::Checkpoint(2), DIAG_CHECK2),
        (Slot::Guard, DIAG_GUARD),
    ] {
        t.observe_fixture(slot, Some(raw.as_bytes())).unwrap();
    }
    // Terminal's ended hash is adapted to this test's actual generated UI request;
    // every source stream/timing observation is from the retained real capture.
    let terminal = altered_record(DIAG_TERMINAL, "endedRequestSha256", json!(hash(&ended)));
    let _ = t.observe_fixture(Slot::Terminal, Some(&terminal));
    assert_ne!(
        t.snapshot().state,
        State::Terminal,
        "a pending failure cannot become success"
    );
}

#[test]
fn checkpoint_samples_must_be_positive() {
    let (_f, _o, _b, mut t, _) = diagnostic_capture_running();
    let zero = altered_record(DIAG_CHECK0, "cumulativeSamples", json!(0));
    assert!(t.observe_fixture(Slot::Checkpoint(0), Some(&zero)).is_err());
}
#[test]
fn checkpoint_samples_must_not_regress() {
    let (_f, _o, _b, mut t, _) = diagnostic_capture_running();
    t.observe_fixture(Slot::Checkpoint(0), Some(DIAG_CHECK0.as_bytes()))
        .unwrap();
    let n = serde_json::from_str::<Value>(DIAG_CHECK0).unwrap()["payload"]["cumulativeSamples"]
        .as_u64()
        .unwrap();
    let backwards = altered_record(DIAG_CHECK1, "cumulativeSamples", json!(n - 1));
    assert!(t
        .observe_fixture(Slot::Checkpoint(1), Some(&backwards))
        .is_err());
}
#[test]
fn guard_samples_must_not_regress() {
    let (_f, _o, _b, mut t, origin) = diagnostic_capture_running();
    t.end_fixture(origin + Duration::from_millis(30000), &"e".repeat(64))
        .unwrap();
    for (slot, raw) in [
        (Slot::Checkpoint(0), DIAG_CHECK0),
        (Slot::Checkpoint(1), DIAG_CHECK1),
        (Slot::Checkpoint(2), DIAG_CHECK2),
    ] {
        t.observe_fixture(slot, Some(raw.as_bytes())).unwrap();
    }
    let n = serde_json::from_str::<Value>(DIAG_CHECK2).unwrap()["payload"]["cumulativeSamples"]
        .as_u64()
        .unwrap();
    let backwards = altered_record(DIAG_GUARD, "cumulativeSamples", json!(n - 1));
    assert!(t.observe_fixture(Slot::Guard, Some(&backwards)).is_err());
}
#[test]
fn terminal_samples_must_not_regress() {
    let (_f, _o, _b, mut t, origin) = diagnostic_capture_running();
    let ended = t
        .end_fixture(origin + Duration::from_millis(30000), &"e".repeat(64))
        .unwrap();
    for (slot, raw) in [
        (Slot::Checkpoint(0), DIAG_CHECK0),
        (Slot::Checkpoint(1), DIAG_CHECK1),
        (Slot::Checkpoint(2), DIAG_CHECK2),
        (Slot::Guard, DIAG_GUARD),
    ] {
        t.observe_fixture(slot, Some(raw.as_bytes())).unwrap();
    }
    let n = serde_json::from_str::<Value>(DIAG_GUARD).unwrap()["payload"]["cumulativeSamples"]
        .as_u64()
        .unwrap();
    let mut terminal: Value = serde_json::from_str(DIAG_TERMINAL).unwrap();
    terminal["payload"]["samples"] = json!(n - 1);
    terminal["payload"]["endedRequestSha256"] = json!(hash(&ended));
    assert!(t
        .observe_fixture(
            Slot::Terminal,
            Some(&serde_json::to_vec(&terminal).unwrap())
        )
        .is_err());
}

#[test]
fn gated_late_ended_completion_alone_cannot_restore_failed_state() {
    use std::sync::mpsc::sync_channel;
    struct ReleaseOnDrop(Option<std::sync::mpsc::SyncSender<()>>);
    impl Drop for ReleaseOnDrop {
        fn drop(&mut self) {
            if let Some(tx) = self.0.take() {
                let _ = tx.try_send(());
            }
        }
    }
    let (f, owner, _b, mut t, origin, _) = to_running("diagnostic30s-code-active120");
    let (entered_tx, entered_rx) = sync_channel(1);
    let (release_tx, release_rx) = sync_channel(1);
    let mut release = ReleaseOnDrop(Some(release_tx));
    t.gate_next_fixture(entered_tx, release_rx);
    let at = origin + Duration::from_millis(30000);
    let deadline = at + Duration::from_secs(2);
    t.try_publish_ended(&"e".repeat(64), at, deadline).unwrap();
    entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(t.try_read(Slot::Armed, at, deadline).is_err());
    assert_eq!(t.snapshot().state, State::Failed);
    assert!(t.snapshot().operation_pending);
    assert!(Arc::strong_count(&owner) >= 2);
    assert!(PilotProfile::open(&f.root, &f.data).is_err());
    release.0.take().unwrap().try_send(()).unwrap();
    let _ = t.settle_fixture(at, Duration::from_secs(5));
    assert!(!t.snapshot().operation_pending);
    assert_eq!(t.snapshot().state, State::Failed);
    assert!(t.try_read(Slot::Active, at, deadline).is_err());
    t.stop();
}

fn assert_observation_preserves_terminal_outcome(unknown: bool, kind: &str) {
    use std::sync::mpsc::sync_channel;
    struct ReleaseOnDrop(Option<std::sync::mpsc::SyncSender<()>>);
    impl Drop for ReleaseOnDrop {
        fn drop(&mut self) {
            if let Some(tx) = self.0.take() {
                let _ = tx.try_send(());
            }
        }
    }
    let (_f, _o, b, mut t) = driver("full120s-code-active120");
    let armed = armed(&b);
    t.observe_fixture(Slot::Armed, Some(&armed)).unwrap();
    let mut release = None;
    if unknown {
        let (entered_tx, entered_rx) = sync_channel(1);
        let (release_tx, release_rx) = sync_channel(1);
        release = Some(ReleaseOnDrop(Some(release_tx)));
        t.gate_next_fixture(entered_tx, release_rx);
        let now = Instant::now();
        let deadline = now + Duration::from_millis(10);
        t.try_read(Slot::Active, now, deadline).unwrap();
        entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(t.poll(deadline + Duration::from_nanos(1)).is_err());
        assert_eq!(t.snapshot().state, State::Unknown);
    } else {
        t.stop();
        assert_eq!(t.snapshot().state, State::Stopped);
    }
    let (slot, payload) = match kind {
        "failure" => (
            Slot::Failure,
            json!({"reason":"synthetic failure","pending":null,"runtimeAcceptance":false}),
        ),
        "source-closed" => (
            Slot::SourceClosed,
            json!({"sourceDrain":"confirmed","hostDrainReceiptSha256":"a".repeat(64),"operationId":"synthetic-close","leaseRelease":"pending","closeOriginMs":10.25,"observedAtMs":10.5}),
        ),
        "late-close-observation" => (
            Slot::LateCloseObservation,
            json!({"sourceDrain":"observed-late","hostDrainReceiptSha256":"a".repeat(64),"operationId":"synthetic-close","leaseRelease":"pending","closeOriginMs":10.25,"observedAtMs":10.5}),
        ),
        _ => unreachable!(),
    };
    let bytes = wire(&b, kind, 2, Some(&hash(&armed)), Value::Null, payload);
    t.observe_fixture(slot, Some(&bytes))
        .expect("retain valid observed source evidence");
    assert_eq!(t.snapshot().source_sequence, 2);
    assert_eq!(
        t.snapshot().state,
        if unknown {
            State::Unknown
        } else {
            State::Stopped
        }
    );
    t.observe_fixture(slot, Some(&bytes))
        .expect("same retained bytes reobserve");
    if let Some(mut guard) = release {
        t.stop();
        guard.0.take().unwrap().try_send(()).unwrap();
        let _ = t.settle_fixture(Instant::now(), Duration::from_secs(5));
    }
}
#[test]
fn failure_does_not_rewrite_stopped() {
    assert_observation_preserves_terminal_outcome(false, "failure");
}
#[test]
fn failure_does_not_rewrite_unknown() {
    assert_observation_preserves_terminal_outcome(true, "failure");
}
#[test]
fn source_close_does_not_rewrite_stopped() {
    assert_observation_preserves_terminal_outcome(false, "source-closed");
}
#[test]
fn source_close_does_not_rewrite_unknown() {
    assert_observation_preserves_terminal_outcome(true, "source-closed");
}
#[test]
fn late_close_does_not_rewrite_stopped() {
    assert_observation_preserves_terminal_outcome(false, "late-close-observation");
}
#[test]
fn late_close_does_not_rewrite_unknown() {
    assert_observation_preserves_terminal_outcome(true, "late-close-observation");
}

fn worker_fault_setup(
    fault: continuation_measurement_transport::FixtureWorkerFault,
) -> (Fixture, Arc<PilotProfile>, MeasurementTransport, Instant) {
    let (f, owner, _b, mut t) = driver("full120s-code-active120");
    f.source("armed", CAPTURE_ARMED.as_bytes());
    t.fault_next_fixture(fault);
    let now = Instant::now();
    t.try_read(Slot::Armed, now, now + Duration::from_secs(2))
        .unwrap();
    (f, owner, t, now)
}
#[test]
fn worker_wrong_completion_id_is_unknown_and_owner_is_retained() {
    use continuation_measurement_transport::FixtureWorkerFault;
    let (f, owner, mut t, now) = worker_fault_setup(FixtureWorkerFault::WrongId);
    assert!(t.settle_fixture(now, Duration::from_secs(5)).is_err());
    assert_eq!(t.snapshot().state, State::Unknown);
    assert!(t.snapshot().retains_worker);
    assert!(Arc::strong_count(&owner) >= 2);
    assert!(PilotProfile::open(&f.root, &f.data).is_err());
    t.stop();
}
#[test]
fn worker_panic_keeps_outcome_unknown_and_original_operation_owned() {
    use continuation_measurement_transport::FixtureWorkerFault;
    let (f, owner, mut t, now) = worker_fault_setup(FixtureWorkerFault::Panic);
    assert!(t.settle_fixture(now, Duration::from_secs(5)).is_err());
    assert_eq!(t.snapshot().state, State::Unknown);
    assert!(t.snapshot().operation_pending);
    assert!(t.snapshot().retains_worker);
    assert!(Arc::strong_count(&owner) >= 2);
    assert!(PilotProfile::open(&f.root, &f.data).is_err());
    t.stop();
}
#[test]
fn worker_lost_result_is_unknown_and_never_implies_cleanup() {
    use continuation_measurement_transport::FixtureWorkerFault;
    let (f, owner, mut t, now) = worker_fault_setup(FixtureWorkerFault::LostResult);
    assert!(t.settle_fixture(now, Duration::from_secs(5)).is_err());
    assert_eq!(t.snapshot().state, State::Unknown);
    assert!(t.snapshot().operation_pending);
    assert!(t.snapshot().retains_worker);
    assert!(Arc::strong_count(&owner) >= 2);
    assert!(PilotProfile::open(&f.root, &f.data).is_err());
    t.stop();
}
#[test]
fn duplicate_completion_is_unknown_and_cannot_reapply_a_slot() {
    use continuation_measurement_transport::FixtureWorkerFault;
    let (_f, _owner, mut t, now) = worker_fault_setup(FixtureWorkerFault::DuplicateResult);
    t.settle_fixture(now, Duration::from_secs(5)).unwrap();
    assert_eq!(t.snapshot().source_sequence, 1);
    assert!(t.settle_fixture(now, Duration::from_secs(2)).is_err());
    assert_eq!(t.snapshot().state, State::Unknown);
    assert_eq!(t.snapshot().source_sequence, 1);
    t.stop();
}

// Exact 3C2 source and UI fixture records; synthetic PID, no runtime authority.
const FULL_ARMED: &str = concat!(
    r#"{"schemaVersion":1,"scope":"continuation-source-phase-v3","kind":"armed","binding":{"contractId":"continuation-measurement-v3-contract-2","contractSha256":"8990826feec9b51da304b315a2e71b606e6d56dd9e2bcfbdacb64f98f141ec1e","sourcePolicyId":"code-source-v3-guard4-cadence250-policy-1","sourcePolicySha256":"f179b320c2c24052d9c7e3067499f7e7c5393dcf3874b994082372ccf377ebe3","sessionId":"20261109-0000-4000-8000-000000000001","target":"native","phaseId":"synthetic-phase","planSha256":"00941b18e8c5ff07dc55148e999c2bf307fcdac6fab379089b8f92e6ab870ee9","planFileSha256":"994b45f8217d38c5d0bc41e973c7f727698ef9a9e848554baf6de50fd94f4063","sourceOwnerId":"synthetic-source","sourceGeneration":"synthetic-source-generation","sourcePid":48872,"appOwnerId":"synthetic-app","appGeneration":"synthetic-app-generation","appPid":456,"appCreatedAt":"2026-11-10T00:00:00.000Z"},"sequence":1,"predecessorSha256":null,"sourceElapsedMs":null,"payload":{"streamTaskIds":["fixture-stream-0","fixture-stream-1","fixture-stream-2","fixture-stream-3"],"emittedChunks":[0,0,0,0],"fixedHistoryBinding":{"status":"unavailable","reason":"task-specific-history-revision-unavailable"},"runtimeAcceptance":false}}"#,
    "\n"
);
const FULL_READY: &str = concat!(
    r#"{"schemaVersion":1,"scope":"continuation-source-phase-v3","kind":"ui-ready","binding":{"contractId":"continuation-measurement-v3-contract-2","contractSha256":"8990826feec9b51da304b315a2e71b606e6d56dd9e2bcfbdacb64f98f141ec1e","sourcePolicyId":"code-source-v3-guard4-cadence250-policy-1","sourcePolicySha256":"f179b320c2c24052d9c7e3067499f7e7c5393dcf3874b994082372ccf377ebe3","sessionId":"20261109-0000-4000-8000-000000000001","target":"native","phaseId":"synthetic-phase","planSha256":"00941b18e8c5ff07dc55148e999c2bf307fcdac6fab379089b8f92e6ab870ee9","planFileSha256":"994b45f8217d38c5d0bc41e973c7f727698ef9a9e848554baf6de50fd94f4063","sourceOwnerId":"synthetic-source","sourceGeneration":"synthetic-source-generation","sourcePid":48872,"appOwnerId":"synthetic-app","appGeneration":"synthetic-app-generation","appPid":456,"appCreatedAt":"2026-11-10T00:00:00.000Z"},"sequence":1,"predecessorSha256":null,"sourceReceiptSha256":"dcba3c0acded01787d29a21cef00d11de424152065528fd2fdc95a52c653f4c6","payload":{"readinessReceiptSha256":"cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc"}}"#,
    "\n"
);
const FULL_ACTIVE: &str = concat!(
    r#"{"schemaVersion":1,"scope":"continuation-source-phase-v3","kind":"active","binding":{"contractId":"continuation-measurement-v3-contract-2","contractSha256":"8990826feec9b51da304b315a2e71b606e6d56dd9e2bcfbdacb64f98f141ec1e","sourcePolicyId":"code-source-v3-guard4-cadence250-policy-1","sourcePolicySha256":"f179b320c2c24052d9c7e3067499f7e7c5393dcf3874b994082372ccf377ebe3","sessionId":"20261109-0000-4000-8000-000000000001","target":"native","phaseId":"synthetic-phase","planSha256":"00941b18e8c5ff07dc55148e999c2bf307fcdac6fab379089b8f92e6ab870ee9","planFileSha256":"994b45f8217d38c5d0bc41e973c7f727698ef9a9e848554baf6de50fd94f4063","sourceOwnerId":"synthetic-source","sourceGeneration":"synthetic-source-generation","sourcePid":48872,"appOwnerId":"synthetic-app","appGeneration":"synthetic-app-generation","appPid":456,"appCreatedAt":"2026-11-10T00:00:00.000Z"},"sequence":2,"predecessorSha256":"dcba3c0acded01787d29a21cef00d11de424152065528fd2fdc95a52c653f4c6","sourceElapsedMs":100.25,"payload":{"readyRequestSha256":"af2693e9b4c7663cc22e635843c2f1e6e77210603fefa99db7e09b7869d6d964","firstPayloadAtMs":[0,100.25,100.25,100.25],"streams":[{"taskId":"fixture-stream-0","bodyId":"runtime:stream-chat-0","chunks":2,"firstPayloadAtMs":0,"lastPayloadAtMs":100.25,"maxGapMs":100.25,"textSha256":"003e49c67495cb1f0fd11a791d36220690fb337d2e493f8275bbf365b036fceb","utf8Bytes":62,"recordRevision":"c8ad9ee1bbe370e6890b56a797b43f54e75c6d894421ede8c5cb74773a3b35af"},{"taskId":"fixture-stream-1","bodyId":"runtime:stream-chat-1","chunks":1,"firstPayloadAtMs":100.25,"lastPayloadAtMs":100.25,"maxGapMs":100.25,"textSha256":"7f17d055f8d82d1ac396da7ad28901d94d2decca0a0f9ed7fde92c0b97b6bd18","utf8Bytes":81,"recordRevision":"f1a13a9cecbb993d8a237808da2d3bca1fb8bfc1c04f447b20997f49295e8d6b"},{"taskId":"fixture-stream-2","bodyId":"runtime:stream-chat-2","chunks":1,"firstPayloadAtMs":100.25,"lastPayloadAtMs":100.25,"maxGapMs":100.25,"textSha256":"d5ca490deef9dcad9e7b92e5588de974105c15306a32c383c40446fa814a7567","utf8Bytes":81,"recordRevision":"f95979ecf9908afc66c174b008c4df03018f60ce06613d9f1bc49998028b4456"},{"taskId":"fixture-stream-3","bodyId":"runtime:stream-chat-3","chunks":1,"firstPayloadAtMs":100.25,"lastPayloadAtMs":100.25,"maxGapMs":100.25,"textSha256":"9800702482237528260fd37836a6b840cffd94f91c89041f8411b34021ac493d","utf8Bytes":126,"recordRevision":"44d4e4367b648051b9deab68326f2eab48a506a456aadfdfe61d5aea42dd17db"}],"fixedHistoryBinding":{"status":"unavailable","reason":"task-specific-history-revision-unavailable"}}}"#,
    "\n"
);
const FULL_STARTED: &str = concat!(
    r#"{"schemaVersion":1,"scope":"continuation-source-phase-v3","kind":"ui-started","binding":{"contractId":"continuation-measurement-v3-contract-2","contractSha256":"8990826feec9b51da304b315a2e71b606e6d56dd9e2bcfbdacb64f98f141ec1e","sourcePolicyId":"code-source-v3-guard4-cadence250-policy-1","sourcePolicySha256":"f179b320c2c24052d9c7e3067499f7e7c5393dcf3874b994082372ccf377ebe3","sessionId":"20261109-0000-4000-8000-000000000001","target":"native","phaseId":"synthetic-phase","planSha256":"00941b18e8c5ff07dc55148e999c2bf307fcdac6fab379089b8f92e6ab870ee9","planFileSha256":"994b45f8217d38c5d0bc41e973c7f727698ef9a9e848554baf6de50fd94f4063","sourceOwnerId":"synthetic-source","sourceGeneration":"synthetic-source-generation","sourcePid":48872,"appOwnerId":"synthetic-app","appGeneration":"synthetic-app-generation","appPid":456,"appCreatedAt":"2026-11-10T00:00:00.000Z"},"sequence":2,"predecessorSha256":"af2693e9b4c7663cc22e635843c2f1e6e77210603fefa99db7e09b7869d6d964","sourceReceiptSha256":"5ed932a66df774b7e019ba5a00d28240562ef34ae11a58e16c4c13def3a80a27","payload":{"phaseStartReceiptSha256":"dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd","uiElapsedMs":0}}"#,
    "\n"
);
const FULL_ENDED: &str = concat!(
    r#"{"schemaVersion":1,"scope":"continuation-source-phase-v3","kind":"ui-ended","binding":{"contractId":"continuation-measurement-v3-contract-2","contractSha256":"8990826feec9b51da304b315a2e71b606e6d56dd9e2bcfbdacb64f98f141ec1e","sourcePolicyId":"code-source-v3-guard4-cadence250-policy-1","sourcePolicySha256":"f179b320c2c24052d9c7e3067499f7e7c5393dcf3874b994082372ccf377ebe3","sessionId":"20261109-0000-4000-8000-000000000001","target":"native","phaseId":"synthetic-phase","planSha256":"00941b18e8c5ff07dc55148e999c2bf307fcdac6fab379089b8f92e6ab870ee9","planFileSha256":"994b45f8217d38c5d0bc41e973c7f727698ef9a9e848554baf6de50fd94f4063","sourceOwnerId":"synthetic-source","sourceGeneration":"synthetic-source-generation","sourcePid":48872,"appOwnerId":"synthetic-app","appGeneration":"synthetic-app-generation","appPid":456,"appCreatedAt":"2026-11-10T00:00:00.000Z"},"sequence":3,"predecessorSha256":"88571e488c4846ba6e72fa7c7c79e7fcebde160b4ea1856eb2b18e5e2269c4b2","sourceReceiptSha256":"5ed932a66df774b7e019ba5a00d28240562ef34ae11a58e16c4c13def3a80a27","payload":{"phaseEndReceiptSha256":"eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee","uiElapsedMs":120000}}"#,
    "\n"
);
const FULL_GUARD: &str = concat!(
    r#"{"schemaVersion":1,"scope":"continuation-source-phase-v3","kind":"guard","binding":{"contractId":"continuation-measurement-v3-contract-2","contractSha256":"8990826feec9b51da304b315a2e71b606e6d56dd9e2bcfbdacb64f98f141ec1e","sourcePolicyId":"code-source-v3-guard4-cadence250-policy-1","sourcePolicySha256":"f179b320c2c24052d9c7e3067499f7e7c5393dcf3874b994082372ccf377ebe3","sessionId":"20261109-0000-4000-8000-000000000001","target":"native","phaseId":"synthetic-phase","planSha256":"00941b18e8c5ff07dc55148e999c2bf307fcdac6fab379089b8f92e6ab870ee9","planFileSha256":"994b45f8217d38c5d0bc41e973c7f727698ef9a9e848554baf6de50fd94f4063","sourceOwnerId":"synthetic-source","sourceGeneration":"synthetic-source-generation","sourcePid":48872,"appOwnerId":"synthetic-app","appGeneration":"synthetic-app-generation","appPid":456,"appCreatedAt":"2026-11-10T00:00:00.000Z"},"sequence":15,"predecessorSha256":"4bf49163b83f583d30f76a2ca06a979449887f0a6c5afec0c36c86bfe9c86943","sourceElapsedMs":124000.25,"payload":{"startMs":120000,"endMs":124000,"observedThroughMs":124000,"cumulativeSamples":1241,"observationDigest":"82f2dd759ce169ff942b55a57b0031a857a5bcab803eae8ca7f978cfdf290fc4","lastObservationAtMs":124000.25,"streams":[{"taskId":"fixture-stream-0","bodyId":"runtime:stream-chat-0","chunks":1240,"firstPayloadAtMs":0,"lastPayloadAtMs":123900.25,"maxGapMs":100.25,"textSha256":"5477ed0b2de9d8910770cb1602267a51513a4d9416d3bb825806975c67ac5857","utf8Bytes":17268,"recordRevision":"b64d966c686080e1e03e9959cde90157f4ce24fb09be01738ada99df392b7ded"},{"taskId":"fixture-stream-1","bodyId":"runtime:stream-chat-1","chunks":1240,"firstPayloadAtMs":100.25,"lastPayloadAtMs":124000.25,"maxGapMs":100.25,"textSha256":"3f8a93b41b4391529fef1f3467f0bf08137104773c3e3a9b17053da1f25fc531","utf8Bytes":17268,"recordRevision":"59fe1b2b46c0d5aac0dc76e2931927ffc77affe55c1eb8d3109b0dc24778d3a6"},{"taskId":"fixture-stream-2","bodyId":"runtime:stream-chat-2","chunks":1240,"firstPayloadAtMs":100.25,"lastPayloadAtMs":124000.25,"maxGapMs":100.25,"textSha256":"c4dafa05fcc07a7d068f18039783bf8a0585284b419473ec8379d2b9c2a0e308","utf8Bytes":17268,"recordRevision":"c163c1efcbfd81bc4c4600599cae8f179c9beedb42e16b3929ed3616b68fd5fc"},{"taskId":"fixture-stream-3","bodyId":"runtime:stream-chat-3","chunks":1240,"firstPayloadAtMs":100.25,"lastPayloadAtMs":124000.25,"maxGapMs":100.25,"textSha256":"707b3b915010e9ab38f3cd58feac0d0f9eecaeee7411fa14547090fac8628483","utf8Bytes":17268,"recordRevision":"f521e2a2ae849fe819879178302db55779fe2d78b916d464860f836fc473e4ba"}]}}"#,
    "\n"
);
const FULL_TERMINAL: &str = concat!(
    r#"{"schemaVersion":1,"scope":"continuation-source-phase-v3","kind":"terminal","binding":{"contractId":"continuation-measurement-v3-contract-2","contractSha256":"8990826feec9b51da304b315a2e71b606e6d56dd9e2bcfbdacb64f98f141ec1e","sourcePolicyId":"code-source-v3-guard4-cadence250-policy-1","sourcePolicySha256":"f179b320c2c24052d9c7e3067499f7e7c5393dcf3874b994082372ccf377ebe3","sessionId":"20261109-0000-4000-8000-000000000001","target":"native","phaseId":"synthetic-phase","planSha256":"00941b18e8c5ff07dc55148e999c2bf307fcdac6fab379089b8f92e6ab870ee9","planFileSha256":"994b45f8217d38c5d0bc41e973c7f727698ef9a9e848554baf6de50fd94f4063","sourceOwnerId":"synthetic-source","sourceGeneration":"synthetic-source-generation","sourcePid":48872,"appOwnerId":"synthetic-app","appGeneration":"synthetic-app-generation","appPid":456,"appCreatedAt":"2026-11-10T00:00:00.000Z"},"sequence":16,"predecessorSha256":"8a13eb22dcae45f8915c693bbf78940c4b8d312bb58b939612b4073ac243916d","sourceElapsedMs":124000.25,"payload":{"status":"source-complete","endedRequestSha256":"8df9303eb8bbeb7b3546f6b7f8e29bc7d9ec63b3a6ce4e41daf4fbc5c5f733cf","checkpoints":12,"samples":1241,"observationDigest":"82f2dd759ce169ff942b55a57b0031a857a5bcab803eae8ca7f978cfdf290fc4","lastObservationAtMs":124000.25,"streams":[{"taskId":"fixture-stream-0","bodyId":"runtime:stream-chat-0","chunks":1240,"firstPayloadAtMs":0,"lastPayloadAtMs":123900.25,"maxGapMs":100.25,"textSha256":"5477ed0b2de9d8910770cb1602267a51513a4d9416d3bb825806975c67ac5857","utf8Bytes":17268,"recordRevision":"b64d966c686080e1e03e9959cde90157f4ce24fb09be01738ada99df392b7ded"},{"taskId":"fixture-stream-1","bodyId":"runtime:stream-chat-1","chunks":1240,"firstPayloadAtMs":100.25,"lastPayloadAtMs":124000.25,"maxGapMs":100.25,"textSha256":"3f8a93b41b4391529fef1f3467f0bf08137104773c3e3a9b17053da1f25fc531","utf8Bytes":17268,"recordRevision":"59fe1b2b46c0d5aac0dc76e2931927ffc77affe55c1eb8d3109b0dc24778d3a6"},{"taskId":"fixture-stream-2","bodyId":"runtime:stream-chat-2","chunks":1240,"firstPayloadAtMs":100.25,"lastPayloadAtMs":124000.25,"maxGapMs":100.25,"textSha256":"c4dafa05fcc07a7d068f18039783bf8a0585284b419473ec8379d2b9c2a0e308","utf8Bytes":17268,"recordRevision":"c163c1efcbfd81bc4c4600599cae8f179c9beedb42e16b3929ed3616b68fd5fc"},{"taskId":"fixture-stream-3","bodyId":"runtime:stream-chat-3","chunks":1240,"firstPayloadAtMs":100.25,"lastPayloadAtMs":124000.25,"maxGapMs":100.25,"textSha256":"707b3b915010e9ab38f3cd58feac0d0f9eecaeee7411fa14547090fac8628483","utf8Bytes":17268,"recordRevision":"f521e2a2ae849fe819879178302db55779fe2d78b916d464860f836fc473e4ba"}],"fixedHistoryBinding":{"status":"unavailable","reason":"task-specific-history-revision-unavailable"},"sourceDrain":"pending","leaseRelease":"pending","runtimeAcceptance":false,"presentationVerified":false}}"#,
    "\n"
);
const FULL_CHECK00: &str = concat!(
    r#"{"schemaVersion":1,"scope":"continuation-source-phase-v3","kind":"checkpoint-00","binding":{"contractId":"continuation-measurement-v3-contract-2","contractSha256":"8990826feec9b51da304b315a2e71b606e6d56dd9e2bcfbdacb64f98f141ec1e","sourcePolicyId":"code-source-v3-guard4-cadence250-policy-1","sourcePolicySha256":"f179b320c2c24052d9c7e3067499f7e7c5393dcf3874b994082372ccf377ebe3","sessionId":"20261109-0000-4000-8000-000000000001","target":"native","phaseId":"synthetic-phase","planSha256":"00941b18e8c5ff07dc55148e999c2bf307fcdac6fab379089b8f92e6ab870ee9","planFileSha256":"994b45f8217d38c5d0bc41e973c7f727698ef9a9e848554baf6de50fd94f4063","sourceOwnerId":"synthetic-source","sourceGeneration":"synthetic-source-generation","sourcePid":48872,"appOwnerId":"synthetic-app","appGeneration":"synthetic-app-generation","appPid":456,"appCreatedAt":"2026-11-10T00:00:00.000Z"},"sequence":3,"predecessorSha256":"5ed932a66df774b7e019ba5a00d28240562ef34ae11a58e16c4c13def3a80a27","sourceElapsedMs":10000.25,"payload":{"index":0,"startMs":0,"endMs":10000,"observedThroughMs":10000.25,"cumulativeSamples":101,"observationDigest":"7b549244373cadf477c1a4f5aefe7e0b96b09f6cacaf0668d9be3a6b3fab7036","lastObservationAtMs":10000.25,"streams":[{"taskId":"fixture-stream-0","bodyId":"runtime:stream-chat-0","chunks":101,"firstPayloadAtMs":0,"lastPayloadAtMs":10000.25,"maxGapMs":100.25,"textSha256":"3e2e368af0f3fcc8bc6359d33cf6cae539426586f059805c96436a1bc74ad40d","utf8Bytes":1269,"recordRevision":"df95f9f505ea822ff05d0add544eaebcf823e81437bb7b5c459fe2a2177f81f7"},{"taskId":"fixture-stream-1","bodyId":"runtime:stream-chat-1","chunks":100,"firstPayloadAtMs":100.25,"lastPayloadAtMs":10000.25,"maxGapMs":100.25,"textSha256":"ad1cb65e9f010b6ce47e027ad7690fe86d38898d54a0c1167ceef54e04a0cc99","utf8Bytes":1235,"recordRevision":"684cba57bc3d65023b2c266504426f0467fcfbc7acce0c438444f73cc5946435"},{"taskId":"fixture-stream-2","bodyId":"runtime:stream-chat-2","chunks":100,"firstPayloadAtMs":100.25,"lastPayloadAtMs":10000.25,"maxGapMs":100.25,"textSha256":"cb6cf8af3053b9f7d2631f207777bd381798729ea6f6bd15c9ca8728b422c27b","utf8Bytes":1235,"recordRevision":"8002e11211e6d1814031abdb9a38c198f475d8d4e3aacabeff71c691c405dc01"},{"taskId":"fixture-stream-3","bodyId":"runtime:stream-chat-3","chunks":100,"firstPayloadAtMs":100.25,"lastPayloadAtMs":10000.25,"maxGapMs":100.25,"textSha256":"c160ded72af8da9568c72c5c381c078b4e353e5af7e23b7ad3a0aa97929e8f62","utf8Bytes":1235,"recordRevision":"fcd25b2d335d98d88ffa4a2e4aa65b1ae19e3c553eadfd86ba9e6daa1a501401"}],"fixedHistoryBinding":{"status":"unavailable","reason":"task-specific-history-revision-unavailable"}}}"#,
    "\n"
);
const FULL_CHECK01: &str = concat!(
    r#"{"schemaVersion":1,"scope":"continuation-source-phase-v3","kind":"checkpoint-01","binding":{"contractId":"continuation-measurement-v3-contract-2","contractSha256":"8990826feec9b51da304b315a2e71b606e6d56dd9e2bcfbdacb64f98f141ec1e","sourcePolicyId":"code-source-v3-guard4-cadence250-policy-1","sourcePolicySha256":"f179b320c2c24052d9c7e3067499f7e7c5393dcf3874b994082372ccf377ebe3","sessionId":"20261109-0000-4000-8000-000000000001","target":"native","phaseId":"synthetic-phase","planSha256":"00941b18e8c5ff07dc55148e999c2bf307fcdac6fab379089b8f92e6ab870ee9","planFileSha256":"994b45f8217d38c5d0bc41e973c7f727698ef9a9e848554baf6de50fd94f4063","sourceOwnerId":"synthetic-source","sourceGeneration":"synthetic-source-generation","sourcePid":48872,"appOwnerId":"synthetic-app","appGeneration":"synthetic-app-generation","appPid":456,"appCreatedAt":"2026-11-10T00:00:00.000Z"},"sequence":4,"predecessorSha256":"ea272c8a8edef2e14e3aac2bbe8d7010ee63192d18a72a0d2609cae03ab46ca6","sourceElapsedMs":20000.25,"payload":{"index":1,"startMs":10000,"endMs":20000,"observedThroughMs":20000.25,"cumulativeSamples":201,"observationDigest":"f8ca0735606a68bca5c578d3feabeae69020b51c88c05e6a93b70c4796db4a0c","lastObservationAtMs":20000.25,"streams":[{"taskId":"fixture-stream-0","bodyId":"runtime:stream-chat-0","chunks":201,"firstPayloadAtMs":0,"lastPayloadAtMs":20000.25,"maxGapMs":100.25,"textSha256":"46df0a8a8d53734100575151261886e4df5447f15df1e98c4ef7566df10701ab","utf8Bytes":2590,"recordRevision":"3972978507c2f8279793a546eb75058ae0a06e56192e3758ee003ebcd5ecb5a7"},{"taskId":"fixture-stream-1","bodyId":"runtime:stream-chat-1","chunks":200,"firstPayloadAtMs":100.25,"lastPayloadAtMs":20000.25,"maxGapMs":100.25,"textSha256":"6b2975ffc685c951ef6a3eae7f8b3f1f084eb8bbfacfa5f90d71bc5a265310c1","utf8Bytes":2556,"recordRevision":"04caeb0a5691e93fc294b53938c86cb5ef7b33dee589a71d49876dc759cd0cf7"},{"taskId":"fixture-stream-2","bodyId":"runtime:stream-chat-2","chunks":200,"firstPayloadAtMs":100.25,"lastPayloadAtMs":20000.25,"maxGapMs":100.25,"textSha256":"3c6adbe11aceab9157afd5f59a298736a0e13c98d120d21bc7f0db3248055772","utf8Bytes":2556,"recordRevision":"1bcc373f6165efbcd3e1b92f78471996a526cc7a356d7629febe89474e4c288e"},{"taskId":"fixture-stream-3","bodyId":"runtime:stream-chat-3","chunks":200,"firstPayloadAtMs":100.25,"lastPayloadAtMs":20000.25,"maxGapMs":100.25,"textSha256":"e39ce26faf5e1ecc38e1073826da276b8fa48d5f1ee7b026530cc83572f1e3da","utf8Bytes":2556,"recordRevision":"19f26776803fba55f5c66d9be5aa84141b608d941cae49eab517ef1d72c30a06"}],"fixedHistoryBinding":{"status":"unavailable","reason":"task-specific-history-revision-unavailable"}}}"#,
    "\n"
);
const FULL_CHECK02: &str = concat!(
    r#"{"schemaVersion":1,"scope":"continuation-source-phase-v3","kind":"checkpoint-02","binding":{"contractId":"continuation-measurement-v3-contract-2","contractSha256":"8990826feec9b51da304b315a2e71b606e6d56dd9e2bcfbdacb64f98f141ec1e","sourcePolicyId":"code-source-v3-guard4-cadence250-policy-1","sourcePolicySha256":"f179b320c2c24052d9c7e3067499f7e7c5393dcf3874b994082372ccf377ebe3","sessionId":"20261109-0000-4000-8000-000000000001","target":"native","phaseId":"synthetic-phase","planSha256":"00941b18e8c5ff07dc55148e999c2bf307fcdac6fab379089b8f92e6ab870ee9","planFileSha256":"994b45f8217d38c5d0bc41e973c7f727698ef9a9e848554baf6de50fd94f4063","sourceOwnerId":"synthetic-source","sourceGeneration":"synthetic-source-generation","sourcePid":48872,"appOwnerId":"synthetic-app","appGeneration":"synthetic-app-generation","appPid":456,"appCreatedAt":"2026-11-10T00:00:00.000Z"},"sequence":5,"predecessorSha256":"a5137367955b9faefdb5c9c87e00ecb85cd47db84c86818446330358ac28b0cb","sourceElapsedMs":30000.25,"payload":{"index":2,"startMs":20000,"endMs":30000,"observedThroughMs":30000.25,"cumulativeSamples":301,"observationDigest":"49a7fc25a980dfbd45485d52c95694a01b729de18ee0ebf0bd2e81e9ee6cd8f0","lastObservationAtMs":30000.25,"streams":[{"taskId":"fixture-stream-0","bodyId":"runtime:stream-chat-0","chunks":301,"firstPayloadAtMs":0,"lastPayloadAtMs":30000.25,"maxGapMs":100.25,"textSha256":"1ef344a2b4d728ef36e0f6421244ba282e3b205c43a1ac76d5076671722a46df","utf8Bytes":3911,"recordRevision":"8151afb4978450f571ab21a8f815ba7118a87b1919316abe622c3e8714e73322"},{"taskId":"fixture-stream-1","bodyId":"runtime:stream-chat-1","chunks":300,"firstPayloadAtMs":100.25,"lastPayloadAtMs":30000.25,"maxGapMs":100.25,"textSha256":"3ff4daece3a4e8c87567872683d76386391d872f5869b033b6e4726aaf544785","utf8Bytes":3877,"recordRevision":"bafc1b28bb4dbdfbbc061bf919896a846fd152e0aa8ab893e45d146ea506a706"},{"taskId":"fixture-stream-2","bodyId":"runtime:stream-chat-2","chunks":300,"firstPayloadAtMs":100.25,"lastPayloadAtMs":30000.25,"maxGapMs":100.25,"textSha256":"16f3c01779c0e4bc9b98bc91c4c4f83414893b93ace39f92868109f0fca232aa","utf8Bytes":3877,"recordRevision":"6061e9d2adf987a35cb2225ee5856deccf32de026b9fed6e2c69fa4207e19aa6"},{"taskId":"fixture-stream-3","bodyId":"runtime:stream-chat-3","chunks":300,"firstPayloadAtMs":100.25,"lastPayloadAtMs":30000.25,"maxGapMs":100.25,"textSha256":"40a8e9fe33c00c0c28a3d4a29b97a66215e2b90960a06adf23da7f330193139f","utf8Bytes":3877,"recordRevision":"35c70f5ac1ddfaf054579813b3cc62b5b341f35000620933cceec888aa31bb8a"}],"fixedHistoryBinding":{"status":"unavailable","reason":"task-specific-history-revision-unavailable"}}}"#,
    "\n"
);
const FULL_CHECK03: &str = concat!(
    r#"{"schemaVersion":1,"scope":"continuation-source-phase-v3","kind":"checkpoint-03","binding":{"contractId":"continuation-measurement-v3-contract-2","contractSha256":"8990826feec9b51da304b315a2e71b606e6d56dd9e2bcfbdacb64f98f141ec1e","sourcePolicyId":"code-source-v3-guard4-cadence250-policy-1","sourcePolicySha256":"f179b320c2c24052d9c7e3067499f7e7c5393dcf3874b994082372ccf377ebe3","sessionId":"20261109-0000-4000-8000-000000000001","target":"native","phaseId":"synthetic-phase","planSha256":"00941b18e8c5ff07dc55148e999c2bf307fcdac6fab379089b8f92e6ab870ee9","planFileSha256":"994b45f8217d38c5d0bc41e973c7f727698ef9a9e848554baf6de50fd94f4063","sourceOwnerId":"synthetic-source","sourceGeneration":"synthetic-source-generation","sourcePid":48872,"appOwnerId":"synthetic-app","appGeneration":"synthetic-app-generation","appPid":456,"appCreatedAt":"2026-11-10T00:00:00.000Z"},"sequence":6,"predecessorSha256":"f139899f793a73773fd4725bdf56f7085f1d66c3a86544471e049c3922714bf8","sourceElapsedMs":40000.25,"payload":{"index":3,"startMs":30000,"endMs":40000,"observedThroughMs":40000.25,"cumulativeSamples":401,"observationDigest":"1d2e94cf589c50e3ca0f75ea4432af0c1fa8a4805d89cef03f89080d471d0fa8","lastObservationAtMs":40000.25,"streams":[{"taskId":"fixture-stream-0","bodyId":"runtime:stream-chat-0","chunks":401,"firstPayloadAtMs":0,"lastPayloadAtMs":40000.25,"maxGapMs":100.25,"textSha256":"3ec732204e5bd4245b87e95c694a93f3cdfed28990aa2c9f5c9c3bb41f4c6793","utf8Bytes":5232,"recordRevision":"291478e49df6c107a8d25f5ab3f8152a9262ad90a376121429334c6a77f7e25d"},{"taskId":"fixture-stream-1","bodyId":"runtime:stream-chat-1","chunks":400,"firstPayloadAtMs":100.25,"lastPayloadAtMs":40000.25,"maxGapMs":100.25,"textSha256":"a1ad714923d5ac5d97d2c7a137d7b32da488da7cff4171e472fcd0b35094a802","utf8Bytes":5198,"recordRevision":"3c17078eea11f6b4df361c9bace38a10c182f7daa17cd49e9f2fbe61f0c09af1"},{"taskId":"fixture-stream-2","bodyId":"runtime:stream-chat-2","chunks":400,"firstPayloadAtMs":100.25,"lastPayloadAtMs":40000.25,"maxGapMs":100.25,"textSha256":"3693b1f9a0e9d82f267abde68c9820a5f3eec72a6c82b812c5c84dba8ca5cd1a","utf8Bytes":5198,"recordRevision":"0482ba96cbda0eb2a3ef5655e322231e11dcf7f1b00a47583d912af201fb11e8"},{"taskId":"fixture-stream-3","bodyId":"runtime:stream-chat-3","chunks":400,"firstPayloadAtMs":100.25,"lastPayloadAtMs":40000.25,"maxGapMs":100.25,"textSha256":"3a2f455795d1f0d4b5e00f937b3abac278a8bd73330dd11c8aca527c8ac6d004","utf8Bytes":5198,"recordRevision":"d4e9b7428344d9d87dd6e10321ecebade1499512a33745f48867ccc3effd2bd2"}],"fixedHistoryBinding":{"status":"unavailable","reason":"task-specific-history-revision-unavailable"}}}"#,
    "\n"
);
const FULL_CHECK04: &str = concat!(
    r#"{"schemaVersion":1,"scope":"continuation-source-phase-v3","kind":"checkpoint-04","binding":{"contractId":"continuation-measurement-v3-contract-2","contractSha256":"8990826feec9b51da304b315a2e71b606e6d56dd9e2bcfbdacb64f98f141ec1e","sourcePolicyId":"code-source-v3-guard4-cadence250-policy-1","sourcePolicySha256":"f179b320c2c24052d9c7e3067499f7e7c5393dcf3874b994082372ccf377ebe3","sessionId":"20261109-0000-4000-8000-000000000001","target":"native","phaseId":"synthetic-phase","planSha256":"00941b18e8c5ff07dc55148e999c2bf307fcdac6fab379089b8f92e6ab870ee9","planFileSha256":"994b45f8217d38c5d0bc41e973c7f727698ef9a9e848554baf6de50fd94f4063","sourceOwnerId":"synthetic-source","sourceGeneration":"synthetic-source-generation","sourcePid":48872,"appOwnerId":"synthetic-app","appGeneration":"synthetic-app-generation","appPid":456,"appCreatedAt":"2026-11-10T00:00:00.000Z"},"sequence":7,"predecessorSha256":"bbd69572667b9fdc8f7a46e17e1769404efb6d8b9318816964e59faf47656496","sourceElapsedMs":50000.25,"payload":{"index":4,"startMs":40000,"endMs":50000,"observedThroughMs":50000.25,"cumulativeSamples":501,"observationDigest":"bf5df85233c176b2586dfd2eeb295350ba3ff51e5dcc67bb80e763bc517a44a8","lastObservationAtMs":50000.25,"streams":[{"taskId":"fixture-stream-0","bodyId":"runtime:stream-chat-0","chunks":501,"firstPayloadAtMs":0,"lastPayloadAtMs":50000.25,"maxGapMs":100.25,"textSha256":"c267b51f2c1e1ebff2d56c646fce15620b8f1c7edb55c89abd5634b4e5fc0ce9","utf8Bytes":6553,"recordRevision":"0eea07feae121cd6ff85792c5d9cd1bf85a0d859c6bc0c3010eb170f84280f25"},{"taskId":"fixture-stream-1","bodyId":"runtime:stream-chat-1","chunks":500,"firstPayloadAtMs":100.25,"lastPayloadAtMs":50000.25,"maxGapMs":100.25,"textSha256":"297f4122849597ecd3401b86d733751352056accda6e8e2a97922ccbb17b4f64","utf8Bytes":6519,"recordRevision":"0f5406f095e68bc692153f1dbdd4c33ebe9c730f19597c6b47a9bf29b97e92d5"},{"taskId":"fixture-stream-2","bodyId":"runtime:stream-chat-2","chunks":500,"firstPayloadAtMs":100.25,"lastPayloadAtMs":50000.25,"maxGapMs":100.25,"textSha256":"215474aadef1ab94b4ddedbaa1b5b000c31711810b2fde04691cb3504771ba1c","utf8Bytes":6519,"recordRevision":"56979f92bf18d5b9c1fb3a180cd0bd55a16a2a08c55c4fbd5c471d98f26acd64"},{"taskId":"fixture-stream-3","bodyId":"runtime:stream-chat-3","chunks":500,"firstPayloadAtMs":100.25,"lastPayloadAtMs":50000.25,"maxGapMs":100.25,"textSha256":"cbf97cb09fe28980265a8773654181cdb2e03514c61f41a03f15fc6bc015a51e","utf8Bytes":6519,"recordRevision":"95cfa7a71210591afad80474e58b11dec7838af61caee5deb0b7a356401029d3"}],"fixedHistoryBinding":{"status":"unavailable","reason":"task-specific-history-revision-unavailable"}}}"#,
    "\n"
);
const FULL_CHECK05: &str = concat!(
    r#"{"schemaVersion":1,"scope":"continuation-source-phase-v3","kind":"checkpoint-05","binding":{"contractId":"continuation-measurement-v3-contract-2","contractSha256":"8990826feec9b51da304b315a2e71b606e6d56dd9e2bcfbdacb64f98f141ec1e","sourcePolicyId":"code-source-v3-guard4-cadence250-policy-1","sourcePolicySha256":"f179b320c2c24052d9c7e3067499f7e7c5393dcf3874b994082372ccf377ebe3","sessionId":"20261109-0000-4000-8000-000000000001","target":"native","phaseId":"synthetic-phase","planSha256":"00941b18e8c5ff07dc55148e999c2bf307fcdac6fab379089b8f92e6ab870ee9","planFileSha256":"994b45f8217d38c5d0bc41e973c7f727698ef9a9e848554baf6de50fd94f4063","sourceOwnerId":"synthetic-source","sourceGeneration":"synthetic-source-generation","sourcePid":48872,"appOwnerId":"synthetic-app","appGeneration":"synthetic-app-generation","appPid":456,"appCreatedAt":"2026-11-10T00:00:00.000Z"},"sequence":8,"predecessorSha256":"6ac436f0165772bc6c099461b228cb1190677174e7e455dfdaca04f1903983f8","sourceElapsedMs":60000.25,"payload":{"index":5,"startMs":50000,"endMs":60000,"observedThroughMs":60000.25,"cumulativeSamples":601,"observationDigest":"5ff00e672e30c351c91ea998d4f1ff7d1f1c2626b5698275bc99718dbd5f78ff","lastObservationAtMs":60000.25,"streams":[{"taskId":"fixture-stream-0","bodyId":"runtime:stream-chat-0","chunks":601,"firstPayloadAtMs":0,"lastPayloadAtMs":60000.25,"maxGapMs":100.25,"textSha256":"b83a5a92adf0028f31a0472192a8425df749e17ff91436c1501aba9662a2d03f","utf8Bytes":7874,"recordRevision":"71d3ad5aa4d4c8a181a13f044efcd72e3e2e2d1cd3c01dad15f8335230fb4c88"},{"taskId":"fixture-stream-1","bodyId":"runtime:stream-chat-1","chunks":600,"firstPayloadAtMs":100.25,"lastPayloadAtMs":60000.25,"maxGapMs":100.25,"textSha256":"3dffcdbcf87b2a1e79fed6d8321debce3d349c9475abe777122b3f6a4427d036","utf8Bytes":7840,"recordRevision":"3bbd32108e7c028692a0803d31f93f9c367bcc5206af1a3890b9ec8125b33fd0"},{"taskId":"fixture-stream-2","bodyId":"runtime:stream-chat-2","chunks":600,"firstPayloadAtMs":100.25,"lastPayloadAtMs":60000.25,"maxGapMs":100.25,"textSha256":"f1e696bc040c352126668fc4f3966f216db1414470c0ebbc46a603842d50254a","utf8Bytes":7840,"recordRevision":"e345b760c96ba5b40edb141daebd3d759bb3b8cae4e7c0bdcecf75bd84a6b8d6"},{"taskId":"fixture-stream-3","bodyId":"runtime:stream-chat-3","chunks":600,"firstPayloadAtMs":100.25,"lastPayloadAtMs":60000.25,"maxGapMs":100.25,"textSha256":"e649e135def4ec8c80600e43afcfd1a59bf11a8e9831829823f42fb5825e183d","utf8Bytes":7840,"recordRevision":"fb8453829504c089fd33b006995916ff9a30f68d2dcfae6a6b7cc5889fadec41"}],"fixedHistoryBinding":{"status":"unavailable","reason":"task-specific-history-revision-unavailable"}}}"#,
    "\n"
);
const FULL_CHECK06: &str = concat!(
    r#"{"schemaVersion":1,"scope":"continuation-source-phase-v3","kind":"checkpoint-06","binding":{"contractId":"continuation-measurement-v3-contract-2","contractSha256":"8990826feec9b51da304b315a2e71b606e6d56dd9e2bcfbdacb64f98f141ec1e","sourcePolicyId":"code-source-v3-guard4-cadence250-policy-1","sourcePolicySha256":"f179b320c2c24052d9c7e3067499f7e7c5393dcf3874b994082372ccf377ebe3","sessionId":"20261109-0000-4000-8000-000000000001","target":"native","phaseId":"synthetic-phase","planSha256":"00941b18e8c5ff07dc55148e999c2bf307fcdac6fab379089b8f92e6ab870ee9","planFileSha256":"994b45f8217d38c5d0bc41e973c7f727698ef9a9e848554baf6de50fd94f4063","sourceOwnerId":"synthetic-source","sourceGeneration":"synthetic-source-generation","sourcePid":48872,"appOwnerId":"synthetic-app","appGeneration":"synthetic-app-generation","appPid":456,"appCreatedAt":"2026-11-10T00:00:00.000Z"},"sequence":9,"predecessorSha256":"61dc0ed227e338e0000fcf97e2a27f489ac116f7555a3042dccf340bd7e4169c","sourceElapsedMs":70000.25,"payload":{"index":6,"startMs":60000,"endMs":70000,"observedThroughMs":70000.25,"cumulativeSamples":701,"observationDigest":"c5f733cee2767953d061830ece942fc5c9550305efb8c65bcde4a314383dda9a","lastObservationAtMs":70000.25,"streams":[{"taskId":"fixture-stream-0","bodyId":"runtime:stream-chat-0","chunks":701,"firstPayloadAtMs":0,"lastPayloadAtMs":70000.25,"maxGapMs":100.25,"textSha256":"ded9c652379ed2c376358764f8bd24950ee65e0ab7657e3e743f01115f321d37","utf8Bytes":9195,"recordRevision":"958da9aa524dc7761bdce1dddacde88f218e6bb250deef80e57981e58ca97d80"},{"taskId":"fixture-stream-1","bodyId":"runtime:stream-chat-1","chunks":700,"firstPayloadAtMs":100.25,"lastPayloadAtMs":70000.25,"maxGapMs":100.25,"textSha256":"5ca7e5c4afa4e6e35152a6047dccdf153a11230a611324059f658e91d639c31e","utf8Bytes":9161,"recordRevision":"1e579be2910215193dc590153f6eda706ed5c2d9bcd2780698dbc2e54e695a84"},{"taskId":"fixture-stream-2","bodyId":"runtime:stream-chat-2","chunks":700,"firstPayloadAtMs":100.25,"lastPayloadAtMs":70000.25,"maxGapMs":100.25,"textSha256":"fe64c2dfabfe85bc63b6c918419d2c437bb17e15c8d93e0329fa28de55311d9b","utf8Bytes":9161,"recordRevision":"2a34a90977ab8dd64fb741d76b87b12f2bd2957d90aa4172e616790c80112cb2"},{"taskId":"fixture-stream-3","bodyId":"runtime:stream-chat-3","chunks":700,"firstPayloadAtMs":100.25,"lastPayloadAtMs":70000.25,"maxGapMs":100.25,"textSha256":"d2995409544bab7855b44261d10881db2e5a6cd6cee4d8cd116c9c9e2d922eb5","utf8Bytes":9161,"recordRevision":"18116a745247b0884a20a877518a92f0f4e4c96296ccce502cccd3344d409408"}],"fixedHistoryBinding":{"status":"unavailable","reason":"task-specific-history-revision-unavailable"}}}"#,
    "\n"
);
const FULL_CHECK07: &str = concat!(
    r#"{"schemaVersion":1,"scope":"continuation-source-phase-v3","kind":"checkpoint-07","binding":{"contractId":"continuation-measurement-v3-contract-2","contractSha256":"8990826feec9b51da304b315a2e71b606e6d56dd9e2bcfbdacb64f98f141ec1e","sourcePolicyId":"code-source-v3-guard4-cadence250-policy-1","sourcePolicySha256":"f179b320c2c24052d9c7e3067499f7e7c5393dcf3874b994082372ccf377ebe3","sessionId":"20261109-0000-4000-8000-000000000001","target":"native","phaseId":"synthetic-phase","planSha256":"00941b18e8c5ff07dc55148e999c2bf307fcdac6fab379089b8f92e6ab870ee9","planFileSha256":"994b45f8217d38c5d0bc41e973c7f727698ef9a9e848554baf6de50fd94f4063","sourceOwnerId":"synthetic-source","sourceGeneration":"synthetic-source-generation","sourcePid":48872,"appOwnerId":"synthetic-app","appGeneration":"synthetic-app-generation","appPid":456,"appCreatedAt":"2026-11-10T00:00:00.000Z"},"sequence":10,"predecessorSha256":"5718791488dbf70651588ddfa287770375490a613ff30817969574f869801f97","sourceElapsedMs":80000.25,"payload":{"index":7,"startMs":70000,"endMs":80000,"observedThroughMs":80000.25,"cumulativeSamples":801,"observationDigest":"cfd270f0077a72c0f1fd19828202626c8adb3cc1a2456d5397e0b2c224d1ad23","lastObservationAtMs":80000.25,"streams":[{"taskId":"fixture-stream-0","bodyId":"runtime:stream-chat-0","chunks":801,"firstPayloadAtMs":0,"lastPayloadAtMs":80000.25,"maxGapMs":100.25,"textSha256":"64fa47b07881369d058865588f18450623ba53f51c14311f1fdb75b88a066d0f","utf8Bytes":10516,"recordRevision":"fd125fa751eb07b5e333f83b4e0f413e9d82ebed9d79a2152d8cd7ee797fd287"},{"taskId":"fixture-stream-1","bodyId":"runtime:stream-chat-1","chunks":800,"firstPayloadAtMs":100.25,"lastPayloadAtMs":80000.25,"maxGapMs":100.25,"textSha256":"813b396384dfa53d121e695a69369185ad5bb18f2bdcb3f928f10181df10bc9b","utf8Bytes":10482,"recordRevision":"83f8fb2386cacb65eab8ec5ed9a3f7dba5a06c28e9318886396eedfca4650f82"},{"taskId":"fixture-stream-2","bodyId":"runtime:stream-chat-2","chunks":800,"firstPayloadAtMs":100.25,"lastPayloadAtMs":80000.25,"maxGapMs":100.25,"textSha256":"7725d8510126174713a8d9f980b8a0dafcff1a6c55fbe5307d083b739ef673d9","utf8Bytes":10482,"recordRevision":"8d297c7f9d56c8c9e0144e454694b7c426c24ed77c34b68f014b98646a32a72b"},{"taskId":"fixture-stream-3","bodyId":"runtime:stream-chat-3","chunks":800,"firstPayloadAtMs":100.25,"lastPayloadAtMs":80000.25,"maxGapMs":100.25,"textSha256":"bd7c55c18235e00c21de377679be31a3418e4760cdbdf9b3c2c9dd6f8ece77e8","utf8Bytes":10482,"recordRevision":"f7d28dbf191bfd7c686f99d35f004b97c36ffa279a37b46a6e33a6b0e1ae1868"}],"fixedHistoryBinding":{"status":"unavailable","reason":"task-specific-history-revision-unavailable"}}}"#,
    "\n"
);
const FULL_CHECK08: &str = concat!(
    r#"{"schemaVersion":1,"scope":"continuation-source-phase-v3","kind":"checkpoint-08","binding":{"contractId":"continuation-measurement-v3-contract-2","contractSha256":"8990826feec9b51da304b315a2e71b606e6d56dd9e2bcfbdacb64f98f141ec1e","sourcePolicyId":"code-source-v3-guard4-cadence250-policy-1","sourcePolicySha256":"f179b320c2c24052d9c7e3067499f7e7c5393dcf3874b994082372ccf377ebe3","sessionId":"20261109-0000-4000-8000-000000000001","target":"native","phaseId":"synthetic-phase","planSha256":"00941b18e8c5ff07dc55148e999c2bf307fcdac6fab379089b8f92e6ab870ee9","planFileSha256":"994b45f8217d38c5d0bc41e973c7f727698ef9a9e848554baf6de50fd94f4063","sourceOwnerId":"synthetic-source","sourceGeneration":"synthetic-source-generation","sourcePid":48872,"appOwnerId":"synthetic-app","appGeneration":"synthetic-app-generation","appPid":456,"appCreatedAt":"2026-11-10T00:00:00.000Z"},"sequence":11,"predecessorSha256":"cec633b0c2de8d01d47f75d03dbe0933375a62fcb6dcecf1f80a9a50121c8839","sourceElapsedMs":90000.25,"payload":{"index":8,"startMs":80000,"endMs":90000,"observedThroughMs":90000.25,"cumulativeSamples":901,"observationDigest":"50fe34eeb03a4759f41232f963a496a239538be3ae362fff9f2a0f57e7e7069c","lastObservationAtMs":90000.25,"streams":[{"taskId":"fixture-stream-0","bodyId":"runtime:stream-chat-0","chunks":901,"firstPayloadAtMs":0,"lastPayloadAtMs":90000.25,"maxGapMs":100.25,"textSha256":"b175db32f9693d80ac3827601a6359e23f5b5ab0bef1a7c091fe8914cd5880ef","utf8Bytes":11837,"recordRevision":"1af9c8b38ca4b9e3fb08362df46e2df2af5a5796212d20426a4d0c3ec37b41d9"},{"taskId":"fixture-stream-1","bodyId":"runtime:stream-chat-1","chunks":900,"firstPayloadAtMs":100.25,"lastPayloadAtMs":90000.25,"maxGapMs":100.25,"textSha256":"0722cd1da8219058e498ada3eef5e42380bc4b6d0075b7989dc15f8f87e2a361","utf8Bytes":11803,"recordRevision":"631f5ab26da3a6b394406ebc819183a805db86b77363127c07fed0ad69cc49b7"},{"taskId":"fixture-stream-2","bodyId":"runtime:stream-chat-2","chunks":900,"firstPayloadAtMs":100.25,"lastPayloadAtMs":90000.25,"maxGapMs":100.25,"textSha256":"bb7433cb8e4d83c5d665147ae03b2ad70e13e4a01f99f43cf7ded9fc73f96fc9","utf8Bytes":11803,"recordRevision":"6cb546c5f6f73b0396d6f4ca1970a67cd0f35211f2127b7b03ee98e9edad9a37"},{"taskId":"fixture-stream-3","bodyId":"runtime:stream-chat-3","chunks":900,"firstPayloadAtMs":100.25,"lastPayloadAtMs":90000.25,"maxGapMs":100.25,"textSha256":"b457332cf73f12c1d2daf5c1dced7dfecf9d002a6202b7a1210741eaf7d2179a","utf8Bytes":11803,"recordRevision":"1ee0bbbe08bd5484637079ab0277231a14b0b68354b3c8a3eb17ab74d10c9e3e"}],"fixedHistoryBinding":{"status":"unavailable","reason":"task-specific-history-revision-unavailable"}}}"#,
    "\n"
);
const FULL_CHECK09: &str = concat!(
    r#"{"schemaVersion":1,"scope":"continuation-source-phase-v3","kind":"checkpoint-09","binding":{"contractId":"continuation-measurement-v3-contract-2","contractSha256":"8990826feec9b51da304b315a2e71b606e6d56dd9e2bcfbdacb64f98f141ec1e","sourcePolicyId":"code-source-v3-guard4-cadence250-policy-1","sourcePolicySha256":"f179b320c2c24052d9c7e3067499f7e7c5393dcf3874b994082372ccf377ebe3","sessionId":"20261109-0000-4000-8000-000000000001","target":"native","phaseId":"synthetic-phase","planSha256":"00941b18e8c5ff07dc55148e999c2bf307fcdac6fab379089b8f92e6ab870ee9","planFileSha256":"994b45f8217d38c5d0bc41e973c7f727698ef9a9e848554baf6de50fd94f4063","sourceOwnerId":"synthetic-source","sourceGeneration":"synthetic-source-generation","sourcePid":48872,"appOwnerId":"synthetic-app","appGeneration":"synthetic-app-generation","appPid":456,"appCreatedAt":"2026-11-10T00:00:00.000Z"},"sequence":12,"predecessorSha256":"54ae13c3bf51fcc27549e7b7860eaf81e10078384609376d1854546df1117512","sourceElapsedMs":100000.25,"payload":{"index":9,"startMs":90000,"endMs":100000,"observedThroughMs":100000.25,"cumulativeSamples":1001,"observationDigest":"fd497653a55e86b09748a6ffe6aa8b30250c7df0f9004258fa3ddb43ed558c17","lastObservationAtMs":100000.25,"streams":[{"taskId":"fixture-stream-0","bodyId":"runtime:stream-chat-0","chunks":1001,"firstPayloadAtMs":0,"lastPayloadAtMs":100000.25,"maxGapMs":100.25,"textSha256":"ab9fb28405de13e95817386ae53f13bddd339199a3ff0e69ec60f3ae557cf123","utf8Bytes":13158,"recordRevision":"e59503c67a46d112db4c4d8d56e0654d46ca6871da290500ebc970b039e5186b"},{"taskId":"fixture-stream-1","bodyId":"runtime:stream-chat-1","chunks":1000,"firstPayloadAtMs":100.25,"lastPayloadAtMs":100000.25,"maxGapMs":100.25,"textSha256":"d2303ab137cf59357cc5ece7b5760424fe3a210b9cab1a92e9689781596ca612","utf8Bytes":13124,"recordRevision":"e7e79935dc36ad8a7d2f423ca9611da62d861dde8333f4c1d04da101f79a3e1e"},{"taskId":"fixture-stream-2","bodyId":"runtime:stream-chat-2","chunks":1000,"firstPayloadAtMs":100.25,"lastPayloadAtMs":100000.25,"maxGapMs":100.25,"textSha256":"475b39d39c37c0d6ad3310ece8f586dde944d3cf437cb54a76dbe8d399aab014","utf8Bytes":13124,"recordRevision":"f581dfd358decc5424ba038124e51f4d45f47bbeab72b9882d74ddaf276e3c10"},{"taskId":"fixture-stream-3","bodyId":"runtime:stream-chat-3","chunks":1000,"firstPayloadAtMs":100.25,"lastPayloadAtMs":100000.25,"maxGapMs":100.25,"textSha256":"228d6247aef33294f61d61a919229756acf3422451691d462778cb84c2f3af57","utf8Bytes":13124,"recordRevision":"1b287cf5616409a0e9cd255873d14c4b9bb595999a064516ea43fad382343ea0"}],"fixedHistoryBinding":{"status":"unavailable","reason":"task-specific-history-revision-unavailable"}}}"#,
    "\n"
);
const FULL_CHECK10: &str = concat!(
    r#"{"schemaVersion":1,"scope":"continuation-source-phase-v3","kind":"checkpoint-10","binding":{"contractId":"continuation-measurement-v3-contract-2","contractSha256":"8990826feec9b51da304b315a2e71b606e6d56dd9e2bcfbdacb64f98f141ec1e","sourcePolicyId":"code-source-v3-guard4-cadence250-policy-1","sourcePolicySha256":"f179b320c2c24052d9c7e3067499f7e7c5393dcf3874b994082372ccf377ebe3","sessionId":"20261109-0000-4000-8000-000000000001","target":"native","phaseId":"synthetic-phase","planSha256":"00941b18e8c5ff07dc55148e999c2bf307fcdac6fab379089b8f92e6ab870ee9","planFileSha256":"994b45f8217d38c5d0bc41e973c7f727698ef9a9e848554baf6de50fd94f4063","sourceOwnerId":"synthetic-source","sourceGeneration":"synthetic-source-generation","sourcePid":48872,"appOwnerId":"synthetic-app","appGeneration":"synthetic-app-generation","appPid":456,"appCreatedAt":"2026-11-10T00:00:00.000Z"},"sequence":13,"predecessorSha256":"b2266f4310d93968103ecc820435776169e5ab82d1198a3133cbb37e796fb4d5","sourceElapsedMs":110000.25,"payload":{"index":10,"startMs":100000,"endMs":110000,"observedThroughMs":110000.25,"cumulativeSamples":1101,"observationDigest":"744a6273536a4a11cc07af390f6aa9f02a2010bfd9ce22b96eba0dfb4d13da6a","lastObservationAtMs":110000.25,"streams":[{"taskId":"fixture-stream-0","bodyId":"runtime:stream-chat-0","chunks":1101,"firstPayloadAtMs":0,"lastPayloadAtMs":110000.25,"maxGapMs":100.25,"textSha256":"cc5ccf094d01bb07fa84b25d98968b6ff1c4c36de7161e3cb564d5f1c33c2f6d","utf8Bytes":14575,"recordRevision":"b9cd06b9159e14a3f4427abcb1c2564596f2796bb483c5b5272df17ec8f5974c"},{"taskId":"fixture-stream-1","bodyId":"runtime:stream-chat-1","chunks":1100,"firstPayloadAtMs":100.25,"lastPayloadAtMs":110000.25,"maxGapMs":100.25,"textSha256":"b8fff2d7b968db5ee44e3d502bb153f0b896619993839dc38ca270c8ee21c255","utf8Bytes":14541,"recordRevision":"1338ef4545fc47893edb3c06136a6afde3f17fe4047c2b163e642ed493d955a0"},{"taskId":"fixture-stream-2","bodyId":"runtime:stream-chat-2","chunks":1100,"firstPayloadAtMs":100.25,"lastPayloadAtMs":110000.25,"maxGapMs":100.25,"textSha256":"51b1d4d0e56c7cc8b2a296d0befaf73324ba4b04ff5dba10a3d59357bbb30582","utf8Bytes":14541,"recordRevision":"94e952c8ba939014b9f84a153e2aa11e1245433d9179ce2d0bcdd5a39abf98ee"},{"taskId":"fixture-stream-3","bodyId":"runtime:stream-chat-3","chunks":1100,"firstPayloadAtMs":100.25,"lastPayloadAtMs":110000.25,"maxGapMs":100.25,"textSha256":"933ee561f067511e91a5791f81a8af0b3477aa54f9247b42194399d08c76893a","utf8Bytes":14541,"recordRevision":"0af87a914dfc584f4ceffb0f18b183b2b15d5c40cdb7288dd2b419d665e437d7"}],"fixedHistoryBinding":{"status":"unavailable","reason":"task-specific-history-revision-unavailable"}}}"#,
    "\n"
);
const FULL_CHECK11: &str = concat!(
    r#"{"schemaVersion":1,"scope":"continuation-source-phase-v3","kind":"checkpoint-11","binding":{"contractId":"continuation-measurement-v3-contract-2","contractSha256":"8990826feec9b51da304b315a2e71b606e6d56dd9e2bcfbdacb64f98f141ec1e","sourcePolicyId":"code-source-v3-guard4-cadence250-policy-1","sourcePolicySha256":"f179b320c2c24052d9c7e3067499f7e7c5393dcf3874b994082372ccf377ebe3","sessionId":"20261109-0000-4000-8000-000000000001","target":"native","phaseId":"synthetic-phase","planSha256":"00941b18e8c5ff07dc55148e999c2bf307fcdac6fab379089b8f92e6ab870ee9","planFileSha256":"994b45f8217d38c5d0bc41e973c7f727698ef9a9e848554baf6de50fd94f4063","sourceOwnerId":"synthetic-source","sourceGeneration":"synthetic-source-generation","sourcePid":48872,"appOwnerId":"synthetic-app","appGeneration":"synthetic-app-generation","appPid":456,"appCreatedAt":"2026-11-10T00:00:00.000Z"},"sequence":14,"predecessorSha256":"cf4d6d42dc5dc85aebaf13bf107e53d2c33a125d2d420e7ce15b7a1a5b952f99","sourceElapsedMs":120000.25,"payload":{"index":11,"startMs":110000,"endMs":120000,"observedThroughMs":120000.25,"cumulativeSamples":1201,"observationDigest":"271e7e6ddc1940a08216753ba63c7fcb044f03a96eadb8ed98954854d9b27c0d","lastObservationAtMs":120000.25,"streams":[{"taskId":"fixture-stream-0","bodyId":"runtime:stream-chat-0","chunks":1201,"firstPayloadAtMs":0,"lastPayloadAtMs":120000.25,"maxGapMs":100.25,"textSha256":"39fe22316d1615e5d38ebb5e798011f9ee44e2c23e611491870246048bb1a652","utf8Bytes":15990,"recordRevision":"d19b68cbbc2532a07c352773c16daad89d34a71aa3fd297532184a5197245557"},{"taskId":"fixture-stream-1","bodyId":"runtime:stream-chat-1","chunks":1200,"firstPayloadAtMs":100.25,"lastPayloadAtMs":120000.25,"maxGapMs":100.25,"textSha256":"fcc92a7e7051c8f0dfc5e18cf385d0837949b6cf52376577c8a7bedf43d80670","utf8Bytes":15958,"recordRevision":"76ede153828231364c52b19ef11426252288a7f86a49d25ec0be8224d85d4b6b"},{"taskId":"fixture-stream-2","bodyId":"runtime:stream-chat-2","chunks":1200,"firstPayloadAtMs":100.25,"lastPayloadAtMs":120000.25,"maxGapMs":100.25,"textSha256":"15ebc3573b2967d540ec67773adc8fe40fcf0d2fcd9c9bfbfd9bba6ad9c3bc8b","utf8Bytes":15958,"recordRevision":"291eccc1b548ea783b6d34702f648355cae29f97ad6eff668c4fe725ab3283ee"},{"taskId":"fixture-stream-3","bodyId":"runtime:stream-chat-3","chunks":1200,"firstPayloadAtMs":100.25,"lastPayloadAtMs":120000.25,"maxGapMs":100.25,"textSha256":"d2d32c25cc349c5b07149b1783c97ae9d7db7c34bb6342dc69b37eb72b453bd6","utf8Bytes":15958,"recordRevision":"d7c0a1b87ee269d27b5d1ee658f9d3eee4899aae1018bec4158a4941e89a8cee"}],"fixedHistoryBinding":{"status":"unavailable","reason":"task-specific-history-revision-unavailable"}}}"#,
    "\n"
);

#[test]
fn actual_fixed_worker_consumes_full_captured_source_chain_without_claiming_runtime_acceptance() {
    let f = Fixture::new();
    let owner = f.owner();
    let p = plan("full120s-code-active120");
    let mut b = binding(&p);
    b.source_pid = 48872;
    b.plan_file_sha256 = "994b45f8217d38c5d0bc41e973c7f727698ef9a9e848554baf6de50fd94f4063".into();
    assert_eq!(
        serde_json::from_str::<Value>(FULL_ARMED).unwrap()["binding"],
        serde_json::to_value(&b).unwrap()
    );
    assert_eq!(
        hash(FULL_ARMED.as_bytes()),
        "dcba3c0acded01787d29a21cef00d11de424152065528fd2fdc95a52c653f4c6"
    );
    assert_eq!(
        hash(FULL_ACTIVE.as_bytes()),
        "5ed932a66df774b7e019ba5a00d28240562ef34ae11a58e16c4c13def3a80a27"
    );
    let mut t = MeasurementTransport::synthetic(owner.clone(), p, b).unwrap();
    let origin = Instant::now();
    let limit = Duration::from_secs(2);
    f.source("armed", FULL_ARMED.as_bytes());
    t.try_read(Slot::Armed, origin, origin + limit).unwrap();
    t.settle_fixture(origin, Duration::from_secs(5)).unwrap();
    t.publish_captured_ready_fixture(FULL_READY.as_bytes(), origin, origin + limit)
        .unwrap();
    t.settle_fixture(origin, Duration::from_secs(5)).unwrap();
    assert_eq!(
        fs::read(f.phase.join("ui-ready.json")).unwrap(),
        FULL_READY.as_bytes()
    );
    f.source("active", FULL_ACTIVE.as_bytes());
    t.try_read(Slot::Active, origin, origin + limit).unwrap();
    t.settle_fixture(origin, Duration::from_secs(5)).unwrap();
    t.publish_captured_started_fixture(FULL_STARTED.as_bytes(), origin, origin + limit)
        .unwrap();
    t.settle_fixture(origin, Duration::from_secs(5)).unwrap();
    assert_eq!(
        fs::read(f.phase.join("ui-started.json")).unwrap(),
        FULL_STARTED.as_bytes()
    );
    let all = [
        FULL_CHECK00,
        FULL_CHECK01,
        FULL_CHECK02,
        FULL_CHECK03,
        FULL_CHECK04,
        FULL_CHECK05,
        FULL_CHECK06,
        FULL_CHECK07,
        FULL_CHECK08,
        FULL_CHECK09,
        FULL_CHECK10,
        FULL_CHECK11,
    ];
    for (index, raw) in all.iter().enumerate() {
        if index == 11 {
            let end = origin + Duration::from_millis(120000);
            t.publish_captured_ended_fixture(FULL_ENDED.as_bytes(), end, end + limit)
                .unwrap();
            t.settle_fixture(end, Duration::from_secs(5)).unwrap();
            assert_eq!(
                fs::read(f.phase.join("ui-ended.json")).unwrap(),
                FULL_ENDED.as_bytes()
            );
        }
        let now = if index == 11 {
            origin + Duration::from_millis(120000)
        } else {
            origin
        };
        f.source(&format!("checkpoint-{index:02}"), raw.as_bytes());
        t.try_read(Slot::Checkpoint(index as u8), now, now + limit)
            .unwrap();
        t.settle_fixture(now, Duration::from_secs(5)).unwrap();
        assert_eq!(t.snapshot().source_sequence, 3 + index as u64);
    }
    let end = origin + Duration::from_millis(120000);
    for (name, slot, raw) in [
        ("guard", Slot::Guard, FULL_GUARD),
        ("terminal", Slot::Terminal, FULL_TERMINAL),
    ] {
        f.source(name, raw.as_bytes());
        t.try_read(slot, end, end + limit).unwrap();
        t.settle_fixture(end, Duration::from_secs(5)).unwrap();
    }
    assert_eq!(t.snapshot().source_sequence, 16);
    assert_eq!(t.snapshot().state, State::Terminal);
    assert!(PilotProfile::open(&f.root, &f.data).is_err());
    assert!(Arc::strong_count(&owner) >= 2);
    // Source terminal is fixture lineage evidence only; it is not visible UI or product acceptance.
    t.stop();
    let retire_by = Instant::now() + Duration::from_secs(5);
    while !t.retire().unwrap() {
        assert!(Instant::now() < retire_by, "owned worker must settle");
        std::thread::yield_now();
    }
}

fn full_capture_running_fixture() -> (
    Fixture,
    Arc<PilotProfile>,
    PhaseBinding,
    MeasurementTransport,
    Instant,
) {
    let f = Fixture::new();
    let owner = f.owner();
    let p = plan("full120s-code-active120");
    let mut b = binding(&p);
    b.source_pid = 48872;
    b.plan_file_sha256 = "994b45f8217d38c5d0bc41e973c7f727698ef9a9e848554baf6de50fd94f4063".into();
    let mut t = MeasurementTransport::synthetic(owner.clone(), p, b.clone()).unwrap();
    t.observe_fixture(Slot::Armed, Some(FULL_ARMED.as_bytes()))
        .unwrap();
    let now = Instant::now();
    t.publish_captured_ready_fixture(FULL_READY.as_bytes(), now, now + Duration::from_secs(2))
        .unwrap();
    t.settle_fixture(now, Duration::from_secs(5)).unwrap();
    t.observe_fixture(Slot::Active, Some(FULL_ACTIVE.as_bytes()))
        .unwrap();
    let origin = Instant::now();
    t.start_fixture(origin, &"d".repeat(64)).unwrap();
    (f, owner, b, t, origin)
}
fn full_checkpoints(t: &mut MeasurementTransport) {
    for (index, raw) in [
        FULL_CHECK00,
        FULL_CHECK01,
        FULL_CHECK02,
        FULL_CHECK03,
        FULL_CHECK04,
        FULL_CHECK05,
        FULL_CHECK06,
        FULL_CHECK07,
        FULL_CHECK08,
        FULL_CHECK09,
        FULL_CHECK10,
        FULL_CHECK11,
    ]
    .iter()
    .enumerate()
    {
        t.observe_fixture(Slot::Checkpoint(index as u8), Some(raw.as_bytes()))
            .unwrap();
    }
}
#[test]
fn captured_active_rejects_nested_schema_binding_and_counter_variants() {
    for variant in 0..6 {
        let f = Fixture::new();
        let owner = f.owner();
        let p = plan("full120s-code-active120");
        let mut b = binding(&p);
        b.source_pid = 48872;
        b.plan_file_sha256 =
            "994b45f8217d38c5d0bc41e973c7f727698ef9a9e848554baf6de50fd94f4063".into();
        let mut t = MeasurementTransport::synthetic(owner, p, b).unwrap();
        t.observe_fixture(Slot::Armed, Some(FULL_ARMED.as_bytes()))
            .unwrap();
        let now = Instant::now();
        t.publish_captured_ready_fixture(FULL_READY.as_bytes(), now, now + Duration::from_secs(2))
            .unwrap();
        t.settle_fixture(now, Duration::from_secs(5)).unwrap();
        let mut v: Value = serde_json::from_str(FULL_ACTIVE).unwrap();
        match variant {
            0 => v["binding"]["sourceGeneration"] = json!("different"),
            1 => v["binding"]["planFileSha256"] = json!("0".repeat(64)),
            2 => v["payload"]["streams"][0]["extra"] = json!(true),
            3 => v["payload"]["streams"][0]["chunks"] = json!(9007199254740992u64),
            4 => v["payload"]["firstPayloadAtMs"][3] = json!(0),
            5 => v["sourceElapsedMs"] = Value::Null,
            _ => unreachable!(),
        }
        assert!(
            t.observe_fixture(Slot::Active, Some(&serde_json::to_vec(&v).unwrap()))
                .is_err(),
            "variant {variant}"
        );
        assert_eq!(t.snapshot().state, State::Failed);
    }
}
#[test]
fn captured_checkpoint_and_guard_reject_schema_and_lineage_variants() {
    for variant in 0..4 {
        let (_f, _o, _b, mut t, origin) = full_capture_running_fixture();
        let mut v: Value = serde_json::from_str(if variant < 3 {
            FULL_CHECK00
        } else {
            FULL_GUARD
        })
        .unwrap();
        if variant == 3 {
            t.end_fixture(origin + Duration::from_millis(120000), &"e".repeat(64))
                .unwrap();
            full_checkpoints(&mut t);
        }
        match variant {
            0 => v["payload"]["index"] = json!(1),
            1 => v["predecessorSha256"] = json!("0".repeat(64)),
            2 => v["payload"]["streams"][1]["recordRevision"] = Value::Null,
            3 => v["payload"]["endMs"] = json!(124001),
            _ => unreachable!(),
        }
        let slot = if variant == 3 {
            Slot::Guard
        } else {
            Slot::Checkpoint(0)
        };
        assert!(
            t.observe_fixture(slot, Some(&serde_json::to_vec(&v).unwrap()))
                .is_err(),
            "variant {variant}"
        );
    }
}
#[test]
fn terminal_requires_exact_end_lineage_and_source_fields() {
    for variant in 0..3 {
        let (_f, _o, _b, mut t, origin) = full_capture_running_fixture();
        let ended = t
            .end_fixture(origin + Duration::from_millis(120000), &"e".repeat(64))
            .unwrap();
        full_checkpoints(&mut t);
        t.observe_fixture(Slot::Guard, Some(FULL_GUARD.as_bytes()))
            .unwrap();
        let mut v: Value = serde_json::from_str(FULL_TERMINAL).unwrap();
        v["payload"]["endedRequestSha256"] = json!(hash(&ended));
        match variant {
            0 => v["payload"]["endedRequestSha256"] = json!("0".repeat(64)),
            1 => v["payload"]["runtimeAcceptance"] = json!(true),
            2 => v["payload"]["unknown"] = json!(true),
            _ => unreachable!(),
        }
        assert!(
            t.observe_fixture(Slot::Terminal, Some(&serde_json::to_vec(&v).unwrap()))
                .is_err(),
            "variant {variant}"
        );
        assert_ne!(t.snapshot().state, State::Terminal);
    }
}
#[test]
fn valid_close_after_terminal_is_only_source_observation() {
    let (_f, _o, b, mut t, origin) = full_capture_running_fixture();
    let ended = t
        .end_fixture(origin + Duration::from_millis(120000), &"e".repeat(64))
        .unwrap();
    full_checkpoints(&mut t);
    t.observe_fixture(Slot::Guard, Some(FULL_GUARD.as_bytes()))
        .unwrap();
    let terminal = altered_record(FULL_TERMINAL, "endedRequestSha256", json!(hash(&ended)));
    t.observe_fixture(Slot::Terminal, Some(&terminal)).unwrap();
    assert_eq!(t.snapshot().state, State::Terminal);
    // This source-close record is synthetic schema evidence, not proof of controller drain or lease release.
    let closed = wire(
        &b,
        "source-closed",
        17,
        Some(&hash(&terminal)),
        json!(124001.25),
        json!({"sourceDrain":"confirmed","hostDrainReceiptSha256":"a".repeat(64),"operationId":"synthetic-drain","leaseRelease":"pending","closeOriginMs":174000.25,"observedAtMs":174001.25}),
    );
    t.observe_fixture(Slot::SourceClosed, Some(&closed))
        .unwrap();
    assert_eq!(t.snapshot().source_sequence, 17);
    assert_eq!(t.snapshot().state, State::Terminal);
}
#[test]
fn pending_worker_clock_rollback_is_unknown_and_keeps_original_owner() {
    use std::sync::mpsc::sync_channel;
    struct ReleaseOnDrop(Option<std::sync::mpsc::SyncSender<()>>);
    impl Drop for ReleaseOnDrop {
        fn drop(&mut self) {
            if let Some(tx) = self.0.take() {
                let _ = tx.try_send(());
            }
        }
    }
    let (f, owner, _b, mut t) = driver("full120s-code-active120");
    f.source("armed", CAPTURE_ARMED.as_bytes());
    let (entered_tx, entered_rx) = sync_channel(1);
    let (release_tx, release_rx) = sync_channel(1);
    let mut release = ReleaseOnDrop(Some(release_tx));
    t.gate_next_fixture(entered_tx, release_rx);
    let now = Instant::now();
    let deadline = now + Duration::from_secs(2);
    t.try_read(Slot::Armed, now, deadline).unwrap();
    entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    t.poll(now + Duration::from_millis(1)).unwrap();
    assert!(t.poll(now).is_err());
    assert_eq!(t.snapshot().state, State::Unknown);
    assert!(t.snapshot().operation_pending && t.snapshot().retains_worker);
    assert!(Arc::strong_count(&owner) >= 2);
    assert!(PilotProfile::open(&f.root, &f.data).is_err());
    t.stop();
    release.0.take().unwrap().try_send(()).unwrap();
    let _ = t.settle_fixture(now + Duration::from_secs(1), Duration::from_secs(5));
    assert_eq!(t.snapshot().state, State::Unknown);
}

// Exact actual synthetic 3C2 capture, including coordinator-produced source close.
const POST_ARMED: &str = concat!(
    r#"{"schemaVersion":1,"scope":"continuation-source-phase-v3","kind":"armed","binding":{"contractId":"continuation-measurement-v3-contract-2","contractSha256":"8990826feec9b51da304b315a2e71b606e6d56dd9e2bcfbdacb64f98f141ec1e","sourcePolicyId":"code-source-v3-guard4-cadence250-policy-1","sourcePolicySha256":"f179b320c2c24052d9c7e3067499f7e7c5393dcf3874b994082372ccf377ebe3","sessionId":"20261109-0000-4000-8000-000000000001","target":"native","phaseId":"synthetic-phase","planSha256":"20871e343b44675ad8d55d00e8dcff4c8936f599d5052f7ee8a66e1ba03c9c82","planFileSha256":"cfaa5d93ca880b1cc6b80ada068fc24abcf1840def91cb9c5b51f62562d0932c","sourceOwnerId":"synthetic-source","sourceGeneration":"synthetic-source-generation","sourcePid":39092,"appOwnerId":"synthetic-app","appGeneration":"synthetic-app-generation","appPid":456,"appCreatedAt":"2026-11-10T00:00:00.000Z"},"sequence":1,"predecessorSha256":null,"sourceElapsedMs":null,"payload":{"streamTaskIds":["fixture-stream-0","fixture-stream-1","fixture-stream-2","fixture-stream-3"],"emittedChunks":[0,0,0,0],"fixedHistoryBinding":{"status":"unavailable","reason":"task-specific-history-revision-unavailable"},"runtimeAcceptance":false}}"#,
    "\n"
);
const POST_READY: &str = concat!(
    r#"{"schemaVersion":1,"scope":"continuation-source-phase-v3","kind":"ui-ready","binding":{"contractId":"continuation-measurement-v3-contract-2","contractSha256":"8990826feec9b51da304b315a2e71b606e6d56dd9e2bcfbdacb64f98f141ec1e","sourcePolicyId":"code-source-v3-guard4-cadence250-policy-1","sourcePolicySha256":"f179b320c2c24052d9c7e3067499f7e7c5393dcf3874b994082372ccf377ebe3","sessionId":"20261109-0000-4000-8000-000000000001","target":"native","phaseId":"synthetic-phase","planSha256":"20871e343b44675ad8d55d00e8dcff4c8936f599d5052f7ee8a66e1ba03c9c82","planFileSha256":"cfaa5d93ca880b1cc6b80ada068fc24abcf1840def91cb9c5b51f62562d0932c","sourceOwnerId":"synthetic-source","sourceGeneration":"synthetic-source-generation","sourcePid":39092,"appOwnerId":"synthetic-app","appGeneration":"synthetic-app-generation","appPid":456,"appCreatedAt":"2026-11-10T00:00:00.000Z"},"sequence":1,"predecessorSha256":null,"sourceReceiptSha256":"21b7f0ae403e43b598eb8faf9d93d3693f44cc0390dc9481fa21ac395c72bfce","payload":{"readinessReceiptSha256":"cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc"}}"#,
    "\n"
);
const POST_ACTIVE: &str = concat!(
    r#"{"schemaVersion":1,"scope":"continuation-source-phase-v3","kind":"active","binding":{"contractId":"continuation-measurement-v3-contract-2","contractSha256":"8990826feec9b51da304b315a2e71b606e6d56dd9e2bcfbdacb64f98f141ec1e","sourcePolicyId":"code-source-v3-guard4-cadence250-policy-1","sourcePolicySha256":"f179b320c2c24052d9c7e3067499f7e7c5393dcf3874b994082372ccf377ebe3","sessionId":"20261109-0000-4000-8000-000000000001","target":"native","phaseId":"synthetic-phase","planSha256":"20871e343b44675ad8d55d00e8dcff4c8936f599d5052f7ee8a66e1ba03c9c82","planFileSha256":"cfaa5d93ca880b1cc6b80ada068fc24abcf1840def91cb9c5b51f62562d0932c","sourceOwnerId":"synthetic-source","sourceGeneration":"synthetic-source-generation","sourcePid":39092,"appOwnerId":"synthetic-app","appGeneration":"synthetic-app-generation","appPid":456,"appCreatedAt":"2026-11-10T00:00:00.000Z"},"sequence":2,"predecessorSha256":"21b7f0ae403e43b598eb8faf9d93d3693f44cc0390dc9481fa21ac395c72bfce","sourceElapsedMs":100.25,"payload":{"readyRequestSha256":"b4f40521f045f92264e22593c8d4bde4a91978fa5204a7ae7cbad865b7b24e2c","firstPayloadAtMs":[0,100.25,100.25,100.25],"streams":[{"taskId":"fixture-stream-0","bodyId":"runtime:stream-chat-0","chunks":2,"firstPayloadAtMs":0,"lastPayloadAtMs":100.25,"maxGapMs":100.25,"textSha256":"003e49c67495cb1f0fd11a791d36220690fb337d2e493f8275bbf365b036fceb","utf8Bytes":62,"recordRevision":"7a9399ebf95ed9c94f9f2d0d6f3b31a76dc47e8466df216c622ea146165530d7"},{"taskId":"fixture-stream-1","bodyId":"runtime:stream-chat-1","chunks":1,"firstPayloadAtMs":100.25,"lastPayloadAtMs":100.25,"maxGapMs":100.25,"textSha256":"7f17d055f8d82d1ac396da7ad28901d94d2decca0a0f9ed7fde92c0b97b6bd18","utf8Bytes":81,"recordRevision":"772c97e3481fe55d9a7ed99d99ed16f32e9848ced538d2d7767332c7c17523a0"},{"taskId":"fixture-stream-2","bodyId":"runtime:stream-chat-2","chunks":1,"firstPayloadAtMs":100.25,"lastPayloadAtMs":100.25,"maxGapMs":100.25,"textSha256":"d5ca490deef9dcad9e7b92e5588de974105c15306a32c383c40446fa814a7567","utf8Bytes":81,"recordRevision":"1372050ccfa91ebb5821abac41247558315016b4cfbb4a9688dce2254aebdd45"},{"taskId":"fixture-stream-3","bodyId":"runtime:stream-chat-3","chunks":1,"firstPayloadAtMs":100.25,"lastPayloadAtMs":100.25,"maxGapMs":100.25,"textSha256":"9800702482237528260fd37836a6b840cffd94f91c89041f8411b34021ac493d","utf8Bytes":126,"recordRevision":"2d90df53748e439b5afcd001b70da2176669f4b57055ecf06fb1d12290d135ea"}],"fixedHistoryBinding":{"status":"unavailable","reason":"task-specific-history-revision-unavailable"}}}"#,
    "\n"
);
const POST_STARTED: &str = concat!(
    r#"{"schemaVersion":1,"scope":"continuation-source-phase-v3","kind":"ui-started","binding":{"contractId":"continuation-measurement-v3-contract-2","contractSha256":"8990826feec9b51da304b315a2e71b606e6d56dd9e2bcfbdacb64f98f141ec1e","sourcePolicyId":"code-source-v3-guard4-cadence250-policy-1","sourcePolicySha256":"f179b320c2c24052d9c7e3067499f7e7c5393dcf3874b994082372ccf377ebe3","sessionId":"20261109-0000-4000-8000-000000000001","target":"native","phaseId":"synthetic-phase","planSha256":"20871e343b44675ad8d55d00e8dcff4c8936f599d5052f7ee8a66e1ba03c9c82","planFileSha256":"cfaa5d93ca880b1cc6b80ada068fc24abcf1840def91cb9c5b51f62562d0932c","sourceOwnerId":"synthetic-source","sourceGeneration":"synthetic-source-generation","sourcePid":39092,"appOwnerId":"synthetic-app","appGeneration":"synthetic-app-generation","appPid":456,"appCreatedAt":"2026-11-10T00:00:00.000Z"},"sequence":2,"predecessorSha256":"b4f40521f045f92264e22593c8d4bde4a91978fa5204a7ae7cbad865b7b24e2c","sourceReceiptSha256":"ef00f60789d5e1a4090f360874193fdd427e2b3cd24f283d102bf0c837682c92","payload":{"phaseStartReceiptSha256":"dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd","uiElapsedMs":0}}"#,
    "\n"
);
const POST_ENDED: &str = concat!(
    r#"{"schemaVersion":1,"scope":"continuation-source-phase-v3","kind":"ui-ended","binding":{"contractId":"continuation-measurement-v3-contract-2","contractSha256":"8990826feec9b51da304b315a2e71b606e6d56dd9e2bcfbdacb64f98f141ec1e","sourcePolicyId":"code-source-v3-guard4-cadence250-policy-1","sourcePolicySha256":"f179b320c2c24052d9c7e3067499f7e7c5393dcf3874b994082372ccf377ebe3","sessionId":"20261109-0000-4000-8000-000000000001","target":"native","phaseId":"synthetic-phase","planSha256":"20871e343b44675ad8d55d00e8dcff4c8936f599d5052f7ee8a66e1ba03c9c82","planFileSha256":"cfaa5d93ca880b1cc6b80ada068fc24abcf1840def91cb9c5b51f62562d0932c","sourceOwnerId":"synthetic-source","sourceGeneration":"synthetic-source-generation","sourcePid":39092,"appOwnerId":"synthetic-app","appGeneration":"synthetic-app-generation","appPid":456,"appCreatedAt":"2026-11-10T00:00:00.000Z"},"sequence":3,"predecessorSha256":"1ee935b21cb98bdfe5e820344e66acd3c9f28dba69e4c96ef1ce15844d01452a","sourceReceiptSha256":"ef00f60789d5e1a4090f360874193fdd427e2b3cd24f283d102bf0c837682c92","payload":{"phaseEndReceiptSha256":"eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee","uiElapsedMs":30000}}"#,
    "\n"
);
const POST_CHECK0: &str = concat!(
    r#"{"schemaVersion":1,"scope":"continuation-source-phase-v3","kind":"checkpoint-00","binding":{"contractId":"continuation-measurement-v3-contract-2","contractSha256":"8990826feec9b51da304b315a2e71b606e6d56dd9e2bcfbdacb64f98f141ec1e","sourcePolicyId":"code-source-v3-guard4-cadence250-policy-1","sourcePolicySha256":"f179b320c2c24052d9c7e3067499f7e7c5393dcf3874b994082372ccf377ebe3","sessionId":"20261109-0000-4000-8000-000000000001","target":"native","phaseId":"synthetic-phase","planSha256":"20871e343b44675ad8d55d00e8dcff4c8936f599d5052f7ee8a66e1ba03c9c82","planFileSha256":"cfaa5d93ca880b1cc6b80ada068fc24abcf1840def91cb9c5b51f62562d0932c","sourceOwnerId":"synthetic-source","sourceGeneration":"synthetic-source-generation","sourcePid":39092,"appOwnerId":"synthetic-app","appGeneration":"synthetic-app-generation","appPid":456,"appCreatedAt":"2026-11-10T00:00:00.000Z"},"sequence":3,"predecessorSha256":"ef00f60789d5e1a4090f360874193fdd427e2b3cd24f283d102bf0c837682c92","sourceElapsedMs":10000.25,"payload":{"index":0,"startMs":0,"endMs":10000,"observedThroughMs":10000.25,"cumulativeSamples":101,"observationDigest":"1f82c04e26ff3c54409da34b176fbe0a4810ae569d94b4a75f411b8ccb64e5e4","lastObservationAtMs":10000.25,"streams":[{"taskId":"fixture-stream-0","bodyId":"runtime:stream-chat-0","chunks":101,"firstPayloadAtMs":0,"lastPayloadAtMs":10000.25,"maxGapMs":100.25,"textSha256":"3e2e368af0f3fcc8bc6359d33cf6cae539426586f059805c96436a1bc74ad40d","utf8Bytes":1269,"recordRevision":"7eb4cbec31121257669deeb6eeb7f8a04a01f2ceef9d9888cf782e6ceb79e944"},{"taskId":"fixture-stream-1","bodyId":"runtime:stream-chat-1","chunks":100,"firstPayloadAtMs":100.25,"lastPayloadAtMs":10000.25,"maxGapMs":100.25,"textSha256":"ad1cb65e9f010b6ce47e027ad7690fe86d38898d54a0c1167ceef54e04a0cc99","utf8Bytes":1235,"recordRevision":"7e51d0309f906d93308cd9b1e7f04a8e48797ef33f037939e16538b00a5d47b9"},{"taskId":"fixture-stream-2","bodyId":"runtime:stream-chat-2","chunks":100,"firstPayloadAtMs":100.25,"lastPayloadAtMs":10000.25,"maxGapMs":100.25,"textSha256":"cb6cf8af3053b9f7d2631f207777bd381798729ea6f6bd15c9ca8728b422c27b","utf8Bytes":1235,"recordRevision":"c89931fc37355a3ca519978db2367f7879e10c5a5e4372ca8c681476771af8a8"},{"taskId":"fixture-stream-3","bodyId":"runtime:stream-chat-3","chunks":100,"firstPayloadAtMs":100.25,"lastPayloadAtMs":10000.25,"maxGapMs":100.25,"textSha256":"c160ded72af8da9568c72c5c381c078b4e353e5af7e23b7ad3a0aa97929e8f62","utf8Bytes":1235,"recordRevision":"fb64a05d8b4abee0ae1e3c52718a7eaaa1a1d04fb933f80d8adb8df3a8a9c9c0"}],"fixedHistoryBinding":{"status":"unavailable","reason":"task-specific-history-revision-unavailable"}}}"#,
    "\n"
);
const POST_CHECK1: &str = concat!(
    r#"{"schemaVersion":1,"scope":"continuation-source-phase-v3","kind":"checkpoint-01","binding":{"contractId":"continuation-measurement-v3-contract-2","contractSha256":"8990826feec9b51da304b315a2e71b606e6d56dd9e2bcfbdacb64f98f141ec1e","sourcePolicyId":"code-source-v3-guard4-cadence250-policy-1","sourcePolicySha256":"f179b320c2c24052d9c7e3067499f7e7c5393dcf3874b994082372ccf377ebe3","sessionId":"20261109-0000-4000-8000-000000000001","target":"native","phaseId":"synthetic-phase","planSha256":"20871e343b44675ad8d55d00e8dcff4c8936f599d5052f7ee8a66e1ba03c9c82","planFileSha256":"cfaa5d93ca880b1cc6b80ada068fc24abcf1840def91cb9c5b51f62562d0932c","sourceOwnerId":"synthetic-source","sourceGeneration":"synthetic-source-generation","sourcePid":39092,"appOwnerId":"synthetic-app","appGeneration":"synthetic-app-generation","appPid":456,"appCreatedAt":"2026-11-10T00:00:00.000Z"},"sequence":4,"predecessorSha256":"b5a3dc756cc396218807f5302af33f245838ba3ea2cfd18dd1ebafb0fa3a8e86","sourceElapsedMs":20000.25,"payload":{"index":1,"startMs":10000,"endMs":20000,"observedThroughMs":20000.25,"cumulativeSamples":201,"observationDigest":"2c7e095bb0d2176de96b4528fa3873472e0fe5f50f901a0c0f406fa599f9ab20","lastObservationAtMs":20000.25,"streams":[{"taskId":"fixture-stream-0","bodyId":"runtime:stream-chat-0","chunks":201,"firstPayloadAtMs":0,"lastPayloadAtMs":20000.25,"maxGapMs":100.25,"textSha256":"46df0a8a8d53734100575151261886e4df5447f15df1e98c4ef7566df10701ab","utf8Bytes":2590,"recordRevision":"a00e4a1fdc056b1e92dccd91e98696ec4b1275e13134e0f2c34217a9a7b7bf08"},{"taskId":"fixture-stream-1","bodyId":"runtime:stream-chat-1","chunks":200,"firstPayloadAtMs":100.25,"lastPayloadAtMs":20000.25,"maxGapMs":100.25,"textSha256":"6b2975ffc685c951ef6a3eae7f8b3f1f084eb8bbfacfa5f90d71bc5a265310c1","utf8Bytes":2556,"recordRevision":"7dede3760340d0ba8f09601891d0dc3a4b89a81fcd1ea59bee22fae07d4f1023"},{"taskId":"fixture-stream-2","bodyId":"runtime:stream-chat-2","chunks":200,"firstPayloadAtMs":100.25,"lastPayloadAtMs":20000.25,"maxGapMs":100.25,"textSha256":"3c6adbe11aceab9157afd5f59a298736a0e13c98d120d21bc7f0db3248055772","utf8Bytes":2556,"recordRevision":"312c666c98e5444d0464f4c31f3e36d5a0e38e7005e971f28d66036a6092afe5"},{"taskId":"fixture-stream-3","bodyId":"runtime:stream-chat-3","chunks":200,"firstPayloadAtMs":100.25,"lastPayloadAtMs":20000.25,"maxGapMs":100.25,"textSha256":"e39ce26faf5e1ecc38e1073826da276b8fa48d5f1ee7b026530cc83572f1e3da","utf8Bytes":2556,"recordRevision":"5e9cdcd94129650ab0439dfec92661e2e0ffc8c19a9b519901a37224d8dd4d50"}],"fixedHistoryBinding":{"status":"unavailable","reason":"task-specific-history-revision-unavailable"}}}"#,
    "\n"
);
const POST_CHECK2: &str = concat!(
    r#"{"schemaVersion":1,"scope":"continuation-source-phase-v3","kind":"checkpoint-02","binding":{"contractId":"continuation-measurement-v3-contract-2","contractSha256":"8990826feec9b51da304b315a2e71b606e6d56dd9e2bcfbdacb64f98f141ec1e","sourcePolicyId":"code-source-v3-guard4-cadence250-policy-1","sourcePolicySha256":"f179b320c2c24052d9c7e3067499f7e7c5393dcf3874b994082372ccf377ebe3","sessionId":"20261109-0000-4000-8000-000000000001","target":"native","phaseId":"synthetic-phase","planSha256":"20871e343b44675ad8d55d00e8dcff4c8936f599d5052f7ee8a66e1ba03c9c82","planFileSha256":"cfaa5d93ca880b1cc6b80ada068fc24abcf1840def91cb9c5b51f62562d0932c","sourceOwnerId":"synthetic-source","sourceGeneration":"synthetic-source-generation","sourcePid":39092,"appOwnerId":"synthetic-app","appGeneration":"synthetic-app-generation","appPid":456,"appCreatedAt":"2026-11-10T00:00:00.000Z"},"sequence":5,"predecessorSha256":"1b9b552b717319d787d47c64bcc61f256be7fcc22126b5c255d31e74a050f99c","sourceElapsedMs":30000.25,"payload":{"index":2,"startMs":20000,"endMs":30000,"observedThroughMs":30000.25,"cumulativeSamples":301,"observationDigest":"1806c6d62919d06c4b39ca4657b64b77cdbdef5cf4808b46ab52af74a5524105","lastObservationAtMs":30000.25,"streams":[{"taskId":"fixture-stream-0","bodyId":"runtime:stream-chat-0","chunks":301,"firstPayloadAtMs":0,"lastPayloadAtMs":30000.25,"maxGapMs":100.25,"textSha256":"1ef344a2b4d728ef36e0f6421244ba282e3b205c43a1ac76d5076671722a46df","utf8Bytes":3911,"recordRevision":"da2196aeee2eac48e135731134311874f397889203d4e7543f3e23c1205361c2"},{"taskId":"fixture-stream-1","bodyId":"runtime:stream-chat-1","chunks":300,"firstPayloadAtMs":100.25,"lastPayloadAtMs":30000.25,"maxGapMs":100.25,"textSha256":"3ff4daece3a4e8c87567872683d76386391d872f5869b033b6e4726aaf544785","utf8Bytes":3877,"recordRevision":"ccc3e1b6c2981967439da4fbaac0a86bbd5f8152c75ee5ec38f92526ed78e0bd"},{"taskId":"fixture-stream-2","bodyId":"runtime:stream-chat-2","chunks":300,"firstPayloadAtMs":100.25,"lastPayloadAtMs":30000.25,"maxGapMs":100.25,"textSha256":"16f3c01779c0e4bc9b98bc91c4c4f83414893b93ace39f92868109f0fca232aa","utf8Bytes":3877,"recordRevision":"17ed32590c10e849a2eb1aee2ade9bbe2ed06627bbbf45b81a233589c4ff1ec8"},{"taskId":"fixture-stream-3","bodyId":"runtime:stream-chat-3","chunks":300,"firstPayloadAtMs":100.25,"lastPayloadAtMs":30000.25,"maxGapMs":100.25,"textSha256":"40a8e9fe33c00c0c28a3d4a29b97a66215e2b90960a06adf23da7f330193139f","utf8Bytes":3877,"recordRevision":"6f1e66fe4815fccbef927d785a5336b8de4d71d8c67bdf0cc16ece43132a55cd"}],"fixedHistoryBinding":{"status":"unavailable","reason":"task-specific-history-revision-unavailable"}}}"#,
    "\n"
);
const POST_GUARD: &str = concat!(
    r#"{"schemaVersion":1,"scope":"continuation-source-phase-v3","kind":"guard","binding":{"contractId":"continuation-measurement-v3-contract-2","contractSha256":"8990826feec9b51da304b315a2e71b606e6d56dd9e2bcfbdacb64f98f141ec1e","sourcePolicyId":"code-source-v3-guard4-cadence250-policy-1","sourcePolicySha256":"f179b320c2c24052d9c7e3067499f7e7c5393dcf3874b994082372ccf377ebe3","sessionId":"20261109-0000-4000-8000-000000000001","target":"native","phaseId":"synthetic-phase","planSha256":"20871e343b44675ad8d55d00e8dcff4c8936f599d5052f7ee8a66e1ba03c9c82","planFileSha256":"cfaa5d93ca880b1cc6b80ada068fc24abcf1840def91cb9c5b51f62562d0932c","sourceOwnerId":"synthetic-source","sourceGeneration":"synthetic-source-generation","sourcePid":39092,"appOwnerId":"synthetic-app","appGeneration":"synthetic-app-generation","appPid":456,"appCreatedAt":"2026-11-10T00:00:00.000Z"},"sequence":6,"predecessorSha256":"1582d3fc26d11a846df11142c148cf4b919fbee2b83edc090a607b5312b7c21f","sourceElapsedMs":34000.25,"payload":{"startMs":30000,"endMs":34000,"observedThroughMs":34000,"cumulativeSamples":341,"observationDigest":"c1f6e047000f9e018c5bf1f9180ca8eb844fc1d10850bc1d0e0d7280885df397","lastObservationAtMs":34000.25,"streams":[{"taskId":"fixture-stream-0","bodyId":"runtime:stream-chat-0","chunks":341,"firstPayloadAtMs":0,"lastPayloadAtMs":34000.25,"maxGapMs":100.25,"textSha256":"155da9b34ba414b61657a56db4d8e69eaffe746c3386a12ed29e7d8c8286c8ab","utf8Bytes":4402,"recordRevision":"dd8545aa27ec35eccc8a19c1546b19d2ee47566ec36b7a76a9d45a6e3535ae17"},{"taskId":"fixture-stream-1","bodyId":"runtime:stream-chat-1","chunks":340,"firstPayloadAtMs":100.25,"lastPayloadAtMs":34000.25,"maxGapMs":100.25,"textSha256":"37eefb5715e600f1c3df15c16c45a57336ab387514c87f0e540eb0e29e0cad99","utf8Bytes":4419,"recordRevision":"60d98ea61b91390f8a03ab00f55a3c650ddc5c2e0072ba4605ce90300eab7739"},{"taskId":"fixture-stream-2","bodyId":"runtime:stream-chat-2","chunks":340,"firstPayloadAtMs":100.25,"lastPayloadAtMs":34000.25,"maxGapMs":100.25,"textSha256":"dca1ba8bda0041bfa655ec4d70b22d65eb22b630f79896dfa7c2d68b390ee3e7","utf8Bytes":4464,"recordRevision":"1ce7df8b32c903e3fcb39341b08ae08c2c2ee2d52b26400bb14ddff1a4bd0b0f"},{"taskId":"fixture-stream-3","bodyId":"runtime:stream-chat-3","chunks":340,"firstPayloadAtMs":100.25,"lastPayloadAtMs":34000.25,"maxGapMs":100.25,"textSha256":"b38cf694011399935e8b3a76bb8bd80109794349d71c0a49f20e9874f74e19d4","utf8Bytes":4436,"recordRevision":"1e1760b631d1701e0e2e78672696dfa4df743c650793a15648cac210652a6238"}]}}"#,
    "\n"
);
const POST_TERMINAL: &str = concat!(
    r#"{"schemaVersion":1,"scope":"continuation-source-phase-v3","kind":"terminal","binding":{"contractId":"continuation-measurement-v3-contract-2","contractSha256":"8990826feec9b51da304b315a2e71b606e6d56dd9e2bcfbdacb64f98f141ec1e","sourcePolicyId":"code-source-v3-guard4-cadence250-policy-1","sourcePolicySha256":"f179b320c2c24052d9c7e3067499f7e7c5393dcf3874b994082372ccf377ebe3","sessionId":"20261109-0000-4000-8000-000000000001","target":"native","phaseId":"synthetic-phase","planSha256":"20871e343b44675ad8d55d00e8dcff4c8936f599d5052f7ee8a66e1ba03c9c82","planFileSha256":"cfaa5d93ca880b1cc6b80ada068fc24abcf1840def91cb9c5b51f62562d0932c","sourceOwnerId":"synthetic-source","sourceGeneration":"synthetic-source-generation","sourcePid":39092,"appOwnerId":"synthetic-app","appGeneration":"synthetic-app-generation","appPid":456,"appCreatedAt":"2026-11-10T00:00:00.000Z"},"sequence":7,"predecessorSha256":"f33066928eeb0dc133840cedb279abad04b8bf9b3d4fd70867f2a708c085c712","sourceElapsedMs":34000.25,"payload":{"status":"source-complete","endedRequestSha256":"e92f17ddf289287adc985c35a9229f21cebb467a3e2ad7e5148291067ee16b54","checkpoints":3,"samples":341,"observationDigest":"c1f6e047000f9e018c5bf1f9180ca8eb844fc1d10850bc1d0e0d7280885df397","lastObservationAtMs":34000.25,"streams":[{"taskId":"fixture-stream-0","bodyId":"runtime:stream-chat-0","chunks":341,"firstPayloadAtMs":0,"lastPayloadAtMs":34000.25,"maxGapMs":100.25,"textSha256":"155da9b34ba414b61657a56db4d8e69eaffe746c3386a12ed29e7d8c8286c8ab","utf8Bytes":4402,"recordRevision":"dd8545aa27ec35eccc8a19c1546b19d2ee47566ec36b7a76a9d45a6e3535ae17"},{"taskId":"fixture-stream-1","bodyId":"runtime:stream-chat-1","chunks":340,"firstPayloadAtMs":100.25,"lastPayloadAtMs":34000.25,"maxGapMs":100.25,"textSha256":"37eefb5715e600f1c3df15c16c45a57336ab387514c87f0e540eb0e29e0cad99","utf8Bytes":4419,"recordRevision":"60d98ea61b91390f8a03ab00f55a3c650ddc5c2e0072ba4605ce90300eab7739"},{"taskId":"fixture-stream-2","bodyId":"runtime:stream-chat-2","chunks":340,"firstPayloadAtMs":100.25,"lastPayloadAtMs":34000.25,"maxGapMs":100.25,"textSha256":"dca1ba8bda0041bfa655ec4d70b22d65eb22b630f79896dfa7c2d68b390ee3e7","utf8Bytes":4464,"recordRevision":"1ce7df8b32c903e3fcb39341b08ae08c2c2ee2d52b26400bb14ddff1a4bd0b0f"},{"taskId":"fixture-stream-3","bodyId":"runtime:stream-chat-3","chunks":340,"firstPayloadAtMs":100.25,"lastPayloadAtMs":34000.25,"maxGapMs":100.25,"textSha256":"b38cf694011399935e8b3a76bb8bd80109794349d71c0a49f20e9874f74e19d4","utf8Bytes":4436,"recordRevision":"1e1760b631d1701e0e2e78672696dfa4df743c650793a15648cac210652a6238"}],"fixedHistoryBinding":{"status":"unavailable","reason":"task-specific-history-revision-unavailable"},"sourceDrain":"pending","leaseRelease":"pending","runtimeAcceptance":false,"presentationVerified":false}}"#,
    "\n"
);
const POST_CLOSED: &str = concat!(
    r#"{"schemaVersion":1,"scope":"continuation-source-phase-v3","kind":"source-closed","binding":{"contractId":"continuation-measurement-v3-contract-2","contractSha256":"8990826feec9b51da304b315a2e71b606e6d56dd9e2bcfbdacb64f98f141ec1e","sourcePolicyId":"code-source-v3-guard4-cadence250-policy-1","sourcePolicySha256":"f179b320c2c24052d9c7e3067499f7e7c5393dcf3874b994082372ccf377ebe3","sessionId":"20261109-0000-4000-8000-000000000001","target":"native","phaseId":"synthetic-phase","planSha256":"20871e343b44675ad8d55d00e8dcff4c8936f599d5052f7ee8a66e1ba03c9c82","planFileSha256":"cfaa5d93ca880b1cc6b80ada068fc24abcf1840def91cb9c5b51f62562d0932c","sourceOwnerId":"synthetic-source","sourceGeneration":"synthetic-source-generation","sourcePid":39092,"appOwnerId":"synthetic-app","appGeneration":"synthetic-app-generation","appPid":456,"appCreatedAt":"2026-11-10T00:00:00.000Z"},"sequence":8,"predecessorSha256":"1834b2e2ede1c700da23226f22849ca97faec11b214d49bbc3036ba8b04d40be","sourceElapsedMs":34000.25,"payload":{"sourceDrain":"confirmed","hostDrainReceiptSha256":"59129661fd5d298653e84381041b44886a96b599e60345bf77908a04fc7efbfd","operationId":"synthetic-capture","leaseRelease":"pending","closeOriginMs":84000.25,"observedAtMs":84000.25}}"#,
    "\n"
);

#[test]
fn actual_fixed_worker_reads_captured_source_closed_after_terminal_and_joins() {
    let f = Fixture::new();
    let owner = f.owner();
    let plan = plan("diagnostic30s-code-active120");
    let mut b = binding(&plan);
    b.source_pid = 39092;
    b.plan_file_sha256 = "cfaa5d93ca880b1cc6b80ada068fc24abcf1840def91cb9c5b51f62562d0932c".into();
    assert_eq!(
        serde_json::from_str::<Value>(POST_ARMED).unwrap()["binding"],
        serde_json::to_value(&b).unwrap()
    );
    assert_eq!(
        hash(POST_ARMED.as_bytes()),
        "21b7f0ae403e43b598eb8faf9d93d3693f44cc0390dc9481fa21ac395c72bfce"
    );
    let mut t = MeasurementTransport::synthetic(owner.clone(), plan, b).unwrap();
    let origin = Instant::now();
    let limit = Duration::from_secs(2);
    f.source("armed", POST_ARMED.as_bytes());
    t.try_read(Slot::Armed, origin, origin + limit).unwrap();
    t.settle_fixture(origin, Duration::from_secs(5)).unwrap();
    t.publish_captured_ready_fixture(POST_READY.as_bytes(), origin, origin + limit)
        .unwrap();
    t.settle_fixture(origin, Duration::from_secs(5)).unwrap();
    f.source("active", POST_ACTIVE.as_bytes());
    t.try_read(Slot::Active, origin, origin + limit).unwrap();
    t.settle_fixture(origin, Duration::from_secs(5)).unwrap();
    t.publish_captured_started_fixture(POST_STARTED.as_bytes(), origin, origin + limit)
        .unwrap();
    t.settle_fixture(origin, Duration::from_secs(5)).unwrap();
    for (name, slot, raw) in [
        ("checkpoint-00", Slot::Checkpoint(0), POST_CHECK0),
        ("checkpoint-01", Slot::Checkpoint(1), POST_CHECK1),
    ] {
        f.source(name, raw.as_bytes());
        t.try_read(slot, origin, origin + limit).unwrap();
        t.settle_fixture(origin, Duration::from_secs(5)).unwrap();
    }
    let end = origin + Duration::from_millis(30000);
    t.publish_captured_ended_fixture(POST_ENDED.as_bytes(), end, end + limit)
        .unwrap();
    t.settle_fixture(end, Duration::from_secs(5)).unwrap();
    for (name, slot, raw) in [
        ("checkpoint-02", Slot::Checkpoint(2), POST_CHECK2),
        ("guard", Slot::Guard, POST_GUARD),
        ("terminal", Slot::Terminal, POST_TERMINAL),
    ] {
        f.source(name, raw.as_bytes());
        t.try_read(slot, end, end + limit).unwrap();
        t.settle_fixture(end, Duration::from_secs(5)).unwrap();
    }
    assert_eq!(t.snapshot().state, State::Terminal);
    assert_eq!(t.snapshot().source_sequence, 7);
    // The receipt was emitted by the actual 3C2 coordinator after fixture controller close;
    // its drain receipt is synthetic and does not establish OS job/profile cleanup.
    f.source("source-closed", POST_CLOSED.as_bytes());
    t.try_read(Slot::SourceClosed, end, end + limit)
        .expect("postterminal source-close worker read must be admitted");
    t.settle_fixture(end, Duration::from_secs(5)).unwrap();
    assert_eq!(t.snapshot().state, State::Terminal);
    assert_eq!(t.snapshot().source_sequence, 8);
    assert!(t
        .try_publish_ready(&"c".repeat(64), end, end + limit)
        .is_err());
    assert_eq!(t.snapshot().state, State::Terminal);
    assert!(Arc::strong_count(&owner) >= 2);
    assert!(PilotProfile::open(&f.root, &f.data).is_err());
    t.stop();
    let retire_by = Instant::now() + Duration::from_secs(5);
    while !t.retire().unwrap() {
        assert!(Instant::now() < retire_by, "actual worker must settle");
        std::thread::yield_now();
    }
}

// Boundary variants are synthetic mutations of the pinned source lineage. They
// check source-local numbers only, never a native Instant/source-clock conversion.
fn close_chronology_record(kind: &str, origin: f64, observed: f64, expect_ok: bool) {
    let (_fixture, _owner, binding, mut transport, native_origin) = full_capture_running_fixture();
    let ended = transport
        .end_fixture(
            native_origin + Duration::from_millis(120000),
            &"e".repeat(64),
        )
        .unwrap();
    full_checkpoints(&mut transport);
    transport
        .observe_fixture(Slot::Guard, Some(FULL_GUARD.as_bytes()))
        .unwrap();
    let terminal = altered_record(FULL_TERMINAL, "endedRequestSha256", json!(hash(&ended)));
    transport
        .observe_fixture(Slot::Terminal, Some(&terminal))
        .unwrap();
    assert_eq!(
        transport.snapshot().state,
        State::Terminal,
        "captured lineage must reach terminal"
    );
    let (slot, drain) = if kind == "source-closed" {
        (Slot::SourceClosed, "confirmed")
    } else {
        (Slot::LateCloseObservation, "observed-late")
    };
    if kind == "late-close-observation" {
        transport.stop();
    }
    // Pinned capture source origin is 50000ms; publication can occur after observation.
    let source_elapsed = (observed - 50000.0).max(124001.25);
    let raw = wire(
        &binding,
        kind,
        17,
        Some(&hash(&terminal)),
        json!(source_elapsed),
        json!({"sourceDrain":drain,"hostDrainReceiptSha256":"a".repeat(64),"operationId":"synthetic-drain","leaseRelease":"pending","closeOriginMs":origin,"observedAtMs":observed}),
    );
    let result = transport.observe_fixture(slot, Some(&raw));
    assert_eq!(
        result.is_ok(),
        expect_ok,
        "{kind} origin={origin} observed={observed}"
    );
    if kind == "late-close-observation" {
        assert_eq!(transport.snapshot().state, State::Stopped);
    }
    transport.stop();
}

#[test]
fn source_close_chronology_accepts_fractional_time_below_source_deadline() {
    close_chronology_record("source-closed", 174000.25, 178999.75, true);
}
#[test]
fn source_close_chronology_rejects_source_clock_rollback() {
    close_chronology_record("source-closed", 174000.25, 174000.0, false);
}
#[test]
fn source_close_chronology_rejects_exact_source_deadline() {
    close_chronology_record("source-closed", 174000.25, 179000.25, false);
}
#[test]
fn source_close_chronology_rejects_after_source_deadline() {
    close_chronology_record("source-closed", 174000.25, 179000.5, false);
}
#[test]
fn late_close_chronology_allows_predeadline_unknown_but_preserves_stopped() {
    close_chronology_record("late-close-observation", 174000.25, 174001.25, true);
}
#[test]
fn late_close_chronology_rejects_source_clock_rollback() {
    close_chronology_record("late-close-observation", 174000.25, 174000.0, false);
}
