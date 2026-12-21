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
use code_service::*;
use host_service::*;
use musebench_core::{code_protocol::*, code_state::*};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};
fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .canonicalize()
        .unwrap()
}
fn wait(mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(15);
    while !f() {
        assert!(Instant::now() < end, "fixture deadline");
        std::thread::sleep(Duration::from_millis(5));
    }
}
#[test]
fn closed_runtime_launch_is_explicit_and_default_remains_unavailable() {
    for enabled in [false, true] {
        let root = std::env::temp_dir().join(format!(
            "muse-closed-runtime-launch-{}-{}-{enabled}",
            std::process::id(),
            app_control::now_ms()
        ));
        std::fs::create_dir_all(root.join("profiles/run")).unwrap();
        std::fs::create_dir(root.join("project")).unwrap();
        std::fs::write(root.join(".musebench-rust-pilot-fixture.json"), r#"{"schemaVersion":1,"purpose":"MuseBench disposable Rust migration fixture","seed":20261105}"#).unwrap();
        let profile = Arc::new(
            musebench_platform::profile::PilotProfile::open(&root, &root.join("profiles/run"))
                .unwrap(),
        );
        let generation = format!("closed-runtime-launch-{enabled}");
        let (control, _) = app_control::channel(generation.clone());
        let launch = if enabled {
            HostOwner::launch_native_runtime_fixture
        } else {
            HostOwner::launch_native_control_fixture
        };
        let mut owner = launch(
            profile.clone(),
            HostConfig {
                directory: repo(),
                node: repo().join("artifacts/rust-migration/runtime-download/node.exe"),
                generation: generation.clone(),
            },
            control,
        )
        .unwrap();
        wait(|| owner.handle.is_ready());
        let mut service = CodeServiceHandle::new(owner.handle.clone(), generation);
        service
            .send(CodeCommand {
                selection_epoch: 0,
                target: None,
                operation: CodeOperation::CodeSnapshot(CodeSnapshotParams {}),
            })
            .unwrap();
        let mut capabilities = None;
        wait(|| {
            for event in service.poll() {
                if let CodeEvent::Completed { result, .. } = event {
                    let response = result.unwrap();
                    assert!(response.error.is_none(), "{:?}", response.error);
                    if let Some(CodeResult::CodeSnapshot(CodeData::Inline(snapshot))) =
                        response.result
                    {
                        capabilities = Some(snapshot.capabilities);
                    } else {
                        panic!("expected inline Code snapshot");
                    }
                }
            }
            capabilities.is_some()
        });
        let capabilities = capabilities.unwrap();
        assert!(capabilities.fixture);
        assert!(!capabilities.real_providers);
        assert_eq!(
            capabilities.availability[&CodeMethod::CodeRuntimeConnect].available,
            enabled
        );
        assert!(owner.shutdown().fully_confirmed());
        drop(service);
        drop(owner);
        drop(profile);
        assert!(!root
            .join("profiles/run/native-control/connection.json")
            .exists());
        assert!(!root.join("profiles/run/.rust-host-owner.json").exists());
        assert!(!root.join("profiles/run/.rust-profile-owner.json").exists());
        std::fs::remove_dir_all(root).unwrap();
    }
}
#[test]
fn shared_host_queue_rejects_before_dispatch_and_shutdown_drains_actual_receipts() {
    let root = std::env::temp_dir().join(format!(
        "muse-code-service-{}-{}",
        std::process::id(),
        app_control::now_ms()
    ));
    std::fs::create_dir_all(root.join("profiles/run")).unwrap();
    std::fs::create_dir(root.join("project")).unwrap();
    std::fs::write(root.join("project/note.txt"), "Synthetic fixture").unwrap();
    std::fs::write(root.join(".musebench-rust-pilot-fixture.json"),r#"{"schemaVersion":1,"purpose":"MuseBench disposable Rust migration fixture","seed":20261105}"#).unwrap();
    let profile = Arc::new(
        musebench_platform::profile::PilotProfile::open(&root, &root.join("profiles/run")).unwrap(),
    );
    let (control, _) = app_control::channel("task2-service".into());
    let mut owner = HostOwner::launch(
        profile.clone(),
        HostConfig {
            directory: repo(),
            node: repo().join("artifacts/rust-migration/runtime-download/node.exe"),
            generation: "task2-service".into(),
        },
        control,
    )
    .unwrap();
    wait(|| owner.handle.is_ready());
    let mut service = CodeServiceHandle::new(owner.handle.clone(), "task2-service".into());
    for _ in 0..31 {
        service
            .send(CodeCommand {
                selection_epoch: 0,
                target: None,
                operation: CodeOperation::CodeSnapshot(CodeSnapshotParams {}),
            })
            .unwrap();
    }
    assert!(service
        .send(CodeCommand {
            selection_epoch: 0,
            target: None,
            operation: CodeOperation::CodeSnapshot(CodeSnapshotParams {})
        })
        .is_err());
    assert_eq!(service.pending_count(), 31);
    assert_eq!(owner.handle.accounting().0, 32);
    // Completed responses remain in the shared budget until poll consumes them.
    std::thread::sleep(Duration::from_millis(80));
    assert_eq!(owner.handle.accounting().0, 32);
    let mut count = 0;
    wait(|| {
        for event in service.poll() {
            if let CodeEvent::Completed { result, .. } = event {
                assert!(result.is_ok());
                count += 1;
            }
        }
        count == 31
    });
    assert_eq!(service.pending_count(), 0);
    service
        .send(CodeCommand {
            selection_epoch: 0,
            target: None,
            operation: CodeOperation::CodeSnapshot(CodeSnapshotParams {}),
        })
        .unwrap();
    service.begin_close();
    assert!(
        !service.resume_close(),
        "unconsumed admission must keep the facade fenced"
    );
    assert!(service
        .send(CodeCommand {
            selection_epoch: 0,
            target: None,
            operation: CodeOperation::CodeSnapshot(CodeSnapshotParams {})
        })
        .is_err());
    wait(|| {
        let _ = service.poll();
        service.pending_count() == 0
    });
    assert!(service.resume_close());
    service
        .send(CodeCommand {
            selection_epoch: 0,
            target: None,
            operation: CodeOperation::CodeSnapshot(CodeSnapshotParams {}),
        })
        .unwrap();
    service.begin_close();
    let cleanup = owner.shutdown();
    assert!(cleanup.fully_confirmed(), "{cleanup:?}");
    let mut terminals = 0;
    wait(|| {
        for e in service.poll() {
            if matches!(e, CodeEvent::Completed { .. }) {
                terminals += 1;
            }
        }
        service.pending_count() == 0
    });
    assert_eq!(terminals, 1);
    drop(service);
    drop(owner);
    drop(profile);
    std::fs::remove_dir_all(root).unwrap();
}

// Shared supplied-data helpers used by the actual Work and shell module tests.
#[path = "continuation_measurement_work/cases.rs"]
mod continuation_measurement_work_tests;
