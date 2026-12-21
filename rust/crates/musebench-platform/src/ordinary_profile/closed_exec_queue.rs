use super::*;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct QueuedPlan {
    pub(super) id: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(super) resumed: bool,
    // Older Plan receipts have no mode marker. Chat receipts represent either
    // the original one-head restricted resume or an explicit single-row review.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(super) chat_no_shell: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(super) single_chat: bool,
    // Receipts written before indexed review always refer to row zero.
    #[serde(default, skip_serializing_if = "is_first")]
    pub(super) position: usize,
    revision: u64,
    head: String,
    tail: String,
}
fn is_first(position: &usize) -> bool { *position == 0 }

// Keep the original head/tail encoding at position zero. At other positions
// the tail is the ordered queue left after removing only the selected row.
fn remainder(items: &[Value], position: usize) -> String {
    let rest: Vec<_> = items.iter().enumerate()
        .filter_map(|(index, row)| (index != position).then_some(row)).collect();
    fingerprint(&json!(rest))
}
fn fingerprint(value: &Value) -> String {
    format!("{:x}", Sha256::digest(value.to_string().as_bytes()))
}
fn head_fingerprint(value: &Value) -> Result<String> {
    let mut head = value.clone();
    head.as_object_mut().ok_or(Unsupported)?.remove("delivery");
    Ok(fingerprint(&head))
}

impl QueuedPlan {
    pub(super) fn review(
        t: &Value,
        reviewed: &SavedQueue,
        mode: RestrictedTurnMode,
    ) -> Result<(Self, Value, Value)> {
        Self::review_at(t, reviewed, mode, 0, false)
    }
    pub(super) fn review_at(
        t: &Value,
        reviewed: &SavedQueue,
        mode: RestrictedTurnMode,
        position: usize,
        single_chat: bool,
    ) -> Result<(Self, Value, Value)> {
        let items = t["promptQueue"]
            .as_array()
            .filter(|v| !v.is_empty() && v.len() <= 5)
            .ok_or(Unsupported)?;
        let row = items.get(position).ok_or(Stale)?;
        if single_chat && mode != RestrictedTurnMode::ChatNoShell {
            return Err(Unsupported);
        }
        if position != 0 || single_chat {
            if (!single_chat && mode != RestrictedTurnMode::Plan) || row["runOptions"]["approval"] != "ask"
                || items.iter().any(|item| item.get("delivery").is_some_and(|d| d != "ready"))
            {
                return Err(Unsupported);
            }
            if !reviewed.held || items.len() != reviewed.rows.len()
                || items.iter().zip(&reviewed.rows).any(|(raw, shown)|
                    raw["id"] != shown.id || raw.get("revision").map_or(Some(0), Value::as_u64) != Some(shown.revision))
            {
                return Err(Stale);
            }
        }
        let chat_no_shell = match mode {
            RestrictedTurnMode::Plan if row["mode"] == "plan" => false,
            RestrictedTurnMode::ChatNoShell
                if row["mode"] == "chat" && row["runOptions"]["approval"] == "ask" =>
            {
                true
            }
            _ => return Err(Unsupported),
        };
        let original = reviewed.rows.get(position).ok_or(Stale)?;
        let revision = row
            .get("revision")
            .map_or(Some(0), Value::as_u64)
            .ok_or(Unsupported)?;
        if row["id"] != original.id
            || revision != original.revision
            || row["text"] != original.text
            || row["mode"] != original.mode
        {
            return Err(Stale);
        }
        if t["queuePaused"] != true
            || t["queueHold"] != true
            || row.get("delivery").is_some_and(|d| d != "ready")
            || !row.as_object().is_some_and(|o| {
                o.keys().all(|k| {
                    matches!(
                        k.as_str(),
                        "id" | "revision"
                            | "text"
                            | "mode"
                            | "files"
                            | "images"
                            | "annotations"
                            | "runOptions"
                            | "at"
                            | "updatedAt"
                            | "delivery"
                            | "requiredChecks"
                    )
                })
            })
            || ["files", "images", "annotations", "requiredChecks"]
                .iter()
                .any(|k| {
                    row.get(*k)
                        .is_some_and(|v| v.as_array().is_none_or(|a| !a.is_empty()))
                })
            || !row["runOptions"].is_object()
        {
            return Err(Unsupported);
        }
        let marker = Self {
            resumed: false,
            chat_no_shell,
            single_chat,
            id: original.id.clone(),
            position,
            revision,
            head: head_fingerprint(row)?,
            tail: remainder(items, position),
        };
        Ok((
            marker,
            json!({"text":row["text"],"mode":row["mode"]}),
            row["runOptions"].clone(),
        ))
    }
    pub(super) fn sending(&self, t: &mut Value) -> Result<()> {
        let head = self.selected_mut(t)?;
        if head.get("delivery").is_some_and(|v| v != "ready") {
            return Err(Stale);
        }
        head["delivery"] = json!("sending");
        // The next prompt is never released as a side effect of consenting
        // to one Chat, even between input acceptance and final settlement.
        if self.resumed && !self.chat_no_shell {
            t["queuePaused"] = json!(false);
            t["queueHold"] = json!(false);
        }
        Ok(())
    }
    fn selected_mut<'a>(&self, t: &'a mut Value) -> Result<&'a mut Value> {
        if self.single_chat && (!self.chat_no_shell || self.resumed
            || t["queuePaused"] != true || t["queueHold"] != true) {
            return Err(Stale);
        }
        if self.position != 0 && (self.resumed || self.chat_no_shell && !self.single_chat
            || t["queuePaused"] != true || t["queueHold"] != true)
        { return Err(Stale); }
        let q = t["promptQueue"]
            .as_array_mut()
            .filter(|q| !q.is_empty() && q.len() <= 5)
            .ok_or(Stale)?;
        let row = q.get(self.position).ok_or(Stale)?;
        if row["id"] != self.id
            || (self.chat_no_shell
                && (!self.resumed && !self.single_chat
                    || row["mode"] != "chat"
                    || row["runOptions"]["approval"] != "ask"))
            || (!self.chat_no_shell && row["mode"] != "plan")
            || row.get("revision").map_or(Some(0), Value::as_u64) != Some(self.revision)
            || head_fingerprint(row)? != self.head
            || remainder(q, self.position) != self.tail
        {
            return Err(Stale);
        }
        Ok(&mut q[self.position])
    }
    pub(super) fn apply(t: &mut Value, receipt: &Value, outcome: &str) -> Result<bool> {
        let Some(raw) = receipt.get("nativeQueuedPlan") else {
            return Ok(false);
        };
        let marker: Self = serde_json::from_value(raw.clone()).map_err(|_| Unsupported)?;
        if marker.single_chat && (!marker.chat_no_shell || marker.resumed
            || t["queuePaused"] != true || t["queueHold"] != true) {
            return Err(Stale);
        }
        if marker.position != 0 && (marker.position >= 5 || marker.resumed || marker.chat_no_shell && !marker.single_chat
            || t["queueHold"] != true || t["promptQueue"].as_array().is_none_or(|q| q.len() < marker.position))
        {
            return Err(Stale);
        }
        if marker.chat_no_shell && (!marker.resumed && !marker.single_chat || t["queuePaused"] != true) {
            return Err(Stale);
        }
        if !marker.resumed && t["queuePaused"] != true {
            return Err(Stale);
        }
        if marker.resumed
            && t["queuePaused"] != t["queueHold"]
            && !(t["queuePaused"] == true && t["promptQueue"].as_array().is_some_and(Vec::is_empty))
        {
            return Err(Stale);
        }
        if !marker.resumed || outcome != "accepted" {
            t["queuePaused"] = json!(true);
            t["queueHold"] = json!(true);
        }
        let removed = fingerprint(&t["promptQueue"]) == marker.tail;
        if removed {
            if receipt["acceptance"] != "accepted" || outcome != "accepted" {
                return Err(Stale);
            }
            return Ok(true);
        }
        let prompt = t["messages"]
            .as_array()
            .and_then(|msgs| {
                msgs.iter()
                    .find(|m| m["id"] == receipt["id"] && m["role"] == "user")
            })
            .and_then(|m| m["text"].as_str())
            .ok_or(Stale)?
            .to_owned();
        let head = marker.selected_mut(t)?;
        if head["delivery"] != "sending" || head["text"] != prompt {
            return Err(Stale);
        }
        match outcome {
            "accepted" => {
                t["promptQueue"].as_array_mut().ok_or(Stale)?.remove(marker.position);
            }
            "rejected" => {
                head["delivery"] = json!("ready");
                t["queueError"] = json!("Request was not accepted. Review and send it when ready.");
            }
            "unknown" => {
                head["delivery"] = json!("unknown");
                t["queueError"] =
                    json!("Request outcome is unknown. Check the session before sending again.");
            }
            _ => return Err(Unsupported),
        }
        Ok(true)
    }
}

#[cfg(test)]
#[test]
fn explicitly_reviewed_selected_plan_rejects_reordered_or_released_queue_and_false_resume() {
    let mut task = json!({
        "queuePaused":true,"queueHold":true,
        "promptQueue":[{"id":"first"},{"id":"middle","mode":"plan","text":"Plan","revision":2,
                         "runOptions":{"approval":"ask"}},{"id":"last"}],
        "messages":[{"id":"request","role":"user","text":"Plan"}]
    });
    let items = task["promptQueue"].as_array().unwrap();
    let marker = QueuedPlan {
        id: "middle".into(), position: 1, revision: 2, resumed: false, chat_no_shell: false, single_chat: false,
        head: head_fingerprint(&items[1]).unwrap(), tail: remainder(items, 1),
    };
    marker.sending(&mut task).unwrap();
    let receipt = json!({"id":"request","nativeQueuedPlan":marker,"acceptance":"accepted"});
    let mut changed = task.clone();
    changed["promptQueue"].as_array_mut().unwrap().swap(0, 2);
    assert!(QueuedPlan::apply(&mut changed, &receipt, "accepted").is_err());
    for key in ["queueHold", "queuePaused"] {
        let mut released = task.clone();
        released[key] = json!(false);
        assert!(QueuedPlan::apply(&mut released, &receipt, "accepted").is_err());
    }
    for key in ["resumed", "chatNoShell", "singleChat"] {
        let mut invalid = receipt.clone();
        invalid["nativeQueuedPlan"][key] = json!(true);
        assert!(QueuedPlan::apply(&mut task.clone(), &invalid, "accepted").is_err());
    }
    assert!(QueuedPlan::apply(&mut task, &receipt, "accepted").unwrap());
    assert!(QueuedPlan::apply(&mut task, &receipt, "accepted").unwrap());
    assert_eq!(task["promptQueue"], json!([{"id":"first"},{"id":"last"}]));
    assert!(QueuedPlan::apply(&mut task, &receipt, "unknown").is_err());
}

#[cfg(test)]
#[test]
fn selected_single_chat_rejects_forged_resume_marker_and_released_queue() {
    let mut task = json!({
        "queuePaused":true,"queueHold":true,
        "promptQueue":[{"id":"first"},{"id":"middle","mode":"chat","text":"Chat","revision":2,
                         "runOptions":{"approval":"ask"}},{"id":"last"}],
        "messages":[{"id":"request","role":"user","text":"Chat"}]
    });
    let items = task["promptQueue"].as_array().unwrap();
    let marker = QueuedPlan {
        id: "middle".into(), position: 1, revision: 2, resumed: false, chat_no_shell: true, single_chat: true,
        head: head_fingerprint(&items[1]).unwrap(), tail: remainder(items, 1),
    };
    marker.sending(&mut task).unwrap();
    let receipt = json!({"id":"request","nativeQueuedPlan":marker,"acceptance":"accepted"});
    for (key, value) in [("resumed",true),("chatNoShell",false),("singleChat",false)] {
        let mut forged = receipt.clone();
        forged["nativeQueuedPlan"][key] = json!(value);
        assert!(QueuedPlan::apply(&mut task.clone(), &forged, "accepted").is_err());
    }
    for key in ["queueHold", "queuePaused"] {
        let mut released = task.clone();
        released[key] = json!(false);
        assert!(QueuedPlan::apply(&mut released, &receipt, "accepted").is_err());
    }
    let mut changed = task.clone();
    changed["promptQueue"].as_array_mut().unwrap().swap(0, 2);
    assert!(QueuedPlan::apply(&mut changed, &receipt, "accepted").is_err());
    assert!(QueuedPlan::apply(&mut task, &receipt, "accepted").unwrap());
    assert!(QueuedPlan::apply(&mut task, &receipt, "accepted").unwrap());
    assert_eq!(task["promptQueue"], json!([{"id":"first"},{"id":"last"}]));
    assert_eq!(task["queuePaused"], true);
    assert_eq!(task["queueHold"], true);
    assert!(QueuedPlan::apply(&mut task, &receipt, "unknown").is_err());
}
