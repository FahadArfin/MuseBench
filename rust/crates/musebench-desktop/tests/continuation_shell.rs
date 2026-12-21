//! Native callback/headless coverage; actual Windows UIA acceptance is separate.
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
use continuation_shell::observation::NativeObservation;
use musebench_platform::{accessibility::*, services::NativeActionContext};
use serde_json::json;

fn measured() -> app_control::InspectedControl {
    let mut control =
        app_control::InspectedControl::new("native.work", "button", "Work", true, false);
    control.bounds = json!({"x":12,"y":24,"width":90,"height":32});
    control
}
fn action(revision: u64) -> AccessibilityActionRequest {
    AccessibilityActionRequest {
        context: NativeActionContext {
            generation: 7,
            window_id: "native-window".into(),
            action_id: "focus".into(),
        },
        revision,
        control_id: "native.work".into(),
        action: AccessibilityAction::Invoke,
    }
}
#[test]
fn observed_frame_publishes_real_bounds_without_revising_identical_paints() {
    let (control, _requests) = app_control::channel("generation".into());
    let mut state = NativeObservation::new(7, "native-window".into(), control.clone()).unwrap();
    assert!(state.current.is_none());
    assert_eq!(control.lifecycle_snapshot()["blocked"], true);
    assert_eq!(
        state.publish(
            true,
            vec![measured()],
            FocusOwner::None,
            json!({"route":"work"})
        ),
        Ok(true)
    );
    assert_eq!(state.revision, 1);
    assert_eq!(state.publisher.borrow().nodes()[0].bounds.x, 12.);
    assert_eq!(
        state.publish(
            true,
            vec![measured()],
            FocusOwner::None,
            json!({"route":"work"})
        ),
        Ok(false)
    );
    assert!(state.publisher.borrow().admit(&action(1)).is_ok());
}
#[test]
fn hidden_frame_revokes_retained_control_until_fresh_paint() {
    let (control, _requests) = app_control::channel("generation".into());
    let mut state = NativeObservation::new(7, "native-window".into(), control.clone()).unwrap();
    state
        .publish(
            true,
            vec![measured()],
            FocusOwner::None,
            json!({"route":"work"}),
        )
        .unwrap();
    assert!(state
        .publish(
            false,
            vec![measured()],
            FocusOwner::None,
            json!({"route":"work"})
        )
        .is_err());
    assert!(state.current.is_none());
    assert_eq!(control.lifecycle_snapshot()["blocked"], true);
    assert_eq!(
        state.publisher.borrow().admit(&action(1)),
        Err(AccessibilityError::Unpublished)
    );
    state
        .publish(
            true,
            vec![measured()],
            FocusOwner::None,
            json!({"route":"work"}),
        )
        .unwrap();
    assert_eq!(
        state.publisher.borrow().admit(&action(1)),
        Err(AccessibilityError::StaleRevision)
    );
    assert!(state.publisher.borrow().admit(&action(2)).is_ok());
}

#[test]
fn revoked_readiness_preserves_revision_capture_and_pending_native_settlement() {
    use musebench_core::app_control::*;
    let (control, requests) = app_control::channel("generation".into());
    control.publish_revision(9);
    let request = SemanticRequest {
        request_id: "capture-revoke".into(),
        window_generation: "generation".into(),
        expected_revision: 9,
        deadline_ms: app_control::now_ms() + 6000,
        operation: SemanticOperation::Screenshot,
        args: SemanticArgs::Empty(EmptyArgs {}),
    };
    let pending = control.submit(request).unwrap();
    let call = requests.try_claim(9, app_control::now_ms()).unwrap();
    control.revoke_revision();
    assert_eq!(control.lifecycle_snapshot()["blocked"], true);
    assert_eq!(control.lifecycle_snapshot()["revision"], 9);
    assert!(!control.is_idle());
    call.complete_capture(9, vec![42; 8]).unwrap();
    let reply = pending.wait().unwrap();
    assert!(control.is_idle());
    assert_eq!(
        control
            .read_capture(&CaptureChunkRequest {
                request_id: "capture-revoke".into(),
                window_generation: "generation".into(),
                handle: reply.value["handle"].as_str().unwrap().into(),
                offset: 0,
                max_bytes: 8
            })
            .unwrap()
            .data,
        "KioqKioqKio="
    );
    control.publish_revision(10);
    assert_eq!(control.lifecycle_snapshot()["blocked"], false);
    assert_eq!(control.lifecycle_snapshot()["revision"], 10);
}

// Shared supplied-data helpers used by the actual Work and shell module tests.
#[path = "continuation_measurement_work/cases.rs"]
mod continuation_measurement_work_tests;
