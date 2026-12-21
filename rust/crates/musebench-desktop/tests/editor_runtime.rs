include!("support/shell_integration_modules.rs");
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
#[allow(dead_code)]
#[path = "../src/continuation_shell.rs"]
mod continuation_shell;
#[allow(dead_code)]
#[path = "../src/continuation_workloads.rs"]
mod continuation_workloads;
#[allow(dead_code)]
#[path = "../src/editor_runtime.rs"]
mod editor_runtime;
#[allow(dead_code)]
#[path = "../src/editor_service.rs"]
mod editor_service;
#[allow(dead_code)]
#[path = "../src/editor_view.rs"]
mod editor_view;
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
#[path = "../src/native_work_golden_observer.rs"]
mod native_work_golden_observer;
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
use editor_runtime::*;
use serde_json::json;
use std::fs;

#[test]
fn native_callback_acceptance_reserves_two_views_against_other_lane_bytes() {
    use musebench_core::editor::{EditorRequest, EditorSource, EDITOR_DOCUMENT_URL};
    let budget = shared_budget::SharedBudget::new();
    let (a, ea) = editor_service::channel_with_budget("g1".into(), budget.clone());
    let (b, eb) = editor_service::channel_with_budget("g1".into(), budget.clone());
    let callback = |view: &str| {
        let source = EditorSource {
            generation: "g1".into(),
            view_id: view.into(),
            navigation_epoch: 1,
            url: EDITOR_DOCUMENT_URL.into(),
            top_frame: true,
        };
        let request = Box::new(EditorRequest {
            generation: "g1".into(),
            view_id: view.into(),
            navigation_epoch: 1,
            item_id: "item1".into(),
            token: "a".repeat(43),
            request_id: "r1".into(),
            method: "editor.draft.chunk".into(),
            params: json!({"handle":"draft1","cursor":0,"text":"x".repeat(65536)}),
        });
        (source, request)
    };
    let mut other: Vec<_> = (0..7)
        .map(|_| budget.try_reserve(1024 * 1024).unwrap())
        .collect();
    other.push(budget.try_reserve(1024 * 1024 - 150_000).unwrap());
    let (source, request) = callback("view1");
    let first = AdmittedEditorRequest::admit(&a, source, request).unwrap();
    let one = budget.snapshot();
    assert_eq!(one.0, 9);
    let (source, request) = callback("view2");
    let second = AdmittedEditorRequest::admit(&b, source, request).unwrap();
    let both = budget.snapshot();
    assert_eq!(both.0, 10);
    assert!(both.1 > one.1 + 65536);
    assert!(both.1 <= shared_budget::MAX_RETAINED_BYTES);
    let (source, request) = callback("view1");
    assert!(matches!(
        AdmittedEditorRequest::admit(&a, source, request),
        Err(editor_service::EditorServiceError::Busy)
    ));
    assert_eq!(budget.snapshot(), both);
    assert!(ea.try_recv().is_none());
    assert!(eb.try_recv().is_none());
    let ticket = first.dispatch(&a).unwrap();
    assert_eq!(budget.snapshot(), both);
    ea.try_recv().unwrap();
    ea.complete_framed(ticket, Ok(json!({})), Some(64)).unwrap();
    assert_eq!(budget.snapshot().0, 10);
    assert_eq!(a.poll().len(), 1);
    assert_eq!(budget.snapshot().0, 9);
    drop(second);
    assert_eq!(
        budget.snapshot(),
        (8, shared_budget::MAX_RETAINED_BYTES - 150_000)
    );
    drop(other);
    assert_eq!(budget.snapshot(), (0, 0));
}

#[test]
fn confirmed_flush_is_retained_until_the_corresponding_page_reply_and_queue_settle() {
    let mut gate = EditorCloseProof::default();
    gate.record(&json!({"status":"confirmed","editSequence":3,"revision":4}))
        .unwrap();
    assert!(!gate.ready(Some(4), 1, 0).unwrap());
    assert!(!gate.ready(Some(4), 0, 1).unwrap());
    assert!(gate.ready(Some(4), 0, 0).unwrap());
    assert!(gate.ready(Some(5), 0, 0).is_err());
    let lifecycle = json!({"editSequence":3,"dirty":false,"savedSequence":3,"savedRevision":4,"pendingMutations":0,"pendingTransfers":0,"pendingDrafts":0,"outcomeUnknown":false,"flushState":"idle"});
    assert!(gate.verify_lifecycle(&lifecycle).is_ok());
    let mut newer = lifecycle;
    newer["editSequence"] = json!(4);
    newer["dirty"] = json!(true);
    assert!(gate.verify_lifecycle(&newer).is_err());
    let mut unknown = EditorCloseProof::default();
    assert!(unknown
        .record(&json!({"status":"unknown","editSequence":3,"revision":4}))
        .is_err());
    assert!(!unknown.ready(Some(4), 0, 0).unwrap());
}

#[test]
fn bundle_serves_only_checked_manifest_resources_and_never_decodes_path_escape() {
    let root = std::env::temp_dir().join(format!("musebench-editor-bundle-{}", std::process::id()));
    let bundle = root.join("dist-editor");
    fs::create_dir_all(bundle.join(".vite")).unwrap();
    fs::create_dir_all(bundle.join("assets")).unwrap();
    fs::write(bundle.join(".vite/manifest.json"),r#"{"index.html":{"file":"assets/editor-a.js","isEntry":true,"css":["assets/editor-a.css"]}}"#).unwrap();
    fs::write(
        bundle.join("index.html"),
        "<!doctype html><script type=module src='./assets/editor-a.js'></script>",
    )
    .unwrap();
    fs::write(
        bundle.join("assets/editor-a.js"),
        "export const editor=true;",
    )
    .unwrap();
    fs::write(bundle.join("assets/editor-a.css"), "main{color:white}").unwrap();
    fs::write(bundle.join("secret.txt"), "not a manifest resource").unwrap();
    let loaded = EditorBundle::load(&bundle).unwrap();
    assert_eq!(
        loaded
            .resource("https://musebench-editor.localhost/assets/editor-a.js")
            .unwrap()
            .mime,
        "text/javascript"
    );
    for url in [
        "file:///secret.txt",
        "https://remote.invalid/assets/editor-a.js",
        "https://musebench-editor.localhost/secret.txt",
        "https://musebench-editor.localhost/.vite/manifest.json",
        "https://musebench-editor.localhost/assets/../secret.txt",
        "https://musebench-editor.localhost/%2e%2e/secret.txt",
        "https://musebench-editor.localhost/index.html?script=evil",
    ] {
        assert!(loaded.resource(url).is_none(), "{url}");
    }
    fs::write(
        bundle.join(".vite/manifest.json"),
        r#"{"index.html":{"file":"../secret.txt","isEntry":true}}"#,
    )
    .unwrap();
    assert!(EditorBundle::load(&bundle).is_err());
    drop(loaded);
    fs::remove_dir_all(root).unwrap();
}
#[test]
fn asset_origin_policy_is_exact_literal_loopback_and_resource_path_is_closed() {
    assert!(EditorAssetTransport::validate(
        "http://127.0.0.1:32123",
        "x-musebench-editor-view",
        &"a".repeat(43)
    )
    .is_ok());
    for origin in [
        "http://localhost:32123",
        "http://127.0.0.1:032123",
        "http://127.0.0.1:0",
        "http://127.0.0.1:32123/",
        "https://remote.invalid",
    ] {
        assert!(
            EditorAssetTransport::validate(origin, "x-musebench-editor-view", &"a".repeat(43))
                .is_err()
        );
    }
    let transport = EditorAssetTransport::validate(
        "http://127.0.0.1:32123",
        "x-musebench-editor-view",
        &"a".repeat(43),
    )
    .unwrap();
    assert!(transport.allows(
        "http://127.0.0.1:32123/asset/item1/image1?access=xyz",
        "GET"
    ));
    for (url, method) in [
        ("http://127.0.0.1:32123/asset/item1/image1", "POST"),
        ("http://127.0.0.1:32124/asset/item1/image1", "GET"),
        ("http://127.0.0.1:32123/asset/../image1", "GET"),
        ("http://127.0.0.1:32123/arbitrary", "GET"),
        ("http://127.0.0.1:32123/asset/item1/image1/extra", "GET"),
    ] {
        assert!(!transport.allows(url, method));
    }
}

// Shared supplied-data helpers used by the actual Work and shell module tests.
#[path = "continuation_measurement_work/cases.rs"]
mod continuation_measurement_work_tests;
