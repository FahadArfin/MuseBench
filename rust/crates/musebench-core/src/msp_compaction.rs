//! Manual compaction is linked to the first new manual item on this turn.
//! The pinned wire protocol deliberately has no command ID on item events.
use super::*;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct CompactionView {
    pub terminal_turn: Option<String>,
    pub eligible: bool,
    pub receipt: Option<Value>,
    pub history: Vec<Value>,
}

#[derive(Default)]
pub(super) struct Tracker {
    pub(super) terminal: Option<String>,
    pub(super) children_outstanding: bool,
    observed: BTreeMap<String, (String, u64)>,
    excluded: BTreeSet<String>,
    cursors: BTreeMap<String, [u8; 32]>,
    candidate: Option<Value>,
    history: Vec<Value>,
    receipt: Option<Value>,
    deadline: Option<Instant>,
}
fn id(v: &Value) -> Option<&str> {
    v.as_str().filter(|s| {
        !s.is_empty() && s.encode_utf16().count() <= 200 && !s.chars().any(char::is_control)
    })
}
fn pending(row: &Value) -> bool {
    matches!(
        row["status"].as_str(),
        Some("accepted" | "submitting" | "unknown")
    )
}
impl Tracker {
    pub(super) fn restore(
        &mut self,
        session: &str,
        restored: &crate::msp_restore::RestoredSession,
    ) -> Result<(), Error> {
        for item in &restored.compactions {
            self.observe(session, item, "restored")?;
        }
        Ok(())
    }
    pub(super) fn cursor(&mut self, frame: &Value) -> Result<bool, Error> {
        use sha2::{Digest, Sha256};
        let key = frame["params"]["viewCursor"]
            .as_str()
            .filter(|s| !s.is_empty() && s.len() <= 4096)
            .ok_or(Error::Protocol)?;
        let digest: [u8; 32] =
            Sha256::digest(serde_json::to_vec(frame).map_err(|_| Error::Protocol)?).into();
        match self.cursors.get(key) {
            Some(old) if old == &digest => Ok(false),
            Some(_) => Err(Error::Protocol),
            None if self.cursors.len() >= 2000 => Err(Error::Capacity),
            None => {
                self.cursors.insert(key.into(), digest);
                Ok(true)
            }
        }
    }
    pub(super) fn observe(
        &mut self,
        session: &str,
        item: &Value,
        source: &str,
    ) -> Result<(), Error> {
        let key = id(&item["itemId"]).ok_or(Error::Protocol)?;
        let turn = id(&item["turnId"]).ok_or(Error::Protocol)?;
        let rev = item["revision"]
            .as_u64()
            .filter(|n| (1..=9_007_199_254_740_991).contains(n))
            .ok_or(Error::Protocol)?;
        if let Some((old_turn, old_rev)) = self.observed.get(key) {
            if old_turn != turn {
                return Err(Error::Protocol);
            }
            if rev <= *old_rev {
                return Ok(());
            }
        } else if self.observed.len() >= 200 {
            return Err(Error::Capacity);
        }
        self.observed.insert(key.into(), (turn.into(), rev));
        let status = match (item["status"].as_str(), item["outcome"].as_str()) {
            (Some("inProgress"), _) => "in-progress",
            (Some("completed"), Some(v @ ("compacted" | "noop" | "failed" | "cancelled"))) => v,
            (Some("failed"), Some("failed")) => "failed",
            (Some("cancelled"), Some("cancelled")) => "cancelled",
            _ => "unknown",
        };
        let trigger = match item["trigger"].as_str() {
            Some(v @ ("manual" | "auto")) => v,
            _ => "unknown",
        };
        let mut row = json!({"sessionId":session,"itemId":key,"turnId":turn,"revision":rev,"trigger":trigger,"status":status,"source":source});
        for field in ["tokensBefore", "tokensAfter"] {
            if item[field]
                .as_u64()
                .is_some_and(|v| v <= 9_007_199_254_740_991)
            {
                row[field] = item[field].clone();
            }
        }
        if item["summarizedThrough"]
            .as_str()
            .is_some_and(|v| v.encode_utf16().count() <= 4096)
        {
            row["summarizedThrough"] = item["summarizedThrough"].clone();
        }
        if let Some(reason) = item["reason"].as_str() {
            row["reason"] = json!(reason
                .chars()
                .take(1000)
                .map(|c| if c.is_control() { ' ' } else { c })
                .collect::<String>());
        }
        if let Some(old) = self.history.iter_mut().find(|v| v["itemId"] == key) {
            *old = row.clone();
        } else {
            if self.history.len() == 30 {
                self.history.remove(0);
            }
            self.history.push(row.clone());
        }
        if self
            .receipt
            .as_ref()
            .is_some_and(|r| r["turnId"] == turn && pending(r))
            && trigger == "manual"
            && !self.excluded.contains(key)
            && self.candidate.as_ref().is_none_or(|c| c["itemId"] == key)
        {
            self.candidate = Some(row);
            self.settle();
        }
        Ok(())
    }
    fn settle(&mut self) {
        let Some(r) = self
            .receipt
            .as_mut()
            .filter(|r| r["admission"] == "accepted")
        else {
            return;
        };
        let Some(i) = &self.candidate else { return };
        for k in [
            "itemId",
            "revision",
            "tokensBefore",
            "tokensAfter",
            "summarizedThrough",
            "reason",
        ] {
            if let Some(v) = i.get(k) {
                r[k] = v.clone();
            }
        }
        if i["status"] != "in-progress" {
            r["status"] = i["status"].clone();
            self.deadline = None;
        }
    }
    pub(super) fn acknowledge(&mut self, command: &str, v: &Value) {
        let Some(row) = self.receipt.as_mut() else {
            return;
        };
        let ack = &v["result"];
        if ack["commandId"] == command
            && (ack["status"] == "accepted"
                || (ack["status"] == "noop" && ack["reason"] == "no_compactable_history"))
        {
            row["admission"] = ack["status"].clone();
            row["status"] = ack["status"].clone();
            if ack["status"] == "noop" {
                row["reason"] = ack["reason"].clone();
                self.deadline = None;
            }
            self.settle();
        } else if v["error"]["code"] == -32030
            && v["error"]["message"].is_string()
            && v["error"]["data"]["kind"].is_string()
        {
            row["status"] = json!("rejected");
            self.deadline = None;
        } else {
            row["status"] = json!("unknown");
            self.deadline = None;
        }
    }
}

impl Handshake {
    pub fn observe_owned_terminal(
        &mut self,
        live: &crate::msp_pending::PendingState,
        frame: &Value,
    ) -> Result<(), Error> {
        let p = &frame["params"];
        let opening = self
            .opening
            .as_ref()
            .filter(|o| self.opened_verified && o.undisturbed())
            .ok_or(Error::State)?;
        if live.session_id() != opening.identity()?.0
            || p["sessionId"] != live.session_id()
            || live.active_turn().is_none()
            || live.active_turn() != id(&p["turnId"])
            || live.active_turn() != self.primary_turn.as_deref().or_else(||opening.restored_active_turn())
            || !matches!(
                p["terminal"].as_str(),
                Some("completed" | "failed" | "cancelled")
            )
        {
            return Err(Error::State);
        }
        self.compaction.cursor(frame)?;
        self.compaction.children_outstanding =
            self.children.busy_for_compaction() || live.has_pending();
        self.compaction.terminal = live.active_turn().map(str::to_owned);
        Ok(())
    }
    pub fn terminal_has_outstanding_work(&self) -> bool {
        self.compaction.children_outstanding
    }
    pub fn compaction_pending(&self) -> bool {
        self.compaction.receipt.as_ref().is_some_and(pending)
    }
    pub fn compaction_view(&mut self) -> CompactionView {
        let t = &mut self.compaction;
        if t.deadline.is_some_and(|d| Instant::now() >= d) {
            if let Some(r) = t.receipt.as_mut().filter(|r| pending(r)) {
                r["status"] = json!("unknown");
                r["reason"] = json!("Compaction completion was not observed.");
            }
            t.deadline = None;
        }
        let eligible = self.opened_verified
            && self.opening.as_ref().is_some_and(Opening::undisturbed)
            && t.terminal.is_some()
            && !t.children_outstanding
            && !self.queue.pending()
            && !self.children.busy_for_compaction()
            && t.observed.len() < 200
            && t.receipt.as_ref().is_none_or(|r| !pending(r));
        CompactionView {
            terminal_turn: t.terminal.clone(),
            eligible,
            receipt: t.receipt.clone(),
            history: t.history.clone(),
        }
    }
    pub fn compact_verified_turn(
        &mut self,
        live: &crate::msp_pending::PendingState,
        session: &str,
        turn: &str,
        command: &str,
    ) -> Result<Vec<u8>, Error> {
        let view = self.compaction_view();
        if !view.eligible
            || view.terminal_turn.as_deref() != Some(turn)
            || live.session_id() != session
            || live.active_turn().is_some()
            || live.has_pending()
            || self.opening.as_ref().ok_or(Error::State)?.identity()?.0 != session
        {
            return Err(Error::State);
        }
        self.children.remember_command(command)?;
        let frame = self.request(
            "session/compact",
            json!({"sessionId":session,"turnId":turn,"commandId":command}),
            ReadKind::Compact(command.into()),
        )?;
        let t = &mut self.compaction;
        t.candidate = None;
        t.excluded = t.observed.keys().cloned().collect();
        t.receipt = Some(
            json!({"sessionId":session,"turnId":turn,"commandId":command,"status":"submitting"}),
        );
        t.deadline = Some(Instant::now() + Duration::from_secs(120));
        Ok(frame)
    }
}
