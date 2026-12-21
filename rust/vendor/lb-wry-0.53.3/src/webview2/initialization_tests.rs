// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT
// Local initialization ownership tests. Injected native calls are not runtime proof.
use super::*;
use std::{cell::RefCell, rc::Rc};
thread_local! { static EVENTS: RefCell<Vec<&'static str>> = const { RefCell::new(Vec::new()) }; }
fn destroy(_: usize) -> Result<(), i32> {
  EVENTS.with(|v| v.borrow_mut().push("destroy"));
  Ok(())
}
fn close(_: &u32) -> Result<(), i32> {
  EVENTS.with(|v| v.borrow_mut().push("close"));
  Ok(())
}
fn fail_destroy(_: usize) -> Result<(), i32> {
  Err(-22)
}
fn fail_close(_: &u32) -> Result<(), i32> {
  Err(-11)
}
fn setup() -> (WebViewInitializationLease, InitializationFutureGuard) {
  EVENTS.with(|v| v.borrow_mut().clear());
  let lease = WebViewInitializationLease::new(Rc::new(()));
  let guard = lease.begin();
  lease.register_child(42, destroy);
  (lease, guard)
}
#[test]
fn cancellation_retains_child_until_native_callback_completion() {
  let (lease, future) = setup();
  let cb = lease.callback(WebViewInitializationPhase::Controller);
  lease.cancel();
  drop(future);
  assert_eq!(lease.snapshot().child_hwnd, Some(42));
  assert!(!lease.snapshot().locally_settled);
  cb.complete(None);
  drop(cb);
  assert!(lease.snapshot().locally_settled);
  EVENTS.with(|v| assert_eq!(*v.borrow(), vec!["destroy"]));
}
#[test]
fn late_success_closes_controller_before_destroying_child() {
  let (lease, future) = setup();
  let cb = lease.callback(WebViewInitializationPhase::Controller);
  lease.cancel();
  drop(future);
  let owner = InitializationResource::new(7, lease.clone(), close);
  drop(owner);
  assert_eq!(lease.snapshot().child_hwnd, Some(42));
  cb.complete(None);
  EVENTS.with(|v| assert_eq!(*v.borrow(), vec!["close", "destroy"]));
  assert!(lease.snapshot().locally_settled);
}
#[test]
fn buffered_controller_is_closed_when_receiver_is_dropped() {
  let (lease, future) = setup();
  let cb = lease.callback(WebViewInitializationPhase::Controller);
  let (tx, rx) = std::sync::mpsc::channel();
  tx.send(InitializationResource::new(7, lease.clone(), close))
    .unwrap();
  cb.complete(None);
  lease.cancel();
  drop(future);
  assert!(!lease.snapshot().locally_settled);
  drop(rx);
  assert!(lease.snapshot().locally_settled);
  EVENTS.with(|v| assert_eq!(*v.borrow(), vec!["close", "destroy"]));
}
#[test]
fn failed_send_drops_guard_and_closes_once() {
  let (lease, future) = setup();
  let cb = lease.callback(WebViewInitializationPhase::Controller);
  let (tx, rx) = std::sync::mpsc::channel();
  drop(rx);
  lease.cancel();
  drop(future);
  drop(tx.send(InitializationResource::new(7, lease.clone(), close)));
  cb.complete(None);
  EVENTS.with(|v| assert_eq!(*v.borrow(), vec!["close", "destroy"]));
}
#[test]
fn failed_hresult_with_nonnull_controller_still_closes() {
  let (lease, future) = setup();
  let cb = lease.callback(WebViewInitializationPhase::Controller);
  let owner = Some(InitializationResource::new(7, lease.clone(), close));
  let delivered: Result<InitializationResource<u32>, i32> = Err(-5).and_then(|()| owner.ok_or(-9));
  assert_eq!(delivered.err(), Some(-5));
  cb.complete(Some(-5));
  drop(future);
  assert_eq!(lease.snapshot().last_hresult, Some(-5));
  assert!(lease.snapshot().locally_settled);
  EVENTS.with(|v| assert_eq!(*v.borrow(), vec!["close", "destroy"]));
}
#[test]
fn missing_callback_stays_pending_without_clean_receipt() {
  let (lease, future) = setup();
  let cb = lease.callback(WebViewInitializationPhase::Environment);
  lease.cancel();
  drop(future);
  assert_eq!(lease.snapshot().pending_callbacks, 1);
  assert!(!lease.snapshot().locally_settled);
  assert_eq!(lease.snapshot().child_hwnd, Some(42));
  drop(cb);
}
#[test]
fn callback_dropped_without_completion_is_abandoned_unknown() {
  let (lease, future) = setup();
  let cb = lease.callback(WebViewInitializationPhase::Controller);
  drop(cb);
  lease.cancel();
  drop(future);
  let s = lease.snapshot();
  assert_eq!(s.pending_callbacks, 0);
  assert_eq!(s.abandoned_callbacks, 1);
  assert!(!s.locally_settled);
  assert_eq!(s.child_hwnd, Some(42));
}
#[test]
fn immediate_request_rejection_does_not_count_as_abandoned() {
  let (lease, future) = setup();
  let cb = lease.callback(WebViewInitializationPhase::Environment);
  let native = cb.clone();
  drop(native);
  cb.reject(-99);
  drop(cb);
  drop(future);
  let s = lease.snapshot();
  assert_eq!(s.last_hresult, Some(-99));
  assert_eq!(s.abandoned_callbacks, 0);
  assert!(s.locally_settled);
}
#[test]
fn close_failure_retains_controller_and_child_and_exact_hresult() {
  let (lease, future) = setup();
  let owner = InitializationResource::new(7, lease.clone(), fail_close);
  lease.cancel();
  drop(future);
  drop(owner);
  let s = lease.snapshot();
  assert_eq!(s.controller_close_hresult, Some(-11));
  assert_eq!(s.controller_owners, 1);
  assert_eq!(s.child_hwnd, Some(42));
  assert!(!s.locally_settled);
}
#[test]
fn destroy_failure_retains_exact_child_identity() {
  let lease = WebViewInitializationLease::new(Rc::new(()));
  let future = lease.begin();
  lease.register_child(123, fail_destroy);
  lease.cancel();
  drop(future);
  let s = lease.snapshot();
  assert_eq!(s.child_destroy_hresult, Some(-22));
  assert_eq!(s.child_hwnd, Some(123));
  assert!(!s.locally_settled);
}
#[test]
fn ready_transfer_stays_owned_until_actual_view_close() {
  let (lease, future) = setup();
  let owner = InitializationResource::new(7, lease.clone(), close);
  let raw = owner.transfer();
  lease.ready();
  drop(future);
  let s = lease.snapshot();
  assert!(s.ready_transferred);
  assert_eq!(s.controller_owners, 1);
  assert!(!s.locally_settled);
  lease.close_transferred(raw, close);
  assert!(lease.snapshot().locally_settled);
  EVENTS.with(|v| assert_eq!(*v.borrow(), vec!["close", "destroy"]));
}
#[test]
fn callback_retains_keepalive_when_application_lease_is_dropped() {
  let keep = Rc::new(());
  let weak = Rc::downgrade(&keep);
  let lease = WebViewInitializationLease::new(keep);
  let future = lease.begin();
  let cb = lease.callback(WebViewInitializationPhase::Environment);
  lease.cancel();
  drop(future);
  drop(lease);
  assert!(weak.upgrade().is_some());
  cb.complete(None);
  drop(cb);
  assert!(weak.upgrade().is_none());
}
#[test]
fn cancellation_is_sticky_and_callback_cannot_restore_ready() {
  let (lease, future) = setup();
  let cb = lease.callback(WebViewInitializationPhase::IpcScript);
  lease.cancel();
  cb.complete(None);
  lease.ready();
  assert_eq!(
    lease.snapshot().phase,
    WebViewInitializationPhase::Cancelled
  );
  assert!(!lease.snapshot().ready_transferred);
  drop(future);
  assert!(lease.snapshot().locally_settled);
}

#[test]
fn cancellation_before_first_poll_has_no_native_owner_to_release() {
  let lease = WebViewInitializationLease::new(Rc::new(()));
  lease.cancel();
  let s = lease.snapshot();
  assert!(s.future_dropped);
  assert!(s.locally_settled);
  let future = lease.begin();
  drop(future);
  assert!(lease.snapshot().locally_settled);
}
#[test]
fn application_script_completion_has_exact_phase_and_resource_borrow() {
  let (lease, future) = setup();
  let owner = InitializationResource::new(7, lease.clone(), close);
  assert_eq!(*owner.get(), 7);
  let cb = lease.callback(WebViewInitializationPhase::InitializationScript);
  assert_eq!(
    lease.snapshot().phase,
    WebViewInitializationPhase::InitializationScript
  );
  cb.complete(Some(-123));
  cb.complete(None);
  assert_eq!(lease.snapshot().pending_callbacks, 0);
  assert_eq!(lease.snapshot().last_hresult, Some(-123));
  drop(owner);
  drop(future);
  assert!(lease.snapshot().locally_settled);
}

#[test]
fn synchronous_completion_followed_by_request_error_keeps_request_hresult() {
  let (lease, future) = setup();
  let cb = lease.callback(WebViewInitializationPhase::Controller);
  cb.complete(None);
  cb.reject(-88);
  assert_eq!(lease.snapshot().pending_callbacks, 0);
  assert_eq!(lease.snapshot().last_hresult, Some(-88));
  drop(future);
  assert!(lease.snapshot().locally_settled);
}

#[test]
fn rejected_request_with_retained_native_callback_cannot_settle_before_late_controller() {
  let (lease, future) = setup();
  let application_callback = lease.callback(WebViewInitializationPhase::Controller);
  let native_callback = application_callback.clone();
  application_callback.reject(-91);
  drop(application_callback);
  lease.cancel();
  drop(future);
  let receipt = lease.snapshot();
  assert_eq!(receipt.last_hresult, Some(-91));
  assert_eq!(receipt.pending_callbacks, 1);
  assert_eq!(receipt.child_hwnd, Some(42));
  assert!(!receipt.locally_settled);
  let late_controller = InitializationResource::new(7, lease.clone(), close);
  drop(late_controller);
  EVENTS.with(|events| assert_eq!(*events.borrow(), vec!["close"]));
  native_callback.complete(None);
  EVENTS.with(|events| assert_eq!(*events.borrow(), vec!["close", "destroy"]));
  assert!(lease.snapshot().locally_settled);
}

#[test]
fn rejected_request_retains_child_until_native_callback_object_is_released() {
  let (lease, future) = setup();
  let application_callback = lease.callback(WebViewInitializationPhase::Environment);
  let native_callback = application_callback.clone();
  application_callback.reject(-92);
  drop(application_callback);
  lease.cancel();
  drop(future);
  assert_eq!(lease.snapshot().pending_callbacks, 1);
  assert!(!lease.snapshot().locally_settled);
  drop(native_callback);
  let receipt = lease.snapshot();
  assert_eq!(receipt.pending_callbacks, 0);
  assert_eq!(receipt.abandoned_callbacks, 0);
  assert_eq!(receipt.last_hresult, Some(-92));
  assert!(receipt.locally_settled);
}

#[test]
fn rejected_callback_retains_application_keepalive_until_actual_release() {
  let keepalive = Rc::new(());
  let weak = Rc::downgrade(&keepalive);
  let lease = WebViewInitializationLease::new(keepalive);
  let future = lease.begin();
  let application_callback = lease.callback(WebViewInitializationPhase::Controller);
  let native_callback = application_callback.clone();
  application_callback.reject(-93);
  drop(application_callback);
  lease.cancel();
  drop(future);
  drop(lease);
  assert!(weak.upgrade().is_some());
  drop(native_callback);
  assert!(weak.upgrade().is_none());
}
