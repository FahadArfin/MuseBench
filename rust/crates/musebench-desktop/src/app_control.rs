//! Authenticated host-to-window boundary. No network endpoint or caller-selected HWND.
//! A UI-owned receiver claims requests against the current revision before any effect.
use base64::{engine::general_purpose::STANDARD, Engine};
use musebench_core::app_control::*;
use serde::Serialize;
use serde_json::{json, Value};
use std::{
    collections::VecDeque,
    sync::{mpsc, Arc, Mutex},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use crate::capture_windows;

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SemanticReply {
    pub request_id: String,
    pub window_generation: String,
    pub revision: u64,
    pub value: Value,
}
#[derive(Clone, Debug, Serialize)]
pub struct ControlError {
    pub code: &'static str,
}
fn error(code: &'static str) -> ControlError {
    ControlError { code }
}
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NavigationReceipt {
    pub request_id: String,
    pub phase: &'static str,
    pub outcome: &'static str,
    pub revision: u64,
    pub committed: bool,
    pub visual_settled: bool,
}
struct Progress {
    committed: Option<SemanticReply>,
    abandoned: bool,
    claimed: bool,
    native_settled: bool,
}
struct Capture {
    owner: CaptureOwner,
    bytes: Vec<u8>,
    deadline: Instant,
}
struct Shared {
    generation: String,
    revision: u64,
    ready: bool,
    closed: bool,
    active: Option<String>,
    recent: VecDeque<String>,
    capture: Option<Capture>,
    operations: VecDeque<Value>,
}
#[derive(Clone)]
pub struct ControlHandle {
    shared: Arc<Mutex<Shared>>,
    tx: async_channel::Sender<QueuedCall>,
}
pub struct UiRequests {
    rx: async_channel::Receiver<QueuedCall>,
    shared: Arc<Mutex<Shared>>,
}
pub struct QueuedCall {
    call: UiCall,
}
pub struct UiCall {
    request: SemanticRequest,
    shared: Arc<Mutex<Shared>>,
    progress: Arc<Mutex<Progress>>,
    reply: Option<mpsc::SyncSender<Result<SemanticReply, ControlError>>>,
    started_ms: u64,
    deadline: Instant,
}
pub struct PendingCall {
    rx: mpsc::Receiver<Result<SemanticReply, ControlError>>,
    progress: Arc<Mutex<Progress>>,
    deadline: Instant,
    responded: bool,
}
pub struct PendingPoll {
    pub response: Option<Result<SemanticReply, ControlError>>,
    /// True only after the native owner has released the active operation slot.
    pub settled: bool,
}
pub fn channel(generation: String) -> (ControlHandle, UiRequests) {
    let (tx, rx) = async_channel::bounded(1);
    let shared = Arc::new(Mutex::new(Shared {
        generation,
        revision: 0,
        ready: false,
        closed: false,
        active: None,
        recent: VecDeque::new(),
        capture: None,
        operations: VecDeque::new(),
    }));
    (
        ControlHandle {
            shared: shared.clone(),
            tx,
        },
        UiRequests { rx, shared },
    )
}
impl ControlHandle {
    #[cfg(test)]
    pub(crate) fn poison_for_owned_handoff_test(&self) {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _guard = self.shared.lock().expect("control state");
            panic!("fixture control lock poison");
        }));
    }
    /// Revoke presentation readiness without releasing native operation owners.
    pub fn revoke_revision(&self) {
        self.shared.lock().unwrap_or_else(|e| e.into_inner()).ready = false;
    }
    pub fn publish_revision(&self, revision: u64) {
        let Ok(mut state) = self.shared.lock() else { return; };
        state.revision = state.revision.max(revision);
        state.ready = !state.closed;
    }
    pub(crate) fn handoff_generation(&self) -> Result<String, ()> {
        self.shared
            .lock()
            .map(|state| state.generation.clone())
            .map_err(|_| ())
    }
    pub fn lifecycle_snapshot(&self) -> Value {
        let (blocked, generation, revision) = match self.shared.lock() {
            Ok(state) => (state.closed || !state.ready, state.generation.clone(), state.revision),
            Err(e) => { let state = e.into_inner(); (true, state.generation.clone(), state.revision) }
        };
        json!({"blocked": blocked, "windowGeneration": generation, "revision": revision})
    }
    pub fn submit(&self, mut request: SemanticRequest) -> Result<PendingCall, ControlError> {
        request.validate().map_err(|_| error("invalid-request"))?;
        let now = now_ms();
        let mut state = self.shared.lock().map_err(|_| error("unknown"))?;
        if state.closed {
            return Err(error("closed"));
        }
        if request.window_generation != state.generation {
            return Err(error("stale-generation"));
        }
        if request.deadline_ms <= now {
            return Err(error("expired"));
        }
        if state.active.is_some() {
            return Err(error("busy"));
        }
        if state.recent.contains(&request.request_id) {
            return Err(error("duplicate-request"));
        }
        let expired_capture = if state.capture.as_ref().is_some_and(|c| Instant::now() >= c.deadline) {
            state.capture.take()
        } else { None };
        if request.operation == SemanticOperation::Screenshot && state.capture.is_some() {
            return Err(error("capture-busy"));
        }
        request.deadline_ms = request.deadline_ms.min(
            now + if request.operation == SemanticOperation::Screenshot {
                6000
            } else {
                8000
            },
        );
        let deadline =
            Instant::now() + Duration::from_millis(request.deadline_ms.saturating_sub(now));
        let (reply, rx) = mpsc::sync_channel(1);
        let progress = Arc::new(Mutex::new(Progress {
            committed: None,
            abandoned: false,
            claimed: false,
            native_settled: false,
        }));
        state.active = Some(request.request_id.clone());
        state.recent.push_back(request.request_id.clone());
        while state.recent.len() > 128 {
            state.recent.pop_front();
        }
        drop(state);
        drop(expired_capture);
        let call = UiCall {
            request,
            shared: self.shared.clone(),
            progress: progress.clone(),
            reply: Some(reply),
            started_ms: now,
            deadline,
        };
        self.tx
            .try_send(QueuedCall { call })
            .map_err(|_| error("closed"))?;
        Ok(PendingCall {
            rx,
            progress,
            deadline,
            responded: false,
        })
    }
    /// Stop admissions and revoke bytes; does NOT assert a blocking OS capture stopped.
    pub fn shutdown(&self) {
        let capture = {
            let mut state = self.shared.lock().unwrap_or_else(|e| e.into_inner());
            state.closed = true;
            state.ready = false;
            state.capture.take()
        };
        self.tx.close();
        drop(capture);
    }
    pub fn is_idle(&self) -> bool {
        self.shared.lock().is_ok_and(|state| state.active.is_none())
    }
    pub fn read_capture(
        &self,
        request: &CaptureChunkRequest,
    ) -> Result<CaptureChunk, ControlError> {
        request.validate().map_err(|_| error("invalid-request"))?;
        let state = self.shared.lock().map_err(|_| error("unknown"))?;
        let c = state
            .capture
            .as_ref()
            .ok_or_else(|| error("capture-unavailable"))?;
        if state.closed
            || Instant::now() >= c.deadline
            || request.request_id != c.owner.request_id
            || request.window_generation != c.owner.window_generation
            || request.handle != c.owner.handle
        {
            return Err(error("capture-owner"));
        }
        if request.offset >= c.bytes.len() {
            return Err(error("capture-bounds"));
        }
        let end = (request.offset + request.max_bytes).min(c.bytes.len());
        // Snapshot only the admitted chunk while holding the owner lock. The
        // potentially expensive encoding must not block UI state changes.
        let chunk = c.bytes[request.offset..end].to_vec();
        let done = end == c.bytes.len();
        drop(state);
        Ok(CaptureChunk {
            request_id: request.request_id.clone(),
            window_generation: request.window_generation.clone(),
            handle: request.handle.clone(),
            offset: request.offset,
            data: STANDARD.encode(&chunk),
            done,
        })
    }
    pub fn release_capture(&self, owner: &CaptureOwner) -> Result<(), ControlError> {
        owner.validate().map_err(|_| error("invalid-request"))?;
        let mut state = self.shared.lock().map_err(|_| error("unknown"))?;
        if let Some(c) = &state.capture {
            if owner.request_id != c.owner.request_id
                || owner.window_generation != c.owner.window_generation
                || owner.handle != c.owner.handle
            {
                return Err(error("capture-owner"));
            }
            let capture = state.capture.take();
            drop(state);
            drop(capture);
        }
        Ok(())
    }
    pub fn diagnostics(&self, visible: bool, minimized: bool) -> Value {
        // Serialize after releasing the shared lock used by the UI.
        let (responsive, failed, operations) = match self.shared.lock() {
            Ok(state) => (!state.closed, false, state.operations.clone()),
            Err(_) => (false, true, VecDeque::new()),
        };
        json!({"responsive":responsive,"visible":visible,"minimized":minimized,"controllerHasError":failed,"operations":operations,"events":[]})
    }
}
impl UiRequests {
    #[allow(
        dead_code,
        reason = "Retained async mailbox API; current native shell uses bounded nonblocking claim"
    )]
    pub async fn recv(&self) -> Result<QueuedCall, async_channel::RecvError> {
        self.rx.recv().await
    }
    pub fn try_claim(&self, revision: u64, now: u64) -> Option<UiCall> {
        self.rx.try_recv().ok()?.claim(revision, now)
    }
}
impl Drop for UiRequests {
    fn drop(&mut self) {
        let (poisoned, capture) = {
            let (mut state, poisoned) = match self.shared.lock() {
                Ok(state) => (state, false),
                Err(error) => (error.into_inner(), true),
            };
            state.closed = true;
            state.ready = false;
            (poisoned, state.capture.take())
        };
        self.rx.close();
        drop(capture);
        while let Ok(queued) = self.rx.try_recv() {
            if poisoned {
                drop(queued);
            } else {
                queued.call.fail("renderer-lost");
            }
        }
    }
}
impl QueuedCall {
    pub fn claim(self, revision: u64, now: u64) -> Option<UiCall> {
        let closed = self.call.shared.lock().map_or(true, |state| state.closed);
        let (mut progress, poisoned) = match self.call.progress.lock() {
            Ok(progress) => (progress, false),
            Err(e) => (e.into_inner(), true),
        };
        if poisoned {
            progress.abandoned = true;
            drop(progress);
            self.call.fail("unknown");
            return None;
        }
        if closed || progress.abandoned || Instant::now() >= self.call.deadline {
            drop(progress);
            self.call.fail(if closed { "closed" } else { "expired" });
            return None;
        }
        if self
            .call
            .request
            .admit(&self.call.request.window_generation, revision, now)
            .is_err()
        {
            drop(progress);
            self.call.fail("expired");
            return None;
        }
        progress.claimed = true;
        drop(progress);
        Some(self.call)
    }
}
impl PendingCall {
    /// Deliver at most one response without waiting. Retain this call and its
    /// reservation until `settled`, including after a deadline response.
    pub fn poll(&mut self) -> PendingPoll {
        // Inspect the lane and terminal flag under the same lock: otherwise a
        // reply could arrive between try_recv and a terminal=true observation.
        // The service polls from its event loop. Retry on its next tick if
        // the UI is currently updating the receipt.
        let mut progress = match self.progress.try_lock() {
            Ok(progress) => progress,
            Err(std::sync::TryLockError::WouldBlock) => {
                return PendingPoll { response: None, settled: false };
            }
            Err(std::sync::TryLockError::Poisoned(e)) => {
                let mut progress = e.into_inner();
                progress.abandoned = true;
                let response = if self.responded { None } else {
                    self.responded = true;
                    Some(progress.failure("unknown", "unknown"))
                };
                return PendingPoll { response, settled: progress.native_settled };
            }
        };
        let response = match self.rx.try_recv() {
            Ok(reply) if !self.responded => Some(reply),
            Err(mpsc::TryRecvError::Disconnected) if !self.responded => {
                progress.abandoned = true;
                Some(progress.failure("renderer-lost", "renderer-lost"))
            }
            Err(mpsc::TryRecvError::Empty)
                if !self.responded && Instant::now() >= self.deadline =>
            {
                Some(progress.timeout())
            }
            _ => None,
        };
        self.responded |= response.is_some();
        PendingPoll {
            response,
            settled: progress.native_settled,
        }
    }

    /// Run on the trusted service worker, never GPUI's foreground executor.
    #[cfg(test)]
    pub fn wait(self) -> Result<SemanticReply, ControlError> {
        match self
            .rx
            .recv_timeout(self.deadline.saturating_duration_since(Instant::now()))
        {
            Ok(result) => result,
            Err(_) => self.progress.lock().unwrap_or_else(|e| e.into_inner()).timeout(),
        }
    }
}
impl Progress {
    fn timeout(&mut self) -> Result<SemanticReply, ControlError> {
        self.abandoned = true;
        self.failure(if self.claimed { "unknown" } else { "expired" }, "unknown")
    }

    fn failure(
        &self,
        code: &'static str,
        outcome: &'static str,
    ) -> Result<SemanticReply, ControlError> {
        if let Some(mut committed) = self.committed.clone() {
            committed.value["navigation"]["phase"] = json!("visual-unsettled");
            committed.value["navigation"]["outcome"] = json!(outcome);
            Ok(committed)
        } else {
            Err(error(code))
        }
    }
}
impl Drop for PendingCall {
    fn drop(&mut self) {
        // Drop may run during unwinding. Recover the guard to mark the caller
        // abandoned without triggering a second panic on a poisoned mutex.
        match self.progress.lock() {
            Ok(mut progress) => progress.abandoned = true,
            Err(poisoned) => poisoned.into_inner().abandoned = true,
        }
    }
}
impl UiCall {
    pub fn request(&self) -> &SemanticRequest {
        &self.request
    }
    pub fn is_cancelled(&self) -> bool {
        // Cancellation checks must never wait for a contended owner. An
        // uncertain observation is treated as cancellation.
        self.shared.try_lock().map_or(true, |state| state.closed)
            || self.progress.try_lock().map_or(true, |progress| progress.abandoned)
            || now_ms() >= self.request.deadline_ms
            || Instant::now() >= self.deadline
    }
    fn envelope(&self, revision: u64, value: Value) -> SemanticReply {
        SemanticReply {
            request_id: self.request.request_id.clone(),
            window_generation: self.request.window_generation.clone(),
            revision,
            value,
        }
    }
    pub fn commit(&mut self, revision: u64, mut inspection: Value) {
        inspection["navigation"] = json!(NavigationReceipt {
            request_id: self.request.request_id.clone(),
            phase: "committed",
            outcome: "pending",
            revision,
            committed: true,
            visual_settled: false
        });
        // The effect has occurred. Preserve its receipt even on poison.
        let receipt = self.envelope(revision, inspection);
        match self.progress.lock() {
            Ok(mut progress) => progress.committed = Some(receipt),
            Err(e) => {
                let mut progress = e.into_inner();
                progress.abandoned = true;
                progress.committed = Some(receipt);
            }
        }
    }
    pub fn complete_navigation(self, revision: u64, mut inspection: Value) {
        let cancelled = self.is_cancelled();
        let committed = self.progress.lock().unwrap_or_else(|e| e.into_inner()).committed.is_some();
        inspection["navigation"] = json!(NavigationReceipt {
            request_id: self.request.request_id.clone(),
            phase: if cancelled {
                "visual-unsettled"
            } else {
                "visual-settled"
            },
            outcome: if cancelled { "unknown" } else { "completed" },
            revision,
            committed,
            visual_settled: !cancelled && committed
        });
        self.complete(revision, inspection);
    }
    pub fn complete(mut self, revision: u64, value: Value) {
        self.record(&value, "completed");
        if let Some(reply) = self.reply.take() {
            let _ = reply.try_send(Ok(self.envelope(revision, value)));
        }
    }
    pub fn fail(mut self, code: &'static str) {
        let outcome = match code {
            "expired" => "expired",
            "closed" | "cancelled" => "cancelled",
            "renderer-lost" => "renderer-lost",
            "unknown" => "unknown",
            _ => "failed",
        };
        self.record(&Value::Null, outcome);
        if let Some(reply) = self.reply.take() {
            let _ = reply.try_send(self.terminal_failure(code, outcome));
        }
    }
    fn terminal_failure(
        &self,
        code: &'static str,
        outcome: &'static str,
    ) -> Result<SemanticReply, ControlError> {
        match self.progress.lock() {
            Ok(progress) => progress.failure(code, outcome),
            Err(e) => e.into_inner().failure("unknown", "unknown"),
        }
    }
    fn record(&self, value: &Value, outcome: &'static str) {
        let target = match &self.request.args {
            SemanticArgs::Navigation(args) => {
                serde_json::to_value(args.target).unwrap_or(Value::Null)
            }
            _ => json!("none"),
        };
        let entry = json!({"operation":self.request.operation,"target":target,"phase":value["navigation"]["phase"].as_str().unwrap_or("replied"),"outcome":value["navigation"]["outcome"].as_str().unwrap_or(outcome),"elapsedMs":now_ms().saturating_sub(self.started_ms)});
        let Ok(mut state) = self.shared.lock() else { return; };
        state.operations.push_back(entry);
        while state.operations.len() > 20 {
            state.operations.pop_front();
        }
    }
    pub fn complete_capture(self, revision: u64, bytes: Vec<u8>) -> Result<(), ControlError> {
        let handle = format!("capture:{}", self.request.request_id);
        let descriptor = CaptureDescriptor {
            handle: handle.clone(),
            mime_type: CaptureMime::Png,
            byte_length: bytes.len(),
        };
        if descriptor.validate().is_err() {
            self.fail("capture-bounds");
            return Err(error("capture-bounds"));
        }
        if self.is_cancelled() {
            self.fail("expired");
            return Err(error("expired"));
        }
        let owner = CaptureOwner {
            request_id: self.request.request_id.clone(),
            window_generation: self.request.window_generation.clone(),
            handle,
        };
        let shared = self.shared.clone();
        let mut state = match shared.lock() {
            Ok(state) => state,
            Err(e) => {
                drop(e.into_inner());
                self.fail("unknown");
                return Err(error("unknown"));
            }
        };
        if state.closed {
            drop(state);
            self.fail("closed");
            return Err(error("closed"));
        }
        // Recheck after acquiring the capture owner, since the caller may
        // have timed out between the initial check and this publication.
        let cancelled = self.progress.try_lock().map_or(true, |progress| progress.abandoned)
            || Instant::now() >= self.deadline || now_ms() >= self.request.deadline_ms;
        if cancelled {
            drop(state);
            self.fail("expired");
            return Err(error("expired"));
        }
        state.capture = Some(Capture {
            owner,
            bytes,
            deadline: self.deadline,
        });
        drop(state);
        self.complete(revision, json!(descriptor));
        Ok(())
    }
    /// HWND comes exclusively from the actual GPUI window at claim time.
    pub fn capture_window(self, hwnd: isize, revision: u64) {
        std::thread::spawn(move || {
            if self.is_cancelled() {
                self.fail("expired");
                return;
            }
            match capture_windows::capture(hwnd) {
                Ok(bytes) => {
                    let _ = self.complete_capture(revision, bytes);
                }
                Err(code) => self.fail(code),
            }
        });
    }
}
impl Drop for UiCall {
    fn drop(&mut self) {
        if let Some(reply) = self.reply.take() {
            let _ = reply.try_send(self.terminal_failure("renderer-lost", "renderer-lost"));
        }
        {
            let mut state = self.shared.lock().unwrap_or_else(|e| e.into_inner());
            if state.active.as_deref() == Some(&self.request.request_id) {
                state.active = None;
            }
        }
        self.progress.lock().unwrap_or_else(|e| e.into_inner()).native_settled = true;
    }
}
#[path = "inspection_projection.rs"]
mod inspection_projection;
pub use inspection_projection::{inspect_window, InspectedControl};
#[cfg(test)]
pub use capture_windows::validate_capture_window;

#[cfg(test)]
mod capture_expiry_tests {
    use super::*;

    #[test]
    fn capture_chunk_snapshot_preserves_bounds_and_release() {
        let (handle, ui) = channel("capture-chunk-generation".into());
        let request = SemanticRequest {
            request_id: "capture-chunk-request".into(),
            window_generation: "capture-chunk-generation".into(),
            expected_revision: 0,
            deadline_ms: now_ms() + 6000,
            operation: SemanticOperation::Screenshot,
            args: SemanticArgs::Empty(EmptyArgs {}),
        };
        let pending = handle.submit(request.clone()).unwrap();
        ui.try_claim(0, now_ms()).unwrap().complete_capture(0, vec![1, 2, 3, 4]).unwrap();
        let descriptor = pending.wait().unwrap();
        let owner = CaptureOwner {
            request_id: request.request_id,
            window_generation: request.window_generation,
            handle: descriptor.value["handle"].as_str().unwrap().into(),
        };
        let chunk = handle.read_capture(&CaptureChunkRequest {
            request_id: owner.request_id.clone(), window_generation: owner.window_generation.clone(),
            handle: owner.handle.clone(), offset: 1, max_bytes: 2,
        }).unwrap();
        assert_eq!(chunk.data, "AgM=");
        assert!(!chunk.done);
        handle.release_capture(&owner).unwrap();
        assert_eq!(handle.read_capture(&CaptureChunkRequest {
            request_id: owner.request_id.clone(), window_generation: owner.window_generation.clone(),
            handle: owner.handle.clone(), offset: 1, max_bytes: 2,
        }).unwrap_err().code, "capture-unavailable");
    }

    #[test]
    fn buffered_capture_expires_despite_future_wall_deadline() {
        let (handle, ui) = channel("generation-expiry".into());
        let request = SemanticRequest {
            request_id: "capture-expiry-original".into(),
            window_generation: "generation-expiry".into(),
            expected_revision: 0,
            deadline_ms: now_ms() + 6000,
            operation: SemanticOperation::Screenshot,
            args: SemanticArgs::Empty(EmptyArgs {}),
        };
        let pending = handle.submit(request.clone()).unwrap();
        let mut call = ui.try_claim(0, now_ms()).unwrap();
        // Model a clock rollback: the converted monotonic budget expires while
        // the absolute wall deadline still lies in the future. No OS clock edit
        // or production-only clock override is needed to exercise the real store.
        let monotonic_deadline = Instant::now() + Duration::from_millis(200);
        call.deadline = monotonic_deadline;
        call.complete_capture(0, vec![42; 8]).unwrap();
        let reply = pending.wait().unwrap();
        let read = CaptureChunkRequest {
            request_id: request.request_id.clone(),
            window_generation: request.window_generation.clone(),
            handle: reply.value["handle"].as_str().unwrap().into(),
            offset: 0,
            max_bytes: 8,
        };
        assert_eq!(handle.read_capture(&read).unwrap().data, "KioqKioqKio=");
        std::thread::sleep(
            monotonic_deadline.saturating_duration_since(Instant::now()) + Duration::from_millis(5),
        );
        assert!(handle.read_capture(&read).is_err());
        let replacement = SemanticRequest {
            request_id: "capture-expiry-replacement".into(),
            ..request
        };
        assert!(handle.submit(replacement).is_ok());
    }
}

#[cfg(test)]
mod pending_poll_tests {
    use super::*;

    fn admitted(operation: SemanticOperation) -> (ControlHandle, UiRequests, PendingCall) {
        let (handle, ui) = channel("poll-generation".into());
        let request = SemanticRequest {
            request_id: "poll-request".into(),
            window_generation: "poll-generation".into(),
            expected_revision: 0,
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
        };
        let pending = handle.submit(request).unwrap();
        (handle, ui, pending)
    }

    #[::core::prelude::v1::test]
    fn poisoned_queue_claim_fails_without_losing_settlement() {
        let (handle, ui, mut pending) = admitted(SemanticOperation::InspectUi);
        let progress = pending.progress.clone();
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _guard = progress.lock().unwrap();
            panic!("fixture poison");
        }));
        assert!(ui.try_claim(0, now_ms()).is_none());
        let poll = pending.poll();
        assert_eq!(poll.response.unwrap().unwrap_err().code, "unknown");
        assert!(poll.settled);
        assert!(handle.is_idle());
    }

    #[::core::prelude::v1::test]
    fn polling_and_cancellation_do_not_wait_for_busy_owners() {
        let (handle, ui, mut pending) = admitted(SemanticOperation::InspectUi);
        let call = ui.try_claim(0, now_ms()).unwrap();
        let shared = handle.shared.lock().unwrap();
        assert!(call.is_cancelled());
        drop(shared);
        let progress = pending.progress.clone();
        let guard = progress.lock().unwrap();
        assert!(call.is_cancelled());
        let poll = pending.poll();
        assert!(poll.response.is_none() && !poll.settled);
        drop(guard);
        assert!(!call.is_cancelled());
        drop(call);
        assert!(pending.poll().settled);
    }

    #[::core::prelude::v1::test]
    fn poisoned_progress_preserves_committed_navigation_receipt() {
        let (handle, ui, mut pending) = admitted(SemanticOperation::Navigate);
        let mut call = ui.try_claim(0, now_ms()).unwrap();
        let progress = pending.progress.clone();
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _guard = progress.lock().unwrap();
            panic!("fixture poison");
        }));
        call.commit(1, json!({"headings":["Code"]}));
        let poll = pending.poll();
        let receipt = poll.response.unwrap().unwrap();
        assert_eq!(receipt.value["navigation"]["committed"], true);
        assert_eq!(receipt.value["navigation"]["outcome"], "unknown");
        assert!(!poll.settled);
        drop(call);
        assert!(pending.poll().settled);
        assert!(handle.is_idle());
    }

    #[test]
    fn cancellation_fails_closed_when_shared_state_is_poisoned() {
        let (handle, ui, pending) = admitted(SemanticOperation::InspectUi);
        let call = ui.try_claim(0, now_ms()).unwrap();
        handle.poison_for_owned_handoff_test();
        assert!(call.is_cancelled());
        drop(call);
        drop(pending);
    }

    #[test]
    fn pending_drop_tolerates_poisoned_progress() {
        let (_handle, _ui, pending) = admitted(SemanticOperation::InspectUi);
        let progress = pending.progress.clone();
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _guard = progress.lock().unwrap();
            panic!("fixture progress lock poison");
        }));
        assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| drop(pending))).is_ok());
        let poisoned = match progress.lock() {
            Err(poisoned) => poisoned,
            Ok(_) => panic!("fixture lock was not poisoned"),
        };
        assert!(poisoned.into_inner().abandoned);
    }

    #[test]
    fn pending_poll_unclaimed_expiry_retains_until_queue_owner_finishes() {
        let (handle, ui, mut pending) = admitted(SemanticOperation::Navigate);
        pending.deadline = Instant::now();
        let first = pending.poll();
        assert_eq!(first.response.unwrap().unwrap_err().code, "expired");
        assert!(!first.settled);
        assert!(!handle.is_idle());
        assert!(pending.poll().response.is_none());
        assert!(ui.try_claim(0, now_ms()).is_none());
        let terminal = pending.poll();
        assert!(terminal.response.is_none());
        assert!(terminal.settled);
        assert!(handle.is_idle());
    }

    #[test]
    fn pending_poll_claimed_capture_timeout_retains_until_late_native_completion() {
        let (handle, ui, mut pending) = admitted(SemanticOperation::Screenshot);
        let call = ui.try_claim(0, now_ms()).unwrap();
        pending.deadline = Instant::now();
        let first = pending.poll();
        assert_eq!(first.response.unwrap().unwrap_err().code, "unknown");
        assert!(!first.settled);
        let again = pending.poll();
        assert!(again.response.is_none());
        assert!(!again.settled);
        assert!(!handle.is_idle());
        assert!(call.complete_capture(0, vec![42; 8]).is_err());
        let terminal = pending.poll();
        assert!(terminal.response.is_none());
        assert!(terminal.settled);
        assert!(handle.is_idle());
    }

    #[test]
    fn pending_poll_committed_timeout_preserves_receipt_without_second_response() {
        let (handle, ui, mut pending) = admitted(SemanticOperation::Navigate);
        let mut call = ui.try_claim(0, now_ms()).unwrap();
        call.commit(1, json!({"headings":["Code"],"controls":[]}));
        pending.deadline = Instant::now();
        let first = pending.poll();
        let receipt = first.response.unwrap().unwrap();
        assert_eq!(receipt.value["navigation"]["committed"], true);
        assert_eq!(receipt.value["navigation"]["visualSettled"], false);
        assert_eq!(receipt.value["navigation"]["phase"], "visual-unsettled");
        assert_eq!(receipt.value["navigation"]["outcome"], "unknown");
        assert!(!first.settled);
        call.complete_navigation(1, json!({"headings":["Code"],"controls":[]}));
        let terminal = pending.poll();
        assert!(terminal.response.is_none());
        assert!(terminal.settled);
        assert!(handle.is_idle());
        assert!(pending.poll().response.is_none());
    }

    #[test]
    fn pending_poll_actual_reply_is_delivered_once_and_incomplete_poll_does_not_wait() {
        let (handle, ui, mut pending) = admitted(SemanticOperation::InspectUi);
        let call = ui.try_claim(0, now_ms()).unwrap();
        let initial = pending.poll();
        assert!(initial.response.is_none());
        assert!(!initial.settled);
        call.complete(1, json!({"headings":["Code"],"controls":[]}));
        let terminal = pending.poll();
        assert_eq!(terminal.response.unwrap().unwrap().revision, 1);
        assert!(terminal.settled);
        assert!(handle.is_idle());
        let repeated = pending.poll();
        assert!(repeated.response.is_none());
        assert!(repeated.settled);
    }

    #[test]
    fn pending_poll_disconnected_reply_keeps_ownership_until_actual_guard_drop() {
        let (handle, ui, mut pending) = admitted(SemanticOperation::Navigate);
        let mut call = ui.try_claim(0, now_ms()).unwrap();
        call.commit(1, json!({"headings":["Code"],"controls":[]}));
        drop(call.reply.take());
        let disconnected = pending.poll();
        let receipt = disconnected.response.unwrap().unwrap();
        assert_eq!(receipt.value["navigation"]["committed"], true);
        assert_eq!(receipt.value["navigation"]["outcome"], "renderer-lost");
        assert!(!disconnected.settled);
        assert!(!handle.is_idle());
        drop(call);
        let terminal = pending.poll();
        assert!(terminal.response.is_none());
        assert!(terminal.settled);
        assert!(handle.is_idle());
    }

    #[test]
    fn pending_poll_reply_before_guard_drop_does_not_release_ownership() {
        let (handle, ui, mut pending) = admitted(SemanticOperation::InspectUi);
        let mut call = ui.try_claim(0, now_ms()).unwrap();
        call.reply
            .take()
            .unwrap()
            .try_send(Ok(call.envelope(1, json!({"headings":["Code"]}))))
            .unwrap();
        let replied = pending.poll();
        assert_eq!(replied.response.unwrap().unwrap().revision, 1);
        assert!(!replied.settled);
        assert!(!handle.is_idle());
        let retained = pending.poll();
        assert!(retained.response.is_none());
        assert!(!retained.settled);
        drop(call);
        let terminal = pending.poll();
        assert!(terminal.response.is_none());
        assert!(terminal.settled);
        assert!(handle.is_idle());
    }

    #[test]
    fn pending_poll_receiver_loss_reports_actual_guard_terminal_once() {
        let (_, ui, mut pending) = admitted(SemanticOperation::Navigate);
        drop(ui);
        let terminal = pending.poll();
        assert_eq!(
            terminal.response.unwrap().unwrap_err().code,
            "renderer-lost"
        );
        assert!(terminal.settled);
        let repeated = pending.poll();
        assert!(repeated.response.is_none());
        assert!(repeated.settled);
    }

    #[test]
    fn pending_poll_claim_race_never_reports_expired_for_claimed_work() {
        for _ in 0..256 {
            let (handle, ui, mut pending) = admitted(SemanticOperation::Navigate);
            let barrier = Arc::new(std::sync::Barrier::new(2));
            let claimant_barrier = barrier.clone();
            let claimant = std::thread::spawn(move || {
                claimant_barrier.wait();
                // Keep the real UI owner alive until the timeout decision is read.
                (ui.try_claim(0, now_ms()), ui)
            });
            pending.deadline = Instant::now();
            barrier.wait();
            let first = pending.poll();
            let (call, _ui) = claimant.join().unwrap();
            // Poll is nonblocking. A concurrent claim can hold the progress
            // lock on the first tick, but must release it before join returns.
            let response = match first.response {
                Some(reply) => reply,
                None => {
                    assert!(!first.settled);
                    pending.poll().response.expect("deadline after claim race")
                }
            }
            .unwrap_err();
            match response.code {
                "expired" => assert!(call.is_none(), "expired work must not be claimed"),
                "unknown" => assert!(call.is_some(), "claimed work must retain its owner"),
                code => panic!("unexpected timeout category: {code}"),
            }
            drop(call);
            let terminal = pending.poll();
            assert!(terminal.response.is_none());
            assert!(terminal.settled);
            assert!(handle.is_idle());
        }
    }
}
