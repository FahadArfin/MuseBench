//! Bounded, display-safe projection of an SDK subagent roster.
//! Roster entries are informational and grant no child-control authority.
use crate::msp_handshake::Error;
use crate::msp_handshake::ChildReadTarget;
use serde_json::Value;
use std::collections::BTreeSet;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Roster {
    pub rows: Vec<RosterRow>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RosterRow {
    pub depth: u32,
    pub status: String,
    pub result_ready: bool,
    pub duration_ms: Option<u64>,
    pub workflow: bool,
    pub has_session: bool,
    /// An observed parent item, not authority to inspect or control a child.
    pub inspection: Option<RosterInspectionTarget>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct RosterInspectionTarget {
    pub item_id: String,
    pub revision: u64,
}

impl std::fmt::Debug for RosterInspectionTarget {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RosterInspectionTarget").field("item_id", &"[redacted]")
            .field("revision", &self.revision).finish()
    }
}

fn bounded_text(value: &Value, max: usize, identifier: bool) -> Result<&str, Error> {
    let text = value.as_str().ok_or(Error::Protocol)?;
    if text.encode_utf16().count() > max
        || text.contains('\0')
        || identifier && (text.is_empty() || text.chars().any(char::is_control))
    {
        return Err(Error::Protocol);
    }
    Ok(text)
}

fn optional_text<'a>(
    row: &'a Value,
    key: &str,
    max: usize,
    identifier: bool,
) -> Result<Option<&'a str>, Error> {
    match row.get(key) {
        None => Ok(None),
        Some(value) => bounded_text(value, max, identifier).map(Some),
    }
}

fn status(raw: &str) -> &'static str {
    match raw {
        "accepted" => "accepted",
        "starting" => "starting",
        "running" => "running",
        "resultReady" => "resultReady",
        "closing" => "closing",
        "closed" => "closed",
        "recoveryPending" => "recoveryPending",
        "manualReconciliation" => "manualReconciliation",
        _ => "unknown",
    }
}

impl Roster {
    #[cfg(test)]
    pub(crate) fn read(value: &Value) -> Result<Self, Error> {
        Self::read_with_observed(value, "", &[])
    }

    pub(crate) fn read_with_observed<'a>(value: &Value, parent: &str, observed: impl IntoIterator<Item = &'a ChildReadTarget> + Clone) -> Result<Self, Error> {
        if !value.is_object() {
            return Err(Error::Protocol);
        }
        let entries = value["subagents"]
            .as_array()
            .filter(|rows| rows.len() <= 256)
            .ok_or(Error::Protocol)?;
        let mut seen = BTreeSet::new();
        let mut rows = Vec::with_capacity(entries.len());
        for entry in entries {
            if !entry.is_object() {
                return Err(Error::Protocol);
            }
            let id = bounded_text(&entry["subagentId"], 200, true)?;
            if !seen.insert(id) {
                return Err(Error::Protocol);
            }
            bounded_text(&entry["agentPath"], 2000, true)?;
            let raw_status = bounded_text(&entry["controlStatus"], 80, true)?;
            let depth = entry["depth"]
                .as_u64()
                .filter(|d| *d <= 64)
                .ok_or(Error::Protocol)? as u32;
            let result_ready = entry["resultReady"].as_bool().ok_or(Error::Protocol)?;
            let duration_ms = match entry.get("durationMs") {
                None => None,
                Some(value) => Some(
                    value
                        .as_u64()
                        .filter(|v| *v <= 9_007_199_254_740_991)
                        .ok_or(Error::Protocol)?,
                ),
            };
            let child_session = optional_text(entry, "childSessionId", 200, true)?;
            let has_session = child_session.is_some();
            // A conflict on either identifier is ambiguous even when one pair matches.
            // Also reject a child session appearing on more than one roster row.
            let inspection = child_session.and_then(|session| {
                if parent.is_empty() || entries.iter().filter(|row|
                    row.get("childSessionId").and_then(Value::as_str) == Some(session)).count() != 1 {
                    return None;
                }
                let mut related = observed.clone().into_iter().filter(|target|
                    target.parent_session == parent && target.role == "subagent"
                    && (target.subagent.as_deref() == Some(id)
                        || target.child_session.as_deref() == Some(session)));
                let target = related.next()?;
                if related.next().is_some() || target.subagent.as_deref() != Some(id)
                    || target.child_session.as_deref() != Some(session) { return None; }
                Some(RosterInspectionTarget { item_id: target.item_id.clone(), revision: target.revision })
            });
            let workflow = optional_text(entry, "workflowRunId", 200, true)?.is_some();
            for key in [
                "definitionName",
                "name",
                "objective",
                "parentPath",
                "parentSubagentId",
                "role",
                "terminalReason",
            ] {
                optional_text(entry, key, 16_000, false)?;
            }
            rows.push(RosterRow {
                depth,
                status: status(raw_status).into(),
                result_ready,
                duration_ms,
                workflow,
                has_session,
                inspection,
            });
        }
        Ok(Self { rows })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn entry() -> Value {
        json!({"agentPath":"private/path","subagentId":"private-id","controlStatus":"running","depth":1,"resultReady":false,"childSessionId":"private-session","workflowRunId":"private-workflow","objective":"private objective","durationMs":123})
    }

    #[test]
    fn roster_projects_only_bounded_facts() {
        let mut unknown = entry();
        unknown["subagentId"] = json!("another");
        unknown["controlStatus"] = json!("private new state");
        let roster = Roster::read(&json!({"subagents":[entry(),unknown]})).unwrap();
        assert_eq!(
            roster.rows[0],
            RosterRow {
                depth: 1,
                status: "running".into(),
                result_ready: false,
                duration_ms: Some(123),
                workflow: true,
                has_session: true,
                inspection: None
            }
        );
        assert_eq!(roster.rows[1].status, "unknown");
        let display = format!("{roster:?}");
        assert!(!display.contains("private") && !display.contains("another"));
    }

    #[test]
    fn roster_rejects_ambiguous_or_malformed_entries() {
        assert!(Roster::read(&json!({"subagents":[entry(),entry()]})).is_err());
        assert!(Roster::read(&json!({"subagents":vec![entry();257]})).is_err());
        for (key, value) in [
            ("depth", json!(-1)),
            ("depth", json!(65)),
            ("resultReady", json!("yes")),
            ("agentPath", json!("")),
            ("subagentId", json!("a\u{0}b")),
            ("childSessionId", Value::Null),
            ("durationMs", json!(1.5)),
            ("workflowRunId", json!("")),
        ] {
            let mut row = entry();
            row[key] = value;
            assert!(Roster::read(&json!({"subagents":[row]})).is_err(), "{key}");
        }
        assert!(Roster::read(&json!({"subagents":{}})).is_err());
    }
}
