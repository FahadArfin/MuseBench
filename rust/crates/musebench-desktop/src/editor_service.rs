//! Editor leaf of the one inherited-pipe actor. No thread, host, or private budget.
use crate::shared_budget::{Reservation, SharedBudget};
use musebench_core::editor::{
    EDITOR_DOCUMENT_URL, EDITOR_FRAME_BYTES, EditorCapability, EditorRequest, EditorSource,
};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, VecDeque},
    sync::{Arc, Mutex, Weak},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditorTicket {
    pub generation: String,
    pub id: u64,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EditorServiceError {
    Busy,
    Closed,
    Stale,
    Rejected,
    Denied,
    Conflict,
    Unavailable,
    Unknown,
}
impl EditorServiceError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Busy | Self::Rejected => "rejected",
            Self::Closed | Self::Unavailable => "unavailable",
            Self::Stale => "stale",
            Self::Denied => "denied",
            Self::Conflict => "conflict",
            Self::Unknown => "unknown",
        }
    }
}
impl std::fmt::Display for EditorServiceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Editor operation {}. Retain unsaved changes and inspect the current item.",
            self.code()
        )
    }
}
impl std::error::Error for EditorServiceError {}

/// Native callback facts are serializable solely for the inherited pipe. There is
/// deliberately no Deserialize or public constructor accepting page JSON.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CallbackSource {
    generation: String,
    view_id: String,
    navigation_epoch: u64,
    url: String,
    top_frame: bool,
}
impl From<&EditorSource> for CallbackSource {
    fn from(s: &EditorSource) -> Self {
        Self {
            generation: s.generation.clone(),
            view_id: s.view_id.clone(),
            navigation_epoch: s.navigation_epoch,
            url: s.url.clone(),
            top_frame: s.top_frame,
        }
    }
}
impl CallbackSource {
    fn validate(&self, generation: &str) -> bool {
        self.generation == generation
            && self.url == EDITOR_DOCUMENT_URL
            && self.top_frame
            && self.navigation_epoch > 0
            && self.navigation_epoch <= 9_007_199_254_740_991
    }
}
#[derive(Serialize)]
#[serde(tag = "method", content = "params", rename_all_fields = "camelCase")]
pub enum EditorOperation {
    #[serde(rename = "shutdownState")]
    #[allow(
        dead_code,
        reason = "Retained shutdown wire operation; current host close drains ownership through its close protocol"
    )]
    ShutdownState {},
    #[serde(rename = "register")]
    Register {
        view_id: String,
        navigation_epoch: u64,
        item_id: String,
        methods: Vec<String>,
        commands: Vec<String>,
    },
    #[serde(rename = "dispatch")]
    Dispatch {
        source: CallbackSource,
        request: Box<EditorRequest>,
    },
    #[serde(rename = "flushBegin")]
    FlushBegin {
        source: CallbackSource,
        timeout_ms: u64,
    },
    #[serde(rename = "flushAwait")]
    FlushAwait {
        source: CallbackSource,
        flush_id: String,
    },
    #[serde(rename = "lifecycle")]
    Lifecycle { source: CallbackSource },
    #[serde(rename = "assets")]
    Assets {
        source: CallbackSource,
        document_revision: u64,
    },
    #[serde(rename = "revoke")]
    Revoke { view_id: String },
}
fn identity(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}
impl EditorOperation {
    pub fn method(&self) -> &'static str {
        match self {
            Self::ShutdownState { .. } => "shutdownState",
            Self::Register { .. } => "register",
            Self::Dispatch { .. } => "dispatch",
            Self::FlushBegin { .. } => "flushBegin",
            Self::FlushAwait { .. } => "flushAwait",
            Self::Lifecycle { .. } => "lifecycle",
            Self::Assets { .. } => "assets",
            Self::Revoke { .. } => "revoke",
        }
    }
    fn validate(&self, generation: &str) -> bool {
        match self {
            Self::ShutdownState {} => true,
            Self::Register {
                view_id,
                navigation_epoch,
                item_id,
                methods,
                commands,
            } => EditorCapability {
                generation: generation.into(),
                view_id: view_id.clone(),
                navigation_epoch: *navigation_epoch,
                item_id: item_id.clone(),
                methods: methods.clone(),
                commands: commands.clone(),
                token: "a".repeat(43),
            }
            .validate()
            .is_ok(),
            Self::Revoke { view_id } => identity(view_id),
            Self::Dispatch { source, request } => {
                source.validate(generation)
                    && request.generation == source.generation
                    && request.view_id == source.view_id
                    && request.navigation_epoch == source.navigation_epoch
            }
            Self::FlushBegin { source, timeout_ms } => {
                source.validate(generation) && (1..=60000).contains(timeout_ms)
            }
            Self::FlushAwait { source, flush_id } => {
                source.validate(generation) && identity(flush_id)
            }
            Self::Lifecycle { source } | Self::Assets { source, .. } => source.validate(generation),
        }
    }
    fn mutation(&self) -> bool {
        match self {
            Self::ShutdownState {} | Self::Lifecycle { .. } | Self::Assets { .. } => false,
            Self::Dispatch { request, .. } => !matches!(
                request.method.as_str(),
                "work.document.read"
                    | "work.document.readChunk"
                    | "editor.selection.changed"
                    | "editor.draft.list"
                    | "editor.draft.readChunk"
                    | "editor.context.brands"
                    | "editor.context.presenterDisplays"
            ),
            _ => true,
        }
    }
}
pub struct EditorCommand {
    pub wire_id: String,
    pub ticket: EditorTicket,
    pub operation: EditorOperation,
}
pub enum EditorEvent {
    Completed {
        ticket: EditorTicket,
        result: Result<Value, EditorServiceError>,
    },
}
struct Pending {
    reservation: Reservation,
    admission: Weak<()>,
    queued: bool,
    dispatched: bool,
    mutation: bool,
    completion: Option<Result<Value, EditorServiceError>>,
}
struct State {
    budget: Arc<SharedBudget>,
    namespace: u64,
    consumers: Weak<()>,
    generation: String,
    next: u64,
    closed: bool,
    admission_fenced: bool,
    media: Option<EditorMedia>,
    media_cancel: Arc<std::sync::atomic::AtomicBool>,
    commands: VecDeque<EditorCommand>,
    pending: BTreeMap<u64, Pending>,
}
/// One verified private spool; the path is never transferred to the page.
pub struct EditorMedia {
    pub asset_id: String,
    pub hash: String,
    pub mime: &'static str,
    pub revision: u64,
    pub file: Arc<std::fs::File>,
    pub bytes: u64,
    pub revoked: Arc<std::sync::atomic::AtomicBool>,
    pub used: Arc<std::sync::atomic::AtomicU64>,
}
impl Drop for EditorMedia {
    fn drop(&mut self) {
        self.revoked
            .store(true, std::sync::atomic::Ordering::Release);
    }
}
#[derive(Clone)]
pub struct EditorServiceHandle {
    state: Arc<Mutex<State>>,
    _lifetime: Arc<()>,
    generation: String,
}
pub struct EditorServiceEndpoint {
    state: Arc<Mutex<State>>,
}
/// A callback accepted against the same actor budget before any UI queue retains
/// its payload. Moving this token queues the original reservation; dropping an
/// undispatched token cancels it without manufacturing a host receipt.
pub struct EditorAdmission {
    state: Arc<Mutex<State>>,
    _lifetime: Arc<()>,
    command: Option<EditorCommand>,
}
impl Drop for EditorAdmission {
    fn drop(&mut self) {
        let id = self.command.as_ref().map(|command| command.ticket.id);
        // Release only after the payload is gone. Contention leaves the
        // reservation for the actor's bounded cancelled-token sweep.
        drop(self.command.take());
        if let Some(id) = id {
            match self.state.try_lock() {
                Ok(mut state) => state.cancel_unqueued(id),
                Err(std::sync::TryLockError::Poisoned(poisoned)) => {
                    poisoned.into_inner().cancel_unqueued(id)
                }
                Err(std::sync::TryLockError::WouldBlock) => {}
            }
        }
    }
}
pub fn channel_with_budget(
    generation: String,
    budget: Arc<SharedBudget>,
) -> (EditorServiceHandle, EditorServiceEndpoint) {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let namespace = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    assert!(namespace != u64::MAX, "editor channel identity exhausted");
    let lifetime = Arc::new(());
    let state = Arc::new(Mutex::new(State {
        budget,
        namespace,
        consumers: Arc::downgrade(&lifetime),
        generation: generation.clone(),
        next: 0,
        closed: false,
        admission_fenced: false,
        media: None,
        media_cancel: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        commands: VecDeque::new(),
        pending: BTreeMap::new(),
    }));
    (
        EditorServiceHandle {
            state: state.clone(),
            _lifetime: lifetime,
            generation,
        },
        EditorServiceEndpoint { state },
    )
}
impl State {
    fn cancel_unqueued(&mut self, id: u64) {
        if self
            .pending
            .get(&id)
            .is_some_and(|pending| !pending.queued && !pending.dispatched)
        {
            self.pending.remove(&id);
        }
    }
    fn reap_cancelled(&mut self) {
        self.pending
            .retain(|_, p| p.queued || p.dispatched || p.admission.strong_count() != 0);
    }
    fn reap_abandoned(&mut self) {
        self.reap_cancelled();
        if self.consumers.strong_count() == 0 {
            self.abandon();
        }
    }
    fn abandon(&mut self) {
        // An admitted callback token still owns an incomplete pending entry.
        self.pending.retain(|_, p| p.completion.is_none());
    }
}
impl Drop for EditorServiceHandle {
    fn drop(&mut self) {
        if Arc::strong_count(&self._lifetime) == 1 {
            match self.state.try_lock() {
                Ok(mut state) => state.abandon(),
                Err(std::sync::TryLockError::Poisoned(poisoned)) => poisoned.into_inner().abandon(),
                Err(std::sync::TryLockError::WouldBlock) => {}
            }
        }
    }
}
impl EditorServiceHandle {
    pub fn cancel_media(&self) {
        if let Ok(mut state) = self.state.lock() {
            state
                .media_cancel
                .store(true, std::sync::atomic::Ordering::Release);
            let media = state.media.take();
            if let Some(media) = &media {
                media.revoked.store(true, std::sync::atomic::Ordering::Release);
            }
            // Closing the last file handle may block. Release it after unlock.
            drop(state);
            drop(media);
        }
    }
    pub fn take_media(&self, revision: u64) -> Option<EditorMedia> {
        let mut state = self.state.lock().ok()?;
        if state
            .media
            .as_ref()
            .is_some_and(|media| media.revision == revision)
        {
            state.media.take()
        } else {
            None
        }
    }
    pub fn generation(&self) -> &str {
        &self.generation
    }
    pub fn submit(&self, operation: EditorOperation) -> Result<EditorTicket, EditorServiceError> {
        let admission = self.admit(operation)?;
        self.submit_admitted(admission)
    }
    pub fn admit_callback(
        &self,
        source: &EditorSource,
        request: Box<EditorRequest>,
    ) -> Result<EditorAdmission, EditorServiceError> {
        self.admit(EditorOperation::Dispatch {
            source: CallbackSource::from(source),
            request,
        })
    }
    fn admit(&self, operation: EditorOperation) -> Result<EditorAdmission, EditorServiceError> {
        if !operation.validate(&self.generation) {
            return Err(EditorServiceError::Rejected);
        }
        let mut s = self
            .state
            .try_lock()
            .map_err(|error| match error {
                std::sync::TryLockError::WouldBlock => EditorServiceError::Busy,
                std::sync::TryLockError::Poisoned(_) => EditorServiceError::Unknown,
            })?;
        if s.closed {
            return Err(EditorServiceError::Closed);
        }
        if s.admission_fenced {
            return Err(EditorServiceError::Busy);
        }
        s.next = s.next.checked_add(1).ok_or(EditorServiceError::Closed)?;
        let ticket = EditorTicket {
            generation: s.generation.clone(),
            id: s.next,
        };
        let command = EditorCommand {
            wire_id: format!("editor-{}-{}", s.namespace, ticket.id),
            ticket: ticket.clone(),
            operation,
        };
        // Encoding can traverse a full editor frame. Keep it outside the
        // mailbox so UI cancellation and the shutdown fence can acquire it.
        // The ticket may be skipped if the fence wins while encoding.
        drop(s);
        let bytes = serde_json::to_vec(&envelope(&command))
            .map_err(|_| EditorServiceError::Rejected)?
            .len();
        if bytes > EDITOR_FRAME_BYTES {
            return Err(EditorServiceError::Rejected);
        }
        let mut s = self.state.try_lock().map_err(|error| match error {
            std::sync::TryLockError::WouldBlock => EditorServiceError::Busy,
            std::sync::TryLockError::Poisoned(_) => EditorServiceError::Unknown,
        })?;
        // Admission is linearized at reservation, after rechecking the fence.
        if s.closed {
            return Err(EditorServiceError::Closed);
        }
        if s.admission_fenced {
            return Err(EditorServiceError::Busy);
        }
        let reservation = s
            .budget
            .try_reserve(bytes + 4)
            .map_err(|_| EditorServiceError::Busy)?;
        let lifetime = Arc::new(());
        s.pending.insert(
            ticket.id,
            Pending {
                reservation,
                admission: Arc::downgrade(&lifetime),
                queued: false,
                dispatched: false,
                mutation: command.operation.mutation(),
                completion: None,
            },
        );
        Ok(EditorAdmission {
            state: self.state.clone(),
            _lifetime: lifetime,
            command: Some(command),
        })
    }
    pub fn submit_admitted(
        &self,
        mut admission: EditorAdmission,
    ) -> Result<EditorTicket, EditorServiceError> {
        if !Arc::ptr_eq(&self.state, &admission.state) {
            return Err(EditorServiceError::Stale);
        }
        let mut state = self
            .state
            .try_lock()
            .map_err(|error| match error {
                std::sync::TryLockError::WouldBlock => EditorServiceError::Busy,
                std::sync::TryLockError::Poisoned(_) => EditorServiceError::Unknown,
            })?;
        if state.closed {
            return Err(EditorServiceError::Closed);
        }
        let command = admission
            .command
            .as_ref()
            .ok_or(EditorServiceError::Stale)?;
        let pending = state
            .pending
            .get_mut(&command.ticket.id)
            .ok_or(EditorServiceError::Stale)?;
        if pending.queued || pending.dispatched || pending.completion.is_some() {
            return Err(EditorServiceError::Stale);
        }
        // The fence stops new admission, not transfer of already accepted work.
        pending.queued = true;
        let command = admission.command.take().expect("checked admitted command");
        let ticket = command.ticket.clone();
        state.commands.push_back(command);
        Ok(ticket)
    }
    pub fn poll(&self) -> Vec<EditorEvent> {
        let Ok(mut s) = self.state.try_lock() else {
            return vec![];
        };
        let ids: Vec<_> = s
            .pending
            .iter()
            .filter_map(|(id, p)| p.completion.as_ref().map(|_| *id))
            .collect();
        ids.into_iter()
            .filter_map(|id| {
                let p = s.pending.remove(&id)?;
                Some(EditorEvent::Completed {
                    ticket: EditorTicket {
                        generation: s.generation.clone(),
                        id,
                    },
                    result: p.completion?,
                })
            })
            .collect()
    }
}
impl EditorServiceEndpoint {
    /// Reversible host shutdown preflight fence. Accepted commands and receipts
    /// stay owned, and the actor must continue draining them through try_recv.
    pub fn fence_admission(&self) {
        self.state
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .admission_fenced = true;
    }
    pub fn resume_admission(&self) {
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        if !state.closed {
            state.admission_fenced = false;
        }
    }
    pub fn is_drained(&self) -> bool {
        self.state.lock().is_ok_and(|mut state| {
            state.reap_cancelled();
            state.commands.is_empty()
                && state
                    .pending
                    .values()
                    .all(|pending| pending.completion.is_some())
        })
    }
    pub fn try_recv(&self) -> Option<EditorCommand> {
        let mut s = self.state.try_lock().ok()?;
        s.reap_cancelled();
        if s.closed {
            return None;
        }
        let command = s.commands.pop_front()?;
        s.pending.get_mut(&command.ticket.id)?.dispatched = true;
        Some(command)
    }
    pub fn media_cancel(&self) -> Arc<std::sync::atomic::AtomicBool> {
        self.state
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .media_cancel
            .clone()
    }
    pub fn reset_media(&self) {
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        let media = state.media.take();
        if let Some(media) = &media {
            media.revoked.store(true, std::sync::atomic::Ordering::Release);
        }
        drop(state);
        drop(media);
    }
    pub fn install_media(&self, media: EditorMedia) -> Result<(), EditorServiceError> {
        let mut state = self.state.lock().map_err(|_| EditorServiceError::Unknown)?;
        if state.closed
            || state
                .media_cancel
                .load(std::sync::atomic::Ordering::Acquire)
            || state.media.is_some()
        {
            return Err(EditorServiceError::Stale);
        }
        state.media = Some(media);
        Ok(())
    }
    pub fn complete_framed(
        &self,
        ticket: EditorTicket,
        result: Result<Value, EditorServiceError>,
        frame_bytes: Option<usize>,
    ) -> Result<(), EditorServiceError> {
        // The actor owns the result. Measure it before taking the mailbox;
        // revalidate the ticket under the lock before publishing the receipt.
        let bytes = match &result {
            Ok(value) => serde_json::to_vec(value)
                .map_err(|_| EditorServiceError::Rejected)?
                .len() + 4,
            Err(_) => 64,
        };
        let mut s = self.state.lock().map_err(|_| EditorServiceError::Unknown)?;
        if ticket.generation != s.generation {
            return Err(EditorServiceError::Stale);
        }
        let abandoned = s.consumers.strong_count() == 0;
        let p = s
            .pending
            .get_mut(&ticket.id)
            .ok_or(EditorServiceError::Stale)?;
        if !p.dispatched || p.completion.is_some() {
            return Err(EditorServiceError::Stale);
        }
        let oversized = bytes > EDITOR_FRAME_BYTES + 4
            || frame_bytes.is_some_and(|n| n > EDITOR_FRAME_BYTES + 4);
        if abandoned {
            s.pending.remove(&ticket.id);
            if oversized {
                s.budget.close();
                return Err(EditorServiceError::Unknown);
            }
            return Ok(());
        }
        if oversized
            || p.reservation
                .resize(frame_bytes.unwrap_or(bytes).max(bytes))
                .is_err()
        {
            p.reservation
                .resize(64)
                .map_err(|_| EditorServiceError::Unknown)?;
            p.completion = Some(Err(if p.mutation {
                EditorServiceError::Unknown
            } else {
                EditorServiceError::Rejected
            }));
            s.budget.close();
            return Err(EditorServiceError::Unknown);
        }
        p.completion = Some(result);
        Ok(())
    }
    pub fn is_retired(&self) -> bool {
        self.state.try_lock().is_ok_and(|mut s| {
            s.reap_abandoned();
            s.consumers.strong_count() == 0 && s.pending.is_empty() && s.commands.is_empty()
        })
    }
    pub fn close(&self) {
        if let Ok(mut s) = self.state.lock() {
            s.closed = true;
            let commands = std::mem::take(&mut s.commands);
            for p in s.pending.values_mut() {
                // An external callback token still owns its full payload. It
                // releases that reservation when dropped; shrinking here would
                // undercount live bytes outside the actor's command queue.
                if p.queued && p.completion.is_none() {
                    let _ = p.reservation.resize(64);
                    p.completion = Some(Err(if p.dispatched && p.mutation {
                        EditorServiceError::Unknown
                    } else {
                        EditorServiceError::Closed
                    }));
                }
            }
            drop(s);
            drop(commands);
        }
    }
}
impl Drop for EditorServiceEndpoint {
    fn drop(&mut self) {
        self.close();
    }
}
pub fn envelope(command: &EditorCommand) -> Value {
    let mut value = serde_json::to_value(&command.operation).expect("typed editor operation");
    let fields = value.as_object_mut().expect("tagged editor operation");
    fields.insert("protocol".into(), json!(2));
    fields.insert("generation".into(), json!(command.ticket.generation));
    fields.insert("kind".into(), json!("editor.native.request"));
    fields.insert("domain".into(), json!("editor"));
    fields.insert("requestId".into(), json!(command.wire_id));
    value
}
#[cfg(test)]
mod nonblocking_retirement_tests {
    use super::*;
    #[test]
    fn handle_clone_and_last_drop_finish_while_mailbox_is_held() {
        let (handle, endpoint) = channel_with_budget("held".into(), SharedBudget::new());
        let guard = endpoint.state.lock().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            let clone = handle.clone();
            drop(handle);
            drop(clone);
            tx.send(()).unwrap();
        });
        let finished = rx.recv_timeout(std::time::Duration::from_secs(1));
        drop(guard);
        worker.join().unwrap();
        assert_eq!(finished, Ok(()));
        assert!(endpoint.is_retired());
    }
    #[test]
    fn poisoned_mailbox_is_not_reported_as_retryable_contention() {
        let (handle, endpoint) = channel_with_budget("poison".into(), SharedBudget::new());
        let admission = handle.admit(EditorOperation::ShutdownState {}).unwrap();
        let state = endpoint.state.clone();
        assert!(std::thread::spawn(move || {
            let _guard = state.lock().unwrap();
            panic!("fixture poison");
        }).join().is_err());
        assert!(matches!(handle.admit(EditorOperation::ShutdownState {}), Err(EditorServiceError::Unknown)));
        assert!(matches!(handle.submit_admitted(admission), Err(EditorServiceError::Unknown)));
    }
    #[test]
    fn admitted_token_outlives_last_handle_until_cancelled() {
        let budget = SharedBudget::new();
        let (handle, endpoint) = channel_with_budget("admitted".into(), budget.clone());
        let admission = handle.admit(EditorOperation::ShutdownState {}).unwrap();
        drop(handle);
        assert!(!endpoint.is_retired());
        assert_eq!(budget.snapshot().0, 1);
        drop(admission);
        assert!(endpoint.is_retired());
        assert_eq!(budget.snapshot(), (0, 0));
    }
    #[test]
    fn unqueued_admission_drop_finishes_while_mailbox_is_held() {
        let budget = SharedBudget::new();
        let (handle, endpoint) = channel_with_budget("cancel".into(), budget.clone());
        let admission = handle.admit(EditorOperation::ShutdownState {}).unwrap();
        assert_eq!(budget.snapshot().0, 1);
        let guard = endpoint.state.lock().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            drop(admission);
            tx.send(()).unwrap();
        });
        let finished = rx.recv_timeout(std::time::Duration::from_secs(1));
        drop(guard);
        worker.join().unwrap();
        assert_eq!(finished, Ok(()));
        assert!(endpoint.try_recv().is_none());
        assert_eq!(budget.snapshot(), (0, 0));
    }
    #[test]
    fn busy_submit_releases_its_admission_without_waiting_for_mailbox() {
        let budget = SharedBudget::new();
        let (handle, endpoint) = channel_with_budget("busy".into(), budget.clone());
        let admission = handle.admit(EditorOperation::ShutdownState {}).unwrap();
        let guard = endpoint.state.lock().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            tx.send(handle.submit_admitted(admission).err()).unwrap();
        });
        let result = rx.recv_timeout(std::time::Duration::from_secs(1));
        drop(guard);
        worker.join().unwrap();
        assert_eq!(result, Ok(Some(EditorServiceError::Busy)));
        assert!(endpoint.try_recv().is_none());
        assert_eq!(budget.snapshot(), (0, 0));
    }
    #[test]
    fn cancelled_admissions_remain_bounded_until_actor_reaps_them() {
        let budget = SharedBudget::new();
        let (handle, endpoint) = channel_with_budget("bounded".into(), budget.clone());
        let admissions: Vec<_> = (0..32)
            .map(|_| handle.admit(EditorOperation::ShutdownState {}).unwrap())
            .collect();
        assert_eq!(budget.snapshot().0, 32);
        assert!(matches!(
            handle.admit(EditorOperation::ShutdownState {}),
            Err(EditorServiceError::Busy)
        ));
        let guard = endpoint.state.lock().unwrap();
        drop(admissions);
        assert_eq!(budget.snapshot().0, 32);
        drop(guard);
        assert!(endpoint.try_recv().is_none());
        assert_eq!(budget.snapshot(), (0, 0));
    }
    #[test]
    fn completed_reply_releases_when_last_handle_is_reaped() {
        let budget = SharedBudget::new();
        let (handle, endpoint) = channel_with_budget("completed".into(), budget.clone());
        handle.submit(EditorOperation::ShutdownState {}).unwrap();
        let command = endpoint.try_recv().unwrap();
        endpoint
            .complete_framed(command.ticket, Ok(Value::Null), None)
            .unwrap();
        assert_eq!(budget.snapshot().0, 1);
        drop(handle);
        assert!(endpoint.is_retired());
        assert_eq!(budget.snapshot(), (0, 0));
    }
    #[test]
    fn contended_last_drop_preserves_queued_and_admitted_editor_work() {
        let budget = SharedBudget::new();
        let (handle, endpoint) = channel_with_budget("contended".into(), budget.clone());
        handle.submit(EditorOperation::ShutdownState {}).unwrap();
        let completed = endpoint.try_recv().unwrap();
        endpoint
            .complete_framed(completed.ticket, Ok(Value::Null), None)
            .unwrap();
        handle.submit(EditorOperation::ShutdownState {}).unwrap();
        let dispatched = endpoint.try_recv().unwrap();
        handle.submit(EditorOperation::ShutdownState {}).unwrap();
        let admission = handle.admit(EditorOperation::ShutdownState {}).unwrap();
        let retained = budget.snapshot();
        assert_eq!(retained.0, 4);

        let endpoint = Arc::new(endpoint);
        let guard = endpoint.state.lock().unwrap();
        let start = Arc::new(std::sync::Barrier::new(3));
        let (dropped_tx, dropped_rx) = std::sync::mpsc::channel();
        let drop_start = start.clone();
        let dropper = std::thread::spawn(move || {
            drop_start.wait();
            let clone = handle.clone();
            drop(handle);
            drop(clone);
            dropped_tx.send(()).unwrap();
        });
        let (pruned_tx, pruned_rx) = std::sync::mpsc::channel();
        let prune_start = start.clone();
        let prune_endpoint = endpoint.clone();
        let pruner = std::thread::spawn(move || {
            prune_start.wait();
            pruned_tx.send(prune_endpoint.is_retired()).unwrap();
        });
        start.wait();
        let dropped = dropped_rx.recv_timeout(std::time::Duration::from_secs(1));
        let pruned = pruned_rx.recv_timeout(std::time::Duration::from_secs(1));
        assert_eq!(
            budget.snapshot(),
            retained,
            "held mailbox retains every byte"
        );
        drop(guard);
        dropper.join().unwrap();
        pruner.join().unwrap();
        assert_eq!(dropped, Ok(()));
        assert_eq!(pruned, Ok(false));
        assert!(!endpoint.is_retired());
        assert_eq!(
            budget.snapshot().0,
            3,
            "queued, dispatched, and token stay owned"
        );
        let queued = endpoint.try_recv().unwrap();
        endpoint
            .complete_framed(dispatched.ticket, Ok(Value::Null), None)
            .unwrap();
        endpoint
            .complete_framed(queued.ticket, Ok(Value::Null), None)
            .unwrap();
        assert_eq!(budget.snapshot().0, 1);
        assert!(!endpoint.is_retired(), "live admission forbids retirement");
        drop(admission);
        assert!(endpoint.is_retired());
        assert_eq!(budget.snapshot(), (0, 0));
    }
    #[test]
    fn retirement_inspection_does_not_wait_for_editor_mutex() {
        let (_handle, endpoint) = channel_with_budget("retirement".into(), SharedBudget::new());
        let endpoint = Arc::new(endpoint);
        let guard = endpoint.state.lock().unwrap();
        let target = endpoint.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || tx.send(target.is_retired()).unwrap());
        let result = rx.recv_timeout(std::time::Duration::from_secs(1));
        drop(guard);
        worker.join().unwrap();
        assert_eq!(
            result,
            Ok(false),
            "busy ownership evidence cannot block or authorize pruning"
        );
    }
}

#[cfg(test)]
mod admission_fence_transition_tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn fenced_editor_drains_previously_admitted_command() {
        let (handle, endpoint) = channel_with_budget("fence".into(), SharedBudget::new());
        let admission = handle.admit(EditorOperation::ShutdownState {}).unwrap();
        endpoint.fence_admission();
        assert!(!endpoint.is_drained());
        assert!(matches!(handle.admit(EditorOperation::ShutdownState {}), Err(EditorServiceError::Busy)));
        let ticket = handle.submit_admitted(admission).unwrap();
        let command = endpoint.try_recv().unwrap();
        assert_eq!(command.ticket, ticket);
        assert!(!endpoint.is_drained());
        endpoint.complete_framed(ticket, Ok(Value::Null), None).unwrap();
        assert!(endpoint.is_drained());
        endpoint.resume_admission();
        assert!(handle.admit(EditorOperation::ShutdownState {}).is_ok());
    }

    #[::core::prelude::v1::test]
    fn closed_editor_cannot_resume_admission() {
        let (handle, endpoint) = channel_with_budget("closed".into(), SharedBudget::new());
        let admission = handle.admit(EditorOperation::ShutdownState {}).unwrap();
        endpoint.fence_admission();
        endpoint.close();
        endpoint.resume_admission();
        assert!(matches!(handle.submit_admitted(admission), Err(EditorServiceError::Closed)));
        assert!(matches!(handle.admit(EditorOperation::ShutdownState {}), Err(EditorServiceError::Closed)));
    }
}
