//! Bounded retained history for a durable, already-known Muse session.
use crate::msp_handshake::Error;
use serde_json::Value;
use std::collections::{BTreeSet, HashSet};

/// Negative authority only. A checkpoint summary never creates a routable child.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct EndedWorkflows {
    pub(crate) runs: BTreeSet<String>,
    pub(crate) sessions: BTreeSet<String>,
    pub(crate) agents: BTreeSet<String>,
}
impl EndedWorkflows {
    pub(crate) fn read(result: &Value) -> Result<Self, Error> {
        let mut ended = Self::default();
        let Some(raw) = result.get("prunedSubagents") else { return Ok(ended) };
        let rows = raw.as_array().ok_or(Error::Protocol)?;
        if rows.len() > 2000 { return Err(Error::Capacity); }
        for row in rows {
            let Some(run) = row.get("endedWorkflowRunId") else { continue };
            ended.runs.insert(id(run)?.to_owned());
            ended.sessions.insert(id(&row["sessionId"])?.to_owned());
            if let Some(agent) = row.get("subagentId") {
                ended.agents.insert(id(agent)?.to_owned());
            }
        }
        Ok(ended)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct RestoredMessage {
    pub id: String,
    pub kind: String,
    pub turn_id: String,
    pub text: String,
    pub revision: u64,
    pub status: String,
    pub phase: String,
}
/// Display-only checkpoint data. Prompts and labels are excluded from diagnostics.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct ResumeSummary {
    pub queued: Vec<String>,
    pub pruned: Vec<String>,
    pub omitted_children: usize,
}
impl std::fmt::Debug for ResumeSummary {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ResumeSummary")
            .field("queued", &self.queued.len())
            .field("pruned", &(self.pruned.len() + self.omitted_children))
            .finish()
    }
}

fn preview(value: &Value, fallback: &str, limit: usize, truncated: bool) -> String {
    let mut chars = value.as_str().unwrap_or_default().chars()
        .map(|c| if c.is_control() { ' ' } else { c });
    let text: String = chars.by_ref().take(limit).collect();
    let text = text.trim();
    if text.is_empty() { return fallback.to_owned(); }
    if truncated || chars.next().is_some() { format!("{text}…") } else { text.into() }
}

#[derive(Debug, PartialEq, Eq)]
pub struct RestoredSession {
    pub summary: ResumeSummary,
    pub mode: String,
    pub active_turn: Option<String>,
    pub queued_turns: Vec<String>,
    pub(crate) queue_commands: std::collections::BTreeMap<String, String>,
    pub pending_requests: Vec<Value>,
    pub messages: Vec<RestoredMessage>,
    pub children: Vec<Value>,
    pub(crate) ended_workflows: EndedWorkflows,
    pub compactions: Vec<Value>,
    pub tools: Vec<Value>,
    pub context_usage: Option<Value>,
}
fn id(value: &Value) -> Result<&str, Error> {
    value
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 512 && !s.chars().any(char::is_control))
        .ok_or(Error::Protocol)
}
impl RestoredSession {
    pub(crate) fn read(result: &Value, cursor: &str) -> Result<Self, Error> {
        let session = &result["session"];
        let active_turn = match session["status"].as_str() {
            Some("idle") if session.get("activeTurnId") == Some(&Value::Null) => None,
            Some("running") => Some(id(&session["activeTurnId"])?.to_owned()),
            _ => return Err(Error::Protocol),
        };
        let history = &result["history"];
        let mode = history["mode"].as_str().ok_or(Error::Protocol)?;
        let (items, queued, context_usage) = match mode {
            "inline" => (
                history["items"].as_array().ok_or(Error::Protocol)?,
                &[][..],
                None,
            ),
            "snapshot" | "anchoredSnapshot" => {
                let snapshot = &history["snapshot"];
                let state = &snapshot["state"];
                if snapshot["schemaVersion"] != 1
                    || snapshot["viewCursor"] != cursor
                    || state["activeTurn"]["turnId"] != session["activeTurnId"]
                {
                    return Err(Error::Protocol);
                }
                (
                    state["items"].as_array().ok_or(Error::Protocol)?,
                    state["queuedTurns"]
                        .as_array()
                        .ok_or(Error::Protocol)?
                        .as_slice(),
                    state.get("contextUsage").filter(|v| !v.is_null()).cloned(),
                )
            }
            _ => return Err(Error::Protocol),
        };
        let pending = result["pendingRequests"]
            .as_array()
            .ok_or(Error::Protocol)?;
        if items.len() > 2000 || queued.len() > 128 || pending.len() > 32 {
            return Err(Error::Capacity);
        }
        for p in pending {
            let field = match p["kind"].as_str() {
                Some("approval") => "approvalId",
                Some("userInput") => "userInputId",
                _ => return Err(Error::Protocol),
            };
            id(&p[field])?;
            if !p["viewCursor"].is_string() {
                return Err(Error::Protocol);
            }
        }
        let mut view = Self {
            summary: ResumeSummary::default(),
            mode: mode.into(),
            active_turn,
            queued_turns: Vec::new(),
            queue_commands: Default::default(),
            pending_requests: pending.clone(),
            messages: Vec::new(),
            children: Vec::new(),
            ended_workflows: EndedWorkflows::read(result)?,
            compactions: Vec::new(),
            tools: Vec::new(),
            context_usage,
        };
        let mut text_remaining = 524288usize;
        for item in items {
            let item_id = id(&item["itemId"])?;
            let kind = id(&item["kind"])?;
            let revision = item["revision"]
                .as_u64()
                .filter(|n| *n >= 1)
                .ok_or(Error::Protocol)?;
            match kind {
                "agentMessage" | "userMessage" => {
                    let text = item["text"].as_str().ok_or(Error::Protocol)?;
                    text_remaining = text_remaining
                        .checked_sub(text.encode_utf16().count())
                        .ok_or(Error::Capacity)?;
                    let phase = match &item["messagePhase"] {
                        Value::Null => "finalAnswer",
                        v => v.as_str().ok_or(Error::Protocol)?,
                    };
                    view.messages.push(RestoredMessage {
                        id: item_id.into(),
                        kind: kind.into(),
                        turn_id: id(&item["turnId"])?.into(),
                        text: text.into(),
                        revision,
                        status: item["status"].as_str().ok_or(Error::Protocol)?.into(),
                        phase: phase.into(),
                    });
                }
                "workflow" | "subagent" => view.children.push(item.clone()),
                "toolCall" => view.tools.push(item.clone()),
                "compaction" => view.compactions.push(item.clone()),
                _ => (),
            }
        }
        let mut seen = HashSet::new();
        for entry in queued {
            let turn = id(&entry["turnId"])?;
            if view.active_turn.as_deref() == Some(turn) { return Err(Error::Protocol); }
            let command = entry.get("commandId").map(id).transpose()?;
            if seen.insert(turn) {
                if let Some(command) = command {
                    if view.queue_commands.values().any(|prior| prior == command) {
                        return Err(Error::Protocol);
                    }
                    view.queue_commands.insert(turn.into(), command.into());
                }
                view.queued_turns.push(turn.into());
                view.summary.queued.push(preview(
                    &entry["displayText"], "Preview unavailable", 240, entry["truncated"] == true,
                ));
            } else if command != view.queue_commands.get(turn).map(String::as_str) {
                return Err(Error::Protocol);
            }
        }
        if let Some(rows) = result["prunedSubagents"].as_array() {
            view.summary.omitted_children = rows.len().saturating_sub(128);
            for row in rows.iter().take(128) {
                let label = preview(&row["label"], "Child session", 80, false);
                let status = match row.get("status").and_then(Value::as_str) {
                    None if row.get("status").is_none() => "running",
                    Some("running") => "running",
                    Some("completed") => "completed",
                    Some("failed") => "failed",
                    _ => "status unavailable",
                };
                let ended = if row.get("endedWorkflowRunId").is_some() { " · workflow ended" } else { "" };
                view.summary.pruned.push(format!("{label} · {status}{ended}"));
            }
        }
        Ok(view)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn checkpoint_previews_are_bounded_and_do_not_create_actions() {
        let mut envelope = json!({"session":{"status":"idle","activeTurnId":null},"pendingRequests":[],
            "prunedSubagents":[{"sessionId":"old","label":"private child","endedWorkflowRunId":"w","status":"completed"}],
            "history":{"mode":"snapshot","snapshot":{"schemaVersion":1,"viewCursor":"v","state":{
                "items":[],"queuedTurns":[{"turnId":"a","displayText":"private🌙","truncated":true},
                    {"turnId":"a","displayText":"other"},{"turnId":"b"},{"turnId":"c","displayText":"🌙".repeat(300)}]}}}});
        let view = RestoredSession::read(&envelope, "v").unwrap();
        assert_eq!(view.summary.queued[0], "private🌙…");
        assert_eq!(view.summary.queued[1], "Preview unavailable");
        assert_eq!(view.summary.queued[2].chars().count(), 241);
        assert_eq!(view.summary.pruned, ["private child · completed · workflow ended"]);
        assert!(view.children.is_empty() && view.messages.is_empty());
        assert!(!format!("{:?}", view.summary).contains("private"));
        envelope["prunedSubagents"][0]["endedWorkflowRunId"] = json!(false);
        assert_eq!(RestoredSession::read(&envelope, "v"), Err(Error::Protocol));
    }

    #[test]
    fn restores_messages_and_pending_pointers_without_replaying_any_work() {
        let mut envelope = json!({"session":{"status":"running","activeTurnId":"t1"},"viewCursor":"v",
            "history":{"mode":"anchoredSnapshot","snapshot":{"schemaVersion":1,"viewCursor":"v","state":{"activeTurn":{"turnId":"t1"},
            "queuedTurns":[{"turnId":"a"},{"turnId":"a"},{"turnId":"b"}],"items":[
            {"itemId":"i","kind":"agentMessage","revision":2,"turnId":"t1","status":"completed","text":"saved 🌙"},
            {"itemId":"j","kind":"subagent","revision":1,"childSessionId":"nested"},
            {"itemId":"k","kind":"compaction","revision":1},{"itemId":"l","kind":"toolCall","revision":1}]}}},
            "pendingRequests":[{"kind":"userInput","userInputId":"preserved","viewCursor":"v"}]});
        let view = RestoredSession::read(&envelope, "v").unwrap();
        assert_eq!(view.messages[0].text, "saved 🌙");
        assert_eq!(view.messages[0].phase, "finalAnswer");
        assert_eq!(view.children[0]["childSessionId"], "nested");
        assert_eq!(view.pending_requests[0]["userInputId"], "preserved");
        assert_eq!(view.queued_turns, ["a", "b"]);
        assert_eq!(view.tools.len(), 1);
        assert_eq!(view.compactions.len(), 1);
        envelope["history"]["snapshot"]["state"]["items"][0]["text"] = json!("🌙".repeat(262145));
        assert_eq!(RestoredSession::read(&envelope, "v"), Err(Error::Capacity));
    }
}
