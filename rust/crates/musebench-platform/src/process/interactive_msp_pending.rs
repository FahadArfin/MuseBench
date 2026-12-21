use super::*;
pub use musebench_core::msp_pending::{
    InputAnswer, PendingRequest, PendingRequestBody, PendingResponseAction,
};
use musebench_core::msp_pending::{
    PendingReview, PendingState, RequestSettlement, ResponseSubmission,
};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug)]
pub struct ReviewedInteractiveRequest {
    primary_only: bool,
    active_root: Option<String>,
    actor: Arc<()>,
    project: String,
    task: String,
    review: Arc<PendingReview>,
}
impl ReviewedInteractiveRequest {
    pub fn project(&self) -> &str {
        &self.project
    }
    pub fn task(&self) -> &str {
        &self.task
    }
    pub fn session_id(&self) -> &str {
        &self.review.request.session_id
    }
    pub fn turn_id(&self) -> &str {
        &self.review.request.turn_id
    }
    /// Root in the same verified session that owns the currently reviewed request.
    pub fn root_turn_id(&self) -> Option<&str> { self.active_root.as_deref() }
    pub fn request_id(&self) -> &str {
        &self.review.request.request_id
    }
    pub fn revision(&self) -> u64 {
        self.review.request.revision
    }
    pub fn request(&self) -> &PendingRequest {
        &self.review.request
    }
    pub fn original_prompt(&self) -> &Value {
        &self.review.original_prompt
    }
    pub fn allows(&self, action: &PendingResponseAction) -> bool {
        self.review.request.allows(action)
    }
    /// Includes actor, owning root, revision and original prompt identity.
    pub fn same(&self, r: &Self) -> bool {
        Arc::ptr_eq(&self.actor, &r.actor)
            && self.project == r.project
            && self.task == r.task
            && self.active_root == r.active_root
            && self.review == r.review
    }
}
#[derive(Clone, Debug)]
pub struct InteractivePendingView {
    pub active_turn_id: Option<String>,
    owned: Option<(String,String)>,
    pub awaiting: usize,
    pub requests: Vec<ReviewedInteractiveRequest>,
}
impl InteractivePendingView {
    /// A verified native foreground can change when a child reports to its parent.
    pub fn foreground_for(&self, saved_root: &str) -> Option<&str> {
        let (root, foreground)=self.owned.as_ref()?;
        (root==saved_root).then_some(foreground)
    }
}
#[derive(Clone, Debug)]
pub struct InteractivePendingReceipt {
    pub(super) target: ReviewedInteractiveRequest,
    pub(super) action: PendingResponseAction,
    command: String,
    pub(super) status: &'static str,
    outcome: Option<String>,
    confirmed: Option<Value>,
}
impl InteractivePendingReceipt {
    pub fn matches_response(
        &self,
        request: &ReviewedInteractiveRequest,
        command: &str,
        action: &PendingResponseAction,
    ) -> bool {
        self.target.same(request) && self.command == command && self.action == *action
    }
    pub fn status(&self) -> &'static str {
        self.status
    }
    pub fn outcome(&self) -> Option<&str> {
        self.outcome.as_deref()
    }
    pub fn confirmed_answers(&self) -> Option<&Value> {
        self.confirmed.as_ref()
    }
    pub fn command_id(&self) -> &str {
        &self.command
    }
    pub fn request_id(&self) -> &str {
        self.target.request_id()
    }
}
impl InteractiveMspSession {
    pub(crate) fn primary_request(
        &self,
        target: &ReviewedInteractiveRequest,
        deadline: Instant,
    ) -> Result<Option<ReviewedInteractiveRequest>, ProcessError> {
        let first = self.pending_requests(deadline)?.requests.into_iter().next();
        Ok(first.filter(|r| r.same(target)).map(|mut r| {
            r.primary_only = true;
            r
        }))
    }
    pub fn owns_request(&self, r: &ReviewedInteractiveRequest) -> bool {
        Arc::ptr_eq(&self.shared.actor, &r.actor)
            && r.project == self.opened.project
            && r.task == self.opened.task
            && r.session_id() == self.opened.session_id
    }
    pub fn pending_requests(
        &self,
        deadline: Instant,
    ) -> Result<InteractivePendingView, ProcessError> {
        self.request(deadline, Operation::Pending, || {
            Err(ProcessError::Disconnected)
        })
    }
    pub(crate) fn engage_pending_input(
        &self,
        target: &ReviewedInteractiveRequest,
        deadline: Instant,
    ) -> Result<(), ProcessError> {
        if !self.owns_request(target) {
            return Err(ProcessError::Rejected);
        }
        self.request(
            deadline,
            |reply| Operation::Engage {
                target: target.clone(),
                reply,
            },
            || Err(ProcessError::Disconnected),
        )
    }
    pub fn respond_admitted(
        &self,
        pending: &crate::ordinary_profile::PendingInteractiveResponse,
        deadline: Instant,
    ) -> Result<InteractivePendingReceipt, ProcessError> {
        let target = pending.reviewed_target();
        if !self.owns_request(target) || !target.allows(pending.action()) {
            return Err(ProcessError::Rejected);
        }
        let token = pending
            .take_dispatch_token()
            .map_err(|_| ProcessError::Rejected)?;
        self.respond(
            target,
            pending.action(),
            pending.command_id(),
            Some(token),
            deadline,
        )
    }
    pub(super) fn respond(
        &self,
        r: &ReviewedInteractiveRequest,
        action: &PendingResponseAction,
        cmd: &str,
        token: Option<ChildDispatchToken>,
        deadline: Instant,
    ) -> Result<InteractivePendingReceipt, ProcessError> {
        if !self.owns_request(r)
            || !r.allows(action)
            || !musebench_core::msp_open::valid_command_id(cmd)
        {
            return Err(ProcessError::Rejected);
        }
        let receipt = InteractivePendingReceipt {
            target: r.clone(),
            action: action.clone(),
            command: cmd.into(),
            status: "unknown",
            outcome: None,
            confirmed: None,
        };
        self.request(
            deadline,
            |reply| Operation::Respond {
                token,
                receipt: receipt.clone(),
                reply,
            },
            || Ok(receipt.clone()),
        )
    }
}

pub(super) struct PendingChannel<'a> {
    pub(super) primary: super::primary::PrimaryTracker,
    pub(super) usage:super::usage::UsageTracker,
    pub(super) fork: super::exchange::fork_exchange::ForkTrack,
    project: &'a str,
    task: &'a str,
    expected: Option<&'a str>,
    armed: bool,
    opening: Vec<(String, Value)>,
    opening_bytes: usize,
    server_ids: HashSet<String>,
    state: Option<PendingState>,
    commands: HashMap<String, InteractivePendingReceipt>,
    pub(super) events: &'a EventSender,
}
impl<'a> PendingChannel<'a> {
    pub(super) fn new(
        project: &'a str,
        task: &'a str,
        expected: Option<&'a str>,
        events: &'a EventSender,
    ) -> Self {
        Self {
            fork: Default::default(),
            primary: Default::default(),
            usage: Default::default(),
            project,
            task,
            expected,
            armed: false,
            opening: Vec::new(),
            opening_bytes: 0,
            server_ids: Default::default(),
            state: None,
            commands: Default::default(),
            events,
        }
    }
    pub(super) fn start_frame(&mut self,peer:&mut Handshake,session:&str,command:&str,text:&str,effort:&str,images:&[(String,String)])->Result<Vec<u8>,ProcessError>{
        if !self.commands.is_empty(){return Err(ProcessError::Rejected);}
        peer.start_primary_with_images(self.state.as_ref().ok_or(ProcessError::Rejected)?,session,command,text,effort,images)
            .map_err(|_|ProcessError::Rejected)
    }
    pub(super) fn model_frame(&self,peer:&mut Handshake,session:&str,command:&str,id:&str,profile:Option<&str>)->Result<Vec<u8>,ProcessError>{
        if !self.commands.is_empty(){return Err(ProcessError::Rejected);}
        peer.select_primary_model(self.state.as_ref().ok_or(ProcessError::Rejected)?,session,command,id,profile).map_err(|_|ProcessError::Rejected)
    }
    pub(super) fn bind_started(&mut self,receipt:InteractiveTurnReceipt)->Result<Vec<Vec<u8>>,ProcessError>{
        let old=self.state.as_ref().ok_or(ProcessError::Rejected)?;
        if old.active_turn().is_some() || old.has_pending(){return Err(ProcessError::Rejected);}
        self.state=Some(PendingState::restored(old.session_id(),receipt.turn_id(),&[]).map_err(|_|ProcessError::Rejected)?);
        self.primary.acknowledge(receipt)
    }
    pub(super) fn arm(&mut self) {
        self.armed = true;
    }
    pub(super) fn activate(
        &mut self,
        session: &str,
        turn: Option<&str>,
        pointers: &[Value],
    ) -> Result<(), ProcessError> {
        self.state = Some(
            PendingState::restored(session, turn, pointers).map_err(|_| ProcessError::Rejected)?,
        );
        for (method, p) in std::mem::take(&mut self.opening) {
            self.update(&method, &p)?;
        }
        Ok(())
    }
    pub(super) fn sync_resumed_pause(&mut self) {
        let waiting=self.state.as_ref().is_some_and(|s|s.has_pending());
        self.primary.sync_resumed_pause(waiting);
    }
    pub(super) fn view(&self, shared: &Shared) -> Result<InteractivePendingView, ProcessError> {
        let st = self.state.as_ref().ok_or(ProcessError::Rejected)?;
        let root=self.primary.active_root(st.active_turn());
        let owned=root.zip(st.active_turn()).map(|(r,f)|(r.to_owned(),f.to_owned()));
        Ok(InteractivePendingView {
            owned,
            active_turn_id: st.active_turn().map(str::to_owned),
            awaiting: st.awaiting(),
            requests: st
                .reviews()
                .map(|r| ReviewedInteractiveRequest {
                    primary_only: false,
                    active_root: root.filter(|_|st.active_turn()==Some(r.request.turn_id.as_str())).map(str::to_owned),
                    actor: shared.actor.clone(),
                    project: self.project.into(),
                    task: self.task.into(),
                    review: Arc::new(r.clone()),
                })
                .collect(),
        })
    }
    pub(super) fn engagement_frame(
        &self,
        shared: &Shared,
        target: &ReviewedInteractiveRequest,
    ) -> Result<Vec<u8>, ProcessError> {
        if target.root_turn_id().is_none()
            || target.revision() == 0
            || target.original_prompt()["kind"] != "input"
            || !matches!(&target.request().body, PendingRequestBody::Input(_))
            || self.active_turn() != Some(target.turn_id())
            || self.fork_busy()
            || !self.view(shared)?.requests.iter().any(|r| r.same(target))
            || self.commands.values().any(|r| r.target.same(target))
        {
            return Err(ProcessError::Rejected);
        }
        // A one-way focus notice has no request ID, command ID, or response payload.
        let mut bytes = serde_json::to_vec(&json!({
            "jsonrpc": "2.0", "method": "userInput/engaged",
            "params": { "sessionId": target.session_id(), "userInputId": target.request_id() }
        }))
        .map_err(|_| ProcessError::Rejected)?;
        bytes.push(b'\n');
        Ok(bytes)
    }
    pub(super) fn compact(
        &self,
        peer: &mut Handshake,
        session: &str,
        turn: &str,
        command: &str,
    ) -> Result<Vec<u8>, musebench_core::msp_handshake::Error> {
        if self.fork_busy() {
            return Err(musebench_core::msp_handshake::Error::State);
        }
        peer.compact_verified_turn(
            self.state
                .as_ref()
                .ok_or(musebench_core::msp_handshake::Error::State)?,
            session,
            turn,
            command,
        )
    }
    pub(super) fn steer(
        &self,
        peer: &mut Handshake,
        r: &InteractiveSteeringReceipt,
    ) -> Result<Vec<u8>, musebench_core::msp_handshake::Error> {
        let state = self
            .state
            .as_ref()
            .ok_or(musebench_core::msp_handshake::Error::State)?;
        peer.steer_with_images(state, r.session(), r.turn(), r.command_id(), r.text(), r.pictures())
    }
    pub(super) fn fork_idle(&self) -> bool {
        self.primary.idle() && self.state
            .as_ref()
            .is_some_and(|s| s.active_turn().is_none() && !s.has_pending())
    }
    pub(super) fn fork_busy(&self) -> bool {
        self.fork.busy()
    }
    pub(super) fn active_turn(&self) -> Option<&str> {
        self.state.as_ref()?.active_turn()
    }
    pub(super) fn synchronize(&self, peer: &mut Handshake) -> Result<(), ProcessError> {
        peer.sync_restored_pending(self.state.as_ref().ok_or(ProcessError::Rejected)?)
            .map_err(|_| ProcessError::Rejected)
    }
    pub(super) fn generation(&self) -> u64 {
        self.state.as_ref().map_or(0, |s| s.generation)
    }
    pub(super) fn prepare(
        &mut self,
        receipt: &InteractivePendingReceipt,
    ) -> Result<ResponseSubmission, ProcessError> {
        if self.commands.len() >= 128 {
            return Err(ProcessError::Rejected);
        }
        if receipt.target.primary_only
            && self.state.as_ref().and_then(|state| state.reviews().next())
                != Some(receipt.target.review.as_ref())
        {
            return Err(ProcessError::Rejected);
        }
        let s = self
            .state
            .as_mut()
            .ok_or(ProcessError::Rejected)?
            .prepare(receipt.target.request(), &receipt.action, &receipt.command)
            .map_err(|_| ProcessError::Rejected)?;
        self.commands
            .insert(receipt.command.clone(), receipt.clone());
        Ok(s)
    }
    pub(super) fn finish(
        &mut self,
        receipt: &mut InteractivePendingReceipt,
        status: &'static str,
        issued: &ResponseSubmission,
    ) {
        receipt.status = status;
        if let Some(current) = self.commands.get_mut(&receipt.command) {
            if current.status == "settled" {
                *receipt = current.clone();
            } else {
                current.status = status;
            }
        }
        if matches!(receipt.status, "rejected" | "settled") {
            self.commands.remove(&receipt.command);
            if receipt.status == "rejected" {
                if let Some(state) = self.state.as_mut() {
                    state.confirmed_input_rejection(issued);
                }
            }
        }
    }
    fn update(&mut self, method: &str, p: &Value) -> Result<(), ProcessError> {
        let state = self.state.as_mut().ok_or(ProcessError::Rejected)?;
        if let Some(done) = state
            .receive(method, p)
            .map_err(|_| ProcessError::Rejected)?
        {
            self.settle(done)?;
        }
        Ok(())
    }
    fn settle(&mut self, done: RequestSettlement) -> Result<(), ProcessError> {
        let Some(cmd) = done.command_id else {
            return Ok(());
        };
        let Some(current) = self.commands.get_mut(&cmd) else {
            return Ok(());
        };
        if current.target.session_id() != done.session_id
            || current.target.request_id() != done.request_id
            || matches!(
                current.target.request().body,
                PendingRequestBody::Approval(_)
            ) != done.approval
        {
            return Err(ProcessError::Rejected);
        }
        let agrees = match (&current.action, &current.target.request().body) {
            (PendingResponseAction::Choice { choice_id }, PendingRequestBody::Approval(p)) => p
                .choices
                .iter()
                .any(|c| c.choice_id == *choice_id && c.decision == done.outcome),
            (PendingResponseAction::DenyAndClose, PendingRequestBody::Approval(p)) => p
                .choices
                .iter()
                .find(|c| c.decision == "denied")
                .or_else(|| p.choices.iter().find(|c| c.decision == "abort"))
                .is_some_and(|c| c.decision == done.outcome),
            (PendingResponseAction::Answer { .. }, PendingRequestBody::Input(_)) => {
                done.outcome == "answered"
                    && current.action.submitted_answers() == done.confirmed_answers
            }
            (PendingResponseAction::CancelInput, PendingRequestBody::Input(_)) => {
                done.outcome == "cancelled"
            }
            _ => false,
        };
        if !agrees {
            return Err(ProcessError::Rejected);
        }
        let previous = current.status;
        current.status = "settled";
        current.outcome = Some(done.outcome);
        current.confirmed = done.confirmed_answers;
        self.events
            .try_send(InteractiveMspEvent::PendingResponse(current.clone()))
            .map_err(|_| ProcessError::Disconnected)?;
        if previous == "accepted" {
            self.commands.remove(&cmd);
        }
        Ok(())
    }
    pub(super) fn refresh_tool_turn(&self, shared: &Shared) {
        if shared.images.get().is_none() && shared.desktop.get().is_none()
            && shared.discovery.get().is_none() && shared.workspace_gate.get().is_none() { return; }
        let turn = self.state.as_ref().and_then(|state| {
            let turn = state.active_turn()?;
            (!state.has_pending() && self.commands.is_empty()
                && self.primary.permits_local_tool(
                    shared, self.project, self.task, state.session_id(), turn,
                )).then_some((state.session_id(), turn))
        });
        if let Some(gate) = shared.images.get() { gate.observe(turn); }
        if let Some(gate) = shared.desktop.get() { gate.observe(turn); }
        if let Some(gate) = shared.discovery.get() { gate.observe(turn); }
        if let Some(gate) = shared.workspace_gate.get() { gate.observe(turn); }
    }

    pub(super) fn ingest(
        &mut self,
        io: &mut CatalogIo<'_>,
        peer: &mut Handshake,
        shared: &Shared,
        frame: &[u8],
    ) -> Result<Option<Vec<u8>>, ProcessError> {
        let result = self.ingest_frame(io, peer, shared, frame);
        if result.is_ok() {
            self.refresh_tool_turn(shared);
        } else {
            shared.revoke_local_tools();
        }
        result
    }

    fn ingest_frame(
        &mut self,
        io: &mut CatalogIo<'_>,
        peer: &mut Handshake,
        shared: &Shared,
        frame: &[u8],
    ) -> Result<Option<Vec<u8>>, ProcessError> {
        let v: Value = serde_json::from_slice(frame).map_err(|_| ProcessError::Rejected)?;
        if self.primary.buffer(frame,&v)? {return Ok(None);}
        if self.armed && v["method"]=="session/contextUsage" {
            self.usage.receive(&v)?;
            // Retain the same cursor ownership proof as all other authenticated turn events.
            self.primary.route(&v)?;
            return Ok(None);
        }
        // These submissions belong to the host queue. Never assign their
        // frames to the active local draft, child reporting chain or tool gate.
        if let Some(live) = &self.state {
            if peer.observe_restored_queue(live, &v).map_err(|_| ProcessError::Rejected)? {
                return Ok(None);
            }
        }
        if let Some(turn) = self.primary.reporting(peer,&v)? {
            let old = self.state.as_ref().ok_or(ProcessError::Rejected)?;
            if old.active_turn().is_some() || old.has_pending() { return Err(ProcessError::Rejected); }
            self.state=Some(PendingState::restored(old.session_id(),Some(&turn),&[]).map_err(|_|ProcessError::Rejected)?);
        }
        if self.primary.route(&v)? {
            if v["method"]=="turn/completed" && self.state.as_ref().is_some_and(|s|s.active_turn()==v["params"]["turnId"].as_str()&&s.active_turn().is_some()) {
                let live=self.state.as_ref().ok_or(ProcessError::Rejected)?;
                peer.observe_owned_terminal(live,&v).map_err(|_|ProcessError::Rejected)?;
                if live.has_pending() { return Err(ProcessError::Rejected); }
                if peer.terminal_has_outstanding_work() { self.primary.hold_report(peer)?; }
                else {self.primary.watch_completed(peer);}
                self.state.as_mut().ok_or(ProcessError::Rejected)?.finish_observed_turn(&v["params"]).map_err(|_|ProcessError::Rejected)?;
            }
            return Ok(None);
        }
        let method = v["method"].as_str().unwrap_or("");
        if method == "turn/completed"
            && self
                .state
                .as_ref()
                .is_some_and(|s| s.active_turn().is_some())
        {
            if v["jsonrpc"] != "2.0"
                || v.get("id").is_some()
                || v.get("result").is_some()
                || v.get("error").is_some()
            {
                return Err(ProcessError::Rejected);
            }
            if v["params"]["viewCursor"]
                .as_str()
                .is_some_and(|s| !s.is_empty())
            {
                peer.observe_owned_terminal(self.state.as_ref().ok_or(ProcessError::Rejected)?, &v)
                    .map_err(|_| ProcessError::Rejected)?;
            }
            self.state
                .as_mut()
                .ok_or(ProcessError::Rejected)?
                .finish_observed_turn(&v["params"])
                .map_err(|_| ProcessError::Rejected)?;
            return Ok(None);
        }
        if method == "session/leaveCompleted" {
            if v["jsonrpc"] != "2.0"
                || v.get("id").is_some()
                || v.get("result").is_some()
                || v.get("error").is_some()
            {
                return Err(ProcessError::Rejected);
            }
            self.fork.notice(&v["params"])?;
            return Ok(None);
        }
        if !PendingState::handles(method) {
            return peer
                .receive(frame)
                .map(|r| r.map(Vec::from))
                .map_err(|_| ProcessError::Rejected);
        }
        if !self.armed
            || v["jsonrpc"] != "2.0"
            || v.get("result").is_some()
            || v.get("error").is_some()
            || frame.len() > 262144
            || v["params"]["sessionId"].as_str() != self.expected
            || self.expected.is_none()
        {
            return Err(ProcessError::Rejected);
        }
        if let Some(id) = v.get("id") {
            if !matches!(method, "approval/request" | "userInput/request")
                || !id
                    .as_u64()
                    .is_some_and(|n| (1..=9_007_199_254_740_991).contains(&n))
            {
                return Err(ProcessError::Rejected);
            }
            if self.server_ids.len() >= 4096 || !self.server_ids.insert(id.to_string()) {
                return Err(ProcessError::Rejected);
            }
        } else if matches!(method, "approval/request" | "userInput/request") {
            return Err(ProcessError::Rejected);
        }
        if self.state.is_some() {
            self.update(method, &v["params"])?;
        } else {
            self.opening_bytes += frame.len();
            if self.opening.len() >= 128 || self.opening_bytes > 2 * 1024 * 1024 {
                return Err(ProcessError::Rejected);
            }
            self.opening.push((method.into(), v["params"].clone()));
        }
        if let Some(id) = v.get("id") {
            // This empty receipt acknowledges delivery only. It grants no
            // decision and cannot stand in for approval/decide or userInput/answer.
            let previously_buffered = io.buffered_before_request;
            let result = io
                .write_while_current(&json!({"jsonrpc":"2.0","id":id,"result":{}}), || {
                    !shared.stopping.load(Ordering::Acquire)
                });
            io.buffered_before_request = previously_buffered;
            result?;
        }
        Ok(None)
    }
}
