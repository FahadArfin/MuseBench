//! Opt-in, connection-scoped transport for chat images, the chat browser
//! and Desktop Assist, plus workspace analysis and reviewed tool discovery.
//! Separate ports and tokens, one request at a time. Browser and desktop
//! requests require explicit UI approval. Only the opt-in workspace relay
//! calls the authenticated project reader directly, during a live turn.
use super::{InteractiveMspSession, Owned, Package, ProcessError, Shared};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde_json::Value;
pub use musebench_core::discovery_server::Job as DiscoveryAction;
use musebench_core::workspace_mcp::{Job, Toolset};
use sha2::{Digest, Sha256};
use std::{
    io,
    net::{Ipv4Addr, TcpListener, TcpStream},
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, RecvTimeoutError, SyncSender},
    },
    thread,
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

#[path = "interactive_msp_local_http.rs"]
mod http;
#[path = "../../../shared/desktop_input.rs"]
mod desktop_input;
#[cfg(test)]
#[path = "interactive_msp_discovery_relay_tests.rs"]
mod discovery_relay_tests;

type Answer = Result<Value, &'static str>;
type SessionFence = Arc<dyn Fn(&str, Instant) -> bool + Send + Sync>;
const EXPIRE: Duration = Duration::from_secs(120);
const HEARTBEAT: Duration = Duration::from_secs(2);
const UNCERTAIN: &str = "The desktop action outcome is unknown. Do not repeat it.";

#[derive(Clone, PartialEq)]
pub enum ChatImageAction {
    List,
    Chat(String),
    Project(String),
    BrowserStatus,
    BrowserCapture,
    /// Explicit HTTP(S) destination, canonicalized before the owning UI
    /// reviews it. This carries no authority to launch another browser.
    BrowserNavigate(String),
    BrowserDom,
    BrowserInspect { x: f64, y: f64 },
    /// Opaque identifiers only. The app owns the current document, map of
    /// references and the decision to allow this particular operation.
    BrowserClick { document: String, reference: String },
    BrowserType { document: String, reference: String, text: String },
    BrowserKey { document: String, key: String },
    BrowserScroll { document: String, x: i32, y: i32 },
}

#[derive(Clone, PartialEq)]
pub enum DesktopReadAction {
    Status,
    Apps,
    Windows(String),
    /// Activate the specified existing window. No program launch is admitted.
    Focus { app: String, window: String },
    /// The owner independently resolves a registered image and authorizes
    /// its launch. Callers cannot supply a path, environment or arguments.
    Launch { app: String },
    Inspect(String),
    Capture(String),
    /// A button from an inspection, resolved and reviewed by the UI owner.
    Invoke { window: String, observation: String, reference: String },
    /// Replace the inspected field's full value, or request a single key
    /// on the exact inspected control that already owns keyboard focus.
    Type { window: String, observation: String, reference: String, text: String },
    Key { window: String, observation: String, reference: String, key: String, modifiers: Vec<String> },
    /// Coordinates are normalized to a fresh approved window capture.
    Point { window: String, observation: String, x: f64, y: f64 },
    Scroll { window: String, observation: String, x: f64, y: f64, delta_x: i32, delta_y: i32 },
    Drag { window: String, observation: String, x: f64, y: f64, to_x: f64, to_y: f64 },
    Release,
}

impl DesktopReadAction {
    pub fn valid_text(text: &str) -> bool {
        desktop_input::valid_text(text)
    }

    pub fn valid_key(key: &str, modifiers: &[String]) -> bool {
        desktop_input::valid_key(key, modifiers)
    }

    fn requires_dispatch(&self) -> bool {
        matches!(self, Self::Focus { .. } | Self::Launch { .. } | Self::Invoke { .. }
            | Self::Type { .. } | Self::Key { .. } | Self::Point { .. }
            | Self::Scroll { .. } | Self::Drag { .. })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Channel {
    Images,
    Desktop,
    Discovery,
    Workspace(Toolset),
}

enum Action {
    Image(ChatImageAction),
    Desktop(DesktopReadAction),
    Discovery(DiscoveryAction),
    Workspace(Job),
}

struct Turn {
    session: String,
    id: String,
}

struct Observed {
    turn: Arc<Turn>,
    at: Instant,
}

struct Ticket {
    turn: Arc<Turn>,
    gate: Weak<Gate>,
    socket: Weak<TcpStream>,
    deadline: Instant,
    cancelled: AtomicBool,
    dispatched: AtomicBool,
}

impl Ticket {
    fn current(&self) -> bool {
        Instant::now() < self.deadline && !self.cancelled.load(Ordering::SeqCst)
            && self.gate.upgrade().is_some_and(|gate| gate.owns(&self.turn))
            && self.socket.upgrade().is_some_and(|s| http::connected(&s))
    }
}

// Deliberately not Clone, Debug or serializable. A dropped prompt cannot be
// transferred to a different chat or approved later from a saved receipt.
struct Approval {
    ticket: Arc<Ticket>,
    project: String,
    task: String,
    reply: Option<SyncSender<Answer>>,
}

pub struct LocalReadRequest<A> {
    approval: Approval,
    action: A,
}
pub type ChatImageRequest = LocalReadRequest<ChatImageAction>;
pub type DesktopReadRequest = LocalReadRequest<DesktopReadAction>;

/// The private wrapper keeps the generic public response method out of the
/// UI. Only the trusted platform supervisor may return a source receipt.
pub struct DiscoveryRequest(LocalReadRequest<DiscoveryAction>);

impl DiscoveryRequest {
    pub fn current(&self) -> bool { self.0.current() }
    pub fn action(&self) -> &DiscoveryAction { self.0.action() }
    pub fn project(&self) -> &str { self.0.project() }
    pub fn task(&self) -> &str { self.0.task() }
    pub fn session_id(&self) -> &str { self.0.session_id() }
    pub fn turn_id(&self) -> &str { self.0.turn_id() }
    pub fn deadline(&self) -> Instant { self.0.approval.ticket.deadline }
    pub fn decline(self) { drop(self); }

    pub(crate) fn connection_identity(&self) -> Weak<dyn Send + Sync> {
        self.0.approval.ticket.gate.clone()
    }

    pub(crate) fn approval_identity(&self) -> Weak<dyn Send + Sync> {
        let identity: Arc<dyn Send + Sync> = self.0.approval.ticket.clone();
        Arc::downgrade(&identity)
    }

    /// One transition immediately before starting the reviewed source.
    /// Cancellation and dispatch are ordered so a definite rejection can
    /// never authorize a late launch after the socket has been retired.
    pub fn mark_dispatch(&self) -> bool {
        let ticket = &self.0.approval.ticket;
        self.current()
            && ticket.gate.upgrade().is_some_and(|gate| gate.confirmed(&ticket.turn))
            && ticket.dispatched.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst).is_ok()
            && self.current()
    }

    pub(crate) fn respond(mut self, result: Result<Value, &'static str>) {
        // A catalog setup response is never proof of a tool call outcome.
        if self.action().search && self.current() && matches!(result,Err("DISCOVERY_AUTHORIZATION"|"DISCOVERY_REDIRECT")){
            if let Some(reply)=self.0.approval.reply.take(){let _=reply.try_send(result);}
            return;
        }
        self.0.respond(result);
    }
}

impl LocalReadRequest<DesktopReadAction> {
    /// Called once by the owner immediately before the first native action.
    /// A dropped or interrupted request after this point has an unknown outcome.
    pub fn mark_dispatch(&self) -> bool {
        self.action().requires_dispatch()
            && self.current()
            && self.approval.ticket.dispatched.compare_exchange(
                false, true, Ordering::AcqRel, Ordering::Acquire,
            ).is_ok()
            && self.current()
    }
}

impl<A> LocalReadRequest<A> {
    pub fn current(&self) -> bool { self.approval.ticket.current() }
    pub fn action(&self) -> &A { &self.action }
    pub fn project(&self) -> &str { &self.approval.project }
    pub fn task(&self) -> &str { &self.approval.task }
    pub fn session_id(&self) -> &str { &self.approval.ticket.turn.session }
    pub fn turn_id(&self) -> &str { &self.approval.ticket.turn.id }

    pub fn respond(mut self, result: Result<Value, &'static str>) {
        if self.current() {
            if let Some(reply) = self.approval.reply.take() {
                let result = if result.is_err() && self.approval.ticket.dispatched.load(Ordering::Acquire) {
                    Err(UNCERTAIN)
                } else {
                    result
                };
                let _ = reply.try_send(result);
            }
        }
    }
}

impl Drop for Approval {
    fn drop(&mut self) {
        if let Some(reply) = self.reply.take() {
            let reason = if self.ticket.dispatched.load(Ordering::Acquire) {
                UNCERTAIN
            } else {
                "The request was declined."
            };
            let _ = reply.try_send(Err(reason));
        }
    }
}

impl InteractiveMspSession {
    fn take_local_request(&self, gate: &Gate) -> Option<(Approval, Action)> {
        let (approval, action) = gate.pending.try_lock().ok()?.take()?;
        (approval.ticket.current()
            && approval.project == self.opened.project
            && approval.task == self.opened.task
            && approval.ticket.turn.session == self.opened.session_id).then_some((approval, action))
    }

    pub fn workspace_toolset(&self) -> Option<Toolset> {
        let gate=self.shared.workspace_gate.get()?;
        if !gate.live() || gate.disabled.load(Ordering::Acquire) {return None}
        gate.workspace_toolset().ok()
    }

    /// The connection cannot grant this capability again. Keep its listener
    /// bound until shutdown so a late helper can only reach this closed gate.
    pub fn disable_workspace_tools(&self) {
        if let Some(gate)=self.shared.workspace_gate.get() {
            gate.disable();
        }
    }

    pub fn discovery_enabled(&self) -> bool {
        self.shared.discovery.get().is_some_and(|gate| gate.live() && !gate.disabled.load(Ordering::Acquire))
    }

    pub fn disable_discovery(&self) {
        if let Some(gate) = self.shared.discovery.get() { gate.disable(); }
    }

    pub fn take_discovery_request(&self) -> Option<DiscoveryRequest> {
        let (approval, Action::Discovery(action)) = self.take_local_request(self.shared.discovery.get()?)?
            else { return None };
        Some(DiscoveryRequest(LocalReadRequest { approval, action }))
    }

    pub fn take_image_request(&self) -> Option<ChatImageRequest> {
        let (approval, Action::Image(action)) = self.take_local_request(self.shared.images.get()?)?
            else { return None };
        Some(LocalReadRequest { approval, action })
    }

    pub fn take_desktop_request(&self) -> Option<DesktopReadRequest> {
        let (approval, Action::Desktop(action)) = self.take_local_request(self.shared.desktop.get()?)?
            else { return None };
        Some(LocalReadRequest { approval, action })
    }
}

impl Shared {
    pub(super) fn revoke_local_tools(&self) {
        if let Some(gate) = self.images.get() { gate.revoke(); }
        if let Some(gate) = self.desktop.get() { gate.revoke(); }
        if let Some(gate) = self.workspace_gate.get() { gate.revoke(); }
        if let Some(gate) = self.discovery.get() { gate.revoke(); }
    }
}

pub(super) struct Gate {
    channel: Channel,
    workspace: Option<(crate::ordinary_profile::OrdinarySourceRoots, String)>,
    disabled: AtomicBool,
    owner: Weak<Shared>,
    project: String,
    task: String,
    authorized: SessionFence,
    port: u16,
    token: Mutex<Option<Zeroizing<String>>>,
    bearer_hash: [u8; 32],
    live: AtomicBool,
    busy: Arc<AtomicBool>,
    observation_valid: AtomicBool,
    observed: Mutex<Option<Observed>>,
    pending: Mutex<Option<(Approval, Action)>>,
}

impl Gate {
    pub(super) fn workspace_toolset(&self) -> Result<Toolset, ProcessError> {
        match self.channel {
            Channel::Workspace(toolset) if self.workspace.is_some() => Ok(toolset),
            _ => Err(ProcessError::Rejected),
        }
    }

    fn live(&self) -> bool {
        self.live.load(Ordering::Acquire)
            && self.owner.upgrade().is_some_and(|s| !s.stopping.load(Ordering::Acquire))
    }

    pub(super) fn take_capability(&self) -> Result<(u16, Zeroizing<String>), ProcessError> {
        if !self.live() || self.disabled.load(Ordering::Acquire) { return Err(ProcessError::Rejected); }
        let token = self.token.try_lock().map_err(|_| ProcessError::Rejected)?
            .take().ok_or(ProcessError::Rejected)?;
        // disable marks the gate first, before it waits for the token mutex.
        // Do not hand out a token captured while that transition was underway.
        if !self.live() || self.disabled.load(Ordering::Acquire) { return Err(ProcessError::Rejected); }
        Ok((self.port, token))
    }

    pub(super) fn revoke(&self) {
        self.live.store(false, Ordering::Release);
        self.disable();
    }

    // Keep the address bound until teardown so a still-running helper can
    // never send its bearer to a replacement listener after revocation.
    fn disable(&self) {
        self.disabled.store(true, Ordering::Release);
        self.observation_valid.store(false, Ordering::Release);
        if let Ok(mut slot) = self.pending.try_lock() { slot.take(); }
        if let Ok(mut secret) = self.token.try_lock() { secret.take(); }
        if let Ok(mut active) = self.observed.try_lock() { active.take(); }
    }

    // Only the actor, after validating the actual MSP frames, can advance
    // this lease. A pause, handoff, terminal or stalled actor retires its Arc.
    pub(super) fn observe(&self, authority: Option<(&str, &str)>) {
        // A contended update must retire the previous authority immediately.
        // A missed revocation invalidates even a later heartbeat with the same
        // identifiers. Never reuse its Arc for a new grant.
        let continuous = self.observation_valid.swap(false, Ordering::AcqRel);
        let Ok(mut active) = self.observed.try_lock() else { return };
        let Some((session, id)) = authority.filter(|_| self.live() && !self.disabled.load(Ordering::Acquire)) else {
            *active = None;
            return;
        };
        if let Some(prior) = active.as_mut() {
            if continuous && prior.turn.session == session && prior.turn.id == id && prior.at.elapsed() < HEARTBEAT {
                prior.at = Instant::now();
                self.observation_valid.store(true, Ordering::Release);
                return;
            }
        }
        *active = Some(Observed {
            turn: Arc::new(Turn { session: session.into(), id: id.into() }),
            at: Instant::now(),
        });
        self.observation_valid.store(true, Ordering::Release);
    }

    fn turn(&self) -> Option<Arc<Turn>> {
        if self.disabled.load(Ordering::Acquire) || !self.observation_valid.load(Ordering::Acquire) {return None}
        let active = self.observed.try_lock().ok()?;
        if !self.observation_valid.load(Ordering::Acquire) { return None; }
        let active = active.as_ref()?;
        (self.live() && active.at.elapsed() < HEARTBEAT).then(|| active.turn.clone())
    }

    fn owns(&self, turn: &Arc<Turn>) -> bool {
        self.turn().is_some_and(|active| Arc::ptr_eq(turn, &active))
    }

    fn confirmed(&self, turn: &Arc<Turn>) -> bool {
        self.owns(turn)
            && (self.authorized)(&turn.session, Instant::now() + Duration::from_millis(500))
            && self.owns(turn)
    }
}

#[cfg(test)]
mod capability_shutdown_tests {
    use super::*;

    #[test]
    fn contended_gate_state_fails_closed_without_waiting() {
        let owner = Arc::new(Shared::new());
        let gate = Gate {
            channel: Channel::Discovery, workspace: None,
            disabled: AtomicBool::new(false), owner: Arc::downgrade(&owner),
            project: "fixture-project".into(), task: "fixture-task".into(),
            authorized: Arc::new(|_, _| true), port: 1,
            token: Mutex::new(Some(Zeroizing::new("fixture-token".into()))),
            bearer_hash: [0; 32], live: AtomicBool::new(true),
            busy: owner.local_tool_busy.clone(), observation_valid: AtomicBool::new(false), observed: Mutex::new(None),
            pending: Mutex::new(None),
        };
        gate.observe(Some(("session", "turn")));
        let previous = gate.turn().unwrap();
        gate.observe(Some(("session", "turn")));
        assert!(gate.owns(&previous));
        let token = gate.token.lock().unwrap();
        assert!(gate.take_capability().is_err());
        let observed = gate.observed.lock().unwrap();
        gate.observe(None);
        assert!(gate.turn().is_none());
        drop(observed);
        gate.observe(Some(("session", "turn")));
        assert!(gate.turn().is_some());
        assert!(!gate.owns(&previous));
        let observed = gate.observed.lock().unwrap();
        gate.disable();
        assert!(gate.disabled.load(Ordering::Acquire));
        drop(observed);
        drop(token);
        assert!(gate.take_capability().is_err());
        gate.disable();
        assert!(gate.token.lock().unwrap().is_none());
    }

    #[test]
    fn disabled_gate_does_not_issue_unclaimed_capability() {
        let owner = Arc::new(Shared::new());
        let gate = Gate {
            channel: Channel::Discovery,
            workspace: None,
            disabled: AtomicBool::new(true),
            owner: Arc::downgrade(&owner),
            project: "fixture-project".into(),
            task: "fixture-task".into(),
            authorized: Arc::new(|_, _| true),
            port: 1,
            token: Mutex::new(Some(Zeroizing::new("fixture-token".into()))),
            bearer_hash: [0; 32],
            live: AtomicBool::new(true),
            busy: owner.local_tool_busy.clone(),
            observation_valid: AtomicBool::new(false), observed: Mutex::new(None),
            pending: Mutex::new(None),
        };
        assert!(gate.take_capability().is_err());
        assert!(gate.token.lock().unwrap().is_some());
        gate.disable();
        assert!(gate.token.lock().unwrap().is_none());
    }
}

pub(super) struct Relay {
    gate: Arc<Gate>,
    worker: Option<thread::JoinHandle<()>>,
}

impl Relay {
    pub(super) fn start(shared: &Arc<Shared>, owner: &Owned, channel: Channel) -> Result<Self, ProcessError> {
        let (slot, enabled) = match channel {
            Channel::Images => (&shared.images, owner.enable_chat_images),
            Channel::Desktop => (&shared.desktop, owner.enable_desktop),
            Channel::Discovery => (&shared.discovery, owner.retained.is_none() && owner.enable_discovery),
            Channel::Workspace(toolset) => (&shared.workspace_gate,
                owner.retained.is_none() && owner.workspace_toolset == Some(toolset)),
        };
        if !cfg!(feature = "standalone-image") || !enabled
            || !matches!(&owner.package, Package::Native(_))
        {
            return Err(ProcessError::Rejected);
        }
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(|_| ProcessError::Rejected)?;
        listener.set_nonblocking(true).map_err(|_| ProcessError::Rejected)?;
        let port = listener.local_addr().map_err(|_| ProcessError::Rejected)?.port();
        let mut key = Zeroizing::new([0u8; 32]);
        getrandom::fill(&mut key[..]).map_err(|_| ProcessError::Rejected)?;
        let token = Zeroizing::new(URL_SAFE_NO_PAD.encode(&key[..]));
        let bearer_hash: [u8; 32] = Sha256::new().chain_update(b"Bearer ").chain_update(token.as_bytes()).finalize().into();
        if [&shared.images, &shared.desktop, &shared.workspace_gate, &shared.discovery].into_iter()
            .filter_map(|slot| slot.get()).any(|gate| gate.port == port || gate.bearer_hash == bearer_hash)
        {
            return Err(ProcessError::Rejected);
        }
        let gate = Arc::new(Gate {
            channel,
            disabled: AtomicBool::new(false),
            workspace: matches!(channel, Channel::Workspace(_)).then(|| (owner.roots.clone(), owner.root.clone())),
            owner: Arc::downgrade(shared),
            project: owner.project.clone(),
            task: owner.task.clone(),
            authorized: owner.confirmed_current.clone(),
            port, bearer_hash,
            token: Mutex::new(Some(token)),
            live: AtomicBool::new(true),
            busy: shared.local_tool_busy.clone(),
            observation_valid: AtomicBool::new(false), observed: Mutex::new(None),
            pending: Mutex::new(None),
        });
        slot.set(gate.clone()).map_err(|_| ProcessError::Rejected)?;
        let incoming = gate.clone();
        let worker = thread::Builder::new().name("musebench-local-tools".into())
            .spawn(move || listen(listener, incoming)).map_err(|_| {
                gate.revoke();
                ProcessError::Rejected
            })?;
        Ok(Self { gate, worker: Some(worker) })
    }
}

impl Drop for Relay {
    fn drop(&mut self) {
        self.gate.revoke();
        if let Some(worker) = self.worker.take() {
            // Revocation precedes waiting. A filesystem read may outlive its
            // cancellation, so never block the UI destructor indefinitely.
            let deadline = Instant::now() + Duration::from_millis(250);
            while !worker.is_finished() && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(5));
            }
            if worker.is_finished() && worker.join().is_err() {
                eprintln!("MuseBench local tool listener stopped unexpectedly.");
            }
            // Dropping an unfinished handle detaches the revoked listener.
            // Its gate and busy lease remain owned until the read exits.
        }
    }
}

fn listen(listener: TcpListener, gate: Arc<Gate>) {
    let mut clients: Vec<thread::JoinHandle<()>> = Vec::new();
    while gate.live() {
        let mut index = 0;
        while index < clients.len() {
            if clients[index].is_finished() {
                if clients.swap_remove(index).join().is_err() {
                    gate.revoke();
                    break;
                }
            } else {
                index += 1;
            }
        }
        match listener.accept() {
            Ok((socket, address)) => {
                if address.ip() != Ipv4Addr::LOCALHOST || clients.len() >= 4 { continue; }
                let Some(turn) = gate.turn() else {
                    http::error(&socket, 403, "Tool request rejected.");
                    continue;
                };
                let client = gate.clone();
                if let Ok(worker) = thread::Builder::new().name("musebench-local-call".into())
                    .spawn(move || serve(socket, client, turn))
                {
                    clients.push(worker);
                }
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => thread::sleep(Duration::from_millis(20)),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
    gate.revoke();
    drop(listener);
    for client in clients {
        if client.join().is_err() {
            eprintln!("MuseBench local tool request stopped unexpectedly.");
        }
    }
}

struct InFlight<'a> {
    gate: &'a Gate,
    ticket: Arc<Ticket>,
    delivered: bool,
}
impl Drop for InFlight<'_> {
    fn drop(&mut self) {
        self.ticket.cancelled.store(true, Ordering::SeqCst);
        if self.gate.channel == Channel::Discovery && !self.delivered
            && self.ticket.dispatched.load(Ordering::SeqCst)
        {
            self.gate.disable();
        }
        if let Ok(mut slot) = self.gate.pending.try_lock() {
            slot.take();
        } else {
            // A stale pending approval must never become a new request.
            self.gate.disabled.store(true, Ordering::Release);
        }
        self.gate.busy.store(false, Ordering::Release);
    }
}

fn serve_workspace(gate: &Gate, ticket: &Ticket, socket: &TcpStream, job: Job) {
    let Some((roots, root)) = &gate.workspace else { return };
    // A read may take longer than a heartbeat. Continually check the socket,
    // observed turn and database fence, and join the reader before releasing
    // the one-at-a-time gate. No source path is accepted from the host as root.
    let result = thread::scope(|scope| {
        let (send, receive) = mpsc::sync_channel(1);
        thread::Builder::new().name("musebench-workspace-read".into())
            .spawn_scoped(scope, move || {
                if ticket.current() {
                    let result = roots.workspace_analysis(&gate.project, &gate.task, root,
                        &job, &ticket.cancelled, ticket.deadline);
                    let _ = send.send(result);
                }
            }).ok()?;
        let mut checked = Instant::now();
        loop {
            if !ticket.current() {
                ticket.cancelled.store(true, Ordering::Release);
                return None;
            }
            if checked.elapsed() >= Duration::from_millis(500) {
                if !gate.confirmed(&ticket.turn) {
                    ticket.cancelled.store(true, Ordering::Release);
                    return None;
                }
                checked = Instant::now();
            }
            match receive.recv_timeout(Duration::from_millis(20)) {
                Ok(outcome) => return outcome.ok(),
                Err(RecvTimeoutError::Timeout) => (),
                Err(RecvTimeoutError::Disconnected) => return None,
            }
        }
    });
    match result {
        Some(value) if gate.confirmed(&ticket.turn) && ticket.current() =>
            http::workspace_result(socket, value, || ticket.current()),
        _ => http::error(socket, 409, "Workspace request cancelled or unavailable."),
    }
}

// True means a definite final receipt was delivered. Every other exit after
// dispatch (including partial HTTP writes or unwinding) retires the capability
// in InFlight::drop before the next request can acquire the shared slot.
fn serve_discovery(
    gate: &Gate, ticket: &Ticket, socket: &TcpStream, search: bool,
    answer: mpsc::Receiver<Answer>,
) -> bool {
    let mut checked = Instant::now();
    let result = loop {
        if !ticket.current() { break None; }
        if checked.elapsed() >= Duration::from_millis(500) {
            if !gate.confirmed(&ticket.turn) { break None; }
            checked = Instant::now();
        }
        match answer.recv_timeout(Duration::from_millis(20)) {
            Ok(Ok(value)) => break Some(value),
            Ok(Err(reason @ ("DISCOVERY_AUTHORIZATION"|"DISCOVERY_REDIRECT"))) if search && ticket.current()
                && ticket.dispatched.load(Ordering::SeqCst) && gate.confirmed(&ticket.turn) => {
                http::error(socket,409,reason);
                return true;
            }
            Ok(Err(_)) | Err(RecvTimeoutError::Disconnected) => break None,
            Err(RecvTimeoutError::Timeout) => continue,
        }
    };

    if let Some(value) = result {
        let unknown = value["outcome"] == "unknown";
        let final_receipt = if search {
            value["sources"].is_array() && value["omitted"].is_u64()
        } else {
            matches!(value["outcome"].as_str(), Some("completed" | "failed"))
        };
        if (final_receipt || unknown) && ticket.dispatched.load(Ordering::SeqCst)
            && ticket.current() && gate.confirmed(&ticket.turn)
        {
            if let Some(sent) = http::discovery_result(socket, value, search, || ticket.current()) {
                return sent && !unknown;
            }
        }
    }

    // Cancel before observing the launch bit. If mark_dispatch races this
    // branch, either the final current() fails, or we must assume execution.
    ticket.cancelled.store(true, Ordering::SeqCst);
    if ticket.dispatched.load(Ordering::SeqCst) {
        gate.disable();
        http::discovery_unknown(socket);
    } else {
        http::error(socket, 409, "Discovery request declined or no longer current.");
    }
    false
}

fn serve(socket: TcpStream, gate: Arc<Gate>, turn: Arc<Turn>) {
    if socket.set_nonblocking(true).is_err() { return; }
    let socket = Arc::new(socket);
    let action = match http::read(&socket, gate.channel, gate.port, &gate.bearer_hash, || gate.owns(&turn)) {
        Ok(action) => action,
        Err(code) => return http::error(&socket, code, "Tool request rejected."),
    };
    let activation = matches!(&action, Action::Desktop(op) if op.requires_dispatch());
    if gate.busy.swap(true, Ordering::AcqRel) {
        return http::error(&socket, 429, "Another local tool request is pending.");
    }
    let ticket = Arc::new(Ticket {
        gate: Arc::downgrade(&gate),
        socket: Arc::downgrade(&socket),
        turn,
        deadline: Instant::now() + if matches!(gate.channel, Channel::Workspace(_)) {
            Duration::from_secs(20)
        } else { EXPIRE },
        cancelled: AtomicBool::new(false),
        dispatched: AtomicBool::new(false),
    });
    let mut guard = InFlight { gate: &gate, ticket: ticket.clone(), delivered: false };
    let live = || ticket.current();
    if !gate.confirmed(&ticket.turn) || !live() {
        return http::error(&socket, 409, "The current chat changed.");
    }
    if let Action::Workspace(job) = action {
        return serve_workspace(&gate, &ticket, &socket, job);
    }
    let discovery = match &action {
        Action::Discovery(job) => Some(job.search),
        _ => None,
    };
    let (reply, answer) = mpsc::sync_channel(1);
    {
        let Ok(mut slot) = gate.pending.try_lock() else { return };
        if slot.is_some() || !live() { return; }
        *slot = Some((Approval {
            ticket: ticket.clone(),
            project: gate.project.clone(),
            task: gate.task.clone(),
            reply: Some(reply),
        }, action));
    }
    if let Some(search) = discovery {
        guard.delivered = serve_discovery(&gate, &ticket, &socket, search, answer);
        return;
    }
    // After handing a one-shot action to the UI, loss of the session or
    // approval socket cannot prove that the operation never ran.
    let changed = if activation {
        UNCERTAIN
    } else {
        "The current chat changed."
    };
    let mut checked = Instant::now();
    let result = loop {
        if !live() {
            let message = if activation { changed } else { "The request expired or was cancelled." };
            return http::error(&socket, 409, message);
        }
        if checked.elapsed() >= Duration::from_millis(500) {
            if !gate.confirmed(&ticket.turn) {
                ticket.cancelled.store(true, Ordering::Release);
                return http::error(&socket, 409, changed);
            }
            checked = Instant::now();
        }
        match answer.recv_timeout(Duration::from_millis(20)) {
            Ok(result) => break result,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) if activation => break Err(changed),
            Err(RecvTimeoutError::Disconnected) => break Err("The request was declined."),
        }
    };
    match result {
        Ok(_) if activation && !ticket.dispatched.load(Ordering::Acquire) =>
            http::error(&socket, 409, "The desktop action was not dispatched."),
        Ok(value) if gate.confirmed(&ticket.turn) && live() => http::result(&socket, value, live),
        Ok(_) => http::error(&socket, 409, changed),
        Err(message) => http::error(&socket, 409, message),
    }
}
