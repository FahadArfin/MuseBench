//! Synthetic leaf fixtures only: no trusted producer, native UI, or runtime acceptance.
use crate::{continuation_measurement_code,continuation_measurement_contract,continuation_measurement_editor_proof,continuation_measurement_ledger,continuation_measurement_runtime,continuation_measurement_transport,measurement_source_owner,measurement_source_plan};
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
        "../fixtures/continuation_measurement_contract2.json"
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

use continuation_measurement_ledger::{MeasurementLedger, PhaseOwner};
use continuation_measurement_runtime::MeasurementRunOwner;

// Synthetic owner/binding; actual marked profile, held-relative worker and pinned source bytes.
struct RetainedFixture(MeasurementRunOwner);
impl Drop for RetainedFixture {
    fn drop(&mut self) {
        self.0.finish_fixture();
    }
}
fn owner_fixture() -> (Fixture, RetainedFixture, Instant) {
    let f = Fixture::new();
    let profile = f.owner();
    let p = plan("full120s-code-active120");
    let transport =
        MeasurementTransport::synthetic(profile.clone(), p.clone(), binding(&p)).unwrap();
    let ledger = MeasurementLedger::new(
        p,
        PhaseOwner {
            id: "synthetic-app".into(),
            generation: "synthetic-app-generation".into(),
            phase_id: "synthetic-phase".into(),
        },
        0,
    )
    .unwrap();
    let origin = Instant::now();
    let run = MeasurementRunOwner::new_fixture(profile, transport, ledger, origin);
    (f, RetainedFixture(run), origin)
}
#[test]
fn failed_guarded_action_emits_incomplete_and_only_retires_after_real_host_drain() {
    let (_fixture, mut run, origin)=owner_fixture();
    run.0.measurement_consumer_failed("guarded-host-closed");
    let (_,bytes)=run.0.guarded_failure_report().expect("guarded failure report");
    let report:serde_json::Value=serde_json::from_slice(&bytes).unwrap();
    assert_eq!(report["failure"], "guarded-host-closed");
    assert_eq!(report["status"],"failed");
    assert_eq!(report["ownerOutcome"],"unknown");
    assert_eq!(report["runtimeAcceptance"],false);
    assert_eq!(report["hostCleanupConfirmed"],false);
    assert!(report["sourceClosedSha256"].is_null());
    assert!(run.0.retire_failed_guarded_after_host_drain(origin,false).is_err());
    let deadline=Instant::now()+Duration::from_secs(2);
    while !run.0.retire_failed_guarded_after_host_drain(Instant::now(),true).unwrap() {
        assert!(Instant::now()<deadline,"original worker did not join");
        std::thread::yield_now();
    }
    assert_eq!(run.0.measurement_report()["ownerOutcome"],"unknown");
    assert!(run.0.measurement_report()["sourceClosedSha256"].is_null());
}
#[test]
fn startup_deadline_uses_one_original_instant_at_nanosecond_precision() {
    let (_fixture, mut run, origin) = owner_fixture();
    assert!(run
        .0
        .check_startup(origin + Duration::from_millis(59_999))
        .is_ok());
    assert!(run
        .0
        .check_startup(origin + Duration::from_millis(60_000))
        .is_ok());
    assert!(run
        .0
        .check_startup(origin + Duration::from_millis(60_000) + Duration::from_nanos(1))
        .is_err());
    assert!(run
        .0
        .check_startup(origin + Duration::from_millis(60_001))
        .is_err());
}
#[test]
fn real_fixed_slot_armed_hash_is_owned_without_renewing_startup_deadline() {
    let (fixture, mut run, origin) = owner_fixture();
    fixture.source("armed", CAPTURE_ARMED.as_bytes());
    run.0
        .read_armed_fixture(
            origin + Duration::from_millis(59_000),
            origin + Duration::from_millis(60_000),
        )
        .unwrap();
    assert_eq!(
        run.0.admitted_armed_hash().as_deref(),
        Some("37bcb92bab46d89ed3d57f1dcffa7870491283c9672ae60532e11b78e76ef7ba")
    );
    assert!(run
        .0
        .check_startup(origin + Duration::from_millis(60_000))
        .is_ok());
    assert!(run
        .0
        .check_startup(origin + Duration::from_millis(60_000) + Duration::from_nanos(1))
        .is_err());
}
#[test]
fn ledger_projection_uses_pre_spawn_origin_at_full_precision() {
    let (_fixture, mut run, origin) = owner_fixture();
    let late = origin + Duration::from_millis(59_999) + Duration::from_micros(999);
    assert_eq!(run.0.ledger_projection_fixture(late).unwrap(), 59_999);
    assert_eq!(
        run.0
            .ledger_projection_fixture(origin + Duration::from_millis(60_000))
            .unwrap(),
        60_000
    );
    assert!(run
        .0
        .ledger_projection_fixture(origin + Duration::from_millis(60_000) + Duration::from_nanos(1))
        .is_err());
}
#[test]
fn owner_observes_exact_active_hash_from_actual_fixed_slot_worker() {
    let (fixture, mut run, origin) = owner_fixture();
    let deadline = origin + Duration::from_secs(2);
    fixture.source("armed", CAPTURE_ARMED.as_bytes());
    run.0.read_armed_fixture(origin, deadline).unwrap();
    // This captured ready is a parser fixture, not trusted input or a production constructor.
    run.0
        .publish_captured_ready_fixture(CAPTURE_READY.as_bytes(), origin, deadline)
        .unwrap();
    fixture.source("active", CAPTURE_ACTIVE.as_bytes());
    run.0.read_active_fixture(origin, deadline).unwrap();
    assert_eq!(
        run.0.admitted_active_hash().as_deref(),
        Some("e461f597021f3487e69c068dba14bcee3dc6b301fee03b83829a99af1798493c")
    );
}
#[test]
fn pending_real_worker_keeps_original_deadline_and_retained_join() {
    use std::sync::mpsc::sync_channel;
    struct Release(Option<std::sync::mpsc::SyncSender<()>>);
    impl Drop for Release {
        fn drop(&mut self) {
            if let Some(tx) = self.0.take() {
                let _ = tx.try_send(());
            }
        }
    }
    let (fixture, mut run, origin) = owner_fixture();
    fixture.source("armed", CAPTURE_ARMED.as_bytes());
    let (entered_tx, entered_rx) = sync_channel(1);
    let (release_tx, release_rx) = sync_channel(1);
    let _release = Release(Some(release_tx));
    run.0.gate_next_fixture(entered_tx, release_rx);
    run.0
        .begin_armed_fixture(origin, origin + Duration::from_secs(60))
        .unwrap();
    entered_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    assert!(run.0.worker_snapshot_fixture().operation_pending);
    assert!(run.0.worker_snapshot_fixture().retains_worker);
    assert!(run
        .0
        .poll_owner_fixture(origin + Duration::from_millis(59_999))
        .is_ok());
    assert!(run
        .0
        .poll_owner_fixture(origin + Duration::from_secs(60) + Duration::from_nanos(1))
        .is_err());
    assert!(run.0.worker_snapshot_fixture().operation_pending);
    assert!(run.0.worker_snapshot_fixture().retains_worker);
}

#[test]
fn late_ledger_construction_cannot_rebase_the_original_startup_deadline() {
    let origin = Instant::now();
    let fixture = Fixture::new();
    let profile = fixture.owner();
    let p = plan("full120s-code-active120");
    let transport =
        MeasurementTransport::synthetic(profile.clone(), p.clone(), binding(&p)).unwrap();
    let phase = PhaseOwner {
        id: "synthetic-app".into(),
        generation: "synthetic-app-generation".into(),
        phase_id: "synthetic-phase".into(),
    };
    let mut run = RetainedFixture(
        MeasurementRunOwner::new_fixture_late(
            profile,
            transport,
            p,
            phase,
            origin,
            origin + Duration::from_millis(59_999),
        )
        .unwrap(),
    );
    // Explicit synthetic test readiness exercises ledger timing only, never OS-input authority.
    assert!(run
        .0
        .admit_ready_fixture(origin + Duration::from_millis(59_999))
        .is_ok());
    assert!(run
        .0
        .check_startup(origin + Duration::from_secs(60) + Duration::from_nanos(1))
        .is_err());
}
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

fn active_owner_fixture() -> (Fixture, RetainedFixture, Instant) {
    let (fixture, mut run, origin) = owner_fixture();
    let deadline = origin + Duration::from_secs(2);
    // This readiness is synthetic; it establishes ledger behavior, not OS input.
    run.0.admit_ready_fixture(origin).unwrap();
    fixture.source("armed", CAPTURE_ARMED.as_bytes());
    run.0.read_armed_fixture(origin, deadline).unwrap();
    run.0
        .publish_captured_ready_fixture(CAPTURE_READY.as_bytes(), origin, deadline)
        .unwrap();
    fixture.source("active", CAPTURE_ACTIVE.as_bytes());
    run.0.read_active_fixture(origin, deadline).unwrap();
    (fixture, run, origin)
}
#[test]
fn admitted_active_starts_actual_ledger_and_publishes_started_once() {
    let (fixture, mut run, origin) = active_owner_fixture();
    let start = origin + Duration::from_secs(1);
    run.0
        .start_active_fixture(start, start + Duration::from_secs(2))
        .unwrap();
    run.0.settle_started_fixture(start).unwrap();
    let ledger = run.0.ledger_snapshot_fixture();
    assert_eq!(
        ledger.status,
        continuation_measurement_ledger::LedgerStatus::Running
    );
    assert_eq!(ledger.phase_origin_ms, Some(1_000));
    let started: Value =
        serde_json::from_slice(&fs::read(fixture.phase.join("ui-started.json")).unwrap()).unwrap();
    assert_eq!(
        started["sourceReceiptSha256"],
        hash(CAPTURE_ACTIVE.as_bytes())
    );
    assert!(fixture.phase.join("ui-started.json.ready").exists());
    assert!(run
        .0
        .start_active_fixture(start, start + Duration::from_secs(2))
        .is_err());
    assert!(!ledger.runtime_acceptance);
}
#[test]
fn action_cutoff_is_fixed_to_actual_active_origin_at_nanosecond_precision() {
    let (_fixture, mut run, origin) = active_owner_fixture();
    let start = origin + Duration::from_secs(1);
    run.0
        .start_active_fixture(start, start + Duration::from_secs(2))
        .unwrap();
    run.0.settle_started_fixture(start).unwrap();
    let cutoff = start + Duration::from_secs(120);
    assert!(run
        .0
        .within_action_window_fixture(cutoff - Duration::from_nanos(1))
        .unwrap());
    assert!(!run.0.within_action_window_fixture(cutoff).unwrap());
    assert!(!run
        .0
        .within_action_window_fixture(cutoff + Duration::from_nanos(1))
        .unwrap());
}
#[test]
fn actual_terminal_and_close_records_remain_source_evidence_after_stop_not_global_acceptance() {
    let fixture = Fixture::new();
    let profile = fixture.owner();
    let p = plan("diagnostic30s-code-active120");
    let mut b = binding(&p);
    b.source_pid = 39092;
    b.plan_file_sha256 = "cfaa5d93ca880b1cc6b80ada068fc24abcf1840def91cb9c5b51f62562d0932c".into();
    let transport = MeasurementTransport::synthetic(profile.clone(), p.clone(), b).unwrap();
    let ledger = MeasurementLedger::new(
        p,
        PhaseOwner {
            id: "synthetic-app".into(),
            generation: "synthetic-app-generation".into(),
            phase_id: "synthetic-phase".into(),
        },
        0,
    )
    .unwrap();
    let origin = Instant::now();
    let mut run = RetainedFixture(MeasurementRunOwner::new_fixture(
        profile, transport, ledger, origin,
    ));
    let limit = Duration::from_secs(2);
    fixture.source("armed", POST_ARMED.as_bytes());
    run.0
        .read_slot_fixture(Slot::Armed, origin, origin + limit)
        .unwrap();
    run.0
        .publish_captured_ready_fixture(POST_READY.as_bytes(), origin, origin + limit)
        .unwrap();
    fixture.source("active", POST_ACTIVE.as_bytes());
    run.0
        .read_slot_fixture(Slot::Active, origin, origin + limit)
        .unwrap();
    run.0
        .captured_started_fixture(POST_STARTED.as_bytes(), origin, origin + limit)
        .unwrap();
    for (name, slot, raw) in [
        ("checkpoint-00", Slot::Checkpoint(0), POST_CHECK0),
        ("checkpoint-01", Slot::Checkpoint(1), POST_CHECK1),
    ] {
        fixture.source(name, raw.as_bytes());
        run.0
            .read_slot_fixture(slot, origin, origin + limit)
            .unwrap();
    }
    let end = origin + Duration::from_secs(30);
    run.0
        .captured_ended_fixture(POST_ENDED.as_bytes(), end, end + limit)
        .unwrap();
    for (name, slot, raw) in [
        ("checkpoint-02", Slot::Checkpoint(2), POST_CHECK2),
        ("guard", Slot::Guard, POST_GUARD),
        ("terminal", Slot::Terminal, POST_TERMINAL),
    ] {
        fixture.source(name, raw.as_bytes());
        run.0.read_slot_fixture(slot, end, end + limit).unwrap();
    }
    assert_eq!(run.0.worker_snapshot_fixture().state, State::Terminal);
    run.0.sync_source_fixture().unwrap();
    assert_eq!(
        run.0.source_terminal_fixture().as_deref(),
        Some(hash(POST_TERMINAL.as_bytes()).as_str())
    );
    // Captured controller drain is synthetic, not proof of OS host or Job cleanup.
    fixture.source("source-closed", POST_CLOSED.as_bytes());
    run.0
        .read_slot_fixture(Slot::SourceClosed, end, end + limit)
        .unwrap();
    run.0.sync_source_fixture().unwrap();
    assert!(run.0.overall_pending_fixture());
    run.0.stop_owner_fixture();
    assert_eq!(
        run.0.source_terminal_fixture().as_deref(),
        Some(hash(POST_TERMINAL.as_bytes()).as_str())
    );
    assert!(run.0.overall_pending_fixture());
    assert!(!run.0.ledger_snapshot_fixture().runtime_acceptance);
}

#[test]
fn started_wire_does_not_claim_the_active_source_hash_is_a_phase_start_receipt() {
    let (fixture, mut run, origin) = active_owner_fixture();
    let start = origin + Duration::from_secs(1);
    run.0
        .start_active_fixture(start, start + Duration::from_secs(2))
        .unwrap();
    run.0.settle_started_fixture(start).unwrap();
    let started: Value =
        serde_json::from_slice(&fs::read(fixture.phase.join("ui-started.json")).unwrap()).unwrap();
    assert_eq!(
        started["sourceReceiptSha256"],
        hash(CAPTURE_ACTIVE.as_bytes())
    );
    // Necessary distinction only: a different digest alone does not prove receipt provenance.
    assert_ne!(
        started["payload"]["phaseStartReceiptSha256"],
        started["sourceReceiptSha256"]
    );
}
#[test]
fn actions_stay_fenced_until_the_actual_started_write_settles() {
    use std::sync::mpsc::sync_channel;
    struct Release(Option<std::sync::mpsc::SyncSender<()>>);
    impl Drop for Release {
        fn drop(&mut self) {
            if let Some(tx) = self.0.take() {
                let _ = tx.try_send(());
            }
        }
    }
    let (_fixture, mut run, origin) = active_owner_fixture();
    let (entered_tx, entered_rx) = sync_channel(1);
    let (release_tx, release_rx) = sync_channel(1);
    let mut release = Release(Some(release_tx));
    run.0.gate_next_fixture(entered_tx, release_rx);
    let start = origin + Duration::from_secs(1);
    run.0
        .start_active_fixture(start, start + Duration::from_secs(2))
        .unwrap();
    entered_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    assert!(run.0.worker_snapshot_fixture().operation_pending);
    assert!(run.0.within_action_window_fixture(start).is_err());
    release.0.take().unwrap().try_send(()).unwrap();
    run.0.settle_started_fixture(start).unwrap();
    assert!(run.0.within_action_window_fixture(start).unwrap());
}
#[test]
fn running_owner_poll_does_not_reapply_original_startup_deadline() {
    let (_fixture, mut run, origin) = active_owner_fixture();
    let start = origin + Duration::from_millis(59_000);
    run.0
        .start_active_fixture(start, origin + Duration::from_secs(60))
        .unwrap();
    run.0.settle_started_fixture(start).unwrap();
    // Only 1001 ms of the active phase has elapsed; no phase deadline is crossed.
    let now = origin + Duration::from_millis(60_001);
    assert!(run.0.poll_owner_fixture(now).is_ok());
    assert!(run.0.within_action_window_fixture(now).unwrap());
}

#[test]
fn ledger_returns_exact_one_shot_guarded_phase_start_receipt() {
    use continuation_measurement_ledger::{
        Observation, PhaseAdmission, ReadyReceipt, StartReceipt, ViewIdentity,
    };
    let p = plan("full120s-code-active120");
    let phase = PhaseOwner {
        id: "synthetic-app".into(),
        generation: "synthetic-app-generation".into(),
        phase_id: "synthetic-phase".into(),
    };
    let mut ledger = MeasurementLedger::new(p.clone(), phase.clone(), 0).unwrap();
    let observation = |sequence, digest: String| Observation {
        binding: ledger.binding(),
        observation_id: format!("fixture-{sequence}"),
        sequence,
        unknown: false,
        receipt_sha256: digest,
    };
    let ready = ReadyReceipt {
        observation: observation(1, "c".repeat(64)),
        view: ViewIdentity {
            id: "code-history-composer".into(),
            epoch: 7,
        },
        trusted: true,
        committed: true,
        visible: true,
        focused: true,
        editable: true,
    };
    ledger.admit_ready(500, ready).unwrap();
    let active_hash = hash(CAPTURE_ACTIVE.as_bytes());
    let observation = Observation {
        binding: ledger.binding(),
        observation_id: "fixture-2".into(),
        sequence: 2,
        unknown: false,
        receipt_sha256: active_hash.clone(),
    };
    let start = ledger
        .start_phase(
            1_000,
            StartReceipt {
                observation,
                admission: PhaseAdmission::GuardedCodeActive {
                    active_sha256: active_hash.clone(),
                    first_payloads: 4,
                },
            },
        )
        .unwrap();
    assert_eq!(start.origin_ms, 1_000);
    let raw = start
        .into_guarded_receipt()
        .expect("ledger-owned guarded phase-start receipt");
    let expected = r#"["musebench.measurement.phase-start.v1","20261109-0000-4000-8000-000000000001","native","00941b18e8c5ff07dc55148e999c2bf307fcdac6fab379089b8f92e6ab870ee9","code-active120","synthetic-app","synthetic-app-generation","synthetic-phase",2,1000,"e461f597021f3487e69c068dba14bcee3dc6b301fee03b83829a99af1798493c"]"#;
    assert_eq!(raw, expected.as_bytes());
    assert_eq!(
        hash(&raw),
        "2f47d239f9a328c3c4ac9d5048e5c6c42b85e645ca18910085f9cb4c69799f31"
    );
    assert_ne!(hash(&raw), hash(CAPTURE_ACTIVE.as_bytes()));
}
#[test]
fn active_clock_rollback_fences_the_actual_ledger_as_unknown() {
    let (_fixture, mut run, origin) = active_owner_fixture();
    let start = origin + Duration::from_secs(1);
    run.0
        .start_active_fixture(start, start + Duration::from_secs(2))
        .unwrap();
    run.0.settle_started_fixture(start).unwrap();
    assert!(run
        .0
        .within_action_window_fixture(start + Duration::from_millis(10))
        .unwrap());
    assert!(run
        .0
        .within_action_window_fixture(start + Duration::from_millis(9))
        .is_err());
    assert_eq!(run.0.outcome_fixture(), "unknown");
    assert_eq!(
        run.0.ledger_snapshot_fixture().status,
        continuation_measurement_ledger::LedgerStatus::Failed
    );
}
#[test]
fn failed_owner_is_not_rewritten_unknown_by_a_late_mismatched_worker_completion() {
    use std::sync::mpsc::sync_channel;
    struct Release(Option<std::sync::mpsc::SyncSender<()>>);
    impl Drop for Release {
        fn drop(&mut self) {
            if let Some(tx) = self.0.take() {
                let _ = tx.try_send(());
            }
        }
    }
    let (_fixture, mut run, origin) = active_owner_fixture();
    let (entered_tx, entered_rx) = sync_channel(1);
    let (release_tx, release_rx) = sync_channel(1);
    let mut release = Release(Some(release_tx));
    run.0.gate_next_fixture(entered_tx, release_rx);
    run.0.wrong_id_next_worker_fixture();
    let start = origin + Duration::from_secs(1);
    run.0
        .start_active_fixture(start, start + Duration::from_secs(2))
        .unwrap();
    entered_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    assert!(run
        .0
        .begin_armed_fixture(start, start + Duration::from_secs(2))
        .is_err());
    assert!(run.0.sync_source_fixture().is_err());
    assert_eq!(run.0.outcome_fixture(), "failed");
    release.0.take().unwrap().try_send(()).unwrap();
    assert!(run.0.settle_started_fixture(start).is_err());
    assert_eq!(run.0.outcome_fixture(), "failed");
    assert_eq!(
        run.0.ledger_snapshot_fixture().status,
        continuation_measurement_ledger::LedgerStatus::Failed
    );
}

#[test]
fn emitted_started_hash_matches_the_exact_ledger_returned_receipt() {
    let (fixture, mut run, origin) = active_owner_fixture();
    let start = origin + Duration::from_secs(1);
    run.0
        .start_active_fixture(start, start + Duration::from_secs(2))
        .unwrap();
    run.0.settle_started_fixture(start).unwrap();
    let bytes = run
        .0
        .phase_start_receipt_fixture()
        .expect("owner retains the ledger-returned receipt");
    let started: Value =
        serde_json::from_slice(&fs::read(fixture.phase.join("ui-started.json")).unwrap()).unwrap();
    assert_eq!(started["payload"]["phaseStartReceiptSha256"], hash(bytes));
    assert_ne!(hash(bytes), hash(CAPTURE_ACTIVE.as_bytes()));
}
#[test]
fn guarded_receipt_escaping_matches_frozen_bytes_and_hash() {
    use continuation_measurement_ledger::{
        Observation, PhaseAdmission, ReadyReceipt, StartReceipt, ViewIdentity,
    };
    let p = plan("full120s-code-active120");
    let phase = PhaseOwner {
        id: "quote\"slash\\".into(),
        generation: "synthetic-app-generation".into(),
        phase_id: "synthetic-phase".into(),
    };
    let mut ledger = MeasurementLedger::new(p, phase, 0).unwrap();
    let obs = Observation {
        binding: ledger.binding(),
        observation_id: "ready".into(),
        sequence: 1,
        unknown: false,
        receipt_sha256: "c".repeat(64),
    };
    ledger
        .admit_ready(
            500,
            ReadyReceipt {
                observation: obs,
                view: ViewIdentity {
                    id: "code-history-composer".into(),
                    epoch: 7,
                },
                trusted: true,
                committed: true,
                visible: true,
                focused: true,
                editable: true,
            },
        )
        .unwrap();
    let active_hash = hash(CAPTURE_ACTIVE.as_bytes());
    let obs = Observation {
        binding: ledger.binding(),
        observation_id: "start".into(),
        sequence: 2,
        unknown: false,
        receipt_sha256: active_hash.clone(),
    };
    let start = ledger
        .start_phase(
            1000,
            StartReceipt {
                observation: obs,
                admission: PhaseAdmission::GuardedCodeActive {
                    active_sha256: active_hash,
                    first_payloads: 4,
                },
            },
        )
        .unwrap();
    let raw = start.into_guarded_receipt().expect("guarded receipt");
    let expected = r#"["musebench.measurement.phase-start.v1","20261109-0000-4000-8000-000000000001","native","00941b18e8c5ff07dc55148e999c2bf307fcdac6fab379089b8f92e6ab870ee9","code-active120","quote\"slash\\","synthetic-app-generation","synthetic-phase",2,1000,"e461f597021f3487e69c068dba14bcee3dc6b301fee03b83829a99af1798493c"]"#;
    assert_eq!(raw, expected.as_bytes());
    assert_eq!(
        hash(&raw),
        "7daab373384cff440ab7be04cc4dd8ef9d2a230a98b71ce13a494d19ab2489fb"
    );
}
#[test]
fn prepared_local_start_has_no_guarded_receipt_and_duplicate_start_fails() {
    use continuation_measurement_ledger::{
        Observation, PhaseAdmission, ReadyReceipt, StartReceipt, ViewIdentity,
    };
    let p = plan("full120s-code-idle120");
    let phase = PhaseOwner {
        id: "synthetic-app".into(),
        generation: "synthetic-app-generation".into(),
        phase_id: "synthetic-phase".into(),
    };
    let mut ledger = MeasurementLedger::new(p, phase, 0).unwrap();
    let obs = Observation {
        binding: ledger.binding(),
        observation_id: "ready".into(),
        sequence: 1,
        unknown: false,
        receipt_sha256: "c".repeat(64),
    };
    ledger
        .admit_ready(
            500,
            ReadyReceipt {
                observation: obs,
                view: ViewIdentity {
                    id: "code-history-composer".into(),
                    epoch: 7,
                },
                trusted: true,
                committed: true,
                visible: true,
                focused: true,
                editable: true,
            },
        )
        .unwrap();
    let obs = Observation {
        binding: ledger.binding(),
        observation_id: "start".into(),
        sequence: 2,
        unknown: false,
        receipt_sha256: "d".repeat(64),
    };
    let start = ledger
        .start_phase(
            1000,
            StartReceipt {
                observation: obs,
                admission: PhaseAdmission::PreparedLocal,
            },
        )
        .unwrap();
    assert!(start.into_guarded_receipt().is_none());
    let obs = Observation {
        binding: ledger.binding(),
        observation_id: "again".into(),
        sequence: 3,
        unknown: false,
        receipt_sha256: "d".repeat(64),
    };
    assert!(ledger
        .start_phase(
            1001,
            StartReceipt {
                observation: obs,
                admission: PhaseAdmission::PreparedLocal
            }
        )
        .is_err());
}

use continuation_measurement_contract::{
    MeasurementAction, MeasurementOperation, MeasurementOwner,
};
use continuation_measurement_ledger::*;
use std::collections::BTreeMap;
fn digest(bytes: impl AsRef<[u8]>) -> String {
    hash(bytes.as_ref())
}
fn observation(ledger: &MeasurementLedger, sequence: u64) -> Observation {
    Observation {
        binding: ledger.binding(),
        observation_id: format!("owner-end-{sequence}"),
        sequence,
        unknown: false,
        receipt_sha256: "e".repeat(64),
    }
}
fn view(id: &str, epoch: u64) -> ViewIdentity {
    ViewIdentity {
        id: id.into(),
        epoch,
    }
}
struct EndDriver<'a> {
    plan: ValidatedMeasurementPlan,
    ledger: &'a mut MeasurementLedger,
    sequence: u64,
    origin: u64,
    next_bucket: usize,
    layout: u64,
    revisions: BTreeMap<String, u64>,
}
impl<'a> EndDriver<'a> {
    fn obs(&mut self) -> Observation {
        self.sequence += 1;
        observation(self.ledger, self.sequence)
    }
    fn next_layout(&mut self) -> u64 {
        self.layout += 1;
        self.layout
    }
    fn receipt(&mut self, a: &MeasurementAction) -> ActionReceipt {
        let who = a.operation.owner();
        let source_id = format!("{who:?}-source");
        let baseline = *self.revisions.get(&source_id).unwrap_or(&0);
        let observation = self.obs();
        let layout_epoch = self.next_layout();
        ActionReceipt {
            observation,
            action_id: a.id.clone(),
            operation: a.operation.clone(),
            owner: who,
            view: view(&format!("{who:?}-view"), 1),
            source_id,
            baseline_revision: baseline,
            revision: baseline + 1,
            layout_epoch,
        }
    }
    fn complete(&mut self, a: &MeasurementAction, at: u64) {
        let now = self.origin + at;
        let who = a.operation.owner();
        let source_id = format!("{who:?}-source");
        let v = view(&format!("{who:?}-view"), 1);
        let mut baseline = *self.revisions.get(&source_id).unwrap_or(&0);

        if a.operation == MeasurementOperation::EditorOpen {
            let mut r = self.receipt(a);
            r.baseline_revision = baseline;
            r.revision = baseline;
            let proof = continuation_measurement_editor_proof::EditorOpenProof::mint(
                continuation_measurement_editor_proof::EditorOpenFacts {
                    phase: self.ledger.binding(),
                    action_id: a.id.clone(),
                    item_id: "editor-item".into(),
                    view: r.view.clone(),
                    source_id: source_id.clone(),
                    observer_serial: u64::from(a.index) * 2 + 1,
                    paint_serial: r.layout_epoch,
                    saved_revision: baseline,
                    edit_sequence: u64::from(a.cycle) * 3,
                    saved_sequence: u64::from(a.cycle) * 3,
                    title: if a.cycle == 0 {
                        "Original".into()
                    } else {
                        format!("Measurement design {}", a.cycle - 1)
                    },
                    document_sha256: "a".repeat(64),
                    content_sha256: digest(if a.cycle == 0 {
                        "Original".into()
                    } else {
                        format!("Measurement design {}", a.cycle - 1)
                    }),
                    snapshot_source: "source-saved-document".into(),
                    dirty: false,
                    outcome_unknown: false,
                    pending_mutations: 0,
                    pending_transfers: 0,
                    pending_drafts: 0,
                    pending_asset_streams: 0,
                    flush_state: "idle".into(),
                },
            );
            self.ledger.admit_editor_open(now, r, proof).unwrap();
            return;
        }
        if matches!(
            a.operation,
            MeasurementOperation::EditorTitle(_)
                | MeasurementOperation::EditorUndo
                | MeasurementOperation::EditorRedo
                | MeasurementOperation::EditorSave
        ) {
            use continuation_measurement_editor_proof::{
                EditorCommandProof, EditorCompletionProof, EditorMutationFacts, EditorMutationJoin,
                EditorMutationProof, EditorOpenFacts,
            };
            let initial = if a.cycle == 0 {
                "Original".into()
            } else {
                format!("Measurement design {}", a.cycle - 1)
            };
            let target = format!("Measurement design {}", a.cycle);
            let (before, after, offset) = match &a.operation {
                MeasurementOperation::EditorTitle(_) => (initial.clone(), target.clone(), 0),
                MeasurementOperation::EditorUndo => (target.clone(), initial.clone(), 1),
                MeasurementOperation::EditorRedo => (initial.clone(), target.clone(), 2),
                _ => (target.clone(), target.clone(), 3),
            };
            if a.operation == MeasurementOperation::EditorSave {
                baseline += 1;
            }
            let prev_seq = u64::from(a.cycle) * 3 + offset;
            let prev_saved = offset == 0 || offset == 3;
            let mk = |phase, serial, paint, revision, edit, title: &str, saved, join| {
                EditorMutationProof::test_mint(EditorMutationFacts {
                    snapshot: EditorOpenFacts {
                        phase,
                        action_id: a.id.clone(),
                        item_id: "editor-item".into(),
                        view: v.clone(),
                        source_id: source_id.clone(),
                        observer_serial: serial,
                        paint_serial: paint,
                        saved_revision: revision,
                        edit_sequence: edit,
                        saved_sequence: if saved { edit } else { u64::from(a.cycle) * 3 },
                        title: title.into(),
                        document_sha256: "a".repeat(64),
                        content_sha256: digest(title),
                        snapshot_source: if saved {
                            "source-saved-document"
                        } else {
                            "host-retained-draft"
                        }
                        .into(),
                        dirty: !saved,
                        outcome_unknown: false,
                        pending_mutations: 0,
                        pending_transfers: 0,
                        pending_drafts: 0,
                        pending_asset_streams: 0,
                        flush_state: "idle".into(),
                    },
                    join,
                    retained_sequence: (!saved).then_some(edit),
                    non_title_sha256: Some("9".repeat(64)),
                })
            };
            let serial = u64::from(a.index) * 2 + 2;
            let base = mk(
                self.ledger.binding(),
                serial,
                self.layout,
                baseline,
                prev_seq,
                &before,
                prev_saved,
                EditorMutationJoin::Baseline,
            );
            self.ledger.arm_editor(now, &a.id, base).unwrap();
            let completion = if let MeasurementOperation::EditorTitle(text) = &a.operation {
                let l0 = self.next_layout();
                self.ledger
                    .arm_input(
                        now,
                        InputRequest {
                            action_id: a.id.clone(),
                            view: v.clone(),
                            source_id: source_id.clone(),
                            baseline_revision: baseline,
                            input_serial: a.index as u64 + 1,
                            layout_epoch: l0,
                        },
                    )
                    .unwrap();
                let observation = self.obs();
                let observation_id = observation.observation_id.clone();
                let observation_sequence = observation.sequence;
                let l1 = self.next_layout();
                let permit = self
                    .ledger
                    .admit_editor_input(
                        now,
                        InputReceipt {
                            observation,
                            action_id: a.id.clone(),
                            view: v.clone(),
                            source_id: source_id.clone(),
                            revision: baseline,
                            input_serial: a.index as u64 + 1,
                            content_sha256: digest(text),
                            layout_epoch: l1,
                            handler_observed: true,
                            visible: true,
                            focused: true,
                            editable: true,
                        },
                    )
                    .unwrap();
                let r = self.receipt(a);
                let final_proof = mk(
                    self.ledger.binding(),
                    serial + 1,
                    r.layout_epoch,
                    baseline,
                    prev_seq + 1,
                    &after,
                    false,
                    EditorMutationJoin::Input {
                        input_serial: a.index as u64 + 1,
                        observation_id,
                        observation_sequence,
                    },
                );
                (
                    r,
                    EditorCompletionProof::test_input(final_proof, permit),
                    baseline,
                )
            } else {
                let mut r = self.receipt(a);
                let saved = a.operation == MeasurementOperation::EditorSave;
                let revision = baseline;
                let edit = prev_seq + u64::from(!saved);
                r.revision = revision;
                let cb = a.index as u64 + 1;
                let final_proof = mk(
                    self.ledger.binding(),
                    serial + 1,
                    r.layout_epoch,
                    revision,
                    edit,
                    &after,
                    saved,
                    EditorMutationJoin::Command {
                        operation: a.operation.clone(),
                        callback_sequence: cb,
                    },
                );
                (
                    r,
                    EditorCompletionProof::test_command(
                        final_proof,
                        EditorCommandProof::test_mint(a.id.clone(), cb),
                    ),
                    revision,
                )
            };
            let (mut r, proof, revision) = completion;
            r.baseline_revision = baseline;
            r.revision = revision;
            self.ledger.admit_editor(now, r, proof).unwrap();
            self.revisions.insert(source_id, revision);
            return;
        }
        // Repair fixture: ordinary autosave already persisted the same payload; explicit
        // CodeSave owns a new ticket/readback but does not invent another revision.
        if a.operation == MeasurementOperation::CodeSave {
            let (request, completion) = self.code_save_facts(a);
            self.ledger.arm_code_save(now, request).unwrap();
            let mut r = self.receipt(a);
            r.revision = completion.readback_revision;
            let revision = r.revision;
            self.ledger.admit_code_save(now, r, completion).unwrap();
            self.revisions.insert(source_id, revision);
            return;
        }
        if let Some(text) = a.operation.input_text() {
            let layout_epoch = self.next_layout();
            let q = InputRequest {
                action_id: a.id.clone(),
                view: v.clone(),
                source_id: source_id.clone(),
                baseline_revision: baseline,
                input_serial: a.index as u64 + 1,
                layout_epoch,
            };
            self.ledger.arm_input(now, q).unwrap();
            let observation = self.obs();
            let layout_epoch = self.next_layout();
            let q = InputReceipt {
                observation,
                action_id: a.id.clone(),
                view: v,
                source_id: source_id.clone(),
                revision: baseline + 1,
                input_serial: a.index as u64 + 1,
                content_sha256: digest(text.as_bytes()),
                layout_epoch,
                handler_observed: true,
                visible: true,
                focused: true,
                editable: true,
            };
            self.ledger.admit_input(now, q).unwrap();
        }
        let r = self.receipt(a);
        let revision = r.revision;
        self.ledger.admit_action(now, r).unwrap();
        self.revisions.insert(source_id, revision);
    }

    fn code_save_facts(&mut self, a: &MeasurementAction) -> (CodeSaveRequest, CodeSaveCompletion) {
        let source_id = "Code-source".to_string();
        let baseline = *self.revisions.get(&source_id).unwrap_or(&0);
        let text = self
            .plan
            .actions()
            .iter()
            .find_map(|p| {
                if p.cycle == a.cycle {
                    p.operation
                        .input_text()
                        .filter(|_| matches!(p.operation, MeasurementOperation::CodeDraft(_)))
                        .map(str::to_owned)
                } else {
                    None
                }
            })
            .unwrap();
        let payload=digest(serde_json::to_vec(&serde_json::json!({"text":text,"mode":"chat","files":[],"images":[],"annotations":[]})).unwrap());
        let subject = CodeDraftSubject {
            generation: self.ledger.binding().owner.generation,
            project_id: "fixture-project-history".into(),
            task_id: Some("fixture-history".into()),
        };
        let operation_id = format!("save-ticket-{}", a.id);
        let applied = digest(format!("applied-{}", a.id));
        let layout_epoch = self.next_layout();
        let request = CodeSaveRequest {
            action_id: a.id.clone(),
            source_id,
            view: view("Code-view", 1),
            subject: subject.clone(),
            operation_id: operation_id.clone(),
            baseline_revision: baseline,
            text_sha256: digest(text),
            payload_sha256: payload.clone(),
            layout_epoch,
        };
        let completion = CodeSaveCompletion {
            operation_id,
            subject: subject.clone(),
            method: "code.draft.save".into(),
            outcome: CodeSaveOutcome::Applied,
            applied_payload_sha256: payload.clone(),
            applied_receipt_sha256: applied.clone(),
            readback_operation_id: format!("readback-{}", a.id),
            readback_subject: subject,
            readback_method: "code.prompts.read".into(),
            readback_parent_receipt_sha256: applied,
            readback_revision: baseline,
            readback_payload_sha256: payload,
            readback_receipt_sha256: digest(format!("readback-{}", a.id)),
        };
        (request, completion)
    }
    fn buckets_through(&mut self, at: u64) {
        while self.next_bucket < self.plan.bucket_count() && self.next_bucket as u64 * 10000 <= at {
            let i = self.next_bucket;
            let who = match self.plan.profile_id() {
                "code-active120" => MeasurementOwner::Code,
                "work-finance-active120" => {
                    if i.is_multiple_of(2) {
                        MeasurementOwner::WorkLibrary
                    } else {
                        MeasurementOwner::Finance
                    }
                }
                "mixed-edit-personal120" => {
                    if i.is_multiple_of(2) {
                        MeasurementOwner::Editor
                    } else {
                        MeasurementOwner::Personal
                    }
                }
                _ => panic!("idle/startup has no activity"),
            };
            let observation = self.obs();
            let layout_epoch = self.next_layout();
            let r = ActivityReceipt {
                observation,
                bucket_index: i,
                progress: i as u64 + 1,
                owner: who,
                view: view(&format!("{who:?}-view"), 1),
                layout_epoch,
            };
            self.ledger
                .admit_activity(self.origin + i as u64 * 10000, r)
                .unwrap();
            self.next_bucket += 1;
        }
    }
    fn prefix(&mut self, n: usize) {
        let actions = self.plan.actions().to_vec();
        for a in actions.iter().take(n) {
            self.buckets_through(a.at_ms);
            self.complete(a, a.at_ms);
        }
    }
    fn all(&mut self) {
        self.prefix(self.plan.actions().len());
        if self.plan.duration_ms() > 0 {
            self.buckets_through(self.plan.duration_ms() - 1);
        }
    }
}

fn completed_owner_fixture(start_offset: Duration) -> (Fixture, RetainedFixture, Instant) {
    let (fixture, mut run, origin) = active_owner_fixture();
    let start = origin + start_offset;
    run.0
        .start_active_fixture(start, start + Duration::from_secs(2))
        .unwrap();
    run.0.settle_started_fixture(start).unwrap();
    let mut driver = EndDriver {
        plan: plan("full120s-code-active120"),
        ledger: run.0.ledger_mut_fixture(),
        sequence: 2,
        origin: u64::try_from(start_offset.as_millis()).unwrap(),
        next_bucket: 0,
        layout: 0,
        revisions: BTreeMap::new(),
    };
    driver.all();
    assert_eq!(driver.ledger.snapshot().actions_completed, 24);
    assert_eq!(driver.ledger.snapshot().buckets_completed, 12);
    (fixture, run, start)
}
#[test]
fn incomplete_real_ledger_fences_at_cutoff_without_publishing_ended() {
    let (fixture, mut run, origin) = active_owner_fixture();
    let start = origin + Duration::from_secs(1);
    run.0
        .start_active_fixture(start, start + Duration::from_secs(2))
        .unwrap();
    run.0.settle_started_fixture(start).unwrap();
    let cutoff = start + Duration::from_secs(120);
    assert!(run
        .0
        .finish_phase_fixture(cutoff, cutoff + Duration::from_secs(5))
        .is_err());
    assert!(!fixture.phase.join("ui-ended.json").exists());
    assert_eq!(run.0.outcome_fixture(), "failed");
    assert_eq!(run.0.ledger_snapshot_fixture().status, LedgerStatus::Failed);
}
#[test]
fn exact_cutoff_uses_real_completed_ledger_receipt_and_actual_ended_worker() {
    let (fixture, mut run, start) = completed_owner_fixture(Duration::from_secs(1));
    let cutoff = start + Duration::from_secs(120);
    assert!(run
        .0
        .within_action_window_fixture(cutoff - Duration::from_nanos(1))
        .unwrap());
    assert!(!run
        .0
        .finish_phase_fixture(
            cutoff - Duration::from_nanos(1),
            cutoff + Duration::from_secs(5)
        )
        .unwrap());
    assert!(!fixture.phase.join("ui-ended.json").exists());
    assert!(run
        .0
        .finish_phase_fixture(cutoff, cutoff + Duration::from_secs(5))
        .unwrap());
    run.0.settle_ended_fixture(cutoff).unwrap();
    let receipt = run
        .0
        .phase_end_receipt_fixture()
        .expect("ledger-owned end receipt");
    let expected = r#"["musebench.measurement.phase-end.v1","20261109-0000-4000-8000-000000000001","native","00941b18e8c5ff07dc55148e999c2bf307fcdac6fab379089b8f92e6ab870ee9","code-active120","synthetic-app","synthetic-app-generation","synthetic-phase",1000,120000,120000,24,12,"2f47d239f9a328c3c4ac9d5048e5c6c42b85e645ca18910085f9cb4c69799f31"]"#;
    assert_eq!(receipt, expected.as_bytes());
    assert_eq!(
        hash(receipt),
        "f8606cbc0433af03509823d511252658b8be6077575a5cc873793d69add062ce"
    );
    let ended: Value =
        serde_json::from_slice(&fs::read(fixture.phase.join("ui-ended.json")).unwrap()).unwrap();
    assert_eq!(ended["payload"]["phaseEndReceiptSha256"], hash(receipt));
    assert_eq!(
        ended["sourceReceiptSha256"],
        hash(CAPTURE_ACTIVE.as_bytes())
    );
    assert_eq!(ended["payload"]["uiElapsedMs"].as_f64(), Some(120_000.0));
    assert!(fixture.phase.join("ui-ended.json.ready").exists());
    assert!(!run.0.ledger_snapshot_fixture().runtime_acceptance);
    assert!(run.0.overall_pending_fixture());
    assert!(run
        .0
        .finish_phase_fixture(cutoff, cutoff + Duration::from_secs(5))
        .is_err());
}
#[test]
fn end_allowance_uses_full_precision_and_cannot_be_rebased() {
    let (fixture, mut run, start) = completed_owner_fixture(Duration::from_secs(1));
    let deadline = start + Duration::from_secs(125);
    assert!(run.0.finish_phase_fixture(deadline, deadline).unwrap());
    run.0.settle_ended_fixture(deadline).unwrap();
    assert!(fixture.phase.join("ui-ended.json.ready").exists());
    let (_fixture, mut late, start) = completed_owner_fixture(Duration::from_secs(1));
    let after = start + Duration::from_secs(125) + Duration::from_nanos(1);
    assert!(late
        .0
        .finish_phase_fixture(after, after + Duration::from_secs(2))
        .is_err());
    assert_eq!(late.0.outcome_fixture(), "unknown");
    assert_eq!(
        late.0.ledger_snapshot_fixture().status,
        LedgerStatus::Failed
    );
}
#[test]
fn fractional_origin_preserves_raw_elapsed_and_ledger_projection_separately() {
    let (fixture, mut run, start) =
        completed_owner_fixture(Duration::from_secs(1) + Duration::from_micros(999));
    let end = start + Duration::from_secs(120) + Duration::from_micros(2);
    assert!(run
        .0
        .finish_phase_fixture(end, start + Duration::from_secs(125))
        .unwrap());
    run.0.settle_ended_fixture(end).unwrap();
    let receipt: Value =
        serde_json::from_slice(run.0.phase_end_receipt_fixture().unwrap()).unwrap();
    assert_eq!(receipt[10], 120001);
    let ended: Value =
        serde_json::from_slice(&fs::read(fixture.phase.join("ui-ended.json")).unwrap()).unwrap();
    let raw = ended["payload"]["uiElapsedMs"].as_f64().unwrap();
    assert!((raw - 120000.002).abs() < 0.000001);
}
#[test]
fn gated_actual_ended_worker_keeps_original_deadline_and_join_after_timeout() {
    use std::sync::mpsc::sync_channel;
    struct Release(Option<std::sync::mpsc::SyncSender<()>>);
    impl Drop for Release {
        fn drop(&mut self) {
            if let Some(tx) = self.0.take() {
                let _ = tx.try_send(());
            }
        }
    }
    let (_fixture, mut run, start) = completed_owner_fixture(Duration::from_secs(1));
    let (entered_tx, entered_rx) = sync_channel(1);
    let (release_tx, release_rx) = sync_channel(1);
    let mut release = Release(Some(release_tx));
    run.0.gate_next_fixture(entered_tx, release_rx);
    let cutoff = start + Duration::from_secs(120);
    let deadline = start + Duration::from_secs(125);
    assert!(run
        .0
        .finish_phase_fixture(cutoff, deadline + Duration::from_secs(20))
        .unwrap());
    entered_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    assert!(run.0.worker_snapshot_fixture().operation_pending);
    assert_eq!(run.0.pending_deadline_fixture(), Some(deadline));
    assert!(run
        .0
        .poll_owner_fixture(deadline + Duration::from_nanos(1))
        .is_err());
    assert_eq!(run.0.outcome_fixture(), "unknown");
    assert!(run.0.worker_snapshot_fixture().operation_pending);
    assert!(run.0.worker_snapshot_fixture().retains_worker);
    release.0.take().unwrap().try_send(()).unwrap();
    let _ = run
        .0
        .settle_ended_fixture(deadline + Duration::from_nanos(1));
    assert_eq!(run.0.outcome_fixture(), "unknown");
    assert!(!run.0.overall_pending_fixture());
}

#[test]
fn actual_ledger_guarded_finish_emits_exact_one_shot_receipt_only_after_completion() {
    let (_fixture, mut run, start) = completed_owner_fixture(Duration::from_secs(1));
    let ledger = run.0.ledger_mut_fixture();
    assert!(ledger.finish_guarded_once(120_999).unwrap().is_none());
    let receipt = ledger
        .finish_guarded_once(121_000)
        .unwrap()
        .expect("one-shot end receipt");
    let expected = r#"["musebench.measurement.phase-end.v1","20261109-0000-4000-8000-000000000001","native","00941b18e8c5ff07dc55148e999c2bf307fcdac6fab379089b8f92e6ab870ee9","code-active120","synthetic-app","synthetic-app-generation","synthetic-phase",1000,120000,120000,24,12,"2f47d239f9a328c3c4ac9d5048e5c6c42b85e645ca18910085f9cb4c69799f31"]"#;
    assert_eq!(receipt, expected.as_bytes());
    assert_eq!(
        hash(&receipt),
        "f8606cbc0433af03509823d511252658b8be6077575a5cc873793d69add062ce"
    );
    assert!(ledger.finish_guarded_once(121_000).is_err());
    let _ = start;
}
#[test]
fn prior_ordinary_ledger_finish_cannot_mint_guarded_receipt() {
    let p = plan("full120s-code-idle120");
    let phase = PhaseOwner {
        id: "synthetic-app".into(),
        generation: "synthetic-app-generation".into(),
        phase_id: "synthetic-phase".into(),
    };
    let mut ledger = MeasurementLedger::new(p, phase, 0).unwrap();
    let obs = Observation {
        binding: ledger.binding(),
        observation_id: "ready".into(),
        sequence: 1,
        unknown: false,
        receipt_sha256: "c".repeat(64),
    };
    ledger
        .admit_ready(
            500,
            ReadyReceipt {
                observation: obs,
                view: ViewIdentity {
                    id: "code-history-composer".into(),
                    epoch: 7,
                },
                trusted: true,
                committed: true,
                visible: true,
                focused: true,
                editable: true,
            },
        )
        .unwrap();
    let obs = Observation {
        binding: ledger.binding(),
        observation_id: "start".into(),
        sequence: 2,
        unknown: false,
        receipt_sha256: "d".repeat(64),
    };
    let start = ledger
        .start_phase(
            1000,
            StartReceipt {
                observation: obs,
                admission: PhaseAdmission::PreparedLocal,
            },
        )
        .unwrap();
    assert!(start.into_guarded_receipt().is_none());
    assert!(matches!(
        ledger.request_finish(121000),
        Ok(FinishState::Complete { .. })
    ));
    assert!(ledger.finish_guarded_once(121000).is_err());
}

#[test]
fn one_nanosecond_after_cutoff_is_valid_end_without_extending_action_window() {
    let (fixture, mut run, start) = completed_owner_fixture(Duration::from_secs(1));
    let end = start + Duration::from_secs(120) + Duration::from_nanos(1);
    assert!(!run.0.within_action_window_fixture(end).unwrap());
    assert!(run
        .0
        .finish_phase_fixture(end, start + Duration::from_secs(125))
        .unwrap());
    run.0.settle_ended_fixture(end).unwrap();
    let ended: Value =
        serde_json::from_slice(&fs::read(fixture.phase.join("ui-ended.json")).unwrap()).unwrap();
    assert!((ended["payload"]["uiElapsedMs"].as_f64().unwrap() - 120000.000001).abs() < 0.0000001);
}
#[test]
fn guarded_code_ordinary_finish_cannot_mint_a_later_end_receipt() {
    let (_fixture, mut run, _start) = completed_owner_fixture(Duration::from_secs(1));
    let ledger = run.0.ledger_mut_fixture();
    assert!(matches!(
        ledger.request_finish(121000),
        Ok(FinishState::Complete { .. })
    ));
    assert!(ledger.finish_guarded_once(121000).is_err());
}
#[test]
fn prepared_local_rejects_guarded_finish_without_breaking_ordinary_finish() {
    let p = plan("full120s-code-idle120");
    let phase = PhaseOwner {
        id: "synthetic-app".into(),
        generation: "synthetic-app-generation".into(),
        phase_id: "synthetic-phase".into(),
    };
    let mut ledger = MeasurementLedger::new(p, phase, 0).unwrap();
    let obs = Observation {
        binding: ledger.binding(),
        observation_id: "ready".into(),
        sequence: 1,
        unknown: false,
        receipt_sha256: "c".repeat(64),
    };
    ledger
        .admit_ready(
            500,
            ReadyReceipt {
                observation: obs,
                view: ViewIdentity {
                    id: "code-history-composer".into(),
                    epoch: 7,
                },
                trusted: true,
                committed: true,
                visible: true,
                focused: true,
                editable: true,
            },
        )
        .unwrap();
    let obs = Observation {
        binding: ledger.binding(),
        observation_id: "start".into(),
        sequence: 2,
        unknown: false,
        receipt_sha256: "d".repeat(64),
    };
    assert!(ledger
        .start_phase(
            1000,
            StartReceipt {
                observation: obs,
                admission: PhaseAdmission::PreparedLocal
            }
        )
        .unwrap()
        .into_guarded_receipt()
        .is_none());
    assert!(ledger.finish_guarded_once(121000).is_err());
    assert!(matches!(
        ledger.request_finish(121000),
        Ok(FinishState::Complete { .. })
    ));
}
#[test]
fn guarded_end_receipt_escaping_matches_independently_pinned_bytes() {
    let p = plan("full120s-code-active120");
    let phase = PhaseOwner {
        id: "quote\"slash\\".into(),
        generation: "synthetic-app-generation".into(),
        phase_id: "synthetic-phase".into(),
    };
    let mut ledger = MeasurementLedger::new(p.clone(), phase, 0).unwrap();
    let obs = Observation {
        binding: ledger.binding(),
        observation_id: "ready".into(),
        sequence: 1,
        unknown: false,
        receipt_sha256: "c".repeat(64),
    };
    ledger
        .admit_ready(
            500,
            ReadyReceipt {
                observation: obs,
                view: ViewIdentity {
                    id: "code-history-composer".into(),
                    epoch: 7,
                },
                trusted: true,
                committed: true,
                visible: true,
                focused: true,
                editable: true,
            },
        )
        .unwrap();
    let active = hash(CAPTURE_ACTIVE.as_bytes());
    let obs = Observation {
        binding: ledger.binding(),
        observation_id: "start".into(),
        sequence: 2,
        unknown: false,
        receipt_sha256: active.clone(),
    };
    let started = ledger
        .start_phase(
            1000,
            StartReceipt {
                observation: obs,
                admission: PhaseAdmission::GuardedCodeActive {
                    active_sha256: active,
                    first_payloads: 4,
                },
            },
        )
        .unwrap();
    assert_eq!(
        hash(&started.into_guarded_receipt().unwrap()),
        "7daab373384cff440ab7be04cc4dd8ef9d2a230a98b71ce13a494d19ab2489fb"
    );
    let mut driver = EndDriver {
        plan: p,
        ledger: &mut ledger,
        sequence: 2,
        origin: 1000,
        next_bucket: 0,
        layout: 0,
        revisions: BTreeMap::new(),
    };
    driver.all();
    let receipt = driver
        .ledger
        .finish_guarded_once(121000)
        .unwrap()
        .expect("guarded end receipt");
    let expected = r#"["musebench.measurement.phase-end.v1","20261109-0000-4000-8000-000000000001","native","00941b18e8c5ff07dc55148e999c2bf307fcdac6fab379089b8f92e6ab870ee9","code-active120","quote\"slash\\","synthetic-app-generation","synthetic-phase",1000,120000,120000,24,12,"7daab373384cff440ab7be04cc4dd8ef9d2a230a98b71ce13a494d19ab2489fb"]"#;
    assert_eq!(receipt, expected.as_bytes());
    assert_eq!(
        hash(&receipt),
        "61b7292118734cf2a4372ad6439f75ead43d6fc9908653f7c3e41f327d8dbb77"
    );
}

#[test]
fn committed_end_remains_committed_after_stop_during_later_real_fixed_read() {
    use std::sync::mpsc::sync_channel;
    struct Release(Option<std::sync::mpsc::SyncSender<()>>);
    impl Drop for Release {
        fn drop(&mut self) {
            if let Some(tx) = self.0.take() {
                let _ = tx.try_send(());
            }
        }
    }
    let (_fixture, mut run, start) = completed_owner_fixture(Duration::from_secs(1));
    let end = start + Duration::from_secs(120);
    assert!(run
        .0
        .finish_phase_fixture(end, start + Duration::from_secs(125))
        .unwrap());
    run.0.settle_ended_fixture(end).unwrap();
    let receipt = hash(run.0.phase_end_receipt_fixture().unwrap());
    let (entered_tx, entered_rx) = sync_channel(1);
    let (release_tx, release_rx) = sync_channel(1);
    let mut release = Release(Some(release_tx));
    run.0.gate_next_fixture(entered_tx, release_rx);
    // This is a held fixed-slot re-observation, not a host or source-drain receipt.
    let read_deadline = start + Duration::from_secs(140);
    run.0.begin_armed_fixture(end, read_deadline).unwrap();
    entered_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    run.0.stop_owner_fixture();
    let after_ui_deadline = start + Duration::from_secs(126);
    assert!(run.0.poll_owner_fixture(after_ui_deadline).is_ok());
    assert_eq!(run.0.outcome_fixture(), "pending");
    assert!(run.0.worker_snapshot_fixture().operation_pending);
    assert!(run.0.worker_snapshot_fixture().retains_worker);
    assert_eq!(run.0.pending_deadline_fixture(), Some(read_deadline));
    assert_eq!(hash(run.0.phase_end_receipt_fixture().unwrap()), receipt);
    release.0.take().unwrap().try_send(()).unwrap();
    run.0.settle_ended_fixture(after_ui_deadline).unwrap();
    assert_eq!(run.0.outcome_fixture(), "pending");
}

#[test]
fn clean_stopped_worker_exit_does_not_convert_pending_outcome_to_unknown() {
    use std::sync::mpsc::sync_channel;
    struct Release(Option<std::sync::mpsc::SyncSender<()>>);
    impl Drop for Release {
        fn drop(&mut self) {
            if let Some(tx) = self.0.take() {
                let _ = tx.try_send(());
            }
        }
    }
    let (_fixture, mut run, start) = completed_owner_fixture(Duration::from_secs(1));
    let end = start + Duration::from_secs(120);
    assert!(run
        .0
        .finish_phase_fixture(end, start + Duration::from_secs(125))
        .unwrap());
    run.0.settle_ended_fixture(end).unwrap();
    let (entered_tx, entered_rx) = sync_channel(1);
    let (release_tx, release_rx) = sync_channel(1);
    let mut release = Release(Some(release_tx));
    run.0.gate_next_fixture(entered_tx, release_rx);
    run.0
        .begin_armed_fixture(end, start + Duration::from_secs(140))
        .unwrap();
    entered_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    run.0.stop_owner_fixture();
    release.0.take().unwrap().try_send(()).unwrap();
    run.0.settle_ended_fixture(end).unwrap();
    let limit = Instant::now() + Duration::from_secs(2);
    while !run.0.worker_finished_fixture() && Instant::now() < limit {
        std::thread::yield_now();
    }
    assert!(
        run.0.worker_finished_fixture(),
        "actual worker did not stop within fixture bound"
    );
    assert!(run.0.worker_snapshot_fixture().retains_worker);
    assert!(!run.0.worker_snapshot_fixture().operation_pending);
    // A stopped owner may reject polling or route to retirement; neither is a lost result.
    let _ = run.0.poll_owner_fixture(start + Duration::from_secs(126));
    assert_eq!(run.0.outcome_fixture(), "pending");
    assert!(
        run.0.retire_fixture().unwrap(),
        "actual stopped worker must join"
    );
}

#[test]
fn panicked_worker_join_cannot_be_reported_successful_on_later_retire() {
    let fixture = Fixture::new();
    let profile = fixture.owner();
    let p = plan("full120s-code-active120");
    let mut transport = MeasurementTransport::synthetic(profile, p.clone(), binding(&p)).unwrap();
    fixture.source("armed", CAPTURE_ARMED.as_bytes());
    transport
        .fault_next_fixture(continuation_measurement_transport::FixtureWorkerFault::PanicAfterSend);
    let now = Instant::now();
    transport
        .try_read(Slot::Armed, now, now + Duration::from_secs(2))
        .unwrap();
    // This is the real completion from the held-profile worker; the worker panics afterwards.
    transport
        .settle_fixture(now, Duration::from_secs(2))
        .unwrap();
    assert!(!transport.snapshot().operation_pending);
    transport.stop();
    let limit = Instant::now() + Duration::from_secs(2);
    while !transport.worker_finished_fixture() && Instant::now() < limit {
        std::thread::yield_now();
    }
    assert!(
        transport.worker_finished_fixture(),
        "worker did not finish within fixture bound"
    );
    assert!(
        transport.retire().is_err(),
        "the actual worker panic must be reported"
    );
    assert!(
        transport.retire().is_err(),
        "a failed join must never become successful on retry"
    );
}

#[test]
fn owner_retire_reports_real_post_completion_panic_and_retains_profile_lease() {
    use std::sync::mpsc::sync_channel;
    struct Release(Option<std::sync::mpsc::SyncSender<()>>);
    impl Drop for Release {
        fn drop(&mut self) {
            if let Some(tx) = self.0.take() {
                let _ = tx.try_send(());
            }
        }
    }
    let (fixture, mut run, origin) = owner_fixture();
    fixture.source("armed", CAPTURE_ARMED.as_bytes());
    let (entered_tx, entered_rx) = sync_channel(1);
    let (release_tx, release_rx) = sync_channel(1);
    let mut release = Release(Some(release_tx));
    run.0.gate_next_fixture(entered_tx, release_rx);
    run.0.panic_after_send_next_fixture();
    run.0
        .begin_armed_fixture(origin, origin + Duration::from_secs(2))
        .unwrap();
    entered_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    release.0.take().unwrap().try_send(()).unwrap();
    run.0.settle_ended_fixture(origin).unwrap();
    run.0.stop_owner_fixture();
    let deadline = Instant::now() + Duration::from_secs(2);
    while !run.0.worker_finished_fixture() && Instant::now() < deadline {
        std::thread::yield_now();
    }
    assert!(run.0.worker_finished_fixture());
    assert_eq!(run.0.outcome_fixture(), "pending");
    assert!(
        PilotProfile::open(&fixture.root, &fixture.data).is_err(),
        "original owner retains the profile lease"
    );
    assert!(run.0.retire_fixture().is_err());
    assert_eq!(run.0.outcome_fixture(), "unknown");
    assert!(run.0.retire_fixture().is_err());
    assert_eq!(run.0.outcome_fixture(), "unknown");
    assert!(
        PilotProfile::open(&fixture.root, &fixture.data).is_err(),
        "failed join cannot release the original profile owner"
    );
}
#[test]
fn prior_failed_owner_stays_failed_after_real_worker_panic_and_failed_join() {
    use std::sync::mpsc::sync_channel;
    struct Release(Option<std::sync::mpsc::SyncSender<()>>);
    impl Drop for Release {
        fn drop(&mut self) {
            if let Some(tx) = self.0.take() {
                let _ = tx.try_send(());
            }
        }
    }
    let (fixture, mut run, origin) = owner_fixture();
    fixture.source("armed", CAPTURE_ARMED.as_bytes());
    let (entered_tx, entered_rx) = sync_channel(1);
    let (release_tx, release_rx) = sync_channel(1);
    let mut release = Release(Some(release_tx));
    run.0.gate_next_fixture(entered_tx, release_rx);
    run.0.panic_after_send_next_fixture();
    run.0
        .begin_armed_fixture(origin, origin + Duration::from_secs(2))
        .unwrap();
    entered_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    assert!(run
        .0
        .begin_armed_fixture(origin, origin + Duration::from_secs(2))
        .is_err());
    assert!(run.0.sync_source_fixture().is_err());
    assert_eq!(run.0.outcome_fixture(), "failed");
    release.0.take().unwrap().try_send(()).unwrap();
    run.0.settle_ended_fixture(origin).unwrap();
    run.0.stop_owner_fixture();
    let deadline = Instant::now() + Duration::from_secs(2);
    while !run.0.worker_finished_fixture() && Instant::now() < deadline {
        std::thread::yield_now();
    }
    assert!(run.0.worker_finished_fixture());
    assert!(run.0.retire_fixture().is_err());
    assert!(run.0.retire_fixture().is_err());
    assert_eq!(run.0.outcome_fixture(), "failed");
    assert!(PilotProfile::open(&fixture.root, &fixture.data).is_err());
}

// Root-supervised capture only. Clocks, input facts, identities and drain are synthetic.
#[test]
#[ignore = "requires independently supervised coordinator and disposable capture directory"]
fn actual_coordinator_consumes_same_owner_end_and_returns_terminal_chain() {
    use std::io::{Read, Write};
    use std::path::Path;
    fn wait_for(path: &Path, deadline: Instant) {
        while !path.exists() {
            assert!(
                Instant::now() < deadline,
                "capture handshake timed out: {}",
                path.display()
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    fn bounded(path: &Path, limit: u64) -> Vec<u8> {
        let file = fs::File::open(path).unwrap();
        let metadata = file.metadata().unwrap();
        assert!(
            metadata.is_file() && metadata.len() <= limit,
            "capture file bound"
        );
        let mut bytes = Vec::new();
        file.take(limit + 1).read_to_end(&mut bytes).unwrap();
        assert!(
            bytes.len() as u64 <= limit,
            "capture file grew beyond bound"
        );
        bytes
    }
    fn exclusive(path: &Path, bytes: &[u8]) {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .unwrap();
        file.write_all(bytes).unwrap();
        file.sync_all().unwrap();
    }
    let deadline = Instant::now() + Duration::from_secs(175);
    let supplied = PathBuf::from(
        std::env::var_os("MUSEBENCH_OWNER_CAPTURE_DIR").expect("capture directory required"),
    );
    let expected=PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..").join(".superpowers/sdd/2026-11-06-rust-work-surfaces/native-measurement-owner-end-capture/harness-v4/output");
    assert_eq!(
        fs::canonicalize(&supplied).unwrap(),
        fs::canonicalize(&expected).unwrap(),
        "fixed disposable capture location"
    );
    let control = supplied.join("control");
    let transcript = supplied.join("transcript");
    let setup_file = control.join("setup.json");
    wait_for(&setup_file, deadline);
    let setup: Value = serde_json::from_slice(&bounded(&setup_file, 16384)).unwrap();
    let object = setup.as_object().unwrap();
    assert_eq!(object.len(), 3);
    assert!(
        object.contains_key("fixtureRoot")
            && object.contains_key("dataDir")
            && object.contains_key("binding")
    );
    let root = fs::canonicalize(setup["fixtureRoot"].as_str().unwrap()).unwrap();
    let data = fs::canonicalize(setup["dataDir"].as_str().unwrap()).unwrap();
    assert!(root.starts_with(fs::canonicalize(&supplied).unwrap()));
    assert_eq!(
        data,
        fs::canonicalize(root.join("profiles/capture")).unwrap()
    );
    let fixture = Fixture {
        phase: data.join("continuation-phase-v3"),
        root,
        data,
    };
    let profile = fixture.owner();
    let p = plan("full120s-code-active120");
    let vectors: Value = serde_json::from_str(include_str!(
        "../fixtures/continuation_measurement_contract2.json"
    ))
    .unwrap();
    let canonical = vectors["runs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == "full120s-code-active120")
        .unwrap()["canonicalPlan"]
        .as_str()
        .unwrap();
    let plan_file = bounded(&fixture.root.join("phase-plan.json"), 16384);
    assert_eq!(
        plan_file,
        [canonical.as_bytes(), b"\n"].concat(),
        "exact source plan bytes"
    );
    assert_eq!(
        hash(canonical.as_bytes()),
        p.plan_sha256(),
        "native canonical plan binding"
    );
    let mut b = binding(&p);
    b.source_pid = setup["binding"]["sourcePid"].as_u64().unwrap();
    b.plan_file_sha256 = hash(&plan_file);
    assert_eq!(
        setup["binding"],
        serde_json::to_value(&b).unwrap(),
        "synthetic binding must match actual coordinator capture"
    );
    let transport = MeasurementTransport::synthetic(profile.clone(), p.clone(), b).unwrap();
    let ledger = MeasurementLedger::new(
        p,
        PhaseOwner {
            id: "synthetic-app".into(),
            generation: "synthetic-app-generation".into(),
            phase_id: "synthetic-phase".into(),
        },
        0,
    )
    .unwrap();
    let origin = Instant::now();
    let mut run = RetainedFixture(MeasurementRunOwner::new_fixture(
        profile, transport, ledger, origin,
    ));
    run.0.admit_ready_fixture(origin).unwrap(); // Synthetic fact; not OS input proof.
    run.0
        .read_armed_fixture(origin, origin + Duration::from_secs(2))
        .unwrap();
    run.0
        .publish_generated_ready_fixture(origin, origin + Duration::from_secs(2))
        .unwrap();
    wait_for(&fixture.phase.join("active.json.ready"), deadline);
    let start = origin + Duration::from_secs(1);
    run.0
        .read_active_fixture(start, start + Duration::from_secs(2))
        .unwrap();
    run.0
        .start_active_fixture(start, start + Duration::from_secs(2))
        .unwrap();
    run.0.settle_started_fixture(start).unwrap();
    let start_receipt = run.0.phase_start_receipt_fixture().unwrap().to_vec();
    let started = bounded(&fixture.phase.join("ui-started.json"), 16384);
    let started_json: Value = serde_json::from_slice(&started).unwrap();
    assert_eq!(
        started_json["payload"]["phaseStartReceiptSha256"],
        hash(&start_receipt)
    );
    assert_eq!(
        started_json["sourceReceiptSha256"],
        run.0.admitted_active_hash().unwrap()
    );
    let mut driver = EndDriver {
        plan: plan("full120s-code-active120"),
        ledger: run.0.ledger_mut_fixture(),
        sequence: 2,
        origin: 1000,
        next_bucket: 0,
        layout: 0,
        revisions: BTreeMap::new(),
    };
    driver.all();
    assert_eq!(driver.ledger.snapshot().actions_completed, 24);
    assert_eq!(driver.ledger.snapshot().buckets_completed, 12);
    wait_for(&control.join("end-admissible"), deadline);
    let end = start + Duration::from_secs(120);
    assert!(run
        .0
        .finish_phase_fixture(end, start + Duration::from_secs(125))
        .unwrap());
    run.0.settle_ended_fixture(end).unwrap();
    let end_receipt = run.0.phase_end_receipt_fixture().unwrap().to_vec();
    let end_receipt_json: Value = serde_json::from_slice(&end_receipt).unwrap();
    assert_eq!(end_receipt_json[13], hash(&start_receipt));
    let ended = bounded(&fixture.phase.join("ui-ended.json"), 16384);
    let ended_json: Value = serde_json::from_slice(&ended).unwrap();
    assert_eq!(
        ended_json["payload"]["phaseEndReceiptSha256"],
        hash(&end_receipt)
    );
    wait_for(&control.join("source-done"), deadline);
    assert_eq!(ended, bounded(&transcript.join("ui-ended.json"), 16384));
    assert_eq!(started, bounded(&transcript.join("ui-started.json"), 16384));
    assert_eq!(
        ended_json["sourceReceiptSha256"],
        run.0.admitted_active_hash().unwrap()
    );
    let read_time = end + Duration::from_millis(1);
    let read_deadline = read_time + Duration::from_secs(2);
    for i in 0..12 {
        run.0
            .read_slot_fixture(Slot::Checkpoint(i), read_time, read_deadline)
            .unwrap();
    }
    run.0
        .read_slot_fixture(Slot::Guard, read_time, read_deadline)
        .unwrap();
    run.0
        .read_slot_fixture(Slot::Terminal, read_time, read_deadline)
        .unwrap();
    run.0.sync_source_fixture().unwrap();
    let terminal = bounded(&transcript.join("terminal.json"), 16384);
    let terminal_json: Value = serde_json::from_slice(&terminal).unwrap();
    assert_eq!(terminal_json["payload"]["endedRequestSha256"], hash(&ended));
    assert_eq!(
        run.0.source_terminal_fixture().as_deref(),
        Some(hash(&terminal).as_str())
    );
    run.0
        .read_slot_fixture(Slot::SourceClosed, read_time, read_deadline)
        .unwrap();
    run.0.sync_source_fixture().unwrap();
    let closed = bounded(&transcript.join("source-closed.json"), 16384);
    assert_eq!(
        run.0.source_closed_fixture().as_deref(),
        Some(hash(&closed).as_str())
    );
    assert_eq!(
        run.0.source_terminal_fixture().as_deref(),
        Some(hash(&terminal).as_str())
    );
    assert!(run.0.overall_pending_fixture());
    exclusive(&transcript.join("owner-start-receipt.json"), &start_receipt);
    exclusive(&transcript.join("owner-end-receipt.json"), &end_receipt);
    run.0.stop_owner_fixture();
    loop {
        match run.0.retire_fixture() {
            Ok(true) => break,
            Ok(false) => {}
            Err(error) => panic!("worker join failed: {error}"),
        }
        assert!(Instant::now() < deadline, "worker retirement timed out");
        std::thread::yield_now();
    }
    assert_eq!(run.0.outcome_fixture(), "pending");
    let summary = json!({"label":"synthetic same-owner source capture; not runtime acceptance", "startReceiptSha256":hash(&start_receipt), "endReceiptSha256":hash(&end_receipt), "endedSha256":hash(&ended), "terminalSha256":hash(&terminal), "workerJoined":true, "outcome":"pending"});
    exclusive(
        &transcript.join("owner-summary.json"),
        &serde_json::to_vec(&summary).unwrap(),
    );
    exclusive(&control.join("owner-joined"), b"");
}

// Controlled readiness only. This tests the actual run owner and mixed ledger;
// it does not claim a native startup input, source collector or host close.
fn prepared_local_owner_fixture() -> (Fixture, MeasurementRunOwner, Instant) {
    let f = Fixture::new();
    let profile = f.owner();
    let p = plan("full120s-mixed-edit-personal120");
    let ledger = MeasurementLedger::new(
        p,
        PhaseOwner {
            id: "synthetic-app".into(),
            generation: "synthetic-app-generation".into(),
            phase_id: "synthetic-phase".into(),
        },
        0,
    )
    .unwrap();
    let origin = Instant::now();
    let owner = MeasurementRunOwner::new_prepared_local_fixture(profile, ledger, origin)
        .expect("PreparedLocal owner must not require guarded Code transport");
    (f, owner, origin)
}
#[test]
fn prepared_local_startup_route_failure_is_sticky_and_never_rearms() {
    let (_f, mut owner, origin) = prepared_local_owner_fixture();
    assert!(owner.measurement_mixed_startup_configuration(origin).is_ok());
    owner.measurement_mixed_startup_failed();
    assert_eq!(owner.outcome_fixture(), "unknown");
    assert!(owner.measurement_mixed_startup_configuration(origin).is_err());
    assert!(owner.check_startup(origin).is_err());
    owner.measurement_mixed_startup_failed();
    assert_eq!(owner.outcome_fixture(), "unknown");
}
#[test]
fn prepared_local_owner_uses_original_startup_deadline_without_guarded_source() {
    let (_f, mut owner, origin) = prepared_local_owner_fixture();
    assert!(owner
        .check_startup(origin + Duration::from_millis(59_999))
        .is_ok());
    assert!(owner
        .check_startup(origin + Duration::from_millis(60_001))
        .is_err());
    assert!(
        owner.admitted_active_hash().is_none(),
        "local phase cannot gain Code source authority"
    );
}
#[test]
fn prepared_local_start_uses_same_ledger_without_guarded_active_receipt() {
    let (_f, mut owner, origin) = prepared_local_owner_fixture();
    owner
        .admit_ready_fixture(origin + Duration::from_millis(1))
        .unwrap(); // explicitly controlled readiness
    let before = owner.ledger_snapshot_fixture().event_count;
    owner
        .start_prepared_local_fixture(origin + Duration::from_millis(2))
        .expect("prepared local start");
    assert_eq!(owner.ledger_snapshot_fixture().event_count, before + 1);
    assert!(
        owner.phase_start_receipt_fixture().is_none(),
        "PreparedLocal is not a guarded Code receipt"
    );
    assert!(
        owner
            .start_prepared_local_fixture(origin + Duration::from_millis(3))
            .is_err(),
        "phase origin is one-use"
    );
}
#[test]
fn prepared_local_close_fences_actions_without_guarded_source_worker() {
    let (_f, mut owner, origin) = prepared_local_owner_fixture();
    owner.fence_actions_for_close();
    assert!(owner.action_fenced_fixture());
    assert!(
        owner
            .retire_after_source_drain(origin + Duration::from_millis(1))
            .unwrap(),
        "local branch owns no source worker to drain"
    );
}

// These controlled ledger counters isolate owner finish timing and replay;
// they do not establish action, activity, input, or runtime evidence.
fn prepared_local_started_fixture() -> (Fixture, MeasurementRunOwner, Instant) {
    let (f, mut owner, origin) = prepared_local_owner_fixture();
    owner
        .admit_ready_fixture(origin + Duration::from_millis(1))
        .unwrap();
    owner
        .start_prepared_local_fixture(origin + Duration::from_millis(2))
        .unwrap();
    owner.ledger_mut_fixture().test_seed_local_finish();
    (f, owner, origin)
}
#[test]
fn mixed_finish_uses_original_owner_deadline_and_cannot_replay() {
    let (_f, mut owner, origin) = prepared_local_started_fixture();
    assert!(!owner.measurement_mixed_finish(origin + Duration::from_millis(120_001)).unwrap());
    assert!(owner.measurement_mixed_finish(origin + Duration::from_millis(120_002)).unwrap());
    assert!(owner.measurement_mixed_finish(origin + Duration::from_millis(120_003)).is_err());
    let (_f2, mut late, origin2) = prepared_local_started_fixture();
    assert!(late.measurement_mixed_finish(origin2 + Duration::from_millis(125_003)).is_err());
    assert_eq!(late.outcome_fixture(), "unknown");
}
#[test]
fn mixed_consumer_identity_failure_fences_active_owner() {
    let (_f, mut owner, origin) = prepared_local_started_fixture();
    owner.measurement_consumer_failed("mixed consumer identity or lifecycle failed");
    assert_eq!(owner.outcome_fixture(), "unknown");
    assert!(owner.measurement_mixed_finish(origin + Duration::from_millis(120_002)).is_err());
}
#[test]
fn prepared_local_finish_is_one_use_without_guarded_receipt() {
    let (_f, mut owner, origin) = prepared_local_started_fixture();
    let end = origin + Duration::from_millis(120_002);
    let deadline = origin + Duration::from_millis(125_002);
    assert!(owner.finish_phase_fixture(end, deadline).unwrap());
    assert!(
        owner.phase_end_receipt_fixture().is_none(),
        "local finish creates no guarded receipt"
    );
    assert!(
        owner.finish_phase_fixture(end, deadline).is_err(),
        "local completion cannot replay"
    );
    assert!(
        owner.retire_after_source_drain(end).unwrap(),
        "local source retirement is separate from host closure"
    );
}
#[test]
fn prepared_local_finish_uses_owner_original_end_deadline() {
    let (_f, mut owner, origin) = prepared_local_started_fixture();
    let late = origin + Duration::from_millis(125_003);
    assert!(owner
        .finish_phase_fixture(late, origin + Duration::from_millis(130_000))
        .is_err());
    assert_eq!(
        owner.outcome_fixture(),
        "unknown",
        "missing the original owner deadline is not a source success"
    );
    assert!(
        owner.retire_after_source_drain(late).is_err(),
        "unknown owner remains retained"
    );
}
#[test]
fn prepared_local_clock_rollback_fences_without_source_or_replay() {
    let (_f, mut owner, origin) = prepared_local_started_fixture();
    assert!(owner
        .poll_owner_fixture(origin + Duration::from_millis(3))
        .is_ok());
    assert!(owner
        .poll_owner_fixture(origin + Duration::from_millis(2))
        .is_err());
    assert_eq!(owner.outcome_fixture(), "unknown");
    assert!(owner
        .retire_after_source_drain(origin + Duration::from_millis(4))
        .is_err());
}
#[test]
fn prepared_local_close_before_origin_fences_future_start() {
    let (_f, mut owner, origin) = prepared_local_owner_fixture();
    owner
        .admit_ready_fixture(origin + Duration::from_millis(1))
        .unwrap();
    owner.fence_actions_for_close();
    assert!(owner
        .start_prepared_local_fixture(origin + Duration::from_millis(2))
        .is_err());
    assert!(owner.phase_start_receipt_fixture().is_none());
}

#[test]
fn prepared_local_failed_start_fences_owner_and_retains_failure() {
    let (_f, mut owner, origin) = prepared_local_owner_fixture();
    assert!(
        owner
            .start_prepared_local_fixture(origin + Duration::from_millis(1))
            .is_err(),
        "readiness is required"
    );
    assert_eq!(
        owner.outcome_fixture(),
        "failed",
        "rejected ledger start fences owner"
    );
    assert!(owner
        .retire_after_source_drain(origin + Duration::from_millis(2))
        .is_err());
}
#[test]
fn prepared_local_close_before_finish_cannot_admit_completion() {
    let (_f, mut owner, origin) = prepared_local_started_fixture();
    owner.fence_actions_for_close();
    let end = origin + Duration::from_millis(120_002);
    assert!(
        owner
            .finish_phase_fixture(end, origin + Duration::from_millis(125_002))
            .is_err(),
        "close fencing prevents later finish"
    );
    assert!(owner.phase_end_receipt_fixture().is_none());
}
#[test]
fn prepared_local_constructor_rejects_guarded_profile() {
    let f = Fixture::new();
    let profile = f.owner();
    let p = plan("full120s-code-active120");
    let ledger = MeasurementLedger::new(
        p,
        PhaseOwner {
            id: "synthetic-app".into(),
            generation: "synthetic-app-generation".into(),
            phase_id: "synthetic-phase".into(),
        },
        0,
    )
    .unwrap();
    assert!(
        MeasurementRunOwner::new_prepared_local_fixture(profile, ledger, Instant::now()).is_none(),
        "guarded Code cannot become PreparedLocal"
    );
}

// Controlled prephase and supplied clock; verifies one owner/ledger and fixed
// window only, not real source, native input or presentation.
#[test]
fn mixed_owner_lends_its_actual_ledger_at_the_original_clock_and_stops_at_end() {
    let (_f, mut owner, origin) = prepared_local_owner_fixture();
    owner.admit_ready_fixture(origin + Duration::from_millis(1)).unwrap();
    owner.start_prepared_local_fixture(origin + Duration::from_millis(2)).unwrap();
    let binding = owner.ledger_mut_fixture().binding();
    let seen = owner.with_mixed_active(origin + Duration::from_millis(2), |now, ledger| {
        assert_eq!(now, 2); assert_eq!(ledger.binding(), binding);
        let action = ledger.due_action(now).map_err(|e| e.to_string())?.expect("first canonical action is due");
        Ok(action.id)
    }).expect("actual active ledger route").expect("within original window");
    assert!(!seen.is_empty());
    let mut called = false;
    assert!(owner.with_mixed_active(origin + Duration::from_millis(120_002), |_, _| { called = true; Ok(()) }).unwrap().is_none());
    assert!(!called, "elapsed window cannot call an action consumer");
}
#[test]
fn mixed_owner_never_lends_before_origin_or_after_close() {
    let (_f, mut owner, origin) = prepared_local_owner_fixture();
    let mut called = false;
    assert!(owner.with_mixed_active(origin, |_, _| { called = true; Ok(()) }).is_err());
    assert!(!called);
    owner.fence_actions_for_close();
    assert!(owner.with_mixed_active(origin, |_, _| { called = true; Ok(()) }).is_err());
    assert!(!called);
}
#[test]
fn mixed_owner_rejects_clock_rollback_without_calling_consumer() {
    let (_f, mut owner, origin) = prepared_local_owner_fixture();
    owner.admit_ready_fixture(origin + Duration::from_millis(1)).unwrap();
    owner.start_prepared_local_fixture(origin + Duration::from_millis(2)).unwrap();
    assert!(owner.with_mixed_active(origin + Duration::from_millis(3), |_, _| Ok(())).unwrap().is_some());
    let mut called = false;
    assert!(owner.with_mixed_active(origin + Duration::from_millis(2), |_, _| { called = true; Ok(()) }).is_err());
    assert!(!called); assert_eq!(owner.outcome_fixture(), "unknown");
}

// Controlled profile receipt; this does not establish real source preparation.
#[test]
fn mixed_prepared_target_requires_exact_hashed_owned_receipt_and_store() {
    use continuation_measurement_runtime::measurement_verify_prepared_target;
    let f = Fixture::new();
    fs::create_dir(f.data.join("work")).unwrap();
    fs::write(f.data.join("work/manifest.json"), b"actual-fixture-store").unwrap();
    let profile = f.owner();
    let receipt_path = f.data.join("continuation-preparation.json");
    let receipt = json!({"schemaVersion":1,"scope":"source-backed-prelaunch-not-runtime-evidence","profile":profile.data_dir.to_string_lossy(),"closed":true,"ownerReceipts":[{"name":"work","status":"closed"},{"name":"controller","status":"closed"}],"observed":{"library":{"count":200},"editorTarget":{"itemId":"20261106-0000-4000-8000-000000000000","kind":"design","revision":0,"documentSha256":"a".repeat(64)}},"files":[{"relative":"work/manifest.json","bytes":20,"sha256":hash(b"actual-fixture-store")}]});
    let bytes = serde_json::to_vec(&receipt).unwrap(); fs::write(&receipt_path, &bytes).unwrap();
    let target = measurement_verify_prepared_target(&profile, &hash(&bytes)).expect("actual owned receipt and store");
    assert_eq!(target.item_id, "20261106-0000-4000-8000-000000000000");
    assert_eq!(target.kind, "design"); assert_eq!(target.revision, 0); assert_eq!(target.document_sha256, "a".repeat(64));
    assert!(measurement_verify_prepared_target(&profile, &"f".repeat(64)).is_err(), "wrong preparation hash");
    for (key, value) in [("itemId", json!("20261106-0000-4000-8000-000000000001")), ("kind", json!("image")), ("revision", json!(1)), ("documentSha256", json!("invalid"))] {
        let mut changed = receipt.clone(); changed["observed"]["editorTarget"][key] = value;
        let changed = serde_json::to_vec(&changed).unwrap(); fs::write(&receipt_path, &changed).unwrap();
        assert!(measurement_verify_prepared_target(&profile, &hash(&changed)).is_err(), "wrong {key}");
    }
    fs::write(&receipt_path, &bytes).unwrap();
    fs::write(f.data.join("work/manifest.json"), b"changed-store").unwrap();
    assert!(measurement_verify_prepared_target(&profile, &hash(&bytes)).is_err(), "changed actual store");
}
// Controlled owned profile/receipt fixture. This exercises production owner
// construction and binding, not a live source-preparation run.
fn prepared_owner_binding_fixture() -> (Fixture, Arc<PilotProfile>, Vec<u8>, String) {
    let fixture = Fixture::new();
    fs::create_dir(fixture.data.join("work")).unwrap();
    let store = b"actual-fixture-store";
    fs::write(fixture.data.join("work/manifest.json"), store).unwrap();
    let profile = fixture.owner();
    let receipt = json!({"schemaVersion":1,"scope":"source-backed-prelaunch-not-runtime-evidence","profile":profile.data_dir.to_string_lossy(),"closed":true,
        "ownerReceipts":[{"name":"work","status":"closed"},{"name":"controller","status":"closed"}],
        "observed":{"library":{"count":200},"editorTarget":{"itemId":"20261106-0000-4000-8000-000000000000","kind":"design","revision":0,"documentSha256":"a".repeat(64)}},
        "files":[{"relative":"work/manifest.json","bytes":store.len(),"sha256":hash(store)}]});
    let bytes = serde_json::to_vec(&receipt).unwrap();
    fs::write(fixture.data.join("continuation-preparation.json"), &bytes).unwrap();
    let preparation = hash(&bytes);
    (fixture, profile, bytes, preparation)
}
fn owner_plan_with_preparation(preparation: &str) -> ValidatedMeasurementPlan {
    let values: Value = serde_json::from_str(include_str!("../fixtures/continuation_measurement_contract2.json")).unwrap();
    let text = values["runs"].as_array().unwrap().iter().find(|v| v["id"] == "full120s-mixed-edit-personal120").unwrap()["canonicalPlan"].as_str().unwrap();
    assert_eq!(text.matches(&"d".repeat(64)).count(), 1);
    let text = text.replace(&"d".repeat(64), preparation);
    let trust = TrustedMeasurementBinding { session_id: "20261109-0000-4000-8000-000000000001".into(), target: "native".into(),
        source_sha256: "a".repeat(64), artifact_sha256: "b".repeat(64), corpus_sha256: "c".repeat(64),
        preparation_sha256: preparation.into(), plan_sha256: hash(text.as_bytes()) };
    ValidatedMeasurementPlan::parse(text.as_bytes(), &trust).unwrap()
}
fn prepared_owner_ledger(preparation: &str) -> MeasurementLedger {
    MeasurementLedger::new(owner_plan_with_preparation(preparation), PhaseOwner { id: "prepared-owner".into(), generation: "prepared-generation".into(), phase_id: "prepared-phase".into() }, 0).unwrap()
}
#[test]
fn verified_local_owner_retains_target_from_its_own_plan_bound_receipt() {
    let (_f, profile, _bytes, preparation) = prepared_owner_binding_fixture();
    let ledger = prepared_owner_ledger(&preparation);
    let owner = MeasurementRunOwner::new_prepared_local_verified(profile, ledger, Instant::now()).expect("actual owned fixture receipt must bind the production local owner");
    let target = owner.prepared_editor_target().expect("same owner retains verified target");
    assert_eq!(target.item_id, "20261106-0000-4000-8000-000000000000"); assert_eq!(target.kind, "design");
    assert_eq!(target.revision, 0); assert_eq!(target.document_sha256, "a".repeat(64));
    assert!(owner.measurement_mixed_attachable());
}
#[test]
fn verified_local_owner_rejects_plan_binding_or_receipt_change() {
    let (fixture, profile, bytes, preparation) = prepared_owner_binding_fixture();
    assert!(MeasurementRunOwner::new_prepared_local_verified(profile.clone(), prepared_owner_ledger(&"f".repeat(64)), Instant::now()).is_err(), "a different plan-bound receipt hash is denied");
    let mut changed: Value = serde_json::from_slice(&bytes).unwrap();
    changed["observed"]["editorTarget"]["documentSha256"] = json!("b".repeat(64));
    fs::write(fixture.data.join("continuation-preparation.json"), serde_json::to_vec(&changed).unwrap()).unwrap();
    assert!(MeasurementRunOwner::new_prepared_local_verified(profile, prepared_owner_ledger(&preparation), Instant::now()).is_err(), "modified receipt bytes cannot satisfy original plan");
}
#[test]
fn verified_local_owner_rejects_changed_owned_store() {
    let (fixture, profile, _bytes, preparation) = prepared_owner_binding_fixture();
    fs::write(fixture.data.join("work/manifest.json"), b"different-owned-store").unwrap();
    assert!(MeasurementRunOwner::new_prepared_local_verified(profile, prepared_owner_ledger(&preparation), Instant::now()).is_err(), "actual owned store must match receipt");
}
#[test]
fn fixture_local_owner_bypass_is_explicitly_test_only_and_has_no_verified_target() {
    let fixture = Fixture::new(); let profile = fixture.owner();
    let owner = MeasurementRunOwner::new_prepared_local_fixture(profile, prepared_owner_ledger(&"d".repeat(64)), Instant::now()).expect("controlled test-only bypass");
    assert!(owner.prepared_editor_target().is_none(), "fixture bypass must never fabricate verified target");
}

// A real Work nextRevision-shaped orphan is not in the frozen receipt. Adding it
// can alter later save behavior even when every listed file remains unchanged.
#[test]
fn verified_prepared_target_rejects_unlisted_work_snapshot_orphan() {
    use continuation_measurement_runtime::measurement_verify_prepared_target;
    let (fixture, profile, _bytes, preparation) = prepared_owner_binding_fixture();
    let item = "20261106-0000-4000-8000-000000000000";
    let snapshots = fixture.data.join("work/documents").join(hash(item.as_bytes())).join("snapshots");
    fs::create_dir_all(&snapshots).unwrap();
    fs::write(snapshots.join(format!("r7-{}.json", "a".repeat(64))), b"unlisted-orphan").unwrap();
    assert!(measurement_verify_prepared_target(&profile, &preparation).is_err(),
        "an unlisted snapshot can affect Work nextRevision and must invalidate preparation");
}

#[test]
fn mixed_editor_preparation_comes_from_same_verified_owner_and_original_deadline() {
    let (_f, profile, _bytes, preparation) = prepared_owner_binding_fixture();
    let expected = prepared_owner_ledger(&preparation).binding();
    let now = Instant::now();
    let mut owner = MeasurementRunOwner::new_prepared_local_verified(profile, prepared_owner_ledger(&preparation), now).unwrap();
    let (action, phase, target) = owner.measurement_mixed_editor_preparation(Instant::now()).expect("same owner provides canonical prepared editor route");
    assert_eq!(phase, expected);
    assert_eq!(action.operation, continuation_measurement_contract::MeasurementOperation::EditorOpen);
    assert_eq!(target, owner.prepared_editor_target().unwrap().clone());
    assert!(owner.measurement_mixed_editor_preparation(now + Duration::from_secs(61)).is_err());
}

#[cfg(windows)]
#[test]
fn prepared_source_owner_consumes_fixed_plan_and_captures_current_process(){
 use continuation_measurement_ledger::{MeasurementLedger,PhaseOwner};
 use measurement_source_owner::PreparedSourceOwner;
 use measurement_source_plan::SourcePlanAdmission;
 let values:Value=serde_json::from_str(include_str!("../fixtures/continuation_measurement_contract2.json")).unwrap();
 let canonical=values["runs"].as_array().unwrap().iter().find(|v|v["id"]=="full120s-code-active120").unwrap()["canonicalPlan"].as_str().unwrap();
 let fixture=Fixture::new();eprintln!("Retained prepared source fixture: {}",fixture.root.display());
 let mut raw=canonical.as_bytes().to_vec();raw.push(b'\n');fs::write(fixture.root.join("continuation-measurement-plan-v3.json"),&raw).unwrap();
 let trusted=TrustedMeasurementBinding{session_id:"20261109-0000-4000-8000-000000000001".into(),target:"native".into(),source_sha256:"a".repeat(64),artifact_sha256:"b".repeat(64),corpus_sha256:"c".repeat(64),preparation_sha256:"d".repeat(64),plan_sha256:hash(canonical.as_bytes())};
 let profile=fixture.owner();let plan=SourcePlanAdmission::capture(profile.clone(),canonical.as_bytes(),&trusted).unwrap();
 assert_eq!(plan.canonical_bytes(),canonical.as_bytes());assert_eq!(plan.raw_bytes(),raw);assert!(Arc::ptr_eq(plan.profile(),&profile));
 let ledger=MeasurementLedger::new(ValidatedMeasurementPlan::parse(canonical.as_bytes(),&trusted).unwrap(),PhaseOwner{id:"fixture-owner".into(),generation:"fixture-generation".into(),phase_id:"fixture-phase".into()},0).unwrap();
 let started=Instant::now();let mut owner=PreparedSourceOwner::prepare(plan,ledger,started).unwrap();assert_eq!(owner.started(),started);assert_eq!(owner.application_pid(),std::process::id());assert_eq!(owner.application_created_at().len(),24);owner.revalidate().unwrap();
 let bytes=owner.take_bootstrap().unwrap();let dto:Value=serde_json::from_slice(&bytes).unwrap();assert_eq!(dto["applicationOwner"]["pid"],std::process::id());assert_eq!(dto["applicationOwner"]["id"],"fixture-owner");assert_eq!(dto["phaseId"],"fixture-phase");assert_eq!(dto["planSha256"],hash(&raw));assert!(owner.take_bootstrap().is_err());
 // Controlled H3 values test the handoff only; they are not a live exchange.
 let (_, phase)=owner.guarded_binding(&profile,"fixture-source","fixture-generation",123,&hash(&raw),"fixture-phase").unwrap();
 assert_eq!(phase.plan_file_sha256,hash(&raw));assert_eq!(phase.app_pid,std::process::id() as u64);assert_eq!(phase.source_pid,123);
 let transferred=owner.take_run_ledger().unwrap();assert_eq!(transferred.binding().owner.id,"fixture-owner");
 assert!(owner.take_run_ledger().is_err(),"same ledger cannot be transferred twice");
 drop(profile);assert!(PilotProfile::open(&fixture.root,&fixture.data).is_err(),"same profile remains held");
}

#[cfg(windows)]
#[test]
fn prepared_source_owner_fences_if_deadline_expires_during_encoding(){
 use continuation_measurement_ledger::{MeasurementLedger,PhaseOwner};
 use measurement_source_owner::PreparedSourceOwner;
 use measurement_source_plan::SourcePlanAdmission;
 let values:Value=serde_json::from_str(include_str!("../fixtures/continuation_measurement_contract2.json")).unwrap();
 let canonical=values["runs"].as_array().unwrap().iter().find(|v|v["id"]=="full120s-code-active120").unwrap()["canonicalPlan"].as_str().unwrap();
 let fixture=Fixture::new();eprintln!("Retained source deadline fixture: {}",fixture.root.display());
 fs::write(fixture.root.join("continuation-measurement-plan-v3.json"),canonical).unwrap();
 let trusted=TrustedMeasurementBinding{session_id:"20261109-0000-4000-8000-000000000001".into(),target:"native".into(),source_sha256:"a".repeat(64),artifact_sha256:"b".repeat(64),corpus_sha256:"c".repeat(64),preparation_sha256:"d".repeat(64),plan_sha256:hash(canonical.as_bytes())};
 let profile=fixture.owner();let plan=SourcePlanAdmission::capture(profile.clone(),canonical.as_bytes(),&trusted).unwrap();
 let ledger=MeasurementLedger::new(ValidatedMeasurementPlan::parse(canonical.as_bytes(),&trusted).unwrap(),PhaseOwner{id:"fixture-owner".into(),generation:"fixture-generation".into(),phase_id:"fixture-phase".into()},0).unwrap();
 let mut owner=PreparedSourceOwner::prepare(plan,ledger,Instant::now()).unwrap();owner.expire_on_encode_fixture();
 assert!(owner.take_bootstrap().is_err(),"expired bootstrap must never be released");
 owner.restore_deadline_fixture();
 assert!(owner.revalidate().is_err(),"expiry remains fenced after clock window is restored");
 assert!(owner.take_bootstrap().is_err(),"late reset cannot return a bootstrap");
 drop(profile);assert!(PilotProfile::open(&fixture.root,&fixture.data).is_err(),"original profile remains held after refusal");
}

#[cfg(windows)]
#[test]
fn prepared_source_owner_fences_if_deadline_expires_during_final_plan_check(){
 use continuation_measurement_ledger::{MeasurementLedger,PhaseOwner};
 use measurement_source_owner::PreparedSourceOwner;
 use measurement_source_plan::SourcePlanAdmission;
 let values:Value=serde_json::from_str(include_str!("../fixtures/continuation_measurement_contract2.json")).unwrap();
 let canonical=values["runs"].as_array().unwrap().iter().find(|v|v["id"]=="full120s-code-active120").unwrap()["canonicalPlan"].as_str().unwrap();
 let fixture=Fixture::new();eprintln!("Retained source deadline fixture: {}",fixture.root.display());
 fs::write(fixture.root.join("continuation-measurement-plan-v3.json"),canonical).unwrap();
 let trusted=TrustedMeasurementBinding{session_id:"20261109-0000-4000-8000-000000000001".into(),target:"native".into(),source_sha256:"a".repeat(64),artifact_sha256:"b".repeat(64),corpus_sha256:"c".repeat(64),preparation_sha256:"d".repeat(64),plan_sha256:hash(canonical.as_bytes())};
 let profile=fixture.owner();let plan=SourcePlanAdmission::capture(profile.clone(),canonical.as_bytes(),&trusted).unwrap();
 let ledger=MeasurementLedger::new(ValidatedMeasurementPlan::parse(canonical.as_bytes(),&trusted).unwrap(),PhaseOwner{id:"fixture-owner".into(),generation:"fixture-generation".into(),phase_id:"fixture-phase".into()},0).unwrap();
 let mut owner=PreparedSourceOwner::prepare(plan,ledger,Instant::now()).unwrap();owner.expire_during_final_plan_fixture();
 assert!(owner.take_bootstrap().is_err(),"bootstrap must not be released after a slow final plan check");
 owner.restore_deadline_fixture();
 assert!(owner.revalidate().is_err(),"expiry remains fenced after clock window is restored");
 assert!(owner.take_bootstrap().is_err(),"late reset cannot return a bootstrap");
 drop(profile);assert!(PilotProfile::open(&fixture.root,&fixture.data).is_err(),"original profile remains held after refusal");
}

// Controlled fixed-slot worker; no process/source admission or native input claim.
#[test]
fn guarded_source_tick_reads_actual_armed_slot_once_on_original_deadline() {
    let (fixture, mut run, origin) = owner_fixture();
    fixture.source("armed", CAPTURE_ARMED.as_bytes());
    let limit = Instant::now() + Duration::from_secs(2);
    loop {
        if run.0.measurement_guarded_source_tick(Instant::now()).expect("owned source tick") { break; }
        assert!(Instant::now() < limit, "ARMED observation stalled");
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(run.0.admitted_armed_hash().as_deref(), Some("37bcb92bab46d89ed3d57f1dcffa7870491283c9672ae60532e11b78e76ef7ba"));
    assert!(!run.0.measurement_guarded_source_tick(Instant::now()).unwrap(), "an admitted ARMED cannot replay");
    assert!(run.0.measurement_guarded_source_tick(origin + Duration::from_secs(60) + Duration::from_nanos(1)).is_err(), "original startup deadline cannot be renewed");
}
// This exercises the typed evidence boundary only; it is not native input proof.
#[test]
fn typed_code_input_evidence_rejects_invalid_timing_and_content_hash() {
    use continuation_measurement_code::{CodeInputEvidence, CodeInputOwner};
    use continuation_measurement_ledger::{MeasurementLedger, OwnerRecord, PhaseOwner, ViewIdentity};
    let make_ledger = || MeasurementLedger::new(plan("full120s-code-active120"), PhaseOwner { id:"owner".into(),generation:"generation".into(),phase_id:"phase".into() },0).unwrap();
    let mut facts=CodeInputEvidence { action_id:"draft".into(), owner:CodeInputOwner { id:"code".into(),generation:"generation".into(),view:ViewIdentity{id:"view".into(),epoch:1},source_id:"source".into(),selection_epoch:1 },baseline_revision:0,input_serial:1,event_serial:1,text_sha256:"a".repeat(64),handler_elapsed_ms:2,update_elapsed_ms:3,layout_epoch:2,visible_bounds:[0.,0.,20.,20.] };
    assert!(make_ledger().prepare_owner_record(OwnerRecord::CodeInput(&facts)).is_ok());
    facts.handler_elapsed_ms=4;
    assert!(make_ledger().prepare_owner_record(OwnerRecord::CodeInput(&facts)).is_err());
    facts.handler_elapsed_ms=2;facts.text_sha256="invalid".into();
    assert!(make_ledger().prepare_owner_record(OwnerRecord::CodeInput(&facts)).is_err());
}
