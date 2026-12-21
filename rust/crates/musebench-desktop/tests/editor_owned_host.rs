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
use editor_service::{EditorEvent, EditorOperation, EditorServiceHandle};
use host_service::{HostConfig, HostOwner};
use musebench_core::{code_protocol::*, editor::EditorSource};
use serde_json::{json, Value};
use std::{
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

fn wait(mut predicate: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(15);
    while !predicate() {
        assert!(Instant::now() < deadline, "owned editor fixture deadline");
        std::thread::sleep(Duration::from_millis(5));
    }
}
fn editor_result(
    editor: &EditorServiceHandle,
) -> Result<Value, editor_service::EditorServiceError> {
    let mut result = None;
    wait(|| {
        for EditorEvent::Completed { result: value, .. } in editor.poll() {
            result = Some(value);
        }
        result.is_some()
    });
    result.unwrap()
}

#[test]
fn sole_owned_actor_carries_editor_and_retains_completed_results_in_global_budget() {
    let generation = "owned-editor-rust";
    let root = std::env::temp_dir().join(format!(
        "musebench-editor-{}-{}",
        std::process::id(),
        app_control::now_ms()
    ));
    std::fs::create_dir_all(root.join("profiles/run")).unwrap();
    std::fs::create_dir(root.join("project")).unwrap();
    std::fs::write(root.join(".musebench-rust-pilot-fixture.json"), r#"{"schemaVersion":1,"purpose":"MuseBench disposable Rust migration fixture","seed":20261105}"#).unwrap();
    let profile = Arc::new(
        musebench_platform::profile::PilotProfile::open(&root, &root.join("profiles/run")).unwrap(),
    );
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .canonicalize()
        .unwrap();
    let (control, _ui) = app_control::channel(generation.into());
    let mut owner = HostOwner::launch(
        profile.clone(),
        HostConfig {
            directory: repo.clone(),
            node: repo.join("artifacts/rust-migration/runtime-download/node.exe"),
            generation: generation.into(),
        },
        control,
    )
    .unwrap();
    wait(|| owner.handle.is_ready());
    let work = owner.handle.new_work_channel().unwrap();
    work.try_request(serde_json::from_value(json!({"method":"work.item.command","params":{"type":"create","kind":"design","title":"Owned Rust editor"}})).unwrap()).unwrap();
    let mut item = None;
    wait(|| {
        for event in work.poll() {
            if let work_service::WorkEvent::Completed { result, .. } = event {
                item = Some(result.unwrap()["itemId"].as_str().unwrap().to_owned());
            }
        }
        item.is_some()
    });
    let item = item.unwrap();
    let editor = owner.handle.new_editor_channel().unwrap();
    editor
        .submit(EditorOperation::Register {
            view_id: "owned-view".into(),
            navigation_epoch: 1,
            item_id: item.clone(),
            methods: musebench_core::editor::EDITOR_METHODS
                .iter()
                .map(|method| (*method).into())
                .collect(),
            commands: vec![],
        })
        .unwrap();
    let registered = editor_result(&editor).unwrap();
    assert_eq!(registered["binding"]["kind"], "design");
    assert_eq!(
        registered["assetTransport"]["header"],
        "x-musebench-editor-view"
    );
    let token = registered["binding"]["token"].as_str().unwrap();
    let source = EditorSource {
        generation: generation.into(),
        view_id: "owned-view".into(),
        navigation_epoch: 1,
        url: musebench_core::editor::EDITOR_DOCUMENT_URL.into(),
        top_frame: true,
    };
    let page = |id: &str, method: &str, params: Value| {
        EditorOperation::Dispatch { source: (&source).into(), request: Box::new(serde_json::from_value(json!({"generation":generation,"viewId":"owned-view","navigationEpoch":1,"itemId":item,"token":token,"requestId":id,"method":method,"params":params})).unwrap()) }
    };
    editor
        .submit(page("read", "work.document.read", json!({"itemId":item})))
        .unwrap();
    assert_eq!(
        editor_result(&editor).unwrap()["reply"]["document"]["title"],
        "Owned Rust editor"
    );
    editor.submit(page("stage", "editor.draft.begin", json!({"kind":"design","baseRevision":0,"editSequence":1,"totalBytes":1,"sha256":"a".repeat(64)}))).unwrap();
    let staged = editor_result(&editor).unwrap()["reply"]["handle"]
        .as_str()
        .unwrap()
        .to_owned();
    let refused = owner.shutdown();
    assert!(!refused.fully_confirmed());
    assert!(refused.error.is_some());
    assert!(owner.handle.is_ready());
    assert!(!owner.handle.is_closed());
    let still_code = owner
        .handle
        .submit(CodeOperation::CodeSnapshot(CodeSnapshotParams {}))
        .unwrap();
    let mut code_response = None;
    wait(|| {
        code_response = owner.handle.take_response(&still_code);
        code_response.is_some()
    });
    assert!(code_response.unwrap().is_ok());
    editor
        .submit(page(
            "cancel",
            "editor.draft.cancel",
            json!({"handle":staged}),
        ))
        .unwrap();
    assert_eq!(editor_result(&editor).unwrap()["reply"]["cancelled"], true);
    editor.submit(page("commit", "work.document.commit", json!({"itemId":item,"expectedRevision":0,"operations":[{"type":"rename","title":"Saved through same actor"},{"type":"replaceAssets","assets":[]}]}))).unwrap();
    assert_eq!(editor_result(&editor).unwrap()["reply"]["revision"], 1);
    let foreign = owner.handle.new_editor_channel().unwrap();
    foreign
        .submit(EditorOperation::Revoke {
            view_id: "owned-view".into(),
        })
        .unwrap();
    assert!(matches!(
        editor_result(&foreign),
        Err(editor_service::EditorServiceError::Denied)
    ));
    // Thirty-one completed but unread editor receipts plus lifecycle share all
    // slots; Code cannot bypass that accounting with another mailbox.
    for _ in 0..31 {
        // Busy is a pre-enqueue admission refusal in this leaf. Query only;
        // registration/commit/revoke and all other errors are never retried.
        wait(|| match editor.submit(EditorOperation::ShutdownState {}) {
            Ok(_) => true,
            Err(editor_service::EditorServiceError::Busy) => false,
            Err(error) => panic!("capacity query admission failed: {error}"),
        });
    }
    wait(|| owner.handle.accounting().0 == 32);
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(owner.handle.accounting().0, 32);
    assert!(owner
        .handle
        .submit(CodeOperation::CodeSnapshot(CodeSnapshotParams {}))
        .is_err());
    let mut received = 0;
    wait(|| {
        received += editor.poll().len();
        received == 31
    });
    editor
        .submit(EditorOperation::Revoke {
            view_id: "owned-view".into(),
        })
        .unwrap();
    assert_eq!(editor_result(&editor).unwrap(), json!({"revoked":true}));
    let cleanup = owner.shutdown();
    assert!(cleanup.fully_confirmed(), "{cleanup:?}");
    drop(owner);
    drop(editor);
    drop(foreign);
    drop(work);
    drop(profile);
    assert!(!root.join("profiles/run/.rust-host-owner.json").exists());
    std::fs::remove_dir_all(root).unwrap();
}

// Shared supplied-data helpers used by the actual Work and shell module tests.
#[path = "continuation_measurement_work/cases.rs"]
mod continuation_measurement_work_tests;
