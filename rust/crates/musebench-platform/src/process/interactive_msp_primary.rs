use super::*;
use crate::ordinary_profile::PendingInteractiveTurn;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::HashMap;

include!("interactive_msp_primary_report.rs");
include!("interactive_msp_retry.rs");
include!("interactive_msp_tool_activity.rs");
include!("interactive_msp_resumed_turn.rs");

#[derive(Clone)]
pub struct InteractiveTurnReceipt {
    owner: InteractiveTurnOwner,
    project: String,
    task: String,
    opening: String,
    session: String,
    command: String,
    model_command:String,
    text: Arc<str>,
    pictures: Arc<[(String,String)]>,
    model: Option<String>,
    reasoning: String,
    turn: Option<String>,
    status: InteractiveReadStatus,
}
impl std::fmt::Debug for InteractiveTurnReceipt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("InteractiveTurnReceipt")
            .field("status", &self.status)
            .finish_non_exhaustive()
    }
}
impl InteractiveTurnReceipt {
    pub fn status(&self) -> InteractiveReadStatus {
        self.status.clone()
    }
    pub fn command_id(&self) -> &str {
        &self.command
    }
    pub(super) fn model_command_id(&self)->&str{&self.model_command}
    pub fn turn_id(&self) -> Option<&str> {
        self.turn.as_deref()
    }
    pub fn matches(&self, p: &PendingInteractiveTurn) -> bool {
        self.owner.same(p.actor_owner())
            && self.project == p.project_id()
            && self.task == p.task_id()
            && self.opening == p.opening_command()
            && self.session == p.session_id()
            && self.command == p.command_id()
            && self.model_command == p.model_command_id()
            && self.text.as_ref() == p.wire_text()
            && Arc::ptr_eq(&self.pictures,p.pictures())
            && self.model.as_deref() == p.model()
            && self.reasoning == p.reasoning()
    }
    pub(super) fn text(&self) -> &str {
        &self.text
    }
    pub(super) fn pictures(&self)->&[(String,String)] {&self.pictures}
    pub(super) fn model(&self) -> Option<&str> {
        self.model.as_deref()
    }
    pub(super) fn reasoning(&self) -> &str {
        &self.reasoning
    }
    pub(super) fn unconfirmed(&mut self) {
        self.status = InteractiveReadStatus::Unconfirmed;
    }
    pub(super) fn accepted(&mut self, turn: String) {
        self.turn = Some(turn);
        self.status = InteractiveReadStatus::Accepted;
    }
}
#[derive(Clone)]
pub struct InteractiveTurnUpdate {
    target: InteractiveTurnReceipt,
    foreground: Option<String>,
    roots: Vec<String>,
    watch: bool,
    late: bool,
    pub finish_notice: Option<&'static str>,
    reason: Option<String>,
    sequence: u64,
    status: &'static str,
    items: Vec<(String, String)>,
    tools: ObservedTools,
}
impl std::fmt::Debug for InteractiveTurnUpdate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("InteractiveTurnUpdate")
            .field("status", &self.status)
            .finish_non_exhaustive()
    }
}
impl InteractiveTurnUpdate {
    pub fn matches(&self, p: &PendingInteractiveTurn) -> bool {
        self.target.matches(p)
    }
    pub fn status(&self) -> &'static str {
        self.status
    }
    pub fn command_id(&self) -> &str {
        self.target.command_id()
    }
    pub fn turn_id(&self) -> Option<&str> {
        self.target.turn_id()
    }
    /// Native foreground for this update. The initial accepted turn remains the receipt identity.
    pub fn foreground_turn_id(&self) -> Option<&str> {
        self.foreground.as_deref()
    }
    /// Increases for each published state of this admitted command.
    pub fn sequence(&self) -> u64 { self.sequence }
    pub fn may_report_late(&self)->bool {self.watch}
    pub fn follows_completed_turn(&self)->bool { self.late }
    pub fn owned_turn_ids(&self)->&[String] {&self.roots}
    pub fn reason(&self)->Option<&str> {self.reason.as_deref()}
    /// Changes only when the projected tool activity for this root changes.
    pub fn tool_activity_version(&self)->u64 {self.tools.version}
    /// Only the existing bounded public projection, never raw tool arguments.
    pub fn visible_commands(&self) -> impl Iterator<Item = &Value> {
        self.tools.rows().filter(|row| row["title"] == "Run command")
    }
    pub fn activity_clipped(&self) -> bool { self.tools.truncated }
    pub(crate) fn tool_rows(&self) -> impl Iterator<Item=&Value> {self.tools.rows()}
    pub(crate) fn tools_truncated(&self) -> bool {self.tools.truncated}
    pub fn assistant_text(&self) -> &str {
        self.items.last().map_or("", |v| v.1.as_str())
    }
    pub fn assistant_items(&self) -> impl Iterator<Item = (&str, &str)> {
        self.items
            .iter()
            .map(|(id, text)| (id.as_str(), text.as_str()))
    }
}
impl InteractiveMspSession {
    pub fn review_start(
        &self,
        model: Option<&str>,
        reasoning: &str,
        deadline: Instant,
    ) -> Result<String, ProcessError> {
        self.request(
            deadline,
            |reply| Operation::ReviewStart {
                model: model.map(str::to_owned),
                reasoning: reasoning.into(),
                reply,
            },
            || Err(ProcessError::Disconnected),
        )
    }
    pub fn start_admitted(
        &self,
        p: &PendingInteractiveTurn,
        deadline: Instant,
    ) -> Result<InteractiveTurnReceipt, ProcessError> {
        if !p.actor_owner().matches_actor(&self.shared.actor)
            || self.opened.project != p.project_id()
            || self.opened.task != p.task_id()
            || self.opened.command_id != p.opening_command()
            || self.opened.session_id != p.session_id()
            || !musebench_core::msp_open::valid_command_id(p.command_id())
            || p.wire_text().is_empty()
            || p.wire_text().encode_utf16().count() > 64000
        {
            return Err(ProcessError::Rejected);
        }
        let receipt = InteractiveTurnReceipt {
            owner: self.turn_owner(),
            project: p.project_id().into(),
            task: p.task_id().into(),
            opening: p.opening_command().into(),
            session: p.session_id().into(),
            command: p.command_id().into(),
            model_command:p.model_command_id().into(),
            text: Arc::from(p.wire_text()),
            pictures:p.pictures().clone(),
            model: p.model().map(str::to_owned),
            reasoning: p.reasoning().into(),
            turn: None,
            status: InteractiveReadStatus::Unconfirmed,
        };
        let token = p
            .take_dispatch_token()
            .map_err(|_| ProcessError::Rejected)?;
        self.request(
            deadline,
            |reply| Operation::StartTurn {
                token,
                receipt: receipt.clone(),
                reply,
            },
            || Ok(receipt.clone()),
        )
    }
}

struct Item {
    id: String,
    text: String,
    revision: u64,
    complete: bool,
    assistant: bool,
}
#[derive(Default)]
pub(super) struct PrimaryTracker {
    pub(super) queue_held: bool,
    waiting: bool,
    terminal: bool,
    terminal_published: bool,
    status: Option<&'static str>,
    events: Option<EventSender>,
    receipt: Option<InteractiveTurnReceipt>,
    resumed: Option<RestoredTarget>,
    resumed_waiting: bool,
    finish_notice: Option<&'static str>,
    terminal_reason: Option<String>,
    retry: Option<RetryNotice>,
    retry_changed: bool,
    items: Vec<Item>,
    tools:ObservedTools,
    held: Vec<Vec<u8>>,
    held_bytes: usize,
    seen: HashMap<String, [u8; 32]>,
    report: ReportChain,
    historical_turns: HashSet<String>,
    turns: HashSet<String>,
    session_events: usize,
    publication: u64,
}
impl PrimaryTracker {
    pub(super) fn permits_local_tool(
        &self, shared: &Shared, project: &str, task: &str, session: &str, turn: &str,
    ) -> bool {
        !self.waiting && !self.terminal && !self.terminal_published && self.publication > 0
            && self.resumed.is_none() && !self.queue_held
            && self.report.foreground() == Some(turn) && !self.report.waiting()
            && self.receipt.as_ref().is_some_and(|receipt| {
                receipt.owner.matches_actor(&shared.actor)
                    && receipt.project == project && receipt.task == task
                    && receipt.session == session && receipt.turn_id() == Some(turn)
                    && receipt.status == InteractiveReadStatus::Accepted
            })
    }

    pub(super) fn restore(&mut self, restored: Option<&musebench_core::msp_restore::RestoredSession>) {
        if let Some(prior) = restored {
            self.queue_held = !prior.queued_turns.is_empty();
            self.historical_turns.extend(prior.messages.iter().map(|m| m.turn_id.clone()));
            self.historical_turns.extend(prior.active_turn.iter().cloned());
            self.historical_turns.extend(prior.queued_turns.iter().cloned());
        }
    }
    pub(super) fn idle(&self) -> bool {
        !self.queue_held && !self.waiting && (self.receipt.is_none() && self.resumed.is_none() || self.terminal)
    }
    pub(super) fn issuing(
        &mut self,
        receipt: InteractiveTurnReceipt,
        events: &EventSender,
    ) {
        self.waiting = true;
        self.terminal = false;
        self.terminal_published = false;
        self.status = None;
        self.events = Some(events.clone());
        self.resumed = None;
        self.terminal_reason = None;
        self.finish_notice = None;
        self.retry=None;
        self.retry_changed=false;
        self.resumed_waiting=false;
        self.receipt = Some(receipt);
        self.items.clear();
        self.tools=ObservedTools::default();
        self.held.clear();
        self.held_bytes = 0;
        self.session_events = 0;
        self.publication = 0;
    }
    pub(super) fn buffer(&mut self, frame: &[u8], v: &Value) -> Result<bool, ProcessError> {
        if !self.waiting
            || v.get("method").is_none()
            || self
                .receipt
                .as_ref()
                .is_none_or(|p| v["params"]["sessionId"] != p.session)
        {
            return Ok(false);
        }
        self.held_bytes = self
            .held_bytes
            .checked_add(frame.len())
            .ok_or(ProcessError::Rejected)?;
        if self.held.len() >= 100 || self.held_bytes > 1024 * 1024 {
            return Err(ProcessError::Rejected);
        }
        self.held.push(frame.to_vec());
        Ok(true)
    }
    pub(super) fn acknowledge(
        &mut self,
        receipt: InteractiveTurnReceipt,
    ) -> Result<Vec<Vec<u8>>, ProcessError> {
        let turn = receipt.turn_id().ok_or(ProcessError::Rejected)?;
        if !self.waiting || self.turns.len() >= 128 || self.historical_turns.contains(turn) || !self.turns.insert(turn.into()) {
            return Err(ProcessError::Rejected);
        }
        self.report.root(turn);
        self.waiting = false;
        self.receipt = Some(receipt);
        self.status = Some("accepted");
        Ok(std::mem::take(&mut self.held))
    }
    pub(super) fn dirty(&self) -> bool {
        self.status.is_some() || self.retry_changed
    }
    pub(super) fn announce_accepted(&mut self) -> Result<(), ProcessError> {
        let next = self.status.take();
        self.status = Some("accepted");
        self.flush()?;
        self.status = next.filter(|s| *s != "accepted");
        Ok(())
    }
    pub(super) fn flush(&mut self) -> Result<(), ProcessError> {
        if let Some(status) = self.status.take() {
            let sequence = self.publication.checked_add(1).ok_or(ProcessError::Rejected)?;
            let items = self.items.iter().filter(|i|i.assistant)
                .map(|i|(i.id.clone(),i.text.clone())).collect();
            let foreground=self.report.foreground().map(str::to_owned);
            let event=match (&self.receipt,&self.resumed) {
                (Some(target),None)=>InteractiveMspEvent::Turn(InteractiveTurnUpdate{
                    target:target.clone(),foreground,sequence,status,items,tools:self.tools.clone(),
                    watch:self.report.watch,late:self.report.late,roots:self.report.owned.iter().take(5).cloned().collect(),finish_notice:self.finish_notice,reason:self.terminal_reason.clone()
                }),
                (None,Some(target))=>InteractiveMspEvent::ResumedTurn(InteractiveResumedUpdate{
                    target:target.clone(),foreground:foreground.ok_or(ProcessError::Rejected)?,sequence,status,items,tools:self.tools.clone(),
                    watch:self.report.watch,late:self.report.late,roots:self.report.owned.iter().take(5).cloned().collect(),waiting:self.resumed_waiting,finish_notice:self.finish_notice,reason:self.terminal_reason.clone()
                }),
                _=>return Err(ProcessError::Rejected),
            };
            self.events.as_ref().ok_or(ProcessError::Rejected)?.try_send(event)
                .map_err(|_| ProcessError::Disconnected)?;
            self.publication = sequence;
            self.terminal_published =
                matches!(status, "completed" | "failed" | "cancelled" | "unknown");
        }
        self.publish_retry()
    }
    pub(super) fn uncertain(&mut self) {
        if (self.receipt.is_some() || self.resumed.is_some()) && !self.terminal_published {
            self.waiting = false;
            self.terminal = true;
            self.set_retry(None);
            self.report.watch=false;
            self.terminal_reason=Some("The retained Muse session disconnected before its turn outcome was confirmed.".into());
            self.tools.finish("unknown");
            self.status = Some("unknown");
            let _ = self.flush();
        }
    }
    pub(super) fn route(&mut self, v: &Value) -> Result<bool, ProcessError> {
        let (session,command)=match (&self.receipt,&self.resumed) {
            (Some(target),None) if target.turn_id().is_some()=>(&target.session,Some(target.command.as_str())),
            (None,Some(target))=>(&target.session,None),
            _=>return Ok(false),
        };
        let Some(turn) = self.report.foreground() else {
            return Ok(false);
        };
        let Some(method) = v["method"].as_str() else {
            return Ok(false);
        };
        let p = &v["params"];
        if p["sessionId"].as_str() != Some(session.as_str()) {
            return Ok(false);
        }
        if matches!(method, "view/gap" | "session/closed") {
            return Err(ProcessError::Disconnected);
        }
        let item = &p["item"];
        let retry=matches!(method,"turn/modelRetryScheduled" | "turn/retryScheduled");
        let attempt_started = method == "turn/modelAttemptStarted";
        if attempt_started && (p["turnId"] != turn || self.terminal || self.report.waiting()) {
            return Ok(false);
        }
        let compaction=matches!(method,"item/started" | "item/updated" | "item/completed") && item["kind"]=="compaction";
        if compaction && (self.terminal || self.report.waiting() || item["turnId"]!=turn) {
            return Ok(false);
        }
        let passive = attempt_started || compaction || matches!(
            method,
            "session/contextUsage" | "turn/modelRetryScheduled" | "turn/retryScheduled"
        ) || matches!(method, "item/started" | "item/updated" | "item/completed")
            && item["kind"] == "toolCall";
        let recognized = passive
            || matches!(method, "turn/started" | "turn/completed" | "item/delta")
            || matches!(method, "item/started" | "item/updated" | "item/completed")
                && matches!(item["kind"].as_str(), Some("agentMessage" | "userMessage"));
        if !recognized {
            return Ok(false);
        }
        if v["jsonrpc"] != "2.0"
            || ["id", "error", "result"]
                .iter()
                .any(|k| v.get(*k).is_some())
        {
            return Err(ProcessError::Rejected);
        }
        let cursor = p["viewCursor"]
            .as_str()
            .filter(|s| !s.is_empty() && s.len() <= 32768)
            .ok_or(ProcessError::Rejected)?;
        let fingerprint: [u8; 32] =
            Sha256::digest(serde_json::to_vec(v).map_err(|_| ProcessError::Rejected)?).into();
        let key = format!("{:x}", Sha256::digest(cursor.as_bytes()));
        if let Some(prior) = self.seen.get(&key) {
            return if prior == &fingerprint {
                Ok(!compaction)
            } else {
                Err(ProcessError::Rejected)
            };
        }
        // Keep late tool cursors in the original session-wide replay proof. Their
        // payloads cannot reopen an already settled run or transfer ownership.
        let late_tool=item["kind"]=="toolCall" && passive && (self.report.waiting() || self.terminal);
        let finished_retry=retry && self.terminal && p["turnId"]==turn;
        if (!late_tool && method!="session/contextUsage" && (self.report.waiting() || self.terminal && !finished_retry)) || self.seen.len() >= 32000 || self.session_events >= 2000 {
            return Err(ProcessError::Rejected);
        }
        self.seen.insert(key, fingerprint);
        self.session_events += 1;
        if method == "session/contextUsage" || finished_retry || late_tool {
            return Ok(true);
        }
        if compaction {
            // The context tracker independently validates and folds the full compaction event.
            self.set_retry(None);
            return Ok(false);
        }
        let bound = if method.starts_with("turn/") {
            p["turnId"].as_str()
        } else if method == "item/delta" {
            p["turnId"].as_str().or(Some(turn))
        } else {
            item["turnId"].as_str()
        };
        if passive && item["kind"]=="toolCall" {
            let foreground = bound==Some(turn);
            if self.tools.observe(item,&self.report.owned) {self.status=Some("running");}
            if foreground {self.set_retry(None);}
            return Ok(true);
        }
        if bound != Some(turn) {
            return Err(ProcessError::Rejected);
        }
        if attempt_started {
            RetryNotice::session_record(p).ok_or(ProcessError::Rejected)?;
            self.set_retry(None);
            return Ok(true);
        }
        if retry {
            let notice=RetryNotice::read(method,p).ok_or(ProcessError::Rejected)?;
            self.set_retry(Some(notice));
            return Ok(true);
        }
        if method == "turn/completed" {
            self.finish_notice=musebench_core::msp_handshake::finish_notice(p);
            self.terminal_reason=musebench_core::msp_handshake::terminal_reason(p,|raw|{
                let mut url=url::Url::parse(raw).ok()?;
                url.set_username("").ok()?; url.set_password(None).ok()?;
                url.set_query(None);url.set_fragment(None);Some(url.to_string())
            });
            self.status = Some(match p["terminal"].as_str() {
                Some("completed") => "completed",
                Some("failed") => "failed",
                Some("cancelled") => "cancelled",
                _ => return Err(ProcessError::Rejected),
            });
            self.tools.finish(self.status.ok_or(ProcessError::Rejected)?);
            self.terminal = true;
        } else if method == "turn/started" {
            if p.get("commandId")
                .is_some_and(|v| v.as_str()!=command && v!=turn)
            {
                return Err(ProcessError::Rejected);
            }
        } else if method == "item/delta" {
            if p.get("field").is_some_and(|field| field != "text") {
                return Ok(true);
            }
            let id = p["itemId"].as_str().ok_or(ProcessError::Rejected)?;
            let row = self
                .items
                .iter_mut()
                .find(|i| i.id == id && !i.complete)
                .ok_or(ProcessError::Rejected)?;
            let delta = p["delta"].as_str().ok_or(ProcessError::Rejected)?;
            if row.text.len() + delta.len() > 2_097_152
                || row.text.encode_utf16().count() + delta.encode_utf16().count() > 524288
            {
                return Err(ProcessError::Rejected);
            }
            row.text.push_str(delta);
            self.status = Some("running");
        } else {
            let id = item["itemId"]
                .as_str()
                .filter(|id| valid_id(id))
                .ok_or(ProcessError::Rejected)?;
            let rev = item["revision"]
                .as_u64()
                .filter(|v| *v > 0)
                .ok_or(ProcessError::Rejected)?;
            let text = item["text"]
                .as_str()
                .filter(|s| s.encode_utf16().count() <= 524288)
                .ok_or(ProcessError::Rejected)?;
            let complete = item["status"] == "completed";
            if method == "item/completed" && !complete {
                return Err(ProcessError::Rejected);
            }
            let row = Item {
                id: id.into(),
                text: text.into(),
                revision: rev,
                complete,
                assistant: item["kind"] == "agentMessage",
            };
            if let Some(old) = self.items.iter_mut().find(|r| r.id == id) {
                if old.revision >= rev {
                    return Ok(true);
                }
                if old.assistant != row.assistant {
                    return Err(ProcessError::Rejected);
                }
                *old = row;
            } else {
                if self.items.len() >= 150 {
                    return Err(ProcessError::Rejected);
                }
                self.items.push(row);
            }
            self.status = Some("running");
        }
        self.set_retry(None);
        if self.items.iter().map(|r| r.text.len()).sum::<usize>() > 2_097_152 {
            return Err(ProcessError::Rejected);
        }
        Ok(true)
    }
}
impl Drop for PrimaryTracker {
    fn drop(&mut self) {
        self.uncertain();
    }
}
