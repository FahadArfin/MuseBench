use super::*;
use std::{
    fs,
    path::PathBuf,
    time::{Instant, SystemTime, UNIX_EPOCH},
};
fn parent() -> Value {
    json!({"kind":"settings.native.request","generation":"generation","requestId":"settings-1-1","method":"snapshot","params":{"section":"tools"}})
}
fn frame(kind: &str, capability: &str, id: &str, method: &str, params: Value) -> Value {
    json!({"protocol":2,"generation":"generation","kind":kind,"capability":capability,"parentRequestId":"settings-1-1","requestId":id,"method":method,"params":params})
}
fn mailbox() -> (NativePlatformHost, Receiver<Command>) {
    let (tx, requests) = mpsc::sync_channel(32);
    let (_outputs, rx) = mpsc::sync_channel(64);
    (
        NativePlatformHost {
            generation: "generation".into(),
            capability: "a".repeat(64),
            tx,
            rx,
            thread: None,
            unknown: Arc::new(AtomicBool::new(false)),
            budget: SharedBudget::new(),
            scopes: NativeSettingsAuthority::default(),
            seen: BTreeSet::new(),
            closing: false,
            close_submitted: false,
            active_parents: BTreeMap::new(),
            session_live: false,
            early_events: std::collections::VecDeque::new(),
            callbacks: Arc::new(Mutex::new(BTreeMap::new())),
        },
        requests,
    )
}
fn work(requests: &Receiver<Command>) -> Work {
    match requests.try_recv().unwrap() {
        Command::Request(work) => work,
        Command::WindowAck { .. } => panic!("unexpected window acknowledgment"),
    }
}
fn native_event(id: &str) -> Value {
    json!({"kind":"tray","id":id,"generation":1,"ownerId":"background-fixture","windowId":"continuation-fixture","command":{"type":"settings"}})
}
fn callback_request(id: &str, parent: &str, method: &str, params: Value) -> Value {
    let mut value = frame(
        "background.native.request",
        &"a".repeat(64),
        id,
        method,
        params,
    );
    value["parentRequestId"] = json!(parent);
    value
}
#[test]
fn tools_byte_pressure_rejects_before_work_queue_without_unknown() {
    for (method, params) in [
        ("read", json!({"store":"settings"})),
        ("package", json!({})),
        (
            "cas",
            json!({"store":"settings","expected":"old","next":"new"}),
        ),
    ] {
        let (mut host, requests) = mailbox();
        let held = host.budget.try_reserve(8 * 1024 * 1024 - 1024).unwrap();
        let original = if method == "cas" {
            json!({"kind":"settings.native.request","generation":"generation","requestId":"settings-1-1","method":"command","params":{"input":{"type":"serverAction","name":"fixture","action":"enable","reviewed":true}}})
        } else {
            parent()
        };
        assert_eq!(
            host.submit(
                frame("tools.store.request", TOOLS, "pressure", method, params),
                Some(&original)
            ),
            Err(ToolsError::Unavailable),
            "{method} must reject before dispatch when its reply cannot fit"
        );
        assert!(requests.try_recv().is_err());
        assert!(!host.unknown());
        assert_eq!(host.budget.snapshot(), (1, 8 * 1024 * 1024 - 1024));
        drop(held);
    }
}
#[test]
fn admitted_tools_reply_stays_known_when_other_results_fill_remaining_bytes() {
    for method in ["read", "package"] {
        let (mut host, requests) = mailbox();
        host.submit(
            frame(
                "tools.store.request",
                TOOLS,
                "large-read",
                method,
                if method == "read" {
                    json!({"store":"settings"})
                } else {
                    json!({})
                },
            ),
            Some(&parent()),
        )
        .unwrap();
        let admitted = host.budget.snapshot().1;
        let pressure = host.budget.try_reserve(8 * 1024 * 1024 - admitted).unwrap();
        let original = work(&requests);
        let (tx, rx) = mpsc::sync_channel(1);
        let result = if method == "read" {
            json!({"text":"\0".repeat(64 * 1024)})
        } else {
            json!({"records":[{"name":"large.json","kind":"file","data":"A".repeat(349528)}]})
        };
        complete(&tx, original, Ok(result), &host.scopes, &host.unknown);
        let Output::Frame(reply) = rx.try_recv().unwrap() else {
            panic!("Tools frame expected")
        };
        assert!(
            reply.value.get("error").is_none(),
            "ordinary retained-byte pressure must not turn an admitted read into Unknown"
        );
        if method == "read" {
            assert_eq!(
                reply.value["result"]["text"].as_str().unwrap().len(),
                64 * 1024
            );
        } else {
            assert_eq!(
                reply.value["result"]["records"][0]["data"]
                    .as_str()
                    .unwrap()
                    .len(),
                349528
            );
        }
        assert!(!host.unknown());
        assert!(host.budget.snapshot().1 <= 8 * 1024 * 1024);
        drop(reply);
        host.delivered("large-read");
        drop(pressure);
        assert_eq!(host.budget.snapshot(), (0, 0));
    }
}
#[test]
fn native_callback_retains_pair_until_exact_actual_ack_and_child_survives_full_budget() {
    let (mut host, requests) = mailbox();
    let (tx, rx) = mpsc::sync_channel(4);
    assert!(emit_event(
        &tx,
        &host.budget,
        "generation",
        &host.capability,
        native_event("native-one"),
        &host.unknown,
        &host.callbacks
    ));
    drop(rx.try_recv().unwrap()); // Pipe consumption is not a native Ack.
    assert_eq!(host.budget.snapshot(), (2, 2 * CALLBACK_BYTES));
    let held: Vec<_> = (0..30)
        .map(|_| host.budget.try_reserve(1).unwrap())
        .collect();
    assert_eq!(host.budget.snapshot().0, 32);
    host.session_live = true;
    assert!(
        host.window_state_frame(false, false).unwrap().is_none(),
        "unrelated observation coalesces until capacity exists"
    );
    assert!(!emit_event(
        &tx,
        &host.budget,
        "generation",
        &host.capability,
        native_event("native-two"),
        &host.unknown,
        &host.callbacks
    ));
    assert_eq!(
        host.submit(
            callback_request(
                "foreign",
                "native-wrong",
                "ack",
                json!({"id":"native-one","handled":true})
            ),
            None
        ),
        Err(ToolsError::Denied)
    );
    assert_eq!(
        host.submit(
            callback_request(
                "wrong-command",
                "native-one",
                "deliverTray",
                json!({"ticket":{"command":{"type":"feedback"}}})
            ),
            None
        ),
        Err(ToolsError::Denied)
    );
    host.submit(
        callback_request("open", "native-one", "openWindow", json!({})),
        None,
    )
    .unwrap();
    let opening = work(&requests);
    let observed = host
        .window_state_frame(true, true)
        .unwrap()
        .expect("exact root callback child must carry actual state at global capacity");
    assert_eq!(observed.value["event"]["visible"], true);
    assert_eq!(host.budget.snapshot().0, 32);
    drop(observed);
    assert!(!host.unknown());
    assert_eq!(
        host.submit(
            callback_request(
                "parallel",
                "native-one",
                "ack",
                json!({"id":"native-one","handled":true})
            ),
            None
        ),
        Err(ToolsError::Unavailable)
    );
    drop(opening);
    host.delivered("open");
    host.budget.close();
    host.submit(
        callback_request(
            "ack",
            "native-one",
            "ack",
            json!({"id":"native-one","handled":true}),
        ),
        None,
    )
    .unwrap();
    let ack = work(&requests);
    assert!(retire_callback(&host.callbacks, &ack, &Reply::Unavailable));
    assert_eq!(
        host.budget.snapshot().0,
        32,
        "unconfirmed native Ack retains both permits"
    );
    assert!(retire_callback(&host.callbacks, &ack, &Reply::Completed));
    assert_eq!(
        host.budget.snapshot().0,
        31,
        "reply still owns the reserved child until pipe send"
    );
    drop(ack);
    host.delivered("ack");
    drop(held);
    assert_eq!(host.budget.snapshot(), (0, 0));
    assert!(host.budget.is_closed());
}
#[test]
fn native_callback_pair_admission_is_bounded_and_denial_releases_nothing_owned() {
    let (host, _) = mailbox();
    let (tx, _rx) = mpsc::sync_channel(4);
    let held: Vec<_> = (0..31)
        .map(|_| host.budget.try_reserve(1).unwrap())
        .collect();
    assert!(!emit_event(
        &tx,
        &host.budget,
        "generation",
        &host.capability,
        native_event("wait"),
        &host.unknown,
        &host.callbacks
    ));
    assert!(host.callbacks.lock().unwrap().is_empty());
    assert_eq!(host.budget.snapshot(), (31, 31));
    drop(held);
    assert_eq!(host.budget.snapshot(), (0, 0));
}
#[test]
fn private_parent_authentication_precedes_global_admission_and_has_no_path_route() {
    let (mut host, requests) = mailbox();
    let request = frame(
        "tools.store.request",
        TOOLS,
        "tools-one",
        "read",
        json!({"store":"settings"}),
    );
    assert_eq!(host.submit(request.clone(), None), Err(ToolsError::Denied));
    assert_eq!(host.budget.snapshot(), (0, 0));
    let mut wrong = parent();
    wrong["requestId"] = json!("settings-1-2");
    let mut next = request.clone();
    next["requestId"] = json!("tools-two");
    assert_eq!(host.submit(next, Some(&wrong)), Err(ToolsError::Denied));
    let mut next = request.clone();
    next["requestId"] = json!("tools-three");
    next["generation"] = json!("retired");
    assert_eq!(host.submit(next, Some(&parent())), Err(ToolsError::Denied));
    let mut next = request.clone();
    next["requestId"] = json!("tools-four");
    next["path"] = json!("C:/private");
    assert_eq!(host.submit(next, Some(&parent())), Err(ToolsError::Denied));
    let mut next = request;
    next["requestId"] = json!("tools-five");
    host.submit(next, Some(&parent())).unwrap();
    let held = work(&requests);
    assert!(host.parent_busy("settings-1-1"));
    assert_eq!(host.budget.snapshot().0, 1);
    drop(held);
    host.delivered("tools-five");
    assert!(!host.parent_busy("settings-1-1"));
    assert_eq!(host.budget.snapshot(), (0, 0));
}
#[test]
fn closed_budget_only_admits_exact_authenticated_session_cleanup() {
    let (mut host, requests) = mailbox();
    host.budget.close();
    assert_eq!(
        host.submit(
            frame(
                "tools.store.request",
                TOOLS,
                "tools-closed",
                "read",
                json!({"store":"settings"})
            ),
            Some(&parent())
        ),
        Err(ToolsError::Unavailable)
    );
    let cleanup = |cap: &str, id: &str, method: &str| json!({"protocol":2,"generation":"generation","kind":"background.native.request","capability":cap,"parentRequestId":SESSION,"requestId":id,"method":method,"params":{}});
    assert_eq!(
        host.submit(cleanup("forged", "bad-close", "close"), None),
        Err(ToolsError::Denied)
    );
    assert_eq!(
        host.submit(cleanup(&"a".repeat(64), "bad-menu", "menu"), None),
        Err(ToolsError::Unavailable)
    );
    host.submit(cleanup(&"a".repeat(64), "close-one", "close"), None)
        .unwrap();
    let held = work(&requests);
    assert_eq!(host.budget.snapshot().0, 1);
    drop(held);
    assert!(host.budget.is_closed());
    assert_eq!(host.budget.snapshot(), (0, 0));
}
#[test]
fn remote_settings_metadata_never_mints_scope_without_native_observation() {
    let (mut host, requests) = mailbox();
    let scope = json!({"scopeId":"project","generation":"generation","accountGeneration":0,"expectedRevision":2});
    let original = json!({"kind":"settings.native.request","generation":"generation","requestId":"settings-1-1","method":"command","params":{"context":scope,"input":{"type":"notifications","completion":true,"attention":false,"sound":false}}});
    let request = frame(
        "background.native.request",
        &"a".repeat(64),
        "configure-one",
        "configure",
        json!({"scope":scope,"preferences":{"completion":true,"attention":false,"sound":false}}),
    );
    assert_eq!(
        host.submit(request.clone(), Some(&original)),
        Err(ToolsError::Denied)
    );
    assert_eq!(host.budget.snapshot(), (0, 0));
    host.scopes
        .observe(&serde_json::from_value(scope).unwrap())
        .unwrap();
    let mut admitted = request;
    admitted["requestId"] = json!("configure-two");
    host.submit(admitted, Some(&original)).unwrap();
    let held = work(&requests);
    let token = held.scope.as_ref().unwrap().clone();
    host.scopes
        .observe(&SettingsContext {
            scope_id: "replacement".into(),
            generation: "generation".into(),
            account_generation: 0,
            expected_revision: 0,
        })
        .unwrap();
    assert_eq!(
        token.revoke(),
        musebench_platform::native_background::ScopeRevocation::BeforeMutation
    );
    drop(held);
    host.scopes.complete("configure-two", false);
}
struct Fixture {
    root: PathBuf,
    profile: Arc<PilotProfile>,
}
impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "muse-platform-host-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(root.join("profiles/test")).unwrap();
        fs::write(root.join(".musebench-rust-pilot-fixture.json"),r#"{"schemaVersion":1,"purpose":"MuseBench disposable Rust migration fixture","seed":20261105}"#).unwrap();
        let profile = Arc::new(PilotProfile::open(&root, &root.join("profiles/test")).unwrap());
        Self { root, profile }
    }
}
fn next(host: &mut NativePlatformHost) -> PlatformFrame {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(output) = host.poll() {
            if let Output::Frame(frame) = output {
                return frame;
            }
            panic!("unexpected native output");
        }
        assert!(Instant::now() < deadline, "native owner reply timed out");
        thread::sleep(Duration::from_millis(2));
    }
}
#[test]
fn actual_worker_holds_seeded_native_stores_and_budget_until_result_then_joins_hidden_owner() {
    let fixture = Fixture::new();
    let budget = SharedBudget::new();
    let mut host = NativePlatformHost::start(
        fixture.profile.clone(),
        "generation".into(),
        budget.clone(),
        NativeOptions::hidden(),
        NativeSettingsAuthority::default(),
    )
    .unwrap();
    host.submit(
        frame(
            "background.native.request",
            BOOTSTRAP,
            "bootstrap-one",
            "bootstrap",
            json!({}),
        ),
        Some(&parent()),
    )
    .unwrap();
    let ready = next(&mut host);
    assert_eq!(ready.value["result"]["toolsAvailable"], true);
    assert_eq!(ready.value["result"]["trayAvailable"], false);
    assert_eq!(ready.value["result"]["notificationsAvailable"], false);
    host.delivered("bootstrap-one");
    drop(ready);
    assert_eq!(budget.snapshot(), (0, 0));
    let settings = fixture.root.join(".config/muse/settings.json");
    assert!(
        fs::read_to_string(&settings).is_err(),
        "native authority must exclude concurrent CLI access"
    );
    host.submit(
        frame(
            "tools.store.request",
            TOOLS,
            "read-one",
            "read",
            json!({"store":"settings"}),
        ),
        Some(&parent()),
    )
    .unwrap();
    let held = next(&mut host);
    assert_eq!(budget.snapshot().0, 1);
    assert!(host.parent_busy("settings-1-1"));
    let original = held.value["result"]["text"].as_str().unwrap().to_owned();
    assert!(original.contains("closed-fixture.exe"));
    host.delivered("read-one");
    drop(held);
    assert_eq!(budget.snapshot(), (0, 0));
    let command = json!({"kind":"settings.native.request","generation":"generation","requestId":"settings-1-1","method":"command","params":{"input":{"type":"serverAction","name":"fixture","action":"enable","reviewed":true}}});
    host.submit(
        frame(
            "tools.store.request",
            TOOLS,
            "write-one",
            "cas",
            json!({"store":"settings","expected":original,"next":"{\"preserved\":true}"}),
        ),
        Some(&command),
    )
    .unwrap();
    let written = next(&mut host);
    assert_eq!(written.value["result"]["written"], true);
    host.delivered("write-one");
    drop(written);
    budget.close();
    host.begin_close().unwrap();
    let closed = next(&mut host);
    assert_eq!(closed.value["result"]["confirmed"], true);
    host.delivered("platform-owner-close");
    drop(closed);
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(receipt) = host.poll_close() {
            assert!(receipt.confirmed && !receipt.unknown);
            break;
        }
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(budget.snapshot(), (0, 0));
    assert_eq!(
        fs::read_to_string(&settings).unwrap(),
        "{\"preserved\":true}"
    );
    drop(host);
    drop(fixture.profile);
    assert_eq!(fixture.root.parent(), Some(std::env::temp_dir().as_path()));
    assert!(fixture
        .root
        .file_name()
        .unwrap()
        .to_string_lossy()
        .starts_with("muse-platform-host-"));
    fs::remove_dir_all(fixture.root).unwrap();
}

#[test]
fn close_retries_after_full_queue_without_reopening_admission() {
    let (mut host, requests) = mailbox();
    for index in 0..32 {
        assert!(host.tx.try_send(Command::WindowAck { id: index.to_string(), handled: false }).is_ok());
    }
    assert_eq!(host.begin_close(), Err(ToolsError::Unavailable));
    assert!(host.closing);
    assert!(!host.close_submitted);
    assert!(!host.seen.contains("platform-owner-close"));
    assert!(matches!(requests.try_recv(), Ok(Command::WindowAck { .. })));
    assert_eq!(host.begin_close(), Ok(()));
    assert!(host.close_submitted);
    assert_eq!(host.begin_close(), Ok(()));
    let mut closes = 0;
    while let Ok(command) = requests.try_recv() {
        if let Command::Request(work) = command {
            if work.frame["method"] == "close" { closes += 1; }
        }
    }
    assert_eq!(closes, 1);
}

#[test]
fn close_retries_after_budget_pressure() {
    let (mut host, requests) = mailbox();
    let held = host.budget.try_reserve(crate::shared_budget::MAX_RETAINED_BYTES).unwrap();
    assert_eq!(host.begin_close(), Err(ToolsError::Unavailable));
    assert!(host.closing);
    assert!(!host.close_submitted);
    assert!(!host.seen.contains("platform-owner-close"));
    drop(held);
    assert_eq!(host.begin_close(), Ok(()));
    assert_eq!(work(&requests).frame["method"], "close");
}
