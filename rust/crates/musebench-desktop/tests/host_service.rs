include!("support/shell_integration_modules.rs");
#[allow(dead_code)]
#[path = "../src/editor_view.rs"]
mod editor_view;
#[allow(dead_code)]
#[path = "../src/native_work_golden_observer.rs"]
mod native_work_golden_observer;
#[allow(dead_code)]
#[path = "../src/editor_runtime.rs"]
mod editor_runtime;
#[allow(dead_code)]
#[path = "../src/finance.rs"]
mod finance;
#[allow(dead_code)]
#[path = "../src/finance_files.rs"]
mod finance_files;
#[allow(dead_code)]
#[path = "../src/continuation_measurement_editor_proof.rs"]
mod continuation_measurement_editor_proof;
#[allow(dead_code)]
#[path = "../src/continuation_measurement_code.rs"]
mod continuation_measurement_code;
#[allow(dead_code)]
#[path = "../src/continuation_measurement_contract.rs"]
mod continuation_measurement_contract;
#[allow(dead_code)]
#[path = "../src/continuation_measurement_finance.rs"]
mod continuation_measurement_finance;
#[allow(dead_code)]
#[path = "../src/continuation_measurement_ledger.rs"]
mod continuation_measurement_ledger;
#[allow(dead_code)]
#[path = "../src/continuation_measurement_work.rs"]
mod continuation_measurement_work;
// Real native HostOwner/shell dependency closure; direct declarations preserve GPUI macro scope.
#[allow(dead_code)]
#[path = "../src/accessibility.rs"]
mod accessibility;
#[allow(dead_code)]
#[path = "../src/app_control.rs"]
mod app_control;
#[allow(dead_code)]
#[path = "../src/capture_windows.rs"]
mod capture_windows;
#[allow(dead_code)]
#[path = "../src/benchmark.rs"]
mod benchmark;
#[allow(dead_code)]
#[path = "../src/chat.rs"]
mod chat;
#[allow(dead_code)]
#[path = "../src/chat_service.rs"]
mod chat_service;
#[allow(dead_code)]
#[path = "../src/code_activity.rs"]
mod code_activity;
#[allow(dead_code)]
#[path = "../src/code_context.rs"]
mod code_context;
#[allow(dead_code)]
#[path = "../src/code_platform.rs"]
mod code_platform;
#[allow(dead_code)]
#[path = "../src/code_platform_ui.rs"]
mod code_platform_ui;
#[allow(dead_code)]
#[path = "../src/code_review.rs"]
mod code_review;
#[allow(dead_code)]
#[path = "../src/preview_viewer.rs"]
mod preview_viewer;
#[allow(dead_code)]
#[path = "../src/code_service.rs"]
mod code_service;
#[allow(dead_code)]
#[path = "../src/code_workspace.rs"]
mod code_workspace;
#[allow(dead_code)]
#[path = "../src/composer.rs"]
mod composer;
#[allow(dead_code)]
#[path = "../src/continuation_benchmark.rs"]
mod continuation_benchmark;
#[allow(dead_code)]
#[path = "../src/continuation_shell.rs"]
mod continuation_shell;
#[allow(dead_code)]
#[path = "../src/continuation_workloads.rs"]
mod continuation_workloads;
#[allow(dead_code)]
#[path = "../src/editor_service.rs"]
mod editor_service;
#[allow(dead_code)]
#[path = "../src/finance_service.rs"]
mod finance_service;
#[allow(dead_code)]
#[path = "../src/host_service.rs"]
mod host_service;
#[allow(dead_code)]
#[path = "../src/native_feedback.rs"]
mod native_feedback;
#[allow(dead_code)]
#[path = "../src/native_file_io.rs"]
mod native_file_io;
#[allow(dead_code)]
#[path = "../src/native_file_name.rs"]
mod native_file_name;
#[allow(dead_code)]
#[path = "../src/native_file_service.rs"]
mod native_file_service;
#[allow(dead_code)]
#[path = "../src/native_platform_scope.rs"]
mod native_platform_scope;
#[allow(dead_code)]
#[path = "../src/native_tools.rs"]
mod native_tools;
#[allow(dead_code)]
#[path = "../src/native_work_golden.rs"]
mod native_work_golden;
#[allow(dead_code)]
#[path = "../src/personal_service.rs"]
mod personal_service;
#[allow(dead_code)]
#[path = "../src/platform_host.rs"]
mod platform_host;
#[allow(dead_code)]
#[path = "../src/platform_runtime.rs"]
mod platform_runtime;
#[allow(dead_code)]
#[path = "../src/projects.rs"]
mod projects;
#[allow(dead_code)]
#[path = "../src/prompt_queue.rs"]
mod prompt_queue;
#[allow(dead_code)]
#[path = "../src/retained_services.rs"]
mod retained_services;
#[allow(dead_code)]
#[path = "../src/retained_services_service.rs"]
mod retained_services_service;
#[allow(dead_code)]
#[path = "../src/retained_site_preview.rs"]
mod retained_site_preview;
#[allow(dead_code)]
#[path = "../src/runtime_controls.rs"]
mod runtime_controls;
#[allow(dead_code)]
#[path = "../src/schedules.rs"]
mod schedules;
#[allow(dead_code)]
#[path = "../src/schedules_service.rs"]
mod schedules_service;
#[allow(dead_code)]
#[path = "../src/session_activity.rs"]
mod session_activity;
#[allow(dead_code)]
#[path = "../src/settings.rs"]
mod settings;
#[allow(dead_code)]
#[path = "../src/settings_destination.rs"]
mod settings_destination;
#[allow(dead_code)]
#[path = "../src/settings_service.rs"]
mod settings_service;
#[allow(dead_code)]
#[path = "../src/shared_budget.rs"]
mod shared_budget;
#[allow(dead_code)]
#[path = "../src/webview.rs"]
mod webview;
#[allow(dead_code)]
#[path = "../src/work.rs"]
mod work;
#[allow(dead_code)]
#[path = "../src/work_files.rs"]
mod work_files;
#[allow(dead_code)]
#[path = "../src/work_service.rs"]
mod work_service;
use host_service::*;
use musebench_core::{code_protocol::*, work_protocol::*};
use serde_json::json;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

fn fixture() -> (PathBuf, Arc<musebench_platform::profile::PilotProfile>) {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "musebench-shared-host-{}-{}-{}",
        std::process::id(),
        app_control::now_ms(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    std::fs::create_dir_all(root.join("profiles/run")).unwrap();
    std::fs::create_dir(root.join("project")).unwrap();
    std::fs::write(root.join("project/note.txt"), "Synthetic fixture").unwrap();
    std::fs::write(root.join(".musebench-rust-pilot-fixture.json"), r#"{"schemaVersion":1,"purpose":"MuseBench disposable Rust migration fixture","seed":20261105}"#).unwrap();
    let profile = Arc::new(
        musebench_platform::profile::PilotProfile::open(&root, &root.join("profiles/run")).unwrap(),
    );
    (root, profile)
}

fn fixture_http(port: u16, token: &str, name: &str) -> std::io::Result<String> {
    use std::io::{Read, Write};
    let mut socket = std::net::TcpStream::connect_timeout(
        &std::net::SocketAddr::from(([127, 0, 0, 1], port)),
        Duration::from_secs(2),
    )?;
    socket.set_read_timeout(Some(Duration::from_secs(8)))?;
    socket.set_write_timeout(Some(Duration::from_secs(2)))?;
    let body = serde_json::to_string(&json!({"name":name,"arguments":{}})).unwrap();
    write!(
        socket,
        "POST /call HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )?;
    let mut response = String::new();
    socket.take(65536).read_to_string(&mut response)?;
    Ok(response)
}

#[test]
fn actual_owned_control_fixture_uses_native_queue_and_drains_http() {
    use musebench_core::app_control::SemanticOperation;
    let (root, profile) = fixture();
    let (control, ui) = app_control::channel("shared-native-control".into());
    let mut owner = HostOwner::launch_native_control_fixture(
        profile.clone(),
        HostConfig {
            directory: repo(),
            node: repo().join("artifacts/rust-migration/runtime-download/node.exe"),
            generation: "shared-native-control".into(),
        },
        control.clone(),
    )
    .unwrap();
    wait_until(|| owner.handle.is_ready());
    let descriptor_path = root.join("profiles/run/native-control/connection.json");
    wait_until(|| descriptor_path.exists());
    let descriptor: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&descriptor_path).unwrap()).unwrap();
    let port = u16::try_from(descriptor["port"].as_u64().unwrap()).unwrap();
    let token = descriptor["token"].as_str().unwrap().to_owned();
    assert!(fixture_http(port, "wrong", "app_status")
        .unwrap()
        .starts_with("HTTP/1.1 401"));
    assert!(fixture_http(port, &token, "app_status")
        .unwrap()
        .starts_with("HTTP/1.1 500"));
    control.publish_revision(11);
    wait_until(|| {
        fixture_http(port, &token, "app_status").is_ok_and(|r| r.starts_with("HTTP/1.1 200"))
    });
    let request_token = token.clone();
    let request = std::thread::spawn(move || fixture_http(port, &request_token, "inspect_ui"));
    let mut call = None;
    wait_until(|| {
        call = ui.try_claim(11, app_control::now_ms());
        call.is_some()
    });
    let call = call.unwrap();
    assert_eq!(call.request().operation, SemanticOperation::InspectUi);
    assert_eq!(call.request().expected_revision, 11);
    call.complete(11,json!({"headings":["Owned native queue fixture"],"controls":[],"viewport":{"width":900,"height":600},"theme":"dark"}));
    let response = request.join().unwrap().unwrap();
    assert!(response.starts_with("HTTP/1.1 200"));
    assert!(response.contains("Owned native queue fixture"));
    assert!(!response.contains(&token));
    wait_until(|| control.is_idle());
    let cleanup = owner.shutdown();
    assert!(cleanup.fully_confirmed(), "{cleanup:?}");
    assert!(!descriptor_path.exists());
    assert!(fixture_http(port, &token, "app_status").is_err());
    drop(owner);
    drop(control);
    drop(ui);
    drop(profile);
    std::fs::remove_dir_all(root).unwrap();
}
fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .canonicalize()
        .unwrap()
}
fn wait_until(mut predicate: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(12);
    while !predicate() {
        assert!(Instant::now() < deadline, "fixture deadline");
        std::thread::sleep(Duration::from_millis(5));
    }
}
fn admit_capacity_snapshot(handle: &HostHandle) {
    // This valid read-only operation can reject at Shared::try_lock or budget
    // reservation before it is enqueued. Retry only that undispatched admission
    // result; terminal/effectful failures are never retried by this fixture.
    let before = handle.accounting().0;
    wait_until(
        || match handle.submit(CodeOperation::CodeSnapshot(CodeSnapshotParams {})) {
            Ok(_) => {
                assert_eq!(handle.accounting().0, before + 1);
                true
            }
            Err(musebench_bridge::HostError::Rejected) => {
                assert_eq!(
                    handle.accounting().0,
                    before,
                    "refused admission must not create a retained request"
                );
                false
            }
            Err(error) => panic!("capacity snapshot admission failed: {error}"),
        },
    );
}
#[test]
fn actual_owned_settings_pipe_writes_source_preference_and_reopens() {
    use musebench_core::settings::{
        SettingsCommand, SettingsContext, SettingsReply, SettingsRequest, SettingsSection,
        SettingsStatus,
    };
    let (root, profile) = fixture();
    let launch = |generation: &str| {
        let (control, _ui) = app_control::channel(generation.into());
        HostOwner::launch(
            profile.clone(),
            HostConfig {
                directory: repo(),
                node: repo().join("artifacts/rust-migration/runtime-download/node.exe"),
                generation: generation.into(),
            },
            control,
        )
        .unwrap()
    };
    for (generation, write) in [("settings-source-a", true), ("settings-source-b", false)] {
        let mut owner = launch(generation);
        wait_until(|| owner.handle.is_ready());
        let service = loop {
            match owner.handle.new_settings_channel() {
                Ok(service) => break service,
                Err(musebench_bridge::HostError::Rejected) => {
                    std::thread::sleep(Duration::from_millis(1))
                }
                Err(error) => panic!("Settings channel: {error}"),
            }
        };
        let read = || {
            let ticket = loop {
                match service.submit_request(SettingsRequest::Snapshot {
                    section: SettingsSection::Appearance,
                }) {
                    Ok(ticket) => break ticket,
                    Err(SettingsStatus::Unavailable) => {
                        std::thread::sleep(Duration::from_millis(1))
                    }
                    Err(status) => panic!("Settings snapshot admission {status:?}"),
                }
            };
            let mut result = None;
            wait_until(|| {
                result = service.poll_result(ticket.id);
                result.is_some()
            });
            match result.unwrap().unwrap() {
                SettingsReply::Snapshot(snapshot) => *snapshot,
                other => panic!("Settings snapshot shape {other:?}"),
            }
        };
        let snapshot = read();
        assert_eq!(
            snapshot.appearance.preferences.get("theme"),
            Some(&json!(if write { "dark" } else { "light" }))
        );
        if write {
            let context = SettingsContext {
                scope_id: snapshot.scope_id,
                generation: generation.into(),
                account_generation: snapshot.account_generation,
                expected_revision: snapshot.revision,
            };
            let request = SettingsRequest::Command {
                context,
                input: SettingsCommand::Preference {
                    key: "theme".into(),
                    value: json!("light"),
                },
            };
            let ticket = loop {
                match service.submit_request(request.clone()) {
                    Ok(ticket) => break ticket,
                    Err(SettingsStatus::Unavailable) => {
                        std::thread::sleep(Duration::from_millis(1))
                    }
                    Err(status) => panic!("Settings command admission {status:?}"),
                }
            };
            let mut result = None;
            wait_until(|| {
                result = service.poll_result(ticket.id);
                result.is_some()
            });
            assert!(
                matches!(result.unwrap().unwrap(),SettingsReply::Outcome(outcome) if outcome.status==SettingsStatus::Completed)
            );
            assert_eq!(
                read().appearance.preferences.get("theme"),
                Some(&json!("light"))
            );
        }
        drop(service);
        assert!(owner.shutdown().fully_confirmed());
    }
    drop(profile);
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn actual_owned_fixture_interleaves_code_and_multiple_work_consumers_then_closes() {
    let (root, profile) = fixture();
    let (control, _ui) = app_control::channel("shared-fixture".into());
    let mut owner = HostOwner::launch(
        profile.clone(),
        HostConfig {
            directory: repo(),
            node: repo().join("artifacts/rust-migration/runtime-download/node.exe"),
            generation: "shared-fixture".into(),
        },
        control,
    )
    .unwrap();
    let code = owner.handle.clone();
    let work1 = code.new_work_channel().unwrap();
    let work2 = code.new_work_channel().unwrap();
    wait_until(|| code.is_ready());
    // The same leased profile cannot acquire a second live host authority.
    let duplicate = musebench_platform::process::OwnedHost::launch_protocol2_fixture(
        profile.clone(),
        musebench_platform::process::HostLaunch {
            node_exe: repo().join("artifacts/rust-migration/runtime-download/node.exe"),
            helper_exe: repo().join("native/bin/MuseBenchJob.exe"),
            working_dir: repo(),
            host_script: repo().join("src/compat/rust-host.mjs"),
            generation: "duplicate-host".into(),
            timeout: None,
        },
    );
    assert!(duplicate.is_err());
    let id = code
        .submit(CodeOperation::CodeSnapshot(CodeSnapshotParams {}))
        .unwrap();
    let request: WorkRequest =
        serde_json::from_value(json!({"method":"work.library.read","params":{}})).unwrap();
    work1.try_request(request.clone()).unwrap();
    work2.try_request(request).unwrap();
    let mut response = None;
    wait_until(|| {
        response = code.take_response(&id);
        response.is_some()
    });
    assert!(response.unwrap().is_ok());
    for work in [work1, work2] {
        let mut done = false;
        wait_until(|| {
            for event in work.poll() {
                if let work_service::WorkEvent::Completed { result, .. } = event {
                    assert!(result.is_ok());
                    done = true;
                }
            }
            done
        });
    }
    let cleanup = owner.shutdown();
    assert!(cleanup.fully_confirmed(), "{cleanup:?}");
    assert!(code.is_closed());
    assert!(!code.is_ready());
    assert!(code
        .submit(CodeOperation::CodeSnapshot(CodeSnapshotParams {}))
        .is_err());
    assert!(code.new_work_channel().is_err());
    assert!(!root.join("profiles/run/.rust-host-owner.json").exists());
    assert!(!root.join("profiles/run/.rust-profile-owner.json").exists());
    drop(owner);
    drop(code);
    drop(profile);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn multiple_work_mailboxes_share_count_and_retained_results() {
    let budget = shared_budget::SharedBudget::new();
    let lifecycle = budget.try_reserve(64).unwrap();
    let (a, ea) = work_service::channel_with_budget("g".into(), budget.clone());
    let (b, eb) = work_service::channel_with_budget("g".into(), budget.clone());
    let request: WorkRequest =
        serde_json::from_value(json!({"method":"work.library.read","params":{}})).unwrap();
    for index in 0..31 {
        if index % 2 == 0 {
            a.try_request(request.clone()).unwrap();
        } else {
            b.try_request(request.clone()).unwrap();
        }
    }
    assert!(a.try_request(request.clone()).is_err());
    assert!(b.try_request(request.clone()).is_err());
    let command = ea.try_recv().unwrap();
    ea.complete(command.ticket, Ok(json!({"items":[]})))
        .unwrap();
    assert!(b.try_request(request.clone()).is_err());
    assert_eq!(a.poll().len(), 1);
    assert!(b.try_request(request).is_ok());
    drop(lifecycle);
    drop(ea);
    drop(eb);
}

#[test]
fn work_receipt_overflow_preserves_unknown_and_closes_global_admission() {
    let budget = shared_budget::SharedBudget::new();
    let (handle, endpoint) = work_service::channel_with_budget("g".into(), budget.clone());
    let request: WorkRequest = serde_json::from_value(json!({"method":"work.item.command","params":{"type":"rename","itemId":"item","expectedRevision":0,"title":"renamed"}})).unwrap();
    handle.try_request(request).unwrap();
    let command = endpoint.try_recv().unwrap();
    let (_, bytes) = budget.snapshot();
    let _other_lane = budget
        .try_reserve(shared_budget::MAX_RETAINED_BYTES - bytes)
        .unwrap();
    assert!(endpoint
        .complete(command.ticket, Ok(json!({"receipt":"x".repeat(10000)})))
        .is_err());
    assert!(budget.try_reserve(0).is_err());
    assert!(matches!(
        handle.poll().as_slice(),
        [work_service::WorkEvent::Completed {
            result: Err(work_service::WorkServiceError::Unknown),
            ..
        }]
    ));
}

#[test]
fn dropping_last_work_consumer_releases_results_but_not_unsettled_mutations() {
    let budget = shared_budget::SharedBudget::new();
    let (handle, endpoint) = work_service::channel_with_budget("g".into(), budget.clone());
    let clone = handle.clone();
    let request: WorkRequest =
        serde_json::from_value(json!({"method":"work.library.read","params":{}})).unwrap();
    handle.try_request(request.clone()).unwrap();
    let completed = endpoint.try_recv().unwrap();
    endpoint
        .complete(completed.ticket, Ok(json!({"items":[]})))
        .unwrap();
    let mutation: WorkRequest = serde_json::from_value(json!({"method":"work.item.command","params":{"type":"rename","itemId":"i","expectedRevision":0,"title":"new"}})).unwrap();
    handle.try_request(mutation).unwrap();
    let dispatched = endpoint.try_recv().unwrap();
    drop(handle);
    assert_eq!(budget.snapshot().0, 2);
    drop(clone);
    assert_eq!(budget.snapshot().0, 1);
    endpoint
        .complete(dispatched.ticket, Ok(json!({"items":[]})))
        .unwrap();
    assert_eq!(budget.snapshot(), (0, 0));
}
#[test]
fn finance_shares_completed_capacity_and_actual_dpapi_source_store_reopens() {
    use finance_service::{FinanceEvent, FinanceServiceError};
    use musebench_core::finance_protocol::FinanceRequest;
    let (root, profile) = fixture();
    let launch = |generation: &str| {
        let (control, _ui) = app_control::channel(generation.into());
        HostOwner::launch(
            profile.clone(),
            HostConfig {
                directory: repo(),
                node: repo().join("artifacts/rust-migration/runtime-download/node.exe"),
                generation: generation.into(),
            },
            control,
        )
        .unwrap()
    };
    let mut owner = launch("finance-fixture-a");
    wait_until(|| owner.handle.is_ready());
    let finance = owner.handle.new_finance_channel().unwrap();
    let request = |method: &str, params: serde_json::Value| {
        serde_json::from_value::<FinanceRequest>(json!({"method":method,"params":params})).unwrap()
    };
    let collect = |service: &finance_service::FinanceServiceHandle| {
        let mut result = None;
        wait_until(|| {
            for event in service.poll() {
                if let FinanceEvent::Completed { result: r, .. } = event {
                    result = Some(r);
                }
            }
            result.is_some()
        });
        result.unwrap()
    };
    finance
        .try_request(request(
            "finance.summary.read",
            json!({"month":"2026-11","currency":"USD"}),
        ))
        .unwrap();
    let summary = collect(&finance).unwrap();
    assert_eq!(summary["revision"], 0);
    assert_eq!(summary["protectedStorage"], true);
    finance.try_request(request("finance.command",json!({"revision":0,"command":{"type":"budget","currency":"USD","category":"Synthetic","amountMinor":12345}}))).unwrap();
    assert!(collect(&finance).is_ok());
    let original = std::fs::read(root.join("profiles/run/finance/finance.bin")).unwrap();
    assert_eq!(&original[..4], b"MBFE");
    assert!(!original.windows(9).any(|w| w == b"Synthetic"));
    // One lifecycle reservation plus completed-unconsumed Code/Work/Finance occupy the same 32 slots.
    let work = owner.handle.new_work_channel().unwrap();
    for _ in 0..10 {
        admit_capacity_snapshot(&owner.handle);
    }
    for _ in 0..10 {
        work.try_request(
            serde_json::from_value(json!({"method":"work.library.read","params":{}})).unwrap(),
        )
        .unwrap();
    }
    for _ in 0..5 {
        finance
            .try_request(request(
                "finance.summary.read",
                json!({"month":"2026-11","currency":"USD"}),
            ))
            .unwrap();
    }
    wait_until(|| owner.handle.accounting().0 == 26);
    for _ in 0..6 {
        admit_capacity_snapshot(&owner.handle);
    }
    wait_until(|| owner.handle.accounting().0 == 32);
    std::thread::sleep(Duration::from_millis(350));
    assert_eq!(owner.handle.accounting().0, 32);
    assert!(matches!(
        finance.try_request(request(
            "finance.summary.read",
            json!({"month":"2026-11","currency":"USD"})
        )),
        Err(FinanceServiceError::Busy)
    ));
    finance.poll();
    let clean = owner.shutdown();
    assert!(clean.fully_confirmed(), "{clean:?}");
    drop(owner);
    drop(finance);
    drop(work);
    let mut owner = launch("finance-fixture-b");
    wait_until(|| owner.handle.is_ready());
    let finance = owner.handle.new_finance_channel().unwrap();
    finance
        .try_request(request(
            "finance.summary.read",
            json!({"month":"2026-11","currency":"USD"}),
        ))
        .unwrap();
    let reopened = collect(&finance).unwrap();
    assert_eq!(reopened["revision"], 1);
    assert_eq!(reopened["budgets"]["USD:Synthetic"], 12345);
    assert_eq!(
        std::fs::read(root.join("profiles/run/finance/finance.bin")).unwrap(),
        original
    );
    let clean = owner.shutdown();
    assert!(clean.fully_confirmed(), "{clean:?}");
    drop(owner);
    drop(finance);
    // Actual native DPAPI unwrap succeeds, then GCM rejects corruption. The
    // source store keeps exact bytes and unrelated host domains still close.
    let mut corrupt = original.clone();
    *corrupt.last_mut().unwrap() ^= 1;
    let file = root.join("profiles/run/finance/finance.bin");
    std::fs::write(&file, &corrupt).unwrap();
    let mut owner = launch("finance-fixture-corrupt");
    wait_until(|| owner.handle.is_ready());
    let finance = owner.handle.new_finance_channel().unwrap();
    finance
        .try_request(request(
            "finance.summary.read",
            json!({"month":"2026-11","currency":"USD"}),
        ))
        .unwrap();
    assert!(collect(&finance).is_err());
    assert_eq!(std::fs::read(&file).unwrap(), corrupt);
    let clean = owner.shutdown();
    assert!(clean.fully_confirmed(), "{clean:?}");
    drop(owner);
    drop(finance);
    drop(profile);
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn finance_close_waits_for_dispatched_settlement_then_revokes_only_its_owner() {
    use finance_service::{FinanceOperation, FinanceUiIntent};
    let budget = shared_budget::SharedBudget::new();
    let (h, e) = finance_service::channel_with_budget("g".into(), budget.clone());
    let request = serde_json::from_value(
        json!({"method":"finance.command","params":{"revision":0,"command":{"type":"forget"}}}),
    )
    .unwrap();
    h.try_request(request).unwrap();
    let command = e.try_recv().unwrap();
    h.close();
    assert_eq!(budget.snapshot().0, 2);
    assert!(e.try_recv().is_none());
    e.complete(command.ticket, Ok(json!({"revision":1})))
        .unwrap();
    assert_eq!(budget.snapshot().0, 0);
    let revoke = e.try_recv().unwrap();
    assert!(matches!(
        revoke.operation,
        FinanceOperation::Native(FinanceUiIntent::RevokeOwner)
    ));
    assert_eq!(budget.snapshot().0, 1);
    e.complete(revoke.ticket, Ok(json!({"revoked":true})))
        .unwrap();
    assert_eq!(budget.snapshot().0, 0);
    assert!(e.try_recv().is_none());
}

// Shared supplied-data helpers used by the actual Work and shell module tests.
#[path = "continuation_measurement_work/cases.rs"]
mod continuation_measurement_work_tests;
