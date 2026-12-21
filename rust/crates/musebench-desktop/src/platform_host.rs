//! Host-private fixture platform lane. The inherited-pipe actor authenticates
//! its original Settings parent; this owner shares the actor's global budget.
use crate::{
    native_platform_scope::NativeSettingsAuthority,
    native_tools::{NativeToolsStores, ToolsError},
    shared_budget::{Reservation, SharedBudget},
};
use musebench_core::settings::SettingsContext;
use musebench_platform::{
    background::{OwnerReceipt, TrayCommand},
    native_background::{
        Admission, NativeBackground, NativeEvent, NativeOptions, NativeSettingsScope,
        OwnerIdentity, Reply, Request, SettingsScope,
    },
    profile::PilotProfile,
};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender, TrySendError},
        Arc, Mutex, MutexGuard, TryLockError,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

const TOOLS: &str = "settings.tools.fixture.v1";
const BOOTSTRAP: &str = "background.fixture.v1";
const SESSION: &str = "native-background-session";
const FRAME: usize = 1024 * 1024;
const CALLBACK_BYTES: usize = 64 * 1024;
const WINDOW_STATE_BYTES: usize = 4096;
enum HeldReservation {
    Unique(Reservation),
    Callback(
        #[allow(
            dead_code,
            reason = "RAII reservation keeps callback child budget charged until exact acknowledgement"
        )]
        Arc<Reservation>,
    ),
}
impl HeldReservation {
    fn resize(&mut self, bytes: usize) -> Result<(), crate::shared_budget::BudgetFull> {
        match self {
            Self::Unique(r) => r.resize(bytes),
            Self::Callback(_) => {
                if bytes <= CALLBACK_BYTES - WINDOW_STATE_BYTES {
                    Ok(())
                } else {
                    Err(crate::shared_budget::BudgetFull)
                }
            }
        }
    }
}
struct Callback {
    event: Value,
    _parent: Arc<Reservation>,
    child: Arc<Reservation>,
    busy: Option<String>,
    window_child: bool,
}
type Callbacks = Arc<Mutex<BTreeMap<String, Callback>>>;
fn callback_allows(event: &Value, method: &str, params: &Value) -> bool {
    match method {
        "ack" => {
            exact(params, &["id", "handled"])
                && params["id"] == event["id"]
                && params["handled"].is_boolean()
        }
        "openWindow" => {
            exact(params, &[])
                && (event["kind"] == "tray"
                    || event["action"]["kind"] == "open-window"
                    || (event["action"]["kind"] == "set-background"
                        && event["action"]["enabled"] == false))
        }
        "deliverTray" => {
            exact(params, &["ticket"])
                && event["kind"] == "tray"
                && params["ticket"]["command"] == event["command"]
        }
        "backgroundState" => {
            exact(params, &["enabled"])
                && event["action"]["kind"] == "set-background"
                && params["enabled"] == event["action"]["enabled"]
        }
        _ => false,
    }
}
// Only the platform worker waits here. UI callers use try_lock. A stalled
// holder must not prevent shutdown or acknowledgement indefinitely.
fn worker_callbacks(
    callbacks: &Callbacks,
    timeout: Duration,
) -> Option<MutexGuard<'_, BTreeMap<String, Callback>>> {
    let start = Instant::now();
    loop {
        match callbacks.try_lock() {
            Ok(guard) => return Some(guard),
            Err(TryLockError::Poisoned(_)) => return None,
            Err(TryLockError::WouldBlock) => {
                if start.elapsed() >= timeout {
                    return None;
                }
                thread::sleep(Duration::from_millis(1).min(timeout.saturating_sub(start.elapsed())));
            }
        }
    }
}
const CALLBACK_WAIT: Duration = Duration::from_millis(50);
fn retire_callback(callbacks: &Callbacks, work: &Work, reply: &Reply) -> bool {
    if work.frame["method"] != "ack" || !matches!(reply, Reply::Completed) {
        return true;
    }
    let parent = work.frame["parentRequestId"].as_str().unwrap_or("");
    let id = work.frame["requestId"].as_str().unwrap_or("");
    let Some(mut callbacks) = worker_callbacks(callbacks, CALLBACK_WAIT) else {
        return false;
    };
    if work.frame["params"]["id"] != parent
        || !callbacks
            .get(parent)
            .is_some_and(|entry| entry.busy.as_deref() == Some(id))
    {
        return false;
    }
    callbacks.remove(parent);
    true
}
fn exact(v: &Value, fields: &[&str]) -> bool {
    v.as_object()
        .is_some_and(|o| o.len() == fields.len() && fields.iter().all(|k| o.contains_key(*k)))
}
fn code(error: ToolsError) -> &'static str {
    match error {
        ToolsError::Denied => "denied",
        ToolsError::Unavailable => "unavailable",
        ToolsError::Conflict => "conflict",
        ToolsError::Unknown => "unknown",
    }
}

pub enum WindowCommand {
    Feedback(crate::native_feedback::FeedbackMetadata),
    OpenWindow,
    Quit,
    BackgroundState(bool),
    Tray(TrayCommand),
}
pub struct WindowAction {
    pub id: String,
    pub command: WindowCommand,
}
struct Work {
    frame: Value,
    reservation: HeldReservation,
    scope: Option<NativeSettingsScope>,
}
enum Command {
    Request(Work),
    WindowAck { id: String, handled: bool },
}
pub struct PlatformFrame {
    pub value: Value,
    _reservation: HeldReservation,
}
pub enum Output {
    BackgroundState(bool),
    Frame(PlatformFrame),
    Window(WindowAction),
}
struct WindowPending {
    work: Work,
}
pub struct NativePlatformHost {
    generation: String,
    capability: String,
    tx: SyncSender<Command>,
    rx: Receiver<Output>,
    thread: Option<JoinHandle<OwnerReceipt>>,
    unknown: Arc<AtomicBool>,
    budget: Arc<SharedBudget>,
    pub scopes: NativeSettingsAuthority,
    seen: BTreeSet<String>,
    closing: bool,
    close_submitted: bool,
    active_parents: BTreeMap<String, String>,
    session_live: bool,
    early_events: std::collections::VecDeque<PlatformFrame>,
    callbacks: Callbacks,
}
impl NativePlatformHost {
    pub fn start(
        profile: Arc<PilotProfile>,
        generation: String,
        budget: Arc<SharedBudget>,
        options: NativeOptions,
        scopes: NativeSettingsAuthority,
    ) -> Result<Self, ToolsError> {
        let mut entropy = [0u8; 32];
        getrandom::fill(&mut entropy).map_err(|_| ToolsError::Unavailable)?;
        let capability = entropy
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        let (tx, requests) = mpsc::sync_channel(32);
        let (outputs, rx) = mpsc::sync_channel(64);
        let unknown = Arc::new(AtomicBool::new(false));
        let worker_unknown = unknown.clone();
        let worker_generation = generation.clone();
        let worker_capability = capability.clone();
        let worker_scopes = scopes.clone();
        let worker_budget = budget.clone();
        let callbacks = Arc::new(Mutex::new(BTreeMap::new()));
        let worker_callbacks = callbacks.clone();
        let thread = thread::Builder::new()
            .name("native-platform-fixture".into())
            .spawn(move || {
                run(
                    profile,
                    worker_generation,
                    worker_capability,
                    worker_budget,
                    options,
                    worker_scopes,
                    requests,
                    outputs,
                    worker_unknown,
                    worker_callbacks,
                )
            })
            .map_err(|_| ToolsError::Unavailable)?;
        Ok(Self {
            generation,
            capability,
            tx,
            rx,
            thread: Some(thread),
            unknown,
            budget,
            scopes,
            seen: BTreeSet::new(),
            closing: false,
            close_submitted: false,
            active_parents: BTreeMap::new(),
            session_live: false,
            early_events: std::collections::VecDeque::new(),
            callbacks,
        })
    }
    pub fn unknown(&self) -> bool {
        self.unknown.load(Ordering::Acquire) || self.scopes.unknown()
    }
    /// parent is the original host-owned SettingsCommand envelope, never a
    /// reverse caller's assertion. Session methods use a native-created secret.
    pub fn submit(&mut self, frame: Value, parent: Option<&Value>) -> Result<(), ToolsError> {
        if !exact(
            &frame,
            &[
                "protocol",
                "generation",
                "kind",
                "capability",
                "parentRequestId",
                "requestId",
                "method",
                "params",
            ],
        ) || frame["protocol"] != 2
            || frame["generation"] != self.generation
        {
            return Err(ToolsError::Denied);
        }
        let bytes = serde_json::to_vec(&frame)
            .map_err(|_| ToolsError::Denied)?
            .len();
        if bytes > FRAME {
            return Err(ToolsError::Denied);
        }
        let id = frame["requestId"]
            .as_str()
            .filter(|id| {
                !id.is_empty()
                    && id.len() <= 200
                    && id
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"_.:-".contains(&b))
            })
            .ok_or(ToolsError::Denied)?
            .to_owned();
        if self.seen.len() >= 100_000 || self.seen.contains(&id) {
            return Err(ToolsError::Denied);
        }
        let method = frame["method"].as_str().ok_or(ToolsError::Denied)?;
        let trusted = parent.is_some_and(|p| {
            p["kind"] == "settings.native.request"
                && p["generation"] == self.generation
                && p["requestId"] == frame["parentRequestId"]
        });
        let bootstrap_parent = trusted
            || parent.is_some_and(|p| {
                p["kind"] == "request"
                    && p["method"] == "hello"
                    && p["generation"] == self.generation
                    && p["requestId"] == "lifecycle-hello"
                    && frame["parentRequestId"] == "lifecycle-hello"
            });
        let session = frame["capability"] == self.capability && frame["parentRequestId"] == SESSION;
        let callback_parent = frame["parentRequestId"].as_str().unwrap_or("");
        let callback = frame["capability"] == self.capability
            && self
                .callbacks
                .try_lock()
                .map_err(|_| ToolsError::Unknown)?
                .get(callback_parent)
                .is_some_and(|entry| callback_allows(&entry.event, method, &frame["params"]));
        let mut scope = None;
        match frame["kind"].as_str() {
            Some("tools.store.request") if trusted && frame["capability"] == TOOLS => {
                let parent = parent.ok_or(ToolsError::Denied)?;
                if !(parent["method"] == "snapshot" && parent["params"]["section"] == "tools"
                    || parent["method"] == "command"
                        && matches!(
                            parent["params"]["input"]["type"].as_str(),
                            Some("serverAction" | "pluginAction" | "skillActivation")
                        ))
                {
                    return Err(ToolsError::Denied);
                }
                if self.closing || self.unknown() {
                    return Err(ToolsError::Unknown);
                }
                if method == "cas" {
                    let input = &parent["params"]["input"];
                    let allowed = parent["method"] == "command"
                        && match (input["type"].as_str(), frame["params"]["store"].as_str()) {
                            (Some("skillActivation"), Some("skills")) => true,
                            (Some("pluginAction"), Some("inventory" | "reviews")) => {
                                input["reviewed"] == true
                            }
                            (Some("serverAction"), Some("reviews")) => input["reviewed"] == true,
                            (Some("serverAction"), Some("settings" | "settingsBackup")) => {
                                input["reviewed"] == true
                                    && matches!(
                                        input["action"].as_str(),
                                        Some("enable" | "disable")
                                    )
                            }
                            _ => false,
                        };
                    if !allowed {
                        return Err(ToolsError::Denied);
                    }
                }
            }
            Some("background.native.request") => {
                if method == "bootstrap" {
                    if !bootstrap_parent
                        || frame["capability"] != BOOTSTRAP
                        || !exact(&frame["params"], &[])
                    {
                        return Err(ToolsError::Denied);
                    }
                } else if method == "configure" {
                    if !trusted
                        || frame["capability"] != self.capability
                        || !exact(&frame["params"], &["preferences", "scope"])
                    {
                        return Err(ToolsError::Denied);
                    }
                    let parent = parent.ok_or(ToolsError::Denied)?;
                    let input = &parent["params"]["input"];
                    let preferences = &frame["params"]["preferences"];
                    if input["type"] == "notifications" {
                        if ["completion", "attention", "sound"]
                            .iter()
                            .any(|field| input[*field] != preferences[*field])
                        {
                            return Err(ToolsError::Denied);
                        }
                    } else {
                        let field = match input["key"].as_str() {
                            Some("notifyCompletion") => "completion",
                            Some("notifyAttention") => "attention",
                            Some("notificationSound") => "sound",
                            _ => return Err(ToolsError::Denied),
                        };
                        if input["value"] != preferences[field] {
                            return Err(ToolsError::Denied);
                        }
                    }
                    if parent["method"] != "command"
                        || !matches!(
                            parent["params"]["input"]["type"].as_str(),
                            Some("notifications" | "preference")
                        )
                        || parent["params"]["context"] != frame["params"]["scope"]
                    {
                        return Err(ToolsError::Denied);
                    }
                    let context: SettingsContext =
                        serde_json::from_value(parent["params"]["context"].clone())
                            .map_err(|_| ToolsError::Denied)?;
                    scope = Some(
                        self.scopes
                            .issue(
                                &id,
                                &OwnerIdentity::new(
                                    1,
                                    "background-fixture",
                                    "continuation-fixture",
                                )
                                .unwrap(),
                                &context,
                            )
                            .map_err(|s| match s {
                                musebench_core::settings::SettingsStatus::Unknown => {
                                    ToolsError::Unknown
                                }
                                musebench_core::settings::SettingsStatus::Unavailable => {
                                    ToolsError::Unavailable
                                }
                                _ => ToolsError::Denied,
                            })?,
                    );
                } else if !(session || callback)
                    || !matches!(
                        method,
                        "menu"
                            | "ack"
                            | "revokeScope"
                            | "close"
                            | "openWindow"
                            | "quit"
                            | "backgroundState"
                            | "deliverTray"
                    )
                {
                    return Err(ToolsError::Denied);
                }
                // Ack authority is the retained native ticket, never the permanent
                // session. Callback-only root delivery is bound to its exact command.
                if matches!(method, "ack" | "deliverTray") && !callback {
                    return Err(ToolsError::Denied);
                }
                if self.closing && method != "ack" && method != "revokeScope"
                    && !(method == "close" && !self.close_submitted) {
                    return Err(ToolsError::Unavailable);
                }
                if method == "revokeScope" {
                    if !exact(&frame["params"], &["scope"]) {
                        return Err(ToolsError::Denied);
                    }
                    let binding: SettingsScope =
                        serde_json::from_value(frame["params"]["scope"].clone())
                            .map_err(|_| ToolsError::Denied)?;
                    // Native atomics are revoked on this thread immediately.
                    self.scopes
                        .revoke(&binding)
                        .map_err(|_| ToolsError::Unknown)?;
                }
                if method == "close" {
                    self.closing = true;
                    let _ = self.scopes.close();
                }
            }
            _ => return Err(ToolsError::Denied),
        }
        // Source and native retained replies can have different lifetimes.
        // Admit the native maximum reply before executing any Tools work: a
        // 64-KiB UTF-8 store may escape to six JSON bytes per original byte;
        // the fixed package contract fits 512 KiB including record metadata.
        // The extra 4 KiB covers the bounded response envelope/error. CAS also
        // retains its potentially larger request through the actual write.
        let retained_bytes = if frame["kind"] == "tools.store.request" {
            match method {
                "read" => (bytes + 4).max(6 * crate::native_tools::STORE_BYTES + 4096),
                "package" => (bytes + 4).max(512 * 1024 + 4096),
                "cas" => (bytes + 4).max(4096),
                _ => return Err(ToolsError::Denied),
            }
        } else {
            bytes + 4
        };
        let reservation = if callback {
            if bytes + 4 > CALLBACK_BYTES - WINDOW_STATE_BYTES {
                return Err(ToolsError::Denied);
            }
            let mut callbacks = self.callbacks.try_lock().map_err(|_| ToolsError::Unknown)?;
            let entry = callbacks
                .get_mut(callback_parent)
                .ok_or(ToolsError::Denied)?;
            if entry.busy.is_some() {
                return Err(ToolsError::Unavailable);
            }
            entry.busy = Some(id.clone());
            entry.window_child = matches!(method, "openWindow" | "deliverTray");
            HeldReservation::Callback(entry.child.clone())
        } else {
            HeldReservation::Unique(
                if session && matches!(method, "revokeScope" | "close") {
                    self.budget.try_reserve_cleanup(retained_bytes)
                } else {
                    self.budget.try_reserve(retained_bytes)
                }
                .map_err(|_| ToolsError::Unavailable)?,
            )
        };
        let parent_id = frame["parentRequestId"]
            .as_str()
            .ok_or(ToolsError::Denied)?
            .to_owned();
        let live = session && method == "backgroundState";
        let is_close = session && method == "close";
        self.seen.insert(id.clone());
        match self.tx.try_send(Command::Request(Work {
            frame,
            reservation,
            scope,
        })) {
            Ok(()) => {
                if is_close { self.close_submitted = true; }
                if live {
                    self.session_live = true;
                }
                self.active_parents.insert(id, parent_id);
                Ok(())
            }
            Err(error) => {
                // A failed enqueue did not transfer the close request. Keep
                // other work fenced, but permit this exact cleanup ID to retry.
                if is_close { self.seen.remove(&id); }
                if callback {
                    if let Ok(mut callbacks) = self.callbacks.try_lock() {
                        if let Some(entry) = callbacks.get_mut(&parent_id) {
                            if entry.busy.as_deref() == Some(&id) {
                                entry.busy = None;
                                entry.window_child = false;
                            }
                        }
                    } else {
                        self.unknown.store(true, Ordering::Release);
                    }
                }
                Err(match error {
                    TrySendError::Full(_) => ToolsError::Unavailable,
                    TrySendError::Disconnected(_) => ToolsError::Unknown,
                })
            }
        }
    }
    pub fn poll(&mut self) -> Option<Output> {
        if self.session_live {
            if let Some(frame) = self.early_events.pop_front() {
                return Some(Output::Frame(frame));
            }
        }
        for _ in 0..64 {
            let output = match self.rx.try_recv() {
                Ok(output) => output,
                Err(mpsc::TryRecvError::Empty) => return None,
                Err(mpsc::TryRecvError::Disconnected) => {
                    // A live owner cannot treat a dead worker as an idle queue.
                    // During close, poll_close still inspects the worker receipt.
                    if !self.closing {
                        self.unknown.store(true, Ordering::Release);
                    }
                    return None;
                }
            };
            match output {
                Output::Frame(frame)
                    if !self.session_live && frame.value["kind"] == "background.native.event" =>
                {
                    self.early_events.push_back(frame);
                }
                other => return Some(other),
            }
        }
        None
    }
    pub fn window_state_frame(
        &self,
        visible: bool,
        focused: bool,
    ) -> Result<Option<PlatformFrame>, ToolsError> {
        if !self.session_live {
            return Ok(None);
        }
        let value = json!({"protocol":2,"generation":self.generation,"kind":"background.native.event","capability":self.capability,"parentRequestId":SESSION,"event":{"kind":"window-state","generation":1,"ownerId":"background-fixture","windowId":"continuation-fixture","visible":visible,"focused":visible&&focused}});
        let bytes = serde_json::to_vec(&value)
            .map_err(|_| ToolsError::Denied)?
            .len()
            + 4;
        if bytes > WINDOW_STATE_BYTES {
            return Err(ToolsError::Denied);
        }
        // The exact outstanding root operation already owns a sequential child
        // permit. Its request/reply maximum leaves 4 KiB for this observation,
        // which must reach source before the root result at global capacity.
        let callback = self
            .callbacks
            .try_lock()
            .map_err(|_| ToolsError::Unknown)?
            .values()
            .find(|entry| entry.window_child && entry.busy.is_some())
            .map(|entry| entry.child.clone());
        let reservation = if let Some(callback) = callback {
            HeldReservation::Callback(callback)
        } else {
            match self.budget.try_reserve(bytes) {
                Ok(reservation) => HeldReservation::Unique(reservation),
                Err(_) => return Ok(None),
            }
        };
        Ok(Some(PlatformFrame {
            value,
            _reservation: reservation,
        }))
    }
    pub fn parent_busy(&self, id: &str) -> bool {
        self.active_parents.values().any(|parent| parent == id)
    }
    pub fn delivered(&mut self, id: &str) {
        if let Some(parent) = self.active_parents.remove(id) {
            if let Ok(mut callbacks) = self.callbacks.try_lock() {
                if let Some(entry) = callbacks.get_mut(&parent) {
                    if entry.busy.as_deref() == Some(id) {
                        entry.busy = None;
                        entry.window_child = false;
                    }
                }
            } else {
                self.unknown.store(true, Ordering::Release);
            }
        }
    }
    pub fn begin_close(&mut self) -> Result<(), ToolsError> {
        if self.close_submitted {
            return Ok(());
        }
        self.submit(json!({"protocol":2,"generation":self.generation,"kind":"background.native.request","capability":self.capability,"parentRequestId":SESSION,"requestId":"platform-owner-close","method":"close","params":{}}),None)
    }
    pub fn acknowledge_window(&mut self, id: &str, handled: bool) -> Result<(), ToolsError> {
        if id.is_empty() || id.len() > 200 {
            return Err(ToolsError::Denied);
        }
        // An acknowledgment completes the existing retained Work reservation;
        // it is not a new global operation and cannot be sent over the wire.
        self.tx
            .try_send(Command::WindowAck {
                id: id.into(),
                handled,
            })
            .map_err(|_| ToolsError::Unknown)
    }
    pub fn poll_close(&mut self) -> Option<OwnerReceipt> {
        if !self.thread.as_ref()?.is_finished() {
            return None;
        }
        Some(
            self.thread
                .take()?
                .join()
                .unwrap_or_else(|_| OwnerReceipt::unknown("native-platform")),
        )
    }
}
impl Drop for NativePlatformHost {
    fn drop(&mut self) {
        if self.thread.is_some() {
            self.unknown.store(true, Ordering::Release);
            let _ = self.scopes.close();
        }
    }
}

fn response(work: &Work, result: Result<Value, ToolsError>) -> Value {
    let request = &work.frame;
    let mut value = json!({"protocol":2,"generation":request["generation"],"kind":if request["kind"]=="tools.store.request"{"tools.store.response"}else{"background.native.response"},"capability":request["capability"],"parentRequestId":request["parentRequestId"],"requestId":request["requestId"],"method":request["method"]});
    match result {
        Ok(result) => value["result"] = result,
        Err(error) => value["error"] = json!({"code":code(error)}),
    };
    value
}
fn emit(sender: &SyncSender<Output>, output: Output, unknown: &AtomicBool) {
    if let Err(error) = sender.try_send(output) {
        unknown.store(true, Ordering::Release);
        let output = match error {
            TrySendError::Full(output) | TrySendError::Disconnected(output) => output,
        };
        std::mem::forget(output);
    }
}
fn complete(
    sender: &SyncSender<Output>,
    mut work: Work,
    result: Result<Value, ToolsError>,
    scopes: &NativeSettingsAuthority,
    unknown: &AtomicBool,
) {
    let uncertain = matches!(result, Err(ToolsError::Unknown));
    if uncertain {
        unknown.store(true, Ordering::Release);
    }
    scopes.complete(work.frame["requestId"].as_str().unwrap_or(""), uncertain);
    let mut value = response(&work, result);
    let bytes = serde_json::to_vec(&value).map_or(FRAME + 1, |v| v.len());
    if bytes > FRAME || work.reservation.resize(bytes + 4).is_err() {
        unknown.store(true, Ordering::Release);
        value = response(&work, Err(ToolsError::Unknown));
        let fallback = serde_json::to_vec(&value).map_or(FRAME + 1, |v| v.len());
        if fallback > FRAME || work.reservation.resize(fallback + 4).is_err() {
            // Never put an uncharged fallback on the inherited pipe. Preserve
            // the original Work/authority and let the actor fence its timeout.
            std::mem::forget(work);
            return;
        }
    }
    emit(
        sender,
        Output::Frame(PlatformFrame {
            value,
            _reservation: work.reservation,
        }),
        unknown,
    );
}
#[allow(clippy::too_many_arguments)]
fn run(
    profile: Arc<PilotProfile>,
    generation: String,
    capability: String,
    budget: Arc<SharedBudget>,
    options: NativeOptions,
    scopes: NativeSettingsAuthority,
    requests: Receiver<Command>,
    outputs: SyncSender<Output>,
    unknown: Arc<AtomicBool>,
    callbacks: Callbacks,
) -> OwnerReceipt {
    let seed = NativeToolsStores::seed_fixture(&profile);
    if seed == Err(ToolsError::Unknown) {
        unknown.store(true, Ordering::Release);
    }
    let mut tools = seed
        .and_then(|_| NativeToolsStores::acquire(profile.clone()))
        .ok();
    let identity = OwnerIdentity::new(1, "background-fixture", "continuation-fixture").unwrap();
    let mut background = NativeBackground::start(identity.clone(), options).ok();
    let mut ready = None;
    let mut bootstrap = Vec::new();
    let mut pending = BTreeMap::<String, Work>::new();
    let mut windows = BTreeMap::<String, WindowPending>::new();
    let mut close = None;
    let mut deferred = VecDeque::new();
    loop {
        for _ in 0..32 {
            let Ok(command) = requests.try_recv() else {
                break;
            };
            let work = match command {
                Command::WindowAck { id, handled } => {
                    if let Some(pending) = windows.remove(&id) {
                        complete(
                            &outputs,
                            pending.work,
                            Ok(json!({"status":"completed","handled":handled})),
                            &scopes,
                            &unknown,
                        );
                    } else {
                        unknown.store(true, Ordering::Release);
                    }
                    continue;
                }
                Command::Request(work) => work,
            };
            let method = work.frame["method"].as_str().unwrap_or("").to_owned();
            let id = work.frame["requestId"].as_str().unwrap_or("").to_owned();
            let params = &work.frame["params"];
            if work.frame["kind"] == "tools.store.request" {
                let result = tools
                    .as_mut()
                    .ok_or(ToolsError::Unavailable)
                    .and_then(|tools| tools.execute(&method, params));
                complete(&outputs, work, result, &scopes, &unknown);
                continue;
            }
            match method.as_str() {
                "bootstrap" => {
                    bootstrap.push(work);
                }
                "revokeScope" => complete(
                    &outputs,
                    work,
                    Ok(json!({"status":"completed"})),
                    &scopes,
                    &unknown,
                ),
                "close" => {
                    let _ = scopes.close();
                    if close.is_some() {
                        complete(&outputs, work, Err(ToolsError::Denied), &scopes, &unknown);
                    } else {
                        if let Some(background) = &background {
                            background.request_close();
                        }
                        close = Some(work);
                    }
                }
                "backgroundState"
                    if exact(params, &["enabled"]) && params["enabled"].is_boolean() =>
                {
                    emit(
                        &outputs,
                        Output::BackgroundState(params["enabled"].as_bool().unwrap()),
                        &unknown,
                    );
                    complete(
                        &outputs,
                        work,
                        Ok(json!({"status":"completed"})),
                        &scopes,
                        &unknown,
                    );
                }
                "openWindow" | "quit" | "deliverTray" => {
                    let command = match method.as_str() {
                        "openWindow" if exact(params, &[]) => Some(WindowCommand::OpenWindow),
                        "quit" if exact(params, &[]) => Some(WindowCommand::Quit),
                        "backgroundState" if exact(params, &["enabled"]) => params["enabled"]
                            .as_bool()
                            .map(WindowCommand::BackgroundState),
                        "deliverTray" if exact(params, &["ticket"]) => {
                            let command = serde_json::from_value::<TrayCommand>(
                                params["ticket"]["command"].clone(),
                            )
                            .ok();
                            if matches!(command, Some(TrayCommand::Feedback)) {
                                serde_json::from_value::<crate::native_feedback::FeedbackMetadata>(
                                    params["ticket"]["feedback"].clone(),
                                )
                                .ok()
                                .filter(|m| m.valid())
                                .map(WindowCommand::Feedback)
                            } else {
                                command.map(WindowCommand::Tray)
                            }
                        }
                        _ => None,
                    };
                    if let Some(command) = command {
                        windows.insert(id.clone(), WindowPending { work });
                        emit(
                            &outputs,
                            Output::Window(WindowAction { id, command }),
                            &unknown,
                        );
                    } else {
                        complete(&outputs, work, Err(ToolsError::Denied), &scopes, &unknown);
                    }
                }
                _ => {
                    let native = match method.as_str() {
                        "menu" if exact(params, &["menu"]) => {
                            serde_json::from_value(params["menu"].clone())
                                .ok()
                                .map(|menu| Request::UpdateTray { menu })
                        }
                        "ack" if exact(params, &["id", "handled"]) => params["id"]
                            .as_str()
                            .zip(params["handled"].as_bool())
                            .map(|(id, handled)| Request::AckTray {
                                ticket_id: id.into(),
                                handled,
                            }),
                        "configure"
                            if exact(
                                &params["preferences"],
                                &["completion", "attention", "sound"],
                            ) =>
                        {
                            params["preferences"]["completion"]
                                .as_bool()
                                .zip(params["preferences"]["attention"].as_bool())
                                .zip(params["preferences"]["sound"].as_bool())
                                .map(|((completion, attention), sound)| {
                                    Request::ConfigureNotifications {
                                        completion,
                                        attention,
                                        sound,
                                    }
                                })
                        }
                        _ => None,
                    };
                    let admission = match (background.as_mut(), native) {
                        (Some(background), Some(request)) => {
                            if let Some(scope) = &work.scope {
                                background.request_scoped(request, &id, scope.clone())
                            } else {
                                background.request(request, &id)
                            }
                        }
                        _ => Admission::Denied,
                    };
                    if admission == Admission::Accepted {
                        pending.insert(id, work);
                    } else {
                        complete(
                            &outputs,
                            work,
                            Err(if admission == Admission::Unavailable {
                                ToolsError::Unavailable
                            } else {
                                ToolsError::Denied
                            }),
                            &scopes,
                            &unknown,
                        );
                    }
                }
            }
        }
        if let Some(background) = &mut background {
            for _ in 0..64 {
                let Some(event) = background.poll_event() else {
                    break;
                };
                match event {
                    NativeEvent::Ready { tray, .. } => ready = Some(tray),
                    NativeEvent::Unavailable => ready = Some(false),
                    NativeEvent::Reply { action_id, result } => {
                        if let Some(work) = pending.remove(&action_id) {
                            if !retire_callback(&callbacks, &work, &result) {
                                unknown.store(true, Ordering::Release);
                            }
                            let result = match result {
                                Reply::Completed | Reply::NotificationConfiguration { .. } => {
                                    Ok(json!({"status":"completed"}))
                                }
                                Reply::Stale => Ok(json!({"status":"stale"})),
                                Reply::Unavailable => Err(ToolsError::Unavailable),
                                Reply::Unknown => Err(ToolsError::Unknown),
                                _ => Err(ToolsError::Denied),
                            };
                            complete(&outputs, work, result, &scopes, &unknown);
                        } else {
                            unknown.store(true, Ordering::Release);
                        }
                    }
                    NativeEvent::Tray { ticket } => {
                        let event = json!({"kind":"tray","id":ticket.id,"generation":ticket.generation,"ownerId":ticket.owner_id,"windowId":ticket.window_id,"command":ticket.command});
                        if deferred.len() < 64 {
                            deferred.push_back(event);
                        } else {
                            unknown.store(true, Ordering::Release);
                        }
                    }
                    NativeEvent::Action {
                        identity,
                        id,
                        action,
                    } => {
                        let event = json!({"kind":"action","generation":identity.generation,"ownerId":identity.owner_id,"windowId":identity.window_id,"id":id,"action":action});
                        if deferred.len() < 64 {
                            deferred.push_back(event);
                        } else {
                            unknown.store(true, Ordering::Release);
                        }
                    }
                    NativeEvent::Retired { .. } => {
                        unknown.store(true, Ordering::Release);
                    }
                }
            }
        } else {
            ready = Some(false);
        }
        if let Some(event) = deferred.front() {
            if emit_event(
                &outputs,
                &budget,
                &generation,
                &capability,
                event.clone(),
                &unknown,
                &callbacks,
            ) {
                deferred.pop_front();
            }
        }
        if let Some(tray) = ready {
            for work in bootstrap.drain(..) {
                complete(
                    &outputs,
                    work,
                    Ok(
                        json!({"status":"completed","identity":identity,"session":{"parentRequestId":SESSION,"capability":capability},"trayAvailable":tray,"notificationsAvailable":false,"toolsAvailable":tools.is_some()}),
                    ),
                    &scopes,
                    &unknown,
                );
            }
        }
        if close.is_some() {
            if let Some(receipt) = background.as_mut().and_then(NativeBackground::poll_close) {
                let healthy = receipt.persisted
                    && !receipt.dirty
                    && !receipt.busy
                    && receipt.confirmed
                    && !receipt.unknown
                    && !unknown.load(Ordering::Acquire)
                    && !scopes.unknown()
                    && pending.is_empty()
                    && windows.is_empty();
                let healthy =
                    healthy && deferred.is_empty() && worker_callbacks(&callbacks, CALLBACK_WAIT).is_some_and(|c| c.is_empty());
                if !healthy {
                    unknown.store(true, Ordering::Release);
                }
                let work = close.take().unwrap();
                complete(
                    &outputs,
                    work,
                    Ok(
                        json!({"ownerId":"background-fixture","persisted":healthy,"dirty":false,"busy":!healthy,"confirmed":healthy,"unknown":!healthy}),
                    ),
                    &scopes,
                    &unknown,
                );
                if !healthy {
                    std::mem::forget(tools.take());
                    std::mem::forget(profile);
                    for (_, work) in pending {
                        std::mem::forget(work);
                    }
                    for (_, work) in windows {
                        std::mem::forget(work);
                    }
                    std::mem::forget(callbacks);
                    return OwnerReceipt::unknown("native-platform");
                }
                drop(tools.take());
                return OwnerReceipt {
                    owner_id: "native-platform".into(),
                    persisted: true,
                    dirty: false,
                    busy: false,
                    confirmed: true,
                    unknown: false,
                };
            }
        }
        thread::sleep(Duration::from_millis(2));
    }
}
fn emit_event(
    outputs: &SyncSender<Output>,
    budget: &Arc<SharedBudget>,
    generation: &str,
    capability: &str,
    event: Value,
    unknown: &AtomicBool,
    callbacks: &Callbacks,
) -> bool {
    let value = json!({"protocol":2,"generation":generation,"kind":"background.native.event","capability":capability,"parentRequestId":SESSION,"event":event});
    let bytes = serde_json::to_vec(&value).map_or(FRAME + 1, |v| v.len());
    if bytes > FRAME {
        unknown.store(true, Ordering::Release);
        return false;
    }
    if bytes + 4 > CALLBACK_BYTES {
        unknown.store(true, Ordering::Release);
        return false;
    }
    let mut callbacks = match worker_callbacks(callbacks, CALLBACK_WAIT) {
        Some(callbacks) => callbacks,
        None => {
            unknown.store(true, Ordering::Release);
            return false;
        }
    };
    if !callbacks.is_empty() {
        return false;
    }
    let Some(id) = value["event"]["id"].as_str().map(str::to_owned) else {
        unknown.store(true, Ordering::Release);
        return false;
    };
    match budget.try_reserve_pair(CALLBACK_BYTES, CALLBACK_BYTES) {
        Ok((parent, child)) => {
            let parent = Arc::new(parent);
            callbacks.insert(
                id,
                Callback {
                    event: value["event"].clone(),
                    _parent: parent.clone(),
                    child: Arc::new(child),
                    busy: None,
                    window_child: false,
                },
            );
            // Do not hold the callback registry while handing output to the channel.
            drop(callbacks);
            emit(
                outputs,
                Output::Frame(PlatformFrame {
                    value,
                    _reservation: HeldReservation::Callback(parent),
                }),
                unknown,
            );
            true
        }
        Err(_) => false,
    }
}
#[cfg(all(test, windows))]
#[path = "platform_host_tests.rs"]
mod tests;

#[cfg(test)]
mod disconnected_output_tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn disconnected_worker_is_not_idle() {
        let (tx, _requests) = mpsc::sync_channel(1);
        let (outputs, rx) = mpsc::sync_channel(1);
        drop(outputs);
        let unknown = Arc::new(AtomicBool::new(false));
        let mut host = NativePlatformHost {
            generation: "fixture".into(), capability: "fixture".into(), tx, rx,
            thread: None, unknown: unknown.clone(), budget: SharedBudget::new(),
            scopes: NativeSettingsAuthority::default(), seen: BTreeSet::new(),
            closing: false, close_submitted: false, active_parents: BTreeMap::new(), session_live: false,
            early_events: VecDeque::new(), callbacks: Arc::new(Mutex::new(BTreeMap::new())),
        };
        assert!(host.poll().is_none());
        assert!(unknown.load(Ordering::Acquire));
    }
}

#[cfg(test)]
mod callback_wait_tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn callback_wait_is_bounded_under_contention() {
        let callbacks: Callbacks = Arc::new(Mutex::new(BTreeMap::new()));
        let held = callbacks.lock().unwrap();
        assert!(worker_callbacks(&callbacks, Duration::ZERO).is_none());
        drop(held);
        assert!(worker_callbacks(&callbacks, Duration::ZERO).is_some());
    }
}
