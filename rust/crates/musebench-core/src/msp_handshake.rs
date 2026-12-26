//! Version-bound MSP handshake over UTF-8 NDJSON. Transport lifetime is owned by
//! the caller, which flushes the notification, half-closes input and waits
//! for the real peer's EOF and exit.
#[path="msp_model_switch.rs"]
mod model_switch;
#[path="msp_primary.rs"]
mod primary;
#[path="msp_primary_report.rs"]
mod primary_report;
#[path="msp_display_reason.rs"] mod display_reason;
pub use display_reason::{finish_notice, terminal_reason};
pub use primary::PrimaryAck;
#[path = "msp_children.rs"]
mod children;
#[path = "msp_compaction.rs"]
mod compaction;
#[path = "msp_queue.rs"]
mod queue;
pub use queue::{QueueProgress,QueueRow};
pub use compaction::CompactionView;
use crate::msp_inventory::Inventory;
use crate::msp_models::ModelCatalog;
pub use crate::msp_open::AppSessionConfig;
use crate::msp_open::{OpenedSession, Opening, StartParams};
#[path="msp_child_display.rs"]
mod child_display;
pub use child_display::{ChildActivityRow, ChildInspectionView};
use children::LiveChildren;
pub use children::{
    ChildReadAcknowledgement, ChildReadReply, ChildReadTarget, ChildControlInput, WorkflowChildReview, InteractiveChildAction, VerifiedChildInspection,
};
use serde::Serialize;
use serde_json::Value;

#[derive(Serialize)]
struct Initialize<'a> {
    jsonrpc: &'static str,
    id: u8,
    method: &'static str,
    params: Params<'a>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Params<'a> {
    client_info: ClientInfo<'a>,
    capabilities: Capabilities,
}
#[derive(Serialize)]
struct ClientInfo<'a> {
    name: &'a str,
    version: &'a str,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Capabilities {
    experimental_api: bool,
    user_input_dialogs: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    requested_capabilities: Option<[&'static str; 1]>,
}

pub const CURRENT_VERSION: &str = "1.5.1";
pub const CURRENT_FINGERPRINT: &str =
    "sha256:33703b4303bfe0605a52bb2b29607a34709f1cc25acc4e429b320079c97759d2";

// Windows 1.5.5-R11585.1, verified using the sessionless stdio handshake.
// Deliberately excluded from the interactive/retained-session allowlist.
pub const SAVED_CHAT_VERSION: &str = "1.5.5";
const SAVED_CHAT_FINGERPRINT: &str =
    "sha256:3021e84b1e324a9e5b68e24ad3434460aaee7c2c767f0bfe8fc862901f4b54d1";

pub fn fingerprint_for(version: &str) -> Option<&'static str> {
    match version {
        CURRENT_VERSION => Some(CURRENT_FINGERPRINT),
        VERSION => Some(FINGERPRINT),
        _ => None,
    }
}

pub const VERSION: &str = "1.4.14";
pub const FINGERPRINT: &str =
    "sha256:c94c3d1f2f51e6424074b9ec43eac3eedcf532d3dcd77351ec1383a87d3049c6";
pub const FRAME_BYTES: usize = 10_485_760; // Pinned SDK Connection default.
const MAX_INPUT_BYTES: usize = FRAME_BYTES * 2;
const MAX_LINES: u16 = 256;
const INITIALIZED: &[u8] = b"{\"jsonrpc\":\"2.0\",\"method\":\"initialized\"}\n";

/// ECMAScript String.trim used by the original controller for human-authored text.
pub fn source_trim(text:&str)->&str {
    text.trim_matches(|c| matches!(c, '\u{9}'..='\u{d}' | ' ' | '\u{a0}' | '\u{1680}' |
        '\u{2000}'..='\u{200a}' | '\u{2028}' | '\u{2029}' | '\u{202f}' | '\u{205f}' | '\u{3000}' | '\u{feff}'))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    State,
    Protocol,
    Capacity,
    Remote,
    Version,
    Fingerprint,
    UnexpectedEof,
    Cancelled,
    PeerExit,
    Io,
}
/// MSP rejected this query. The SDK leaves the underlying initialized
/// connection usable. Messages and additional error data are private.
#[derive(Debug, PartialEq, Eq)]
pub struct QueryError {
    pub code: i64,
    pub kind: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    New,
    Initializing,
    Answered,
    Listing(u64),
    Listed,
    Closing,
    Drained,
    Closed,
    Failed(Error),
}

enum ReadKind {
    Primary(String),
    SetModel(String),
    Fork(crate::msp_fork::ForkQuery),
    Models,
    PermissionProfiles,
    SessionAccess { id: String, workspace: String },
    Start,
    OpenedPolicy,
    Inventory,
    Roster,
    InspectChild(ChildReadTarget),
    ChildCommand(ChildReadTarget, String, InteractiveChildAction),
    PendingResponse(crate::msp_pending::ResponseSubmission),
    Compact(String),
    Steer { command: String, turn: String },
}
pub enum ReadResult {
    Primary(PrimaryAck),
    SetModel(bool),
    Fork(Result<crate::msp_fork::ForkReply,QueryError>),
    Models(Result<ModelCatalog, QueryError>),
    Permission(Result<bool, QueryError>),
    Session(Result<SessionAccess, QueryError>),
    Started(Result<OpenedSession, QueryError>),
    OpenedPolicy(Result<SessionAccess, QueryError>),
    Inventory(Result<Inventory, QueryError>),
    Roster(Result<crate::msp_roster::Roster, QueryError>),
    ChildInspection(ChildReadReply<VerifiedChildInspection>),
    ChildResult(ChildReadReply<ChildReadAcknowledgement>),
    PendingResponse(&'static str),
    Steering(SteeringOutcome),
    Compact,
}

#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub enum SteeringOutcome { Accepted, Rejected, Unconfirmed }

/// A point-in-time policy observation of one already-open session.
#[derive(Debug, PartialEq, Eq)]
pub struct SessionAccess {
    pub idle: bool,
    pub matches_restricted_policy: bool,
    pub reviewer_attached: Option<bool>,
    pub model_id: Option<String>,
    pub provider_id: Option<String>,
}
impl SessionAccess {
    pub(crate) fn read(value: &Value, id: &str, workspace: &str) -> Result<Self, Error> {
        let session = value
            .get("session")
            .filter(|s| s.is_object())
            .ok_or(Error::Protocol)?;
        if session["sessionId"] != id || session["workspaceRoot"] != workspace {
            return Err(Error::Protocol);
        }
        let state = &session["permissionState"];
        let axes = &state["axes"];
        let reviewer_attached = state["reviewerAttached"].as_bool();
        let matched = state["profileId"] == ":ask-me"
            && state["reviewerAuthority"] == "human"
            && reviewer_attached.is_some()
            && axes["filesystem"] == "sandboxed"
            && matches!(axes["network"].as_str(), Some("off" | "restricted"))
            && axes["approval"] == "onRequest"
            && axes["reviewer"] == "human"
            && session["approvalMode"]["mode"] == "onRequest";
        Ok(Self {
            idle: session["status"] == "idle" && session.get("activeTurnId") == Some(&Value::Null),
            matches_restricted_policy: matched,
            reviewer_attached,
            model_id: session["modelId"].as_str().filter(|s|s.len()<=200).map(str::to_owned),
            provider_id: session["providerId"].as_str().filter(|s|s.len()<=200).map(str::to_owned),
        })
    }
}
pub struct Handshake {
    expected_version: &'static str,
    expected_fingerprint: &'static str,
    phase: Phase,
    line: Vec<u8>,
    bytes: usize,
    lines: u16,
    next_id: u64,
    pending_read: Option<ReadKind>,
    result: Option<ReadResult>,
    experimental: bool,
    ask_me_available: bool,
    opening: Option<Opening>,
    interactive: bool,
    restricted_host: bool,
    durable: bool,
    opened_verified: bool,
    primary_turn: Option<String>,
    children: LiveChildren,
    queue: queue::Queue,
    compaction: compaction::Tracker,
}
impl Default for Handshake {
    fn default() -> Self {
        Self {
            expected_version: VERSION,
            expected_fingerprint: FINGERPRINT,
            phase: Phase::New,
            line: Vec::new(),
            bytes: 0,
            lines: 0,
            next_id: 2,
            pending_read: None,
            result: None,
            experimental: false,
            ask_me_available: false,
            opening: None,
            interactive: false,
            restricted_host: false,
            durable: false,
            opened_verified: false,
            primary_turn: None,
            children: LiveChildren::default(),
            queue: Default::default(),
            compaction: Default::default(),
        }
    }
}
impl Handshake {
    pub fn for_sessionless(version: &'static str) -> Result<Self, Error> {
        if version != SAVED_CHAT_VERSION {
            return Self::for_version(version);
        }
        Ok(Self {
            expected_version: SAVED_CHAT_VERSION,
            expected_fingerprint: SAVED_CHAT_FINGERPRINT,
            ..Self::default()
        })
    }

    pub fn for_version(version: &'static str) -> Result<Self, Error> {
        Ok(Self {
            expected_version: version,
            expected_fingerprint: fingerprint_for(version).ok_or(Error::Version)?,
            ..Self::default()
        })
    }
    pub fn host_version(&self) -> &'static str { self.expected_version }
    pub fn schema_fingerprint(&self) -> &'static str { self.expected_fingerprint }

    pub fn initialize(&mut self, name: &str, version: &str) -> Result<Vec<u8>, Error> {
        self.initialize_mode(name, version, false)
    }
    pub fn initialize_restricted_runtime(&mut self) -> Result<Vec<u8>, Error> {
        self.initialize_mode("musebench", "0.1.0", true)
    }
    fn initialize_mode(
        &mut self,
        name: &str,
        version: &str,
        interactive: bool,
    ) -> Result<Vec<u8>, Error> {
        if self.phase != Phase::New {
            return Err(self.state_error());
        }
        if self.expected_version == SAVED_CHAT_VERSION && interactive {
            return Err(Error::Version);
        }
        let identifier = |s: &str| {
            !s.is_empty()
                && s.len() <= 80
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        };
        if !identifier(name) || !identifier(version) {
            return Err(Error::Protocol);
        }
        let request = Initialize {
            jsonrpc: "2.0",
            id: 1,
            method: "initialize",
            params: Params {
                client_info: ClientInfo { name, version },
                capabilities: Capabilities {
                    experimental_api: true,
                    user_input_dialogs: interactive,
                    requested_capabilities: interactive.then_some(["sessionMcp"]),
                },
            },
        };
        let mut frame = serde_json::to_vec(&request).map_err(|_| Error::Protocol)?;
        frame.push(b'\n');
        self.interactive = interactive;
        self.phase = Phase::Initializing;
        Ok(frame)
    }
    fn state_error(&self) -> Error {
        if let Phase::Failed(e) = self.phase {
            e
        } else {
            Error::State
        }
    }
    /// A cancellation terminates pending exchanges immediately. The process
    /// owner also interrupts its pending I/O and reaps its child independently.
    pub fn cancel(&mut self) {
        if !matches!(self.phase, Phase::Closed | Phase::Failed(_)) {
            self.phase = Phase::Failed(Error::Cancelled);
            self.line.clear();
        }
    }
    fn push_inner(&mut self, bytes: &[u8]) -> Result<Option<&'static [u8]>, Error> {
        self.bytes = self
            .bytes
            .checked_add(bytes.len())
            .filter(|n| *n <= MAX_INPUT_BYTES)
            .ok_or(Error::Capacity)?;
        let mut notify = None;
        for chunk in bytes.split_inclusive(|b| *b == b'\n') {
            let body = chunk.strip_suffix(b"\n").unwrap_or(chunk);
            if body.len() > FRAME_BYTES.saturating_sub(self.line.len()) {
                return Err(Error::Capacity);
            }
            self.line.extend_from_slice(body);
            if chunk.len() == body.len() {
                continue;
            }
            self.lines += 1;
            if self.lines > MAX_LINES {
                return Err(Error::Capacity);
            }
            let text = std::str::from_utf8(&self.line).map_err(|_| Error::Protocol)?;
            if !text.trim().is_empty() {
                let mut v: Value = serde_json::from_str(text).map_err(|_| Error::Protocol)?;
                if v["jsonrpc"] != "2.0" || !v.is_object() {
                    return Err(Error::Protocol);
                }
                if v.get("method").is_some() {
                    // A notification carries no reply obligation. A server
                    // request would require a method outside this handshake.
                    if !v["method"].as_str().is_some_and(|s| !s.is_empty())
                        || v.get("id").is_some()
                        || v.get("result").is_some()
                        || v.get("error").is_some()
                    {
                        return Err(Error::Protocol);
                    }
                    if let Some(opening) = &mut self.opening {
                        let method = v["method"].as_str().ok_or(Error::Protocol)?;
                        let params = &v["params"];
                        let current_item = self.opened_verified
                            && matches!(method, "item/started" | "item/updated" | "item/completed")
                            && opening
                                .identity()
                                .is_ok_and(|(parent, _)| params["sessionId"] == parent)
                            && matches!(
                                params["item"]["kind"].as_str(),
                                Some("workflow" | "subagent")
                            )
                            && params["item"]["status"].is_string();
                        let context_item=self.opened_verified && matches!(method,"item/started"|"item/completed"|"item/updated")
                            && opening.identity().is_ok_and(|(s,_)|params["sessionId"]==s) && params["item"]["kind"]=="compaction";
                        if context_item {
                            if self.compaction.cursor(&v)? {self.compaction.observe(opening.identity()?.0,&params["item"],"live")?;}
                        } else if current_item {
                            if self.compaction.terminal.is_some() && params["item"]["status"]=="inProgress" && !(params["item"]["kind"]=="subagent" && matches!(params["item"]["controlStatus"].as_str(),Some("resultReady"|"closed"))) {self.compaction.children_outstanding=true;}
                            self.children
                                .observe_item(opening.identity()?.0, &params["item"]);
                        } else {
                            opening.notice(method, params)?;
                        }
                    }
                } else {
                    let expected = match self.phase {
                        Phase::Initializing => 1,
                        Phase::Listing(id) => id,
                        _ => return Err(Error::Protocol),
                    };
                    if v["id"].as_u64() != Some(expected)
                        || v.get("error").is_some() == v.get("result").is_some()
                    {
                        return Err(Error::Protocol);
                    }
                    if matches!(self.pending_read, Some(ReadKind::SetModel(_))) {
                        let Some(ReadKind::SetModel(command))=self.pending_read.take() else{return Err(Error::State)};
                        self.result=Some(ReadResult::SetModel(v["result"]["commandId"]==command && v["result"]["status"]=="accepted"));
                        self.phase=Phase::Listed;self.line.clear();continue;
                    }
                    if matches!(self.pending_read, Some(ReadKind::Primary(_))) {
                        let Some(ReadKind::Primary(command)) = self.pending_read.take() else { return Err(Error::State); };
                        let observed = PrimaryAck::read(&command, &v);
                        if let PrimaryAck::Accepted(turn) = &observed {
                            self.primary_turn = Some(turn.clone());
                            self.compaction.terminal = None;
                        }
                        self.result = Some(ReadResult::Primary(observed));
                        self.phase = Phase::Listed;
                        self.line.clear();
                        continue;
                    }
                    if matches!(self.pending_read,Some(ReadKind::Compact(_))) {
                        let Some(ReadKind::Compact(command))=self.pending_read.take() else{return Err(Error::State)};
                        self.compaction.acknowledge(&command,&v);
                        self.result=Some(ReadResult::Compact);
                        self.phase=Phase::Listed;self.line.clear();continue;
                    }
                    if matches!(self.pending_read, Some(ReadKind::Steer { .. })) {
                        let Some(ReadKind::Steer { command, turn }) = self.pending_read.take() else {
                            return Err(Error::State);
                        };
                        let status = if v["result"]["status"] == "accepted"
                            && v["result"]["turnId"] == turn
                            && v["result"]["commandId"] == command
                        {
                            SteeringOutcome::Accepted
                        } else if v["error"]["code"] == -32030 && v["error"]["message"].is_string() && v["error"]["data"]["kind"].is_string() {
                            SteeringOutcome::Rejected
                        } else {
                            SteeringOutcome::Unconfirmed
                        };
                        self.result = Some(ReadResult::Steering(status));
                        self.phase = Phase::Listed;
                        self.line.clear();
                        continue;
                    }
                    if matches!(self.pending_read,Some(ReadKind::PendingResponse(_))){
                        let Some(ReadKind::PendingResponse(submission))=self.pending_read.take() else{return Err(Error::State)};
                        self.result=Some(ReadResult::PendingResponse(submission.classify(&v)));
                        self.phase=Phase::Listed;
                        self.line.clear();
                        continue;
                    }
                    if let Some(err) = v.get("error") {
                        if !err["code"].is_i64()
                            || !err["message"].is_string()
                            || !(err["data"]["kind"].is_string()
                                || matches!(self.pending_read, Some(ReadKind::Inventory | ReadKind::Roster))
                                    && err["code"] == -32601
                                    && err.get("data").is_none())
                        {
                            return Err(Error::Protocol);
                        }
                        if matches!(self.phase, Phase::Listing(_)) {
                            let kind = err["data"]["kind"].as_str().unwrap_or("methodNotFound");
                            if kind.len() > 256 {
                                return Err(Error::Capacity);
                            }
                            let denial = QueryError {
                                code: err["code"].as_i64().ok_or(Error::Protocol)?,
                                kind: kind.to_owned(),
                            };
                            self.result =
                                Some(match self.pending_read.take().ok_or(Error::State)? {
                                    ReadKind::SetModel(_)|ReadKind::Primary(_)|ReadKind::PendingResponse(_)|ReadKind::Compact(_)|ReadKind::Steer{..} => unreachable!(),
                                    ReadKind::Fork(_)=>ReadResult::Fork(Err(denial)),
                                    ReadKind::Models => ReadResult::Models(Err(denial)),
                                    ReadKind::PermissionProfiles => {
                                        ReadResult::Permission(Err(denial))
                                    }
                                    ReadKind::SessionAccess { .. } => {
                                        ReadResult::Session(Err(denial))
                                    }
                                    ReadKind::Start => ReadResult::Started(Err(denial)),
                                    ReadKind::OpenedPolicy => ReadResult::OpenedPolicy(Err(denial)),
                                    ReadKind::Inventory => ReadResult::Inventory(Err(denial)),
                                    ReadKind::Roster => ReadResult::Roster(Err(denial)),
                                    ReadKind::InspectChild(_) => {
                                        ReadResult::ChildInspection(ChildReadReply::Refused(denial))
                                    }
                                    ReadKind::ChildCommand(target, command_id, action) => {
                                        ReadResult::ChildResult(if denial.code == -32030 {
                                            ChildReadReply::Refused(denial)
                                        } else {
                                            self.children.uncertain(&target);
                                            ChildReadReply::Unconfirmed { target, command_id, action }
                                        })
                                    }
                                });
                            self.phase = Phase::Listed;
                            self.line.clear();
                            continue;
                        }
                        return Err(Error::Remote);
                    }
                    if matches!(self.phase, Phase::Listing(_)) {
                        self.result = Some(match self.pending_read.take().ok_or(Error::State)? {
                            ReadKind::Roster => {
                                let parent = self.opening.as_ref()
                                    .filter(|o| self.opened_verified && o.undisturbed())
                                    .ok_or(Error::State)?.identity()?.0;
                                ReadResult::Roster(Ok(self.children.roster(parent, &v["result"])?))
                            }
                            ReadKind::Inventory => {
                                ReadResult::Inventory(Ok(Inventory::read(&v["result"])?))
                            }
                            ReadKind::SetModel(_)|ReadKind::Primary(_)|ReadKind::PendingResponse(_)|ReadKind::Compact(_)|ReadKind::Steer{..} => unreachable!(),
                            ReadKind::Fork(query)=>ReadResult::Fork(Ok(query.read(&v["result"])?)),
                            ReadKind::Models => {
                                ReadResult::Models(Ok(ModelCatalog::decode(v["result"].take())?))
                            }
                            ReadKind::PermissionProfiles => {
                                let profiles =
                                    v["result"]["profiles"].as_array().ok_or(Error::Protocol)?;
                                if profiles.len() > 256 {
                                    return Err(Error::Capacity);
                                }
                                self.ask_me_available = profiles.iter().any(|p| {
                                    p["profileId"] == ":ask-me"
                                        && p["available"] == true
                                        && p["reviewerAuthority"] == "human"
                                });
                                ReadResult::Permission(Ok(self.ask_me_available))
                            }
                            ReadKind::SessionAccess { id, workspace } => ReadResult::Session(Ok(
                                SessionAccess::read(&v["result"], &id, &workspace)?,
                            )),
                            ReadKind::Start => {
                                let opened = self
                                    .opening
                                    .as_mut()
                                    .ok_or(Error::State)?
                                    .acknowledge(&v["result"])?;
                                self.children.compaction_clear=opened.restored.as_ref().is_none_or(|s|s.compactions.is_empty());
                                self.children.control_clear =
                                    opened.restored.as_ref().is_none_or(|state| {
                                        state.pending_requests.is_empty()
                                            && state.compactions.is_empty()
                                    });
                                if let Some(restored) = &opened.restored {
                                    self.queue.restore(restored);
                                    self.compaction.restore(&opened.session_id,restored)?;
                                    self.children.ended = restored.ended_workflows.clone();
                                    for item in &restored.children {
                                        self.children.observe_item(&opened.session_id, item);
                                    }
                                }
                                ReadResult::Started(Ok(opened))
                            }
                            ReadKind::InspectChild(target) => {
                                ReadResult::ChildInspection(ChildReadReply::Verified(
                                    children::verify_inspection(target, &v["result"])?,
                                ))
                            }
                            ReadKind::ChildCommand(target, command_id, action) => {
                                ReadResult::ChildResult(
                                    match children::verify_ack(
                                        target.clone(),
                                        command_id.clone(),
                                        action,
                                        &v["result"],
                                    ) {
                                        Ok(ack) => ChildReadReply::Verified(ack),
                                        Err(_) => {
                                            self.children.uncertain(&target);
                                            ChildReadReply::Unconfirmed { target, command_id, action }
                                        }
                                    },
                                )
                            }
                            ReadKind::OpenedPolicy => ReadResult::OpenedPolicy(Ok(self
                                .opening
                                .as_ref()
                                .ok_or(Error::State)?
                                .verify(&v["result"])?)),
                        });
                        self.phase = Phase::Listed;
                        self.line.clear();
                        continue;
                    }
                    let result = &v["result"];
                    let schema = &result["schema"];
                    let server = &result["serverInfo"];
                    if !server["name"].is_string()
                        || !server["version"].is_string()
                        || !schema["fingerprint"].is_string()
                        || !schema["version"].is_u64()
                        || !result["experimentalApi"].is_boolean()
                        || !result["grantedCapabilities"]
                            .as_array()
                            .is_some_and(|values| values.iter().all(Value::is_string))
                        || !result["museHome"].is_string()
                        || !result["userAgent"].is_string()
                        || !matches!(result["platformFamily"].as_str(), Some("unix" | "windows"))
                        || !matches!(
                            result["platformOs"].as_str(),
                            Some("macos" | "linux" | "windows")
                        )
                        || [
                            "sandboxAvailability",
                            "sandboxUnavailableReason",
                            "sessionDurability",
                        ]
                        .iter()
                        .any(|k| result.get(k).is_some_and(|v| !v.is_string()))
                    {
                        return Err(Error::Protocol);
                    }
                    if schema["version"] != 1 || server["version"] != self.expected_version
                        || (self.expected_version == SAVED_CHAT_VERSION
                            && (schema["compatibilityEpoch"] != 2
                                || result["platformFamily"] != "windows"
                                || result["platformOs"] != "windows"
                                || result["experimentalApi"] != true))
                        || schema.get("compatibilityEpoch").is_some_and(|epoch| {
                            !epoch.is_u64() || (self.expected_version == CURRENT_VERSION && epoch != 2)
                        })
                    {
                        return Err(Error::Version);
                    }
                    if schema["fingerprint"] != self.expected_fingerprint {
                        return Err(Error::Fingerprint);
                    }
                    self.experimental = result["experimentalApi"] == true;
                    self.durable = result
                        .get("sessionDurability")
                        .is_none_or(|v| v == "durable");
                    self.restricted_host = result["sandboxAvailability"] == "available"
                        && result["grantedCapabilities"]
                            .as_array()
                            .is_some_and(|caps| caps.iter().any(|c| c == "sessionMcp"));
                    self.phase = Phase::Answered;
                    notify = Some(INITIALIZED);
                }
            }
            self.line.clear();
        }
        Ok(notify)
    }
    pub fn receive(&mut self, bytes: &[u8]) -> Result<Option<&'static [u8]>, Error> {
        if !matches!(
            self.phase,
            Phase::Initializing
                | Phase::Answered
                | Phase::Listing(_)
                | Phase::Listed
                | Phase::Closing
        ) {
            return Err(self.state_error());
        }
        let result = self.push_inner(bytes).and_then(|notification| {
            if matches!(self.result, Some(ReadResult::Inventory(Ok(_)) | ReadResult::Roster(Ok(_))))
                && (!self.opened_verified
                    || !self.opening.as_ref().is_some_and(Opening::undisturbed))
            {
                Err(Error::State)
            } else {
                Ok(notification)
            }
        });
        if let Err(e) = result {
            self.phase = Phase::Failed(e);
            self.line.clear();
        }
        result
    }
    /// Called by the owner after flushing initialized, or after consuming the
    /// last model/list result. A session-scoped read must use its owned session ID.
    pub fn list_models(&mut self, session_id: Option<&str>) -> Result<Vec<u8>, Error> {
        self.start_read("model/list", session_id, ReadKind::Models)
    }
    /// Get the host catalog before inspecting a retained ordinary session.
    pub fn list_permission_profiles(&mut self) -> Result<Vec<u8>, Error> {
        if !self.experimental {
            return Err(Error::State);
        }
        let frame =
            self.start_read("permissionProfile/list", None, ReadKind::PermissionProfiles)?;
        self.ask_me_available = false;
        Ok(frame)
    }
    pub fn read_session_access(&mut self, id: &str, workspace: &str) -> Result<Vec<u8>, Error> {
        if !self.ask_me_available
            || workspace.is_empty()
            || workspace.len() > 32768
            || workspace.chars().any(char::is_control)
        {
            return Err(Error::State);
        }
        self.start_read(
            "session/read",
            Some(id),
            ReadKind::SessionAccess {
                id: id.to_owned(),
                workspace: workspace.to_owned(),
            },
        )
    }
    /// Opens once. A lost acknowledgement leaves the result uncertain; the
    /// owner must close this connection and reconcile before another attempt.
    pub fn start_restricted_session(
        &mut self,
        workspace: &str,
        command_id: &str,
    ) -> Result<Vec<u8>, Error> {
        self.start_with_config(workspace, command_id, None)
    }

    pub fn start_app_session(&mut self, workspace: &str, command_id: &str, config: AppSessionConfig<'_>) -> Result<Vec<u8>, Error> {
        self.start_with_config(workspace, command_id, Some(config))
    }

    fn start_with_config(&mut self, workspace: &str, command_id: &str, config: Option<AppSessionConfig<'_>>) -> Result<Vec<u8>, Error> {
        self.can_open()?;
        let opening = Opening::new(workspace, command_id)?;
        let params = StartParams {
            workspace_root: workspace,
            permission_profile: ":ask-me",
            approval_mode: "onRequest",
            command_id,
            config,
        };
        let frame = self.request("session/start", params, ReadKind::Start)?;
        self.children.remember_command(command_id)?;
        self.opening = Some(opening);
        Ok(frame)
    }
    fn can_open(&self) -> Result<(), Error> {
        if self.interactive
            && self.restricted_host
            && self.ask_me_available
            && self.opening.is_none()
        {
            Ok(())
        } else {
            Err(Error::State)
        }
    }
    pub fn resume_restricted_session(
        &mut self,
        workspace: &str,
        session_id: &str,
        command_id: &str,
    ) -> Result<Vec<u8>, Error> {
        self.resume_with_config(workspace, session_id, command_id, None)
    }

    pub fn resume_app_session(&mut self, workspace: &str, session_id: &str, command_id: &str, config: AppSessionConfig<'_>) -> Result<Vec<u8>, Error> {
        self.resume_with_config(workspace, session_id, command_id, Some(config))
    }

    fn resume_with_config(&mut self, workspace: &str, session_id: &str, command_id: &str, config: Option<AppSessionConfig<'_>>) -> Result<Vec<u8>, Error> {
        self.can_open()?;
        if !self.durable {
            return Err(Error::State);
        }
        let opening = Opening::restore(workspace, command_id, session_id)?;
        #[derive(Serialize)]
        #[serde(rename_all = "camelCase")]
        struct Resume<'a> {
            session_id: &'a str,
            exclude_items: bool,
            history: &'static str,
            command_id: &'a str,
            #[serde(skip_serializing_if = "Option::is_none")]
            config: Option<AppSessionConfig<'a>>,
        }
        let frame = self.request(
            "session/resume",
            Resume {
                session_id,
                exclude_items: false,
                history: "snapshot",
                command_id,
                config,
            },
            ReadKind::Start,
        )?;
        self.children.remember_command(command_id)?;
        self.opening = Some(opening);
        Ok(frame)
    }

    /// Uses only the session identity the same connection acknowledged.
    pub fn read_opened_policy(&mut self) -> Result<Vec<u8>, Error> {
        let (id, _) = self.opening.as_ref().ok_or(Error::State)?.identity()?;
        let id = id.to_owned();
        let frame = self.start_read("session/read", Some(&id), ReadKind::OpenedPolicy)?;
        self.opened_verified = false;
        Ok(frame)
    }
    /// Re-read current permission axes after admission. An idle resumed session can
    /// legitimately have finished the turn that was active at the original opening.
    pub fn read_current_access(&mut self) -> Result<Vec<u8>, Error> {
        let (id, workspace) = self.opening.as_ref().ok_or(Error::State)?.identity()?;
        let read = ReadKind::SessionAccess { id: id.to_owned(), workspace: workspace.to_owned() };
        self.read_opened("session/read", read)
    }
    /// Scoped by the last verified session, including changes received since
    /// that read. The pinned host can explicitly report method-not-found.
    pub fn read_opened_inventory(&mut self) -> Result<Vec<u8>, Error> {
        self.read_opened("mcpServer/list",ReadKind::Inventory)
    }
    /// Read only the verified open parent. A roster row never creates an
    /// actionable child identity or changes the observed transcript.
    pub fn read_opened_roster(&mut self) -> Result<Vec<u8>, Error> {
        if self.host_version() != CURRENT_VERSION {
            return Err(Error::State);
        }
        self.read_opened("subagent/list", ReadKind::Roster)
    }

    fn fork_parent(&self) -> Result<(&str, &str), Error> {
        if !self.durable
            || !self.opened_verified
            || !matches!(self.phase, Phase::Listed)
            || self.result.is_some()
        {
            return Err(Error::State);
        }
        self.opening
            .as_ref()
            .filter(|o| o.undisturbed())
            .ok_or(Error::State)?
            .identity()
    }
    pub fn review_fork_source(&mut self) -> Result<Vec<u8>, Error> {
        let (session, cwd) = self.fork_parent()?;
        let query = crate::msp_fork::ForkQuery::Source {
            session: session.into(),
            workspace: cwd.into(),
        };
        let p = serde_json::json!({"sessionId":session,"excludeItems":false});
        self.request("session/read", p, ReadKind::Fork(query))
    }
    pub fn create_reviewed_fork(
        &mut self,
        source: &crate::msp_fork::ForkSource,
        cut: Option<&str>,
        command: &str,
    ) -> Result<Vec<u8>, Error> {
        if self.fork_parent()?.0 != source.session() || !source.supports_cut(cut) {
            return Err(Error::State);
        }
        self.children.remember_command(command)?;
        let mut p = serde_json::json!({"sessionId":source.session(),"excludeItems":false,"commandId":command});
        if let Some(turn) = cut {
            p["cutPoint"] = serde_json::json!({"lastTurnId":turn});
        }
        self.request(
            "session/fork",
            p,
            ReadKind::Fork(crate::msp_fork::ForkQuery::Create {
                source: source.clone(),
                cut: cut.map(str::to_owned),
                command: command.into(),
            }),
        )
    }
    pub fn verify_fork_child(
        &mut self,
        source: &crate::msp_fork::ForkSource,
        cut: Option<&str>,
        fork_command: &str,
        child: &crate::msp_fork::ForkChild,
    ) -> Result<Vec<u8>, Error> {
        if self.fork_parent()?.0 != source.session() || source.session() == child.session() {
            return Err(Error::State);
        }
        self.request(
            "session/read",
            serde_json::json!({"sessionId":child.session(),"excludeItems":false}),
            ReadKind::Fork(crate::msp_fork::ForkQuery::Verify {
                source: source.clone(),
                cut: cut.map(str::to_owned),
                command: fork_command.into(),
                child: child.clone(),
            }),
        )
    }
    pub fn leave_fork_child(
        &mut self,
        source: &crate::msp_fork::ForkSource,
        child: &crate::msp_fork::ForkChild,
        command: &str,
    ) -> Result<Vec<u8>, Error> {
        if self.fork_parent()?.0 != source.session() || source.session() == child.session() {
            return Err(Error::State);
        }
        self.children.remember_command(command)?;
        self.request(
            "session/leave",
            serde_json::json!({"sessionId":child.session(),"commandId":command}),
            ReadKind::Fork(crate::msp_fork::ForkQuery::Leave {
                command: command.into(),
            }),
        )
    }
    pub fn steer_restored_turn(
        &mut self,
        live: &crate::msp_pending::PendingState,
        session: &str,
        turn: &str,
        command: &str,
        text: &str,
    ) -> Result<Vec<u8>, Error> {
        self.steer_with_images(live, session, turn, command, text, &[])
    }
    pub fn steer_with_images(
        &mut self,
        live: &crate::msp_pending::PendingState,
        session: &str,
        turn: &str,
        command: &str,
        text: &str,
        images: &[(String, String)],
    ) -> Result<Vec<u8>, Error> {
        let opening = self.opening.as_ref().filter(|o| o.undisturbed()).ok_or(Error::State)?;
        if !self.opened_verified || !matches!(self.phase, Phase::Listed) || self.result.is_some()
            || session != opening.identity()?.0 || self.primary_turn.as_deref().or_else(||opening.restored_active_turn()) != Some(turn)
            || live.session_id() != session || live.active_turn() != Some(turn) || live.has_pending()
        {
            return Err(Error::State);
        }
        if source_trim(text).is_empty() || text.encode_utf16().count() > 64000 {
            return Err(Error::Protocol);
        }
        let input = primary::turn_input(text, images)?;
        self.children.remember_command(command)?;
        self.request(
            "turn/steer",
            serde_json::json!({
                "sessionId":session,"expectedTurnId":turn,"commandId":command,
                "input":input
            }),
            ReadKind::Steer { command: command.into(), turn: turn.into() },
        )
    }
    pub fn submit_pending_response(&mut self,submission:crate::msp_pending::ResponseSubmission)->Result<Vec<u8>,Error>{
        if !self.opened_verified||!matches!(self.phase,Phase::Listed)||self.result.is_some(){return Err(self.state_error());}
        let open=self.opening.as_ref().filter(|o|o.undisturbed()).ok_or(Error::State)?;
        if submission.params["sessionId"]!=open.identity()?.0{return Err(Error::State);}
        let method=submission.method;
        if !matches!(method,"approval/decide"|"userInput/answer"|"userInput/cancel"){return Err(Error::State);}
        let params=submission.params.clone();
        self.request(method,&params,ReadKind::PendingResponse(submission))
    }
    pub fn read_opened_models(&mut self)->Result<Vec<u8>,Error>{
        self.read_opened("model/list",ReadKind::Models)
    }
    fn read_opened(&mut self,method:&'static str,kind:ReadKind)->Result<Vec<u8>,Error>{
        let opening = self
            .opening
            .as_ref()
            .filter(|o| self.opened_verified && o.undisturbed())
            .ok_or(Error::State)?;
        let id = opening.identity()?.0.to_owned();
        self.start_read(method,Some(&id),kind)
    }
    fn start_read(
        &mut self,
        method: &'static str,
        session_id: Option<&str>,
        kind: ReadKind,
    ) -> Result<Vec<u8>, Error> {
        if self.expected_version == SAVED_CHAT_VERSION && session_id.is_some() {
            return Err(Error::State);
        }
        if !matches!(self.phase, Phase::Answered | Phase::Listed) || self.result.is_some() {
            return Err(self.state_error());
        }
        if session_id
            .is_some_and(|s| s.is_empty() || s.len() > 512 || s.chars().any(char::is_control))
        {
            return Err(Error::Protocol);
        }
        #[derive(Serialize)]
        struct ListParams<'a> {
            #[serde(rename = "sessionId", skip_serializing_if = "Option::is_none")]
            session_id: Option<&'a str>,
        }
        self.request(method, ListParams { session_id }, kind)
    }
    fn request<P: Serialize>(
        &mut self,
        method: &'static str,
        params: P,
        kind: ReadKind,
    ) -> Result<Vec<u8>, Error> {
        if self.expected_version == SAVED_CHAT_VERSION && method != "model/list" {
            return Err(Error::State);
        }
        if !matches!(self.phase, Phase::Answered | Phase::Listed) || self.result.is_some() {
            return Err(self.state_error());
        }
        #[derive(Serialize)]
        struct Request<P> {
            jsonrpc: &'static str,
            id: u64,
            method: &'static str,
            params: P,
        }
        let id = self.next_id;
        if id > 9_007_199_254_740_991 {
            return Err(Error::Capacity);
        }
        let mut bytes = serde_json::to_vec(&Request {
            jsonrpc: "2.0",
            id,
            method,
            params,
        })
        .map_err(|_| Error::Protocol)?;
        bytes.push(b'\n');
        self.next_id += 1;
        self.pending_read = Some(kind);
        self.phase = Phase::Listing(id);
        Ok(bytes)
    }
    /// A batch containing a valid reply followed by a protocol failure must
    /// never publish the interim catalog. Check the terminal phase before taking it.
    pub fn take_read_result(&mut self) -> Option<ReadResult> {
        if self.phase == Phase::Listed {
            let mut result = self.result.take();
            if let Some(ReadResult::OpenedPolicy(Ok(access))) = &mut result {
                access.matches_restricted_policy &=
                    self.opening.as_ref().is_some_and(Opening::undisturbed);
                self.opened_verified = access.matches_restricted_policy;
            }
            if let Some(value) = &mut result {
                self.validate_child_publication(value);
            }
            result
        } else {
            None
        }
    }
    pub fn take_model_catalog(&mut self) -> Option<Result<ModelCatalog, QueryError>> {
        match self.take_read_result() {
            Some(ReadResult::Models(value)) => Some(value),
            Some(other) => {
                self.result = Some(other);
                None
            }
            None => None,
        }
    }
    /// Call after flushing initialized or consuming the final query result.
    pub fn begin_close(&mut self) -> Result<(), Error> {
        if !matches!(self.phase, Phase::Answered | Phase::Listed) || self.result.is_some() {
            return Err(self.state_error());
        }
        self.phase = Phase::Closing;
        Ok(())
    }
    pub fn eof(&mut self) -> Result<(), Error> {
        if let Phase::Failed(e) = self.phase {
            return Err(e);
        }
        if matches!(self.phase, Phase::Drained | Phase::Closed) {
            return Err(Error::State);
        }
        if self.phase != Phase::Closing || !self.line.is_empty() {
            self.phase = Phase::Failed(Error::UnexpectedEof);
            return Err(Error::UnexpectedEof);
        }
        self.phase = Phase::Drained;
        Ok(())
    }
    /// EOF alone cannot establish a clean process exit. Only the process owner
    /// can supply this final observation after the stream has drained.
    pub fn finish(&mut self, clean_peer_exit: bool) -> Result<(), Error> {
        if self.phase != Phase::Drained {
            return Err(self.state_error());
        }
        if !clean_peer_exit {
            self.phase = Phase::Failed(Error::PeerExit);
            return Err(Error::PeerExit);
        }
        self.phase = Phase::Closed;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn started() -> Handshake {
        let mut handshake = Handshake::default();
        handshake.initialize("MuseBench", "1.0.0").unwrap();
        handshake
    }
    fn response() -> Value {
        json!({"jsonrpc":"2.0","id":1,"result":{"experimentalApi":true,"grantedCapabilities":[],"museHome":"fixture","platformFamily":"windows","platformOs":"windows","schema":{"version":1,"fingerprint":FINGERPRINT},"serverInfo":{"name":"🧪","version":VERSION},"userAgent":"fixture"}})
    }
    fn ndjson(value: Value) -> Vec<u8> {
        let mut line = serde_json::to_vec(&value).unwrap();
        line.extend_from_slice(b"\r\n");
        line
    }
    #[test]
    fn saved_chat_cli_accepts_only_verified_sessionless_reads() {
        assert!(Handshake::for_version(SAVED_CHAT_VERSION).is_err());
        assert!(Handshake::for_sessionless("1.5.6").is_err());
        let mut peer = Handshake::for_sessionless(SAVED_CHAT_VERSION).unwrap();
        assert_eq!(peer.initialize_restricted_runtime(), Err(Error::Version));
        let mut reply = response();
        reply["result"]["serverInfo"]["version"] = json!(SAVED_CHAT_VERSION);
        reply["result"]["schema"]["fingerprint"] = json!(SAVED_CHAT_FINGERPRINT);
        reply["result"]["schema"]["compatibilityEpoch"] = json!(2);
        let initialize = |reply| {
            let mut peer = Handshake::for_sessionless(SAVED_CHAT_VERSION)?;
            peer.initialize("musebench_catalog", "0.1.0")?;
            peer.receive(&ndjson(reply))?;
            Ok::<_, Error>(peer)
        };
        let mut peer = initialize(reply.clone()).unwrap();
        assert_eq!(peer.list_permission_profiles(), Err(Error::State));
        assert_eq!(peer.list_models(Some("session")), Err(Error::State));
        assert!(peer.list_models(None).is_ok());
        for (pointer, value, expected) in [
            ("/result/schema/compatibilityEpoch", json!(null), Error::Version),
            ("/result/schema/compatibilityEpoch", json!(3), Error::Version),
            ("/result/schema/fingerprint", json!(CURRENT_FINGERPRINT), Error::Fingerprint),
            ("/result/serverInfo/version", json!(CURRENT_VERSION), Error::Version),
            ("/result/platformOs", json!("linux"), Error::Version),
            ("/result/experimentalApi", json!(false), Error::Version),
        ] {
            let mut wrong = reply.clone();
            *wrong.pointer_mut(pointer).unwrap() = value;
            assert_eq!(initialize(wrong).err(), Some(expected));
        }
    }

    #[test]
    fn pinned_cli_pairs_require_the_matching_banner_server_and_schema() {
        use crate::runtime_state::matches_muse_version_for;
        assert!(matches_muse_version_for("Muse CLI v1.5.1 (R11278.1)", CURRENT_VERSION));
        assert!(!matches_muse_version_for("1.4.14", CURRENT_VERSION));
        assert!(!matches_muse_version_for("1.5.2", "1.5.2"));
        let check = |expected, version: &str, fingerprint: &str, epoch: u64| {
            let mut peer = Handshake::for_version(expected)?;
            peer.initialize("MuseBench", "1.0.0")?;
            let mut reply = response();
            reply["result"]["serverInfo"]["version"] = json!(version);
            reply["result"]["schema"]["fingerprint"] = json!(fingerprint);
            reply["result"]["schema"]["compatibilityEpoch"] = json!(epoch);
            peer.receive(&ndjson(reply))
        };
        assert!(check(CURRENT_VERSION, CURRENT_VERSION, CURRENT_FINGERPRINT, 2).is_ok());
        assert_eq!(check(VERSION, CURRENT_VERSION, CURRENT_FINGERPRINT, 2), Err(Error::Version));
        assert_eq!(check(CURRENT_VERSION, CURRENT_VERSION, FINGERPRINT, 2), Err(Error::Fingerprint));
        assert_eq!(check(CURRENT_VERSION, CURRENT_VERSION, CURRENT_FINGERPRINT, 3), Err(Error::Version));
    }

    #[test]
    fn fragmented_frames_notifications_and_observed_exit() {
        for clean in [true, false] {
            let mut session = started();
            let mut frames = b" \r\n".to_vec();
            frames.extend(ndjson(
                json!({"jsonrpc":"2.0","method":"future/notice","params":{"text":"通知"}}),
            ));
            frames.extend(ndjson(response()));
            let mut writes = Vec::new();
            for chunk in frames.chunks(1) {
                if let Some(line) = session.receive(chunk).unwrap() {
                    writes.push(line);
                }
            }
            assert_eq!(writes, [INITIALIZED]);
            session.begin_close().unwrap();
            session.eof().unwrap();
            assert_eq!(
                session.finish(clean),
                if clean { Ok(()) } else { Err(Error::PeerExit) }
            );
        }
    }
    #[test]
    fn mismatches_remote_errors_limits_and_cancellation_are_terminal() {
        let mut wrong_version = response();
        wrong_version["result"]["schema"]["version"] = json!(2);
        let mut wrong_server = response();
        wrong_server["result"]["serverInfo"]["version"] = json!("2.0");
        let mut wrong_hash = response();
        wrong_hash["result"]["schema"]["fingerprint"] = json!("other");
        let mut missing = response();
        missing["result"]
            .as_object_mut()
            .unwrap()
            .remove("grantedCapabilities");
        let mut wrong_id = response();
        wrong_id["id"] = json!("1");
        let cases = [
            (wrong_version, Error::Version),
            (wrong_server, Error::Version),
            (wrong_hash, Error::Fingerprint),
            (missing, Error::Protocol),
            (wrong_id, Error::Protocol),
            (
                json!({"jsonrpc":"2.0","id":1,"method":"server/request"}),
                Error::Protocol,
            ),
            (
                json!({"jsonrpc":"2.0","id":1,"error":{"code":-32601,"message":"fixture"}}),
                Error::Protocol,
            ),
            (
                json!({"jsonrpc":"2.0","id":1,"error":{"code":-32601,"message":"fixture","data":{"kind":"unavailable"}}}),
                Error::Remote,
            ),
        ];
        for (frame, error) in cases {
            let mut session = started();
            assert_eq!(session.receive(&ndjson(frame)), Err(error));
            assert_eq!(session.eof(), Err(error));
        }
        let mut session = started();
        session.receive(&ndjson(response())).unwrap();
        assert_eq!(session.receive(&ndjson(response())), Err(Error::Protocol));
        let mut session = started();
        session.receive(&ndjson(response())).unwrap();
        session.begin_close().unwrap();
        session.receive(b"{").unwrap();
        assert_eq!(session.eof(), Err(Error::UnexpectedEof));
        assert_eq!(started().eof(), Err(Error::UnexpectedEof));
        assert_eq!(started().receive(&[0xff, b'\n']), Err(Error::Protocol));
        assert_eq!(
            started().receive(&vec![b'x'; FRAME_BYTES + 1]),
            Err(Error::Capacity)
        );
        assert_eq!(
            started().receive(&[b'\n'; MAX_LINES as usize + 1]),
            Err(Error::Capacity)
        );
        let mut stopped = started();
        stopped.cancel();
        assert_eq!(stopped.receive(b""), Err(Error::Cancelled));
    }
    #[test]
    fn scoped_model_read_tracks_ids_required_nulls_and_open_catalog_sources() {
        fn ready() -> Handshake {
            let mut connection = started();
            connection.receive(&ndjson(response())).unwrap();
            connection
        }
        let mut connection = ready();
        let req = connection.list_models(Some("session-123")).unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&req).unwrap(),
            json!({"jsonrpc":"2.0","id":2,"method":"model/list","params":{"sessionId":"session-123"}})
        );
        assert_eq!(connection.list_models(None), Err(Error::State));
        let row = json!({"modelId":"m1","displayLabel":"Fixture","profileId":null,"providerId":"echo","isDefault":false,"isActive":true,"contextLimit":null,"outputLimit":1234,"description":null,"releaseDate":null,"cost":{"input":"0.00010","output":"0.00002","cached":"0.00000","currency":null},"variants":["low","high"],"reasoningEffortVariants":[{"tier":"low","description":"quick"}],"defaultReasoningEffort":"low"});
        let result = json!({"providerId":"echo","source":"future-offline-source","profileId":null,"models":[row]});
        let answer = |id, result| ndjson(json!({"jsonrpc":"2.0","id":id,"result":result}));
        connection.receive(&answer(2, result.clone())).unwrap();
        let catalog = connection.take_model_catalog().unwrap().unwrap();
        assert_eq!(catalog.receipt_source(), "other");
        assert_eq!(serde_json::to_value(catalog).unwrap(), result);
        let second = connection.list_models(None).unwrap();
        assert_eq!(serde_json::from_slice::<Value>(&second).unwrap()["id"], 3);
        let empty =
            json!({"providerId":"echo","profileId":null,"source":"fakeCatalog","models":[]});
        connection.receive(&ndjson(json!({"jsonrpc":"2.0","id":3,"error":{"code":-32010,"message":"private fixture","data":{"kind":"capabilityRequired"}}}))).unwrap();
        assert_eq!(
            connection.take_model_catalog().unwrap().unwrap_err(),
            QueryError {
                code: -32010,
                kind: "capabilityRequired".into()
            }
        );
        connection.list_models(None).unwrap();
        connection.receive(&answer(4, empty.clone())).unwrap();
        assert!(connection
            .take_model_catalog()
            .unwrap()
            .unwrap()
            .models
            .is_empty());
        connection.begin_close().unwrap();
        connection.eof().unwrap();
        connection.finish(true).unwrap();
        for bad in [
            json!({"providerId":"echo","models":[],"source":"fakeCatalog"}),
            {
                let mut v = result.clone();
                v["models"][0]["variants"] = Value::Null;
                v
            },
            {
                let mut v = result.clone();
                v["models"][0].as_object_mut().unwrap().remove("cost");
                v
            },
        ] {
            let mut c = ready();
            c.list_models(None).unwrap();
            assert_eq!(c.receive(&answer(2, bad)), Err(Error::Protocol));
            assert!(c.take_model_catalog().is_none());
        }
        let mut excessive = empty.clone();
        excessive["models"] = Value::Array(vec![Value::Null; 201]);
        let mut c = ready();
        c.list_models(None).unwrap();
        assert_eq!(c.receive(&answer(2, excessive)), Err(Error::Capacity));
        let mut c = ready();
        c.list_models(None).unwrap();
        let mut frames = answer(2, empty.clone());
        frames.extend(answer(2, empty));
        assert_eq!(c.receive(&frames), Err(Error::Protocol));
        assert!(c.take_model_catalog().is_none());
    }
}
