//! Source-bound interactive MSP child reads. The current parent stream supplies
//! native target IDs; a saved renderer row never supplies one.
use crate::msp_handshake::Error;
#[path = "msp_child_controls.rs"]
mod controls;
pub use controls::{ChildControlInput, WorkflowChildReview};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};

fn id(v: &Value) -> Option<&str> {
    v.as_str().filter(|s| {
        !s.is_empty() && s.encode_utf16().count() <= 200 && !s.chars().any(char::is_control)
    })
}
fn revision(v: &Value) -> Option<u64> {
    v.as_u64().filter(|i| *i > 0 && *i <= 9_007_199_254_740_991)
}
#[derive(Debug, Clone, Eq, PartialEq)]
pub struct ChildReadTarget {
    pub parent_session: String,
    pub item_id: String,
    pub revision: u64,
    pub role: String,
    pub status: String,
    pub control_status: Option<String>,
    pub child_session: Option<String>,
    pub(crate) subagent: Option<String>,
    pub result_available: bool,
    pub turn_id: Option<String>,
    pub workflow_owned: bool,
    pub workflow_ended: bool,
    pub controls_unavailable: bool,
    pub workflow_children: Vec<WorkflowChildReview>,
    workflow_run: Option<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InteractiveChildAction {
    ReadResult,
    Interrupt,
    Stop,
    Close,
    SendMessage,
    FollowupTask,
    Reopen,
    Retry,
    Skip,
}
impl InteractiveChildAction {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ReadResult => "readResult",
            Self::Interrupt => "interrupt",
            Self::Stop => "stop",
            Self::Close => "close",
            Self::SendMessage => "sendMessage",
            Self::FollowupTask => "followupTask",
            Self::Reopen => "reopen",
            Self::Retry => "retry",
            Self::Skip => "skip",
        }
    }
    pub fn method(self) -> &'static str {
        match self {
            Self::ReadResult => "subagent/readResult",
            Self::Interrupt => "subagent/interrupt",
            Self::Stop => "subagent/stop",
            Self::Close => "subagent/close",
            Self::SendMessage => "subagent/sendMessage",
            Self::FollowupTask => "subagent/followupTask",
            Self::Reopen => "subagent/reopen",
            Self::Retry | Self::Skip => "workflow/childControl",
        }
    }
}
impl ChildReadTarget {
    pub fn allows(&self, action: InteractiveChildAction) -> bool {
        if self.role != "subagent" || self.subagent.is_none()
            || (self.workflow_ended && action != InteractiveChildAction::ReadResult)
        {
            return false;
        }
        match (action, self.control_status.as_deref()) {
            (InteractiveChildAction::ReadResult, Some("resultReady" | "closed")) => true,
            (InteractiveChildAction::Close, Some("resultReady")) => true,
            (InteractiveChildAction::SendMessage, Some("running")) => self.status == "inProgress",
            (InteractiveChildAction::FollowupTask, Some("resultReady"))
            | (InteractiveChildAction::Reopen, Some("closed")) => {
                !self.workflow_owned && !self.controls_unavailable
            }
            (InteractiveChildAction::Interrupt, Some("running"))
            | (InteractiveChildAction::Stop, Some("accepted" | "starting" | "running")) => {
                self.status == "inProgress"
            }
            _ => false,
        }
    }
}
#[derive(Default)]
pub(crate) struct LiveChildren {
    pub(super) ended: crate::msp_restore::EndedWorkflows,
    items: BTreeMap<String, ChildReadTarget>,
    commands: BTreeSet<String>,
    uncertain_items: BTreeSet<String>,
    pub(super) control_clear: bool,
    pub(super) compaction_clear: bool,
    pending_work: BTreeMap<(String, String), (u64, u64, InteractiveChildAction)>,
    dispatched_input: Option<ChildControlInput>,
    dispatched: Option<(ChildReadTarget, String, InteractiveChildAction)>,
}
impl LiveChildren {
    pub(super) fn has_reporting_child(&self, parent: &str, owned: &[String]) -> bool {
        self.items.values().any(|item| item.parent_session == parent
            && item.turn_id.as_ref().is_some_and(|id| owned.contains(id)))
    }
    pub(super) fn busy_for_compaction(&self)->bool{
        !self.uncertain_items.is_empty() || !self.pending_work.is_empty() || self.dispatched.is_some() || self.items.len()>=128 ||
            self.items.values().any(|i|i.status=="inProgress" && !(i.role=="subagent" && matches!(i.control_status.as_deref(),Some("resultReady"|"closed"))))
    }
    /// Only opening's verified current-parent notifications or its acknowledged
    /// retained snapshot can call this. Both carry the original native item.
    pub(crate) fn observe_item(&mut self, parent: &str, item: &Value) {
        if !matches!(item["kind"].as_str(), Some("subagent" | "workflow"))
            || !item["status"].is_string()
        {
            return;
        }
        let (Some(key), Some(rev)) = (id(&item["itemId"]), revision(&item["revision"])) else {
            return;
        };
        if self.items.get(key).is_some_and(|p| p.revision >= rev) {
            return;
        }
        if !self.items.contains_key(key) && self.items.len() >= 128 {
            return;
        }
        let child = item["kind"] == "subagent" && item["status"].is_string();
        let (workflow_children, controls_unavailable) = controls::workflow_children(item);
        let workflow_run = item["workflowRunId"]
            .as_str()
            .filter(|s| {
                !s.is_empty() && s.encode_utf16().count() <= 500 && !s.chars().any(char::is_control)
            })
            .map(str::to_owned);
        self.items.insert(
            key.into(),
            ChildReadTarget {
                parent_session: parent.into(),
                turn_id: id(&item["turnId"]).map(str::to_owned),
                workflow_ended: false,
                workflow_owned: child
                    && item["workflowRunId"]
                        .as_str()
                        .is_some_and(|s| !s.is_empty()),
                workflow_run,
                workflow_children,
                controls_unavailable,
                item_id: key.into(),
                revision: rev,
                role: item["kind"].as_str().unwrap().into(),
                status: item["status"].as_str().unwrap().chars().take(80).collect(),
                control_status: id(&item["controlStatus"]).map(str::to_owned),
                child_session: child
                    .then(|| id(&item["childSessionId"]))
                    .flatten()
                    .map(str::to_owned),
                subagent: child
                    .then(|| id(&item["subagentId"]))
                    .flatten()
                    .map(str::to_owned),
                result_available: child
                    && matches!(
                        item["controlStatus"].as_str(),
                        Some("resultReady" | "closed")
                    ),
            },
        );
    }
    pub(super) fn roster(&self, parent: &str, value: &Value) -> Result<crate::msp_roster::Roster, Error> {
        crate::msp_roster::Roster::read_with_observed(value, parent, self.items.values())
    }

    pub(crate) fn target(
        &self,
        parent: &str,
        item: &str,
        rev: u64,
    ) -> Result<ChildReadTarget, Error> {
        self.items
            .get(item)
            .filter(|t| t.parent_session == parent && t.revision == rev)
            .map(|t| self.with_owner(t))
            .ok_or(Error::State)
    }
    fn with_owner(&self, target: &ChildReadTarget) -> ChildReadTarget {
        let mut child = target.clone();
        if child.workflow_run.as_ref().is_some_and(|run| self.ended.runs.contains(run))
            || child.child_session.as_ref().is_some_and(|session| self.ended.sessions.contains(session))
            || child.subagent.as_ref().is_some_and(|agent| self.ended.agents.contains(agent))
        {
            child.workflow_ended = true;
            child.controls_unavailable = true;
            child.workflow_owned = child.role == "subagent";
            return child;
        }
        if child.role == "subagent" && !child.workflow_owned {
            let groups = self
                .items
                .values()
                .filter(|w| w.parent_session == child.parent_session && w.role == "workflow");
            for workflow in groups {
                if workflow.workflow_run.is_some()
                    && workflow
                        .workflow_children
                        .iter()
                        .any(|c| Some(c.child_id.as_str()) == child.subagent.as_deref())
                {
                    child.workflow_owned = true;
                    break;
                }
                if workflow.controls_unavailable {
                    child.controls_unavailable = true;
                }
            }
        }
        child
    }
    pub(super) fn uncertain(&mut self, target: &ChildReadTarget) {
        self.uncertain_items.insert(target.item_id.clone());
    }
    pub(crate) fn remember_command(&mut self, command: &str) -> Result<(), Error> {
        // MSP commands require a fresh UUIDv7. Even a denied/unknown command is not replayed.
        if !crate::msp_open::valid_command_id(command) {
            return Err(Error::Protocol);
        }
        if self.commands.len() >= 128 {
            return Err(Error::Capacity);
        }
        if !self.commands.insert(command.to_ascii_lowercase()) {
            return Err(Error::State);
        }
        Ok(())
    }
}

#[derive(Debug)]
pub struct VerifiedChildInspection {
    pub target: ChildReadTarget,
    // Pass only this allowlisted input to the original child-inspection normalizer,
    // which retains UTF-16 slicing, dates, snapshot anchors, and history counts.
    pub original_read: Value,
    pub(super) model_turn_running: Option<bool>,
    pub(super) queued_inputs: Option<usize>,
    pub(super) delivered_inputs: Option<usize>,
    pub(super) pruned_subagents: Option<usize>,
}
#[derive(Debug)]
pub struct ChildReadAcknowledgement {
    pub action: InteractiveChildAction,
    pub target: ChildReadTarget,
    pub command_id: String,
}
#[derive(Debug)]
pub enum ChildReadReply<T> {
    Verified(T),
    Refused(super::QueryError),
    Superseded,
    Unconfirmed {
        action: InteractiveChildAction,
        target: ChildReadTarget,
        command_id: String,
    },
}
pub(crate) fn verify_ack(
    target: ChildReadTarget,
    command_id: String,
    action: InteractiveChildAction,
    result: &Value,
) -> Result<ChildReadAcknowledgement, Error> {
    if result["status"] != "accepted" || result["commandId"] != command_id {
        return Err(Error::Protocol);
    }
    Ok(ChildReadAcknowledgement {
        target,
        command_id,
        action,
    })
}
fn select(from: &Value, keys: &[&str]) -> Map<String, Value> {
    keys.iter()
        .filter_map(|k| {
            from.get(*k)
                .filter(|v| v.is_string() || v.is_boolean() || v.is_number() || v.is_null())
                .map(|v| ((*k).to_owned(), v.clone()))
        })
        .collect()
}
fn items(rows: &[Value]) -> Result<Value, Error> {
    if rows.len() > 8192 {
        return Err(Error::Capacity);
    }
    Ok(Value::Array(
        rows.iter()
            .map(|row| {
                let mut r = select(
                    row,
                    &[
                        "itemId",
                        "kind",
                        "status",
                        "tool",
                        "recordedAt",
                        "truncated",
                    ],
                );
                let content = match row["kind"].as_str() {
                    Some("userMessage" | "agentMessage") => "text",
                    Some("toolCall" | "userShell") => "visibleOutput",
                    _ => "fallbackText",
                };
                if let Some(s) = row[content].as_str() {
                    r.insert(content.into(), s.into());
                }
                if row.get("outputRef").is_some_and(|v| {
                    !v.is_null()
                        && v.as_bool() != Some(false)
                        && v.as_str() != Some("")
                        && v.as_f64() != Some(0.0)
                }) {
                    r.insert("outputRef".into(), true.into());
                }
                r.into()
            })
            .collect(),
    ))
}
pub(crate) fn verify_inspection(
    target: ChildReadTarget,
    result: &Value,
) -> Result<VerifiedChildInspection, Error> {
    let child = target.child_session.as_deref().ok_or(Error::State)?;
    let session = &result["session"];
    if session["sessionId"] != child
        || session["kind"] == "root"
        || session
            .get("parentSessionId")
            .is_some_and(|v| !v.is_null() && *v != target.parent_session)
    {
        return Err(Error::Protocol);
    }
    if serde_json::to_vec(result)
        .map_err(|_| Error::Protocol)?
        .len()
        > 1024 * 1024
    {
        return Err(Error::Capacity);
    }
    let h = &result["history"];
    let mut history = select(h, &["mode", "noneReason"]);
    if h["mode"] == "inline" {
        if let Some(rows) = h["items"].as_array() {
            history.insert("items".into(), items(rows)?);
        }
    } else if matches!(h["mode"].as_str(), Some("snapshot" | "anchoredSnapshot")) {
        let snap = &h["snapshot"];
        if snap["schemaVersion"] == 1
            && result["viewCursor"].is_string()
            && snap["viewCursor"] == result["viewCursor"]
        {
            if let Some(rows) = snap["state"]["items"].as_array() {
                history.insert("snapshot".into(),json!({"schemaVersion":1,"viewCursor":snap["viewCursor"],"state":{"items":items(rows)?,"tokenUsage":select(&snap["state"]["tokenUsage"],&["promptTokens","outputTokens","totalTokens"])}}));
            }
        }
    }
    let mut read = json!({"session":select(session,&["sessionId","kind","parentSessionId","status","modelId","providerId"]),"history":history});
    if let Some(v) = result["viewCursor"].as_str() {
        read["viewCursor"] = v.into();
    }
    if result["worktree"].is_object() {
        read["worktree"] = select(
            &result["worktree"],
            &[
                "baseCommit",
                "headCommit",
                "ownership",
                "cleanupPolicy",
                "cleanupState",
                "parentDirtyExcluded",
            ],
        )
        .into();
    }
    // These fields describe one read. Never retain the input bodies, workflow
    // labels, command IDs or log pointers as history or control authority.
    let count = |key: &str| result.get(key)?.as_array().map(Vec::len);
    Ok(VerifiedChildInspection {
        model_turn_running: result["modelTurnRunning"].as_bool(),
        queued_inputs: count("queuedInputs"),
        delivered_inputs: count("deliveredInputs"),
        pruned_subagents: count("prunedSubagents"),
        target,
        original_read: read,
    })
}

impl super::Handshake {
    fn child_parent(&self) -> Result<&str, Error> {
        if !matches!(self.phase, super::Phase::Listed) {
            return Err(self.state_error());
        }
        let opening = self
            .opening
            .as_ref()
            .filter(|o| self.opened_verified && o.undisturbed())
            .ok_or(Error::State)?;
        Ok(opening.identity()?.0)
    }
    pub fn current_children_idle(&self) -> Result<bool, Error> {
        self.child_parent()?;
        Ok(!self.children.busy_for_compaction())
    }
    /// Return current reviews only to the verified same-session owner.
    pub fn opened_child_reviews(&self) -> Result<Vec<ChildReadTarget>, Error> {
        let parent = self.child_parent()?;
        Ok(self
            .children
            .items
            .values()
            .filter(|v| v.parent_session == parent)
            .map(|v| self.children.with_owner(v))
            .collect())
    }
    /// The stream holds at most one in-flight bounded operation. Retire only the
    /// byte/frame counters after the complete owner-verified batch has been consumed.
    /// Parent bindings, child revisions and one-shot command history remain retained.
    pub fn sync_restored_pending(
        &mut self,
        state: &crate::msp_pending::PendingState,
    ) -> Result<(), Error> {
        if self.child_parent()? != state.session_id() {
            return Err(Error::State);
        }
        self.children.control_clear = self.children.compaction_clear && !state.has_pending();
        Ok(())
    }
    pub fn finish_retained_batch(&mut self) -> Result<(), Error> {
        self.child_parent()?;
        if self.result.is_some() || !self.line.is_empty() {
            return Err(Error::State);
        }
        self.opening
            .as_mut()
            .ok_or(Error::State)?
            .finish_undisturbed_batch()?;
        self.bytes = 0;
        self.lines = 0;
        Ok(())
    }
    pub fn reviewed_child(&self, item_id: &str, revision: u64) -> Result<ChildReadTarget, Error> {
        self.children
            .target(self.child_parent()?, item_id, revision)
    }
    pub fn inspect_observed_child(
        &mut self,
        item_id: &str,
        revision: u64,
    ) -> Result<Vec<u8>, Error> {
        let target = self.reviewed_child(item_id, revision)?;
        let child = target.child_session.as_ref().ok_or(Error::State)?;
        let params = json!({"sessionId":child,"excludeItems":false});
        self.child_request(
            "session/read",
            &params,
            super::ReadKind::InspectChild(target),
        )
    }
    pub fn read_observed_child_result(
        &mut self,
        item_id: &str,
        revision: u64,
        command_id: &str,
    ) -> Result<Vec<u8>, Error> {
        self.command_observed_child(
            item_id,
            revision,
            command_id,
            InteractiveChildAction::ReadResult,
        )
    }
    pub fn command_observed_child(
        &mut self,
        item_id: &str,
        revision: u64,
        command_id: &str,
        action: InteractiveChildAction,
    ) -> Result<Vec<u8>, Error> {
        self.submit_observed_child(
            item_id,
            revision,
            command_id,
            &ChildControlInput::Action(action),
            None,
        )
    }
    pub fn submit_observed_child(
        &mut self,
        item_id: &str,
        revision: u64,
        command_id: &str,
        input: &ChildControlInput,
        owned_turn: Option<&str>,
    ) -> Result<Vec<u8>, Error> {
        let target = self.reviewed_child(item_id, revision)?;
        let action = input.action();
        if !target.allows_control(input)
            || (!matches!(
                action,
                InteractiveChildAction::Interrupt
                    | InteractiveChildAction::Stop
                    | InteractiveChildAction::Close
            ) && !self.children.control_clear)
            || self.children.uncertain_items.contains(item_id)
        {
            return Err(Error::State);
        }
        if input.requires_owned_turn()
            && (owned_turn.is_none()
                || target.turn_id.as_deref() != owned_turn
                || self
                    .opening
                    .as_ref()
                    .and_then(crate::msp_open::Opening::restored_active_turn)
                    != owned_turn)
        {
            return Err(Error::State);
        }
        let (child, attempt) = input.workflow_attempt().unwrap_or(("", 0));
        if let Some((old_rev, old_attempt, old_action)) = self
            .children
            .pending_work
            .get(&(item_id.into(), child.into()))
        {
            if (*old_action == InteractiveChildAction::Retry && attempt <= *old_attempt)
                || (*old_rev == revision && input.requires_owned_turn())
            {
                return Err(Error::State);
            }
        }
        let mut params = target.wire(input)?;
        params["commandId"] = command_id.into();
        if !matches!(self.phase, super::Phase::Listed) || self.result.is_some() {
            return Err(self.state_error());
        }
        self.children.remember_command(command_id)?;
        let frame = self.child_request(
            action.method(),
            &params,
            super::ReadKind::ChildCommand(target.clone(), command_id.to_owned(), action),
        )?;
        self.children.dispatched = Some((target, command_id.to_owned(), action));
        self.children.dispatched_input = Some(input.clone());
        Ok(frame)
    }
    /// Return the original command exactly once when cancelled or disconnected
    /// after the frame was issued and before a publishable receipt was taken.
    pub fn take_interrupted_child_result(
        &mut self,
    ) -> Option<ChildReadReply<ChildReadAcknowledgement>> {
        if !matches!(self.phase, super::Phase::Failed(_)) {
            return None;
        }
        let (target, command_id, action) = self.children.dispatched.take()?;
        self.children.uncertain(&target);
        Some(ChildReadReply::Unconfirmed {
            target,
            command_id,
            action,
        })
    }
    fn child_request(
        &mut self,
        method: &'static str,
        params: &Value,
        kind: super::ReadKind,
    ) -> Result<Vec<u8>, Error> {
        if !matches!(self.phase, super::Phase::Listed) || self.result.is_some() {
            return Err(self.state_error());
        }
        self.request(method, params, kind)
    }
    pub(super) fn validate_child_publication(&mut self, result: &mut super::ReadResult) {
        use super::ReadResult;
        match result {
            ReadResult::ChildInspection(value) => {
                if let ChildReadReply::Verified(read) = value {
                    if self
                        .reviewed_child(&read.target.item_id, read.target.revision)
                        .as_ref()
                        != Ok(&read.target)
                    {
                        *value = ChildReadReply::Superseded;
                    }
                }
            }
            ReadResult::ChildResult(value) => {
                self.children.dispatched = None;
                let input = self.children.dispatched_input.take();
                if let ChildReadReply::Verified(ack) = value {
                    if let Some(input) = input.filter(|i| i.requires_owned_turn()) {
                        let (child, attempt) = input.workflow_attempt().unwrap_or(("", 0));
                        self.children.pending_work.insert(
                            (ack.target.item_id.clone(), child.into()),
                            (ack.target.revision, attempt, input.action()),
                        );
                    }
                    // Acknowledgement is for the originally dispatched revision;
                    // newer child activity does not erase an accepted command.
                    if self.child_parent() != Ok(ack.target.parent_session.as_str()) {
                        *value = ChildReadReply::Superseded;
                    }
                }
            }
            _ => (),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::msp_handshake::{Handshake, Phase, ReadResult};
    use crate::msp_open::Opening;

    const OPEN: &str = "019acc17-57c3-730f-a838-84c9ee44b1d9";
    const READ: &str = "019acc17-57c3-730f-a838-84c9ee44b1da";

    fn owned() -> Handshake {
        let workspace = std::env::temp_dir();
        let workspace = workspace.to_str().unwrap();
        let mut opening = Opening::new(workspace, OPEN).unwrap();
        opening.acknowledge(&json!({"session":{"sessionId":"parent","workspaceRoot":workspace,"status":"idle"},"viewCursor":"cursor"})).unwrap();
        let mut peer = Handshake {
            phase: Phase::Listed,
            opened_verified: true,
            opening: Some(opening),
            ..Handshake::default()
        };
        peer.children.control_clear = true;
        peer
    }
    fn push(peer: &mut Handshake, frame: Value) {
        let mut bytes = serde_json::to_vec(&frame).unwrap();
        bytes.push(b'\n');
        peer.receive(&bytes).unwrap();
    }
    #[test]
    fn roster_read_is_versioned_parent_scoped_and_confers_no_child_authority() {
        use crate::msp_handshake::CURRENT_VERSION;
        let mut legacy = owned();
        assert!(legacy.read_opened_roster().is_err());
        let mut peer = Handshake::for_version(CURRENT_VERSION).unwrap();
        assert!(peer.read_opened_roster().is_err());
        peer.phase = Phase::Listed;
        peer.opening = legacy.opening.take();
        peer.opened_verified = true;
        let request: Value = serde_json::from_slice(&peer.read_opened_roster().unwrap()).unwrap();
        assert_eq!(request["method"], "subagent/list");
        assert_eq!(request["params"], json!({"sessionId":"parent"}));
        assert!(peer.read_opened_roster().is_err());
        push(&mut peer, json!({"jsonrpc":"2.0","id":request["id"],
            "result":{"subagents":[{"agentPath":"private","subagentId":"agent1",
            "controlStatus":"running","depth":1,"resultReady":false}]}}));
        assert!(matches!(peer.take_read_result(), Some(ReadResult::Roster(Ok(r))) if r.rows.len() == 1));
        assert!(peer.children.items.is_empty());
        let retry: Value = serde_json::from_slice(&peer.read_opened_roster().unwrap()).unwrap();
        push(&mut peer, json!({"jsonrpc":"2.0","id":retry["id"],
            "error":{"code":-32601,"message":"unsupported"}}));
        assert!(matches!(peer.take_read_result(), Some(ReadResult::Roster(Err(e))) if e.code == -32601));
        assert!(peer.read_opened_policy().is_ok());
    }

    #[test]
    fn roster_matches_only_unique_observed_child_in_current_parent() {
        use crate::msp_roster::Roster;
        let entry = || json!({"agentPath":"private/path","subagentId":"private-id",
            "controlStatus":"running","depth":1,"resultReady":false,"childSessionId":"private-session"});
        let mut children = LiveChildren::default();
        let make = |item: &str, agent: &str, session: &str| json!({
            "kind":"subagent", "status":"completed", "itemId":item, "revision":3,
            "subagentId":agent, "childSessionId":session
        });
        children.observe_item("parent", &make("private-item", "private-id", "private-session"));
        let target = children.target("parent", "private-item", 3).unwrap();
        let value = json!({"subagents":[entry()]});
        let roster = Roster::read_with_observed(&value, "parent", std::slice::from_ref(&target)).unwrap();
        let link = roster.rows[0].inspection.as_ref().unwrap();
        assert_eq!(link.item_id, "private-item");
        assert_eq!(link.revision, 3);
        assert!(!format!("{roster:?}").contains("private"));
        assert!(Roster::read_with_observed(&value, "other", std::slice::from_ref(&target)).unwrap().rows[0].inspection.is_none());
        assert!(Roster::read_with_observed(&value, "parent", &[target.clone(), target.clone()]).unwrap().rows[0].inspection.is_none());
        let mut conflict = target.clone();
        conflict.child_session = Some("other-session".into());
        assert!(Roster::read_with_observed(&value, "parent", &[target.clone(), conflict]).unwrap().rows[0].inspection.is_none());
        let mut second = entry();
        second["subagentId"] = json!("other-agent");
        let duplicates = json!({"subagents":[entry(),second]});
        assert!(Roster::read_with_observed(&duplicates, "parent", &[target]).unwrap().rows.iter().all(|row| row.inspection.is_none()));
    }

    fn observe(peer: &mut Handshake, rev: u64) {
        push(
            peer,
            json!({"jsonrpc":"2.0","method":"item/completed","params":{"sessionId":"parent",
            "item":{"itemId":"i","revision":rev,"kind":"subagent","status":"completed","childSessionId":"child","subagentId":"native","controlStatus":"closed"}}}),
        );
    }
    #[test]
    fn observed_child_inspection_keeps_only_original_normalizer_inputs() {
        let mut peer = owned();
        assert!(peer.inspect_observed_child("i", 1).is_err());
        observe(&mut peer, 2);
        observe(&mut peer, 1);
        let wire: Value =
            serde_json::from_slice(&peer.inspect_observed_child("i", 2).unwrap()).unwrap();
        assert_eq!(
            wire["params"],
            json!({"sessionId":"child","excludeItems":false})
        );
        push(
            &mut peer,
            json!({"jsonrpc":"2.0","id":wire["id"],"result":{"session":{"sessionId":"child","kind":"subagent","parentSessionId":"parent","workspaceRoot":"private"},
            "modelTurnRunning":false,"queuedInputs":[],"deliveredInputs":[{"text":"private"}],
            "prunedSubagents":[{"label":"private"}],
            "viewCursor":"v","history":{"mode":"anchoredSnapshot","snapshot":{"viewCursor":"v","schemaVersion":1,"state":{"items":[{"kind":"toolCall","itemId":"t","visibleOutput":"output 🌙","outputRef":{"key":"private"},"args":"private"}],
            "tokenUsage":{"promptTokens":1,"outputTokens":2,"totalTokens":3,"secret":"private"}}}},"worktree":{"headCommit":"commit","worktreeRoot":"private"}}}),
        );
        let Some(ReadResult::ChildInspection(ChildReadReply::Verified(value))) =
            peer.take_read_result()
        else {
            panic!("expected verified child")
        };
        let view = value.display();
        assert_eq!(view.session_id, "child");
        assert_eq!(view.model_turn_running, Some(false));
        assert_eq!(view.queued_inputs, Some(0));
        assert_eq!(view.delivered_inputs, Some(1));
        assert_eq!(view.pruned_subagents, Some(1));
        assert_eq!(view.tokens, Some([1, 2, 3]));
        assert_eq!(view.total, 1);
        assert_eq!(view.items[0].text, "output 🌙");
        assert!(view.items[0].shortened && view.shortened);
        let clean = value.original_read;
        assert_eq!(
            clean["history"]["snapshot"]["state"]["items"][0],
            json!({"kind":"toolCall","itemId":"t","visibleOutput":"output 🌙","outputRef":true})
        );
        assert_eq!(clean["worktree"], json!({"headCommit":"commit"}));
        assert!(!clean.to_string().contains("private"));
        peer.cancel();
        assert!(peer.inspect_observed_child("i", 2).is_err());
    }
    #[test]
    fn checkpoint_ownership_survives_later_child_revisions_without_granting_control() {
        use InteractiveChildAction::*;
        let mut peer = owned();
        peer.children.ended = crate::msp_restore::EndedWorkflows::read(&json!({
            "prunedSubagents":[{"sessionId":"child","subagentId":"native","endedWorkflowRunId":"run"}]
        })).unwrap();
        assert!(peer.opened_child_reviews().unwrap().is_empty());
        for (rev, binding) in [(1,json!({"childSessionId":"child","subagentId":"other"})),
                               (2,json!({"subagentId":"native"})),
                               (3,json!({"workflowRunId":"run","subagentId":"other"}))] {
            let mut row = json!({"itemId":"i","revision":rev,"kind":"subagent","status":"completed","controlStatus":"resultReady"});
            row.as_object_mut().unwrap().extend(binding.as_object().unwrap().clone());
            peer.children.observe_item("parent",&row);
            let target = peer.reviewed_child("i",rev).unwrap();
            assert!(target.workflow_ended && target.allows(InteractiveChildAction::ReadResult));
            assert!(!target.allows(FollowupTask) && !target.allows(Close));
        }
    }

    #[test]
    fn child_submission_requires_the_current_attempt_membership_and_owned_turn() {
        use InteractiveChildAction::{FollowupTask, Reopen, Retry};
        let mut peer = owned();
        let root = std::env::temp_dir();
        let root = root.to_str().unwrap();
        let mut restored = Opening::restore(root, OPEN, "parent").unwrap();
        restored.acknowledge(&json!({"session":{"sessionId":"parent","workspaceRoot":root,"status":"running","activeTurnId":"turn","modelId":"reviewed","providerId":"meta"},"viewCursor":"v","history":{"mode":"inline","items":[]},"pendingRequests":[]})).unwrap();
        peer.opening = Some(restored);
        let row = json!({"itemId":"i","revision":2,"kind":"subagent","status":"completed","controlStatus":"resultReady","subagentId":"native","turnId":"turn"});
        peer.children.observe_item("parent", &row);
        let text = ChildControlInput::Message {
            action: FollowupTask,
            body: "\u{feff} reviewed 🟣 \n".into(),
        };
        assert_eq!(text.normalized().unwrap().body(), Some("reviewed 🟣"));
        assert!(peer
            .submit_observed_child("i", 2, READ, &text, None)
            .is_err());
        peer.children.observe_item("parent",&json!({"itemId":"workflow","kind":"workflow","turnId":"turn","revision":2,"status":"inProgress","workflowRunId":"run",
            "children":[{"childId":"native","attempt":1,"status":"running"},{"childId":"native","attempt":2,"status":"running"}]}));
        let child = peer.reviewed_child("i", 2).unwrap();
        assert!(child.workflow_owned);
        assert!(!child.allows(FollowupTask));
        assert!(!child.allows(Reopen));
        let act = |attempt| ChildControlInput::WorkflowAttempt {
            action: Retry,
            child_id: "native".into(),
            attempt,
        };
        assert!(peer
            .submit_observed_child("workflow", 2, READ, &act(1), Some("turn"))
            .is_err());
        let wire: Value = serde_json::from_slice(
            &peer
                .submit_observed_child("workflow", 2, READ, &act(2), Some("turn"))
                .unwrap(),
        )
        .unwrap();
        assert_eq!(
            wire["params"],
            json!({"sessionId":"parent","commandId":READ,"workflowRunId":"run","childId":"native","attempt":2,"action":"retry"})
        );
        push(
            &mut peer,
            json!({"jsonrpc":"2.0","id":wire["id"],"result":{"commandId":READ,"status":"accepted"}}),
        );
        assert!(matches!(
            peer.take_read_result(),
            Some(ReadResult::ChildResult(ChildReadReply::Verified(_)))
        ));
        assert!(peer
            .submit_observed_child("workflow", 2, OPEN, &act(2), Some("turn"))
            .is_err());

        let mut live=crate::msp_pending::PendingState::restored("parent",Some("turn"),&[]).unwrap();
        assert!(peer.steer_restored_turn(&live,"parent","foreign",OPEN,"adjust").is_err());
        assert!(peer.steer_restored_turn(&live,"parent","turn",OPEN,"\u{feff}").is_err());
        let text="🟣".repeat(32000);
        assert!(peer.steer_restored_turn(&live,"parent","turn",OPEN,&(text.clone()+"x")).is_err());
        let steering:Value=serde_json::from_slice(&peer.steer_restored_turn(&live,"parent","turn",OPEN,&text).unwrap()).unwrap();
        assert_eq!(steering["params"]["input"],json!([{"type":"text","text":text}]));
        push(&mut peer,json!({"jsonrpc":"2.0","id":steering["id"],"result":{"commandId":OPEN,"turnId":"other","status":"accepted"}}));
        assert!(matches!(peer.take_read_result(),Some(ReadResult::Steering(crate::msp_handshake::SteeringOutcome::Unconfirmed))));
        live.finish_observed_turn(&json!({"sessionId":"parent","turnId":"turn","terminal":"completed"})).unwrap();
        assert!(peer.steer_restored_turn(&live,"parent","turn","019acc17-57c3-730f-a838-84c9ee44b1db","after completion").is_err());
    }
    #[test]
    fn a_verified_retained_session_releases_prior_batch_limits_but_keeps_parent_changes() {
        let mut peer = owned();
        for _ in 0..300 {
            push(
                &mut peer,
                json!({"jsonrpc":"2.0","method":"session/listChanged","params":{}}),
            );
            peer.finish_retained_batch().unwrap();
        }
        push(
            &mut peer,
            json!({"jsonrpc":"2.0","method":"session/permissionProfileChanged","params":{"sessionId":"parent","commandId":"other-command"}}),
        );
        assert!(peer.finish_retained_batch().is_err());
        assert!(peer.opened_child_reviews().is_err());
    }
    #[test]
    fn unknown_dispatched_read_result_locks_item_and_cannot_be_retried() {
        let mut refused = owned();
        observe(&mut refused, 7);
        let wire: Value =
            serde_json::from_slice(&refused.read_observed_child_result("i", 7, READ).unwrap())
                .unwrap();
        push(
            &mut refused,
            json!({"jsonrpc":"2.0","id":wire["id"],"error":{"code":-32030,"message":"Rejected","data":{"kind":"commandRejected"}}}),
        );
        assert!(
            matches!(refused.take_read_result(),Some(ReadResult::ChildResult(ChildReadReply::Refused(e))) if e.code == -32030 && e.kind == "commandRejected")
        );
        let mut interrupted = owned();
        observe(&mut interrupted, 7);
        interrupted
            .read_observed_child_result("i", 7, READ)
            .unwrap();
        assert!(interrupted.eof().is_err());
        assert!(
            matches!(interrupted.take_interrupted_child_result(),Some(ChildReadReply::Unconfirmed { ref command_id, .. }) if command_id==READ)
        );
        assert!(interrupted.take_interrupted_child_result().is_none());
        let mut peer = owned();
        observe(&mut peer, 7);
        let wire: Value =
            serde_json::from_slice(&peer.read_observed_child_result("i", 7, READ).unwrap())
                .unwrap();
        assert_eq!(
            wire["params"],
            json!({"sessionId":"parent","subagentId":"native","commandId":READ})
        );
        push(
            &mut peer,
            json!({"jsonrpc":"2.0","id":wire["id"],"result":{"commandId":READ,"status":"other"}}),
        );
        assert!(matches!(
            peer.take_read_result(),
            Some(ReadResult::ChildResult(ChildReadReply::Unconfirmed { .. }))
        ));
        assert!(peer.read_observed_child_result("i", 7, OPEN).is_err());
        observe(&mut peer, 8);
        assert!(peer.read_observed_child_result("i", 8, READ).is_err());
    }
}
