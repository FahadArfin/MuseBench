#[allow(dead_code)]
#[path = "../src/app_control.rs"]
mod app_control;
#[allow(dead_code)]
#[path = "../src/capture_windows.rs"]
mod capture_windows;
use app_control::*;
use musebench_core::app_control::*;
use serde_json::json;
static NEXT_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

fn request(operation: SemanticOperation, revision: u64) -> SemanticRequest {
    SemanticRequest {
        request_id: format!(
            "request-{}",
            NEXT_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ),
        window_generation: "generation-1".into(),
        expected_revision: revision,
        deadline_ms: now_ms() + 8000,
        operation,
        args: if operation == SemanticOperation::Navigate {
            SemanticArgs::Navigation(NavigationArgs {
                target: NavigationTarget::Code,
                section: None,
            })
        } else {
            SemanticArgs::Empty(EmptyArgs {})
        },
    }
}
#[test]
fn stale_window_cannot_navigate() {
    let (handle, ui) = channel("generation-1".into());
    let mut r = request(SemanticOperation::Navigate, 3);
    r.window_generation = "old".into();
    assert!(handle.submit(r).is_err());
    let pending = handle
        .submit(request(SemanticOperation::Navigate, 3))
        .unwrap();
    assert!(ui.try_claim(4, now_ms()).is_none());
    assert_eq!(pending.wait().unwrap_err().code, "expired");
}
#[test]
fn commit_then_timeout_is_not_retryable() {
    let (handle, ui) = channel("generation-1".into());
    let mut r = request(SemanticOperation::Navigate, 0);
    r.deadline_ms = now_ms() + 30;
    let pending = handle.submit(r).unwrap();
    let mut call = ui.try_claim(0, now_ms()).unwrap();
    call.commit(1, json!({"headings":["Code"],"controls":[]}));
    let result = pending.wait().unwrap();
    assert_eq!(result.value["navigation"]["committed"], true);
    assert_eq!(result.value["navigation"]["visualSettled"], false);
    assert_eq!(result.value["navigation"]["outcome"], "unknown");
    assert!(handle
        .submit(request(SemanticOperation::Navigate, 1))
        .is_err());
    call.complete_navigation(1, json!({"headings":["Code"],"controls":[]}));
    assert!(handle
        .submit(request(SemanticOperation::Navigate, 1))
        .is_ok());
}
#[test]
fn only_visible_controls_inspected() {
    let nodes = vec![
        InspectedControl::new("shown", "button", "Visible", true, false),
        InspectedControl::new("hidden", "textbox", "Secret", false, false),
        InspectedControl::new("remote", "document", "Provider", true, true),
    ];
    let inspected = inspect_window(
        "generation-1",
        7,
        vec!["Code".into()],
        nodes,
        json!({}),
        [0., 0., 900., 700.],
    );
    assert_eq!(inspected["controls"].as_array().unwrap().len(), 1);
    assert_eq!(inspected["controls"][0]["label"], "Visible");
    assert!(inspected.to_string().find("Secret").is_none());
}
#[test]
fn hidden_or_minimized_capture_denied() {
    assert!(validate_capture_window(false, false, true, 800, 600).is_err());
    assert!(validate_capture_window(true, true, true, 800, 600).is_err());
    assert!(validate_capture_window(true, false, false, 800, 600).is_err());
    assert!(validate_capture_window(true, false, true, 800, 600).is_ok());
}
#[test]
fn capture_lock_until_native_completion() {
    let (handle, ui) = channel("generation-1".into());
    let mut r = request(SemanticOperation::Screenshot, 0);
    r.deadline_ms = now_ms() + 25;
    let pending = handle.submit(r).unwrap();
    let call = ui.try_claim(0, now_ms()).unwrap();
    assert!(pending.wait().is_err());
    assert!(handle
        .submit(request(SemanticOperation::Screenshot, 0))
        .is_err());
    call.fail("capture-failed");
    assert!(handle
        .submit(request(SemanticOperation::Screenshot, 0))
        .is_ok());
}
#[test]
fn shutdown_blocks_new_calls() {
    let (handle, ui) = channel("generation-1".into());
    let pending = handle
        .submit(request(SemanticOperation::Navigate, 0))
        .unwrap();
    handle.shutdown();
    assert!(handle
        .submit(request(SemanticOperation::Navigate, 0))
        .is_err());
    assert!(ui.try_claim(0, now_ms()).is_none());
    assert!(pending.wait().is_err());
}
#[test]
fn capture_chunks_are_owner_bound_and_revoked_on_close() {
    let (handle, ui) = channel("generation-1".into());
    let pending = handle
        .submit(request(SemanticOperation::Screenshot, 0))
        .unwrap();
    ui.try_claim(0, now_ms())
        .unwrap()
        .complete_capture(0, vec![42; 70_000])
        .unwrap();
    let reply = pending.wait().unwrap();
    let capture = reply.value["handle"].as_str().unwrap().to_owned();
    let mut r = CaptureChunkRequest {
        request_id: reply.request_id.clone(),
        window_generation: "generation-1".into(),
        handle: capture.clone(),
        offset: 0,
        max_bytes: 65536,
    };
    assert!(!handle.read_capture(&r).unwrap().done);
    r.request_id = "wrong".into();
    assert!(handle.read_capture(&r).is_err());
    r.request_id = reply.request_id;
    handle.shutdown();
    assert!(handle.read_capture(&r).is_err());
}

#[test]
fn expired_queued_navigation_is_never_claimed() {
    let (handle, ui) = channel("generation-1".into());
    let mut r = request(SemanticOperation::Navigate, 0);
    r.deadline_ms = now_ms() + 20;
    let pending = handle.submit(r).unwrap();
    assert!(pending.wait().is_err());
    assert!(ui.try_claim(0, now_ms()).is_none());
}
#[test]
fn capture_bounds_and_duplicate_requests_fail_closed() {
    let (handle, ui) = channel("generation-1".into());
    let r = request(SemanticOperation::Screenshot, 0);
    let pending = handle.submit(r.clone()).unwrap();
    assert!(ui
        .try_claim(0, now_ms())
        .unwrap()
        .complete_capture(0, vec![0; 4 * 1024 * 1024])
        .is_err());
    assert!(pending.wait().is_err());
    assert!(handle.submit(r).is_err());
    assert!(validate_capture_window(true, false, true, 16000, 16000).is_err());
}
#[test]
fn claimed_timeout_is_unknown_even_before_commit_receipt() {
    let (handle, ui) = channel("generation-1".into());
    let mut r = request(SemanticOperation::Navigate, 0);
    r.deadline_ms = now_ms() + 25;
    let pending = handle.submit(r).unwrap();
    let call = ui.try_claim(0, now_ms()).unwrap();
    assert_eq!(pending.wait().unwrap_err().code, "unknown");
    drop(call);
}
#[test]
fn dropping_unclaimed_waiter_cancels_navigation() {
    let (handle, ui) = channel("generation-1".into());
    let pending = handle
        .submit(request(SemanticOperation::Navigate, 0))
        .unwrap();
    drop(pending);
    assert!(ui.try_claim(0, now_ms()).is_none());
}
#[test]
fn diagnostics_are_bounded_categories_without_raw_failure_detail() {
    let (handle, ui) = channel("generation-1".into());
    for _ in 0..25 {
        let pending = handle
            .submit(request(SemanticOperation::InspectUi, 0))
            .unwrap();
        ui.try_claim(0, now_ms())
            .unwrap()
            .fail("implementation-specific-detail");
        assert!(pending.wait().is_err());
    }
    let d = handle.diagnostics(true, false);
    assert_eq!(d["operations"].as_array().unwrap().len(), 20);
    assert_eq!(d["operations"][0]["outcome"], "failed");
    assert!(!d.to_string().contains("implementation-specific-detail"));
}
#[test]
#[cfg(windows)]
fn invalid_native_window_capture_returns_no_image() {
    let (handle, ui) = channel("generation-1".into());
    let pending = handle
        .submit(request(SemanticOperation::Screenshot, 0))
        .unwrap();
    ui.try_claim(0, now_ms()).unwrap().capture_window(0, 0);
    assert_eq!(
        pending.wait().unwrap_err().code,
        "capture-window-unavailable"
    );
}

#[test]
fn committed_window_loss_preserves_applied_receipt() {
    let (handle, ui) = channel("generation-1".into());
    let pending = handle
        .submit(request(SemanticOperation::Navigate, 0))
        .unwrap();
    let mut call = ui.try_claim(0, now_ms()).unwrap();
    call.commit(1, json!({"headings":["Code"],"controls":[]}));
    drop(call);
    let reply = pending.wait().unwrap();
    assert_eq!(reply.value["navigation"]["committed"], true);
    assert_eq!(reply.value["navigation"]["visualSettled"], false);
    assert_eq!(reply.value["navigation"]["outcome"], "renderer-lost");
}
#[test]
fn lifecycle_snapshot_tracks_ui_revision_and_terminal_shutdown() {
    let (handle, _ui) = channel("generation-1".into());
    handle.publish_revision(8);
    handle.publish_revision(3);
    assert_eq!(
        handle.lifecycle_snapshot(),
        json!({"blocked":false,"windowGeneration":"generation-1","revision":8})
    );
    handle.shutdown();
    assert_eq!(handle.lifecycle_snapshot()["blocked"], true);
}
#[test]
fn lifecycle_blocks_until_actual_window_publication() {
    let (handle, _ui) = channel("generation-1".into());
    assert_eq!(handle.lifecycle_snapshot()["blocked"], true);
    handle.publish_revision(0);
    assert_eq!(handle.lifecycle_snapshot()["blocked"], false);
}
#[test]
fn monotonic_deadline_survives_wall_clock_rollback_before_claim() {
    let (handle, ui) = channel("generation-1".into());
    let mut r = request(SemanticOperation::Navigate, 0);
    r.deadline_ms = now_ms() + 20;
    let _pending = handle.submit(r).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(30));
    assert!(ui.try_claim(0, 0).is_none());
}
#[test]
fn dropping_window_receiver_blocks_lifecycle() {
    let (handle, ui) = channel("generation-1".into());
    handle.publish_revision(1);
    drop(ui);
    assert_eq!(handle.lifecycle_snapshot()["blocked"], true);
    assert!(handle
        .submit(request(SemanticOperation::Navigate, 1))
        .is_err());
}
