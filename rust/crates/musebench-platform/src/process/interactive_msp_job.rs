//! Retained, read-only Muse session. The private actor owns the actual child Job,
//! all pipe handles and the peer protocol for the lifetime of one task.
use super::*;
use crate::{
    artifact::{ValidatedNativeOnlyPackage, ValidatedOrdinaryCodeInputs},
    ordinary_profile::{ExecConfig, OrdinarySourceRoots},
};
use musebench_core::{
    msp_handshake::{
        AppSessionConfig, ChildReadReply, ChildReadTarget, Handshake, ReadResult,
        VerifiedChildInspection, QueueRow,
    },
    msp_inventory::Inventory,
    msp_roster::Roster,
};
use std::{
    collections::HashSet,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicU8, Ordering},
        mpsc::{self, Receiver, SyncSender, TryRecvError},
        Arc, Condvar, LazyLock, Mutex,
    },
};

fn roster_supported(version: Option<&str>) -> bool {
    version == Some("1.5.1")
}

#[cfg(test)]
#[test]
fn roster_requires_exact_verified_current_host_version() {
    assert!(roster_supported(Some(musebench_core::msp_handshake::CURRENT_VERSION)));
    assert!(!roster_supported(Some(musebench_core::msp_handshake::VERSION)));
    assert!(!roster_supported(Some("1.5.2")));
    assert!(!roster_supported(None));
}

#[path = "interactive_msp_exchange.rs"]
mod exchange;
#[path = "interactive_msp_local_tools.rs"]
mod local_tools;
pub use local_tools::{ChatImageAction, ChatImageRequest, DesktopReadAction, DesktopReadRequest, DiscoveryAction, DiscoveryRequest};
use crate::ordinary_profile::{ChildDispatchToken, PendingChildResult};
pub use musebench_core::msp_handshake::{
    ChildControlInput, InteractiveChildAction, WorkflowChildReview,
};
#[cfg(test)]
#[path = "interactive_msp_tests.rs"]
mod tests;
use exchange::serve;
#[path = "interactive_msp_events.rs"]
mod stream_events;
use stream_events::{event_channel, EventReceiver, EventSender};
#[path = "interactive_msp_usage.rs"]
mod usage;
pub use usage::InteractiveContextUsage;
#[path = "interactive_msp_compaction.rs"]
mod compaction;
pub use compaction::InteractiveCompaction;
#[path = "interactive_msp_fork.rs"]
mod fork;
#[path = "interactive_msp_pending.rs"]
mod pending;
use fork::ForkOperation;
pub use fork::{InteractiveForkCreated, InteractiveForkRelease, ReviewedInteractiveFork};
#[path = "interactive_msp_primary.rs"]
mod primary;
pub use primary::{InteractiveTurnReceipt,InteractiveTurnUpdate,InteractiveResumedUpdate,InteractiveRetryView};
#[path = "interactive_msp_steering.rs"]
mod steering;
pub use pending::{
    InputAnswer, InteractivePendingReceipt, InteractivePendingView, PendingRequest,
    PendingRequestBody, PendingResponseAction, ReviewedInteractiveRequest,
};
pub use steering::InteractiveSteeringReceipt;
pub(crate) use steering::InteractiveTurnOwner;
#[cfg(any(test,all(debug_assertions,feature="private-window-tests")))]
#[path="interactive_msp_fixture.rs"] mod fixture;
#[cfg(test)]
pub(crate) use fixture::{with_inert_interactive,with_inert_interactive_guarded};
#[cfg(test)]
pub(crate) use fixture::assert_billing_child_fixture;
#[cfg(all(debug_assertions,feature="private-window-tests"))]
pub use fixture::{with_fixture_pending_msp,with_fixture_primary_msp,with_fixture_project_msp};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InteractiveOpenAdmission {
    NotSent,
    Rejected,
    Unconfirmed,
    Acknowledged { session_id: String },
}
#[derive(Debug, Clone)]
pub struct InteractiveOpenError {
    pub failure: ProcessError,
    pub admission: InteractiveOpenAdmission,
    local_preflight: Option<&'static str>,
}
impl InteractiveOpenError {
    /// Fixed local failure detail, only before the interactive protocol opens.
    pub fn local_preflight_failure(&self) -> Option<&'static str> {
        self.local_preflight
    }
}
impl From<ProcessError> for InteractiveOpenError {
    fn from(failure: ProcessError) -> Self {
        Self {
            failure,
            admission: InteractiveOpenAdmission::NotSent,
            local_preflight: None,
        }
    }
}
#[derive(Clone, Debug)]
pub struct InteractiveMspOpened {
    pub project: String,
    pub task: String,
    pub session_id: String,
    pub command_id: String,
    pub resumed: bool,
    pub seeded: bool,
    pub status: String,
    pub reviewer_attached: bool,
    pub children: Vec<ChildReadTarget>,
    pub resume_summary: musebench_core::msp_restore::ResumeSummary,
    // Private provenance from the verified image/initialize handshake, not a
    // mutable app snapshot, selected path, or later connection.
    host_version: Option<&'static str>,
    stamp: Arc<(
        String,
        String,
        String,
        String,
        bool,
        bool,
        String,
        bool,
        Option<String>,
        bool,
    )>,
}
impl InteractiveMspOpened {
    pub fn verified_host_version(&self) -> Option<&'static str> {
        self.verified_binding().then_some(self.host_version).flatten()
    }
    pub fn active_turn_id(&self) -> Option<&str> {
        self.stamp.8.as_deref()
    }
    pub fn restoring_requests(&self) -> bool {
        self.stamp.9
    }
    pub fn verified_binding(&self) -> bool {
        let s = self.stamp.as_ref();
        s.0 == self.project
            && s.1 == self.task
            && s.2 == self.session_id
            && s.3 == self.command_id
            && s.4 == self.resumed
            && s.5 == self.seeded
            && s.6 == self.status
            && s.7 == self.reviewer_attached
    }
}
pub struct ReviewedInteractiveChild {
    project: String,
    task: String,
    target: ChildReadTarget,
    actor: Arc<()>,
}
impl ReviewedInteractiveChild {
    pub fn project(&self) -> &str {
        &self.project
    }
    pub fn task(&self) -> &str {
        &self.task
    }
    pub fn target(&self) -> &ChildReadTarget {
        &self.target
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InteractiveReadStatus {
    Accepted,
    Rejected,
    Unconfirmed,
}
#[derive(Clone, Debug)]
pub struct InteractiveReadResult {
    pub action: InteractiveChildAction,
    pub session_id: String,
    pub item_id: String,
    pub revision: u64,
    pub command_id: String,
    pub status: InteractiveReadStatus,
    actor: Arc<()>,
    issued: Arc<(String, String, u64, String, ChildControlInput)>,
    owned_turn: Option<String>,
    observed: InteractiveReadStatus,
}
impl InteractiveReadResult {
    pub fn matches_read(&self, child: &ReviewedInteractiveChild, command_id: &str) -> bool {
        self.matches_control(child, command_id, InteractiveChildAction::ReadResult)
    }
    pub fn matches_control(
        &self,
        child: &ReviewedInteractiveChild,
        command_id: &str,
        action: InteractiveChildAction,
    ) -> bool {
        self.matches_submission(child, command_id, &ChildControlInput::Action(action))
    }
    pub fn matches_submission(
        &self,
        child: &ReviewedInteractiveChild,
        command_id: &str,
        input: &ChildControlInput,
    ) -> bool {
        let (session, item, revision, command, issued_input) = self.issued.as_ref();
        Arc::ptr_eq(&self.actor, &child.actor)
            && issued_input == input
            && self.action == input.action()
            && self.status == self.observed
            && session == &self.session_id
            && item == &self.item_id
            && *revision == self.revision
            && command == &self.command_id
            && command == command_id
            && session == &child.target.parent_session
            && item == &child.target.item_id
            && *revision == child.target.revision
    }
}
#[derive(Clone, Debug)]
pub struct InteractiveClose {
    pub clean_exit: bool,
    pub cleanup_confirmed: bool,
    pub failure: Option<ProcessError>,
}
#[derive(Clone, Debug)]
pub enum InteractiveMspEvent {
    Turn(InteractiveTurnUpdate),
    ResumedTurn(InteractiveResumedUpdate),
    NativeRetry(InteractiveRetryView),
    ContextUsage(InteractiveContextUsage),
    ForkCreated(InteractiveForkCreated),
    ForkReleased(InteractiveForkRelease),
    Compaction(InteractiveCompaction),
    Steering(InteractiveSteeringReceipt),
    Pending(InteractivePendingView),
    PendingResponse(InteractivePendingReceipt),
    Children(Vec<ChildReadTarget>),
    ReadResult(InteractiveReadResult),
    Closed(InteractiveClose),
}
enum Operation {
    ReviewStart {model:Option<String>,reasoning:String,reply:SyncSender<Result<String,ProcessError>>},
    StartTurn {token:ChildDispatchToken,receipt:InteractiveTurnReceipt,reply:SyncSender<Result<InteractiveTurnReceipt,ProcessError>>},

    ConfirmAccess(SyncSender<Result<(), ProcessError>>),
    Fork(ForkOperation),
    Compact {
        token: Option<ChildDispatchToken>,
        session: String,
        turn: String,
        command: String,
        reply: SyncSender<Result<InteractiveCompaction, ProcessError>>,
    },
    Steer {
        token: Option<ChildDispatchToken>,
        receipt: InteractiveSteeringReceipt,
        reply: SyncSender<Result<InteractiveSteeringReceipt, ProcessError>>,
    },
    Pending(SyncSender<Result<InteractivePendingView, ProcessError>>),
    Engage {
        target: ReviewedInteractiveRequest,
        reply: SyncSender<Result<(), ProcessError>>,
    },
    Respond {
        token: Option<ChildDispatchToken>,
        receipt: InteractivePendingReceipt,
        reply: SyncSender<Result<InteractivePendingReceipt, ProcessError>>,
    },
    Models {
        idle: bool,
        reply: SyncSender<Result<musebench_core::msp_models::ModelCatalog, ProcessError>>,
    },
    Review {
        item: String,
        revision: u64,
        reply: SyncSender<Result<ReviewedInteractiveChild, ProcessError>>,
    },
    Inventory(SyncSender<Result<Option<Inventory>, ProcessError>>),
    Roster(SyncSender<Result<Option<Roster>, ProcessError>>),
    Inspect {
        item: String,
        revision: u64,
        reply: SyncSender<Result<VerifiedChildInspection, ProcessError>>,
    },
    Read {
        token: Option<ChildDispatchToken>,
        receipt: InteractiveReadResult,
        reply: SyncSender<Result<InteractiveReadResult, ProcessError>>,
    },
}
struct Issued {
    deadline: Instant,
    dispatch: Arc<AtomicU8>,
    operation: Operation,
}
struct Life {
    admission: InteractiveOpenAdmission,
    opened: Option<InteractiveMspOpened>,
    closed: Option<InteractiveClose>,
    opening_cancelled: bool,
    local_preflight: Option<&'static str>,
}
struct Shared {
    restored_queue: Mutex<Arc<[QueueRow]>>,
    images: std::sync::OnceLock<Arc<local_tools::Gate>>,
    desktop: std::sync::OnceLock<Arc<local_tools::Gate>>,
    discovery: std::sync::OnceLock<Arc<local_tools::Gate>>,
    workspace_gate: std::sync::OnceLock<Arc<local_tools::Gate>>,
    local_tool_busy: Arc<AtomicBool>,
    actor: Arc<()>,
    life: Mutex<Life>,
    wake: Condvar,
    stopping: AtomicBool,
}
impl Shared {
    fn new() -> Self {
        Self {
            restored_queue: Default::default(),
            images: Default::default(),
            desktop: Default::default(),
            discovery: Default::default(),
            workspace_gate: Default::default(),
            local_tool_busy: Arc::new(AtomicBool::new(false)),
            actor: Arc::new(()),
            life: Mutex::new(Life {
                admission: InteractiveOpenAdmission::NotSent,
                opened: None,
                closed: None,
                opening_cancelled: false,
                local_preflight: None,
            }),
            wake: Condvar::new(),
            stopping: AtomicBool::new(false),
        }
    }
    // UI admission probes never wait for the worker's lifecycle mutex.
    // Contention and poisoning both deny new reads until state is observable.
    fn admits_reads(&self) -> bool {
        !self.stopping.load(Ordering::Acquire)
            && self.life.try_lock().is_ok_and(|life| life.closed.is_none())
    }
    fn close(&self, failure: Option<ProcessError>) -> InteractiveClose {
        let mut life = match self.life.lock() {
            Ok(life) => life,
            Err(poisoned) => {
                // A panic while lifecycle state was held makes cleanup uncertain.
                let mut life = poisoned.into_inner();
                let value = InteractiveClose {
                    clean_exit: false,
                    cleanup_confirmed: false,
                    failure: Some(ProcessError::CleanupUnknown),
                };
                life.closed = Some(value.clone());
                self.wake.notify_all();
                return value;
            }
        };
        let value = InteractiveClose {
            clean_exit: failure.is_none(),
            cleanup_confirmed: failure != Some(ProcessError::CleanupUnknown),
            failure,
        };
        life.closed = Some(value.clone());
        self.wake.notify_all();
        value
    }
}
pub struct InteractiveMspSession {
    opened: InteractiveMspOpened,
    tx: SyncSender<Issued>,
    events: EventReceiver,
    shared: Arc<Shared>,
}
impl Drop for InteractiveMspSession {
    fn drop(&mut self) {
        self.shared.stopping.store(true, Ordering::Release);
    }
}
fn bounded(deadline: Instant) -> Result<Duration, ProcessError> {
    let left = deadline.saturating_duration_since(Instant::now());
    if left.is_zero() || left > Duration::from_secs(30) {
        Err(ProcessError::Rejected)
    } else {
        Ok(left)
    }
}
impl InteractiveMspSession {
    pub fn opened(&self) -> &InteractiveMspOpened {
        &self.opened
    }
    pub fn restored_queue(&self) -> Arc<[QueueRow]> {
        self.shared.restored_queue.try_lock().map(|v| v.clone()).unwrap_or_default()
    }
    pub fn restored_queue_held(&self) -> bool {
        let count = self.opened.resume_summary.queued.len();
        if count == 0 { return false; }
        let rows = self.restored_queue();
        rows.len() != count || rows.iter().any(|row| row.pending()) || !self.admits_code_reads()
    }
    pub(crate) fn admits_code_reads(&self) -> bool {
        self.shared.admits_reads()
    }
    pub fn try_event(&self) -> Option<InteractiveMspEvent> {
        self.events.pop()
    }
    /// Register the connection's single UI watcher without consuming a receipt.
    pub fn poll_event_ready(&self, cx: &mut std::task::Context<'_>) -> std::task::Poll<()> {
        self.events.poll_ready(cx)
    }
    pub fn close(&self, deadline: Instant) -> Result<InteractiveClose, ProcessError> {
        let left = bounded(deadline)?;
        self.shared.stopping.store(true, Ordering::Release);
        let (life, _) = self
            .shared
            .wake
            .wait_timeout_while(self.shared.life.try_lock().map_err(|_| ProcessError::CleanupUnknown)?, left, |s| {
                s.closed.is_none()
            })
            .map_err(|_| ProcessError::CleanupUnknown)?;
        life.closed.clone().ok_or(ProcessError::CleanupUnknown)
    }
    fn request<T>(
        &self,
        deadline: Instant,
        op: impl FnOnce(SyncSender<Result<T, ProcessError>>) -> Operation,
        uncertain: impl FnOnce() -> Result<T, ProcessError>,
    ) -> Result<T, ProcessError> {
        let _ = bounded(deadline)?;
        if self.shared.stopping.load(Ordering::Acquire) {
            return Err(ProcessError::Disconnected);
        }
        let (reply, rx) = mpsc::sync_channel(1);
        let dispatch = Arc::new(AtomicU8::new(0));
        self.tx
            .try_send(Issued {
                deadline,
                dispatch: dispatch.clone(),
                operation: op(reply),
            })
            .map_err(|_| ProcessError::Rejected)?;
        match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(outcome) => outcome,
            Err(_)
                if dispatch
                    .fetch_update(Ordering::AcqRel, Ordering::Acquire, |phase|matches!(phase,0|3).then_some(2))
                    .is_ok() =>
            {
                Err(ProcessError::Rejected)
            }
            Err(_) => uncertain(),
        }
    }
    pub fn reviewed_child(
        &self,
        item: &str,
        revision: u64,
        deadline: Instant,
    ) -> Result<ReviewedInteractiveChild, ProcessError> {
        if !valid_id(item) {
            return Err(ProcessError::Rejected);
        }
        self.request(
            deadline,
            |reply| Operation::Review {
                item: item.into(),
                revision,
                reply,
            },
            || Err(ProcessError::Disconnected),
        )
    }
    pub fn terminal(&self) -> Option<InteractiveClose> {
        match self.shared.life.try_lock() {
            Ok(life) => life.closed.clone(),
            Err(std::sync::TryLockError::WouldBlock) => None,
            Err(std::sync::TryLockError::Poisoned(_)) => Some(InteractiveClose {
                clean_exit: false,
                cleanup_confirmed: false,
                failure: Some(ProcessError::CleanupUnknown),
            }),
        }
    }
    pub fn models(
        &self,
        deadline: Instant,
    ) -> Result<musebench_core::msp_models::ModelCatalog, ProcessError> {
        self.request(deadline, |reply| Operation::Models { idle: false, reply }, || Err(ProcessError::Disconnected))
    }
    pub(crate) fn refresh_idle_models(&self,deadline:Instant)->Result<musebench_core::msp_models::ModelCatalog,ProcessError>{
        self.request(deadline, |reply| Operation::Models { idle: true, reply }, || Err(ProcessError::Disconnected))
    }
    pub(crate) fn confirm_idle_access(&self, deadline: Instant) -> Result<(), ProcessError> {
        self.request(deadline, Operation::ConfirmAccess, || Err(ProcessError::Disconnected))
    }
    pub fn inventory(&self, deadline: Instant) -> Result<Inventory, ProcessError> {
        self.optional_inventory(deadline)?.ok_or(ProcessError::Rejected)
    }
    /// None means the current peer explicitly rejected the optional method.
    /// An empty server list is a successful, present inventory.
    pub(crate) fn optional_inventory(&self, deadline: Instant) -> Result<Option<Inventory>, ProcessError> {
        self.request(deadline, Operation::Inventory, || {
            Err(ProcessError::Disconnected)
        })
    }
    /// A current, session-scoped read. Legacy hosts are rejected locally;
    /// None means this verified current host explicitly lacks the method.
    pub fn roster(&self, deadline: Instant) -> Result<Option<Roster>, ProcessError> {
        if !roster_supported(self.opened.verified_host_version()) {
            return Err(ProcessError::Rejected);
        }
        self.request(deadline, Operation::Roster, || Err(ProcessError::Disconnected))
    }
    pub fn inspect(
        &self,
        item: &str,
        revision: u64,
        deadline: Instant,
    ) -> Result<VerifiedChildInspection, ProcessError> {
        if !valid_id(item) {
            return Err(ProcessError::Rejected);
        }
        self.request(
            deadline,
            |reply| Operation::Inspect {
                item: item.into(),
                revision,
                reply,
            },
            || Err(ProcessError::Disconnected),
        )
    }
    pub fn control_admitted(
        &self,
        pending: &PendingChildResult,
        deadline: Instant,
    ) -> Result<InteractiveReadResult, ProcessError> {
        let target = pending.reviewed_target();
        if !Arc::ptr_eq(&target.actor, &self.shared.actor)
            || target.project() != self.opened.project
            || target.task() != self.opened.task
            || target.target().parent_session != self.opened.session_id
            || !target.target().allows_control(pending.control_input())
            || (pending.control_input().requires_owned_turn()
                && (pending.owned_turn_id().is_none()
                    || self.pending_requests(deadline)?.active_turn_id.as_deref() != pending.owned_turn_id()
                    || target.target().turn_id.as_deref() != pending.owned_turn_id()))
        {
            return Err(ProcessError::Rejected);
        }
        let token = pending
            .take_dispatch_token()
            .map_err(|_| ProcessError::Rejected)?;
        self.submit_control(
            pending.control_input().clone(),
            pending.owned_turn_id().map(str::to_owned),
            pending.item_id(),
            pending.revision(),
            pending.command_id(),
            deadline,
            Some(token),
        )
    }
    #[cfg(test)]
    pub(crate) fn read_result(
        &self,
        item: &str,
        revision: u64,
        command_id: &str,
        deadline: Instant,
    ) -> Result<InteractiveReadResult, ProcessError> {
        self.control(
            InteractiveChildAction::ReadResult,
            item,
            revision,
            command_id,
            deadline,
            None,
        )
    }
    #[cfg(test)]
    fn control(
        &self,
        action: InteractiveChildAction,
        item: &str,
        revision: u64,
        command_id: &str,
        deadline: Instant,
        token: Option<ChildDispatchToken>,
    ) -> Result<InteractiveReadResult, ProcessError> {
        self.submit_control(
            ChildControlInput::Action(action),
            None,
            item,
            revision,
            command_id,
            deadline,
            token,
        )
    }
    fn submit_control(
        &self,
        input: ChildControlInput,
        owned_turn: Option<String>,
        item: &str,
        revision: u64,
        command_id: &str,
        deadline: Instant,
        token: Option<ChildDispatchToken>,
    ) -> Result<InteractiveReadResult, ProcessError> {
        let input = input.normalized().map_err(|_| ProcessError::Rejected)?;
        let action = input.action();
        if !valid_id(item) || !musebench_core::msp_open::valid_command_id(command_id) {
            return Err(ProcessError::Rejected);
        }
        let issued = Arc::new((
            self.opened.session_id.clone(),
            item.into(),
            revision,
            command_id.into(),
            input,
        ));
        let receipt = InteractiveReadResult {
            action,
            owned_turn,
            actor: self.shared.actor.clone(),
            issued,
            observed: InteractiveReadStatus::Unconfirmed,
            session_id: self.opened.session_id.clone(),
            item_id: item.into(),
            revision,
            command_id: command_id.into(),
            status: InteractiveReadStatus::Unconfirmed,
        };
        self.request(
            deadline,
            |reply| Operation::Read {
                token,
                receipt: receipt.clone(),
                reply,
            },
            || Ok(receipt.clone()),
        )
    }
}
type ActorKey = (PathBuf, String, String);
static OWNERS: LazyLock<Mutex<HashSet<ActorKey>>> = LazyLock::new(|| Mutex::new(HashSet::new()));
struct Lease {
    key: ActorKey,
    release: bool,
}
fn release_owner(owners: &Mutex<HashSet<ActorKey>>, key: &ActorKey) {
    // If the registry was poisoned, retain the entry and fail closed rather
    // than panic during cleanup or admit another owner on uncertain state.
    if let Ok(mut owners) = owners.lock() {
        owners.remove(key);
    }
}
impl Drop for Lease {
    fn drop(&mut self) {
        if self.release {
            release_owner(&OWNERS, &self.key);
        }
    }
}
fn valid_id(s: &str) -> bool {
    !s.is_empty() && s.encode_utf16().count() <= 200 && !s.chars().any(char::is_control)
}
pub(in crate::process) enum Package {
    Native(ValidatedNativeOnlyPackage),
    Full(ValidatedOrdinaryCodeInputs),
}
impl Package {
    fn directory(&self) -> &Path {
        match self {
            Self::Native(p) => p.directory(),
            Self::Full(p) => p.directory(),
        }
    }
}
pub(in crate::process) struct Owned {
    pub(in crate::process) confirmed_current: Arc<dyn Fn(&str, Instant) -> bool + Send + Sync>,
    pub(in crate::process) enable_chat_images: bool,
    pub(in crate::process) enable_desktop: bool,
    pub(in crate::process) enable_discovery: bool,
    pub(in crate::process) workspace_toolset: Option<musebench_core::workspace_mcp::Toolset>,
    pub(in crate::process) opening_current: Box<dyn Fn(Instant) -> bool + Send + Sync>,
    pub(in crate::process) profile: PathBuf,
    pub(in crate::process) project: String,
    pub(in crate::process) task: String,
    pub(in crate::process) root: String,
    pub(in crate::process) retained: Option<String>,
    pub(in crate::process) command: String,
    pub(in crate::process) seeded: bool,
    pub(in crate::process) selection: String,
    pub(in crate::process) helper: PathBuf,
    pub(in crate::process) package: Package,
    pub(in crate::process) image: Arc<VerifiedMuseExecutable>,
    pub(in crate::process) config: ExecConfig,
    pub(in crate::process) roots: OrdinarySourceRoots,
}
pub(in crate::process) fn launch(
    owned: Owned,
    deadline: Instant,
) -> Result<InteractiveMspSession, InteractiveOpenError> {
    bounded(deadline)?;
    let key = (
        owned.profile.clone(),
        owned.project.clone(),
        owned.task.clone(),
    );
    if !OWNERS.try_lock().map_err(|_| ProcessError::Rejected)?.insert(key.clone()) {
        return Err(ProcessError::Rejected.into());
    }
    let mut lease = Lease { key, release: true };
    let (tx, commands) = mpsc::sync_channel(8);
    let (events, rx) = event_channel();
    let shared = Arc::new(Shared::new());
    let inside = shared.clone();
    std::thread::Builder::new()
        .name("musebench-interactive-session".into())
        .spawn(move || {
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                run_owned(&owned, deadline, &inside, &commands, &events)
            }))
            .unwrap_or(Err(ProcessError::CleanupUnknown));
            let terminal = inside.close(outcome.err());
            lease.release = terminal.cleanup_confirmed;
            let _ = events.try_send(InteractiveMspEvent::Closed(terminal));
            drop(lease);
        })
        .map_err(|_| ProcessError::Rejected)?;
    let poisoned_open = || {
        shared.stopping.store(true, Ordering::Release);
        InteractiveOpenError {
            failure: ProcessError::CleanupUnknown,
            admission: InteractiveOpenAdmission::Unconfirmed,
            local_preflight: None,
        }
    };
    let life = shared.life.lock().map_err(|_| poisoned_open())?;
    let (mut life, _) = shared
        .wake
        .wait_timeout_while(
            life,
            deadline.saturating_duration_since(Instant::now()),
            |s| s.opened.is_none() && s.closed.is_none(),
        )
        .map_err(|_| poisoned_open())?;
    if let Some(opened) = life.opened.clone().filter(|_| life.closed.is_none()) {
        drop(life);
        return Ok(InteractiveMspSession {
            opened,
            tx,
            events: rx,
            shared,
        });
    }
    life.opening_cancelled = true;
    shared.stopping.store(true, Ordering::Release);
    let (life, _) = shared
        .wake
        .wait_timeout_while(life, Duration::from_secs(3), |s| s.closed.is_none())
        .map_err(|_| poisoned_open())?;
    Err(InteractiveOpenError {
        admission: life.admission.clone(),
        local_preflight: life.local_preflight,
        failure: life
            .closed
            .as_ref()
            .and_then(|c| c.failure)
            .unwrap_or(ProcessError::CleanupUnknown),
    })
}
struct Binding<'a> {
    project: &'a str,
    task: &'a str,
    cwd: &'a str,
    helper: &'a Path,
    retained: Option<&'a str>,
    command: &'a str,
    seeded: bool,
    configuration_current: &'a dyn Fn() -> bool,
}
fn run_owned(
    owner: &Owned,
    deadline: Instant,
    shared: &Arc<Shared>,
    commands: &Receiver<Issued>,
    events: &EventSender,
) -> Result<(), ProcessError> {
    if std::fs::canonicalize(owner.package.directory())
        .map_err(|_| ProcessError::Rejected)?
        .as_path()
        != owner.helper.parent().ok_or(ProcessError::Rejected)?
    {
        return Err(ProcessError::Rejected);
    }
    let path = owner
        .image
        .checked_application_path(&owner.selection)
        .map_err(|_| ProcessError::Rejected)?;
    let configuration_current = || {
        owner.roots.revalidate().is_ok()
            && owner.config.revalidate().is_ok()
            && owner.image.check_committed_identity().is_ok()
    };
    let cache = std::cell::Cell::new(None::<(Instant, bool)>);
    let current = || {
        if let Some((at, value)) = cache.get() {
            if at.elapsed() < Duration::from_millis(125) {
                return value;
            }
        }
        let ok = configuration_current();
        cache.set(Some((Instant::now(), ok)));
        ok
    };
    for probe in [Probe::Version, Probe::Exec(ExecProbe::ManagedConfiguration)] {
        let pre = || {
            current()
                && !shared.stopping.load(Ordering::Acquire)
                && owner.image.is_current_for(&owner.selection)
        };
        let failure_notice = if probe == Probe::Version {
            "The selected Muse CLI version could not be verified before opening the interactive session. Choose a supported Muse CLI again."
        } else {
            "Managed Muse settings could not be verified before opening the interactive session. Review the CLI configuration and applicable managed policy."
        };
        let result = (|| {
            let (_, s) = run_probe(
                owner.image.held_image(),
                path,
                owner.config.cli(),
                owner.config.cwd(),
                deadline,
                pre,
                probe,
                |_| Ok(()),
            )?;
            let text = std::str::from_utf8(&s).map_err(|_| ProcessError::Rejected)?;
            if !(if probe == Probe::Version {
                musebench_core::runtime_state::matches_muse_version_for(text, owner.image.cli_version())
            } else {
                exec_readiness_job::managed_absent(text)
            }) {
                return Err(ProcessError::Rejected);
            }
            Ok(())
        })();
        if let Err(error) = result {
            // A cancelled or stale selection cannot diagnose the CLI. Cleanup
            // uncertainty takes precedence over local diagnostics.
            if error != ProcessError::CleanupUnknown && pre() && configuration_current() {
                shared.life.lock().map_err(|_| ProcessError::CleanupUnknown)?.local_preflight = Some(failure_notice);
            }
            return Err(error);
        }
    }
    let selected = |session: Option<&str>, until: Instant| {
        let Ok(life) = shared.life.lock() else { return false; };
        let opening = life.opened.is_none();
        drop(life);
        if !current() { return false; }
        if !opening { return session.is_some_and(|id| (owner.confirmed_current)(id,until)); }
        if !(owner.opening_current)(until) { return false; }
        owner
            .roots
            .interactive_msp_seeded(&owner.project, &owner.task, &owner.root, session, until)
            .is_ok_and(|v| v.is_some())
    };
    let binding = Binding {
        project: &owner.project,
        task: &owner.task,
        cwd: &owner.root,
        helper: &owner.helper,
        retained: owner.retained.as_deref(),
        command: &owner.command,
        seeded: owner.seeded,
        configuration_current: &configuration_current,
    };
    if !selected(binding.retained, deadline) || !owner.image.is_current_for(&owner.selection) {
        return Err(ProcessError::Rejected);
    }
    let _images = if owner.enable_chat_images {
        Some(local_tools::Relay::start(shared, owner, local_tools::Channel::Images)?)
    } else {
        None
    };
    let _desktop = if owner.enable_desktop {
        Some(local_tools::Relay::start(shared, owner, local_tools::Channel::Desktop)?)
    } else {
        None
    };
    let _discovery = if owner.enable_discovery {
        Some(local_tools::Relay::start(shared, owner, local_tools::Channel::Discovery)?)
    } else {
        None
    };
    let _workspace_tools = owner.workspace_toolset.map(|toolset| {
        local_tools::Relay::start(shared, owner, local_tools::Channel::Workspace(toolset))
    }).transpose()?;
    let (mut protocol, _) = run_probe_with_session_config(
        &*owner.image,
        path,
        owner.config.cli(),
        owner.config.cwd(),
        deadline,
        current,
        Probe::InteractiveSession,
        Some(&owner.config),
        |io| {
            let result = serve(io, binding, deadline, shared, commands, events, &selected);
            shared.revoke_local_tools();
            result
        },
    )?;
    protocol
        .eof()
        .and_then(|_| protocol.finish(true))
        .map_err(|_| ProcessError::Disconnected)
}

#[cfg(test)]
#[test]
fn lifecycle_admission_fails_closed_during_contention() {
    let shared = Shared::new();
    assert!(shared.admits_reads());
    let held = shared.life.lock().unwrap();
    assert!(!shared.admits_reads());
    drop(held);
    assert!(shared.admits_reads());
    shared.stopping.store(true, Ordering::Release);
    assert!(!shared.admits_reads());
}

#[cfg(test)]
#[test]
fn poisoned_lifecycle_reports_uncertain_cleanup() {
    let shared = Shared::new();
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _life = shared.life.lock().unwrap();
        panic!("fixture lifecycle panic");
    }));
    let result = shared.close(None);
    assert!(!result.clean_exit);
    assert!(!result.cleanup_confirmed);
    assert_eq!(result.failure, Some(ProcessError::CleanupUnknown));
}

#[cfg(test)]
#[test]
fn poisoned_owner_registry_retains_key_without_panicking() {
    let key = (PathBuf::from("fixture"), "project".into(), "task".into());
    let owners = Mutex::new(HashSet::from([key.clone()]));
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _guard = owners.lock().unwrap();
        panic!("fixture registry panic");
    }));
    release_owner(&owners, &key);
    assert!(owners.lock().unwrap_err().into_inner().contains(&key));
}
