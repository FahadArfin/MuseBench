//! Original idle-session fork provenance, transcript/cut comparison and independent release.
use crate::msp_handshake::{Error, SessionAccess};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashSet;

const MAX_ITEMS: usize = 4096;
fn id(v: &Value) -> Result<&str, Error> {
    v.as_str()
        .filter(|s| {
            !s.is_empty() && s.encode_utf16().count() <= 200 && !s.chars().any(char::is_control)
        })
        .ok_or(Error::Protocol)
}
fn items(v: &Value) -> Result<&[Value], Error> {
    let h = &v["history"];
    let rows = match h["mode"].as_str() {
        Some("inline") => h["items"].as_array(),
        Some("snapshot" | "anchoredSnapshot")
            if h["snapshot"]["schemaVersion"] == 1
                && h["snapshot"]["viewCursor"] == v["viewCursor"] =>
        {
            h["snapshot"]["state"]["items"].as_array()
        }
        _ => None,
    }
    .ok_or(Error::Protocol)?;
    let bytes = serde_json::to_string(rows).map_err(|_| Error::Protocol)?;
    if rows.len() > MAX_ITEMS || bytes.encode_utf16().count() > 4 * 1024 * 1024 {
        return Err(Error::Capacity);
    }
    Ok(rows)
}
fn idle(v: &Value, rows: &[Value]) -> bool {
    let s = &v["session"];
    let empty_if_present = |v: &Value| v.is_null() || v.as_array().is_some_and(Vec::is_empty);
    s["status"] == "idle"
        && s.get("activeTurnId") == Some(&Value::Null)
        && v["pendingRequests"].as_array().is_some_and(Vec::is_empty)
        && empty_if_present(&v["queuedInputs"])
        && empty_if_present(&v["history"]["snapshot"]["state"]["queuedTurns"])
        && !rows.iter().any(|i| {
            matches!(i["kind"].as_str(), Some("workflow" | "subagent"))
                && !matches!(
                    i["status"].as_str(),
                    Some("completed" | "failed" | "cancelled" | "closed")
                )
        })
}
fn digest(v: &Value) -> Result<[u8; 32], Error> {
    Ok(Sha256::digest(serde_json::to_vec(v).map_err(|_| Error::Protocol)?).into())
}
fn fold_item(hash: &mut Sha256, i: &Value) -> Result<(), Error> {
    if !matches!(i["kind"].as_str(), Some("userMessage" | "agentMessage")) {
        return Ok(());
    }
    let mut row = json!({"kind":i["kind"]});
    if let Some(turn) = i.get("turnId") {
        row["turnId"] = turn.clone();
    }
    row["text"] = match &i["text"] {
        Value::Null => Value::from(""),
        Value::String(_) => i["text"].clone(),
        _ => return Err(Error::Protocol),
    };
    if let Some(status) = i.get("status") {
        row["status"] = status.clone();
    }
    let bytes = serde_json::to_vec(&row).map_err(|_| Error::Protocol)?;
    hash.update((bytes.len() as u64).to_be_bytes());
    hash.update(bytes);
    Ok(())
}
fn transcript(items: &[Value]) -> Result<[u8; 32], Error> {
    let mut hash = Sha256::new();
    for item in items {
        fold_item(&mut hash, item)?;
    }
    Ok(hash.finalize().into())
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ForkSource {
    parent: String,
    workspace: String,
    model: String,
    policy: [u8; 32],
    history: [u8; 32],
    cursor: String,
    completed: Vec<String>,
    cut_transcripts: Vec<[u8; 32]>,
    full_transcript: [u8; 32],
}
impl ForkSource {
    pub fn read(value: &Value, parent: &str, workspace: &str) -> Result<Self, Error> {
        let s = &value["session"];
        let rows = items(value)?;
        if s["sessionId"] != parent
            || s["workspaceRoot"] != workspace
            || s["providerId"] != "meta"
            || !SessionAccess::read(value, parent, workspace)?.matches_restricted_policy
            || !idle(value, rows)
        {
            return Err(Error::State);
        }
        let model = id(&s["modelId"])?;
        let cursor = value["viewCursor"]
            .as_str()
            .filter(|s| s.len() <= 32768)
            .ok_or(Error::Protocol)?;
        let mut completed = Vec::new();
        let mut seen = HashSet::new();
        for item in rows {
            if item["kind"] == "agentMessage" && item["status"] == "completed" {
                let turn = id(&item["turnId"])?;
                if seen.insert(turn) {
                    completed.push(turn.to_owned());
                }
            }
        }
        let mut last = std::collections::HashMap::new();
        for (i, row) in rows.iter().enumerate() {
            if let Some(turn) = row["turnId"].as_str() {
                if seen.contains(turn) {
                    last.insert(turn, i);
                }
            }
        }
        // Snapshot incremental transcript hashes once at each last native item
        // belonging to a completed turn, in the same order as the served view.
        let mut at = std::collections::HashMap::new();
        for (n, turn) in completed.iter().enumerate() {
            at.insert(last[turn.as_str()], n);
        }
        let mut cut_transcripts = vec![[0; 32]; completed.len()];
        let mut hash = Sha256::new();
        for (n, item) in rows.iter().enumerate() {
            fold_item(&mut hash, item)?;
            if let Some(index) = at.get(&n) {
                cut_transcripts[*index] = hash.clone().finalize().into();
            }
        }
        Ok(Self {
            parent: parent.into(),
            workspace: workspace.into(),
            model: model.into(),
            policy: digest(&s["permissionState"])?,
            history: Sha256::digest(serde_json::to_vec(rows).map_err(|_| Error::Protocol)?).into(),
            cursor: cursor.into(),
            completed,
            cut_transcripts,
            full_transcript: hash.finalize().into(),
        })
    }
    pub fn session(&self) -> &str {
        &self.parent
    }
    pub fn completed_turns(&self) -> &[String] {
        &self.completed
    }
    pub fn supports_cut(&self, last: Option<&str>) -> bool {
        last.is_none_or(|t| self.completed.iter().any(|s| s == t))
    }
    pub fn verify_child(
        &self,
        result: &Value,
        command: &str,
        last: Option<&str>,
    ) -> Result<ForkChild, Error> {
        let s = &result["session"];
        let child = id(&s["sessionId"])?;
        let origin = &s["forkedFrom"];
        if child == self.parent
            || s["workspaceRoot"] != self.workspace
            || s["providerId"] != "meta"
            || s["modelId"] != self.model
            || !SessionAccess::read(result, child, &self.workspace)?.matches_restricted_policy
            || digest(&s["permissionState"])? != self.policy
            || origin["sessionId"] != self.parent
            || origin["commandId"] != command
            || origin["cutExplicit"] != last.is_some()
        {
            return Err(Error::Protocol);
        }
        let cut = id(&origin["cutCursor"])?;
        let rows = items(result)?;
        if !idle(result, rows) {
            return Err(Error::State);
        }
        let expected = if let Some(t) = last {
            self.cut_transcripts[self
                .completed
                .iter()
                .position(|s| s == t)
                .ok_or(Error::State)?]
        } else {
            self.full_transcript
        };
        if transcript(rows)? != expected {
            return Err(Error::Protocol);
        }
        Ok(ForkChild {
            session: child.into(),
            cut_cursor: cut.into(),
        })
    }
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ForkChild {
    session: String,
    cut_cursor: String,
}
impl ForkChild {
    pub fn session(&self) -> &str {
        &self.session
    }
    pub fn cut_cursor(&self) -> &str {
        &self.cut_cursor
    }
}

pub fn rejected(error: &crate::msp_handshake::QueryError) -> bool {
    matches!(error.code, -32023 | -32030)
        || matches!(
            error.kind.as_str(),
            "invalidParams"
                | "sessionNotFound"
                | "sessionInUse"
                | "forkBoundaryInvalid"
                | "commandRejected"
                | "experimentalRequired"
                | "capabilityRequired"
        )
}

#[derive(Debug)]
pub enum ForkReply {
    Source(ForkSource),
    Created {
        reported_child: Option<String>,
        verified: Option<ForkChild>,
    },
    ChildRead(bool),
    LeaveAck(bool),
}
pub(crate) enum ForkQuery {
    Source {
        session: String,
        workspace: String,
    },
    Create {
        source: ForkSource,
        cut: Option<String>,
        command: String,
    },
    Verify {
        source: ForkSource,
        cut: Option<String>,
        command: String,
        child: ForkChild,
    },
    Leave {
        command: String,
    },
}
impl ForkQuery {
    pub(crate) fn read(self, r: &Value) -> Result<ForkReply, Error> {
        Ok(match self {
            Self::Source { session, workspace } => {
                ForkReply::Source(ForkSource::read(r, &session, &workspace)?)
            }
            Self::Create {
                source,
                cut,
                command,
            } => ForkReply::Created {
                reported_child: id(&r["session"]["sessionId"]).ok().map(str::to_owned),
                verified: source.verify_child(r, &command, cut.as_deref()).ok(),
            },
            Self::Verify {
                source,
                cut,
                command,
                child,
            } => ForkReply::ChildRead(
                source.verify_child(r, &command, cut.as_deref()).as_ref() == Ok(&child),
            ),
            Self::Leave { command } => {
                ForkReply::LeaveAck(r["commandId"] == command && r["status"] == "accepted")
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_an_idle_child_with_the_exact_reviewed_cut_and_permissions_matches() {
        let cfg = json!({"profileId":":ask-me","reviewerAuthority":"human","reviewerAttached":true,
            "axes":{"filesystem":"sandboxed","network":"restricted","approval":"onRequest","reviewer":"human"}});
        let session = json!({"sessionId":"parent","workspaceRoot":"C:/test","status":"idle","activeTurnId":null,"providerId":"meta","modelId":"m","permissionState":cfg,"approvalMode":{"mode":"onRequest"}});
        let messages = json!([{"kind":"userMessage","turnId":"first","text":"One","status":"completed"},
            {"kind":"agentMessage","turnId":"first","text":"Reply 🟣","status":"completed"},
            {"kind":"userMessage","turnId":"second","text":"Two","status":"completed"}]);
        let value = json!({"session":session,"history":{"mode":"inline","items":messages},"viewCursor":"v","pendingRequests":[]});
        let source = ForkSource::read(&value, "parent", "C:/test").unwrap();
        assert_eq!(source.completed_turns(), ["first"]);
        assert!(!source.supports_cut(Some("second")));
        let command = "019acc17-57c3-730f-a838-84c9ee44b1da";
        let mut child = value.clone();
        child["session"]["sessionId"] = json!("child");
        child["session"]["forkedFrom"] =
            json!({"sessionId":"parent","commandId":command,"cutCursor":"cut","cutExplicit":true});
        child["history"]["items"].as_array_mut().unwrap().pop();
        assert_eq!(
            source
                .verify_child(&child, command, Some("first"))
                .unwrap()
                .cut_cursor(),
            "cut"
        );
        child["session"]["permissionState"]["reviewerAttached"] = json!(false);
        assert!(source.verify_child(&child, command, Some("first")).is_err());
        child["session"]["permissionState"] = cfg;
        child["history"]["items"][1]["text"] = json!("Different");
        assert!(source.verify_child(&child, command, Some("first")).is_err());
    }
}
