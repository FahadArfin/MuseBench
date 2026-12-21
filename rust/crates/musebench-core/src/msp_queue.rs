//! Observe submissions already admitted by Muse. No local command, approval,
//! billing grant or tool ownership can be derived from a queued turn.
use super::{Error, Handshake};
use crate::{msp_pending::PendingState, msp_restore::RestoredSession};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QueueProgress {
    Queued,
    Running,
    Completed,
    Failed,
    Cancelled,
}
impl QueueProgress {
    pub fn pending(self) -> bool {
        matches!(self, Self::Queued | Self::Running)
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Queued => "Queued",
            Self::Running => "Running",
            Self::Completed => "Completed",
            Self::Failed => "Failed",
            Self::Cancelled => "Cancelled",
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct QueueRow {
    pub finish_notice: Option<&'static str>,
    pub state: QueueProgress,
    pub answer: Option<std::sync::Arc<str>>,
}
impl QueueRow {
    pub fn pending(&self) -> bool {
        self.state.pending()
    }
    pub fn label(&self) -> &'static str {
        self.state.label()
    }
}

struct ItemOwner {
    turn: String,
    kind: String,
    revision: u64,
    closed: bool,
}

#[derive(Default)]
pub(super) struct Queue {
    entries: BTreeMap<String, (usize, Option<String>)>,
    progress: Vec<QueueRow>,
    items: BTreeMap<String, ItemOwner>,
    seen: BTreeMap<[u8; 32], [u8; 32]>,
}

impl Queue {
    pub(super) fn restore(&mut self, snapshot: &RestoredSession) {
        self.entries = snapshot
            .queued_turns
            .iter()
            .enumerate()
            .map(|(i, turn)| {
                (
                    turn.clone(),
                    (i, snapshot.queue_commands.get(turn).cloned()),
                )
            })
            .collect();
        self.progress = vec![
            QueueRow {
                state: QueueProgress::Queued,
                finish_notice: None,
                answer: None
            };
            self.entries.len()
        ];
        self.items.clear();
        self.seen.clear();
    }
    pub(super) fn pending(&self) -> bool {
        self.progress.iter().any(|stage| stage.pending())
    }

    fn observe(&mut self, live: &PendingState, frame: &Value) -> Result<bool, Error> {
        if self.entries.is_empty() {
            return Ok(false);
        }
        let p = &frame["params"];
        let item = &p["item"];
        let Some(method) = frame["method"].as_str() else {
            return Ok(false);
        };
        let turn = match method {
            "turn/started"
            | "turn/completed"
            | "turn/retracted"
            | "turn/modelAttemptStarted"
            | "turn/retryScheduled"
            | "turn/modelRetryScheduled" => p["turnId"].as_str(),
            "item/delta" => {
                let Some(owner) = p["itemId"].as_str().and_then(|id| self.items.get(id)) else {
                    return Ok(false);
                };
                if p.get("turnId").is_some_and(|t| t != &owner.turn) {
                    return Err(Error::Protocol);
                }
                Some(owner.turn.as_str())
            }
            "item/started" | "item/updated" | "item/completed"
                if matches!(
                    item["kind"].as_str(),
                    Some(
                        "userMessage"
                            | "agentMessage"
                            | "toolCall"
                            | "reasoning"
                            | "systemNotice"
                            | "peerMessage"
                            | "subagentInput"
                            | "subagentResult"
                    )
                ) =>
            {
                item["turnId"].as_str()
            }
            _ => return Ok(false),
        };
        let Some((index, command)) = turn.and_then(|t| self.entries.get(t)) else {
            return Ok(false);
        };
        if p["sessionId"] != live.session_id() {
            return Ok(false);
        }
        if frame["jsonrpc"] != "2.0"
            || ["id", "error", "result"]
                .iter()
                .any(|k| frame.get(*k).is_some())
        {
            return Err(Error::Protocol);
        }
        let cursor = p["viewCursor"]
            .as_str()
            .filter(|s| !s.is_empty() && s.len() <= 32768)
            .ok_or(Error::Protocol)?;
        let key: [u8; 32] = Sha256::digest(cursor.as_bytes()).into();
        let digest: [u8; 32] =
            Sha256::digest(serde_json::to_vec(frame).map_err(|_| Error::Protocol)?).into();
        if let Some(old) = self.seen.get(&key) {
            return if old == &digest {
                Ok(true)
            } else {
                Err(Error::Protocol)
            };
        }
        if self.seen.len() >= 32000 {
            return Err(Error::Capacity);
        }
        let state = self.progress[*index].state;
        let matches_command = command.as_deref().is_some_and(|id| p["commandId"] == id);
        let idle = live.active_turn().is_none() && !live.has_pending();
        match method {
            "turn/started"
                if matches_command
                    && idle
                    && state == QueueProgress::Queued
                    && !self
                        .progress
                        .iter()
                        .any(|r| r.state == QueueProgress::Running) =>
            {
                self.progress[*index].state = QueueProgress::Running;
            }
            "turn/retracted" if matches_command && state.pending() => {
                // Even an accepted retraction has its own terminal notification.
            }
            "turn/completed" if idle && state == QueueProgress::Running => {
                if p.get("commandId").is_some() && !matches_command {
                    return Err(Error::State);
                }
                self.progress[*index].state = match p["terminal"].as_str() {
                    Some("completed") => QueueProgress::Completed,
                    Some("cancelled") => QueueProgress::Cancelled,
                    Some("failed") => QueueProgress::Failed,
                    _ => return Err(Error::Protocol),
                };
                self.progress[*index].finish_notice = super::finish_notice(p);
            }
            "turn/started" | "turn/retracted" | "turn/completed" => return Err(Error::State),
            // A queued user message may be projected before launch. Do not fold
            // these records into a different local turn or trigger its tools.
            "item/started" | "item/updated" | "item/completed"
                if state == QueueProgress::Running || item["kind"] == "userMessage" =>
            {
                let id = item["itemId"]
                    .as_str()
                    .filter(|s| !s.is_empty() && s.len() <= 512)
                    .ok_or(Error::Protocol)?;
                let kind = item["kind"].as_str().ok_or(Error::Protocol)?;
                let revision = item["revision"]
                    .as_u64()
                    .filter(|r| *r > 0)
                    .ok_or(Error::Protocol)?;
                let turn = turn.ok_or(Error::Protocol)?;
                let previous = self.items.get(id);
                if previous.is_some_and(|old| old.turn != turn || old.kind != kind) {
                    return Err(Error::Protocol);
                }
                if previous.is_none() && self.items.len() >= 2000 {
                    return Err(Error::Capacity);
                }
                if previous.is_none_or(|old| old.revision < revision) {
                    let closed = method == "item/completed" || item["status"] == "completed";
                    if previous.is_some_and(|old| old.closed && !closed) {
                        return Err(Error::Protocol);
                    }
                    if kind == "agentMessage"
                        && closed
                        && item["status"] == "completed"
                        && matches!(item["messagePhase"].as_str(), None | Some("finalAnswer"))
                    {
                        let text = item["text"].as_str().ok_or(Error::Protocol)?;
                        let mut chars = text.chars();
                        let mut preview: String = chars.by_ref().take(4096).collect();
                        if chars.next().is_some() {
                            preview.push('…');
                        }
                        self.progress[*index].answer = Some(preview.into());
                    }
                    self.items.insert(
                        id.into(),
                        ItemOwner {
                            turn: turn.into(),
                            kind: kind.into(),
                            revision,
                            closed,
                        },
                    );
                }
            }
            "item/delta" if state == QueueProgress::Running => {
                // Deltas identify only an item. Display the authoritative completed
                // snapshot instead of appending unverified text to a local draft.
                let owner = p["itemId"]
                    .as_str()
                    .and_then(|id| self.items.get(id))
                    .ok_or(Error::Protocol)?;
                if owner.closed || !p["delta"].is_string() {
                    return Err(Error::Protocol);
                }
            }
            _ if state == QueueProgress::Running => (),
            _ => return Err(Error::State),
        }
        self.seen.insert(key, digest);
        Ok(true)
    }
}

impl Handshake {
    pub fn queue_progress(&self) -> &[QueueRow] {
        &self.queue.progress
    }
    pub fn observe_restored_queue(
        &mut self,
        live: &PendingState,
        frame: &Value,
    ) -> Result<bool, Error> {
        if self.queue.entries.is_empty() || frame.get("method").is_none() {
            return Ok(false);
        }
        let opening = self
            .opening
            .as_ref()
            .filter(|o| self.opened_verified && o.undisturbed())
            .ok_or(Error::State)?;
        if live.session_id() != opening.identity()?.0 {
            return Err(Error::State);
        }
        let before = self.queue.seen.len();
        let handled = self.queue.observe(live, frame)?;
        if self.queue.seen.len() != before && frame["method"] == "turn/started" {
            // An older locally owned terminal no longer identifies the latest turn.
            self.compaction.terminal = None;
        }
        Ok(handled)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn queue() -> Queue {
        let snapshot = RestoredSession::read(&json!({
            "session":{"status":"idle","activeTurnId":null}, "pendingRequests":[],
            "history":{"mode":"snapshot","snapshot":{"schemaVersion":1,"viewCursor":"v",
                "state":{"items":[],"queuedTurns":[{"turnId":"a","commandId":"one"},{"turnId":"b","commandId":"two"}]}}}
        }),"v").unwrap();
        let mut queue = Queue::default();
        queue.restore(&snapshot);
        queue
    }
    fn event(method: &str, cursor: &str, turn: &str, command: &str) -> Value {
        json!({"jsonrpc":"2.0","method":method,"params":{"sessionId":"s","turnId":turn,
            "viewCursor":cursor,"commandId":command,"terminal":"completed"}})
    }

    #[test]
    fn finish_notice_is_display_only_and_bound_to_the_queued_turn() {
        let mut q = queue();
        let live = PendingState::restored("s", None, &[]).unwrap();
        q.observe(&live, &event("turn/started", "start", "a", "one")).unwrap();
        let mut end = event("turn/completed", "end", "a", "two");
        let p = &mut end["params"];
        assert_eq!(super::super::finish_notice(p), None);
        p["finishReason"] = json!("future");
        assert_eq!(super::super::finish_notice(p), None);
        p["finishReason"] = json!("length");
        assert!(super::super::finish_notice(p).unwrap().contains("output limit"));
        p["finishReason"] = json!("content_filter");
        p["refusal"] = json!({"details":"private"});
        assert_eq!(q.observe(&live, &end), Err(Error::State));
        assert!(q.progress[0].pending());
        end["params"].as_object_mut().unwrap().remove("commandId");
        q.observe(&live, &end).unwrap();
        assert_eq!(q.progress[0].state, QueueProgress::Completed);
        assert_eq!(q.progress[0].finish_notice, Some("The provider’s safety filter limited this reply."));
        assert!(q.progress[0].answer.is_none());
        assert!(q.progress[1].finish_notice.is_none());
    }

    #[test]
    fn holds_until_every_correlated_turn_reaches_a_terminal() {
        let mut q = queue();
        let live = PendingState::restored("s", None, &[]).unwrap();
        let start = event("turn/started", "c1", "a", "one");
        assert_eq!(q.observe(&live, &start), Ok(true));
        assert_eq!(
            q.observe(&live, &event("turn/started", "dup", "b", "two")),
            Err(Error::State)
        );
        assert_eq!(
            q.observe(&live, &event("turn/retracted", "c2", "a", "one")),
            Ok(true)
        );
        assert!(q.pending());
        let end = event("turn/completed", "c3", "a", "one");
        assert_eq!(q.observe(&live, &end), Ok(true));
        assert_eq!(q.observe(&live, &start), Ok(true));
        assert_eq!(q.observe(&live, &end), Ok(true));
        assert!(q.pending());
        assert_eq!(
            q.observe(&live, &event("turn/started", "c4", "b", "two")),
            Ok(true)
        );
        let mut failed = event("turn/completed", "c5", "b", "two");
        failed["params"]["terminal"] = json!("failed");
        assert_eq!(q.observe(&live, &failed), Ok(true));
        assert_eq!(
            q.progress.iter().map(|r| r.state).collect::<Vec<_>>(),
            [QueueProgress::Completed, QueueProgress::Failed]
        );
        assert!(!q.pending());
        assert_eq!(
            q.observe(&live, &event("turn/completed", "c5", "b", "two")),
            Err(Error::Protocol)
        );
    }

    #[test]
    fn delta_belongs_to_its_observed_item_and_only_final_text_is_displayed() {
        let mut q = queue();
        let live = PendingState::restored("s", None, &[]).unwrap();
        q.observe(&live, &event("turn/started", "c1", "a", "one"))
            .unwrap();
        let mut item = event("item/started", "c2", "a", "one");
        item["params"]["item"] = json!({"itemId":"i","kind":"agentMessage","turnId":"a","revision":1,"status":"inProgress"});
        q.observe(&live, &item).unwrap();
        let delta = json!({"jsonrpc":"2.0","method":"item/delta","params":{"sessionId":"s","itemId":"i","viewCursor":"c3","delta":"partial"}});
        assert_eq!(q.observe(&live, &delta), Ok(true));
        assert!(q.progress[0].answer.is_none());
        item["method"] = json!("item/completed");
        item["params"]["viewCursor"] = json!("c4");
        item["params"]["item"]["status"] = json!("completed");
        item["params"]["item"]["revision"] = json!(2);
        item["params"]["item"]["text"] = json!("answer");
        q.observe(&live, &item).unwrap();
        assert_eq!(q.progress[0].answer.as_deref(), Some("answer"));
        assert!(q.pending());
    }

    #[test]
    fn foreign_and_unconfirmed_events_never_release_a_restored_queue() {
        let mut q = queue();
        let live = PendingState::restored("s", None, &[]).unwrap();
        let start = event("turn/started", "c", "a", "one");
        assert_eq!(
            q.observe(&PendingState::restored("other", None, &[]).unwrap(), &start),
            Ok(false)
        );
        assert_eq!(
            q.observe(
                &PendingState::restored("s", Some("active"), &[]).unwrap(),
                &start
            ),
            Err(Error::State)
        );
        assert_eq!(
            q.observe(&live, &event("turn/started", "c", "a", "two")),
            Err(Error::State)
        );
        assert_eq!(
            q.observe(&live, &event("turn/completed", "x", "a", "one")),
            Err(Error::State)
        );
        assert_eq!(
            q.observe(&live, &event("turn/started", "y", "unknown", "one")),
            Ok(false)
        );
        let mut invalid = start.clone();
        invalid["id"] = json!(42);
        assert_eq!(q.observe(&live, &invalid), Err(Error::Protocol));
        assert_eq!(
            q.progress.iter().map(|r| r.state).collect::<Vec<_>>(),
            [QueueProgress::Queued, QueueProgress::Queued]
        );
    }
}
