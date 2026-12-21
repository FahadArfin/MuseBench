// Copyright 2020-2023 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT
// Local modification: STA-only asynchronous initialization ownership and receipt.
use std::{
  any::Any,
  cell::{Cell, RefCell},
  fmt,
  rc::Rc,
};

/// The last admitted phase of one Windows asynchronous initialization attempt.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WebViewInitializationPhase {
  /// No native construction has started.
  #[default]
  NotStarted,
  /// Waiting for the environment completion.
  Environment,
  /// Waiting for the controller completion.
  Controller,
  /// Waiting for the unconditional IPC script completion.
  IpcScript,
  /// Waiting for an application initialization script completion.
  InitializationScript,
  /// Native ownership was transferred to the returned webview.
  Ready,
  /// Construction failed.
  Failed,
  /// Admission was cancelled. This state is terminal.
  Cancelled,
}

/// Local STA cleanup evidence. This is never evidence of browser process exit.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WebViewInitializationSnapshot {
  /// Last admitted construction phase.
  pub phase: WebViewInitializationPhase,
  /// Whether cancellation has been requested.
  pub cancelled: bool,
  /// Native requests whose completion has not been observed.
  pub pending_callbacks: u32,
  /// Callback objects released without an observed completion or rejected request.
  pub abandoned_callbacks: u32,
  /// Controllers still requiring a successful explicit Close.
  pub controller_owners: u32,
  /// Exact retained child HWND, including after a failed DestroyWindow.
  pub child_hwnd: Option<usize>,
  /// Last failed native completion or immediate request HRESULT.
  pub last_hresult: Option<i32>,
  /// Failed explicit controller Close HRESULT; sticky.
  pub controller_close_hresult: Option<i32>,
  /// Failed child DestroyWindow HRESULT; sticky.
  pub child_destroy_hresult: Option<i32>,
  /// Whether the construction future has released its local ownership.
  pub future_dropped: bool,
  /// Whether native ownership was transferred to a returned webview.
  pub ready_transferred: bool,
  /// All known local owners settled, with no abandoned callback or cleanup failure.
  pub locally_settled: bool,
}
struct State {
  receipt: WebViewInitializationSnapshot,
  started: bool,
  cleaning_child: bool,
  child_cleanup: Option<fn(usize) -> Result<(), i32>>,
  // Intentionally retain actual COM owners after failed explicit Close.
  failed_resources: Vec<Box<dyn Any>>,
  _keepalive: Rc<dyn Any>,
}

/// STA-local ownership receipt for exactly one asynchronous Windows build.
///
/// Supply application profile and parent-window lifetime ownership in `keepalive`.
/// Mark cancellation *before* dropping the build future. Retain this lease and
/// those application owners while the snapshot is unsettled. A missing callback
/// cannot be natively cancelled and never becomes a clean receipt by timeout.
/// This API does not extend a borrowed HWND's lifetime by itself. Synchronous
/// builders ignore this option. The lease is intentionally neither Send nor Sync.
#[derive(Clone)]
pub struct WebViewInitializationLease(Rc<RefCell<State>>);
impl fmt::Debug for WebViewInitializationLease {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    self.snapshot().fmt(f)
  }
}
impl WebViewInitializationLease {
  /// Creates a receipt retaining opaque application ownership on the owning STA.
  pub fn new(keepalive: Rc<dyn Any>) -> Self {
    Self(Rc::new(RefCell::new(State {
      receipt: WebViewInitializationSnapshot::default(),
      started: false,
      cleaning_child: false,
      child_cleanup: None,
      failed_resources: Vec::new(),
      _keepalive: keepalive,
    })))
  }
  /// Prevents further admission. This does not cancel an outstanding native API.
  pub fn cancel(&self) {
    let mut state = self.0.borrow_mut();
    if !state.started {
      state.receipt.future_dropped = true;
    }
    state.receipt.cancelled = true;
    state.receipt.phase = WebViewInitializationPhase::Cancelled;
  }
  /// Reads actual local ownership and completion evidence without pumping messages.
  pub fn snapshot(&self) -> WebViewInitializationSnapshot {
    let state = self.0.borrow();
    let mut receipt = state.receipt.clone();
    receipt.locally_settled = (state.started || receipt.cancelled)
      && receipt.future_dropped
      && receipt.pending_callbacks == 0
      && receipt.abandoned_callbacks == 0
      && receipt.controller_owners == 0
      && receipt.child_hwnd.is_none()
      && receipt.controller_close_hresult.is_none()
      && receipt.child_destroy_hresult.is_none()
      && !state.cleaning_child;
    receipt
  }
  pub(crate) fn begin(&self) -> InitializationFutureGuard {
    let mut state = self.0.borrow_mut();
    assert!(
      !state.started,
      "an initialization lease belongs to exactly one build"
    );
    state.started = true;
    InitializationFutureGuard(self.clone())
  }
  pub(crate) fn register_child(&self, hwnd: usize, cleanup: fn(usize) -> Result<(), i32>) {
    let mut state = self.0.borrow_mut();
    debug_assert!(state.receipt.child_hwnd.is_none());
    state.receipt.child_hwnd = Some(hwnd);
    state.child_cleanup = Some(cleanup);
  }
  pub(crate) fn callback(&self, phase: WebViewInitializationPhase) -> InitializationCallback {
    let mut state = self.0.borrow_mut();
    if !state.receipt.cancelled {
      state.receipt.phase = phase;
    }
    state.receipt.pending_callbacks += 1;
    InitializationCallback(Rc::new(CallbackState {
      lease: self.clone(),
      done: Cell::new(false),
      rejected: Cell::new(false),
    }))
  }
  pub(crate) fn ready(&self) {
    let mut state = self.0.borrow_mut();
    if !state.receipt.cancelled {
      state.receipt.phase = WebViewInitializationPhase::Ready;
      state.receipt.ready_transferred = true;
    }
  }
  pub(crate) fn failure(&self, hresult: Option<i32>) {
    let mut state = self.0.borrow_mut();
    if let Some(hr) = hresult {
      state.receipt.last_hresult = Some(hr);
    }
    if !state.receipt.cancelled {
      state.receipt.phase = WebViewInitializationPhase::Failed;
    }
  }
  pub(crate) fn close_transferred<T: 'static>(&self, value: T, cleanup: fn(&T) -> Result<(), i32>) {
    match cleanup(&value) {
      Ok(()) => self.0.borrow_mut().receipt.controller_owners -= 1,
      Err(hr) => {
        let mut state = self.0.borrow_mut();
        state.receipt.controller_close_hresult = Some(hr);
        state.failed_resources.push(Box::new(value));
      }
    }
    self.try_destroy_child();
  }
  fn try_destroy_child(&self) {
    let cleanup = {
      let mut state = self.0.borrow_mut();
      let r = &state.receipt;
      if !r.future_dropped
        || r.pending_callbacks != 0
        || r.abandoned_callbacks != 0
        || r.controller_owners != 0
        || r.controller_close_hresult.is_some()
        || r.child_destroy_hresult.is_some()
        || state.cleaning_child
      {
        return;
      }
      let (Some(hwnd), Some(cleanup)) = (r.child_hwnd, state.child_cleanup) else {
        return;
      };
      state.cleaning_child = true;
      (hwnd, cleanup)
    };
    let result = (cleanup.1)(cleanup.0);
    let mut state = self.0.borrow_mut();
    state.cleaning_child = false;
    match result {
      Ok(()) => {
        state.receipt.child_hwnd = None;
        state.child_cleanup = None;
      }
      Err(hr) => state.receipt.child_destroy_hresult = Some(hr),
    }
  }
}
pub(crate) struct InitializationFutureGuard(WebViewInitializationLease);
impl Drop for InitializationFutureGuard {
  fn drop(&mut self) {
    {
      let mut state = self.0 .0.borrow_mut();
      state.receipt.future_dropped = true;
      if !state.receipt.cancelled && !state.receipt.ready_transferred {
        state.receipt.phase = WebViewInitializationPhase::Failed;
      }
    }
    self.0.try_destroy_child();
  }
}
#[derive(Clone)]
pub(crate) struct InitializationCallback(Rc<CallbackState>);
struct CallbackState {
  lease: WebViewInitializationLease,
  done: Cell<bool>,
  rejected: Cell<bool>,
}
impl InitializationCallback {
  pub(crate) fn complete(&self, hresult: Option<i32>) {
    if self.0.done.replace(true) {
      return;
    }
    if hresult.is_some() {
      self.0.lease.failure(hresult);
    }
    self.0.lease.0.borrow_mut().receipt.pending_callbacks -= 1;
    self.0.lease.try_destroy_child();
  }
  pub(crate) fn reject(&self, hresult: i32) {
    // An API may invoke its callback reentrantly before returning a failure.
    // Preserve that immediate error even when completion already consumed the token.
    self.0.lease.failure(Some(hresult));
    // A rejected HRESULT does not prove that the native callback object was
    // released. Keep its request pending until Invoke or actual final Drop.
    self.0.rejected.set(true);
  }
}
impl Drop for CallbackState {
  fn drop(&mut self) {
    if !self.done.get() {
      {
        let mut state = self.lease.0.borrow_mut();
        state.receipt.pending_callbacks -= 1;
        if !self.rejected.get() {
          state.receipt.abandoned_callbacks += 1;
        }
      }
      // Rejection plus actual native callback release is settled. Release
      // alone after an accepted request remains abandoned/unknown.
      self.lease.try_destroy_child();
    }
  }
}
// The same generic owner is used by native controller payloads and standalone tests.
// Cleanup is supplied by production Close, never by COM Release alone.
#[derive(Debug)]
pub(crate) struct InitializationResource<T: 'static> {
  value: Option<T>,
  lease: WebViewInitializationLease,
  cleanup: fn(&T) -> Result<(), i32>,
}
impl<T: 'static> InitializationResource<T> {
  pub(crate) fn new(
    value: T,
    lease: WebViewInitializationLease,
    cleanup: fn(&T) -> Result<(), i32>,
  ) -> Self {
    lease.0.borrow_mut().receipt.controller_owners += 1;
    Self {
      value: Some(value),
      lease,
      cleanup,
    }
  }
  pub(crate) fn get(&self) -> &T {
    self.value.as_ref().expect("initialization resource owned")
  }
  pub(crate) fn transfer(mut self) -> T {
    self.value.take().expect("initialization resource owned")
  }
}
impl<T: 'static> Drop for InitializationResource<T> {
  fn drop(&mut self) {
    if let Some(value) = self.value.take() {
      self.lease.close_transferred(value, self.cleanup);
    }
  }
}

#[cfg(test)]
#[path = "initialization_tests.rs"]
mod tests;
