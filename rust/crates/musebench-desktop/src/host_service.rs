//! One inherited-pipe protocol-2 actor. No GPUI entity, provider or second store authority.
use crate::{
    app_control::{ControlHandle, PendingCall},
    editor_service::{
        self, EditorServiceEndpoint, EditorServiceError, EditorServiceHandle, EditorTicket,
    },
    finance_service::{
        self, FinanceServiceEndpoint, FinanceServiceError, FinanceServiceHandle, FinanceTicket,
    },
    native_file_io::FileIoError,
    native_file_service::{self, FileTicket, NativeFileEndpoint, NativeFileHandle},
    personal_service::{self, PersonalServiceEndpoint, PersonalServiceHandle},
    retained_services_service::{
        self, RetainedServicesEndpoint, RetainedServicesHandle, RetainedTicket,
    },
    schedules_service::{self, SchedulesServiceEndpoint, SchedulesServiceHandle, SchedulesTicket},
    settings_service::{self, SettingsServiceEndpoint, SettingsServiceHandle, SettingsTicket},
    shared_budget::{Reservation, SharedBudget},
    work_service::{self, WorkServiceEndpoint, WorkServiceError, WorkServiceHandle, WorkTicket},
};
use musebench_bridge::{
    code_client::CodeSession, encode_frame as bridge_encode_frame, FrameDecoder, HostError,
};
use musebench_core::{
    app_control::{CaptureChunkRequest, CaptureOwner, SemanticRequest},
    code_protocol::*,
    protocol::{valid_identifier, Revision},
};
use musebench_platform::{
    process::{HostLaunch, OwnedHost},
    profile::PilotProfile,
};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicU8, Ordering},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

const OPERATION_TIMEOUT: Duration = Duration::from_secs(8);
const EDITOR_FLUSH_AWAIT_TIMEOUT: Duration = Duration::from_secs(61);
const LIFECYCLE_BYTES: usize = musebench_core::protocol::MAX_FRAME_BYTES + 4;
// Monotonic actor publications. A paused Shared owner cannot stall UI readers;
// stop/finish bits can never be cleared by a late handshake publication.
const HOST_READY: u8 = 1;
const HOST_STOPPED: u8 = 2;
const HOST_CLOSED: u8 = 4;
// This actor owns every mutable encoded frame, including temporary sizing
// buffers. Immutable JSON values/strings and OS pipe copies are separate limits.
fn encode_frame(value: &impl serde::Serialize) -> Result<Zeroizing<Vec<u8>>, HostError> {
    bridge_encode_frame(value).map(Zeroizing::new)
}
// Temporary fixture-only diagnostics: emit structure at a rejected response,
// never body text, image data, content tokens, or a successful frame.
#[cfg(test)]
fn code_response_rejection_shape(value: &Value) -> Value {
    fn refs(value: &Value, path: &str, depth: usize, out: &mut Vec<Value>) {
        if depth > 16 || out.len() >= 16 {
            return;
        }
        match value {
            Value::Object(fields)
                if fields.get("kind").and_then(Value::as_str) == Some("contentRef") =>
            {
                out.push(json!({"path":path,"encoding":value["encoding"],
                    "bytes":value["bytes"],"characters":value["characters"],"records":value["records"]}));
            }
            Value::Object(fields) => {
                for (key, child) in fields {
                    refs(child, &format!("{path}/{key}"), depth + 1, out);
                }
            }
            Value::Array(rows) => {
                for (index, child) in rows.iter().take(100).enumerate() {
                    refs(child, &format!("{path}/{index}"), depth + 1, out);
                }
            }
            _ => {}
        }
    }
    let mut references = vec![];
    refs(&value["result"], "/result", 0, &mut references);
    json!({"requestId":value["requestId"],"method":value["method"],
        "outcome":value["result"]["outcome"],"hasResult":value.get("result").is_some(),
        "hasError":value.get("error").is_some(),"references":references})
}
#[derive(Clone)]
pub struct HostConfig {
    pub directory: PathBuf,
    pub node: PathBuf,
    pub generation: String,
}
#[derive(Debug, Clone, Default)]
pub struct Cleanup {
    pub persistence_drained: bool,
    pub confirmed: bool,
    pub normal_exit: bool,
    pub error: Option<String>,
}
impl Cleanup {
    pub fn fully_confirmed(&self) -> bool {
        self.persistence_drained && self.confirmed && self.normal_exit && self.error.is_none()
    }
}
struct Shared {
    final_cleanup: Option<Cleanup>,
    window_state: Option<(bool, bool)>,
    platform_scopes: crate::native_platform_scope::NativeSettingsAuthority,
    background_actions: VecDeque<crate::platform_host::WindowAction>,
    background_acks: VecDeque<(String, bool)>,
    background_enabled: bool,
    code: CodeSession,
    #[cfg(test)]
    code_snapshot_ready: BTreeMap<String, Revision>,
    measurement_history: Option<MeasurementHistorySnapshot>,
    // Last exact ACK on an uninterrupted, unchanged history. A newer event
    // can make the public snapshot pending without invalidating this anchor.
    measurement_history_anchor: Option<MeasurementHistorySnapshot>,
    // A delivered same-owner Code publication paired with its actual source history stamp.
    measurement_history_causal: Option<MeasurementHistorySnapshot>,
    measurement_history_validating: bool,
    measurement_history_enabled: bool,
    measurement_refresh: Option<MeasurementRefresh>,
    measurement_refresh_next: u64,
    measurement_idle: Option<MeasurementIdleRequest>,
    measurement_idle_next: u64,
    code_invalidation: Option<(u64, CodeInvalidation)>,
    queue: VecDeque<CodeRequest>,
    reservations: BTreeMap<String, Reservation>,
    pending: BTreeSet<String>,
    work: Vec<Arc<WorkServiceEndpoint>>,
    finance: Vec<Arc<FinanceServiceEndpoint>>,
    files: Vec<Arc<NativeFileEndpoint>>,
    editor: Vec<Arc<EditorServiceEndpoint>>,
    settings: Vec<Arc<SettingsServiceEndpoint>>,
    schedules: Vec<Arc<SchedulesServiceEndpoint>>,
    retained: Vec<Arc<RetainedServicesEndpoint>>,
    personal: Option<Arc<PersonalServiceEndpoint>>,
    // None: idle; Some(None): fenced/draining; Some(Some): original result.
    // Unknown results remain sticky and cannot authorize a later close retry.
    preflight: Option<Option<Result<(), HostError>>>,
    forced_drop: bool,
    ready: bool,
    stop: bool,
    closed: bool,
}
/// Lifecycle reserves one slot and one maximum frame: at most 31 external
/// operations and 7 MiB minus 4 bytes remain within the hard 32/8 MiB cap.
/// The latest acknowledged task observation from the exact adopted source.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct MeasurementHistorySnapshot {
    pub source_owner_id: String,
    pub source_generation: String,
    pub lease_id: String,
    pub source_owner_epoch: String,
    pub store_generation: String,
    pub project_id: String,
    pub task_id: String,
    pub revision: Value,
    pub source_serial: u64,
    pub code_revision: Option<u64>,
    pub barrier: u64,
}
enum MeasurementRefreshState { Requested, Observing, Observed(MeasurementHistorySnapshot), Ready(MeasurementHistorySnapshot), Failed }
struct MeasurementRefresh { token:u64, deadline:Instant, baseline:MeasurementHistorySnapshot, state:MeasurementRefreshState }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum IdleMethod { Start, Observe, End }
impl IdleMethod { fn wire(self)->&'static str {match self {Self::Start=>"idleStart",Self::Observe=>"idleObserve",Self::End=>"idleEnd"}} }
enum IdleRequestState { Requested(Value), Sent, Observed(u64), Ready(IdleSourceObservation), Failed }
struct MeasurementIdleRequest { token:u64, method:IdleMethod, deadline:Instant, state:IdleRequestState, _reservation:Reservation }
/// Produced only after the original H3 consumer validates and ACKs this serial.
#[derive(Clone, Debug)]
pub(crate) struct IdleSourceObservation { receipt:musebench_core::history_revision::IdleSourceReceipt, serial:u64 }
impl IdleSourceObservation {
    pub(crate) fn receipt(&self)->&musebench_core::history_revision::IdleSourceReceipt {&self.receipt}
    pub(crate) fn serial(&self)->u64 {self.serial}
}
#[derive(Clone)]
struct MeasurementHistoryAdmission {
    source_owner_id: String,
    source_generation: String,
    project_id: String,
    task_id: String,
}
pub struct HostHandle {
    shared: Arc<Mutex<Shared>>,
    published: Arc<AtomicU8>,
    // A timed-out owner must fence late preflight results without waiting
    // for Shared, which may itself be held by a stalled endpoint.
    preflight_timed_out: Arc<AtomicBool>,
    budget: Arc<SharedBudget>,
    invalidation_cursor: Mutex<u64>,
}
impl Clone for HostHandle {
    fn clone(&self) -> Self {
        Self {
            shared: self.shared.clone(),
            published: self.published.clone(),
            preflight_timed_out: self.preflight_timed_out.clone(),
            budget: self.budget.clone(),
            // Each native consumer sees the latest state independently. Response
            // receipts still have one owner and are consumed by their exact ID.
            invalidation_cursor: Mutex::new(0),
        }
    }
}
impl HostHandle {
    fn new(generation: String) -> Result<Self, HostError> {
        Ok(Self {
            shared: Arc::new(Mutex::new(Shared {
                final_cleanup: None,
                window_state: None,
                platform_scopes: crate::native_platform_scope::NativeSettingsAuthority::default(),
                background_actions: VecDeque::new(),
                background_acks: VecDeque::new(),
                background_enabled: false,
                code: CodeSession::new(generation)?,
                #[cfg(test)]
                code_snapshot_ready: BTreeMap::new(),
                measurement_history: None,
                measurement_history_anchor: None,
                measurement_history_causal: None,
                measurement_history_validating: false,
                measurement_history_enabled: false,
                measurement_refresh: None,
                measurement_refresh_next: 0,
                measurement_idle: None,
                measurement_idle_next: 0,
                code_invalidation: None,
                queue: VecDeque::new(),
                reservations: BTreeMap::new(),
                pending: BTreeSet::new(),
                work: vec![],
                finance: vec![],
                files: vec![],
                editor: vec![],
                settings: vec![],
                schedules: vec![],
                retained: vec![],
                personal: None,
                preflight: None,
                forced_drop: false,
                ready: false,
                stop: false,
                closed: false,
            })),
            published: Arc::new(AtomicU8::new(0)),
            preflight_timed_out: Arc::new(AtomicBool::new(false)),
            budget: SharedBudget::new(),
            invalidation_cursor: Mutex::new(0),
        })
    }
    /// No value means the actual source observation is not presently proven current.
    pub(crate) fn request_measurement_idle(&self, method:IdleMethod, params:Value)->Result<u64,HostError>{
        let mut state=self.shared.lock().map_err(|_|HostError::UnknownOutcome)?;
        if state.stop||state.closed||!state.ready||!state.measurement_history_enabled||state.measurement_idle.is_some()||state.measurement_idle_next>=32 {return Err(HostError::Rejected);}
        if serde_json::to_vec(&params).map_err(|_|HostError::Rejected)?.len()>8192 {return Err(HostError::Rejected);}
        let token=state.measurement_idle_next+1;state.measurement_idle_next=token;
        state.measurement_idle=Some(MeasurementIdleRequest{token,method,deadline:Instant::now()+OPERATION_TIMEOUT,state:IdleRequestState::Requested(params),_reservation:self.budget.try_reserve(16384).map_err(|_|HostError::Rejected)?});Ok(token)
    }
    pub(crate) fn take_measurement_idle(&self,token:u64)->Result<Option<IdleSourceObservation>,HostError>{
        let mut state=match self.shared.try_lock() {Ok(state)=>state,Err(std::sync::TryLockError::WouldBlock)=>return Ok(None),Err(std::sync::TryLockError::Poisoned(_))=>return Err(HostError::UnknownOutcome)};
        if state.stop||state.closed {return Err(HostError::UnknownOutcome);}
        let request=state.measurement_idle.as_mut().ok_or(HostError::Rejected)?;
        if request.token!=token {return Err(HostError::Rejected);}
        if Instant::now()>request.deadline && !matches!(request.state,IdleRequestState::Ready(_)) {request.state=IdleRequestState::Failed;}
        match &request.state {IdleRequestState::Failed=>Err(HostError::UnknownOutcome),IdleRequestState::Ready(value)=>{let value=value.clone();state.measurement_idle=None;Ok(Some(value))},_=>Ok(None)}
    }
    pub(crate) fn measurement_history_snapshot(&self) -> Result<Option<MeasurementHistorySnapshot>, HostError> {
        let state = self.shared.lock().map_err(|_| HostError::UnknownOutcome)?;
        if state.stop || state.closed { return Ok(None); }
        Ok(state.measurement_history.clone())
    }
    pub(crate) fn measurement_history_baseline(&self) -> Result<Option<MeasurementHistorySnapshot>, HostError> {
        let state = self.try_channel_admission()?;
        if state.stop || state.closed { return Ok(None); }
        Ok(Self::measurement_history_live_baseline(&state).cloned())
    }
    // A refresh does not erase the last ACKed baseline while it is in flight.
    // A failed/expired refresh or terminal host still fences it immediately.
    fn measurement_history_live_baseline(state: &Shared) -> Option<&MeasurementHistorySnapshot> {
        if state.measurement_history_validating { return None; }
        match state.measurement_refresh.as_ref() {
            Some(refresh) if matches!(refresh.state, MeasurementRefreshState::Failed) => None,
            Some(refresh) if Instant::now() >= refresh.deadline && !matches!(refresh.state, MeasurementRefreshState::Ready(_)) => None,
            Some(refresh) => Some(&refresh.baseline),
            None => state.measurement_history.as_ref().or(state.measurement_history_anchor.as_ref()),
        }
    }
    pub(crate) fn measurement_history_causal_snapshot(&self) -> Result<Option<MeasurementHistorySnapshot>, HostError> {
        let state = self.try_channel_admission()?;
        if state.stop || state.closed || Self::measurement_history_live_baseline(&state).is_none() { return Ok(None); }
        Ok(state.measurement_history_causal.clone())
    }
    // One bounded, single-consumer mailbox. A token is issued only after the
    // caller's invalidation; an older in-flight observation cannot be reused.
    pub(crate) fn request_measurement_history_refresh(&self) -> Result<u64, HostError> {
        let mut state=self.try_channel_admission()?;
        if state.stop || state.closed || !state.ready || state.measurement_refresh.is_some() || !state.measurement_history_enabled {return Err(HostError::Rejected);}
        let token=state.measurement_refresh_next.checked_add(1).ok_or(HostError::Rejected)?;
        let deadline=Instant::now().checked_add(OPERATION_TIMEOUT).ok_or(HostError::Rejected)?;
        let baseline=Self::measurement_history_live_baseline(&state).cloned().ok_or(HostError::Rejected)?;
        state.measurement_history=None;
        state.measurement_refresh_next=token;
        state.measurement_refresh=Some(MeasurementRefresh{token,deadline,baseline,state:MeasurementRefreshState::Requested});
        Ok(token)
    }
    pub(crate) fn measurement_history_stage(&self) -> &'static str {
        let Ok(state) = self.shared.try_lock() else { return "mailbox-busy"; };
        if state.stop || state.closed { return "stopped"; }
        if !state.ready { return "host-not-ready"; }
        if !state.measurement_history_enabled { return "history-disabled"; }
        match state.measurement_refresh.as_ref().map(|r| &r.state) {
            Some(MeasurementRefreshState::Requested) => "observe-requested",
            Some(MeasurementRefreshState::Observing) => "observe-in-flight",
            Some(MeasurementRefreshState::Observed(_)) => "ack-pending",
            Some(MeasurementRefreshState::Ready(_)) => "refresh-ready",
            Some(MeasurementRefreshState::Failed) => "refresh-failed",
            None if state.measurement_history.is_some() => "baseline-available",
            None if state.measurement_history_anchor.is_some() => "anchor-available",
            None => "baseline-unavailable",
        }
    }
    pub(crate) fn measurement_history_refresh(&self,token:u64)->Result<Option<MeasurementHistorySnapshot>,HostError>{
        let mut state=match self.shared.try_lock() {Ok(state)=>state,Err(std::sync::TryLockError::WouldBlock)=>return Ok(None),Err(std::sync::TryLockError::Poisoned(_))=>return Err(HostError::UnknownOutcome)};
        if state.stop || state.closed {return Err(HostError::UnknownOutcome);}
        let refresh=state.measurement_refresh.as_mut().ok_or(HostError::Rejected)?;
        if refresh.token!=token{return Err(HostError::Rejected);}
        if Instant::now()>=refresh.deadline && !matches!(refresh.state,MeasurementRefreshState::Ready(_)){refresh.state=MeasurementRefreshState::Failed;}
        match &refresh.state {
            MeasurementRefreshState::Ready(value)=>{let value=value.clone();state.measurement_refresh=None;Ok(Some(value))},
            MeasurementRefreshState::Failed=>Err(HostError::UnknownOutcome),
            _=>Ok(None),
        }
    }
    pub fn is_ready(&self) -> bool {
        !self.shared.is_poisoned() && self.published.load(Ordering::Acquire) == HOST_READY
    }
    /// Actor terminal publication, not proof of a fully confirmed process exit.
    /// Poison or mailbox contention alone cannot authorize treating it as closed.
    pub fn is_closed(&self) -> bool {
        self.published.load(Ordering::Acquire) & HOST_CLOSED != 0
    }
    #[cfg(test)]
    pub fn accounting(&self) -> (usize, usize) {
        self.budget.snapshot()
    }
    pub fn poll_background_action(&self) -> Option<crate::platform_host::WindowAction> {
        self.shared.try_lock().ok()?.background_actions.pop_front()
    }
    pub fn acknowledge_background_action(&self, id: &str, handled: bool) -> Result<(), HostError> {
        let mut state = self.shared.try_lock().map_err(|_| HostError::Rejected)?;
        if state.background_acks.len() >= 32 {
            return Err(HostError::Rejected);
        }
        state.background_acks.push_back((id.into(), handled));
        Ok(())
    }
    pub fn background_enabled(&self) -> Result<bool, HostError> {
        let state = self.shared.try_lock().map_err(|_| HostError::Rejected)?;
        Ok(state.background_enabled)
    }
    pub fn publish_window_state(&self, visible: bool, focused: bool) -> Result<(), HostError> {
        let mut state = self.shared.try_lock().map_err(|_| HostError::Rejected)?;
        if state.stop || state.closed {
            return Err(HostError::Disconnected);
        }
        state.window_state = Some((visible, visible && focused));
        Ok(())
    }
    /// Bounded UI admission after every native domain and source editor gate.
    pub fn begin_final_shutdown(&self) -> Result<(), HostError> {
        let mut state = self.shared.try_lock().map_err(|error| match error {
            std::sync::TryLockError::WouldBlock => HostError::Rejected,
            _ => HostError::UnknownOutcome,
        })?;
        if state.forced_drop || state.platform_scopes.unknown() {
            return Err(HostError::UnknownOutcome);
        }
        if state.stop {
            return Ok(());
        }
        if !matches!(state.preflight, Some(Some(Ok(())))) {
            return Err(HostError::Rejected);
        }
        self.budget.close();
        state.stop = true;
        state.ready = false;
        self.published.fetch_or(HOST_STOPPED, Ordering::Release);
        Ok(())
    }
    pub fn final_cleanup(&self) -> Option<Cleanup> {
        match self.shared.try_lock() {
            Ok(state) => state.final_cleanup.clone(),
            Err(std::sync::TryLockError::WouldBlock) => None,
            Err(_) => Some(Cleanup {
                error: Some("Host cleanup authority poisoned.".into()),
                ..Cleanup::default()
            }),
        }
    }
    pub fn submit(&self, operation: CodeOperation) -> Result<String, HostError> {
        if matches!(
            operation,
            CodeOperation::Hello(_) | CodeOperation::Shutdown(_)
        ) {
            return Err(HostError::Rejected);
        }
        #[cfg(test)]
        let method = operation.method().as_str();
        let locked = self.shared.try_lock();
        #[cfg(test)]
        if let Err(error) = &locked {
            eprintln!("code-admission method={method} shared-lock={error:?}");
        }
        let mut state = locked.map_err(|error| match error {
            std::sync::TryLockError::WouldBlock => HostError::Rejected,
            std::sync::TryLockError::Poisoned(_) => HostError::UnknownOutcome,
        })?;
        if !state.ready || state.stop || state.closed {
            #[cfg(test)]
            eprintln!(
                "code-admission method={method} unavailable ready={} stop={} closed={}",
                state.ready, state.stop, state.closed
            );
            return Err(HostError::Disconnected);
        }
        let request = state.code.next_request(operation);
        #[cfg(test)]
        if let Err(error) = &request {
            eprintln!("code-admission method={method} next-request={error:?}");
        }
        let request = request?;
        let reservation = self
            .budget
            .try_reserve(encode_frame(&request)?.len())
            .map_err(|_| {
                #[cfg(test)]
                eprintln!(
                    "code-admission method={method} global-budget={:?}",
                    self.budget.snapshot()
                );
                HostError::Rejected
            })?;
        let enqueued = state.code.enqueue(request.clone());
        #[cfg(test)]
        if let Err(error) = &enqueued {
            eprintln!("code-admission method={method} enqueue={error:?}");
        }
        enqueued?;
        let id = request.request_id.clone();
        state.reservations.insert(id.clone(), reservation);
        state.pending.insert(id.clone());
        state.queue.push_back(request);
        Ok(id)
    }
    #[cfg(test)]
    pub(crate) fn completed_code_snapshot_for_test(&self, id: &str) -> Option<Revision> {
        let state = self.shared.try_lock().ok()?;
        if !state.ready
            || state.closed
            || state.stop
            || state.code.is_disconnected()
            || state.pending.contains(id)
            || !state.reservations.contains_key(id)
        {
            return None;
        }
        state.code_snapshot_ready.get(id).copied()
    }
    pub fn take_response(&self, id: &str) -> Option<Result<CodeResponse, HostError>> {
        let mut state = self.shared.try_lock().ok()?;
        let result = state.code.take_response(id)?;
        #[cfg(test)]
        state.code_snapshot_ready.remove(id);
        state.reservations.remove(id);
        Some(result)
    }
    pub fn take_invalidation(&self) -> Option<CodeInvalidation> {
        let state = self.shared.try_lock().ok()?;
        let mut cursor = self.invalidation_cursor.try_lock().ok()?;
        let (sequence, event) = state.code_invalidation.as_ref()?;
        if *sequence <= *cursor {
            return None;
        }
        let mut result = event.clone();
        result.resync |= sequence.saturating_sub(*cursor) > 1;
        *cursor = *sequence;
        Some(result)
    }
    pub fn new_work_channel(&self) -> Result<WorkServiceHandle, HostError> {
        let mut state = self.try_channel_admission()?;
        self.create_work_channel(&mut state)
    }
    fn try_channel_admission(&self) -> Result<std::sync::MutexGuard<'_, Shared>, HostError> {
        self.shared.try_lock().map_err(|error| match error {
            std::sync::TryLockError::WouldBlock => HostError::Rejected,
            std::sync::TryLockError::Poisoned(_) => HostError::UnknownOutcome,
        })
    }
    fn create_work_channel(&self, state: &mut Shared) -> Result<WorkServiceHandle, HostError> {
        if state.stop || state.closed {
            return Err(HostError::Disconnected);
        }
        if state.work.len() >= 31 {
            return Err(HostError::Rejected);
        }
        let (handle, endpoint) =
            work_service::channel_with_budget(state.code.generation().into(), self.budget.clone());
        state.work.push(Arc::new(endpoint));
        Ok(handle)
    }
    /// Only for initial preparation before Application::run, never a UI route.
    /// Retry lock contention before creation for at most eight seconds. Capacity,
    /// stopped/closed state and poisoned ownership return without retry.
    pub fn new_work_channel_for_startup(
        &self,
        timeout: Duration,
    ) -> Result<WorkServiceHandle, HostError> {
        let deadline = Instant::now() + timeout.min(OPERATION_TIMEOUT);
        loop {
            match self.shared.try_lock() {
                Ok(mut state) => return self.create_work_channel(&mut state),
                Err(std::sync::TryLockError::Poisoned(_)) => return Err(HostError::UnknownOutcome),
                Err(std::sync::TryLockError::WouldBlock) if Instant::now() < deadline => {
                    thread::sleep(Duration::from_millis(1))
                }
                Err(std::sync::TryLockError::WouldBlock) => return Err(HostError::Rejected),
            }
        }
    }
    pub fn new_file_channel(&self) -> Result<NativeFileHandle, HostError> {
        let mut state = self.try_channel_admission()?;
        if state.stop || state.closed || state.preflight.is_some() {
            return Err(HostError::Disconnected);
        }
        if state.files.len() >= 31 {
            return Err(HostError::Rejected);
        }
        let (handle, endpoint) = native_file_service::channel_with_budget(
            state.code.generation().into(),
            self.budget.clone(),
        );
        state.files.push(Arc::new(endpoint));
        Ok(handle)
    }
    pub fn new_finance_channel(&self) -> Result<FinanceServiceHandle, HostError> {
        let mut state = self.try_channel_admission()?;
        if state.stop || state.closed {
            return Err(HostError::Disconnected);
        }
        if state.finance.len() >= 31 {
            return Err(HostError::Rejected);
        }
        let (handle, endpoint) = finance_service::channel_with_budget(
            state.code.generation().into(),
            self.budget.clone(),
        );
        state.finance.push(Arc::new(endpoint));
        Ok(handle)
    }
    /// One persistent mailbox for a native-owned trusted editor view. It shares
    /// the actor's existing budget; completed unread replies retain capacity.
    pub fn new_editor_channel(&self) -> Result<EditorServiceHandle, HostError> {
        let mut state = self.try_channel_admission()?;
        if state.stop || state.closed {
            return Err(HostError::Disconnected);
        }
        if state.preflight.is_some() || state.editor.len() >= 31 {
            return Err(HostError::Rejected);
        }
        let (handle, endpoint) = editor_service::channel_with_budget(
            state.code.generation().into(),
            self.budget.clone(),
        );
        state.editor.push(Arc::new(endpoint));
        Ok(handle)
    }
    /// Native Settings borrows the same actor and budget; UI admission only tries the lock.
    pub fn new_settings_channel(&self) -> Result<SettingsServiceHandle, HostError> {
        let mut state = self.try_channel_admission()?;
        if state.stop || state.closed {
            return Err(HostError::Disconnected);
        }
        if state.preflight.is_some() || state.settings.len() >= 31 {
            return Err(HostError::Rejected);
        }
        let (handle, endpoint) = settings_service::channel_with_budget(
            state.code.generation().into(),
            self.budget.clone(),
        );
        handle
            .set_platform_authority(state.platform_scopes.clone())
            .map_err(|_| HostError::Rejected)?;
        state.settings.push(Arc::new(endpoint));
        Ok(handle)
    }
    pub fn new_schedules_channel(&self) -> Result<SchedulesServiceHandle, HostError> {
        let mut state = self.try_channel_admission()?;
        if state.stop || state.closed {
            return Err(HostError::Disconnected);
        }
        if state
            .schedules
            .iter()
            .any(|endpoint| endpoint.has_unknown())
        {
            return Err(HostError::UnknownOutcome);
        }
        if state.preflight.is_some() || state.schedules.len() >= 31 {
            return Err(HostError::Rejected);
        }
        let (handle, endpoint) = schedules_service::channel_with_budget(
            state.code.generation().into(),
            self.budget.clone(),
        );
        state.schedules.push(Arc::new(endpoint));
        Ok(handle)
    }
    pub fn new_retained_services_channel(&self) -> Result<RetainedServicesHandle, HostError> {
        let mut state = self.try_channel_admission()?;
        if state.stop || state.closed {
            return Err(HostError::Disconnected);
        }
        if state.preflight.is_some() || state.retained.len() >= 31 {
            return Err(HostError::Rejected);
        }
        let (handle, endpoint) = retained_services_service::channel_with_budget(
            state.code.generation().into(),
            self.budget.clone(),
        );
        state.retained.push(Arc::new(endpoint));
        Ok(handle)
    }
    /// A single source Personal coordinator; only an exactly consumed clean owner can retire.
    pub fn new_personal_channel(&self) -> Result<PersonalServiceHandle, HostError> {
        let mut state = self.try_channel_admission()?;
        if state.stop || state.closed {
            return Err(HostError::Disconnected);
        }
        if state
            .personal
            .as_ref()
            .is_some_and(|endpoint| endpoint.is_retired())
        {
            state.personal = None;
        }
        if state.preflight.is_some() || state.personal.is_some() {
            return Err(HostError::Rejected);
        }
        let (handle, endpoint) = personal_service::channel_with_budget(
            state.code.generation().into(),
            self.budget.clone(),
        );
        state.personal = Some(Arc::new(endpoint));
        Ok(handle)
    }
    /// Begin the global editor fence while the native window is still alive,
    /// after its per-view original close receipts. No process or store closes.
    pub fn begin_editor_preflight(&self) -> Result<(), HostError> {
        if self.preflight_timed_out.load(Ordering::Acquire) {
            return Err(HostError::UnknownOutcome);
        }
        let mut state = self.shared.try_lock().map_err(|error| match error {
            std::sync::TryLockError::WouldBlock => HostError::Rejected,
            std::sync::TryLockError::Poisoned(_) => HostError::UnknownOutcome,
        })?;
        if self.preflight_timed_out.load(Ordering::Acquire) {
            return Err(HostError::UnknownOutcome);
        }
        if matches!(state.preflight, Some(Some(Ok(())))) {
            return Ok(());
        }
        if state.stop || state.closed {
            return Err(HostError::Disconnected);
        }
        if state.preflight.is_none() {
            // The UI only queues this request. Leaf mailbox locks and the
            // reversible fence belong to the existing actor, off the UI thread.
            state.preflight = Some(None);
        }
        Ok(())
    }
    /// None is pending. Rejected means known blocked and resumes editor
    /// admission. Unknown remains fenced and is sticky across later polls.
    /// Success stays recorded for the outer HostOwner::shutdown to reuse.
    pub fn poll_editor_preflight(&self) -> Option<Result<(), HostError>> {
        if self.preflight_timed_out.load(Ordering::Acquire) {
            return Some(Err(HostError::UnknownOutcome));
        }
        let mut state = match self.shared.try_lock() {
            Ok(state) => state,
            Err(std::sync::TryLockError::WouldBlock) => return None,
            Err(std::sync::TryLockError::Poisoned(_)) => {
                return Some(Err(HostError::UnknownOutcome));
            }
        };
        if self.preflight_timed_out.load(Ordering::Acquire) {
            return Some(Err(HostError::UnknownOutcome));
        }
        if let Some(Some(result)) = &state.preflight {
            let result = result.clone();
            if result == Err(HostError::Rejected) {
                state.preflight = None;
            }
            return Some(result);
        }
        state.closed.then_some(Err(HostError::Disconnected))
    }
    /// Synchronous owner/actor operation: never call from a native UI callback.
    /// Keep budget closure and Shared stop under one guard for actor observation.
    pub fn stop_admission(&self) {
        if let Ok(mut state) = self.shared.lock() {
            // Publish ordinary stop and close admission under the same guard
            // used by the actor's combined stop/budget observation.
            self.budget.close();
            state.stop = true;
            state.ready = false;
            self.published.fetch_or(HOST_STOPPED, Ordering::Release);
        } else {
            // A poisoned host state still must not admit Work or reverse calls.
            self.budget.close();
            self.published.fetch_or(HOST_STOPPED, Ordering::Release);
        }
    }
    fn finish(&self) {
        self.stop_admission();
        let endpoints = if let Ok(mut state) = self.shared.lock() {
            state.closed = true;
            state.queue.clear();
            state.code.disconnect();
            // Fixed-size terminal errors have no dynamically retained payload.
            for id in std::mem::take(&mut state.pending) {
                if let Some(reservation) = state.reservations.get_mut(&id) {
                    let _ = reservation.resize(64);
                }
            }
            // Admission is stopped before releasing Shared. Close leaf
            // mailboxes outside this guard so their locks cannot hold up
            // unrelated host observations and shutdown polling.
            Some((state.personal.clone(), state.editor.clone(), state.settings.clone(),
                state.schedules.clone(), state.retained.clone(), state.files.clone(),
                state.finance.clone(), state.work.clone()))
        } else {
            None
        };
        if let Some((personal, editor, settings, schedules, retained, files, finance, work)) = endpoints {
            if let Some(endpoint) = personal { endpoint.close(); }
            for endpoint in editor { endpoint.close(); }
            for endpoint in settings { endpoint.close(); }
            for endpoint in schedules { endpoint.close(); }
            for endpoint in retained { endpoint.disconnect_unknown(); }
            for endpoint in files { endpoint.close(); }
            for endpoint in finance { endpoint.close(); }
            for endpoint in work { endpoint.close(); }
        }
        // Only actor termination publishes closed, including poisoned teardown.
        // Existing unknown receipts and reservations are not synthesized/released.
        self.published.fetch_or(HOST_CLOSED, Ordering::Release);
    }
}
pub struct HostOwner {
    pub handle: HostHandle,
    worker: Option<thread::JoinHandle<Cleanup>>,
    cleanup: Cleanup,
    adopted: Option<Arc<Mutex<Option<OwnedHost>>>>,
}
#[derive(Clone)]
enum HostFixtureMode {
    #[allow(
        dead_code,
        reason = "Retained non-control fixture launch mode; invoked by native integration tests"
    )]
    Code,
    FinancePreparation,
    NativeControl,
    NativeControlRuntime,
    Continuation(musebench_platform::process::ContinuationLaunch),
}
impl HostOwner {
    // Consumes the already-created owned channel; this is not a trusted
    // measurement bootstrap or a process-identity admission.
    #[allow(
        clippy::result_large_err,
        reason = "Rejection must return the exact original owned process bundle."
    )]
    pub(crate) fn adopt_owned(
        host: OwnedHost,
        generation: String,
        control: ControlHandle,
    ) -> Result<Self, (HostError, OwnedHost)> {
        Self::adopt_owned_inner(
            Arc::new(Mutex::new(Some(host))),
            generation,
            control,
            None,
            #[cfg(test)]
            false,
        )
    }
    /// Adopt the same H3-accepted host and bind history on that actor's pipe.
    #[cfg(windows)]
    pub(crate) fn adopt_measurement_owned(
        host: OwnedHost,
        generation: String,
        control: ControlHandle,
        ready: musebench_platform::process::MeasurementReady,
        bind_code_history: bool,
    ) -> Result<Self, (HostError, OwnedHost)> {
        if host.generation() != generation || ready.source_generation != generation
            || host.root_pid() != Some(ready.child_pid) || ready.source_owner_id.is_empty() {
            return Err((HostError::Rejected, host));
        }
        let admission = bind_code_history.then(||MeasurementHistoryAdmission {
            source_owner_id: ready.source_owner_id, source_generation: ready.source_generation,
            project_id: "fixture-project-history".into(), task_id: "fixture-history".into(),
        });
        Self::adopt_owned_inner(Arc::new(Mutex::new(Some(host))), generation, control, admission,
            #[cfg(test)] false)
    }
    #[allow(
        clippy::result_large_err,
        reason = "Rejection must return the exact original owned process bundle."
    )]
    fn adopt_owned_inner(
        handoff: Arc<Mutex<Option<OwnedHost>>>,
        generation: String,
        control: ControlHandle,
        measurement: Option<MeasurementHistoryAdmission>,
        #[cfg(test)] panic_actor: bool,
    ) -> Result<Self, (HostError, OwnedHost)> {
        let recover = |error| {
            (
                error,
                handoff
                    .lock()
                    .expect("private handoff mutex")
                    .take()
                    .expect("original host"),
            )
        };
        match control.handoff_generation() {
            Ok(value) if value == generation => {}
            Ok(_) => return Err(recover(HostError::Rejected)),
            Err(_) => return Err(recover(HostError::UnknownOutcome)),
        }
        let handle = HostHandle::new(generation.clone()).map_err(&recover)?;
        let lifecycle = handle
            .budget
            .try_reserve(LIFECYCLE_BYTES)
            .map_err(|_| recover(HostError::Rejected))?;
        let session = CodeSession::new(generation.clone()).map_err(&recover)?;
        let worker_handoff = handoff.clone();
        let worker_handle = handle.clone();
        let worker = match thread::Builder::new().spawn(move || {
            let actor = Actor::new_with_session(
                Box::new(RetainedOwnedPipe(worker_handoff)),
                worker_handle,
                control,
                lifecycle,
                generation,
                session,
            );
            let mut actor = actor;
            actor.measurement_history = measurement;
            #[cfg(test)]
            if panic_actor {
                actor.after_stop_snapshot =
                    Some(Box::new(|| panic!("fixture adopted actor panic")));
            }
            actor.run()
        }) {
            Ok(worker) => worker,
            Err(_) => return Err(recover(HostError::UnknownOutcome)),
        };
        Ok(Self {
            handle,
            worker: Some(worker),
            cleanup: Cleanup::default(),
            adopted: Some(handoff),
        })
    }
    #[cfg(test)]
    fn adopt_owned_for_test(
        host: OwnedHost,
        generation: String,
        control: ControlHandle,
    ) -> Result<Self, (HostError, OwnedHost)> {
        Self::adopt_owned(host, generation, control)
    }
    #[cfg(test)]
    fn adopt_owned_panicking_for_test(
        holder: Arc<Mutex<Option<OwnedHost>>>,
        generation: String,
        control: ControlHandle,
    ) -> Result<Self, (HostError, OwnedHost)> {
        Self::adopt_owned_inner(holder, generation, control, None, true)
    }
    pub fn launch_continuation_fixture(
        profile: Arc<PilotProfile>,
        config: HostConfig,
        control: ControlHandle,
        binding: musebench_platform::process::ContinuationLaunch,
    ) -> Result<Self, HostError> {
        Self::launch_mode(
            profile,
            config,
            control,
            HostFixtureMode::Continuation(binding),
        )
    }
    pub fn launch_finance_preparation_fixture(
        profile: Arc<PilotProfile>,
        config: HostConfig,
        control: ControlHandle,
    ) -> Result<Self, HostError> {
        Self::launch_mode(
            profile,
            config,
            control,
            HostFixtureMode::FinancePreparation,
        )
    }
    /// Call before opening GPUI. Process launch is bounded but is not a UI operation.
    #[allow(
        dead_code,
        reason = "Retained non-control fixture constructor used by native integration tests"
    )]
    pub fn launch(
        profile: Arc<PilotProfile>,
        config: HostConfig,
        control: ControlHandle,
    ) -> Result<Self, HostError> {
        Self::launch_mode(profile, config, control, HostFixtureMode::Code)
    }
    /// Explicit fixture listener; existing non-control callers retain no HTTP surface.
    #[allow(
        dead_code,
        reason = "Retained explicit control fixture constructor used by native integration tests"
    )]
    pub fn launch_native_control_fixture(
        profile: Arc<PilotProfile>,
        config: HostConfig,
        control: ControlHandle,
    ) -> Result<Self, HostError> {
        Self::launch_mode(profile, config, control, HostFixtureMode::NativeControl)
    }
    /// Explicitly opted-in synthetic runtime; the default continuation remains blocked.
    #[allow(
        dead_code,
        reason = "Retained explicit synthetic runtime fixture constructor used by Schedules integration tests"
    )]
    pub fn launch_native_runtime_fixture(
        profile: Arc<PilotProfile>,
        config: HostConfig,
        control: ControlHandle,
    ) -> Result<Self, HostError> {
        Self::launch_mode(
            profile,
            config,
            control,
            HostFixtureMode::NativeControlRuntime,
        )
    }
    fn launch_mode(
        profile: Arc<PilotProfile>,
        config: HostConfig,
        control: ControlHandle,
        fixture_mode: HostFixtureMode,
    ) -> Result<Self, HostError> {
        Self::launch_mode_with_background(
            profile,
            config,
            control,
            fixture_mode,
            musebench_platform::native_background::NativeOptions::hidden(),
        )
    }
    pub fn launch_native_platform_fixture(
        profile: Arc<PilotProfile>,
        config: HostConfig,
        control: ControlHandle,
        runtime: bool,
        tray: bool,
        shortcut: bool,
    ) -> Result<Self, HostError> {
        Self::launch_mode_with_background(
            profile,
            config,
            control,
            if runtime {
                HostFixtureMode::NativeControlRuntime
            } else {
                HostFixtureMode::NativeControl
            },
            musebench_platform::native_background::NativeOptions::interactive_fixture(
                tray, shortcut,
            ),
        )
    }
    fn launch_mode_with_background(
        profile: Arc<PilotProfile>,
        config: HostConfig,
        control: ControlHandle,
        fixture_mode: HostFixtureMode,
        options: musebench_platform::native_background::NativeOptions,
    ) -> Result<Self, HostError> {
        let handle = HostHandle::new(config.generation.clone())?;
        let lifecycle = handle
            .budget
            .try_reserve(LIFECYCLE_BYTES)
            .map_err(|_| HostError::Rejected)?;
        if control.lifecycle_snapshot()["windowGeneration"] != config.generation {
            return Err(HostError::Rejected);
        }
        let platform = if matches!(
            fixture_mode,
            HostFixtureMode::NativeControl
                | HostFixtureMode::NativeControlRuntime
                | HostFixtureMode::Continuation(_)
        ) {
            let scopes = handle
                .shared
                .lock()
                .map_err(|_| HostError::UnknownOutcome)?
                .platform_scopes
                .clone();
            Some(
                crate::platform_host::NativePlatformHost::start(
                    profile.clone(),
                    config.generation.clone(),
                    handle.budget.clone(),
                    options,
                    scopes,
                )
                .map_err(|_| HostError::Rejected)?,
            )
        } else {
            None
        };
        let launch = HostLaunch {
            node_exe: config.node,
            helper_exe: config.directory.join("native/bin/MuseBenchJob.exe"),
            working_dir: config.directory.clone(),
            host_script: config.directory.join("src/compat/rust-host.mjs"),
            generation: config.generation.clone(),
            timeout: None,
        };
        // The protocol hello can precede Windows ACL provisioning. In tests,
        // let the actor pump while the fixture publishes its HTTP descriptor
        // before starting request and shutdown deadlines.
        #[cfg(test)]
        let listener = matches!(&fixture_mode,
            HostFixtureMode::NativeControl | HostFixtureMode::NativeControlRuntime)
            .then(|| profile.data_dir.join("native-control/connection.json"));
        let host = match fixture_mode {
            HostFixtureMode::Code => OwnedHost::launch_protocol2_fixture(profile, launch),
            HostFixtureMode::FinancePreparation => {
                OwnedHost::launch_protocol2_finance_preparation_fixture(profile, launch)
            }
            HostFixtureMode::NativeControl => {
                OwnedHost::launch_protocol2_control_fixture(profile, launch)
            }
            HostFixtureMode::NativeControlRuntime => {
                OwnedHost::launch_protocol2_control_runtime_fixture(profile, launch)
            }
            HostFixtureMode::Continuation(binding) => {
                OwnedHost::launch_protocol2_continuation_fixture(profile, launch, &binding)
            }
        }
        .map_err(|_| HostError::Rejected)?;
        let mut actor = Actor::new(
            Box::new(host),
            handle.clone(),
            control,
            lifecycle,
            config.generation,
        )?;
        actor.platform = platform;
        let worker = thread::spawn(move || actor.run());
        #[cfg(test)]
        if let Some(descriptor) = listener {
            // The original listener performs two bounded 30s ACL operations.
            let deadline = Instant::now() + Duration::from_secs(65);
            while !descriptor.is_file() && !worker.is_finished() && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(25));
            }
            if !descriptor.is_file() {
                handle.stop_admission();
                let _ = worker.join();
                eprintln!("Native control fixture did not publish its listener");
                return Err(HostError::Rejected);
            }
        }
        Ok(Self {
            handle,
            worker: Some(worker),
            cleanup: Cleanup::default(),
            adopted: None,
        })
    }
    /// Snapshot the same retained V3 child while the actor still owns its pipe.
    #[cfg(windows)]
    pub(crate) fn preparation_v3_child_identity(&self) -> Result<(u32,u64), HostError> {
        let held = self.adopted.as_ref().ok_or(HostError::Rejected)?
            .try_lock().map_err(|error| match error {
                std::sync::TryLockError::WouldBlock => HostError::Rejected,
                std::sync::TryLockError::Poisoned(_) => HostError::UnknownOutcome,
            })?;
        held.as_ref().ok_or(HostError::UnknownOutcome)?
            .preparation_v3_retained_child_identity().map_err(|_| HostError::UnknownOutcome)
    }
    /// Join only after the UI exits, or from a non-UI owner worker.
    /// Observe the original actor join without blocking. A missing or bad
    /// actual cleanup receipt never becomes a successful join result.
    pub(crate) fn try_join_final(&mut self) -> Result<Option<Cleanup>, &'static str> {
        if self
            .worker
            .as_ref()
            .is_some_and(|worker| !worker.is_finished())
        {
            return Ok(None);
        }
        if let Some(worker) = self.worker.take() {
            self.cleanup = match worker.join() {
                Ok(cleanup) => cleanup,
                Err(_) => Cleanup {
                    error: Some("Host actor join failed; ownership remains unconfirmed.".into()),
                    ..Cleanup::default()
                },
            };
        }
        if !self.cleanup.fully_confirmed() {
            return Err("host cleanup unconfirmed");
        }
        let Some(actual) = self.handle.final_cleanup() else {
            return Ok(None);
        };
        if !actual.fully_confirmed()
            || actual.persistence_drained != self.cleanup.persistence_drained
            || actual.confirmed != self.cleanup.confirmed
            || actual.normal_exit != self.cleanup.normal_exit
            || actual.error != self.cleanup.error
        {
            return Err("host cleanup unconfirmed");
        }
        Ok(Some(self.cleanup.clone()))
    }
    #[cfg(test)]
    pub(crate) fn try_join_final_fixture(&mut self) -> Result<Option<Cleanup>, &'static str> {
        self.try_join_final()
    }
    pub fn shutdown(&mut self) -> Cleanup {
        if self.worker.is_some() {
            if let Err(error) = self.editor_preflight() {
                // Do not take/join the actor, close admission, abort the job or
                // remove ownership when a normal close was refused. The owner
                // must remain alive so current editors can resolve retained work.
                self.cleanup = Cleanup {
                    error: Some(format!(
                        "Host shutdown refused before admission closed: {error}. Keep the owner alive; editor drafts remain owned."
                    )),
                    ..Cleanup::default()
                };
                return self.cleanup.clone();
            }
        }
        self.handle.stop_admission();
        if let Some(worker) = self.worker.take() {
            self.cleanup = worker.join().unwrap_or_else(|_| Cleanup {
                error: Some("Host actor failed; ownership remains unconfirmed.".into()),
                ..Cleanup::default()
            });
        }
        self.cleanup.clone()
    }
    /// Off-UI unknown-operation teardown. Join the actor's fenced job abort;
    /// this can never turn an uncertain source operation into normal cleanup.
    pub fn abort_unknown(&mut self) -> Cleanup {
        if let Ok(mut state) = self.handle.shared.lock() {
            state.forced_drop = true;
        }
        self.handle.stop_admission();
        let join_result = self.worker.take().map(|worker| worker.join());
        self.cleanup = Cleanup {
            error: Some(match join_result {
                Some(Err(_)) => "Unknown source operation; host actor join failed and profile remains fenced.",
                Some(Ok(_)) => "Unknown source operation; host actor joined and profile remains fenced.",
                None => "Unknown source operation; host actor join unavailable and profile remains fenced.",
            }.into()),
            ..Cleanup::default()
        };
        self.cleanup.clone()
    }
    fn editor_preflight(&self) -> Result<(), HostError> {
        let deadline = Instant::now()
            + EDITOR_FLUSH_AWAIT_TIMEOUT
            + OPERATION_TIMEOUT
            + Duration::from_secs(2);
        loop {
            match self.handle.begin_editor_preflight() {
                Ok(()) => break,
                Err(HostError::Rejected) if Instant::now() < deadline => {
                    thread::sleep(Duration::from_millis(5))
                }
                Err(error) => return Err(error),
            }
        }
        loop {
            if let Some(result) = self.handle.poll_editor_preflight() {
                return result;
            }
            if Instant::now() >= deadline {
                // Publish the fence independently of Shared. An actor holding
                // that lock cannot delay this deadline or authorize a retry.
                self.handle.preflight_timed_out.store(true, Ordering::Release);
                return Err(HostError::UnknownOutcome);
            }
            thread::sleep(Duration::from_millis(5));
        }
    }
}
impl Drop for HostOwner {
    fn drop(&mut self) {
        if !self.cleanup.fully_confirmed() {
            if let Some(owner) = self.adopted.take() {
                std::mem::forget(owner);
            }
        }
        if self.worker.is_some() {
            // Final destruction is forced, not a retry of refused normal close.
            // It cannot preserve Node memory and never authorizes clean profile
            // replacement. Callers must retain this owner after refusal.
            if let Ok(mut state) = self.handle.shared.lock() {
                state.forced_drop = true;
            }
            self.handle.stop_admission();
        }
    }
}

trait Pipe: Send {
    fn write(&mut self, frame: &[u8]) -> Result<(), HostError>;
    fn read(&mut self, timeout: Duration) -> Result<Option<Vec<u8>>, HostError>;
    fn confirm_normal_exit(&mut self) -> Result<(), HostError>;
    fn abort_fenced(&mut self);
}
// The actor borrows the same whole owner for each operation. An unwind never
// extracts or drops it; HostOwner quarantines this slot after unknown cleanup.
struct RetainedOwnedPipe(Arc<Mutex<Option<OwnedHost>>>);
impl Pipe for RetainedOwnedPipe {
    fn write(&mut self, frame: &[u8]) -> Result<(), HostError> {
        let mut held = self.0.lock().map_err(|_| HostError::UnknownOutcome)?;
        Pipe::write(held.as_mut().ok_or(HostError::UnknownOutcome)?, frame)
    }
    fn read(&mut self, timeout: Duration) -> Result<Option<Vec<u8>>, HostError> {
        let mut held = self.0.lock().map_err(|_| HostError::UnknownOutcome)?;
        Pipe::read(held.as_mut().ok_or(HostError::UnknownOutcome)?, timeout)
    }
    fn confirm_normal_exit(&mut self) -> Result<(), HostError> {
        let mut held = self.0.lock().map_err(|_| HostError::UnknownOutcome)?;
        Pipe::confirm_normal_exit(held.as_mut().ok_or(HostError::UnknownOutcome)?)
    }
    fn abort_fenced(&mut self) {
        if let Ok(mut held) = self.0.lock() {
            if let Some(host) = held.as_mut() {
                Pipe::abort_fenced(host);
            }
        }
    }
}
impl Pipe for OwnedHost {
    fn write(&mut self, frame: &[u8]) -> Result<(), HostError> {
        self.write_frame(frame).map_err(|_| HostError::Disconnected)
    }
    fn read(&mut self, timeout: Duration) -> Result<Option<Vec<u8>>, HostError> {
        self.read_stdout(timeout)
            .map_err(|_| HostError::Disconnected)
    }
    fn confirm_normal_exit(&mut self) -> Result<(), HostError> {
        let receipt = self
            .confirm_normal_exit(OPERATION_TIMEOUT)
            .map_err(|error| {
                #[cfg(test)]
                eprintln!(
                    "Owned normal-exit refusal: original error: {error:?}; diagnostic: {:?}",
                    self.cleanup_failure_diagnostic()
                );
                #[cfg(not(test))]
                let _ = error;
                HostError::UnknownOutcome
            })?;
        if receipt.reason != "rootExit"
            || receipt.root_exit != Some(0)
            || receipt.helper_exit != 0
            || receipt.active_processes != 0
        {
            #[cfg(test)]
            eprintln!(
                "Owned normal-exit adapter receipt guard refused: root exit: {:?}; helper exit: {}; active processes: {}",
                receipt.root_exit, receipt.helper_exit, receipt.active_processes
            );
            return Err(HostError::UnknownOutcome);
        }
        Ok(())
    }
    fn abort_fenced(&mut self) {
        let _ = self.stop_fenced();
    }
}
struct WorkPending {
    endpoint: Arc<WorkServiceEndpoint>,
    ticket: WorkTicket,
    method: String,
    deadline: Instant,
}
struct FilePending {
    endpoint: Arc<NativeFileEndpoint>,
    ticket: FileTicket,
    method: String,
    deadline: Instant,
}
struct FinancePending {
    endpoint: Arc<FinanceServiceEndpoint>,
    ticket: FinanceTicket,
    method: String,
    params: Value,
    response_kind: &'static str,
    owner: String,
    deadline: Instant,
}
struct EditorPending {
    endpoint: Arc<EditorServiceEndpoint>,
    ticket: EditorTicket,
    method: String,
    deadline: Instant,
}
struct SettingsPending {
    original: Value,
    endpoint: Arc<SettingsServiceEndpoint>,
    ticket: SettingsTicket,
    method: String,
    deadline: Instant,
}
struct SchedulesPending {
    endpoint: Arc<SchedulesServiceEndpoint>,
    ticket: SchedulesTicket,
    method: String,
    deadline: Instant,
}
struct RetainedPending {
    endpoint: Arc<RetainedServicesEndpoint>,
    ticket: RetainedTicket,
    method: String,
    deadline: Instant,
    expired: bool,
}
struct EditorPreflight {
    id: String,
    deadline: Instant,
    expired: bool,
}
enum ReverseOperation {
    Call(SemanticRequest),
    ReadChunk(CaptureChunkRequest),
    Release(CaptureOwner),
}
struct Reverse {
    id: String,
    method: &'static str,
    pending: PendingCall,
    reservation: Reservation,
    replied: bool,
}
#[path = "host_history_fixture.rs"]
mod host_history_fixture;
struct Actor {
    last_window_state: Option<(bool, bool)>,
    platform: Option<crate::platform_host::NativePlatformHost>,
    pipe: Box<dyn Pipe>,
    handle: HostHandle,
    control: ControlHandle,
    generation: String,
    decoder: FrameDecoder,
    h3_fixture: Option<host_history_fixture::FixtureLane>,
    measurement_history: Option<MeasurementHistoryAdmission>,
    #[cfg(test)]
    h3_lifecycle_serialization_budget: Option<usize>,
    lifecycle: CodeSession,
    lifecycle_reservation: Reservation,
    code_pending: BTreeMap<String, Instant>,
    work_pending: BTreeMap<String, WorkPending>,
    finance_pending: BTreeMap<String, FinancePending>,
    file_pending: BTreeMap<String, FilePending>,
    editor_pending: BTreeMap<String, EditorPending>,
    settings_pending: BTreeMap<String, SettingsPending>,
    schedules_pending: BTreeMap<String, SchedulesPending>,
    retained_pending: BTreeMap<String, RetainedPending>,
    editor_owners: BTreeMap<String, String>,
    editor_views: BTreeMap<String, String>,
    editor_preflight: Option<EditorPreflight>,
    preflight_sequence: u64,
    last_finance_revision: Revision,
    reverse: Vec<Reverse>,
    reverse_seen: BTreeSet<String>,
    last_state: Option<Value>,
    last_work_revision: Revision,
    negotiated: bool,
    terminal_received: bool,
    #[cfg(test)]
    cleanup_stage: &'static str,
    #[cfg(test)]
    after_stop_snapshot: Option<Box<dyn FnOnce() + Send>>,
}
impl Actor {
    fn new(
        pipe: Box<dyn Pipe>,
        handle: HostHandle,
        control: ControlHandle,
        lifecycle_reservation: Reservation,
        generation: String,
    ) -> Result<Self, HostError> {
        let session = CodeSession::new(generation.clone())?;
        Ok(Self::new_with_session(
            pipe,
            handle,
            control,
            lifecycle_reservation,
            generation,
            session,
        ))
    }
    fn new_with_session(
        pipe: Box<dyn Pipe>,
        handle: HostHandle,
        control: ControlHandle,
        lifecycle_reservation: Reservation,
        generation: String,
        lifecycle: CodeSession,
    ) -> Self {
        Self {
            last_window_state: None,
            platform: None,
            pipe,
            handle,
            control,
            lifecycle,
            generation,
            decoder: FrameDecoder::default(),
            h3_fixture: None,
            measurement_history: None,
            #[cfg(test)]
            h3_lifecycle_serialization_budget: None,
            lifecycle_reservation,
            code_pending: BTreeMap::new(),
            work_pending: BTreeMap::new(),
            finance_pending: BTreeMap::new(),
            file_pending: BTreeMap::new(),
            editor_pending: BTreeMap::new(),
            settings_pending: BTreeMap::new(),
            schedules_pending: BTreeMap::new(),
            retained_pending: BTreeMap::new(),
            editor_owners: BTreeMap::new(),
            editor_views: BTreeMap::new(),
            editor_preflight: None,
            preflight_sequence: 0,
            last_finance_revision: Revision(0),
            reverse: vec![],
            reverse_seen: BTreeSet::new(),
            last_state: None,
            last_work_revision: Revision(0),
            negotiated: false,
            terminal_received: false,
            #[cfg(test)]
            cleanup_stage: "created",
            #[cfg(test)]
            after_stop_snapshot: None,
        }
    }
    fn send(&mut self, value: &impl serde::Serialize) -> Result<(), HostError> {
        self.pipe.write(&encode_frame(value)?)
    }
    fn lifecycle_request(&mut self, id: &str, operation: CodeOperation) -> Result<(), HostError> {
        let request = CodeRequest::new(self.generation.clone(), id.into(), operation)
            .map_err(|_| HostError::Rejected)?;
        self.lifecycle_reservation
            .resize(LIFECYCLE_BYTES.max(encode_frame(&request)?.len()))
            .map_err(|_| HostError::Rejected)?;
        self.lifecycle.enqueue(request.clone())?;
        self.lifecycle.mark_dispatched(id)?;
        self.send(&request)
    }
    fn pump(&mut self) -> Result<(), HostError> {
        let measurement = self.measurement_history.is_some();
        let phase = if self.negotiated { "running" } else { "hello" };
        let report = |stage: &'static str, error: HostError| { if measurement { eprintln!("measurement-host: phase={phase} stage={stage} code={}", error.code()); } error };
        self.poll_platform().map_err(|error| report("hello-platform", error))?;
        // Keep private native replies flowing during lifecycle drain as well.
        let personal = self
            .handle
            .shared
            .lock()
            .map_err(|_| HostError::UnknownOutcome)?
            .personal
            .clone();
        if let Some(endpoint) = personal {
            endpoint
                .check_deadlines()
                .map_err(|_| HostError::UnknownOutcome)?;
            for _ in 0..32 {
                let Some(frame) = endpoint.try_recv() else {
                    break;
                };
                self.send(&frame.value)?;
                // Reverse/event reservation lives through the actual pipe write.
            }
        }
        self.poll_reverse().map_err(|error| report("hello-reverse", error))?;
        self.h3_measurement_drive().map_err(|error| report("hello-history-drive", error))?;
        self.h3_fixture_before_read().map_err(|error| report("hello-history-before-read", error))?;
        let read = self.pipe.read(Duration::from_millis(5));
        if read.is_err() {
            self.h3_fixture_transport_failure();
        }
        if let Some(bytes) = read.map_err(|error| report("hello-transport-read", error))? {
            let bytes = Zeroizing::new(bytes);
            if self.h3_fixture.is_some() {
                self.h3_fixture_read(&bytes).map_err(|error| report("hello-history-read", error))?;
            } else {
                for value in self.decoder.push(&bytes).map_err(|error| report("hello-frame-decode", error))? {
                    self.accept(value).map_err(|error| report("hello-frame-admission", error))?;
                }
            }
        }
        for pending in self.retained_pending.values_mut() {
            if !pending.expired && Instant::now() >= pending.deadline {
                pending.expired = true;
                pending.endpoint.timeout(&pending.ticket);
            }
        }
        if self
            .code_pending
            .values()
            .any(|deadline| Instant::now() >= *deadline)
            || self
                .work_pending
                .values()
                .any(|p| Instant::now() >= p.deadline)
            || self
                .finance_pending
                .values()
                .any(|p| Instant::now() >= p.deadline)
            || self
                .file_pending
                .values()
                .any(|p| Instant::now() >= p.deadline)
            || self
                .editor_pending
                .values()
                .any(|p| Instant::now() >= p.deadline)
            || self
                .settings_pending
                .values()
                .any(|p| Instant::now() >= p.deadline)
            || self
                .schedules_pending
                .values()
                .any(|p| Instant::now() >= p.deadline)
        {
            if measurement {
                let domain = if self.code_pending.values().any(|at| Instant::now() >= *at) { "code" }
                    else if self.work_pending.values().any(|p| Instant::now() >= p.deadline) { "work" }
                    else if self.finance_pending.values().any(|p| Instant::now() >= p.deadline) { "finance" }
                    else if self.file_pending.values().any(|p| Instant::now() >= p.deadline) { "file" }
                    else if self.editor_pending.values().any(|p| Instant::now() >= p.deadline) { "editor" }
                    else if self.settings_pending.values().any(|p| Instant::now() >= p.deadline) { "settings" }
                    else { "schedules" };
                eprintln!("measurement-host: phase={phase} stage=request-deadline domain={domain}");
            }
            return Err(HostError::Disconnected);
        }
        Ok(())
    }
    fn poll_platform(&mut self) -> Result<(), HostError> {
        let (acknowledgments, window_state, stopping) = {
            let mut shared = self
                .handle
                .shared
                .lock()
                .map_err(|_| HostError::UnknownOutcome)?;
            (
                std::mem::take(&mut shared.background_acks),
                shared.window_state,
                shared.stop,
            )
        };
        if !stopping && window_state != self.last_window_state {
            if let (Some((visible, focused)), Some(platform)) =
                (window_state, self.platform.as_ref())
            {
                if let Some(frame) = platform
                    .window_state_frame(visible, focused)
                    .map_err(|_| HostError::UnknownOutcome)?
                {
                    self.send(&frame.value)?;
                    self.last_window_state = window_state;
                }
            }
        }
        for (id, handled) in acknowledgments {
            self.platform
                .as_mut()
                .ok_or(HostError::Rejected)?
                .acknowledge_window(&id, handled)
                .map_err(|_| HostError::UnknownOutcome)?;
        }
        for _ in 0..64 {
            let Some(output) = self.platform.as_mut().and_then(|p| p.poll()) else {
                break;
            };
            match output {
                crate::platform_host::Output::BackgroundState(enabled) => {
                    self.handle
                        .shared
                        .lock()
                        .map_err(|_| HostError::UnknownOutcome)?
                        .background_enabled = enabled;
                }
                crate::platform_host::Output::Frame(frame) => {
                    // The completion still owns its global reservation during
                    // the actual inherited-pipe write, including close drains.
                    if frame.value["requestId"] != "platform-owner-close" {
                        self.send(&frame.value)?;
                    }
                    if let Some(id) = frame.value["requestId"].as_str() {
                        if let Some(platform) = &mut self.platform {
                            platform.delivered(id);
                        }
                    }
                }
                crate::platform_host::Output::Window(action) => {
                    let mut state = self
                        .handle
                        .shared
                        .lock()
                        .map_err(|_| HostError::UnknownOutcome)?;
                    if state.stop || state.closed {
                        drop(state);
                        self.platform
                            .as_mut()
                            .ok_or(HostError::UnknownOutcome)?
                            .acknowledge_window(&action.id, false)
                            .map_err(|_| HostError::UnknownOutcome)?;
                        continue;
                    }
                    if state.background_actions.len() >= 32 {
                        return Err(HostError::UnknownOutcome);
                    }
                    if let crate::platform_host::WindowCommand::BackgroundState(enabled) =
                        action.command
                    {
                        state.background_enabled = enabled;
                    }
                    state.background_actions.push_back(action);
                }
            }
        }
        Ok(())
    }
    fn run(mut self) -> Cleanup {
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.run_inner()))
            .unwrap_or(Err(HostError::UnknownOutcome));
        #[cfg(test)]
        if let Err(error) = &result {
            eprintln!(
                "Host actor failure stage: {}; original error: {error:?}",
                self.cleanup_stage
            );
        }
        if let Err(error) = &result {
            if self.measurement_history.is_some() { eprintln!("measurement-host: stage=actor-failed code={}", error.code()); }
        }
        if let Ok(mut state) = self.handle.shared.lock() { state.measurement_history = None; state.measurement_history_anchor = None; state.measurement_history_causal = None; }
        self.handle.finish();
        self.control.shutdown();
        if result.is_err() {
            self.pipe.abort_fenced();
            // Cancellation cannot release capacity while a UI-owned guard lives.
            let deadline = Instant::now() + OPERATION_TIMEOUT;
            while !self.reverse.is_empty() && Instant::now() < deadline {
                self.reverse
                    .retain_mut(|entry| !entry.pending.poll().settled);
                if !self.reverse.is_empty() {
                    thread::sleep(Duration::from_millis(5));
                }
            }
            if !self.reverse.is_empty() {
                std::mem::forget(std::mem::take(&mut self.reverse));
            }
        }
        let cleanup = match result {
            Ok(()) => Cleanup {
                persistence_drained: true,
                confirmed: true,
                normal_exit: true,
                error: None,
            },
            Err(error) => Cleanup {
                error: Some(format!(
                    "Host cleanup not normal: {error}. No operations were replayed."
                )),
                ..Cleanup::default()
            },
        };
        if let Ok(mut state) = self.handle.shared.lock() {
            state.final_cleanup = Some(cleanup.clone());
        }
        cleanup
    }
    fn admission_stopping(&mut self) -> Result<bool, HostError> {
        let stopping = {
            // Match stop_admission's Shared -> budget lock order. The actor
            // cannot pair an old stop flag with a newer normal budget closure.
            let state = self.handle.shared.lock().map_err(|_| HostError::Rejected)?;
            if state.forced_drop {
                return Err(HostError::UnknownOutcome);
            }
            if self.handle.budget.is_closed() && !state.stop {
                return Err(HostError::UnknownOutcome);
            }
            state.stop
        };
        #[cfg(test)]
        if let Some(after_snapshot) = self.after_stop_snapshot.take() {
            after_snapshot();
        }
        Ok(stopping)
    }
    fn run_inner(&mut self) -> Result<(), HostError> {
        #[cfg(test)]
        {
            self.cleanup_stage = "hello";
        }
        let measurement_hello = self.measurement_history.is_some();
        if measurement_hello { eprintln!("measurement-host: stage=hello-request"); }
        self.lifecycle_request(
            "lifecycle-hello",
            CodeOperation::Hello(HelloParams {
                capabilities: vec![HelloParamsCapabilitiesItem::CodeFixtureV1],
            }),
        ).map_err(|error| { if measurement_hello { eprintln!("measurement-host: stage=hello-request-failed code={}", error.code()); } error })?;
        let deadline = Instant::now() + OPERATION_TIMEOUT;
        loop {
            self.pump().map_err(|error| { if measurement_hello { eprintln!("measurement-host: stage=hello-pump-failed code={}", error.code()); } error })?;
            if let Some(response) = self.lifecycle.take_response("lifecycle-hello") {
                let response = response.map_err(|error| { if measurement_hello { eprintln!("measurement-host: stage=hello-response-failed code={}", error.code()); } error })?;
                match response.result {
                    Some(CodeResult::Hello(CodeData::Inline(hello)))
                        if hello.protocol == 2
                            && hello.generation == self.generation
                            && hello.capabilities.fixture
                            && !hello.capabilities.real_providers =>
                    {
                        break;
                    }
                    _ => { if measurement_hello { eprintln!("measurement-host: stage=hello-schema-rejected"); } return Err(HostError::Rejected); }
                }
            }
            if Instant::now() >= deadline {
                if measurement_hello { eprintln!("measurement-host: stage=hello-deadline"); }
                return Err(HostError::Disconnected);
            }
        }
        if let Some(admission) = self.measurement_history.clone() {
            eprintln!("measurement-host: stage=hello-complete");
            self.h3_begin_measurement_bind(&admission).map_err(|error| { eprintln!("measurement-host: stage=bind-failed code={}", error.code()); error })?;
            eprintln!("measurement-host: stage=bind-enqueued");
        }
        {
            let mut state = self.handle.shared.lock().map_err(|_| HostError::Rejected)?;
            state.ready = !state.stop;
            if state.ready {
                self.handle
                    .published
                    .fetch_or(HOST_READY, Ordering::Release);
            }
        }
        if self.measurement_history.is_some() { eprintln!("measurement-host: stage=ready"); }
        #[cfg(test)]
        {
            self.cleanup_stage = "running";
        }
        let mut stop_deadline = None;
        loop {
            let stopping = self.admission_stopping()?;
            if stopping {
                #[cfg(test)]
                {
                    self.cleanup_stage = "admitted-drain";
                }
                let deadline = *stop_deadline.get_or_insert_with(|| {
                    self.editor_pending
                        .values()
                        .map(|p| p.deadline)
                        .max()
                        .unwrap_or_else(Instant::now)
                        .max(Instant::now() + OPERATION_TIMEOUT)
                });
                if self.code_pending.is_empty()
                    && self.work_pending.is_empty()
                    && self.finance_pending.is_empty()
                    && self.file_pending.is_empty()
                    && self.editor_pending.is_empty()
                    && self.settings_pending.is_empty()
                    && self.schedules_pending.is_empty()
                    && self.retained_pending.is_empty()
                    && self.reverse.is_empty()
                {
                    break;
                }
                if Instant::now() >= deadline {
                    return Err(HostError::UnknownOutcome);
                }
            } else {
                self.dispatch().map_err(|error| { if self.measurement_history.is_some() { eprintln!("measurement-host: stage=dispatch-failed code={}", error.code()); } error })?;
                self.drive_editor_preflight()?;
                let snapshot = self.control.lifecycle_snapshot();
                if self.last_state.as_ref() != Some(&snapshot) {
                    let frame = json!({"protocol":2,"generation":self.generation,"kind":"semantic.state","state":snapshot});
                    self.lifecycle_reservation
                        .resize(LIFECYCLE_BYTES.max(encode_frame(&frame)?.len()))
                        .map_err(|_| HostError::Rejected)?;
                    self.send(&frame).map_err(|error| { if self.measurement_history.is_some() { eprintln!("measurement-host: stage=state-send-failed code={}", error.code()); } error })?;
                    self.last_state = Some(snapshot);
                }
            }
            self.pump()?;
        }
        #[cfg(test)]
        {
            self.cleanup_stage = "source-drain-validation";
        }
        if self
            .handle
            .shared
            .lock()
            .map_err(|_| HostError::UnknownOutcome)?
            .schedules
            .iter()
            .any(|endpoint| endpoint.has_unknown())
        {
            return Err(HostError::UnknownOutcome);
        }
        self.h3_close_measurement()?;
        #[cfg(test)]
        {
            self.cleanup_stage = "source-shutdown-request";
        }
        self.lifecycle_request(
            "lifecycle-shutdown",
            CodeOperation::Shutdown(ShutdownParams {
                reason: Some("native-owner-stop".into()),
            }),
        )?;
        #[cfg(test)]
        {
            self.cleanup_stage = "source-shutdown-response";
        }
        let deadline = Instant::now() + OPERATION_TIMEOUT;
        loop {
            self.pump()?;
            if let Some(response) = self.lifecycle.take_response("lifecycle-shutdown") {
                match response?.result {
                    Some(CodeResult::Shutdown(CodeData::Inline(receipt)))
                        if receipt.persistence_drained
                            && receipt.termination == "owner-must-confirm" =>
                    {
                        break;
                    }
                    _ => return Err(HostError::UnknownOutcome),
                }
            }
            if Instant::now() >= deadline {
                return Err(HostError::UnknownOutcome);
            }
        }
        // No frame after the terminal receipt is permitted, including a partial one.
        // Continue consuming the inherited pipe until its actual end before asking
        // the platform owner to verify process cleanup.
        #[cfg(test)]
        {
            self.cleanup_stage = "terminal-pipe-eof";
        }
        let deadline = Instant::now() + OPERATION_TIMEOUT;
        loop {
            match self.pipe.read(Duration::from_millis(5)) {
                Ok(Some(bytes)) => {
                    let bytes = Zeroizing::new(bytes);
                    if !self.decoder.push(&bytes)?.is_empty() {
                        return Err(HostError::Rejected);
                    }
                }
                Ok(None) if Instant::now() < deadline => {}
                Ok(None) => return Err(HostError::UnknownOutcome),
                Err(_) => break,
            }
        }
        self.decoder.finish()?;
        #[cfg(test)]
        {
            self.cleanup_stage = "owned-normal-exit";
        }
        self.pipe.confirm_normal_exit()?;
        #[cfg(test)]
        {
            self.cleanup_stage = "native-platform-close";
        }
        if let Some(platform) = &mut self.platform {
            platform
                .begin_close()
                .map_err(|_| HostError::UnknownOutcome)?;
        }
        let deadline = Instant::now() + OPERATION_TIMEOUT;
        loop {
            self.poll_platform()?;
            if let Some(receipt) = self.platform.as_mut().and_then(|p| p.poll_close()) {
                if receipt.persisted
                    && !receipt.dirty
                    && !receipt.busy
                    && receipt.confirmed
                    && !receipt.unknown
                {
                    break;
                } else {
                    return Err(HostError::UnknownOutcome);
                }
            }
            if self.platform.is_none() {
                break;
            }
            if Instant::now() >= deadline {
                return Err(HostError::UnknownOutcome);
            }
            thread::sleep(Duration::from_millis(2));
        }
        #[cfg(test)]
        {
            self.cleanup_stage = "complete";
        }
        Ok(())
    }
    fn dispatch(&mut self) -> Result<(), HostError> {
        // At most one Code and one command per Work consumer per turn; pipe reads remain responsive.
        let (request, endpoints, finances, editors, schedules, settings, retained, files) = {
            let mut state = self.handle.shared.lock().map_err(|_| HostError::Rejected)?;
            if state.stop {
                return Ok(());
            }
            // Retirement inspection and final Arc/endpoint destruction belong
            // to the existing actor. UI channel constructors never inspect or
            // drop a retained endpoint while holding the admission guard.
            state.work.retain(|endpoint| !endpoint.is_retired());
            state.finance.retain(|endpoint| !endpoint.is_retired());
            state.files.retain(|endpoint| !endpoint.is_retired());
            state.editor.retain(|endpoint| !endpoint.is_retired());
            state.settings.retain(|endpoint| !endpoint.is_retired());
            state.schedules.retain(|endpoint| !endpoint.is_retired());
            state.retained.retain(|endpoint| !endpoint.is_retired());
            let request = state.queue.pop_front();
            if let Some(request) = &request {
                state.code.mark_dispatched(&request.request_id)?;
            }
            (
                request,
                state.work.clone(),
                state.finance.clone(),
                state.editor.clone(),
                state.schedules.clone(),
                state.settings.clone(),
                state.retained.clone(),
                state.files.clone(),
            )
        };
        if let Some(request) = request {
            self.code_pending.insert(
                request.request_id.clone(),
                Instant::now() + OPERATION_TIMEOUT,
            );
            self.send(&request)?;
        }
        for endpoint in endpoints {
            let command = {
                let state = self.handle.shared.lock().map_err(|_| HostError::Rejected)?;
                if state.stop {
                    return Ok(());
                }
                endpoint.try_recv()
            };
            if let Some(command) = command {
                let value =
                    work_service::envelope(&command.ticket, &command.wire_id, &command.request);
                let method = value["method"]
                    .as_str()
                    .ok_or(HostError::Rejected)?
                    .to_owned();
                if self
                    .work_pending
                    .insert(
                        command.wire_id,
                        WorkPending {
                            endpoint,
                            ticket: command.ticket,
                            method,
                            deadline: Instant::now() + OPERATION_TIMEOUT,
                        },
                    )
                    .is_some()
                {
                    return Err(HostError::Rejected);
                }
                self.send(&value)?;
            }
        }
        for endpoint in files {
            let command = {
                let state = self.handle.shared.lock().map_err(|_| HostError::Rejected)?;
                if state.stop {
                    return Ok(());
                }
                endpoint.try_recv()
            };
            if let Some(command) = command {
                let value = command.envelope;
                if self
                    .file_pending
                    .insert(
                        command.wire_id,
                        FilePending {
                            endpoint,
                            ticket: command.ticket,
                            method: command.method,
                            deadline: Instant::now() + native_file_service::FILE_TIMEOUT,
                        },
                    )
                    .is_some()
                {
                    return Err(HostError::Rejected);
                }
                self.send(&value)?;
            }
        }
        for endpoint in finances {
            let command = {
                let state = self.handle.shared.lock().map_err(|_| HostError::Rejected)?;
                if state.stop {
                    return Ok(());
                }
                endpoint.try_recv()
            };
            if let Some(command) = command {
                // Fixed V3 preparation allows the original 55s source budget plus
                // bounded transport slack. All other Finance operations retain 8s.
                let operation_timeout = if matches!(&command.operation,
                    finance_service::FinanceOperation::Native(finance_service::FinanceUiIntent::PrepareFixtureV3 { .. })) {
                    Duration::from_secs(60)
                } else { OPERATION_TIMEOUT };
                let value = finance_service::envelope(
                    &command.ticket,
                    &command.wire_id,
                    &command.operation,
                );
                let method = value["method"]
                    .as_str()
                    .ok_or(HostError::Rejected)?
                    .to_owned();
                let response_kind = if value["kind"] == "finance.native.request" {
                    "finance.native.response"
                } else {
                    "domain.response"
                };
                let owner = format!(
                    "native-finance-{}",
                    command
                        .wire_id
                        .split('-')
                        .nth(1)
                        .ok_or(HostError::Rejected)?
                );
                if self
                    .finance_pending
                    .insert(
                        command.wire_id,
                        FinancePending {
                            endpoint,
                            ticket: command.ticket,
                            method,
                            params: value["params"].clone(),
                            response_kind,
                            owner,
                            deadline: Instant::now() + operation_timeout,
                        },
                    )
                    .is_some()
                {
                    return Err(HostError::Rejected);
                }
                self.send(&value)?;
            }
        }
        for endpoint in editors {
            let command = {
                let state = self.handle.shared.lock().map_err(|_| HostError::Rejected)?;
                if state.stop {
                    return Ok(());
                }
                endpoint.try_recv()
            };
            if let Some(command) = command {
                let value = editor_service::envelope(&command);
                if !self.admit_editor_owner(&value) {
                    endpoint
                        .complete_framed(command.ticket, Err(EditorServiceError::Denied), None)
                        .map_err(|_| HostError::UnknownOutcome)?;
                    continue;
                }
                let method = command.operation.method().to_owned();
                let timeout = if matches!(
                    command.operation,
                    editor_service::EditorOperation::FlushAwait { .. }
                ) {
                    EDITOR_FLUSH_AWAIT_TIMEOUT
                } else {
                    OPERATION_TIMEOUT
                };
                if self
                    .editor_pending
                    .insert(
                        command.wire_id,
                        EditorPending {
                            endpoint,
                            ticket: command.ticket,
                            method,
                            deadline: Instant::now() + timeout,
                        },
                    )
                    .is_some()
                {
                    return Err(HostError::Rejected);
                }
                self.send(&value)?;
            }
        }
        for endpoint in settings {
            let command = {
                let state = self.handle.shared.lock().map_err(|_| HostError::Rejected)?;
                if state.stop {
                    return Ok(());
                }
                endpoint.try_recv()
            };
            if let Some(command) = command {
                let value = settings_service::envelope(&command);
                if self
                    .settings_pending
                    .insert(
                        command.wire_id,
                        SettingsPending {
                            original: value.clone(),
                            endpoint,
                            ticket: command.ticket,
                            method: command.method.into(),
                            deadline: Instant::now() + OPERATION_TIMEOUT,
                        },
                    )
                    .is_some()
                {
                    return Err(HostError::Rejected);
                }
                self.send(&value)?;
            }
        }
        for endpoint in schedules {
            let command = {
                let state = self.handle.shared.lock().map_err(|_| HostError::Rejected)?;
                if state.stop {
                    return Ok(());
                }
                endpoint.try_recv()
            };
            if let Some(command) = command {
                let value = schedules_service::envelope(&command);
                if self
                    .schedules_pending
                    .insert(
                        command.wire_id,
                        SchedulesPending {
                            endpoint,
                            ticket: command.ticket,
                            method: command.method.into(),
                            deadline: Instant::now() + OPERATION_TIMEOUT,
                        },
                    )
                    .is_some()
                {
                    return Err(HostError::Rejected);
                }
                self.send(&value)?;
            }
        }
        for endpoint in retained {
            let command = {
                let state = self.handle.shared.lock().map_err(|_| HostError::Rejected)?;
                if state.stop {
                    return Ok(());
                }
                endpoint.try_recv()
            };
            if let Some(command) = command {
                let value = retained_services_service::envelope(&command);
                if self
                    .retained_pending
                    .insert(
                        command.wire_id,
                        RetainedPending {
                            endpoint,
                            ticket: command.ticket,
                            method: command.method.into(),
                            deadline: Instant::now() + OPERATION_TIMEOUT,
                            expired: false,
                        },
                    )
                    .is_some()
                {
                    return Err(HostError::Rejected);
                }
                self.send(&value)?;
            }
        }
        Ok(())
    }
    fn admit_editor_owner(&mut self, value: &Value) -> bool {
        let Some(channel) = value["requestId"]
            .as_str()
            .and_then(|id| id.split('-').nth(1))
        else {
            return false;
        };
        let method = value["method"].as_str().unwrap_or("");
        if method == "shutdownState" {
            return true;
        }
        let params = &value["params"];
        let Some(view) = params["viewId"]
            .as_str()
            .or_else(|| params["source"]["viewId"].as_str())
        else {
            return false;
        };
        if method == "register" {
            if self
                .editor_owners
                .get(channel)
                .is_some_and(|owner| owner != view)
                || self
                    .editor_views
                    .get(view)
                    .is_some_and(|owner| owner != channel)
                || !self.editor_owners.contains_key(channel) && self.editor_owners.len() >= 4096
            {
                return false;
            }
            self.editor_owners.insert(channel.into(), view.into());
            self.editor_views.insert(view.into(), channel.into());
            true
        } else {
            self.editor_owners
                .get(channel)
                .is_some_and(|owner| owner == view)
        }
    }
    fn finish_editor_preflight(&mut self, result: Result<(), HostError>) -> Result<(), HostError> {
        let mut state = self
            .handle
            .shared
            .lock()
            .map_err(|_| HostError::UnknownOutcome)?;
        // A late result cannot authorize a previously timed-out close attempt.
        if self.handle.preflight_timed_out.load(Ordering::Acquire) {
            state.preflight = Some(Some(Err(HostError::UnknownOutcome)));
            return Ok(());
        }
        if matches!(state.preflight, Some(None)) {
            if result == Err(HostError::Rejected) {
                for endpoint in &state.editor {
                    endpoint.resume_admission();
                }
                for endpoint in &state.settings {
                    endpoint.resume_admission();
                }
                for endpoint in &state.schedules {
                    endpoint.resume_admission();
                }
                for endpoint in &state.retained {
                    endpoint.resume_admission();
                }
            }
            state.preflight = Some(Some(result));
        }
        Ok(())
    }
    fn drive_editor_preflight(&mut self) -> Result<(), HostError> {
        if let Some(pending) = &mut self.editor_preflight {
            if !pending.expired && Instant::now() >= pending.deadline {
                pending.expired = true;
                self.finish_editor_preflight(Err(HostError::UnknownOutcome))?;
            }
            return Ok(());
        }
        // Once preflight is pending, registration is already denied under
        // Shared. Fence the captured leaf endpoints without holding Shared.
        let endpoints = {
            let state = self.handle.shared.lock().map_err(|_| HostError::Rejected)?;
            matches!(state.preflight, Some(None)).then(|| (
                state.editor.clone(), state.settings.clone(),
                state.schedules.clone(), state.retained.clone(),
            ))
        };
        let ready = if let Some((editor, settings, schedules, retained)) = endpoints {
            for endpoint in &editor { endpoint.fence_admission(); }
            for endpoint in &settings { endpoint.fence_admission(); }
            for endpoint in &schedules { endpoint.fence_admission(); }
            for endpoint in &retained { endpoint.fence_admission(); }
            editor.iter().all(|endpoint| endpoint.is_drained())
                && settings.iter().all(|endpoint| endpoint.is_drained())
                && schedules.iter().all(|endpoint| endpoint.is_drained())
                && retained.iter().all(|endpoint| endpoint.is_drained())
                && !self.handle.preflight_timed_out.load(Ordering::Acquire)
        } else {
            false
        };
        if !ready
            || !self.editor_pending.is_empty()
            || !self.settings_pending.is_empty()
            || !self.schedules_pending.is_empty()
            || !self.retained_pending.is_empty()
        {
            return Ok(());
        }
        self.preflight_sequence = self
            .preflight_sequence
            .checked_add(1)
            .ok_or(HostError::UnknownOutcome)?;
        // u64::MAX is excluded by EditorService's namespace allocator. This is
        // an actor lifecycle operation using its existing reserved slot/frame.
        let id = format!("editor-18446744073709551615-{}", self.preflight_sequence);
        self.editor_preflight = Some(EditorPreflight {
            id: id.clone(),
            deadline: Instant::now() + OPERATION_TIMEOUT,
            expired: false,
        });
        self.send(&json!({"protocol":2,"generation":self.generation,"kind":"editor.native.request","domain":"editor","requestId":id,"method":"shutdownState","params":{}}))
    }
    fn accept_editor_preflight(&mut self, value: Value) -> Result<(), HostError> {
        let expired = self
            .editor_preflight
            .as_ref()
            .is_some_and(|p| p.expired || Instant::now() >= p.deadline);
        if expired {
            if let Some(pending) = &mut self.editor_preflight {
                pending.expired = true;
            }
            self.finish_editor_preflight(Err(HostError::UnknownOutcome))?;
            return Ok(());
        }
        let valid = exact(
            &value,
            &[
                "protocol",
                "generation",
                "kind",
                "domain",
                "requestId",
                "method",
                "result",
            ],
        )
        .is_ok()
            && value["protocol"] == 2
            && value["generation"] == self.generation
            && value["kind"] == "editor.native.response"
            && value["domain"] == "editor"
            && value["method"] == "shutdownState";
        let result = if valid {
            match value["result"]["blocked"].as_bool() {
                Some(false) => Ok(()),
                Some(true) => Err(HostError::Rejected),
                None => Err(HostError::UnknownOutcome),
            }
        } else {
            Err(HostError::UnknownOutcome)
        };
        let unknown = result == Err(HostError::UnknownOutcome);
        self.finish_editor_preflight(result)?;
        if unknown {
            if let Some(pending) = &mut self.editor_preflight {
                pending.expired = true;
            }
        } else {
            self.editor_preflight = None;
        }
        Ok(())
    }
    fn accept(&mut self, value: Value) -> Result<(), HostError> {
        if self
            .editor_preflight
            .as_ref()
            .is_some_and(|p| value["requestId"] == p.id)
        {
            return self.accept_editor_preflight(value);
        }
        if self.terminal_received
            || value["protocol"] != 2
            || value["generation"] != self.generation
        {
            return Err(HostError::Rejected);
        }
        match value["kind"].as_str() {
            Some("response") => {
                let id = value["requestId"]
                    .as_str()
                    .ok_or(HostError::Rejected)?
                    .to_owned();
                #[cfg(test)]
                if self.h3_fixture.is_some()
                    && value["requestId"]
                        .as_str()
                        .is_some_and(|id| id.starts_with("lifecycle-"))
                {
                    self.h3_lifecycle_serialization_budget = Some(self.handle.budget.snapshot().1);
                }
                let bytes = encode_frame(&value)?.len();
                // Only a generated, finite method enum is ever logged; an
                // arbitrary method string never becomes diagnostic output.
                let measurement_method = if self.measurement_history.is_some() {
                    serde_json::from_value::<CodeMethod>(value["method"].clone()).map_or("unknown", |method| method.as_str())
                } else { "not-measured" };
                #[cfg(test)]
                let rejection_shape = code_response_rejection_shape(&value);
                let response: CodeResponse = serde_json::from_value(value).map_err(|error| {
                    if self.measurement_history.is_some() {
                        // Classify only a finite set of Serde error families;
                        // never print arbitrary response values or message text.
                        let text=error.to_string();
                        let reason=if text.starts_with("missing field") { "missing-field" }
                            else if text.starts_with("unknown field") { "unknown-field" }
                            else if text.starts_with("unknown variant") { "unknown-variant" }
                            else if text.starts_with("invalid type") { "invalid-type" }
                            else if text.starts_with("invalid value") { "invalid-value" }
                            else { "other" };
                        eprintln!("measurement-code-response: stage=dto-rejected method={measurement_method} reason={reason}");
                    }
                    if self.measurement_history.is_some() && !self.negotiated && id == "lifecycle-hello" { eprintln!("measurement-host: stage=hello-dto-rejected"); }
                    #[cfg(test)]
                    eprintln!("Code response DTO rejected: shape={rejection_shape}; error={error}");
                    #[cfg(not(test))]
                    let _ = error;
                    HostError::Rejected
                })?;
                if id.starts_with("lifecycle-") {
                    self.lifecycle_reservation
                        .resize(LIFECYCLE_BYTES.max(bytes))
                        .map_err(|_| HostError::Rejected)?;
                    if id == "lifecycle-hello"
                        && !matches!(&response.result, Some(CodeResult::Hello(CodeData::Inline(hello))) if hello.protocol == 2 && hello.generation == self.generation && hello.capabilities.fixture && !hello.capabilities.real_providers)
                    {
                        if self.measurement_history.is_some() && !self.negotiated { eprintln!("measurement-host: stage=hello-identity-rejected"); }
                        return Err(HostError::Rejected);
                    }
                    self.lifecycle.accept(response).map_err(|error| { if self.measurement_history.is_some() && !self.negotiated { eprintln!("measurement-host: stage=hello-session-rejected code={}", error.code()); } error })?;
                    if id == "lifecycle-hello" {
                        crate::fixture_startup_trace::mark("controller-hello-accepted");
                        self.negotiated = true;
                    }
                    if id == "lifecycle-shutdown" {
                        self.terminal_received = true;
                    }
                    Ok(())
                } else {
                    let mut state = self.handle.shared.lock().map_err(|_| HostError::Rejected)?;
                    let reservation = state.reservations.get_mut(&id).ok_or_else(|| { if self.measurement_history.is_some() { eprintln!("measurement-code-response: stage=reservation-missing"); } HostError::Rejected })?;
                    reservation.resize(bytes).map_err(|_| { if self.measurement_history.is_some() { eprintln!("measurement-code-response: stage=reservation-capacity"); } HostError::Rejected })?;
                    #[cfg(test)]
                    let rejection_state = json!({
                        "sharedPending":state.pending.contains(&id),
                        "actorDispatched":self.code_pending.contains_key(&id),
                        "generationMatches":response.generation == state.code.generation(),
                        "responseMethodMatchesResult":response.result.as_ref().is_none_or(|r|r.method() == response.method),
                        "mutationShapeMatches":response.result.as_ref().and_then(CodeResult::mutation_identity).map(|m|
                            m.operation_id == response.request_id && m.method == response.method
                            && match m.outcome {
                                CodeOutcome::Applied => m.has_value && !m.has_error,
                                CodeOutcome::Rejected | CodeOutcome::Unknown => !m.has_value && m.has_error,
                            }),
                        "pendingRequests":state.code.accounting().pending_requests,
                        "retainedResponses":state.code.accounting().retained_responses,
                        "totalBytes":state.code.accounting().total_bytes(),
                    });
                    #[cfg(test)]
                    let snapshot_ready = if response.error.is_none() {
                        match &response.result {
                            Some(CodeResult::CodeSnapshot(CodeData::Inline(snapshot))) => {
                                Some(snapshot.revision)
                            }
                            _ => None,
                        }
                    } else {
                        None
                    };
                    let rejection_stage = if self.measurement_history.is_some() { Some(state.code.response_rejection_stage(&response)) } else { None };
                    let accepted = state.code.accept(response);
                    if accepted.is_err() { if let Some(stage) = rejection_stage { eprintln!("measurement-code-response: stage=session-rejected reason={stage} method={measurement_method} shared_pending={} actor_dispatched={}", state.pending.contains(&id), self.code_pending.contains_key(&id)); } }
                    #[cfg(test)]
                    if let Err(error) = &accepted {
                        eprintln!("Code response session rejected after DTO parse: shape={rejection_shape}; state={rejection_state}; error={error:?}");
                    }
                    accepted?;
                    #[cfg(test)]
                    if let Some(revision) = snapshot_ready {
                        state.code_snapshot_ready.insert(id.clone(), revision);
                    }
                    state.pending.remove(&id);
                    self.code_pending.remove(&id).ok_or_else(|| { if self.measurement_history.is_some() { eprintln!("measurement-code-response: stage=actor-pending-missing"); } HostError::Rejected })?;
                    Ok(())
                }
            }
            Some("domain.response") if value["domain"] == "finance" => self.accept_finance(value),
            Some("finance.native.response") => self.accept_finance(value),
            Some("file.native.response") => self.accept_file(value),
            Some("editor.native.response") => self.accept_editor(value),
            Some("settings.native.response") => self.accept_settings(value),
            Some("tools.store.request" | "background.native.request")
                if self.negotiated || value["kind"] == "background.native.request" =>
            {
                let parent = value["parentRequestId"]
                    .as_str()
                    .and_then(|id| self.settings_pending.get(id));
                if parent.is_some_and(|parent| Instant::now() >= parent.deadline) {
                    return Err(HostError::UnknownOutcome);
                }
                let parent = parent.map(|p| p.original.clone()).or_else(||(!self.negotiated&&value["parentRequestId"]=="lifecycle-hello").then(||json!({"protocol":2,"generation":self.generation,"kind":"request","requestId":"lifecycle-hello","method":"hello"})));
                let tools = value["kind"] == "tools.store.request";
                let refusal=tools.then(||json!({"protocol":2,"generation":self.generation,"kind":"tools.store.response","capability":value["capability"],"parentRequestId":value["parentRequestId"],"requestId":value["requestId"],"method":value["method"],"error":{"code":"unavailable"}}));
                let admission = self
                    .platform
                    .as_mut()
                    .ok_or(HostError::Rejected)?
                    .submit(value, parent.as_ref());
                match admission {
                    Ok(()) => Ok(()),
                    Err(crate::native_tools::ToolsError::Unavailable) if tools => {
                        // submit only returns Tools Unavailable after authenticating
                        // its exact live parent and before admitting Work. Reuse
                        // the retained lifecycle frame allowance for this bounded
                        // refusal; a full ordinary budget cannot require a new
                        // permit merely to report that no operation was admitted.
                        let refusal = refusal.ok_or(HostError::UnknownOutcome)?;
                        self.lifecycle_reservation
                            .resize(LIFECYCLE_BYTES.max(encode_frame(&refusal)?.len()))
                            .map_err(|_| HostError::UnknownOutcome)?;
                        self.send(&refusal)
                    }
                    Err(_) => Err(HostError::UnknownOutcome),
                }
            }
            Some("schedules.native.response") => self.accept_schedules(value),
            Some("retained.native.response") => self.accept_retained(value),
            Some("personal.native.response" | "personal.view.request") if self.negotiated => {
                let endpoint = self
                    .handle
                    .shared
                    .lock()
                    .map_err(|_| HostError::UnknownOutcome)?
                    .personal
                    .clone()
                    .ok_or(HostError::Rejected)?;
                endpoint
                    .accept(value)
                    .map_err(|_| HostError::UnknownOutcome)
            }
            Some("domain.response") => self.accept_work(value),
            Some("finance.protection.request") if self.negotiated => self.finance_protection(value),
            Some("state.invalidated") => self.invalidate(value),
            Some("semantic.request") if self.negotiated => self.semantic(value),
            _ => Err(HostError::Rejected),
        }
    }
    fn accept_editor(&mut self, value: Value) -> Result<(), HostError> {
        let key = if value.get("result").is_some() {
            "result"
        } else {
            "error"
        };
        exact(
            &value,
            &[
                "protocol",
                "generation",
                "kind",
                "domain",
                "requestId",
                "method",
                key,
            ],
        )?;
        if value["domain"] != "editor" {
            return Err(HostError::Rejected);
        }
        let id = value["requestId"].as_str().ok_or(HostError::Rejected)?;
        let pending = self.editor_pending.get(id).ok_or(HostError::Rejected)?;
        if Instant::now() >= pending.deadline {
            return Err(HostError::UnknownOutcome);
        }
        if value["method"] != pending.method {
            return Err(HostError::Rejected);
        }
        let result = if key == "result" {
            Ok(value["result"].clone())
        } else {
            let error = &value["error"];
            exact(error, &["code", "message"])?;
            if !error["message"].as_str().is_some_and(|s| s.len() <= 4000) {
                return Err(HostError::Rejected);
            }
            Err(match error["code"].as_str() {
                Some("unknown") => EditorServiceError::Unknown,
                Some("unavailable") => EditorServiceError::Unavailable,
                Some("stale") => EditorServiceError::Stale,
                Some("denied") => EditorServiceError::Denied,
                Some("conflict") => EditorServiceError::Conflict,
                Some("rejected") => EditorServiceError::Rejected,
                _ => return Err(HostError::Rejected),
            })
        };
        pending
            .endpoint
            .complete_framed(
                pending.ticket.clone(),
                result,
                Some(encode_frame(&value)?.len()),
            )
            .map_err(|_| HostError::UnknownOutcome)?;
        self.editor_pending.remove(id);
        Ok(())
    }
    fn accept_settings(&mut self, value: Value) -> Result<(), HostError> {
        if value["requestId"].as_str().is_some_and(|id| {
            self.platform
                .as_ref()
                .is_some_and(|platform| platform.parent_busy(id))
        }) {
            return Err(HostError::UnknownOutcome);
        }
        let key = if value.get("result").is_some() {
            "result"
        } else {
            "error"
        };
        exact(
            &value,
            &[
                "protocol",
                "generation",
                "kind",
                "domain",
                "requestId",
                "method",
                key,
            ],
        )?;
        if value["domain"] != "settings"
            || value["protocol"] != 2
            || value["generation"] != self.generation
        {
            return Err(HostError::Rejected);
        }
        let id = value["requestId"].as_str().ok_or(HostError::Rejected)?;
        let pending = self.settings_pending.get(id).ok_or(HostError::Rejected)?;
        if Instant::now() >= pending.deadline {
            return Err(HostError::UnknownOutcome);
        }
        if value["method"] != pending.method {
            return Err(HostError::Rejected);
        }
        let result = if key == "result" {
            Ok(value["result"].clone())
        } else {
            let error = &value["error"];
            exact(error, &["code", "message"])?;
            if !error["message"].as_str().is_some_and(|s| s.len() <= 4000) {
                return Err(HostError::Rejected);
            }
            Err(match error["code"].as_str() {
                Some("unknown") => musebench_core::settings::SettingsStatus::Unknown,
                Some("stale") => musebench_core::settings::SettingsStatus::Stale,
                Some("denied" | "rejected") => musebench_core::settings::SettingsStatus::Denied,
                Some("unavailable") => musebench_core::settings::SettingsStatus::Unavailable,
                _ => return Err(HostError::Rejected),
            })
        };
        pending
            .endpoint
            .complete_framed(
                pending.ticket.clone(),
                result,
                Some(encode_frame(&value)?.len()),
            )
            .map_err(|_| HostError::UnknownOutcome)?;
        self.settings_pending.remove(id);
        Ok(())
    }
    fn accept_schedules(&mut self, value: Value) -> Result<(), HostError> {
        let key = if value.get("result").is_some() {
            "result"
        } else {
            "error"
        };
        exact(
            &value,
            &[
                "protocol",
                "generation",
                "kind",
                "domain",
                "requestId",
                "method",
                key,
            ],
        )?;
        if value["domain"] != "schedules"
            || value["protocol"] != 2
            || value["generation"] != self.generation
        {
            return Err(HostError::Rejected);
        }
        let id = value["requestId"].as_str().ok_or(HostError::Rejected)?;
        let pending = self.schedules_pending.get(id).ok_or(HostError::Rejected)?;
        if Instant::now() >= pending.deadline {
            return Err(HostError::UnknownOutcome);
        }
        if value["method"] != pending.method {
            return Err(HostError::Rejected);
        }
        let result = if key == "result" {
            Ok(value["result"].clone())
        } else {
            let error = &value["error"];
            exact(error, &["code", "message"])?;
            if !error["message"].as_str().is_some_and(|s| s.len() <= 4000) {
                return Err(HostError::Rejected);
            }
            Err(match error["code"].as_str() {
                Some("unknown") => musebench_core::schedules_protocol::SchedulesStatus::Unknown,
                Some("stale") => musebench_core::schedules_protocol::SchedulesStatus::Stale,
                Some("denied" | "rejected") => {
                    musebench_core::schedules_protocol::SchedulesStatus::Denied
                }
                Some("unavailable") => {
                    musebench_core::schedules_protocol::SchedulesStatus::Unavailable
                }
                _ => return Err(HostError::Rejected),
            })
        };
        pending
            .endpoint
            .complete_framed(
                pending.ticket.clone(),
                result,
                Some(encode_frame(&value)?.len()),
            )
            .map_err(|_| HostError::UnknownOutcome)?;
        self.schedules_pending.remove(id);
        Ok(())
    }
    fn accept_retained(&mut self, value: Value) -> Result<(), HostError> {
        let key = if value.get("result").is_some() {
            "result"
        } else {
            "error"
        };
        exact(
            &value,
            &[
                "protocol",
                "generation",
                "kind",
                "domain",
                "requestId",
                "method",
                key,
            ],
        )?;
        if value["domain"] != "retained"
            || value["protocol"] != 2
            || value["generation"] != self.generation
        {
            return Err(HostError::Rejected);
        }
        let id = value["requestId"].as_str().ok_or(HostError::Rejected)?;
        let pending = self.retained_pending.get(id).ok_or(HostError::Rejected)?;
        if Instant::now() >= pending.deadline {
            pending.endpoint.timeout(&pending.ticket);
        }
        if value["method"] != pending.method {
            return Err(HostError::Rejected);
        }
        let result = if key == "result" {
            Ok(value["result"].clone())
        } else {
            let error = &value["error"];
            exact(error, &["code", "message"])?;
            if !error["message"].as_str().is_some_and(|s| s.len() <= 4000) {
                return Err(HostError::Rejected);
            }
            Err(match error["code"].as_str() {
                Some("unknown") => {
                    musebench_core::retained_services_protocol::RetainedStatus::Unknown
                }
                Some("stale") => musebench_core::retained_services_protocol::RetainedStatus::Stale,
                Some("denied" | "rejected") => {
                    musebench_core::retained_services_protocol::RetainedStatus::Denied
                }
                Some("unavailable") => {
                    musebench_core::retained_services_protocol::RetainedStatus::Unavailable
                }
                _ => return Err(HostError::Rejected),
            })
        };
        pending
            .endpoint
            .complete_framed(
                pending.ticket.clone(),
                result,
                Some(encode_frame(&value)?.len()),
            )
            .map_err(|_| HostError::UnknownOutcome)?;
        self.retained_pending.remove(id);
        Ok(())
    }
    fn accept_work(&mut self, value: Value) -> Result<(), HostError> {
        let result_key = if value.get("result").is_some() {
            "result"
        } else {
            "error"
        };
        exact(
            &value,
            &[
                "protocol",
                "generation",
                "kind",
                "domain",
                "requestId",
                "method",
                result_key,
            ],
        )?;
        if value["domain"] != "work" {
            return Err(HostError::Rejected);
        }
        let id = value["requestId"].as_str().ok_or(HostError::Rejected)?;
        let pending = self.work_pending.get(id).ok_or(HostError::Rejected)?;
        if value["method"] != pending.method {
            return Err(HostError::Rejected);
        }
        let result = if result_key == "result" {
            Ok(value["result"].clone())
        } else {
            let error = &value["error"];
            if error.get("currentRevision").is_some() {
                exact(error, &["code", "message", "currentRevision"])?;
                if !error["currentRevision"]
                    .as_u64()
                    .is_some_and(|v| v <= 9_007_199_254_740_991)
                {
                    return Err(HostError::Rejected);
                }
            } else {
                exact(error, &["code", "message"])?;
            }
            if !error["message"].as_str().is_some_and(|s| s.len() <= 4000) {
                return Err(HostError::Rejected);
            }
            Err(match error["code"].as_str() {
                Some("unknown") => WorkServiceError::Unknown,
                Some("unavailable") => WorkServiceError::Unavailable,
                Some("stale") => WorkServiceError::Stale,
                Some("rejected" | "denied" | "conflict") => WorkServiceError::Rejected,
                _ => return Err(HostError::Rejected),
            })
        };
        pending
            .endpoint
            .complete_framed(
                pending.ticket.clone(),
                result,
                Some(encode_frame(&value)?.len()),
            )
            .map_err(|_| HostError::UnknownOutcome)?;
        self.work_pending.remove(id);
        Ok(())
    }
    fn accept_file(&mut self, value: Value) -> Result<(), HostError> {
        let key = if value.get("result").is_some() {
            "result"
        } else {
            "error"
        };
        exact(
            &value,
            &[
                "protocol",
                "generation",
                "kind",
                "domain",
                "requestId",
                "method",
                key,
            ],
        )?;
        if value["domain"] != "file" {
            return Err(HostError::Rejected);
        }
        let id = value["requestId"].as_str().ok_or(HostError::Rejected)?;
        let pending = self.file_pending.get(id).ok_or(HostError::Rejected)?;
        if value["method"] != pending.method {
            return Err(HostError::Rejected);
        }
        let result = if key == "result" {
            Ok(value["result"].clone())
        } else {
            let error = &value["error"];
            exact(error, &["code", "message"])?;
            if !error["message"].as_str().is_some_and(|s| s.len() <= 4000) {
                return Err(HostError::Rejected);
            }
            Err(match error["code"].as_str() {
                Some("unknown") => FileIoError::Unknown,
                Some("unavailable" | "busy") => FileIoError::Unavailable,
                Some("stale") => FileIoError::Cancelled,
                Some("rejected" | "denied" | "conflict") => FileIoError::Rejected,
                _ => return Err(HostError::Rejected),
            })
        };
        pending
            .endpoint
            .complete(&pending.ticket, result, encode_frame(&value)?.len())
            .map_err(|_| HostError::UnknownOutcome)?;
        self.file_pending.remove(id);
        Ok(())
    }
    fn accept_finance(&mut self, value: Value) -> Result<(), HostError> {
        let result_key = if value.get("result").is_some() {
            "result"
        } else {
            "error"
        };
        exact(
            &value,
            &[
                "protocol",
                "generation",
                "kind",
                "domain",
                "requestId",
                "method",
                result_key,
            ],
        )?;
        if value["domain"] != "finance" {
            return Err(HostError::Rejected);
        }
        let id = value["requestId"].as_str().ok_or(HostError::Rejected)?;
        let pending = self.finance_pending.get(id).ok_or(HostError::Rejected)?;
        if value["method"] != pending.method || value["kind"] != pending.response_kind {
            return Err(HostError::Rejected);
        }
        let result = if result_key == "result" {
            if !finance_service::valid_result(
                &pending.method,
                &pending.params,
                &value["result"],
                &self.generation,
                &pending.owner,
            ) {
                return Err(HostError::Rejected);
            }
            Ok(value["result"].clone())
        } else {
            let error = &value["error"];
            exact(error, &["code", "message"])?;
            if !error["message"].as_str().is_some_and(|s| s.len() <= 4000) {
                return Err(HostError::Rejected);
            }
            Err(match error["code"].as_str() {
                Some("unknown") => FinanceServiceError::Unknown,
                Some("unavailable") => FinanceServiceError::Unavailable,
                Some("stale") => FinanceServiceError::Stale,
                Some("rejected" | "denied" | "conflict") => FinanceServiceError::Rejected,
                _ => return Err(HostError::Rejected),
            })
        };
        pending
            .endpoint
            .complete_framed(
                pending.ticket.clone(),
                result,
                Some(encode_frame(&value)?.len()),
            )
            .map_err(|_| HostError::UnknownOutcome)?;
        self.finance_pending.remove(id);
        Ok(())
    }
    fn finance_protection(&mut self, mut value: Value) -> Result<(), HostError> {
        let result = self.finance_protection_inner(&mut value);
        wipe_key_field(&mut value, "params");
        result
    }
    fn finance_protection_inner(&mut self, value: &mut Value) -> Result<(), HostError> {
        exact(
            value,
            &[
                "protocol",
                "generation",
                "kind",
                "requestId",
                "parentRequestId",
                "method",
                "params",
            ],
        )?;
        let id = value["requestId"]
            .as_str()
            .filter(|s| valid_identifier(s) && s.starts_with("finance-key-"))
            .ok_or(HostError::Rejected)?
            .to_owned();
        if self.reverse_seen.len() >= 100_000 || !self.reverse_seen.insert(id.clone()) {
            return Err(HostError::Rejected);
        }
        let parent = value["parentRequestId"]
            .as_str()
            .ok_or(HostError::Rejected)?
            .to_owned();
        let pending = self
            .finance_pending
            .get(&parent)
            .ok_or(HostError::Rejected)?;
        let endpoint = pending.endpoint.clone();
        let ticket = pending.ticket.clone();
        let mut encoded_request = encode_frame(value)?;
        let request_bytes = encoded_request.len();
        encoded_request.fill(0);
        endpoint
            .protection_begin(&ticket, request_bytes)
            .map_err(|error| match error {
                finance_service::FinanceServiceError::Unknown => HostError::UnknownOutcome,
                finance_service::FinanceServiceError::Stale => HostError::Stale,
                _ => HostError::Rejected,
            })?;
        let result = finance_key_operation(value);
        // The request may contain a synthetic data key. Wipe mutable copies
        // before dropping them; raw keys are never passed into public results.
        wipe_key_field(value, "params");
        let mut reply = json!({"protocol":2,"generation":self.generation,"kind":"finance.protection.response","requestId":id,"parentRequestId":parent,"method":value["method"]});
        match result {
            Ok(result) => reply["result"] = result,
            Err(()) => reply["error"] = json!({"code":"unavailable"}),
        };
        let mut bytes = encode_frame(&reply)?;
        if bytes.len() > 8192 {
            bytes.fill(0);
            wipe_key_field(&mut reply, "result");
            return Err(HostError::Rejected);
        }
        let sent = self.pipe.write(&bytes);
        bytes.fill(0);
        wipe_key_field(&mut reply, "result");
        sent?;
        endpoint
            .protection_end(&ticket)
            .map_err(|_| HostError::UnknownOutcome)?;
        Ok(())
    }
    fn invalidate(&mut self, mut value: Value) -> Result<(), HostError> {
        match value["domain"].as_str() {
            Some("code") => {
                exact(
                    &value,
                    &[
                        "protocol",
                        "generation",
                        "kind",
                        "domain",
                        "revision",
                        "changedTaskIds",
                        "resync",
                    ],
                )?;
                let object = value.as_object_mut().ok_or(HostError::Rejected)?;
                for key in ["protocol", "generation", "kind", "domain"] {
                    object.remove(key);
                }
                let event = serde_json::from_value(value).map_err(|_| HostError::Rejected)?;
                let mut state = self.handle.shared.lock().map_err(|_| HostError::Rejected)?;
                let sequence = state
                    .code_invalidation
                    .as_ref()
                    .map_or(0, |(sequence, _)| *sequence)
                    .checked_add(1)
                    .ok_or(HostError::Rejected)?;
                state.code.accept_invalidation(event)?;
                let event = state.code.take_invalidation().ok_or(HostError::Rejected)?;
                state.code_invalidation = Some((sequence, event));
                Ok(())
            }
            Some("finance") => {
                exact(
                    &value,
                    &["protocol", "generation", "kind", "domain", "revision"],
                )?;
                let revision: Revision = serde_json::from_value(value["revision"].clone())
                    .map_err(|_| HostError::Rejected)?;
                if revision < self.last_finance_revision {
                    return Err(HostError::Rejected);
                }
                self.last_finance_revision = revision;
                for endpoint in &self
                    .handle
                    .shared
                    .lock()
                    .map_err(|_| HostError::Rejected)?
                    .finance
                {
                    endpoint.invalidate(revision.0.to_string());
                }
                Ok(())
            }
            Some("work") => {
                exact(
                    &value,
                    &["protocol", "generation", "kind", "domain", "revision"],
                )?;
                let revision: Revision = serde_json::from_value(value["revision"].clone())
                    .map_err(|_| HostError::Rejected)?;
                if revision < self.last_work_revision {
                    return Err(HostError::Rejected);
                }
                self.last_work_revision = revision;
                for endpoint in &self
                    .handle
                    .shared
                    .lock()
                    .map_err(|_| HostError::Rejected)?
                    .work
                {
                    endpoint.invalidate(revision.0.to_string());
                }
                Ok(())
            }
            _ => Err(HostError::Rejected),
        }
    }
    fn semantic(&mut self, value: Value) -> Result<(), HostError> {
        exact(
            &value,
            &[
                "protocol",
                "generation",
                "kind",
                "requestId",
                "method",
                "params",
            ],
        )?;
        let id = value["requestId"]
            .as_str()
            .filter(|id| valid_identifier(id))
            .ok_or(HostError::Rejected)?
            .to_owned();
        if ["code-", "work-", "finance-", "editor-", "lifecycle-"]
            .iter()
            .any(|prefix| id.starts_with(prefix))
            || self.reverse_seen.len() >= 100_000
            || !self.reverse_seen.insert(id.clone())
        {
            return Err(HostError::Rejected);
        }
        let method = match value["method"].as_str() {
            Some("appControl.semantic.call") => "appControl.semantic.call",
            Some("appControl.capture.readChunk") => "appControl.capture.readChunk",
            Some("appControl.capture.release") => "appControl.capture.release",
            _ => return Err(HostError::Rejected),
        };
        let mut reservation = self
            .handle
            .budget
            .try_reserve(encode_frame(&value)?.len())
            .map_err(|_| HostError::Rejected)?;
        let params = value["params"].clone();
        if params["windowGeneration"] != self.generation {
            return Err(HostError::Rejected);
        }
        if self.reverse.len() >= 4 {
            return Err(HostError::Rejected);
        }
        let operation = match method {
            "appControl.semantic.call" => ReverseOperation::Call(
                serde_json::from_value(params).map_err(|_| HostError::Rejected)?,
            ),
            "appControl.capture.readChunk" => ReverseOperation::ReadChunk(
                serde_json::from_value(params).map_err(|_| HostError::Rejected)?,
            ),
            "appControl.capture.release" => ReverseOperation::Release(
                serde_json::from_value(params).map_err(|_| HostError::Rejected)?,
            ),
            _ => unreachable!(),
        };
        if self.control.lifecycle_snapshot()["blocked"] == true
            && method != "appControl.capture.release"
        {
            return self.semantic_reply(
                &id,
                method,
                Err(crate::app_control::ControlError {
                    code: "unavailable",
                }),
                &mut reservation,
            );
        }
        match operation {
            ReverseOperation::Call(request) => match self.control.submit(request) {
                Ok(pending) => {
                    self.reverse.push(Reverse {
                        id,
                        method,
                        pending,
                        reservation,
                        replied: false,
                    });
                    Ok(())
                }
                Err(error) => self.semantic_reply(&id, method, Err(error), &mut reservation),
            },
            ReverseOperation::ReadChunk(request) => {
                let result = self
                    .control
                    .read_capture(&request)
                    .map(|v| serde_json::to_value(v).expect("capture DTO"));
                self.semantic_reply(&id, method, result, &mut reservation)
            }
            ReverseOperation::Release(owner) => {
                let result = self
                    .control
                    .release_capture(&owner)
                    .map(|_| json!({"released":true}));
                self.semantic_reply(&id, method, result, &mut reservation)
            }
        }
    }
    fn semantic_reply(
        &mut self,
        id: &str,
        method: &str,
        result: Result<Value, crate::app_control::ControlError>,
        reservation: &mut Reservation,
    ) -> Result<(), HostError> {
        let mut frame = json!({"protocol":2,"generation":self.generation,"kind":"semantic.response","requestId":id,"method":method});
        match result {
            Ok(value) => frame["result"] = value,
            Err(error) => frame["error"] = json!({"code":error.code}),
        }
        reservation
            .resize(encode_frame(&frame)?.len())
            .map_err(|_| HostError::UnknownOutcome)?;
        self.send(&frame)
    }
    fn poll_reverse(&mut self) -> Result<(), HostError> {
        let mut index = 0;
        while index < self.reverse.len() {
            let mut entry = self.reverse.remove(index);
            let poll = entry.pending.poll();
            if let Some(response) = poll.response {
                let result = match response {
                    Ok(reply) => match semantic_reply_value(reply) {
                        Ok(value) => Ok(value),
                        Err(error) => {
                            self.reverse.insert(index, entry);
                            return Err(error);
                        }
                    },
                    Err(error) => Err(error),
                };
                if let Err(error) =
                    self.semantic_reply(&entry.id, entry.method, result, &mut entry.reservation)
                {
                    self.reverse.insert(index, entry);
                    return Err(error);
                }
                entry.replied = true;
            }
            if !poll.settled {
                self.reverse.insert(index, entry);
                index += 1;
            }
        }
        Ok(())
    }
}
fn semantic_reply_value(value: impl serde::Serialize) -> Result<Value, HostError> {
    serde_json::to_value(value).map_err(|_| HostError::UnknownOutcome)
}
fn wipe_key_field(value: &mut Value, field: &str) {
    if let Some(key) = value.get_mut(field).and_then(|v| v.get_mut("key")) {
        wipe_key_value(key);
    }
}
fn wipe_key_value(value: &mut Value) {
    if let Value::String(text) = value {
        let mut bytes = std::mem::take(text).into_bytes();
        bytes.fill(0);
    }
}
fn finance_key_operation(value: &Value) -> Result<Value, ()> {
    use base64::{engine::general_purpose::STANDARD, Engine};
    fn decode(v: &Value, max: usize) -> Result<Vec<u8>, ()> {
        use base64::{engine::general_purpose::STANDARD, Engine};
        let text = v.as_str().ok_or(())?;
        if text.len() > max.div_ceil(3) * 4 {
            return Err(());
        }
        let mut bytes = STANDARD.decode(text).map_err(|_| ())?;
        let mut canonical = STANDARD.encode(&bytes).into_bytes();
        let valid = canonical == text.as_bytes();
        canonical.fill(0);
        if bytes.is_empty() || bytes.len() > max || !valid {
            bytes.fill(0);
            return Err(());
        }
        Ok(bytes)
    }
    let params = &value["params"];
    match value["method"].as_str() {
        Some("available") => exact(params, &[]).map_err(|_| ())?,
        Some("sealKey") => exact(params, &["key"]).map_err(|_| ())?,
        Some("openKey") => exact(params, &["sealed"]).map_err(|_| ())?,
        _ => return Err(()),
    };
    #[cfg(windows)]
    {
        use musebench_platform::protection::{
            ProtectedBytes, SecretBytes, SecretProtector, SecretPurpose,
        };
        let protector = SecretProtector::windows();
        match value["method"].as_str() {
            Some("available") => {
                Ok(json!({"available":protector.available(SecretPurpose::Finance)}))
            }
            Some("sealKey") => {
                let key = SecretBytes::new(decode(&params["key"], 32)?);
                if key.expose().len() != 32 {
                    return Err(());
                }
                let sealed = protector
                    .protect(SecretPurpose::Finance, key.expose())
                    .map_err(|_| ())?;
                if sealed.envelope().len() > 4096 {
                    return Err(());
                }
                Ok(json!({"sealed":STANDARD.encode(sealed.envelope())}))
            }
            Some("openKey") => {
                let sealed = ProtectedBytes::from_envelope(decode(&params["sealed"], 4096)?);
                let key = protector
                    .unprotect(SecretPurpose::Finance, &sealed)
                    .map_err(|_| ())?;
                if key.expose().len() != 32 {
                    return Err(());
                }
                Ok(json!({"key":STANDARD.encode(key.expose())}))
            }
            _ => Err(()),
        }
    }
    #[cfg(not(windows))]
    {
        Err(())
    }
}
fn exact(value: &Value, keys: &[&str]) -> Result<(), HostError> {
    if value.as_object().is_some_and(|object| {
        object.len() == keys.len() && keys.iter().all(|key| object.contains_key(*key))
    }) {
        Ok(())
    } else {
        Err(HostError::Rejected)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    pub(crate) fn inflight_guard_fixture() -> (HostHandle,MeasurementHistorySnapshot) {
        let handle=HostHandle::new("generation".into()).unwrap();
        let baseline=MeasurementHistorySnapshot{source_owner_id:"owner".into(),source_generation:"generation".into(),lease_id:"lease".into(),source_owner_epoch:"epoch".into(),store_generation:"store".into(),project_id:"fixture-project-history".into(),task_id:"fixture-history".into(),revision:json!({"status":"current","taskRevision":0,"databaseEpoch":0}),source_serial:1,code_revision:Some(0),barrier:1};
        let mut causal=baseline.clone();causal.source_serial=2;causal.code_revision=Some(10);causal.barrier=2;
        {let mut state=handle.shared.lock().unwrap();state.ready=true;state.measurement_history_enabled=true;state.measurement_history_causal=Some(causal);state.measurement_refresh_next=1;state.measurement_refresh=Some(MeasurementRefresh{token:1,deadline:Instant::now()+OPERATION_TIMEOUT,baseline:baseline.clone(),state:MeasurementRefreshState::Requested});}
        (handle,baseline)
    }
    pub(crate) fn inflight_guard_set_ready(handle:&HostHandle,serial:u64) {
        let mut state=handle.shared.lock().unwrap();let refresh=state.measurement_refresh.as_mut().unwrap();
        let mut observed=refresh.baseline.clone();observed.source_serial=serial;observed.barrier=serial;observed.code_revision=Some(10);
        refresh.state=MeasurementRefreshState::Ready(observed.clone());state.measurement_history=Some(observed);
    }
    #[test]
    fn contended_code_submit_rejects_before_any_enqueue() {
        let (actor, _ui, _frames) = actor();
        let shared = actor.handle.shared.lock().unwrap();
        let before = shared.queue.len();
        assert!(matches!(actor.handle.submit(mutation()), Err(HostError::Rejected)));
        assert_eq!(shared.queue.len(), before);
    }
    #[test]
    fn authenticated_tools_capacity_denial_returns_known_wire_error_without_fencing_actor() {
        use musebench_core::settings::{SettingsRequest, SettingsSection};
        use musebench_platform::native_background::NativeOptions;
        let (mut actor, _ui, frames) = actor();
        actor.negotiated = true;
        let root = std::env::temp_dir().join(format!(
            "musebench-tools-denial-{}-{}",
            std::process::id(),
            crate::app_control::now_ms()
        ));
        std::fs::create_dir_all(root.join("profiles/run")).unwrap();
        std::fs::write(root.join(".musebench-rust-pilot-fixture.json"),r#"{"schemaVersion":1,"purpose":"MuseBench disposable Rust migration fixture","seed":20261105}"#).unwrap();
        let profile = Arc::new(PilotProfile::open(&root, &root.join("profiles/run")).unwrap());
        let settings = actor.handle.new_settings_channel().unwrap();
        settings
            .submit_request(SettingsRequest::Snapshot {
                section: SettingsSection::Tools,
            })
            .unwrap();
        actor.dispatch().unwrap();
        let original = frames.lock().unwrap().last().unwrap().clone();
        actor.platform = Some(
            crate::platform_host::NativePlatformHost::start(
                profile.clone(),
                "generation".into(),
                actor.handle.budget.clone(),
                NativeOptions::hidden(),
                crate::native_platform_scope::NativeSettingsAuthority::default(),
            )
            .unwrap(),
        );
        // Complete startup before requesting teardown. The hidden owner treats
        // an undrained native Ready event at close as unknown ownership.
        actor.accept(json!({"protocol":2,"generation":"generation","kind":"background.native.request","capability":"background.fixture.v1","parentRequestId":original["requestId"],"requestId":"native-initialization","method":"bootstrap","params":{}})).unwrap();
        let startup = Instant::now() + Duration::from_secs(5);
        loop {
            actor.poll_platform().unwrap();
            if frames
                .lock()
                .unwrap()
                .iter()
                .any(|frame| frame["requestId"] == "native-initialization")
            {
                break;
            }
            assert!(Instant::now() < startup);
            thread::sleep(Duration::from_millis(2));
        }
        let retained = actor.handle.accounting();
        let pressure = actor
            .handle
            .budget
            .try_reserve(8 * 1024 * 1024 - retained.1 - 512)
            .unwrap();
        let before = actor.handle.accounting();
        let admitted=actor.accept(json!({"protocol":2,"generation":"generation","kind":"tools.store.request","capability":"settings.tools.fixture.v1","parentRequestId":original["requestId"],"requestId":"tools-capacity","method":"read","params":{"store":"settings"}}));
        let after = actor.handle.accounting();
        let unauthorized=actor.accept(json!({"protocol":2,"generation":"generation","kind":"tools.store.request","capability":"foreign","parentRequestId":original["requestId"],"requestId":"tools-foreign","method":"read","params":{"store":"settings"}}));
        actor
            .settings_pending
            .get_mut(original["requestId"].as_str().unwrap())
            .unwrap()
            .deadline = Instant::now() - Duration::from_secs(1);
        let stale=actor.accept(json!({"protocol":2,"generation":"generation","kind":"tools.store.request","capability":"settings.tools.fixture.v1","parentRequestId":original["requestId"],"requestId":"tools-stale","method":"read","params":{"store":"settings"}}));
        let replies = frames.lock().unwrap().clone();
        let native_unknown = actor.platform.as_ref().unwrap().unknown();
        // Always join this actual hidden owner before checking the RED result.
        drop(pressure);
        actor.platform.as_mut().unwrap().begin_close().unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        let clean = loop {
            actor.poll_platform().unwrap();
            if let Some(receipt) = actor.platform.as_mut().unwrap().poll_close() {
                break receipt.confirmed && !receipt.unknown;
            }
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(2));
        };
        drop(actor.platform.take());
        drop(actor);
        drop(settings);
        drop(_ui);
        assert_eq!(
            Arc::strong_count(&profile),
            1,
            "clean joined worker must release every profile clone"
        );
        drop(profile);
        assert!(
            clean,
            "test must observe actual clean hidden-owner teardown before deleting its fixture"
        );
        assert!(root
            .canonicalize()
            .unwrap()
            .starts_with(std::env::temp_dir().canonicalize().unwrap()));
        std::fs::remove_dir_all(root).unwrap();
        assert_eq!(
            admitted,
            Ok(()),
            "known pre-admission capacity denial must not fail the inherited actor"
        );
        assert_eq!(
            after, before,
            "known denial uses the existing lifecycle allowance"
        );
        assert!(!native_unknown);
        assert_eq!(unauthorized, Err(HostError::UnknownOutcome));
        assert_eq!(stale, Err(HostError::UnknownOutcome));
        assert!(
            !replies
                .iter()
                .any(|value| value["requestId"] == "tools-foreign"
                    || value["requestId"] == "tools-stale"),
            "auth and stale failures must never become known wire refusals"
        );
        let reply = replies
            .iter()
            .find(|value| value["requestId"] == "tools-capacity")
            .expect("a matching wire refusal is required");
        assert_eq!(reply["kind"], "tools.store.response");
        assert_eq!(reply["method"], "read");
        assert_eq!(reply["parentRequestId"], original["requestId"]);
        assert_eq!(reply["error"]["code"], "unavailable");
    }
    #[test]
    fn final_shutdown_keeps_delayed_receipt_unknown_and_rejects_unconfirmed_authority() {
        let handle = HostHandle::new("final-close".into()).unwrap();
        assert_eq!(handle.begin_final_shutdown(), Err(HostError::Rejected));
        assert!(!handle.budget.is_closed());
        handle.shared.lock().unwrap().preflight = Some(Some(Ok(())));
        let held = handle.budget.try_reserve(123).unwrap();
        handle.begin_final_shutdown().unwrap();
        assert!(handle.budget.is_closed());
        assert!(handle.final_cleanup().is_none());
        assert_eq!(handle.accounting(), (1, 123));
        assert!(handle.publish_window_state(true, true).is_err());
        handle.shared.lock().unwrap().final_cleanup = Some(Cleanup {
            error: Some("lost normal exit receipt".into()),
            ..Cleanup::default()
        });
        assert!(!handle.final_cleanup().unwrap().fully_confirmed());
        drop(held);
        let forced = HostHandle::new("forced-close".into()).unwrap();
        {
            let mut state = forced.shared.lock().unwrap();
            state.preflight = Some(Some(Ok(())));
            state.forced_drop = true;
        }
        assert_eq!(
            forced.begin_final_shutdown(),
            Err(HostError::UnknownOutcome)
        );
        assert!(forced.final_cleanup().is_none());
    }
    #[test]
    fn actual_window_observations_coalesce_without_inventing_visible_bootstrap() {
        let handle = HostHandle::new("window-state".into()).unwrap();
        assert_eq!(handle.shared.lock().unwrap().window_state, None);
        handle.publish_window_state(false, true).unwrap();
        assert_eq!(
            handle.shared.lock().unwrap().window_state,
            Some((false, false))
        );
        handle.publish_window_state(true, false).unwrap();
        handle.publish_window_state(true, true).unwrap();
        assert_eq!(
            handle.shared.lock().unwrap().window_state,
            Some((true, true))
        );
        let guard = handle.shared.lock().unwrap();
        assert!(handle.publish_window_state(false, false).is_err());
        drop(guard);
        assert_eq!(
            handle.shared.lock().unwrap().window_state,
            Some((true, true))
        );
        handle.stop_admission();
        assert!(handle.publish_window_state(true, true).is_err());
    }
    #[test]
    fn held_file_lane_uses_owned_actor_and_keeps_budget_until_actual_reply() {
        let (mut actor, _ui, frames) = actor();
        let file = actor.handle.new_file_channel().unwrap();
        let handle = file.clone();
        let worker = thread::spawn(move || {
            handle.register(json!({"domain":"finance","sourceChannel":1,"windowId":"native-window","documentEpoch":1,"sourceRevision":0,"itemId":null}))
        });
        let deadline = Instant::now() + Duration::from_secs(2);
        while frames.lock().unwrap().is_empty() {
            assert!(Instant::now() < deadline);
            actor.dispatch().unwrap();
            thread::yield_now();
        }
        let request = frames.lock().unwrap()[0].clone();
        assert_eq!(request["kind"], "file.native.request");
        assert_eq!(request["domain"], "file");
        assert!(!worker.is_finished());
        actor.accept(json!({"protocol":2,"generation":"generation","kind":"file.native.response","domain":"file","requestId":request["requestId"],"method":"register","result":{"registered":true}})).unwrap();
        assert_eq!(worker.join().unwrap(), Ok(()));
        assert!(!file.unknown());
        assert!(actor.file_pending.is_empty());
        actor.handle.stop_admission();
        assert!(actor.handle.new_file_channel().is_err());
    }
    #[test]
    fn held_file_wrong_response_method_disconnects_as_unknown_without_replay() {
        let (mut actor, _ui, frames) = actor();
        let file = actor.handle.new_file_channel().unwrap();
        let handle = file.clone();
        let worker = thread::spawn(move || handle.register(json!({})));
        let deadline = Instant::now() + Duration::from_secs(2);
        while frames.lock().unwrap().is_empty() {
            assert!(Instant::now() < deadline);
            actor.dispatch().unwrap();
            thread::yield_now();
        }
        let request = frames.lock().unwrap()[0].clone();
        assert!(actor.accept(json!({"protocol":2,"generation":"generation","kind":"file.native.response","domain":"file","requestId":request["requestId"],"method":"finish","result":{"registered":true}})).is_err());
        actor.handle.finish();
        assert_eq!(worker.join().unwrap(), Err(FileIoError::Unknown));
        assert!(file.unknown());
        actor.dispatch().unwrap();
        assert_eq!(frames.lock().unwrap().len(), 1);
    }
    use super::*;
    use crate::app_control;
    // Regression: readers must preserve the last authoritative publication while
    // Shared is owned by another thread, rather than waiting or guessing.
    fn assert_readiness_while_shared_held(handle: &HostHandle, expected: (bool, bool)) {
        let guard = handle.shared.lock().unwrap();
        let reader = handle.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        let worker = thread::spawn(move || {
            tx.send((reader.is_ready(), reader.is_closed())).unwrap();
        });
        let observed = rx.recv_timeout(Duration::from_secs(1));
        drop(guard);
        worker.join().unwrap();
        assert_eq!(observed, Ok(expected), "readiness must not wait for Shared");
    }

    #[test]
    fn published_readiness_does_not_wait_or_guess_under_shared_contention() {
        let starting = HostHandle::new("starting".into()).unwrap();
        assert_readiness_while_shared_held(&starting, (false, false));
        let (actor, _ui, _frames) = actor();
        let handle = &actor.handle;
        assert_readiness_while_shared_held(handle, (true, false));
        let retained = handle.accounting();
        handle.stop_admission();
        assert_readiness_while_shared_held(handle, (false, false));
        assert_eq!(handle.accounting(), retained);
        handle.finish();
        assert_readiness_while_shared_held(handle, (false, true));
        handle.stop_admission();
        assert_readiness_while_shared_held(handle, (false, true));
        assert_eq!(handle.accounting(), retained);
    }

    #[::core::prelude::v1::test]
    fn timed_out_preflight_cannot_be_authorized_by_late_result() {
        let (mut actor, _ui, _frames) = actor();
        actor.handle.begin_editor_preflight().unwrap();
        actor.handle.preflight_timed_out.store(true, Ordering::Release);
        actor.finish_editor_preflight(Ok(())).unwrap();
        assert_eq!(actor.handle.poll_editor_preflight(), Some(Err(HostError::UnknownOutcome)));
        assert!(matches!(actor.handle.begin_editor_preflight(), Err(HostError::UnknownOutcome)));
        let _guard = actor.handle.shared.lock().unwrap();
        assert_eq!(actor.handle.poll_editor_preflight(), Some(Err(HostError::UnknownOutcome)));
    }

    #[::core::prelude::v1::test]
    fn reverse_reply_serialization_failure_is_unknown() {
        struct Unserializable;
        impl serde::Serialize for Unserializable {
            fn serialize<S: serde::Serializer>(&self, _: S) -> Result<S::Ok, S::Error> {
                Err(serde::ser::Error::custom("fixture failure"))
            }
        }
        assert!(matches!(semantic_reply_value(Unserializable), Err(HostError::UnknownOutcome)));
    }

    #[test]
    fn idle_poll_does_not_wait_for_shared_state() {
        let (actor, _ui, _frames) = actor();
        let _guard = actor.handle.shared.lock().unwrap();
        assert!(matches!(actor.handle.take_measurement_idle(1), Ok(None)));
    }

    #[test]
    fn poison_is_not_ready_but_does_not_invent_actor_completion() {
        let (mut actor, _ui, frames) = actor();
        let id = actor.handle.submit(mutation()).unwrap();
        actor.dispatch().unwrap();
        let retained = actor.handle.accounting();
        let shared = actor.handle.shared.clone();
        let _ = thread::spawn(move || {
            let _guard = shared.lock().unwrap();
            panic!("intentional readiness ownership poison");
        })
        .join();
        assert!(!actor.handle.is_ready());
        assert!(matches!(actor.handle.submit(mutation()), Err(HostError::UnknownOutcome)));
        assert!(matches!(actor.handle.take_measurement_idle(1), Err(HostError::UnknownOutcome)));
        assert!(matches!(actor.handle.measurement_history_baseline(), Err(HostError::UnknownOutcome)));
        assert!(matches!(actor.handle.measurement_history_causal_snapshot(), Err(HostError::UnknownOutcome)));
        assert!(matches!(actor.handle.request_measurement_history_refresh(), Err(HostError::UnknownOutcome)));
        assert!(!actor.handle.is_closed(), "poison is not actor completion");
        assert_eq!(
            actor.handle.poll_editor_preflight(),
            Some(Err(HostError::UnknownOutcome))
        );
        actor.handle.finish();
        assert!(!actor.handle.is_ready());
        assert!(actor.handle.is_closed());
        assert_eq!(
            actor.handle.poll_editor_preflight(),
            Some(Err(HostError::UnknownOutcome))
        );
        assert_eq!(actor.handle.accounting(), retained);
        assert!(actor.handle.take_response(&id).is_none());
        assert_eq!(
            frames.lock().unwrap().len(),
            1,
            "poison must not replay mutation"
        );
    }

    fn admit_test_channel(handle: &HostHandle, lane: u8) -> Result<(), HostError> {
        match lane {
            0 => handle.new_work_channel().map(|_| ()),
            1 => handle.new_finance_channel().map(|_| ()),
            _ => handle.new_editor_channel().map(|_| ()),
        }
    }
    #[test]
    fn channel_admission_does_not_wait_for_shared_mutex_or_create_on_refusal() {
        for lane in 0..3 {
            let (actor, _ui, _frames) = actor();
            let guard = actor.handle.shared.lock().unwrap();
            let handle = actor.handle.clone();
            let (tx, rx) = std::sync::mpsc::channel();
            let worker = thread::spawn(move || tx.send(admit_test_channel(&handle, lane)).unwrap());
            let result = rx.recv_timeout(Duration::from_secs(1));
            drop(guard);
            worker.join().unwrap();
            assert_eq!(
                result,
                Ok(Err(HostError::Rejected)),
                "lane {lane} must refuse before acquiring anything"
            );
            let state = actor.handle.shared.lock().unwrap();
            assert_eq!(
                state.work.len() + state.finance.len() + state.editor.len(),
                0
            );
            assert_eq!(actor.handle.accounting().0, 1);
        }
    }
    #[test]
    fn channel_admission_reports_closed_and_poisoned_host_without_retryable_claims() {
        for lane in 0..3 {
            let (closed_host, _ui, _frames) = actor();
            closed_host.handle.shared.lock().unwrap().closed = true;
            assert_eq!(
                admit_test_channel(&closed_host.handle, lane),
                Err(HostError::Disconnected)
            );
            let (poisoned, _ui, _frames) = actor();
            let shared = poisoned.handle.shared.clone();
            let _ = thread::spawn(move || {
                let _guard = shared.lock().unwrap();
                panic!("intentional admission state poison");
            })
            .join();
            assert_eq!(
                admit_test_channel(&poisoned.handle, lane),
                Err(HostError::UnknownOutcome)
            );
        }
    }
    #[test]
    fn channel_admission_prunes_only_settled_work_owners_on_actor_turns() {
        let (mut actor, _ui, frames) = actor();
        for _ in 0..40 {
            let work = actor.handle.new_work_channel().unwrap();
            drop(work);
            actor.dispatch().unwrap();
            assert!(actor.handle.shared.lock().unwrap().work.is_empty());
        }
        let work = actor.handle.new_work_channel().unwrap();
        work.try_request(serde_json::from_value(json!({"method":"work.item.command","params":{"type":"rename","itemId":"item","expectedRevision":0,"title":"Retain pending owner"}})).unwrap()).unwrap();
        actor.dispatch().unwrap();
        let request = frames.lock().unwrap()[0].clone();
        drop(work);
        actor.dispatch().unwrap();
        assert_eq!(actor.handle.shared.lock().unwrap().work.len(), 1);
        actor.accept(json!({"protocol":2,"generation":"generation","kind":"domain.response","domain":"work","requestId":request["requestId"],"method":"work.item.command","result":{"revision":1}})).unwrap();
        actor.dispatch().unwrap();
        assert!(actor.handle.shared.lock().unwrap().work.is_empty());
        assert_eq!(frames.lock().unwrap().len(), 1);
    }
    #[test]
    fn failed_second_work_channel_reaps_first_on_actor_turn() {
        let (mut actor, _ui, _frames) = actor();
        let existing: Vec<_> = (0..30)
            .map(|_| actor.handle.new_work_channel().unwrap())
            .collect();
        let jobs = actor.handle.new_work_channel().unwrap();
        let mailbox = actor
            .handle
            .shared
            .lock()
            .unwrap()
            .work
            .last()
            .unwrap()
            .mailbox_for_test();
        let handle = actor.handle.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        let (result, worker) = mailbox.hold(|| {
            let worker = thread::spawn(move || {
                let rejected = matches!(handle.new_work_channel(), Err(HostError::Rejected));
                drop(jobs);
                tx.send(rejected).unwrap();
            });
            let result = rx.recv_timeout(Duration::from_secs(1));
            actor.dispatch().unwrap();
            assert_eq!(actor.handle.shared.lock().unwrap().work.len(), 31);
            (result, worker)
        });
        worker.join().unwrap();
        assert_eq!(
            result,
            Ok(true),
            "refusal unwind must finish while first mailbox is held"
        );
        actor.dispatch().unwrap();
        assert_eq!(actor.handle.shared.lock().unwrap().work.len(), 30);
        drop(existing);
        actor.dispatch().unwrap();
        assert!(actor.handle.shared.lock().unwrap().work.is_empty());
        assert_eq!(actor.handle.accounting().0, 1);
    }
    #[test]
    fn startup_channel_admission_waits_off_ui_and_creates_exactly_once() {
        let (mut actor, _ui, _frames) = actor();
        let guard = actor.handle.shared.lock().unwrap();
        let handle = actor.handle.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        let worker = thread::spawn(move || {
            assert!(tx
                .send(handle.new_work_channel_for_startup(Duration::from_secs(2)))
                .is_ok())
        });
        assert!(matches!(
            rx.recv_timeout(Duration::from_millis(20)),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout)
        ));
        drop(guard);
        let work = rx.recv_timeout(Duration::from_secs(2)).unwrap().unwrap();
        worker.join().unwrap();
        assert_eq!(actor.handle.shared.lock().unwrap().work.len(), 1);
        assert_eq!(actor.handle.accounting().0, 1);
        drop(work);
        actor.dispatch().unwrap();
        assert!(actor.handle.shared.lock().unwrap().work.is_empty());
    }
    #[test]
    fn startup_channel_admission_times_out_without_creating_or_retrying_capacity() {
        let (actor, _ui, _frames) = actor();
        let guard = actor.handle.shared.lock().unwrap();
        let handle = actor.handle.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        let worker = thread::spawn(move || {
            tx.send(
                handle
                    .new_work_channel_for_startup(Duration::from_millis(10))
                    .map(|_| ()),
            )
            .unwrap()
        });
        let result = rx.recv_timeout(Duration::from_secs(2));
        drop(guard);
        worker.join().unwrap();
        assert_eq!(result, Ok(Err(HostError::Rejected)));
        assert!(actor.handle.shared.lock().unwrap().work.is_empty());
        let mut owners = Vec::new();
        for _ in 0..31 {
            owners.push(actor.handle.new_work_channel().unwrap());
        }
        let before = Instant::now();
        assert!(matches!(
            actor
                .handle
                .new_work_channel_for_startup(Duration::from_secs(8)),
            Err(HostError::Rejected)
        ));
        assert!(
            before.elapsed() < Duration::from_secs(1),
            "known capacity is terminal for startup admission"
        );
        assert_eq!(actor.handle.shared.lock().unwrap().work.len(), 31);
        drop(owners);
    }

    // Synthetic tests use this actual Actor module; no production constructor.
    include!("host_history_synthetic_tests.rs");
    // Real synthetic source paired test; no production admission.
    include!("host_history_paired_tests.rs");
    include!("host_idle_measurement_tests.rs");
    // Controlled frames through the real actor/decoder/ACK, not a live broker claim.
    #[test]
    fn measurement_history_refresh_waits_for_new_observe_and_matching_ack() {
        let (mut actor, incoming, writes)=history_actor();
        let admission=MeasurementHistoryAdmission{source_owner_id:"source".into(),source_generation:"generation".into(),project_id:"project-a".into(),task_id:"task-a".into()};
        actor.measurement_history=Some(admission.clone());
        actor.handle.shared.lock().unwrap().ready=true;
        actor.h3_begin_measurement_bind(&admission).unwrap();
        let frame=writes.lock().unwrap().last().unwrap().clone();
        let bind:Value=serde_json::from_slice(&frame[4..]).unwrap();
        let target=json!({"projectId":"project-a","taskId":"task-a"});
        let stamp=json!({"status":"current","storeGeneration":H3_STORE,"taskId":"task-a","taskRevision":0,"databaseEpoch":0});
        let lease=json!({"leaseId":H3_LEASE,"sourceOwnerEpoch":"22222222-2222-4222-8222-222222222222","storeGeneration":H3_STORE,"targets":[target.clone()]});
        h3_push(&incoming,&json!({"protocol":2,"generation":"generation","contract":"native-code-history-v1","endpointVersion":1,"kind":"history.native.response","domain":"code-history","requestId":bind["requestId"],"method":"bind","result":{"lease":lease,"sourceSerial":"1","observations":[{"target":target,"historyRevision":stamp}]}}));
        actor.pump().unwrap();actor.pump().unwrap();
        let ack:Value=serde_json::from_slice(&writes.lock().unwrap().last().unwrap()[4..]).unwrap();
        assert_eq!(ack["method"],"ack");
        h3_push(&incoming,&json!({"protocol":2,"generation":"generation","contract":"native-code-history-v1","endpointVersion":1,"kind":"history.native.response","domain":"code-history","leaseId":H3_LEASE,"requestId":ack["requestId"],"method":"ack","result":{"acknowledgedSourceSerial":"1"}}));
        actor.pump().unwrap();actor.pump().unwrap();
        let old=actor.handle.measurement_history_snapshot().unwrap().unwrap();
        let token=actor.handle.request_measurement_history_refresh().unwrap();
        assert!(actor.handle.request_measurement_history_refresh().is_err());
        assert!(actor.handle.measurement_history_refresh(token).unwrap().is_none());
        assert!(actor.handle.measurement_history_snapshot().unwrap().is_none());
        actor.pump().unwrap();
        let observe:Value=serde_json::from_slice(&writes.lock().unwrap().last().unwrap()[4..]).unwrap();
        assert_eq!(observe["method"],"observe");
        h3_push(&incoming,&json!({"protocol":2,"generation":"generation","contract":"native-code-history-v1","endpointVersion":1,"kind":"history.native.response","domain":"code-history","leaseId":H3_LEASE,"requestId":observe["requestId"],"method":"observe","result":{"sourceSerial":"2","codeRevision":"0","observations":[{"target":{"projectId":"project-a","taskId":"task-a"},"historyRevision":{"status":"current","storeGeneration":H3_STORE,"taskId":"task-a","taskRevision":0,"databaseEpoch":0}}]}}));
        actor.pump().unwrap();actor.pump().unwrap();
        assert!(actor.handle.measurement_history_refresh(token).unwrap().is_none(),"observe without ACK is not current proof");
        let ack:Value=serde_json::from_slice(&writes.lock().unwrap().last().unwrap()[4..]).unwrap();
        assert_eq!(ack["method"],"ack");
        h3_push(&incoming,&json!({"protocol":2,"generation":"generation","contract":"native-code-history-v1","endpointVersion":1,"kind":"history.native.response","domain":"code-history","leaseId":H3_LEASE,"requestId":ack["requestId"],"method":"ack","result":{"acknowledgedSourceSerial":"2"}}));
        actor.pump().unwrap();actor.pump().unwrap();
        let fresh=actor.handle.measurement_history_refresh(token).unwrap().expect("ACK releases refresh result");
        assert_eq!(fresh.lease_id,old.lease_id);assert_eq!(fresh.source_serial,2);assert!(fresh.barrier>old.barrier);
        assert!(actor.handle.measurement_history_refresh(token).is_err(),"result is single-use");
    }
    #[test]
    fn measurement_history_refresh_acknowledged_observe_survives_later_same_history_event() {
        let (mut actor, incoming, writes)=history_actor();
        let admission=MeasurementHistoryAdmission{source_owner_id:"source".into(),source_generation:"generation".into(),project_id:"project-a".into(),task_id:"task-a".into()};
        actor.measurement_history=Some(admission.clone());
        actor.handle.shared.lock().unwrap().ready=true;
        actor.h3_begin_measurement_bind(&admission).unwrap();
        let frame=writes.lock().unwrap().last().unwrap().clone();
        let bind:Value=serde_json::from_slice(&frame[4..]).unwrap();
        let target=json!({"projectId":"project-a","taskId":"task-a"});
        let stamp=json!({"status":"current","storeGeneration":H3_STORE,"taskId":"task-a","taskRevision":0,"databaseEpoch":0});
        let lease=json!({"leaseId":H3_LEASE,"sourceOwnerEpoch":"22222222-2222-4222-8222-222222222222","storeGeneration":H3_STORE,"targets":[target.clone()]});
        h3_push(&incoming,&json!({"protocol":2,"generation":"generation","contract":"native-code-history-v1","endpointVersion":1,"kind":"history.native.response","domain":"code-history","requestId":bind["requestId"],"method":"bind","result":{"lease":lease,"sourceSerial":"1","observations":[{"target":target,"historyRevision":stamp}]}}));
        actor.pump().unwrap();actor.pump().unwrap();
        let ack:Value=serde_json::from_slice(&writes.lock().unwrap().last().unwrap()[4..]).unwrap();
        assert_eq!(ack["method"],"ack");
        h3_push(&incoming,&json!({"protocol":2,"generation":"generation","contract":"native-code-history-v1","endpointVersion":1,"kind":"history.native.response","domain":"code-history","leaseId":H3_LEASE,"requestId":ack["requestId"],"method":"ack","result":{"acknowledgedSourceSerial":"1"}}));
        actor.pump().unwrap();actor.pump().unwrap();
        let old=actor.handle.measurement_history_snapshot().unwrap().unwrap();
        let token=actor.handle.request_measurement_history_refresh().unwrap();
        assert!(actor.handle.request_measurement_history_refresh().is_err());
        assert!(actor.handle.measurement_history_refresh(token).unwrap().is_none());
        assert!(actor.handle.measurement_history_snapshot().unwrap().is_none());
        actor.pump().unwrap();
        let observe:Value=serde_json::from_slice(&writes.lock().unwrap().last().unwrap()[4..]).unwrap();
        assert_eq!(observe["method"],"observe");
        h3_push(&incoming,&json!({"protocol":2,"generation":"generation","contract":"native-code-history-v1","endpointVersion":1,"kind":"history.native.response","domain":"code-history","leaseId":H3_LEASE,"requestId":observe["requestId"],"method":"observe","result":{"sourceSerial":"2","codeRevision":"0","observations":[{"target":{"projectId":"project-a","taskId":"task-a"},"historyRevision":{"status":"current","storeGeneration":H3_STORE,"taskId":"task-a","taskRevision":0,"databaseEpoch":0}}]}}));
        actor.pump().unwrap();actor.pump().unwrap();
        assert!(actor.handle.measurement_history_refresh(token).unwrap().is_none(),"observe without ACK is not current proof");
        let ack:Value=serde_json::from_slice(&writes.lock().unwrap().last().unwrap()[4..]).unwrap();
        assert_eq!(ack["method"],"ack");
        // This is the actual decoder/ACK drive ordering: a newer unrelated
        // Code publication can queue another H3 observation before ACK 2.
        h3_push(&incoming,&h3_event(3));actor.pump().unwrap();
        h3_push(&incoming,&json!({"protocol":2,"generation":"generation","contract":"native-code-history-v1","endpointVersion":1,"kind":"history.native.response","domain":"code-history","leaseId":H3_LEASE,"requestId":ack["requestId"],"method":"ack","result":{"acknowledgedSourceSerial":"2"}}));
        actor.pump().unwrap();actor.pump().unwrap();
        let fresh=actor.handle.measurement_history_refresh(token).unwrap().expect("ACK releases refresh result");
        assert_eq!(fresh.lease_id,old.lease_id);assert_eq!(fresh.source_serial,2);assert!(fresh.barrier>old.barrier);
        assert!(actor.handle.measurement_history_refresh(token).is_err(),"result is single-use");
    }
    #[test]
    fn measurement_history_refresh_issues_observe_ahead_of_queued_ack() {
        let (mut actor, incoming, writes)=history_actor();
        let admission=MeasurementHistoryAdmission{source_owner_id:"source".into(),source_generation:"generation".into(),project_id:"project-a".into(),task_id:"task-a".into()};
        actor.measurement_history=Some(admission.clone());
        actor.handle.shared.lock().unwrap().ready=true;
        actor.h3_begin_measurement_bind(&admission).unwrap();
        let frame=writes.lock().unwrap().last().unwrap().clone();
        let bind:Value=serde_json::from_slice(&frame[4..]).unwrap();
        let target=json!({"projectId":"project-a","taskId":"task-a"});
        let stamp=json!({"status":"current","storeGeneration":H3_STORE,"taskId":"task-a","taskRevision":0,"databaseEpoch":0});
        let lease=json!({"leaseId":H3_LEASE,"sourceOwnerEpoch":"22222222-2222-4222-8222-222222222222","storeGeneration":H3_STORE,"targets":[target.clone()]});
        h3_push(&incoming,&json!({"protocol":2,"generation":"generation","contract":"native-code-history-v1","endpointVersion":1,"kind":"history.native.response","domain":"code-history","requestId":bind["requestId"],"method":"bind","result":{"lease":lease,"sourceSerial":"1","observations":[{"target":target,"historyRevision":stamp}]}}));
        actor.pump().unwrap();actor.pump().unwrap();
        let ack:Value=serde_json::from_slice(&writes.lock().unwrap().last().unwrap()[4..]).unwrap();
        assert_eq!(ack["method"],"ack");
        h3_push(&incoming,&json!({"protocol":2,"generation":"generation","contract":"native-code-history-v1","endpointVersion":1,"kind":"history.native.response","domain":"code-history","leaseId":H3_LEASE,"requestId":ack["requestId"],"method":"ack","result":{"acknowledgedSourceSerial":"1"}}));
        actor.pump().unwrap();actor.pump().unwrap();
        let old=actor.handle.measurement_history_snapshot().unwrap().unwrap();
        h3_push(&incoming,&h3_event(2));actor.pump().unwrap();
        let token=actor.handle.request_measurement_history_refresh().unwrap();
        assert!(actor.handle.request_measurement_history_refresh().is_err());
        assert!(actor.handle.measurement_history_refresh(token).unwrap().is_none());
        assert!(actor.handle.measurement_history_snapshot().unwrap().is_none());
        actor.pump().unwrap();
        let observe:Value=serde_json::from_slice(&writes.lock().unwrap().last().unwrap()[4..]).unwrap();
        assert_eq!(observe["method"],"observe");
        assert_eq!(observe["params"]["codeWatermark"],true);
        h3_push(&incoming,&json!({"protocol":2,"generation":"generation","contract":"native-code-history-v1","endpointVersion":1,"kind":"history.native.response","domain":"code-history","leaseId":H3_LEASE,"requestId":observe["requestId"],"method":"observe","result":{"sourceSerial":"3","codeRevision":"0","observations":[{"target":{"projectId":"project-a","taskId":"task-a"},"historyRevision":{"status":"current","storeGeneration":H3_STORE,"taskId":"task-a","taskRevision":0,"databaseEpoch":0}}]}}));
        actor.pump().unwrap();actor.pump().unwrap();
        let observation_ack:Value=serde_json::from_slice(&writes.lock().unwrap().last().unwrap()[4..]).unwrap();
        assert_eq!(observation_ack["method"],"ack");
        assert_eq!(observation_ack["params"]["sourceSerial"],"3", "refresh ACK must not wait behind retained event 2");
        assert!(actor.handle.measurement_history_refresh(token).unwrap().is_none(), "observe alone is not proof");
        h3_push(&incoming,&json!({"protocol":2,"generation":"generation","contract":"native-code-history-v1","endpointVersion":1,"kind":"history.native.response","domain":"code-history","leaseId":H3_LEASE,"requestId":observation_ack["requestId"],"method":"ack","result":{"acknowledgedSourceSerial":"3"}}));
        actor.pump().unwrap();actor.pump().unwrap();
        let current=actor.handle.measurement_history_refresh(token).unwrap().expect("matching ACK required");
        assert_eq!(current.source_serial,3);assert_eq!(current.code_revision,Some(0));assert!(current.barrier>old.barrier);
        let older_ack:Value=serde_json::from_slice(&writes.lock().unwrap().last().unwrap()[4..]).unwrap();
        assert_eq!(older_ack["params"]["sourceSerial"],"2", "older event remains retained and is drained");
        h3_push(&incoming,&json!({"protocol":2,"generation":"generation","contract":"native-code-history-v1","endpointVersion":1,"kind":"history.native.response","domain":"code-history","leaseId":H3_LEASE,"requestId":older_ack["requestId"],"method":"ack","result":{"acknowledgedSourceSerial":"2"}}));
        actor.pump().unwrap();actor.pump().unwrap();
        assert_eq!(actor.handle.measurement_history_snapshot().unwrap().unwrap().source_serial,3);
    }
    #[test]
    fn guarded_history_inflight_baseline_is_fenced_on_expiry_and_transport_failure() {
        let (handle,_)=inflight_guard_fixture();
        assert!(handle.measurement_history_baseline().unwrap().is_some());
        assert!(handle.measurement_history_causal_snapshot().unwrap().is_some());
        { let mut state=handle.shared.lock().unwrap();state.measurement_history_validating=true; }
        assert!(handle.measurement_history_baseline().unwrap().is_none(),"response validation is an atomic proof boundary");
        assert!(handle.measurement_history_causal_snapshot().unwrap().is_none());
        { let mut state=handle.shared.lock().unwrap();state.measurement_history_validating=false;state.measurement_refresh.as_mut().unwrap().deadline=Instant::now(); }
        assert!(handle.measurement_history_baseline().unwrap().is_none());
        assert!(handle.measurement_history_causal_snapshot().unwrap().is_none());
        assert!(matches!(handle.measurement_history_refresh(1),Err(HostError::UnknownOutcome)));
    }
    #[test]
    fn guarded_history_inflight_refresh_allows_real_actor_page_admission_and_forced_ack() {
        use crate::code_context::CodeContextView;
        use musebench_core::model::{ChatCache,PageKind};
        let (mut actor,incoming,writes)=history_actor();
        let admission=MeasurementHistoryAdmission{source_owner_id:"source".into(),source_generation:"generation".into(),project_id:"project-a".into(),task_id:"task-a".into()};
        actor.measurement_history=Some(admission.clone());actor.handle.shared.lock().unwrap().ready=true;
        actor.h3_begin_measurement_bind(&admission).unwrap();
        let bind:Value=serde_json::from_slice(&writes.lock().unwrap().last().unwrap()[4..]).unwrap();
        let target=json!({"projectId":"project-a","taskId":"task-a"});
        let stamp=json!({"status":"current","storeGeneration":H3_STORE,"taskId":"task-a","taskRevision":0,"databaseEpoch":0});
        let lease=json!({"leaseId":H3_LEASE,"sourceOwnerEpoch":"22222222-2222-4222-8222-222222222222","storeGeneration":H3_STORE,"targets":[target.clone()]});
        h3_push(&incoming,&json!({"protocol":2,"generation":"generation","contract":"native-code-history-v1","endpointVersion":1,"kind":"history.native.response","domain":"code-history","requestId":bind["requestId"],"method":"bind","result":{"lease":lease,"sourceSerial":"1","observations":[{"target":target,"historyRevision":stamp}]}}));
        actor.pump().unwrap();actor.pump().unwrap();
        let ack:Value=serde_json::from_slice(&writes.lock().unwrap().last().unwrap()[4..]).unwrap();
        h3_push(&incoming,&json!({"protocol":2,"generation":"generation","contract":"native-code-history-v1","endpointVersion":1,"kind":"history.native.response","domain":"code-history","leaseId":H3_LEASE,"requestId":ack["requestId"],"method":"ack","result":{"acknowledgedSourceSerial":"1"}}));
        actor.pump().unwrap();actor.pump().unwrap();
        let baseline=actor.handle.measurement_history_snapshot().unwrap().unwrap();
        let token=actor.handle.request_measurement_history_refresh().unwrap();actor.pump().unwrap();
        let observe:Value=serde_json::from_slice(&writes.lock().unwrap().last().unwrap()[4..]).unwrap();assert_eq!(observe["method"],"observe");
        let mut cache=ChatCache::new("generation");cache.activate("task-a");
        let initial=cache.begin_page(PageKind::Latest).unwrap();
        let page: musebench_core::protocol::HistoryPage=serde_json::from_value(json!({"messages":[{"id":"newest","role":"user","at":"now","textPreview":"saved","previewIncomplete":false,"captureTruncated":false,"bodyRef":"body","attachments":[]}],"nextCursor":"older","coverage":"app-received","total":10000})).unwrap();
        cache.apply_page("task-a",&initial,page).unwrap();
        // Ten source publications, representing 100ms ticks, pass through the
        // real decoder and Code invalidation mailbox while observe is pending.
        for revision in 1..=10u64 {
            let mut event=h3_event(revision+1);event["cause"]=json!({"kind":"code-event","codeRevision":revision.to_string(),"resync":true});
            h3_push(&incoming,&event);actor.pump().unwrap();
            h3_push(&incoming,&json!({"protocol":2,"generation":"generation","kind":"state.invalidated","domain":"code","revision":revision.to_string(),"changedTaskIds":[],"resync":true}));actor.pump().unwrap();
            let applied=actor.handle.take_invalidation().expect("real actor invalidation").revision.0;assert_eq!(applied,revision);
            let live=actor.handle.measurement_history_baseline().unwrap().expect("ACKed baseline retained while refresh pending");
            let causal=actor.handle.measurement_history_causal_snapshot().unwrap().expect("real decoded causal event");
            assert!(CodeContextView::measurement_causal_covers(&live,&causal,applied,0,0));
            if revision==5 { assert!(cache.begin_page(PageKind::Prepend).is_ok(),"logical prepend admits during real actor traffic"); }
            assert!(!CodeContextView::measurement_causal_covers(&live,&causal,applied,1,0),"forced barrier cannot use event before its own ACK");
        }
        assert!(actor.handle.measurement_history_refresh(token).unwrap().is_none());
        h3_push(&incoming,&json!({"protocol":2,"generation":"generation","contract":"native-code-history-v1","endpointVersion":1,"kind":"history.native.response","domain":"code-history","leaseId":H3_LEASE,"requestId":observe["requestId"],"method":"observe","result":{"sourceSerial":"12","codeRevision":"10","observations":[{"target":{"projectId":"project-a","taskId":"task-a"},"historyRevision":{"status":"current","storeGeneration":H3_STORE,"taskId":"task-a","taskRevision":0,"databaseEpoch":0}}]}}));
        actor.pump().unwrap();actor.pump().unwrap();
        let ack:Value=serde_json::from_slice(&writes.lock().unwrap().last().unwrap()[4..]).unwrap();assert_eq!(ack["params"]["sourceSerial"],"12");
        assert!(actor.handle.measurement_history_refresh(token).unwrap().is_none(),"forced barrier needs exact source ACK");
        h3_push(&incoming,&json!({"protocol":2,"generation":"generation","contract":"native-code-history-v1","endpointVersion":1,"kind":"history.native.response","domain":"code-history","leaseId":H3_LEASE,"requestId":ack["requestId"],"method":"ack","result":{"acknowledgedSourceSerial":"12"}}));
        actor.pump().unwrap();actor.pump().unwrap();let confirmed=actor.handle.measurement_history_refresh(token).unwrap().expect("first ACK confirmed");
        assert_eq!(confirmed.revision,baseline.revision);assert_eq!(confirmed.lease_id,baseline.lease_id);
        // Drain the already dispatched older event ACK, then issue a new
        // observe after the final barrier (the earlier one cannot satisfy it).
        let older:Value=serde_json::from_slice(&writes.lock().unwrap().last().unwrap()[4..]).unwrap();assert_eq!(older["params"]["sourceSerial"],"2");
        h3_push(&incoming,&json!({"protocol":2,"generation":"generation","contract":"native-code-history-v1","endpointVersion":1,"kind":"history.native.response","domain":"code-history","leaseId":H3_LEASE,"requestId":older["requestId"],"method":"ack","result":{"acknowledgedSourceSerial":"2"}}));actor.pump().unwrap();
        let forced=actor.handle.request_measurement_history_refresh().unwrap();actor.pump().unwrap();
        let final_observe:Value=serde_json::from_slice(&writes.lock().unwrap().last().unwrap()[4..]).unwrap();assert_eq!(final_observe["method"],"observe");
        let mut event=h3_event(13);event["cause"]=json!({"kind":"code-event","codeRevision":"11","resync":true});h3_push(&incoming,&event);actor.pump().unwrap();
        let causal=actor.handle.measurement_history_causal_snapshot().unwrap().unwrap();
        assert!(!CodeContextView::measurement_causal_covers(&confirmed,&causal,11,1,0),"a post-barrier observation is still unacknowledged");
        h3_push(&incoming,&json!({"protocol":2,"generation":"generation","contract":"native-code-history-v1","endpointVersion":1,"kind":"history.native.response","domain":"code-history","leaseId":H3_LEASE,"requestId":final_observe["requestId"],"method":"observe","result":{"sourceSerial":"14","codeRevision":"11","observations":[{"target":{"projectId":"project-a","taskId":"task-a"},"historyRevision":{"status":"current","storeGeneration":H3_STORE,"taskId":"task-a","taskRevision":0,"databaseEpoch":0}}]}}));
        actor.pump().unwrap();actor.pump().unwrap();let final_ack:Value=serde_json::from_slice(&writes.lock().unwrap().last().unwrap()[4..]).unwrap();assert_eq!(final_ack["params"]["sourceSerial"],"14");
        assert!(actor.handle.measurement_history_refresh(forced).unwrap().is_none());
        h3_push(&incoming,&json!({"protocol":2,"generation":"generation","contract":"native-code-history-v1","endpointVersion":1,"kind":"history.native.response","domain":"code-history","leaseId":H3_LEASE,"requestId":final_ack["requestId"],"method":"ack","result":{"acknowledgedSourceSerial":"14"}}));actor.pump().unwrap();actor.pump().unwrap();
        let final_baseline=actor.handle.measurement_history_refresh(forced).unwrap().expect("post-barrier exact ACK required");
        let mut event=h3_event(15);event["cause"]=json!({"kind":"code-event","codeRevision":"12","resync":true});h3_push(&incoming,&event);actor.pump().unwrap();
        let causal=actor.handle.measurement_history_causal_snapshot().unwrap().unwrap();
        assert!(CodeContextView::measurement_causal_covers(&final_baseline,&causal,12,1,1));
        assert!(cache.begin_page(PageKind::Prepend).is_ok(),"logical prepend admits after forced ACK");
        let pending=actor.handle.request_measurement_history_refresh().unwrap();
        actor.h3_fixture_transport_failure();assert!(actor.handle.measurement_history_baseline().unwrap().is_none());
        assert!(actor.handle.measurement_history_causal_snapshot().unwrap().is_none());
        assert!(matches!(actor.handle.measurement_history_refresh(pending),Err(HostError::UnknownOutcome)));
    }
    #[test]
    fn guarded_history_causal_event_requires_acked_baseline_and_fences_changed_history() {
        let (mut actor,incoming,writes)=history_actor();
        let admission=MeasurementHistoryAdmission{source_owner_id:"source".into(),source_generation:"generation".into(),project_id:"project-a".into(),task_id:"task-a".into()};
        actor.measurement_history=Some(admission.clone());actor.handle.shared.lock().unwrap().ready=true;
        actor.h3_begin_measurement_bind(&admission).unwrap();
        let bind:Value=serde_json::from_slice(&writes.lock().unwrap().last().unwrap()[4..]).unwrap();
        let target=json!({"projectId":"project-a","taskId":"task-a"});
        let stamp=json!({"status":"current","storeGeneration":H3_STORE,"taskId":"task-a","taskRevision":0,"databaseEpoch":0});
        let lease=json!({"leaseId":H3_LEASE,"sourceOwnerEpoch":"22222222-2222-4222-8222-222222222222","storeGeneration":H3_STORE,"targets":[target.clone()]});
        h3_push(&incoming,&json!({"protocol":2,"generation":"generation","contract":"native-code-history-v1","endpointVersion":1,"kind":"history.native.response","domain":"code-history","requestId":bind["requestId"],"method":"bind","result":{"lease":lease,"sourceSerial":"1","observations":[{"target":target,"historyRevision":stamp}]}}));
        actor.pump().unwrap();actor.pump().unwrap();
        assert!(actor.handle.measurement_history_causal_snapshot().unwrap().is_none(),"unacknowledged bind is not a baseline");
        let ack:Value=serde_json::from_slice(&writes.lock().unwrap().last().unwrap()[4..]).unwrap();
        h3_push(&incoming,&json!({"protocol":2,"generation":"generation","contract":"native-code-history-v1","endpointVersion":1,"kind":"history.native.response","domain":"code-history","leaseId":H3_LEASE,"requestId":ack["requestId"],"method":"ack","result":{"acknowledgedSourceSerial":"1"}}));
        actor.pump().unwrap();actor.pump().unwrap();
        let mut event=h3_event(2);event["cause"]=json!({"kind":"code-event","codeRevision":"42","resync":true});
        h3_push(&incoming,&event);actor.pump().unwrap();
        let evidence=actor.handle.measurement_history_causal_snapshot().unwrap().expect("actual same-source event");
        assert_eq!(evidence.source_serial,2);assert_eq!(evidence.code_revision,Some(42));
        // Drive the ACK request with serial 2 still on the wire. Its pending
        // frame cannot publish serial 2 as an exact snapshot or erase serial 1.
        actor.pump().unwrap();
        assert!(actor.handle.measurement_history_snapshot().unwrap().is_none());
        assert_eq!(actor.handle.measurement_history_baseline().unwrap().unwrap().source_serial,1);
        let refresh=actor.handle.request_measurement_history_refresh().expect("retain the acknowledged observation during event traffic");
        assert!(actor.handle.measurement_history_refresh(refresh).unwrap().is_none());
        let mut changed=h3_event(3);changed["cause"]=json!({"kind":"code-event","codeRevision":"43","resync":true});changed["observations"][0]["historyRevision"]["taskRevision"]=json!(1);
        h3_push(&incoming,&changed);actor.pump().unwrap();
        assert!(actor.handle.measurement_history_causal_snapshot().unwrap().is_none(),"changed history must fence causal continuation");
        assert!(actor.handle.measurement_history_snapshot().unwrap().is_none());
        assert!(actor.handle.measurement_history_baseline().unwrap().is_none());
        assert!(matches!(actor.handle.measurement_history_refresh(refresh),Err(HostError::UnknownOutcome)));
    }
    #[test]
    fn measurement_history_refresh_sticky_when_changed_then_original_before_ack() {
        let (mut actor, incoming, writes)=history_actor();
        let admission=MeasurementHistoryAdmission{source_owner_id:"source".into(),source_generation:"generation".into(),project_id:"project-a".into(),task_id:"task-a".into()};
        actor.measurement_history=Some(admission.clone());
        actor.handle.shared.lock().unwrap().ready=true;
        actor.h3_begin_measurement_bind(&admission).unwrap();
        let frame=writes.lock().unwrap().last().unwrap().clone();
        let bind:Value=serde_json::from_slice(&frame[4..]).unwrap();
        let target=json!({"projectId":"project-a","taskId":"task-a"});
        let stamp=json!({"status":"current","storeGeneration":H3_STORE,"taskId":"task-a","taskRevision":0,"databaseEpoch":0});
        let lease=json!({"leaseId":H3_LEASE,"sourceOwnerEpoch":"22222222-2222-4222-8222-222222222222","storeGeneration":H3_STORE,"targets":[target.clone()]});
        h3_push(&incoming,&json!({"protocol":2,"generation":"generation","contract":"native-code-history-v1","endpointVersion":1,"kind":"history.native.response","domain":"code-history","requestId":bind["requestId"],"method":"bind","result":{"lease":lease,"sourceSerial":"1","observations":[{"target":target,"historyRevision":stamp}]}}));
        actor.pump().unwrap();actor.pump().unwrap();
        let ack:Value=serde_json::from_slice(&writes.lock().unwrap().last().unwrap()[4..]).unwrap();
        assert_eq!(ack["method"],"ack");
        h3_push(&incoming,&json!({"protocol":2,"generation":"generation","contract":"native-code-history-v1","endpointVersion":1,"kind":"history.native.response","domain":"code-history","leaseId":H3_LEASE,"requestId":ack["requestId"],"method":"ack","result":{"acknowledgedSourceSerial":"1"}}));
        actor.pump().unwrap();actor.pump().unwrap();
        let old=actor.handle.measurement_history_snapshot().unwrap().unwrap();
        let token=actor.handle.request_measurement_history_refresh().unwrap();
        assert!(actor.handle.request_measurement_history_refresh().is_err());
        assert!(actor.handle.measurement_history_refresh(token).unwrap().is_none());
        assert!(actor.handle.measurement_history_snapshot().unwrap().is_none());
        actor.pump().unwrap();
        let observe:Value=serde_json::from_slice(&writes.lock().unwrap().last().unwrap()[4..]).unwrap();
        assert_eq!(observe["method"],"observe");
        h3_push(&incoming,&json!({"protocol":2,"generation":"generation","contract":"native-code-history-v1","endpointVersion":1,"kind":"history.native.response","domain":"code-history","leaseId":H3_LEASE,"requestId":observe["requestId"],"method":"observe","result":{"sourceSerial":"2","codeRevision":"0","observations":[{"target":{"projectId":"project-a","taskId":"task-a"},"historyRevision":{"status":"current","storeGeneration":H3_STORE,"taskId":"task-a","taskRevision":0,"databaseEpoch":0}}]}}));
        actor.pump().unwrap();actor.pump().unwrap();
        assert!(actor.handle.measurement_history_refresh(token).unwrap().is_none(),"observe without ACK is not current proof");
        let ack:Value=serde_json::from_slice(&writes.lock().unwrap().last().unwrap()[4..]).unwrap();
        assert_eq!(ack["method"],"ack");
        // This is the actual decoder/ACK drive ordering: a newer unrelated
        // Code publication can queue another H3 observation before ACK 2.
        let mut changed=h3_event(3); changed["observations"][0]["historyRevision"]["taskRevision"]=json!(1);
        h3_push(&incoming,&changed);actor.pump().unwrap();
        assert!(actor.handle.measurement_history_refresh(token).is_err(), "changed history fences immediately");
        h3_push(&incoming,&h3_event(4));
        let _ = actor.pump(); // A strict decoder may itself reject the rollback.
        assert!(actor.handle.measurement_history_refresh(token).is_err(), "returning to the original stamp cannot clear the fence");
        let _ = (old, ack);
    }
    #[test]
    fn measurement_history_refresh_rejects_newer_wrong_lease_before_ack() {
        let (mut actor, incoming, writes)=history_actor();
        let admission=MeasurementHistoryAdmission{source_owner_id:"source".into(),source_generation:"generation".into(),project_id:"project-a".into(),task_id:"task-a".into()};
        actor.measurement_history=Some(admission.clone());
        actor.handle.shared.lock().unwrap().ready=true;
        actor.h3_begin_measurement_bind(&admission).unwrap();
        let frame=writes.lock().unwrap().last().unwrap().clone();
        let bind:Value=serde_json::from_slice(&frame[4..]).unwrap();
        let target=json!({"projectId":"project-a","taskId":"task-a"});
        let stamp=json!({"status":"current","storeGeneration":H3_STORE,"taskId":"task-a","taskRevision":0,"databaseEpoch":0});
        let lease=json!({"leaseId":H3_LEASE,"sourceOwnerEpoch":"22222222-2222-4222-8222-222222222222","storeGeneration":H3_STORE,"targets":[target.clone()]});
        h3_push(&incoming,&json!({"protocol":2,"generation":"generation","contract":"native-code-history-v1","endpointVersion":1,"kind":"history.native.response","domain":"code-history","requestId":bind["requestId"],"method":"bind","result":{"lease":lease,"sourceSerial":"1","observations":[{"target":target,"historyRevision":stamp}]}}));
        actor.pump().unwrap();actor.pump().unwrap();
        let ack:Value=serde_json::from_slice(&writes.lock().unwrap().last().unwrap()[4..]).unwrap();
        assert_eq!(ack["method"],"ack");
        h3_push(&incoming,&json!({"protocol":2,"generation":"generation","contract":"native-code-history-v1","endpointVersion":1,"kind":"history.native.response","domain":"code-history","leaseId":H3_LEASE,"requestId":ack["requestId"],"method":"ack","result":{"acknowledgedSourceSerial":"1"}}));
        actor.pump().unwrap();actor.pump().unwrap();
        let old=actor.handle.measurement_history_snapshot().unwrap().unwrap();
        let token=actor.handle.request_measurement_history_refresh().unwrap();
        assert!(actor.handle.request_measurement_history_refresh().is_err());
        assert!(actor.handle.measurement_history_refresh(token).unwrap().is_none());
        assert!(actor.handle.measurement_history_snapshot().unwrap().is_none());
        actor.pump().unwrap();
        let observe:Value=serde_json::from_slice(&writes.lock().unwrap().last().unwrap()[4..]).unwrap();
        assert_eq!(observe["method"],"observe");
        h3_push(&incoming,&json!({"protocol":2,"generation":"generation","contract":"native-code-history-v1","endpointVersion":1,"kind":"history.native.response","domain":"code-history","leaseId":H3_LEASE,"requestId":observe["requestId"],"method":"observe","result":{"sourceSerial":"2","codeRevision":"0","observations":[{"target":{"projectId":"project-a","taskId":"task-a"},"historyRevision":{"status":"current","storeGeneration":H3_STORE,"taskId":"task-a","taskRevision":0,"databaseEpoch":0}}]}}));
        actor.pump().unwrap();actor.pump().unwrap();
        assert!(actor.handle.measurement_history_refresh(token).unwrap().is_none(),"observe without ACK is not current proof");
        let ack:Value=serde_json::from_slice(&writes.lock().unwrap().last().unwrap()[4..]).unwrap();
        assert_eq!(ack["method"],"ack");
        // This is the actual decoder/ACK drive ordering: a newer unrelated
        // Code publication can queue another H3 observation before ACK 2.
        let mut wrong=h3_event(3); wrong["leaseId"]=json!("99999999-9999-4999-8999-999999999999");
        h3_push(&incoming,&wrong);
        assert!(actor.pump().is_err(), "a different lease must fence before ACK");
        let _ = (old, token, ack);
    }
    struct FakePipe {
        frames: Arc<Mutex<Vec<Value>>>,
        disconnected: bool,
    }
    impl Pipe for FakePipe {
        fn write(&mut self, frame: &[u8]) -> Result<(), HostError> {
            self.frames
                .lock()
                .unwrap()
                .push(serde_json::from_slice(&frame[4..]).unwrap());
            Ok(())
        }
        fn read(&mut self, _: Duration) -> Result<Option<Vec<u8>>, HostError> {
            if self.disconnected {
                Err(HostError::Disconnected)
            } else {
                Ok(None)
            }
        }
        fn confirm_normal_exit(&mut self) -> Result<(), HostError> {
            Ok(())
        }
        fn abort_fenced(&mut self) {}
    }
    fn actor() -> (Actor, app_control::UiRequests, Arc<Mutex<Vec<Value>>>) {
        let handle = HostHandle::new("generation".into()).unwrap();
        handle.shared.lock().unwrap().ready = true;
        handle.published.fetch_or(HOST_READY, Ordering::Release);
        let lifecycle = handle.budget.try_reserve(LIFECYCLE_BYTES).unwrap();
        let (control, ui) = app_control::channel("generation".into());
        let frames = Arc::new(Mutex::new(vec![]));
        let actor = Actor::new(
            Box::new(FakePipe {
                frames: frames.clone(),
                disconnected: false,
            }),
            handle,
            control,
            lifecycle,
            "generation".into(),
        )
        .unwrap();
        (actor, ui, frames)
    }
    // Reuse the existing real Actor fixture, but disconnect its pipe at hello.
    // This is a terminal-state fixture, never proof of process cleanup.
    pub(crate) fn disconnected_before_hello() -> HostHandle {
        let (mut actor, _ui, frames) = actor();
        actor.handle.shared.lock().unwrap().ready = false;
        actor.handle.published.store(0, Ordering::Release);
        actor.pipe = Box::new(FakePipe {
            frames: frames.clone(),
            disconnected: true,
        });
        let handle = actor.handle.clone();
        let cleanup = actor.run();
        assert!(!cleanup.fully_confirmed());
        assert!(handle.is_closed());
        assert!(!handle.is_ready());
        assert_eq!(frames.lock().unwrap().len(), 1);
        assert_eq!(frames.lock().unwrap()[0]["requestId"], "lifecycle-hello");
        handle
    }
    fn mutation() -> CodeOperation {
        serde_json::from_value(json!({"method":"code.memories.set","params":{"target":{"projectId":"p","taskId":"t"},"expected":{"selection":"opaque"},"text":"memory"}})).unwrap()
    }
    #[test]
    fn malformed_editor_mutation_receipts_retain_unknown_without_replay() {
        for field in [
            "generation",
            "domain",
            "kind",
            "requestId",
            "method",
            "extra",
            "error",
        ] {
            let (mut actor, _ui, frames) = actor();
            let editor = actor.handle.new_editor_channel().unwrap();
            editor
                .submit(crate::editor_service::EditorOperation::Register {
                    view_id: "owned-view".into(),
                    navigation_epoch: 1,
                    item_id: "item".into(),
                    methods: vec!["work.document.read".into()],
                    commands: vec![],
                })
                .unwrap();
            actor.dispatch().unwrap();
            let request = frames.lock().unwrap()[0].clone();
            let mut response = json!({"protocol":2,"generation":"generation","kind":"editor.native.response","domain":"editor","requestId":request["requestId"],"method":"register","result":{}});
            response[field] = json!("forged");
            assert!(actor.accept(response).is_err(), "{field}");
            actor.handle.finish();
            assert!(matches!(
                editor.poll().as_slice(),
                [crate::editor_service::EditorEvent::Completed {
                    result: Err(crate::editor_service::EditorServiceError::Unknown),
                    ..
                }]
            ));
            assert!(editor.poll().is_empty());
            actor.dispatch().unwrap();
            assert_eq!(frames.lock().unwrap().len(), 1);
        }
    }
    #[test]
    fn only_editor_flush_await_receives_the_sixty_one_second_deadline() {
        let (mut actor, _ui, frames) = actor();
        let editor = actor.handle.new_editor_channel().unwrap();
        editor
            .submit(crate::editor_service::EditorOperation::Register {
                view_id: "owned-view".into(),
                navigation_epoch: 1,
                item_id: "item".into(),
                methods: vec!["work.document.read".into()],
                commands: vec![],
            })
            .unwrap();
        actor.dispatch().unwrap();
        let registration = frames.lock().unwrap()[0].clone();
        actor.accept(json!({"protocol":2,"generation":"generation","kind":"editor.native.response","domain":"editor","requestId":registration["requestId"],"method":"register","result":{}})).unwrap();
        editor.poll();
        let source = musebench_core::editor::EditorSource {
            generation: "generation".into(),
            view_id: "owned-view".into(),
            navigation_epoch: 1,
            url: musebench_core::editor::EDITOR_DOCUMENT_URL.into(),
            top_frame: true,
        };
        editor
            .submit(crate::editor_service::EditorOperation::FlushAwait {
                source: (&source).into(),
                flush_id: "flush".into(),
            })
            .unwrap();
        editor
            .submit(crate::editor_service::EditorOperation::Lifecycle {
                source: (&source).into(),
            })
            .unwrap();
        actor.dispatch().unwrap();
        actor.dispatch().unwrap();
        let now = Instant::now();
        assert!(actor
            .editor_pending
            .values()
            .any(|p| p.method == "flushAwait"
                && p.deadline.duration_since(now) > Duration::from_secs(60)));
        assert!(actor.editor_pending.values().any(
            |p| p.method == "lifecycle" && p.deadline.duration_since(now) <= OPERATION_TIMEOUT
        ));
        for pending in actor.editor_pending.values_mut() {
            pending.deadline = now - Duration::from_secs(1);
        }
        let late = frames.lock().unwrap()[1].clone();
        assert!(actor.accept(json!({"protocol":2,"generation":"generation","kind":"editor.native.response","domain":"editor","requestId":late["requestId"],"method":"flushAwait","result":{"status":"confirmed","editSequence":0,"revision":0}})).is_err());
        assert!(actor.pump().is_err());
        actor.handle.finish();
        assert!(editor.poll().iter().any(|e| matches!(
            e,
            crate::editor_service::EditorEvent::Completed {
                result: Err(crate::editor_service::EditorServiceError::Unknown),
                ..
            }
        )));
    }
    #[test]
    fn refused_native_editor_preflight_reopens_only_editor_admission_and_keeps_lifecycle_slot() {
        let (mut actor, _ui, frames) = actor();
        let editor = actor.handle.new_editor_channel().unwrap();
        actor.handle.begin_editor_preflight().unwrap();
        assert!(actor.handle.poll_editor_preflight().is_none());
        actor.drive_editor_preflight().unwrap();
        assert!(matches!(
            editor.submit(editor_service::EditorOperation::ShutdownState {}),
            Err(EditorServiceError::Busy)
        ));
        let request = frames.lock().unwrap()[0].clone();
        assert_eq!(actor.handle.accounting().0, 1);
        actor.accept(json!({"protocol":2,"generation":"generation","kind":"editor.native.response","domain":"editor","requestId":request["requestId"],"method":"shutdownState","result":{"blocked":true}})).unwrap();
        assert_eq!(
            actor.handle.poll_editor_preflight(),
            Some(Err(HostError::Rejected))
        );
        assert!(actor.handle.poll_editor_preflight().is_none());
        assert!(actor.handle.is_ready());
        assert!(actor.handle.new_work_channel().is_ok());
        assert!(editor
            .submit(editor_service::EditorOperation::ShutdownState {})
            .is_ok());
        assert_eq!(actor.handle.accounting().0, 2);
    }
    #[test]
    fn unknown_native_preflight_keeps_original_fence_and_late_clean_cannot_replay_shutdown() {
        let (mut actor, _ui, frames) = actor();
        let editor = actor.handle.new_editor_channel().unwrap();
        actor.handle.begin_editor_preflight().unwrap();
        actor.drive_editor_preflight().unwrap();
        let request = frames.lock().unwrap()[0].clone();
        actor.accept(json!({"protocol":2,"generation":"generation","kind":"editor.native.response","domain":"editor","requestId":request["requestId"],"method":"shutdownState","result":{}})).unwrap();
        actor.accept(json!({"protocol":2,"generation":"generation","kind":"editor.native.response","domain":"editor","requestId":request["requestId"],"method":"shutdownState","result":{"blocked":false}})).unwrap();
        actor.drive_editor_preflight().unwrap();
        assert_eq!(frames.lock().unwrap().len(), 1);
        assert_eq!(
            actor.handle.poll_editor_preflight(),
            Some(Err(HostError::UnknownOutcome))
        );
        actor.handle.begin_editor_preflight().unwrap();
        assert_eq!(
            actor.handle.poll_editor_preflight(),
            Some(Err(HostError::UnknownOutcome))
        );
        assert!(matches!(
            actor.handle.shared.lock().unwrap().preflight,
            Some(Some(Err(HostError::UnknownOutcome)))
        ));
        assert!(matches!(
            editor.submit(editor_service::EditorOperation::ShutdownState {}),
            Err(EditorServiceError::Busy)
        ));
        assert!(actor.handle.new_editor_channel().is_err());
        assert!(actor
            .handle
            .submit(CodeOperation::CodeSnapshot(CodeSnapshotParams {}))
            .is_ok());
        assert!(!actor.handle.budget.is_closed());
    }
    #[test]
    fn clean_native_preflight_is_reused_after_root_stops_admission() {
        let (mut actor, _ui, frames) = actor();
        actor.handle.begin_editor_preflight().unwrap();
        actor.drive_editor_preflight().unwrap();
        let request = frames.lock().unwrap()[0].clone();
        actor.accept(json!({"protocol":2,"generation":"generation","kind":"editor.native.response","domain":"editor","requestId":request["requestId"],"method":"shutdownState","result":{"blocked":false}})).unwrap();
        assert_eq!(actor.handle.poll_editor_preflight(), Some(Ok(())));
        actor.handle.stop_admission();
        assert!(actor.handle.begin_editor_preflight().is_ok());
        assert_eq!(actor.handle.poll_editor_preflight(), Some(Ok(())));
        actor.drive_editor_preflight().unwrap();
        assert_eq!(frames.lock().unwrap().len(), 1);
    }
    #[test]
    fn native_preflight_begin_returns_undispatched_rejection_when_actor_mutex_is_busy() {
        let (actor, _ui, _frames) = actor();
        let guard = actor.handle.shared.lock().unwrap();
        let handle = actor.handle.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        let worker = thread::spawn(move || tx.send(handle.begin_editor_preflight()).unwrap());
        let response = rx.recv_timeout(Duration::from_secs(2));
        drop(guard);
        worker.join().unwrap();
        assert_eq!(response.unwrap(), Err(HostError::Rejected));
        assert!(actor.handle.poll_editor_preflight().is_none());
        assert!(!actor.handle.budget.is_closed());
    }
    #[test]
    fn code_invalidation_reaches_each_native_consumer_without_replaying_receipts() {
        let (mut actor, _ui, _) = actor();
        actor.negotiated = true;
        let projects = actor.handle.clone();
        let chat = actor.handle.clone();
        let review = actor.handle.clone();
        let event = |revision: &str| json!({"protocol":2,"generation":"generation","kind":"state.invalidated","domain":"code","revision":revision,"changedTaskIds":["task"],"resync":false});
        actor.accept(event("9007199254740993")).unwrap();
        assert_eq!(
            projects.take_invalidation().unwrap().revision.0,
            9007199254740993
        );
        assert_eq!(
            chat.take_invalidation()
                .expect("chat must receive the same invalidation")
                .revision
                .0,
            9007199254740993
        );
        assert!(projects.take_invalidation().is_none());
        actor.accept(event("9007199254740994")).unwrap();
        actor.accept(event("9007199254740995")).unwrap();
        let delayed = review.take_invalidation().expect("slow view must resync");
        assert_eq!(delayed.revision.0, 9007199254740995);
        assert!(delayed.resync);
        assert_eq!(
            chat.take_invalidation().unwrap().revision.0,
            9007199254740995
        );
        assert!(chat.take_invalidation().is_none());
        assert_eq!(
            actor.handle.accounting().0,
            1,
            "invalidation never creates a request receipt"
        );
    }
    #[test]
    fn malformed_finance_mutation_replies_are_sticky_unknown_without_replay() {
        for field in [
            "generation",
            "domain",
            "method",
            "requestId",
            "kind",
            "result",
            "extra",
        ] {
            let (mut actor, _ui, frames) = actor();
            let finance = actor.handle.new_finance_channel().unwrap();
            finance.try_request(serde_json::from_value(json!({"method":"finance.command","params":{"revision":0,"command":{"type":"forget"}}})).unwrap()).unwrap();
            actor.dispatch().unwrap();
            let request = frames.lock().unwrap()[0].clone();
            let mut response = json!({"protocol":2,"generation":"generation","kind":"domain.response","domain":"finance","requestId":request["requestId"],"method":"finance.command","result":{"revision":1,"configured":false,"environment":null,"protectedStorage":true,"busy":false,"link":null,"items":[],"accounts":[],"budgets":{},"error":null}});
            response[field] = if field == "result" {
                json!({"revision":1})
            } else {
                json!("forged")
            };
            assert!(actor.accept(response).is_err(), "{field}");
            actor.handle.finish();
            assert!(
                matches!(
                    finance.poll().as_slice(),
                    [finance_service::FinanceEvent::Completed {
                        result: Err(FinanceServiceError::Unknown),
                        ..
                    }]
                ),
                "{field}"
            );
            assert_eq!(frames.lock().unwrap().len(), 1, "mutation was replayed");
            assert!(actor.handle.is_closed());
        }
    }
    #[test]
    fn private_finance_key_permit_is_parent_bound_and_survives_normal_admission_stop() {
        let (mut actor, _ui, frames) = actor();
        actor.negotiated = true;
        let finance = actor.handle.new_finance_channel().unwrap();
        finance.try_request(serde_json::from_value(json!({"method":"finance.summary.read","params":{"month":"2026-11","currency":"USD"}})).unwrap()).unwrap();
        actor.dispatch().unwrap();
        let parent = frames.lock().unwrap()[0]["requestId"].clone();
        assert_eq!(actor.handle.accounting().0, 3);
        actor.handle.stop_admission();
        actor.accept(json!({"protocol":2,"generation":"generation","kind":"finance.protection.request","requestId":"finance-key-1","parentRequestId":parent,"method":"available","params":{}})).unwrap();
        assert_eq!(actor.handle.accounting().0, 3);
        assert_eq!(
            frames.lock().unwrap()[1]["result"]["available"],
            cfg!(windows)
        );
        assert!(actor.accept(json!({"protocol":2,"generation":"generation","kind":"finance.protection.request","requestId":"finance-key-2","parentRequestId":"finance-999-999","method":"available","params":{}})).is_err());
    }
    #[cfg(windows)]
    #[test]
    fn private_key_schema_rejects_arbitrary_plaintext_and_wrong_purpose() {
        use base64::{engine::general_purpose::STANDARD, Engine};
        use musebench_platform::protection::{SecretProtector, SecretPurpose};
        assert!(finance_key_operation(
            &json!({"method":"sealKey","params":{"key":STANDARD.encode(b"not32bytes")}})
        )
        .is_err());
        let protector = SecretProtector::windows();
        let wrong = protector
            .protect(SecretPurpose::BrowserLogin, &[7; 32])
            .unwrap();
        assert!(finance_key_operation(
            &json!({"method":"openKey","params":{"sealed":STANDARD.encode(wrong.envelope())}})
        )
        .is_err());
        let mut protected = finance_key_operation(
            &json!({"method":"sealKey","params":{"key":STANDARD.encode([8;32])}}),
        )
        .unwrap();
        let sealed = protected["sealed"].as_str().unwrap().to_owned();
        let mut opened =
            finance_key_operation(&json!({"method":"openKey","params":{"sealed":sealed}})).unwrap();
        assert_eq!(
            STANDARD.decode(opened["key"].as_str().unwrap()).unwrap(),
            vec![8; 32]
        );
        wipe_key_value(&mut opened["key"]);
        wipe_key_value(&mut protected["key"]);
    }
    #[test]
    fn normal_stop_between_actor_observations_does_not_become_fatal() {
        let (mut actor, _ui, frames) = actor();
        actor.handle.submit(mutation()).unwrap();
        let owner = actor.handle.clone();
        actor.after_stop_snapshot = Some(Box::new(move || owner.stop_admission()));
        // Reproduce exactly: actor first observes running, then owner completes
        // ordinary shutdown before the actor makes its next admission decision.
        assert_eq!(actor.admission_stopping(), Ok(false));
        assert!(actor.handle.budget.is_closed());
        assert!(actor.handle.shared.lock().unwrap().stop);
        actor.dispatch().unwrap();
        assert!(
            frames.lock().unwrap().is_empty(),
            "queued mutation must stay undispatched"
        );
        assert_eq!(actor.admission_stopping(), Ok(true));
    }
    #[test]
    fn independent_budget_failure_still_requires_fenced_cleanup() {
        let (mut actor, _ui, _) = actor();
        actor.handle.budget.close();
        assert_eq!(actor.admission_stopping(), Err(HostError::UnknownOutcome));
    }
    #[test]
    fn foreign_response_fails_closed_and_only_dispatched_mutation_becomes_unknown() {
        let (mut actor, _ui, _) = actor();
        let sent = actor.handle.submit(mutation()).unwrap();
        actor.dispatch().unwrap();
        let queued = actor.handle.submit(mutation()).unwrap();
        assert!(actor.accept(json!({"protocol":2,"generation":"foreign","kind":"response","requestId":sent,"method":"code.memories.set","error":{"code":"rejected","message":"Rejected"}})).is_err());
        actor.handle.finish();
        assert_eq!(
            actor.handle.take_response(&sent).unwrap().unwrap_err(),
            HostError::UnknownOutcome
        );
        assert_eq!(
            actor.handle.take_response(&queued).unwrap().unwrap_err(),
            HostError::Disconnected
        );
        assert!(actor.handle.submit(mutation()).is_err());
    }
    #[test]
    fn completed_code_reply_retains_bytes_on_stop_and_rejects_duplicate() {
        let (mut actor, _ui, _) = actor();
        let id = actor
            .handle
            .submit(CodeOperation::StateAck(StateAckParams {
                revision: Revision(0),
            }))
            .unwrap();
        actor.dispatch().unwrap();
        let reply = json!({"protocol":2,"generation":"generation","kind":"response","requestId":id,"method":"state.ack","result":{"acknowledgedRevision":"0"}});
        actor.accept(reply.clone()).unwrap();
        let retained = actor.handle.accounting();
        assert!(actor.accept(reply).is_err());
        actor.handle.finish();
        assert_eq!(actor.handle.accounting(), retained);
        assert!(actor.handle.take_response(&id).unwrap().is_ok());
        assert_eq!(actor.handle.accounting().0, 1);
    }
    #[test]
    fn wrong_work_method_cannot_complete_or_replay_mutation() {
        let (mut actor, _ui, frames) = actor();
        let work = actor.handle.new_work_channel().unwrap();
        work.try_request(serde_json::from_value(json!({"method":"work.item.command","params":{"type":"rename","itemId":"i","expectedRevision":0,"title":"new"}})).unwrap()).unwrap();
        actor.dispatch().unwrap();
        let request = frames.lock().unwrap()[0].clone();
        assert!(actor.accept(json!({"protocol":2,"generation":"generation","kind":"domain.response","domain":"work","requestId":request["requestId"],"method":"work.library.read","result":{}})).is_err());
        actor.handle.finish();
        assert!(matches!(
            work.poll().as_slice(),
            [work_service::WorkEvent::Completed {
                result: Err(WorkServiceError::Unknown),
                ..
            }]
        ));
    }
    #[test]
    fn semantic_timeout_retains_capacity_until_ui_guard_really_drops() {
        let (mut actor, ui, frames) = actor();
        actor.control.publish_revision(7);
        actor.semantic(json!({"protocol":2,"generation":"generation","kind":"semantic.request","requestId":"reverse-one","method":"appControl.semantic.call","params":{"requestId":"ui-one","windowGeneration":"generation","expectedRevision":7,"deadlineMs":app_control::now_ms()+30,"operation":"navigate","args":{"target":"work"}}})).unwrap();
        let call = ui.try_claim(7, app_control::now_ms()).unwrap();
        assert_eq!(actor.handle.accounting().0, 2);
        thread::sleep(Duration::from_millis(40));
        actor.poll_reverse().unwrap();
        assert_eq!(frames.lock().unwrap()[0]["error"]["code"], "unknown");
        assert_eq!(actor.handle.accounting().0, 2);
        assert_eq!(actor.reverse.len(), 1);
        drop(call);
        actor.poll_reverse().unwrap();
        assert_eq!(actor.handle.accounting().0, 1);
        assert!(actor.reverse.is_empty());
        assert_eq!(frames.lock().unwrap().len(), 1);
    }
    #[test]
    fn semantic_identity_cannot_use_code_namespace_and_unknown_method_is_fatal() {
        let (mut actor, _ui, _) = actor();
        assert!(actor.semantic(json!({"protocol":2,"generation":"generation","kind":"semantic.request","requestId":"code-1","method":"appControl.semantic.call","params":{}})).is_err());
        assert!(actor.semantic(json!({"protocol":2,"generation":"generation","kind":"semantic.request","requestId":"reverse-one","method":"arbitrary.execute","params":{}})).is_err());
        assert_eq!(actor.handle.accounting().0, 1);
    }
    #[test]
    fn semantic_stays_blocked_until_shell_publishes_actual_revision() {
        let (mut actor, ui, frames) = actor();
        actor.semantic(json!({"protocol":2,"generation":"generation","kind":"semantic.request","requestId":"reverse-blocked","method":"appControl.semantic.call","params":{"requestId":"ui-blocked","windowGeneration":"generation","expectedRevision":0,"deadlineMs":app_control::now_ms()+8000,"operation":"inspect_ui","args":{}}})).unwrap();
        assert_eq!(frames.lock().unwrap()[0]["error"]["code"], "unavailable");
        assert!(ui.try_claim(0, app_control::now_ms()).is_none());
        assert_eq!(actor.handle.accounting().0, 1);
    }
    #[test]
    fn reverse_requests_use_same_global_capacity_as_retained_public_operations() {
        let (mut actor, _ui, _) = actor();
        let reservations: Vec<_> = (0..31)
            .map(|_| actor.handle.budget.try_reserve(100).unwrap())
            .collect();
        assert!(actor.semantic(json!({"protocol":2,"generation":"generation","kind":"semantic.request","requestId":"reverse-one","method":"appControl.capture.release","params":{"requestId":"ui-one","windowGeneration":"generation","handle":"capture-one"}})).is_err());
        assert_eq!(actor.handle.accounting().0, 32);
        drop(reservations);
    }
}

#[cfg(test)]
mod owned_pipe_tests {
    use super::*;
    use std::{
        fs,
        path::Path,
        process::{Child, Command},
    };
    const CHILD_TEST: &str = "host_service::owned_pipe_tests::malformed_owned_pipe_child";
    const ROOT_ENV: &str = "MUSEBENCH_SHARED_HOST_FENCE_ROOT";
    fn repo() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../..")
            .canonicalize()
            .unwrap()
    }
    fn launch(generation: &str) -> HostLaunch {
        HostLaunch {
            node_exe: repo().join("artifacts/rust-migration/runtime-download/node.exe"),
            helper_exe: repo().join("native/bin/MuseBenchJob.exe"),
            working_dir: repo(),
            host_script: repo().join("src/compat/rust-host.mjs"),
            generation: generation.into(),
            timeout: Some(Duration::from_secs(30)),
        }
    }
    #[test]
    fn owned_actor_publishes_ready_then_terminal_after_normal_shutdown() {
        let root = std::env::temp_dir().join(format!(
            "musebench-readiness-{}-{}",
            std::process::id(),
            crate::app_control::now_ms()
        ));
        fs::create_dir_all(root.join("profiles/run")).unwrap();
        fs::create_dir(root.join("project")).unwrap();
        fs::write(root.join(".musebench-rust-pilot-fixture.json"), r#"{"schemaVersion":1,"purpose":"MuseBench disposable Rust migration fixture","seed":20261105}"#).unwrap();
        let profile = Arc::new(PilotProfile::open(&root, &root.join("profiles/run")).unwrap());
        let (control, ui) = crate::app_control::channel("readiness-fixture".into());
        let mut owner = HostOwner::launch(
            profile.clone(),
            HostConfig {
                directory: repo(),
                node: repo().join("artifacts/rust-migration/runtime-download/node.exe"),
                generation: "readiness-fixture".into(),
            },
            control,
        )
        .unwrap();
        let handle = owner.handle.clone();
        let deadline = Instant::now() + Duration::from_secs(12);
        while !handle.is_ready() {
            assert!(!handle.is_closed(), "actor closed before valid handshake");
            assert!(Instant::now() < deadline, "bounded handshake deadline");
            thread::sleep(Duration::from_millis(5));
        }
        assert!(!handle.is_closed());
        let cleanup = owner.shutdown();
        assert!(cleanup.fully_confirmed(), "{cleanup:?}");
        assert!(!handle.is_ready());
        assert!(handle.is_closed());
        drop(owner);
        drop(handle);
        drop(ui);
        drop(profile);
        assert!(root
            .canonicalize()
            .unwrap()
            .starts_with(std::env::temp_dir().canonicalize().unwrap()));
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn actual_native_control_bootstrap_reads_tools_through_held_authority_and_joins_before_release()
    {
        use musebench_core::settings::{
            SettingsReply, SettingsRequest, SettingsSection, SettingsStatus,
        };
        let root = std::env::temp_dir().join(format!(
            "musebench-platform-bootstrap-{}-{}",
            std::process::id(),
            crate::app_control::now_ms()
        ));
        fs::create_dir_all(root.join("profiles/run")).unwrap();
        fs::create_dir(root.join("project")).unwrap();
        fs::write(root.join(".musebench-rust-pilot-fixture.json"),r#"{"schemaVersion":1,"purpose":"MuseBench disposable Rust migration fixture","seed":20261105}"#).unwrap();
        let profile = Arc::new(PilotProfile::open(&root, &root.join("profiles/run")).unwrap());
        let (control, ui) = crate::app_control::channel("platform-bootstrap".into());
        let mut owner = HostOwner::launch_native_control_fixture(
            profile.clone(),
            HostConfig {
                directory: repo(),
                node: repo().join("artifacts/rust-migration/runtime-download/node.exe"),
                generation: "platform-bootstrap".into(),
            },
            control,
        )
        .unwrap();
        let handle = owner.handle.clone();
        let deadline = Instant::now() + Duration::from_secs(20);
        while !handle.is_ready() {
            assert!(
                !handle.is_closed(),
                "actual source bootstrap closed before ready"
            );
            assert!(
                Instant::now() < deadline,
                "actual source bootstrap never completed"
            );
            thread::sleep(Duration::from_millis(5));
        }
        let settings = handle.new_settings_channel().unwrap();
        let ticket = settings
            .submit_request(SettingsRequest::Snapshot {
                section: SettingsSection::Tools,
            })
            .unwrap();
        let reply = loop {
            if let Some(reply) = settings.poll_result(ticket.id) {
                break reply.unwrap();
            }
            assert!(
                Instant::now() < deadline,
                "actual Tools source roundtrip did not settle"
            );
            thread::sleep(Duration::from_millis(5));
        };
        let SettingsReply::Snapshot(snapshot) = reply else {
            panic!("actual Tools snapshot expected");
        };
        assert_eq!(snapshot.tools.status, SettingsStatus::Completed);
        assert!(!snapshot.tools.servers.is_empty());
        assert!(snapshot
            .tools
            .servers
            .iter()
            .all(|server| !server.reviewed && !server.enabled));
        assert!(
            fs::read(root.join(".config/muse/settings.json")).is_err(),
            "native owner still holds all fixed stores"
        );
        let close = settings
            .submit_request(SettingsRequest::Close {
                request_id: "platform-settings-close".into(),
            })
            .unwrap();
        loop {
            if let Some(reply) = settings.poll_result(close.id) {
                let SettingsReply::Close(receipt) = reply.unwrap() else {
                    panic!("Settings close receipt expected");
                };
                assert!(receipt.confirmed && !receipt.unknown);
                break;
            }
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(5));
        }
        drop(settings);
        handle.begin_editor_preflight().unwrap();
        loop {
            if let Some(result) = handle.poll_editor_preflight() {
                result.unwrap();
                break;
            }
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(5));
        }
        handle.begin_final_shutdown().unwrap();
        let cleanup = loop {
            if let Some(cleanup) = handle.final_cleanup() {
                break cleanup;
            }
            assert!(
                Instant::now() < deadline,
                "actual joined final receipt delayed"
            );
            thread::sleep(Duration::from_millis(5));
        };
        assert!(cleanup.fully_confirmed(), "{cleanup:?}");
        assert!(owner.shutdown().fully_confirmed());
        assert!(
            fs::read(root.join(".config/muse/settings.json")).is_ok(),
            "held stores released after joined receipt"
        );
        drop(owner);
        drop(handle);
        drop(ui);
        drop(profile);
        assert!(root
            .canonicalize()
            .unwrap()
            .starts_with(std::env::temp_dir().canonicalize().unwrap()));
        fs::remove_dir_all(root).unwrap();
    }

    struct BoundedChild(Child);
    impl Drop for BoundedChild {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    #[test]
    fn malformed_actual_owned_pipe_fences_replacement_after_actor_teardown() {
        let root = std::env::temp_dir().join(format!(
            "musebench-shared-host-fence-{}-{}",
            std::process::id(),
            crate::app_control::now_ms()
        ));
        fs::create_dir_all(root.join("profiles/run")).unwrap();
        fs::create_dir(root.join("project")).unwrap();
        fs::write(root.join(".musebench-rust-pilot-fixture.json"), r#"{"schemaVersion":1,"purpose":"MuseBench disposable Rust migration fixture","seed":20261105}"#).unwrap();
        let mut child = BoundedChild(
            Command::new(std::env::current_exe().unwrap())
                .args(["--exact", CHILD_TEST, "--ignored", "--nocapture"])
                .env(ROOT_ENV, &root)
                .spawn()
                .unwrap(),
        );
        let deadline = Instant::now() + Duration::from_secs(40);
        loop {
            if let Some(status) = child.0.try_wait().unwrap() {
                assert!(status.success(), "malformed-pipe child failed: {status}");
                break;
            }
            assert!(Instant::now() < deadline, "bounded actor child deadline");
            thread::sleep(Duration::from_millis(25));
        }
        assert!(root.join("profiles/run/.rust-profile-owner.json").exists());
        assert!(root.join("profiles/run/.rust-host-owner.json").exists());
        // The intentional process-lifetime fence is released only after actual
        // child exit. A new OS lease may open, but ownership records still fence launch.
        let after_exit = PilotProfile::open(&root, &root.join("profiles/run")).unwrap();
        drop(after_exit);
        assert!(root
            .canonicalize()
            .unwrap()
            .starts_with(std::env::temp_dir().canonicalize().unwrap()));
        fs::remove_dir_all(root).unwrap();
    }
    struct CorruptPipe {
        host: OwnedHost,
        injected: bool,
        aborted: Arc<Mutex<bool>>,
    }
    impl Pipe for CorruptPipe {
        fn write(&mut self, frame: &[u8]) -> Result<(), HostError> {
            Pipe::write(&mut self.host, frame)
        }
        fn read(&mut self, timeout: Duration) -> Result<Option<Vec<u8>>, HostError> {
            let bytes = Pipe::read(&mut self.host, timeout)?;
            if bytes.is_some() && !self.injected {
                self.injected = true;
                // Fault injection only after the actual owned fixture replies.
                // No test launcher or arbitrary script reaches production APIs.
                return Ok(Some(vec![0, 0, 0, 0]));
            }
            Ok(bytes)
        }
        fn confirm_normal_exit(&mut self) -> Result<(), HostError> {
            Pipe::confirm_normal_exit(&mut self.host)
        }
        fn abort_fenced(&mut self) {
            Pipe::abort_fenced(&mut self.host);
            *self.aborted.lock().unwrap() =
                self.host.cleanup_confirmed() && self.host.replacement_fenced();
        }
    }
    #[test]
    #[ignore = "bounded child-process entry point"]
    fn malformed_owned_pipe_child() {
        let root = PathBuf::from(std::env::var_os(ROOT_ENV).expect("owned child fixture"));
        let profile = Arc::new(PilotProfile::open(&root, &root.join("profiles/run")).unwrap());
        let host =
            OwnedHost::launch_protocol2_fixture(profile.clone(), launch("malformed-fixture"))
                .unwrap();
        let handle = HostHandle::new("malformed-fixture".into()).unwrap();
        let lifecycle = handle.budget.try_reserve(LIFECYCLE_BYTES).unwrap();
        let (control, _ui) = crate::app_control::channel("malformed-fixture".into());
        let aborted = Arc::new(Mutex::new(false));
        let actor = Actor::new(
            Box::new(CorruptPipe {
                host,
                injected: false,
                aborted: aborted.clone(),
            }),
            handle.clone(),
            control,
            lifecycle,
            "malformed-fixture".into(),
        )
        .unwrap();
        let cleanup = actor.run();
        assert!(!cleanup.fully_confirmed());
        assert!(cleanup.error.is_some());
        assert!(
            *aborted.lock().unwrap(),
            "actor must use fenced owned-process cleanup"
        );
        assert!(handle.is_closed());
        assert!(handle
            .submit(CodeOperation::CodeSnapshot(CodeSnapshotParams {}))
            .is_err());
        assert!(root.join("profiles/run/.rust-profile-owner.json").exists());
        assert!(root.join("profiles/run/.rust-host-owner.json").exists());
        assert!(OwnedHost::launch_protocol2_fixture(
            profile.clone(),
            launch("forbidden-replacement")
        )
        .is_err());
        drop(profile);
        assert!(
            PilotProfile::open(&root, &root.join("profiles/run")).is_err(),
            "fence lease survives actor/owner teardown"
        );
    }
}

#[cfg(test)]
mod personal_ownership_tests {
    use super::*;
    #[test]
    fn personal_same_host_reopens_only_after_exact_clean_receipt_consumed() {
        let host = HostHandle::new("personal-test".into()).unwrap();
        let service = host.new_personal_channel().unwrap();
        let endpoint = host.shared.lock().unwrap().personal.clone().unwrap();
        assert!(host.new_personal_channel().is_err());
        let id = service.submit("close", json!({})).unwrap();
        drop(endpoint.try_recv().unwrap());
        endpoint.accept(json!({"protocol":2,"generation":"personal-test","kind":"personal.native.response","domain":"personal","requestId":id,"method":"close","result":{"persisted":true,"dirty":false,"confirmed":true,"unknown":false}})).unwrap();
        assert!(host.new_personal_channel().is_err());
        assert!(service.poll(&id).unwrap().is_ok());
        assert!(host.new_personal_channel().is_ok());
        assert!(service.submit("fixture", json!({})).is_err());
    }
    #[test]
    fn personal_unknown_owner_cannot_be_replaced_on_same_host() {
        let host = HostHandle::new("personal-test".into()).unwrap();
        let service = host.new_personal_channel().unwrap();
        service.mark_unknown();
        assert!(host.new_personal_channel().is_err());
        assert!(host.new_personal_channel().is_err());
    }
}

#[cfg(test)]
#[path = "../tests/support/native_owned_host_handoff.rs"]
mod native_owned_host_handoff;
