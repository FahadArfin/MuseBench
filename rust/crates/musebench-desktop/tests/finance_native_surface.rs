//! Synthetic native Finance lifecycle tests. No installed profile or provider.
#![allow(dead_code)]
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
#[path = "../src/finance.rs"]
mod finance;
#[allow(dead_code)]
#[path = "../src/finance_files.rs"]
mod finance_files;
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
use continuation_shell::SurfaceClose;
use finance::FinancePanel;
use finance_service::{FinanceOperation, FinanceServiceError, FinanceUiIntent};
use musebench_core::finance_protocol::*;
use musebench_platform::background::CloseGate;
use serde_json::json;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

fn begin() -> SurfaceClose {
    SurfaceClose::Begin {
        request_id: "close-finance-1".into(),
    }
}
fn poll() -> SurfaceClose {
    SurfaceClose::Poll {
        request_id: "close-finance-1".into(),
    }
}
#[test]
fn native_close_waits_for_dispatched_mutation_and_actual_revoke_once() {
    let (service, endpoint) = finance_service::channel("native-generation".into());
    let observer = service.clone(); // Read-only close evidence, never an event consumer.
    service
        .try_request(FinanceRequest::Command(CommandRequest {
            revision: 0,
            command: FinanceCommand::Forget,
        }))
        .unwrap();
    let mutation = endpoint.try_recv().unwrap();
    let mut panel = FinancePanel::new(service, "2026-11", || {});
    assert!(panel.close_native("stale-generation", begin()).is_none());
    assert!(!observer.close_status().unwrap().requested);
    assert!(panel.close_native("native-generation", poll()).is_none());
    assert!(panel.close_native("native-generation", begin()).is_none());
    assert_eq!(observer.close_status().unwrap().outstanding, 1);
    assert!(matches!(
        observer.try_request(FinanceRequest::Summary(SummaryRequest {
            month: "2026-11".into(),
            currency: "USD".into(),
            sample: None
        })),
        Err(FinanceServiceError::Closed)
    ));
    panel.refresh();
    panel.command(FinanceCommand::StopQuestion);
    panel.confirm_muse();
    assert!(endpoint.try_recv().is_none());
    assert!(panel
        .close_native(
            "native-generation",
            SurfaceClose::Poll {
                request_id: "different-close".into()
            }
        )
        .is_none());
    endpoint
        .complete(mutation.ticket, Ok(json!({"revision":1})))
        .unwrap();
    assert!(panel.close_native("native-generation", poll()).is_none());
    let revoke = endpoint.try_recv().unwrap();
    assert!(matches!(
        revoke.operation,
        FinanceOperation::Native(FinanceUiIntent::RevokeOwner)
    ));
    assert!(panel.close_native("native-generation", begin()).is_none());
    assert!(endpoint.try_recv().is_none());
    endpoint
        .complete(revoke.ticket, Ok(json!({"revoked":true})))
        .unwrap();
    let receipt = panel.close_native("native-generation", poll()).unwrap();
    assert_eq!(receipt.owner_id, "finance");
    assert!(receipt.persisted && receipt.confirmed && !receipt.unknown);
    let mut gate = CloseGate::new("native-generation", ["finance"]);
    assert!(gate.begin("native-generation", "close-finance-1"));
    assert!(!gate.record("stale-generation", "close-finance-1", receipt.clone()));
    assert!(!gate.record("native-generation", "different-close", receipt.clone()));
    assert!(gate.record("native-generation", "close-finance-1", receipt));
    assert!(gate.can_close());
    assert!(panel.close_native("native-generation", poll()).is_none());
    assert!(panel.close_native("native-generation", begin()).is_none());
    assert!(observer.close_status().unwrap().persistence_drained());
}

#[test]
fn native_close_cancels_undispatched_work_without_cancelling_dispatched_lifetimes() {
    let (service, endpoint) = finance_service::channel("g".into());
    service
        .try_request(FinanceRequest::Command(CommandRequest {
            revision: 0,
            command: FinanceCommand::Forget,
        }))
        .unwrap();
    let mut panel = FinancePanel::new(service, "2026-11", || {});
    assert!(panel.close_native("g", begin()).is_none());
    let only_command = endpoint.try_recv().unwrap();
    assert!(matches!(
        only_command.operation,
        FinanceOperation::Native(FinanceUiIntent::RevokeOwner)
    ));
    endpoint
        .complete(only_command.ticket, Ok(json!({"revoked":true})))
        .unwrap();
    assert!(panel.close_native("g", poll()).unwrap().confirmed);
}

#[test]
fn native_close_errors_and_consumed_unknown_never_become_persistence_receipts() {
    for failure in [
        FinanceServiceError::Unknown,
        FinanceServiceError::Unavailable,
    ] {
        let (service, endpoint) = finance_service::channel("g".into());
        service
            .try_request(FinanceRequest::Command(CommandRequest {
                revision: 0,
                command: FinanceCommand::Forget,
            }))
            .unwrap();
        let mutation = endpoint.try_recv().unwrap();
        endpoint.complete(mutation.ticket, Err(failure)).unwrap();
        let mut panel = FinancePanel::new(service, "2026-11", || {});
        panel.poll();
        assert!(panel.close_native("g", begin()).is_none());
        let revoke = endpoint.try_recv().unwrap();
        endpoint
            .complete(revoke.ticket, Ok(json!({"revoked":true})))
            .unwrap();
        let receipt = panel.close_native("g", poll()).unwrap();
        assert!(receipt.unknown && !receipt.persisted && !receipt.confirmed);
        assert!(!endpoint.is_retired());
        assert!(panel.close_native("g", poll()).is_none());
    }
}

#[test]
fn native_close_transport_loss_does_not_confirm_inflight_mutation() {
    let (service, endpoint) = finance_service::channel("g".into());
    service
        .try_request(FinanceRequest::Command(CommandRequest {
            revision: 0,
            command: FinanceCommand::Forget,
        }))
        .unwrap();
    endpoint.try_recv().unwrap();
    let mut panel = FinancePanel::new(service, "2026-11", || {});
    panel.close_native("g", begin());
    endpoint.close();
    panel.poll();
    let receipt = panel.close_native("g", poll()).unwrap();
    assert!(receipt.unknown && !receipt.persisted);
}

#[test]
fn native_close_preserves_unconsumed_negative_cleanup_acknowledgment() {
    for complete_before_close in [false, true] {
        let (service, endpoint) = finance_service::channel("g".into());
        let mut panel = FinancePanel::new(service, "2026-11", || {});
        panel.command(FinanceCommand::StopQuestion);
        let stop = endpoint.try_recv().unwrap();
        if complete_before_close {
            endpoint
                .complete(
                    stop.ticket.clone(),
                    Ok(json!({"revision":0,"stopped":false})),
                )
                .unwrap();
        }
        assert!(panel.close_native("g", begin()).is_none());
        if !complete_before_close {
            endpoint
                .complete(stop.ticket, Ok(json!({"revision":0,"stopped":false})))
                .unwrap();
        }
        let revoke = endpoint.try_recv().unwrap();
        endpoint
            .complete(revoke.ticket, Ok(json!({"revoked":true})))
            .unwrap();
        let receipt = panel.close_native("g", poll()).unwrap();
        assert!(
            receipt.unknown && !receipt.persisted,
            "a discarded negative Stop acknowledgment is not a cleanup receipt"
        );
    }
}

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .canonicalize()
        .unwrap()
}
fn wait_until(mut predicate: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(15);
    while !predicate() {
        assert!(
            Instant::now() < deadline,
            "synthetic native Finance fixture deadline"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}
#[test]
fn actual_owned_dpapi_source_budget_native_close_then_host_shutdown() {
    let root = std::env::temp_dir().join(format!(
        "musebench-native-finance-close-{}-{}",
        std::process::id(),
        app_control::now_ms()
    ));
    std::fs::create_dir_all(root.join("profiles/run")).unwrap();
    std::fs::create_dir(root.join("project")).unwrap();
    std::fs::write(root.join(".musebench-rust-pilot-fixture.json"),r#"{"schemaVersion":1,"purpose":"MuseBench disposable Rust migration fixture","seed":20261105}"#).unwrap();
    let profile = Arc::new(
        musebench_platform::profile::PilotProfile::open(&root, &root.join("profiles/run")).unwrap(),
    );
    let (control, _ui) = app_control::channel("native-finance-real-close".into());
    let mut owner = host_service::HostOwner::launch(
        profile.clone(),
        host_service::HostConfig {
            directory: repo(),
            node: repo().join("artifacts/rust-migration/runtime-download/node.exe"),
            generation: "native-finance-real-close".into(),
        },
        control,
    )
    .unwrap();
    wait_until(|| owner.handle.is_ready());
    let service = owner.handle.new_finance_channel().unwrap();
    let status = service.clone(); // Never polls; the actual panel remains the only consumer.
    let mut panel = FinancePanel::new(service, "2026-11", || {});
    panel.refresh();
    wait_until(|| {
        panel.poll();
        panel.revision == Some(0)
    });
    panel.command(FinanceCommand::Budget {
        currency: "USD".into(),
        category: "Synthetic native close".into(),
        amount_minor: 12345,
    });
    wait_until(|| {
        panel.poll();
        panel.revision == Some(1)
    });
    let ciphertext = std::fs::read(root.join("profiles/run/finance/finance.bin")).unwrap();
    assert_eq!(&ciphertext[..4], b"MBFE");
    assert!(!ciphertext
        .windows(22)
        .any(|w| w == b"Synthetic native close"));
    let mut receipt = panel.close_native("native-finance-real-close", begin());
    wait_until(|| {
        panel.poll();
        if receipt.is_none() {
            receipt = panel.close_native("native-finance-real-close", poll());
        }
        receipt.is_some()
    });
    let receipt = receipt.unwrap();
    assert!(receipt.persisted && receipt.confirmed && !receipt.unknown);
    assert!(status.close_status().unwrap().persistence_drained());
    let mut gate = CloseGate::new("native-finance-real-close", ["finance"]);
    assert!(gate.begin("native-finance-real-close", "close-finance-1"));
    assert!(gate.record("native-finance-real-close", "close-finance-1", receipt));
    assert!(gate.can_close());
    let shutdown = owner.shutdown();
    assert!(shutdown.fully_confirmed(), "{shutdown:?}");
    drop(panel);
    drop(status);
    drop(owner);
    drop(profile);
    std::fs::remove_dir_all(root).unwrap();
}

// Shared supplied-data helpers used by the actual Work and shell module tests.
#[path = "continuation_measurement_work/cases.rs"]
mod continuation_measurement_work_tests;
