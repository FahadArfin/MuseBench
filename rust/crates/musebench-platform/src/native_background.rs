//! Bounded process-owned background actor. Only its worker touches HWND/resources.
//! Start is explicit fixture-only; this module has no default app registration.
use crate::background::{BackgroundService, DictationState, OwnerReceipt, TrayCommand, TrayTicket};
use crate::services::NativeActionContext;
use crate::windows_background::WindowsBackground;
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc::{self, Receiver, SyncSender, TrySendError},
        Arc,
    },
    thread::{self, JoinHandle},
    time::Duration,
};

fn identifier(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 200
        && value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_.:-".contains(&c))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SettingsScope {
    pub scope_id: String,
    pub generation: String,
    pub account_generation: u64,
    pub expected_revision: u64,
}
impl SettingsScope {
    fn valid(&self) -> bool {
        let id = |value: &str| {
            !value.is_empty()
                && value.len() <= 200
                && value
                    .bytes()
                    .next()
                    .is_some_and(|c| c.is_ascii_alphanumeric())
                && !value.contains("..")
                && value
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"_:./-".contains(&c))
        };
        id(&self.scope_id)
            && id(&self.generation)
            && self.account_generation <= 9_007_199_254_740_991
            && self.expected_revision <= 9_007_199_254_740_991
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScopeRevocation {
    BeforeMutation,
    InFlight,
    Completed,
    Unknown,
}

/// Host-created, one-use Settings authority. This token is never deserialized;
/// serialized SettingsScope metadata alone cannot grant native mutation authority.
#[derive(Clone)]
pub struct NativeSettingsScope {
    owner: OwnerIdentity,
    binding: SettingsScope,
    state: Arc<AtomicUsize>,
}
impl NativeSettingsScope {
    pub fn new(owner: &OwnerIdentity, binding: SettingsScope) -> Option<Self> {
        OwnerIdentity::new(owner.generation, &owner.owner_id, &owner.window_id)?;
        binding.valid().then(|| Self {
            owner: owner.clone(),
            binding,
            state: Arc::new(AtomicUsize::new(0)),
        })
    }
    pub fn binding(&self) -> &SettingsScope {
        &self.binding
    }
    pub fn revoke(&self) -> ScopeRevocation {
        loop {
            let state = self.state.load(Ordering::Acquire);
            let (next, result) = match state {
                0 => (1, ScopeRevocation::BeforeMutation),
                2 => (4, ScopeRevocation::InFlight),
                1 => return ScopeRevocation::BeforeMutation,
                3 => return ScopeRevocation::Completed,
                4 => return ScopeRevocation::InFlight,
                _ => return ScopeRevocation::Unknown,
            };
            if self
                .state
                .compare_exchange(state, next, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
            {
                return result;
            }
        }
    }
    fn apply(&self, operation: impl FnOnce() -> Reply) -> Reply {
        // Claim immediately at the mutation boundary, not at queue admission.
        // 0 live, 1 revoked, 2 executing, 3 completed, 4 revoked in flight, 5 unknown.
        match self
            .state
            .compare_exchange(0, 2, Ordering::AcqRel, Ordering::Acquire)
        {
            Ok(_) => {}
            Err(1) => return Reply::Stale,
            Err(4 | 5) => return Reply::Unknown,
            Err(_) => return Reply::Denied,
        }
        let result = operation();
        if self
            .state
            .compare_exchange(2, 3, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
        {
            result
        } else {
            self.state.store(5, Ordering::Release);
            Reply::Unknown
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OwnerIdentity {
    pub generation: u64,
    pub owner_id: String,
    pub window_id: String,
}
impl OwnerIdentity {
    pub fn new(generation: u64, owner_id: &str, window_id: &str) -> Option<Self> {
        BackgroundService::new(generation, owner_id, window_id)?;
        Some(Self {
            generation,
            owner_id: owner_id.into(),
            window_id: window_id.into(),
        })
    }
    fn context(&self, action_id: &str) -> NativeActionContext {
        NativeActionContext {
            generation: self.generation,
            window_id: self.window_id.clone(),
            action_id: action_id.into(),
        }
    }
}

/// No Default implementation: the host must opt into this disposable fixture.
#[derive(Clone, Copy)]
pub struct NativeOptions {
    pub(crate) tray: bool,
    pub(crate) shortcut: bool,
}
impl NativeOptions {
    pub fn hidden() -> Self {
        Self {
            tray: false,
            shortcut: false,
        }
    }
    /// Places a tray and/or registers Ctrl+Alt+F11 only when root explicitly opts in.
    pub fn interactive_fixture(tray: bool, shortcut: bool) -> Self {
        Self { tray, shortcut }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TrayRow {
    pub task_id: String,
    pub label: String,
    pub activity_ids: Vec<String>,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TrayMenu {
    pub unread: Vec<TrayRow>,
    pub recent: Vec<TrayRow>,
    pub unread_count: u32,
    pub unread_omitted: u32,
    pub recent_omitted: u32,
    #[serde(default)]
    pub background_enabled: bool,
}
impl TrayMenu {
    pub fn valid(&self) -> bool {
        self.unread.len() <= 20
            && self.recent.len() <= 20
            && self.unread.iter().chain(&self.recent).all(|row| {
                !row.task_id.is_empty()
                    && row.task_id.encode_utf16().count() <= 200
                    && row.label.encode_utf16().count() <= 384
                    && !row.label.chars().any(char::is_control)
                    && row.activity_ids.len() <= 200
                    && row.activity_ids.iter().all(|id| {
                        id.len() == 64
                            && id
                                .bytes()
                                .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
                    })
            })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum Request {
    ConfigureNotifications {
        completion: bool,
        attention: bool,
        sound: bool,
    },
    UpdateTray {
        menu: TrayMenu,
    },
    AckTray {
        ticket_id: String,
        handled: bool,
    },
    DictationStart,
    DictationStop,
    SyntheticDictationStart,
    SyntheticDictationUnknown,
    Status,
}
impl Request {
    fn valid(&self) -> bool {
        match self {
            Self::UpdateTray { menu } => menu.valid(),
            Self::AckTray { ticket_id, .. } => !ticket_id.is_empty() && ticket_id.len() <= 1024,
            _ => true,
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub enum Reply {
    Completed,
    Denied,
    Unavailable,
    Unknown,
    Stale,
    SyntheticStarted,
    NotificationConfiguration {
        notifications_available: bool,
    },
    Status {
        tray: bool,
        shortcut: bool,
        notifications: bool,
    },
}
#[derive(Debug, Clone, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub enum NativeAction {
    Tray { command: TrayCommand },
    OpenWindow,
    Quit,
    SetBackground { enabled: bool },
}
#[derive(Debug, Clone, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub enum NativeEvent {
    Ready {
        tray: bool,
        shortcut: bool,
        notifications: bool,
    },
    Unavailable,
    /// Buffered callbacks observed after close are receipts, never window actions.
    Retired {
        id: String,
    },
    Reply {
        action_id: String,
        result: Reply,
    },
    Tray {
        ticket: TrayTicket,
    },
    Action {
        identity: OwnerIdentity,
        id: String,
        action: NativeAction,
    },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Admission {
    Accepted,
    Busy,
    Denied,
    Unavailable,
}
struct Envelope {
    action_id: String,
    request: Request,
    scope: Option<NativeSettingsScope>,
}

pub struct NativeBackground {
    identity: OwnerIdentity,
    requests: SyncSender<Envelope>,
    events: Receiver<NativeEvent>,
    receipts: Receiver<OwnerReceipt>,
    closing: Arc<AtomicBool>,
    outstanding: Arc<AtomicUsize>,
    actions: HashSet<String>,
    thread: Option<JoinHandle<()>>,
    receipt: Option<OwnerReceipt>,
}
impl NativeBackground {
    /// Does not wait on OS creation. Ready/Unavailable is observed via poll_event.
    pub fn start(identity: OwnerIdentity, options: NativeOptions) -> Result<Self, std::io::Error> {
        if OwnerIdentity::new(identity.generation, &identity.owner_id, &identity.window_id)
            .is_none()
        {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "Invalid background owner.",
            ));
        }
        let (tx, rx) = mpsc::sync_channel(64);
        let (events, event_rx) = mpsc::sync_channel(64);
        let (receipts, receipt_rx) = mpsc::sync_channel(1);
        let closing = Arc::new(AtomicBool::new(false));
        let outstanding = Arc::new(AtomicUsize::new(0));
        let worker_identity = identity.clone();
        let worker_closing = closing.clone();
        let worker_outstanding = outstanding.clone();
        let worker = thread::Builder::new()
            .name("muse-native-background-fixture".into())
            .spawn(move || {
                run(
                    worker_identity,
                    options,
                    rx,
                    events,
                    receipts,
                    worker_closing,
                    worker_outstanding,
                );
            })?;
        Ok(Self {
            identity,
            requests: tx,
            events: event_rx,
            receipts: receipt_rx,
            closing,
            outstanding,
            actions: HashSet::new(),
            thread: Some(worker),
            receipt: None,
        })
    }
    pub fn identity(&self) -> &OwnerIdentity {
        &self.identity
    }
    pub fn request(&mut self, request: Request, action_id: &str) -> Admission {
        // Settings mutations must never fall back to the unscoped action route.
        if matches!(request, Request::ConfigureNotifications { .. }) {
            return Admission::Denied;
        }
        self.enqueue(request, action_id, None)
    }
    /// The host retains a clone and revokes it synchronously when its captured
    /// Settings scope/revision changes, before admitting a replacement scope.
    /// Revocation is atomic and must not be queued behind this command.
    pub fn request_scoped(
        &mut self,
        request: Request,
        action_id: &str,
        scope: NativeSettingsScope,
    ) -> Admission {
        if !matches!(request, Request::ConfigureNotifications { .. })
            || scope.owner != self.identity
            || scope.state.load(Ordering::Acquire) != 0
        {
            return Admission::Denied;
        }
        self.enqueue(request, action_id, Some(scope))
    }
    fn enqueue(
        &mut self,
        request: Request,
        action_id: &str,
        scope: Option<NativeSettingsScope>,
    ) -> Admission {
        if self.closing.load(Ordering::Acquire)
            || !identifier(action_id)
            || action_id.starts_with("native:")
            || self.actions.contains(action_id)
            || self.actions.len() >= 4096
            || !request.valid()
        {
            return Admission::Denied;
        }
        match self.requests.try_send(Envelope {
            action_id: action_id.into(),
            request,
            scope,
        }) {
            Ok(()) => {
                self.actions.insert(action_id.into());
                Admission::Accepted
            }
            Err(TrySendError::Full(_)) => Admission::Busy,
            Err(TrySendError::Disconnected(_)) => Admission::Unavailable,
        }
    }
    pub fn poll_event(&mut self) -> Option<NativeEvent> {
        let event = self.events.try_recv().ok()?;
        self.outstanding.fetch_sub(1, Ordering::AcqRel);
        if self.closing.load(Ordering::Acquire) {
            return Some(match event {
                NativeEvent::Tray { ticket } => NativeEvent::Retired { id: ticket.id },
                NativeEvent::Action { id, .. } => NativeEvent::Retired { id },
                other => other,
            });
        }
        Some(event)
    }
    pub fn request_close(&self) -> Admission {
        if self.closing.swap(true, Ordering::AcqRel) {
            Admission::Denied
        } else {
            Admission::Accepted
        }
    }
    /// A cleanup message alone is insufficient: only an actually exited worker joins.
    pub fn poll_close(&mut self) -> Option<OwnerReceipt> {
        if self.receipt.is_none() {
            self.receipt = self.receipts.try_recv().ok();
        }
        if self
            .thread
            .as_ref()
            .is_some_and(|worker| !worker.is_finished())
        {
            return None;
        }
        if let Some(worker) = self.thread.take() {
            if worker.join().is_err() {
                self.receipt = Some(OwnerReceipt::unknown(&self.identity.owner_id));
            }
        }
        self.receipt.clone()
    }
}
impl Drop for NativeBackground {
    fn drop(&mut self) {
        self.closing.store(true, Ordering::Release);
    }
}

fn emit(sender: &SyncSender<NativeEvent>, outstanding: &AtomicUsize, event: NativeEvent) -> bool {
    outstanding.fetch_add(1, Ordering::AcqRel);
    if sender.try_send(event).is_err() {
        outstanding.fetch_sub(1, Ordering::AcqRel);
        false
    } else {
        true
    }
}
fn run(
    identity: OwnerIdentity,
    options: NativeOptions,
    requests: Receiver<Envelope>,
    events: SyncSender<NativeEvent>,
    receipts: SyncSender<OwnerReceipt>,
    closing: Arc<AtomicBool>,
    outstanding: Arc<AtomicUsize>,
) {
    let mut service =
        BackgroundService::new(identity.generation, &identity.owner_id, &identity.window_id)
            .expect("validated owner");
    let Ok(mut windows) = WindowsBackground::create(options, closing.clone()) else {
        let _ = emit(&events, &outstanding, NativeEvent::Unavailable);
        // Failed partial native initialization may have attempted cleanup. Its
        // unavailable event must never invent a positive cleanup receipt.
        let _ = receipts.try_send(OwnerReceipt::unknown(&identity.owner_id));
        return;
    };
    let mut unknown = !emit(
        &events,
        &outstanding,
        NativeEvent::Ready {
            tray: windows.tray_available(),
            shortcut: windows.shortcut_available(),
            notifications: false,
        },
    );
    let mut sequence = 0u64;
    let mut pending: HashMap<String, bool> = HashMap::new();
    let mut capture = None;
    while !closing.load(Ordering::Acquire) && !unknown {
        for action in windows.pump() {
            if closing.load(Ordering::Acquire) {
                break;
            }
            if pending.len() >= 64 {
                unknown = true;
                break;
            }
            sequence += 1;
            let action_id = format!("native:{sequence}");
            let context = identity.context(&action_id);
            let event = match action {
                NativeAction::Tray { command } => {
                    let Some(ticket) = service.tray(&context, &identity.owner_id, command) else {
                        unknown = true;
                        break;
                    };
                    pending.insert(ticket.id.clone(), true);
                    NativeEvent::Tray { ticket }
                }
                action => {
                    let id = serde_json::json!([
                        identity.generation,
                        identity.owner_id,
                        identity.window_id,
                        action_id
                    ])
                    .to_string();
                    pending.insert(id.clone(), false);
                    NativeEvent::Action {
                        identity: identity.clone(),
                        id,
                        action,
                    }
                }
            };
            unknown |= !emit(&events, &outstanding, event);
        }
        for _ in 0..64 {
            let Ok(envelope) = requests.try_recv() else {
                break;
            };
            let context = identity.context(&envelope.action_id);
            let result = if unknown || closing.load(Ordering::Acquire) {
                Reply::Denied
            } else {
                match envelope.request {
                    Request::ConfigureNotifications {
                        completion,
                        attention,
                        sound: _,
                    } => match envelope.scope {
                        Some(scope) if scope.owner == identity => scope.apply(|| {
                            if service.configure_notifications(
                                &context,
                                &identity.owner_id,
                                completion,
                                attention,
                            ) {
                                Reply::NotificationConfiguration {
                                    notifications_available: false,
                                }
                            } else {
                                Reply::Denied
                            }
                        }),
                        _ => Reply::Denied,
                    },
                    Request::UpdateTray { menu } => {
                        if windows.update_menu(menu) {
                            Reply::Completed
                        } else {
                            Reply::Unavailable
                        }
                    }
                    Request::AckTray {
                        ticket_id,
                        handled: _,
                    } => match pending.get(&ticket_id).copied() {
                        Some(is_tray)
                            if !is_tray
                                || service.ack_tray(&context, &identity.owner_id, &ticket_id) =>
                        {
                            pending.remove(&ticket_id);
                            Reply::Completed
                        }
                        _ => Reply::Denied,
                    },
                    Request::DictationStart => {
                        service.start_dictation(&context, &identity.owner_id, false);
                        Reply::Denied
                    }
                    Request::SyntheticDictationStart => {
                        if let Some(ticket) =
                            service.start_dictation(&context, &identity.owner_id, true)
                        {
                            capture = Some(ticket);
                            Reply::SyntheticStarted
                        } else {
                            Reply::Denied
                        }
                    }
                    Request::SyntheticDictationUnknown => {
                        if capture
                            .as_deref()
                            .is_some_and(|ticket| service.dictation_shutdown_unknown(ticket))
                        {
                            Reply::Unknown
                        } else {
                            Reply::Denied
                        }
                    }
                    Request::DictationStop => {
                        if !service.stop_dictation(&context, &identity.owner_id) {
                            Reply::Denied
                        } else if let Some(ticket) = capture.as_deref() {
                            if service.confirm_dictation_stopped(ticket) {
                                capture = None;
                                Reply::Completed
                            } else {
                                Reply::Unknown
                            }
                        } else {
                            Reply::Completed
                        }
                    }
                    Request::Status => Reply::Status {
                        tray: windows.tray_available(),
                        shortcut: windows.shortcut_available(),
                        notifications: false,
                    },
                }
            };
            unknown |= matches!(result, Reply::Unknown);
            if unknown {
                closing.store(true, Ordering::Release);
            }
            unknown |= !emit(
                &events,
                &outstanding,
                NativeEvent::Reply {
                    action_id: envelope.action_id,
                    result,
                },
            );
        }
        unknown |= windows.unknown();
        if !unknown {
            thread::sleep(Duration::from_millis(5));
        }
    }
    closing.store(true, Ordering::Release);
    // Requests not executed before the fence receive explicit rejection; never replay.
    while let Ok(envelope) = requests.try_recv() {
        unknown |= !emit(
            &events,
            &outstanding,
            NativeEvent::Reply {
                action_id: envelope.action_id,
                result: Reply::Denied,
            },
        );
    }
    if let Some(ticket) = capture.as_deref() {
        unknown |= !service.confirm_dictation_stopped(ticket);
    }
    unknown |= service.dictation_state() == DictationState::Unknown || !pending.is_empty();
    service.destroy_window();
    unknown |= !windows.close();
    unknown |= outstanding.load(Ordering::Acquire) > 0;
    let receipt = if unknown {
        OwnerReceipt::unknown(&identity.owner_id)
    } else {
        OwnerReceipt::confirmed(&identity.owner_id)
    };
    let _ = receipts.try_send(receipt);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn settings_scope() -> NativeSettingsScope {
        NativeSettingsScope::new(
            &OwnerIdentity::new(7, "background", "main").unwrap(),
            SettingsScope {
                scope_id: "project-a".into(),
                generation: "settings-1".into(),
                account_generation: 0,
                expected_revision: 1,
            },
        )
        .unwrap()
    }

    #[test]
    fn settings_scope_is_single_use_and_unscoped_or_foreign_owner_requests_are_denied() {
        if !cfg!(windows) {
            return;
        }
        let identity = OwnerIdentity::new(7, "background", "main").unwrap();
        let mut owner = NativeBackground::start(identity, NativeOptions::hidden()).unwrap();
        wait(|| owner.poll_event());
        let command = || Request::ConfigureNotifications {
            completion: true,
            attention: true,
            sound: false,
        };
        assert_eq!(owner.request(command(), "unscoped"), Admission::Denied);
        let scope = settings_scope();
        let mut other = scope.clone();
        other.owner.generation = 8;
        assert_eq!(
            owner.request_scoped(command(), "foreign", other),
            Admission::Denied
        );
        assert_eq!(
            owner.request_scoped(command(), "scoped", scope.clone()),
            Admission::Accepted
        );
        assert!(matches!(
            wait(|| owner.poll_event()),
            NativeEvent::Reply {
                result: Reply::NotificationConfiguration {
                    notifications_available: false
                },
                ..
            }
        ));
        assert_eq!(
            owner.request_scoped(command(), "replay", scope.clone()),
            Admission::Denied
        );
        assert_eq!(scope.revoke(), ScopeRevocation::Completed);
        owner.request_close();
        assert!(wait(|| owner.poll_close()).confirmed);
    }

    #[test]
    fn settings_scope_queued_after_unknown_is_rejected_by_the_native_actor() {
        if !cfg!(windows) {
            return;
        }
        let identity = OwnerIdentity::new(7, "background", "main").unwrap();
        let (tx, rx) = mpsc::sync_channel(64);
        let (event_tx, events) = mpsc::sync_channel(64);
        let (receipt_tx, receipts) = mpsc::sync_channel(1);
        for (index, request) in [
            Request::SyntheticDictationStart,
            Request::SyntheticDictationUnknown,
        ]
        .into_iter()
        .enumerate()
        {
            tx.send(Envelope {
                action_id: format!("capture-{index}"),
                request,
                scope: None,
            })
            .unwrap();
        }
        let settings_token = settings_scope();
        tx.send(Envelope {
            action_id: "settings-after-unknown".into(),
            request: Request::ConfigureNotifications {
                completion: true,
                attention: true,
                sound: false,
            },
            scope: Some(settings_token.clone()),
        })
        .unwrap();
        let closing = Arc::new(AtomicBool::new(false));
        let outstanding = Arc::new(AtomicUsize::new(0));
        let close_fence = closing.clone();
        let worker = thread::spawn(move || {
            run(
                identity,
                NativeOptions::hidden(),
                rx,
                event_tx,
                receipt_tx,
                closing,
                outstanding,
            )
        });
        let mut result = None;
        let mut unknown_reply = None;
        for _ in 0..4 {
            if let NativeEvent::Reply {
                action_id,
                result: reply,
            } = events.recv_timeout(Duration::from_secs(3)).unwrap()
            {
                if action_id == "settings-after-unknown" {
                    result = Some(reply);
                } else if action_id == "capture-1" {
                    unknown_reply = Some(reply);
                }
            }
        }
        close_fence.store(true, Ordering::Release);
        worker.join().unwrap();
        assert!(receipts.recv().unwrap().unknown);
        assert_eq!(unknown_reply, Some(Reply::Unknown));
        assert_eq!(result, Some(Reply::Denied));
        assert_eq!(settings_token.revoke(), ScopeRevocation::BeforeMutation);
    }

    #[test]
    fn settings_scope_revoked_after_queue_admission_cannot_mutate_native_preferences() {
        let scope = settings_scope();
        let (tx, rx) = mpsc::sync_channel(1);
        let queued = Arc::new(std::sync::Barrier::new(2));
        let resume = Arc::new(std::sync::Barrier::new(2));
        let worker_queued = queued.clone();
        let worker_resume = resume.clone();
        let worker = thread::spawn(move || {
            let scope: NativeSettingsScope = rx.recv().unwrap();
            let mut service = BackgroundService::new(7, "background", "main").unwrap();
            worker_queued.wait();
            worker_resume.wait();
            let result = scope.apply(|| {
                assert!(service.configure_notifications(
                    &scope.owner.context("configure"),
                    "background",
                    true,
                    true
                ));
                Reply::NotificationConfiguration {
                    notifications_available: false,
                }
            });
            (
                result,
                service.notification_allowed(false),
                service.notification_allowed(true),
            )
        });
        tx.send(scope.clone()).unwrap();
        queued.wait();
        assert_eq!(scope.revoke(), ScopeRevocation::BeforeMutation);
        resume.wait();
        assert_eq!(worker.join().unwrap(), (Reply::Stale, false, false));
    }

    #[test]
    fn settings_scope_revocation_during_mutation_is_unknown_not_success_or_stale() {
        let scope = settings_scope();
        let worker_scope = scope.clone();
        let executing = Arc::new(std::sync::Barrier::new(2));
        let resume = Arc::new(std::sync::Barrier::new(2));
        let worker_executing = executing.clone();
        let worker_resume = resume.clone();
        let worker = thread::spawn(move || {
            let mut service = BackgroundService::new(7, "background", "main").unwrap();
            let result = worker_scope.apply(|| {
                worker_executing.wait();
                worker_resume.wait();
                assert!(service.configure_notifications(
                    &worker_scope.owner.context("configure"),
                    "background",
                    true,
                    true
                ));
                Reply::NotificationConfiguration {
                    notifications_available: false,
                }
            });
            (result, service.notification_allowed(false))
        });
        executing.wait();
        let revocation = scope.revoke();
        resume.wait();
        assert_eq!(revocation, ScopeRevocation::InFlight);
        assert_eq!(worker.join().unwrap(), (Reply::Unknown, true));
        assert_eq!(scope.revoke(), ScopeRevocation::Unknown);
    }

    #[test]
    fn close_fence_never_delivers_a_buffered_action_to_the_window() {
        let (requests, _request_rx) = mpsc::sync_channel(1);
        let (event_tx, events) = mpsc::sync_channel(1);
        let (_receipt_tx, receipts) = mpsc::sync_channel(1);
        let identity = OwnerIdentity::new(17, "background", "main").unwrap();
        event_tx
            .send(NativeEvent::Action {
                identity: identity.clone(),
                id: "late-ticket".into(),
                action: NativeAction::OpenWindow,
            })
            .unwrap();
        let mut owner = NativeBackground {
            identity,
            requests,
            events,
            receipts,
            closing: Arc::new(AtomicBool::new(true)),
            outstanding: Arc::new(AtomicUsize::new(1)),
            actions: HashSet::new(),
            thread: None,
            receipt: None,
        };
        assert!(matches!(owner.poll_event(),Some(NativeEvent::Retired {id}) if id=="late-ticket"));
    }

    fn wait<T>(mut read: impl FnMut() -> Option<T>) -> T {
        let end = Instant::now() + Duration::from_secs(3);
        loop {
            if let Some(value) = read() {
                return value;
            }
            assert!(
                Instant::now() < end,
                "native owner did not acknowledge within deadline"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn hidden_windows_owner_creates_and_destroys_without_tray_or_shortcut() {
        if !cfg!(windows) {
            return;
        }
        let mut owner = NativeBackground::start(
            OwnerIdentity::new(7, "background", "main").unwrap(),
            NativeOptions::hidden(),
        )
        .unwrap();
        let started = wait(|| owner.poll_event());
        assert!(matches!(
            started,
            NativeEvent::Ready {
                tray: false,
                shortcut: false,
                notifications: false
            }
        ));
        assert_eq!(owner.request_close(), Admission::Accepted);
        let receipt = wait(|| owner.poll_close());
        assert!(receipt.confirmed);
        assert!(!receipt.unknown);
        assert_eq!(owner.request(Request::Status, "late"), Admission::Denied);
    }

    #[test]
    fn denied_capture_has_no_microphone_resource_and_close_is_confirmed() {
        if !cfg!(windows) {
            return;
        }
        let mut owner = NativeBackground::start(
            OwnerIdentity::new(8, "background", "main").unwrap(),
            NativeOptions::hidden(),
        )
        .unwrap();
        wait(|| owner.poll_event());
        assert_eq!(
            owner.request(Request::DictationStart, "capture"),
            Admission::Accepted
        );
        assert!(
            matches!(wait(|| owner.poll_event()), NativeEvent::Reply { action_id, result: Reply::Denied } if action_id == "capture")
        );
        owner.request_close();
        assert!(wait(|| owner.poll_close()).confirmed);
    }

    #[test]
    fn unknown_dictation_fixture_cannot_confirm_shutdown_or_admit_replacement() {
        if !cfg!(windows) {
            return;
        }
        let mut owner = NativeBackground::start(
            OwnerIdentity::new(9, "background", "main").unwrap(),
            NativeOptions::hidden(),
        )
        .unwrap();
        wait(|| owner.poll_event());
        assert_eq!(
            owner.request(Request::SyntheticDictationStart, "synthetic"),
            Admission::Accepted
        );
        assert!(matches!(
            wait(|| owner.poll_event()),
            NativeEvent::Reply {
                result: Reply::SyntheticStarted,
                ..
            }
        ));
        owner.request(Request::SyntheticDictationUnknown, "lost-exit");
        wait(|| owner.poll_event());
        owner.request_close();
        let receipt = wait(|| owner.poll_close());
        assert!(receipt.unknown);
        assert!(!receipt.confirmed);
    }

    #[test]
    fn native_owner_rejects_invalid_identity_and_menu_payload() {
        assert!(OwnerIdentity::new(0, "background", "main").is_none());
        assert!(OwnerIdentity::new(7, "background", "wrong/window").is_none());
        assert!(serde_json::from_str::<TrayMenu>(r#"{"unread":[],"recent":[],"unreadCount":0,"unreadOmitted":0,"recentOmitted":0,"script":"evil"}"#).is_err());
    }
}
