use super::{ordinary_control_grant::OrdinaryControlGrant, OrdinaryProfile};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    fmt::Write as _,
    io::{self, Read, Write},
    net::{Ipv4Addr, TcpListener, TcpStream},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OrdinaryControlRead {
    AppStatus,
    InspectUi,
    Diagnostics,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum OrdinaryControlDestination {
    Code,
    CodeSchedules,
    CloseDialog,
    Bot,
    Chat,
    Ideas,
    Goals,
    PersonalTool(&'static str),
    Work,
    Settings(&'static str),
    Customize(&'static str),
}

impl OrdinaryControlDestination {
    pub fn name(self) -> &'static str {
        match self {
            Self::Code => "code",
            Self::CodeSchedules => "codeSchedules",
            Self::CloseDialog => "closeDialog",
            Self::Work => "work",
            Self::Settings(_) => "settings",
            Self::Customize(_) => "customize",
            Self::Bot => "bot",
            Self::Chat => "chat",
            Self::Ideas => "ideas",
            Self::Goals => "goals",
            Self::PersonalTool(tool) => tool,
        }
    }
    pub fn personal(self) -> bool {
        matches!(self, Self::Bot | Self::Chat | Self::Ideas | Self::Goals | Self::PersonalTool(_))
    }
    pub fn personal_destination(self) -> &'static str {
        if matches!(self, Self::PersonalTool(_)) { "bot" } else { self.name() }
    }
}
#[derive(Clone, Copy)]
pub enum OrdinaryControlRequest {
    Read(OrdinaryControlRead),
    Navigate(OrdinaryControlDestination),
    Screenshot,
}

#[derive(Clone, Default)]
pub enum OrdinaryControlScope {
    #[default]
    ReadOnly,
    Navigation,
    WindowCapture,
    SelectedChat {
        project: String,
        task: String,
    },
    Workspace {
        personal: bool,
        chat: Option<(String, String)>,
    },
}
impl OrdinaryControlScope {
    pub fn allows_navigation(&self, destination: OrdinaryControlDestination) -> bool {
        match self {
            Self::Navigation => !destination.personal(),
            Self::Workspace { personal, .. } => !destination.personal() || *personal,
            _ => false,
        }
    }
    fn allows_capture(&self) -> bool {
        matches!(self, Self::WindowCapture | Self::Workspace { .. })
    }
    fn shared_chat(&self) -> Option<(&str, &str)> {
        match self {
            Self::SelectedChat { project, task } => Some((project, task)),
            Self::Workspace {
                chat: Some((project, task)),
                ..
            } => Some((project, task)),
            _ => None,
        }
    }
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct ControlChatRequest {
    pub(super) task_id: String,
    #[serde(default, deserialize_with = "required_cursor")]
    pub(super) before: Option<String>,
    #[serde(default = "default_page_size")]
    pub(super) limit: u8,
}
fn required_cursor<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<String>, D::Error> {
    String::deserialize(deserializer).map(Some)
}
fn default_page_size() -> u8 {
    20
}
fn valid_id(id: &str, limit: usize) -> bool {
    !id.is_empty() && id.encode_utf16().count() <= limit && !id.bytes().any(|c| c < 32 || c == 127)
}
enum LocalCall {
    Window(OrdinaryControlRequest),
    SelectedChat(ControlChatRequest),
}

#[derive(Deserialize)]
#[serde(
    tag = "name",
    content = "arguments",
    rename_all = "snake_case",
    deny_unknown_fields
)]
enum ToolCall {
    AppStatus(EmptyArguments),
    InspectUi(EmptyArguments),
    Navigate(NavigationArguments),
    ReadChat(ControlChatRequest),
    Diagnostics(EmptyArguments),
    Screenshot(EmptyArguments),
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EmptyArguments {}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NavigationArguments {
    target: String,
    #[serde(default, deserialize_with = "required_cursor")]
    section: Option<String>,
}

impl NavigationArguments {
    fn destination(&self) -> Option<OrdinaryControlDestination> {
        use OrdinaryControlDestination as D;
        const EXTENSIONS: [&str; 5] = ["skills", "plugins", "mcp", "connectors", "hooks"];
        const SETTINGS: [&str; 12] = [
            "general",
            "code",
            "shortcuts",
            "voice",
            "control",
            "updates",
            "about",
            "connection",
            "memory",
            "notifications",
            "data",
            "account",
        ];
        let section = self.section.as_deref();
        match (self.target.as_str(), section) {
            ("code", None) => Some(D::Code),
            ("codeSchedules", None) => Some(D::CodeSchedules),
            ("closeDialog", None) => Some(D::CloseDialog),
            ("work", None) => Some(D::Work),
            ("bot", None) => Some(D::Bot),
            ("chat", None) => Some(D::Chat),
            ("ideas", None) => Some(D::Ideas),
            ("goals", None) => Some(D::Goals),
            ("search", None) => Some(D::PersonalTool("search")),
            ("feed", None) => Some(D::PersonalTool("feed")),
            ("library", None) => Some(D::PersonalTool("library")),
            ("customize", None) => Some(D::Customize("skills")),
            ("settings", None) => Some(D::Settings("general")),
            ("settings", Some("customize")) => Some(D::Settings("skills")),
            ("settings", Some(id)) => SETTINGS
                .into_iter()
                .chain(EXTENSIONS)
                .find(|v| *v == id)
                .map(D::Settings),
            ("customize", Some(id)) => EXTENSIONS.into_iter().find(|v| *v == id).map(D::Customize),
            _ => None,
        }
    }
}

type Snapshot = Arc<dyn Fn(OrdinaryControlRead) -> Option<Value> + Send + Sync>;
type Dispatch = Arc<dyn Fn(OrdinaryControlRequest, Instant) -> Option<Value> + Send + Sync>;

/// A session-only stdio relay. Only an explicit action on the ordinary window
/// starts a listener. The original client discovers a new token for each grant.
pub struct OrdinaryControlRelay {
    live: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}
impl OrdinaryControlRelay {
    pub fn enable(profile: Arc<OrdinaryProfile>, snapshot: Snapshot) -> Result<Self, &'static str> {
        Self::enable_scoped(
            profile,
            OrdinaryControlScope::ReadOnly,
            Arc::new(move |request, _| match request {
                OrdinaryControlRequest::Read(read) => snapshot(read),
                OrdinaryControlRequest::Navigate(_) | OrdinaryControlRequest::Screenshot => None,
            }),
        )
    }

    pub fn enable_scoped(
        profile: Arc<OrdinaryProfile>,
        scope: OrdinaryControlScope,
        dispatch: Dispatch,
    ) -> Result<Self, &'static str> {
        let listener =
            TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(|_| "listener-unavailable")?;
        listener
            .set_nonblocking(true)
            .map_err(|_| "listener-unavailable")?;
        let port = listener
            .local_addr()
            .map_err(|_| "listener-unavailable")?
            .port();
        let mut random = Zeroizing::new([0u8; 32]);
        getrandom::fill(&mut *random).map_err(|_| "grant-unavailable")?;
        let mut token = Zeroizing::new(String::with_capacity(64));
        for b in random.iter() {
            write!(&mut *token, "{b:02x}").map_err(|_| "grant-unavailable")?;
        }
        let grant = OrdinaryControlGrant::publish(profile.clone(), port, &token)
            .map_err(|_| "private-discovery-unavailable")?;
        let live = Arc::new(AtomicBool::new(true));
        let thread_live = live.clone();
        let worker = thread::Builder::new().name("MuseBench local app control".into()).spawn(move || {
            let mut handler = Handler { profile, scope, dispatch, operations:Default::default(), events:Default::default() };
            while thread_live.load(Ordering::Acquire) {
                match listener.accept() {
                    Ok((mut socket, peer)) if peer.ip().is_loopback() => {
                        let read_deadline = Instant::now() + Duration::from_secs(2);
                        let parsed = read_call(&mut socket, port, &token, read_deadline, &thread_live, &handler.scope);
                        if !thread_live.load(Ordering::Acquire) {break;}
                        let deadline = if matches!(&parsed,Ok(LocalCall::Window(OrdinaryControlRequest::Screenshot))) || matches!(&parsed,Ok(LocalCall::Window(OrdinaryControlRequest::Navigate(d))) if d.personal()) {
                            Instant::now() + Duration::from_secs(6)
                        } else {read_deadline};
                        let reply = parsed.and_then(|call| {
                            let valid = grant.revalidate().is_ok() && thread_live.load(Ordering::Acquire);
                            if !valid {return Err(403);}
                            handler.call(call, deadline, &thread_live).ok_or(503)
                        });
                        let (status,body) = match reply {
                            Ok(block) => (200,json!({"content":[block]})),
                            Err(503) => (503,json!({"error":"The owning window is unavailable."})),
                            Err(code) => (code,json!({"error":"The local request was not accepted."})),
                        };
                        if thread_live.load(Ordering::Acquire) {
                            let _ = respond(&mut socket, status, body, deadline, &thread_live);
                        }
                    }
                    Ok(_) => (),
                    Err(e) if e.kind()==io::ErrorKind::WouldBlock => thread::park_timeout(Duration::from_millis(20)),
                    Err(e) if e.kind()==io::ErrorKind::Interrupted => (),
                    Err(_) => break,
                }
            }
            thread_live.store(false,Ordering::Release);
            // The worker owns discovery cleanup, including on unwind.
            drop(grant);
        }).map_err(|_|"relay-unavailable")?;
        Ok(Self {
            live,
            worker: Some(worker),
        })
    }
    pub fn running(&self) -> bool {
        self.live.load(Ordering::Acquire)
    }
    /// Refuse new reads immediately; the bounded socket worker observes this
    /// before responding. The owned grant is removed even with an idle peer.
    pub fn revoke(&self) {
        self.live.store(false, Ordering::Release);
        if let Some(worker) = &self.worker {
            worker.thread().unpark();
        }
    }
}
impl Drop for OrdinaryControlRelay {
    fn drop(&mut self) {
        self.revoke();
        if let Some(worker) = self.worker.take() {
            // Filesystem revalidation can block. Never wait for it on the
            // caller's thread. The revoked worker owns and drops the grant.
            if worker.is_finished() && worker.join().is_err() {
                eprintln!("MuseBench local control worker stopped unexpectedly.");
            }
        }
    }
}

struct Handler {
    profile: Arc<OrdinaryProfile>,
    scope: OrdinaryControlScope,
    dispatch: Dispatch,
    operations: std::collections::VecDeque<Value>,
    events: std::collections::VecDeque<Value>,
}

impl Handler {
    fn call(&mut self, call: LocalCall, deadline: Instant, live: &AtomicBool) -> Option<Value> {
        if !live.load(Ordering::Acquire) || Instant::now() >= deadline { return None; }
        let start = Instant::now();
        let request = match call {
            LocalCall::SelectedChat(args) => {
                let wire = self.read_selected_chat(&args, deadline, live)?;
                return Some(json!({"type":"text","text":wire}));
            }
            LocalCall::Window(request) => request,
        };
        let result = (self.dispatch)(request, deadline);
        match request {
            OrdinaryControlRequest::Read(OrdinaryControlRead::AppStatus) => {
                let wire=self.app_status(result?, deadline, live)?;
                Some(json!({"type":"text","text":wire}))
            }
            OrdinaryControlRequest::Screenshot => {
                let image = result?;
                (image["type"] == "image"
                    && image["mimeType"] == "image/jpeg"
                    && image["data"].as_str().is_some_and(|s| !s.is_empty()))
                .then_some(image)
            }
            OrdinaryControlRequest::Read(OrdinaryControlRead::Diagnostics) => {
                let mut health = result?;
                health.as_object_mut()?.remove("heldChatActivity");
                health["operations"] = json!(self.operations);
                health["events"] = json!(self.events);
                Some(json!({"type":"text","text":health.to_string()}))
            }
            request => {
                let operation = match request {
                    OrdinaryControlRequest::Read(OrdinaryControlRead::InspectUi) => {
                        Some(("inspect_ui", "none"))
                    }
                    OrdinaryControlRequest::Navigate(destination) => {
                        Some(("navigate", destination.name()))
                    }
                    _ => None,
                };
                if let Some((name, target)) = operation {
                    self.record(name, target, start, result.is_some());
                }
                let mut response=result?;
                response.as_object_mut()?.remove("heldChatActivity");
                Some(json!({"type":"text","text":response.to_string()}))
            }
        }
    }

    fn app_status(&self, mut before: Value, deadline: Instant, live: &AtomicBool) -> Option<String> {
        // Snapshot providers without a native window identity retain their own declared scope.
        let held=before.as_object_mut()?.remove("heldChatActivity");
        let Some(generation)=before["windowGeneration"].as_str() else {return Some(before.to_string())};
        if !live.load(Ordering::Acquire) || Instant::now()>=deadline {return None;}
        let project=before["selectedProjectId"].as_str();
        let task=before["selectedTaskId"].as_str();
        let source=(|| {
            let read_deadline=deadline.checked_sub(Duration::from_millis(450))?;
            if Instant::now()>=read_deadline {return None;}
            let roots=super::OrdinarySourceRoots::prepare(self.profile.clone()).ok()?;
            crate::storage::verify_migration_profile_ready(&roots).ok()?;
            roots.control_status_with_activity(project,task,held.as_ref().and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default(),read_deadline).ok()?
        })();
        if !live.load(Ordering::Acquire) || Instant::now()>=deadline {return None;}
        let mut after=(self.dispatch)(OrdinaryControlRequest::Read(OrdinaryControlRead::AppStatus),deadline)?;
        if !live.load(Ordering::Acquire) || after["windowGeneration"].as_str()!=Some(generation) || after["engine"]["windowOpen"]!=before["engine"]["windowOpen"]
            || after["selectedProjectId"]!=before["selectedProjectId"] || after["selectedTaskId"]!=before["selectedTaskId"] {return None;}
        match source {Some(chats)=>chats.merge(after),None=>{after.as_object_mut()?.remove("heldChatActivity");Some(after.to_string())}}
    }
    fn read_selected_chat(
        &self,
        args: &ControlChatRequest,
        deadline: Instant,
        live: &AtomicBool,
    ) -> Option<String> {
        let (project, task) = self.scope.shared_chat()?;
        let selected = || {
            if !live.load(Ordering::Acquire) || Instant::now() >= deadline {
                return false;
            }
            (self.dispatch)(
                OrdinaryControlRequest::Read(OrdinaryControlRead::AppStatus),
                deadline,
            )
            .is_some_and(|v| {
                v["selectedProjectId"].as_str() == Some(project)
                    && v["selectedTaskId"].as_str() == Some(task)
            })
        };
        if !selected() {
            return None;
        }
        let roots = super::OrdinarySourceRoots::prepare(self.profile.clone()).ok()?;
        crate::storage::verify_migration_profile_ready(&roots).ok()?;
        let wire = roots.control_chat_page(project, args, deadline).ok()??;
        selected().then_some(wire)
    }

    fn record(&mut self, name: &str, target: &str, start: Instant, success: bool) {
        let elapsed = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
        let mut phases = vec![json!({"phase":"dispatched","elapsedMs":0})];
        let (phase, outcome) = if success {
            phases.push(json!({"phase":"replied","elapsedMs":elapsed}));
            ("replied", "completed")
        } else {
            if self.events.len() == 20 {
                self.events.pop_front();
            }
            self.events.push_back(
                json!({"type":"window-request-unavailable","operation":name,"elapsedMs":elapsed}),
            );
            ("dispatched", "failed")
        };
        if self.operations.len() == 20 {
            self.operations.pop_front();
        }
        self.operations.push_back(json!({"operation":name,"target":target,"phase":phase,"outcome":outcome,"elapsedMs":elapsed,"phases":phases}));
    }
}

fn remaining(deadline: Instant, live: &AtomicBool) -> Result<Duration, u16> {
    if !live.load(Ordering::Acquire) {
        return Err(503);
    }
    deadline
        .checked_duration_since(Instant::now())
        .filter(|d| !d.is_zero())
        .map(|d| d.min(Duration::from_millis(100)))
        .ok_or(408)
}
fn read_more(
    socket: &mut TcpStream,
    buf: &mut [u8],
    deadline: Instant,
    live: &AtomicBool,
) -> Result<usize, u16> {
    loop {
        socket
            .set_read_timeout(Some(remaining(deadline, live)?))
            .map_err(|_| 400u16)?;
        match socket.read(buf) {
            Ok(0) => return Err(400),
            Ok(n) => return Ok(n),
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::TimedOut
                        | io::ErrorKind::WouldBlock
                        | io::ErrorKind::Interrupted
                ) =>
            {
                continue
            }
            Err(_) => return Err(400),
        }
    }
}
fn read_call(
    socket: &mut TcpStream,
    port: u16,
    token: &str,
    deadline: Instant,
    live: &AtomicBool,
    scope: &OrdinaryControlScope,
) -> Result<LocalCall, u16> {
    let mut packet = Zeroizing::new(Vec::with_capacity(4096));
    let mut scratch = Zeroizing::new([0u8; 1024]);
    let end = loop {
        if let Some(i) = packet.windows(4).position(|s| s == b"\r\n\r\n") {
            break i + 4;
        }
        if packet.len() >= 4096 {
            return Err(431);
        }
        let n = read_more(socket, &mut *scratch, deadline, live)?;
        packet.extend_from_slice(&scratch[..n]);
    };
    if end > 4096 {
        return Err(431);
    }
    let head = std::str::from_utf8(&packet[..end - 4]).map_err(|_| 400u16)?;
    let mut lines = head.split("\r\n");
    if lines.next() != Some("POST /call HTTP/1.1") {
        return Err(400);
    }
    let mut headers = std::collections::BTreeMap::new();
    for line in lines {
        let (k, v) = line.split_once(':').ok_or(400u16)?;
        if k.is_empty()
            || !k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            || v.bytes().any(|b| b < 32 || b == 127)
        {
            return Err(400);
        }
        if headers
            .insert(k.to_ascii_lowercase(), v.trim_matches(' '))
            .is_some()
        {
            return Err(400);
        }
    }
    if headers.contains_key("origin")
        || headers.contains_key("sec-fetch-site")
        || headers.get("host").copied() != Some(format!("127.0.0.1:{port}").as_str())
    {
        return Err(403);
    }
    let supplied = headers
        .get("authorization")
        .and_then(|s| s.strip_prefix("Bearer "))
        .ok_or(401u16)?;
    #[allow(deprecated)]
    if ring::constant_time::verify_slices_are_equal(supplied.as_bytes(), token.as_bytes()).is_err()
    {
        return Err(401);
    }
    if headers.contains_key("transfer-encoding")
        || headers.contains_key("expect")
        || headers.get("content-type") != Some(&"application/json")
    {
        return Err(400);
    }
    let digits = headers.get("content-length").ok_or(400u16)?;
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Err(400);
    }
    let size = digits.parse::<usize>().map_err(|_| 413u16)?;
    if size > 8192 {
        return Err(413);
    }
    let total = end + size;
    if packet.len() > total {
        return Err(400);
    }
    while packet.len() < total {
        let rem = (total - packet.len()).min(scratch.len());
        let n = read_more(socket, &mut scratch[..rem], deadline, live)?;
        packet.extend_from_slice(&scratch[..n]);
    }
    let payload = &packet[end..];
    if payload.trim_ascii_start().first() != Some(&b'{') {
        return Err(400);
    }
    let call: ToolCall = serde_json::from_slice(payload).map_err(|_| 400u16)?;
    match call {
        ToolCall::AppStatus(_) => Ok(LocalCall::Window(OrdinaryControlRequest::Read(
            OrdinaryControlRead::AppStatus,
        ))),
        ToolCall::InspectUi(_) => Ok(LocalCall::Window(OrdinaryControlRequest::Read(
            OrdinaryControlRead::InspectUi,
        ))),
        ToolCall::Navigate(args) => {
            let destination = args.destination().ok_or(400u16)?;
            if !scope.allows_navigation(destination) {
                return Err(403);
            }
            Ok(LocalCall::Window(OrdinaryControlRequest::Navigate(
                destination,
            )))
        }
        ToolCall::Diagnostics(_) => Ok(LocalCall::Window(OrdinaryControlRequest::Read(
            OrdinaryControlRead::Diagnostics,
        ))),
        ToolCall::Screenshot(_) if scope.allows_capture() => {
            Ok(LocalCall::Window(OrdinaryControlRequest::Screenshot))
        }
        ToolCall::Screenshot(_) => Err(403),
        ToolCall::ReadChat(args)
            if !valid_id(&args.task_id, 160)
                || args.before.as_ref().is_some_and(|id| !valid_id(id, 200))
                || !(1..=30).contains(&args.limit) =>
        {
            Err(400)
        }
        ToolCall::ReadChat(args)
            if scope
                .shared_chat()
                .is_some_and(|(_, task)| task == args.task_id) =>
        {
            Ok(LocalCall::SelectedChat(args))
        }
        ToolCall::ReadChat(_) => Err(403),
    }
}
fn respond(
    socket: &mut TcpStream,
    status: u16,
    body: Value,
    deadline: Instant,
    live: &AtomicBool,
) -> Result<(), u16> {
    let bytes = serde_json::to_vec(&body).map_err(|_| 500u16)?;
    let limit = if body["content"][0]["type"] == "image" {
        4 * 1024 * 1024
    } else {
        1024 * 1024
    };
    if bytes.len() > limit {
        return Err(500);
    }
    let reason = if status == 200 {
        "OK"
    } else {
        "Request rejected"
    };
    let header=format!("HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nCache-Control: no-store\r\nConnection: close\r\nContent-Length: {}\r\n\r\n",bytes.len());
    for mut part in [header.as_bytes(), bytes.as_slice()] {
        while !part.is_empty() {
            socket
                .set_write_timeout(Some(remaining(deadline, live)?))
                .map_err(|_| 500u16)?;
            match socket.write(part) {
                Ok(0) => return Err(500),
                Ok(n) => part = &part[n..],
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::WouldBlock
                            | io::ErrorKind::TimedOut
                            | io::ErrorKind::Interrupted
                    ) =>
                {
                    continue
                }
                Err(_) => return Err(500),
            }
        }
    }
    Ok(())
}
