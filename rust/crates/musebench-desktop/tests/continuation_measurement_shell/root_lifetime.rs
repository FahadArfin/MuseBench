// Actual shell and fixed worker with explicitly synthetic binding. No READY,
// physical input, SourceClosed, host cleanup, or runtime authority is supplied.
use super::*;
use std::time::{Duration, Instant};

fn owner_for_profile(
    profile: &std::sync::Arc<musebench_platform::profile::PilotProfile>,
) -> Rc<RefCell<MeasurementRunOwner>> {
    let plan = plan("full120s-code-active120");
    let transport =
        MeasurementTransport::synthetic(profile.clone(), plan.clone(), binding(&plan)).unwrap();
    let ledger = MeasurementLedger::new(
        plan,
        PhaseOwner {
            id: "synthetic-app".into(),
            generation: "synthetic-app-generation".into(),
            phase_id: "synthetic-phase".into(),
        },
        0,
    )
    .unwrap();
    Rc::new(RefCell::new(MeasurementRunOwner::new_fixture(
        profile.clone(),
        transport,
        ledger,
        Instant::now(),
    )))
}

struct ReleaseOnDrop(Option<std::sync::mpsc::Sender<()>>);
impl Drop for ReleaseOnDrop {
    fn drop(&mut self) {
        if let Some(release) = self.0.take() {
            let _ = release.send(());
        }
    }
}

#[gpui_kit::test]
fn measurement_root_retains_exact_owner_independently_of_shell_reference(cx: &mut TestAppContext) {
    with_shell_measurement_route_fixture(cx, |shell, window, cx, _, _, _, profile, _| {
        shell.route("code", window, cx).unwrap();
        let owner = owner_for_profile(profile);
        let guard = OwnerGuard(owner.clone());
        let mut root = crate::MeasurementRootFixture::default();
        assert!(root.retained().is_none());
        let before = Rc::strong_count(&owner);
        root.retain(owner.clone())
            .expect("root retains the original owner");
        assert_eq!(Rc::strong_count(&owner), before + 1);
        shell
            .measurement_attach_owner_fixture(owner.clone())
            .unwrap();
        assert!(Rc::ptr_eq(&root.retained().unwrap(), &owner));
        assert!(
            root.retain(owner.clone()).is_err(),
            "no owner replacement or rebinding"
        );
        shell.route("work", window, cx).unwrap();
        assert!(
            Rc::ptr_eq(&root.retained().unwrap(), &owner),
            "root retains the same owner after route departure"
        );
        drop(root);
        drop(guard);
    });
}

#[gpui_kit::test]
fn measurement_shell_close_fences_actions_without_stopping_gated_source_worker(
    cx: &mut TestAppContext,
) {
    with_shell_measurement_route_fixture(cx, |shell, window, cx, _, _, _, profile, folder| {
        std::fs::create_dir_all(folder.join("profiles/run/continuation-phase-v3")).unwrap();
        shell.route("code", window, cx).unwrap();
        let owner = owner_for_profile(profile);
        let guard = OwnerGuard(owner.clone());
        shell
            .measurement_attach_owner_fixture(owner.clone())
            .unwrap();
        let (entered_tx, entered_rx) = std::sync::mpsc::sync_channel(1);
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let _release = ReleaseOnDrop(Some(release_tx));
        let now = Instant::now();
        owner.borrow_mut().gate_next_fixture(entered_tx, release_rx);
        owner
            .borrow_mut()
            .begin_armed_fixture(now, now + Duration::from_secs(10))
            .unwrap();
        entered_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("actual held-file worker must enter gate");
        assert!(!owner.borrow().action_fenced_fixture());
        shell.begin_close(window, cx);
        assert!(shell.closing.is_some(), "actual close must begin");
        assert!(
            owner.borrow().action_fenced_fixture(),
            "close must fence new actions"
        );
        let snapshot = owner.borrow().worker_snapshot_fixture();
        assert!(
            snapshot.operation_pending && snapshot.retains_worker,
            "source operation and join ownership must remain held"
        );
        assert_eq!(
            snapshot.state,
            crate::continuation_measurement_transport::State::AwaitArmed,
            "do not stop the transport before source drain"
        );
        // Drop order releases the test gate before bounded best-effort worker teardown.
        drop(_release);
        drop(guard);
    });
}

#[gpui_kit::test]
fn measurement_empty_root_is_compatible_and_does_not_invent_an_owner(cx: &mut TestAppContext) {
    with_shell_measurement_route_fixture(cx, |shell, window, cx, _, _, _, _, _| {
        let mut root = crate::MeasurementRootFixture::default();
        assert!(root.retained().is_none());
        assert_eq!(
            root.retire(),
            Ok(true),
            "an empty holder has no worker to join"
        );
        shell
            .route("code", window, cx)
            .expect("ordinary Code route remains available");
        shell
            .route("work", window, cx)
            .expect("ordinary Work route remains available");
        assert!(root.retained().is_none());
    });
}

#[gpui_kit::test]
fn measurement_root_keeps_owner_when_local_window_reference_is_dropped(cx: &mut TestAppContext) {
    with_shell_measurement_route_fixture(cx, |_shell, _window, _cx, _, _, _, profile, _| {
        let owner = owner_for_profile(profile);
        let guard = OwnerGuard(owner.clone());
        let mut root = crate::MeasurementRootFixture::default();
        root.retain(owner.clone()).unwrap();
        let weak = Rc::downgrade(&owner);
        // Models releasing a local window reference; no actual GPUI return claimed.
        let local_window_handle = owner.clone();
        drop(local_window_handle);
        drop(owner);
        let retained = root.retained().expect("root outlives window-local handle");
        assert!(Rc::ptr_eq(&retained, &weak.upgrade().unwrap()));
        assert_eq!(
            Rc::strong_count(&retained),
            3,
            "root, guard and returned handle are the only strong owners"
        );
        drop(retained);
        drop(root);
        drop(guard);
    });
}

#[gpui_kit::test]
fn measurement_root_preserves_actual_failed_join_on_every_retirement(cx: &mut TestAppContext) {
    with_shell_measurement_route_fixture(cx, |_shell, _window, _cx, _, _, _, profile, folder| {
        std::fs::create_dir_all(folder.join("profiles/run/continuation-phase-v3")).unwrap();
        let owner = owner_for_profile(profile);
        let guard = OwnerGuard(owner.clone());
        let mut root = crate::MeasurementRootFixture::default();
        root.retain(owner.clone()).unwrap();
        let now = Instant::now();
        owner.borrow_mut().panic_after_send_next_fixture();
        owner
            .borrow_mut()
            .begin_armed_fixture(now, now + Duration::from_secs(10))
            .unwrap();
        let limit = Instant::now() + Duration::from_secs(2);
        while owner.borrow().worker_snapshot_fixture().operation_pending {
            assert!(
                Instant::now() < limit,
                "actual result must settle before panic retirement"
            );
            let _ = owner.borrow_mut().poll_owner_fixture(Instant::now());
            std::thread::yield_now();
        }
        owner.borrow_mut().stop_owner_fixture();
        while !owner.borrow().worker_finished_fixture() {
            assert!(
                Instant::now() < limit,
                "actual post-result panic must finish"
            );
            std::thread::yield_now();
        }
        assert!(
            root.retire().is_err(),
            "actual panicked join is not successful cleanup"
        );
        assert_eq!(owner.borrow().outcome_fixture(), "unknown");
        assert!(root.retire().is_err(), "join failure is sticky");
        assert!(
            Rc::ptr_eq(&root.retained().unwrap(), &owner),
            "root retains failed worker ownership"
        );
        drop(root);
        drop(guard);
    });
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

fn captured_source_file(folder: &std::path::Path, name: &str, bytes: &str) {
    let phase = folder.join("profiles/run/continuation-phase-v3");
    std::fs::write(phase.join(format!("{name}.json")), bytes.as_bytes()).unwrap();
    std::fs::write(phase.join(format!("{name}.json.ready")), []).unwrap();
}

#[gpui_kit::test]
fn measurement_root_waits_for_captured_source_closed_before_worker_join(cx: &mut TestAppContext) {
    use musebench_platform::profile::PhaseReceiptSlot as Slot;
    with_shell_measurement_route_fixture(cx, |shell, window, cx, _, _, _, profile, folder| {
        std::fs::create_dir_all(folder.join("profiles/run/continuation-phase-v3")).unwrap();
        shell.route("code", window, cx).unwrap();
        let p = plan("diagnostic30s-code-active120");
        let mut b = binding(&p);
        b.source_pid = 39092;
        b.plan_file_sha256 =
            "cfaa5d93ca880b1cc6b80ada068fc24abcf1840def91cb9c5b51f62562d0932c".into();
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
        let owner = Rc::new(RefCell::new(MeasurementRunOwner::new_fixture(
            profile.clone(),
            transport,
            ledger,
            origin,
        )));
        let guard = OwnerGuard(owner.clone());
        let limit = Duration::from_secs(2);
        captured_source_file(folder, "armed", POST_ARMED);
        owner
            .borrow_mut()
            .read_slot_fixture(Slot::Armed, origin, origin + limit)
            .unwrap();
        owner
            .borrow_mut()
            .publish_captured_ready_fixture(POST_READY.as_bytes(), origin, origin + limit)
            .unwrap();
        captured_source_file(folder, "active", POST_ACTIVE);
        owner
            .borrow_mut()
            .read_slot_fixture(Slot::Active, origin, origin + limit)
            .unwrap();
        owner
            .borrow_mut()
            .captured_started_fixture(POST_STARTED.as_bytes(), origin, origin + limit)
            .unwrap();
        for (name, slot, raw) in [
            ("checkpoint-00", Slot::Checkpoint(0), POST_CHECK0),
            ("checkpoint-01", Slot::Checkpoint(1), POST_CHECK1),
        ] {
            captured_source_file(folder, name, raw);
            owner
                .borrow_mut()
                .read_slot_fixture(slot, origin, origin + limit)
                .unwrap();
        }
        let end = origin + Duration::from_secs(30);
        owner
            .borrow_mut()
            .captured_ended_fixture(POST_ENDED.as_bytes(), end, end + limit)
            .unwrap();
        for (name, slot, raw) in [
            ("checkpoint-02", Slot::Checkpoint(2), POST_CHECK2),
            ("guard", Slot::Guard, POST_GUARD),
            ("terminal", Slot::Terminal, POST_TERMINAL),
        ] {
            captured_source_file(folder, name, raw);
            owner
                .borrow_mut()
                .read_slot_fixture(slot, end, end + limit)
                .unwrap();
        }
        owner.borrow_mut().sync_source_fixture().unwrap();
        assert_eq!(
            owner.borrow().source_terminal_fixture().as_deref(),
            Some(hash(POST_TERMINAL.as_bytes()).as_str())
        );
        let mut root = crate::MeasurementRootFixture::default();
        root.retain(owner.clone()).unwrap();
        shell
            .measurement_attach_owner_fixture(owner.clone())
            .unwrap();
        shell.begin_close(window, cx);
        assert!(shell.closing.is_some());
        assert_eq!(
            root.retire(),
            Ok(false),
            "terminal is not SourceClosed or worker join"
        );
        assert_eq!(
            owner.borrow().worker_snapshot_fixture().state,
            crate::continuation_measurement_transport::State::Terminal,
            "keep worker available for source close"
        );
        // Captured source drain is synthetic; it does not prove actual host cleanup.
        captured_source_file(folder, "source-closed", POST_CLOSED);
        owner
            .borrow_mut()
            .read_slot_fixture(Slot::SourceClosed, end, end + limit)
            .unwrap();
        owner.borrow_mut().sync_source_fixture().unwrap();
        assert_eq!(
            owner.borrow().source_closed_fixture().as_deref(),
            Some(hash(POST_CLOSED.as_bytes()).as_str())
        );
        assert!(owner.borrow().overall_pending_fixture());
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            match root.retire() {
                Ok(true) => break,
                Ok(false) => {}
                Err(error) => panic!("worker retirement failed: {error}"),
            }
            assert!(Instant::now() < deadline, "actual worker join timed out");
            std::thread::yield_now();
        }
        assert!(
            !owner.borrow().worker_snapshot_fixture().retains_worker,
            "actual join must have completed"
        );
        assert!(
            owner.borrow().overall_pending_fixture(),
            "source close and join are not global acceptance"
        );
        drop(root);
        drop(guard);
    });
}

fn standalone_profile_fixture() -> (
    std::path::PathBuf,
    std::sync::Arc<musebench_platform::profile::PilotProfile>,
) {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "muse-root-retain-{}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let data = root.join("profiles/run");
    std::fs::create_dir_all(data.join("continuation-phase-v3")).unwrap();
    std::fs::write(root.join(".musebench-rust-pilot-fixture.json"), br#"{"schemaVersion":1,"purpose":"MuseBench disposable Rust migration fixture","seed":20261105}"#).unwrap();
    let profile =
        std::sync::Arc::new(musebench_platform::profile::PilotProfile::open(&root, &data).unwrap());
    (root, profile)
}

#[test]
fn root_drop_with_unresolved_worker_preserves_original_profile_lease() {
    let (folder, profile) = standalone_profile_fixture();
    let owner = owner_for_profile(&profile);
    let weak = Rc::downgrade(&owner);
    let (entered_tx, entered_rx) = std::sync::mpsc::sync_channel(1);
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let release = ReleaseOnDrop(Some(release_tx));
    let now = Instant::now();
    owner.borrow_mut().gate_next_fixture(entered_tx, release_rx);
    owner
        .borrow_mut()
        .begin_armed_fixture(now, now + Duration::from_secs(10))
        .unwrap();
    entered_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("actual worker entered gate");
    let mut root = crate::MeasurementRootFixture::default();
    root.retain(owner.clone()).unwrap();
    drop(owner);
    drop(profile);
    drop(root);
    drop(release);
    let deadline = Instant::now() + Duration::from_millis(500);
    while Instant::now() < deadline {
        assert!(
            musebench_platform::profile::PilotProfile::open(&folder, &folder.join("profiles/run"))
                .is_err(),
            "unresolved root drop must retain the original lock after the worker gate is released"
        );
        std::thread::yield_now();
    }
    assert!(
        weak.upgrade().is_some(),
        "unresolved root drop must retain the same owner and worker"
    );
    // The quarantined owner deliberately survives until the supervised test process exits.
}

#[test]
fn root_drop_after_observed_worker_join_releases_standalone_profile() {
    let (folder, profile) = standalone_profile_fixture();
    let owner = owner_for_profile(&profile);
    let weak = Rc::downgrade(&owner);
    let mut root = crate::MeasurementRootFixture::default();
    root.retain(owner.clone()).unwrap();
    owner.borrow_mut().stop_owner_fixture();
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        match root.retire() {
            Ok(true) => break,
            Ok(false) => {}
            Err(e) => panic!("actual worker join failed: {e}"),
        }
        assert!(Instant::now() < deadline, "actual worker join timed out");
        std::thread::yield_now();
    }
    assert!(!owner.borrow().worker_snapshot_fixture().retains_worker);
    drop(owner);
    drop(profile);
    drop(root);
    assert!(weak.upgrade().is_none(), "joined owner must be released");
    assert!(
        musebench_platform::profile::PilotProfile::open(&folder, &folder.join("profiles/run"))
            .is_ok(),
        "actual joined profile lease must become available"
    );
}

#[gpui_kit::test]
fn shell_close_records_actual_join_and_releases_root_profile(cx: &mut TestAppContext) {
    let (folder, profile) = standalone_profile_fixture();
    with_shell_measurement_route_fixture(cx, move |shell, window, cx, _, _, _, _, _| {
        shell.route("code", window, cx).unwrap();
        let owner = owner_for_profile(&profile);
        let guard = OwnerGuard(owner.clone());
        let root = Rc::new(RefCell::new(crate::MeasurementRootFixture::default()));
        root.borrow_mut().retain(owner.clone()).unwrap();
        shell.bindings.measurement_root = Some(root.clone());
        shell
            .measurement_attach_owner_fixture(owner.clone())
            .unwrap();
        owner.borrow_mut().stop_owner_fixture();
        shell.begin_close(window, cx);
        assert!(
            shell.closing.is_some(),
            "the actual shell close path must start"
        );
        let deadline = Instant::now() + Duration::from_secs(2);
        while owner.borrow().worker_snapshot_fixture().retains_worker {
            shell.poll_close(window, cx);
            assert!(Instant::now() < deadline, "actual worker join must settle");
            std::thread::yield_now();
        }
        assert!(
            root.borrow().joined,
            "the same root must record the actual successful join"
        );
        shell.measurement_owner = None;
        shell.bindings.measurement_root = None;
        drop(root);
        drop(guard);
        drop(owner);
        drop(profile);
        assert!(
            musebench_platform::profile::PilotProfile::open(&folder, &folder.join("profiles/run"))
                .is_ok(),
            "actual joined root must release its standalone profile"
        );
    });
}
#[gpui_kit::test]
fn shell_close_without_root_cannot_retire_an_owned_worker(cx: &mut TestAppContext) {
    with_shell_measurement_route_fixture(cx, |shell, window, cx, _, _, _, profile, _| {
        shell.route("code", window, cx).unwrap();
        let owner = owner_for_profile(profile);
        let guard = OwnerGuard(owner.clone());
        assert!(shell.bindings.measurement_root.is_none());
        shell
            .measurement_attach_owner_fixture(owner.clone())
            .unwrap();
        owner.borrow_mut().stop_owner_fixture();
        let deadline = Instant::now() + Duration::from_secs(2);
        while !owner.borrow().worker_finished_fixture() {
            assert!(
                Instant::now() < deadline,
                "actual stopped worker must finish"
            );
            std::thread::yield_now();
        }
        shell.begin_close(window, cx);
        assert!(shell.closing.is_some());
        shell.poll_close(window, cx);
        assert!(
            owner.borrow().worker_snapshot_fixture().retains_worker,
            "shell without the matching root must not consume the worker join"
        );
        assert!(
            !shell.disposed,
            "missing root cannot authorize final release"
        );
        drop(guard);
    });
}

#[gpui_kit::test]
fn shell_close_with_empty_root_cannot_retire_an_owned_worker(cx: &mut TestAppContext) {
    with_shell_measurement_route_fixture(cx, |shell, window, cx, _, _, _, profile, _| {
        shell.route("code", window, cx).unwrap();
        let owner = owner_for_profile(profile);
        let guard = OwnerGuard(owner.clone());
        let root = Rc::new(RefCell::new(crate::MeasurementRootFixture::default()));
        shell.bindings.measurement_root = Some(root.clone());
        assert!(root.borrow().retained().is_none());
        shell
            .measurement_attach_owner_fixture(owner.clone())
            .unwrap();
        owner.borrow_mut().stop_owner_fixture();
        let deadline = Instant::now() + Duration::from_secs(2);
        while !owner.borrow().worker_finished_fixture() {
            assert!(
                Instant::now() < deadline,
                "actual stopped worker must finish"
            );
            std::thread::yield_now();
        }
        shell.begin_close(window, cx);
        assert!(shell.closing.is_some());
        shell.poll_close(window, cx);
        assert!(
            owner.borrow().worker_snapshot_fixture().retains_worker,
            "empty root must not authorize the shell to consume the worker join"
        );
        assert!(
            !root.borrow().joined,
            "an empty root cannot record another owner's join"
        );
        assert!(!shell.disposed, "empty root cannot authorize final release");
        drop(root);
        drop(guard);
    });
}

mod source_close_driver {
    use super::*;
    include!("source_close_driver.rs");
}
