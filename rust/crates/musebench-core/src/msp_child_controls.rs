//! Human-initiated controls for an existing item observed on its live parent.
use super::{ChildReadTarget, InteractiveChildAction as A};
use crate::msp_handshake::Error;
use serde_json::{json, Value};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkflowChildReview {
    pub child_id: String,
    pub attempt: u64,
    pub status: String,
    pub terminal: Option<String>,
    pub label: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChildControlInput {
    Action(A),
    Message {
        action: A,
        body: String,
    },
    WorkflowAttempt {
        action: A,
        child_id: String,
        attempt: u64,
    },
}
impl ChildControlInput {
    pub fn action(&self) -> A {
        match self {
            Self::Action(a)
            | Self::Message { action: a, .. }
            | Self::WorkflowAttempt { action: a, .. } => *a,
        }
    }
    pub fn requires_owned_turn(&self) -> bool {
        matches!(self.action(), A::FollowupTask | A::Reopen | A::Retry)
    }
    pub fn body(&self) -> Option<&str> {
        if let Self::Message { body, .. } = self {
            Some(body)
        } else {
            None
        }
    }
    pub fn workflow_attempt(&self) -> Option<(&str, u64)> {
        if let Self::WorkflowAttempt {
            child_id, attempt, ..
        } = self
        {
            Some((child_id, *attempt))
        } else {
            None
        }
    }
    pub fn normalized(&self) -> Result<Self, Error> {
        match self {
            Self::Action(A::ReadResult | A::Interrupt | A::Stop | A::Close | A::Reopen) => {
                Ok(self.clone())
            }
            Self::Message {
                action: A::SendMessage | A::FollowupTask,
                body,
            } => {
                let trimmed = crate::msp_handshake::source_trim(body);
                if body.encode_utf16().count() > 8000 || trimmed.is_empty() {
                    return Err(Error::Protocol);
                }
                Ok(Self::Message {
                    action: self.action(),
                    body: trimmed.into(),
                })
            }
            Self::WorkflowAttempt {
                action: A::Retry | A::Skip,
                child_id,
                attempt,
            } if !child_id.is_empty()
                && child_id.encode_utf16().count() <= 200
                && !child_id.chars().any(char::is_control)
                && (1..=9_007_199_254_740_991).contains(attempt) =>
            {
                Ok(self.clone())
            }
            _ => Err(Error::Protocol),
        }
    }
}
impl ChildReadTarget {
    /// Explain why a workflow attempt cannot be controlled without expanding
    /// the set of operations admitted by the live parent.
    pub fn workflow_control_block_reason(&self, input: &ChildControlInput) -> Option<&'static str> {
        if input.normalized().is_err() { return Some("The requested action or child attempt is invalid."); }
        let ChildControlInput::WorkflowAttempt { action, child_id, attempt } = input else {
            return Some("This action is not a workflow attempt control.");
        };
        if self.role != "workflow" { return Some("The selected item is not a workflow."); }
        if self.status != "inProgress" { return Some("The workflow is no longer in progress."); }
        if self.controls_unavailable { return Some("Workflow controls are unavailable for this observation."); }
        if self.workflow_run.is_none() { return Some("The workflow run identity is unavailable."); }
        let Some(child) = self.workflow_children.iter().find(|c| c.child_id == *child_id && c.attempt == *attempt) else {
            return Some("The selected child attempt is no longer current.");
        };
        if child.terminal.as_ref().is_some_and(|s| !s.is_empty()) {
            return Some("The selected child attempt has already ended.");
        }
        match action {
            A::Retry if matches!(child.status.as_str(), "started" | "running") => None,
            A::Skip if matches!(child.status.as_str(), "started" | "running" | "scheduled" | "starting" | "pending") => None,
            A::Retry if matches!(child.status.as_str(), "scheduled" | "starting" | "pending") =>
                Some("Restart requires a started or running child."),
            A::Retry => Some("The child's status does not allow restarting."),
            A::Skip => Some("The child's status does not allow skipping."),
            _ => Some("This action is not a workflow attempt control."),
        }
    }
    pub fn allows_control(&self, input: &ChildControlInput) -> bool {
        if matches!(input, ChildControlInput::WorkflowAttempt { .. }) {
            return self.workflow_control_block_reason(input).is_none();
        }
        input.normalized().is_ok() && self.allows(input.action())
    }
    pub(super) fn wire(&self, input: &ChildControlInput) -> Result<Value, Error> {
        let input = input.normalized()?;
        if !self.allows_control(&input) {
            return Err(Error::State);
        }
        let mut p = json!({"sessionId":self.parent_session});
        if let ChildControlInput::WorkflowAttempt {
            action,
            child_id,
            attempt,
        } = input
        {
            p["workflowRunId"] = self.workflow_run.as_deref().ok_or(Error::State)?.into();
            p["childId"] = child_id.into();
            p["attempt"] = attempt.into();
            p["action"] = action.as_str().into();
        } else {
            p["subagentId"] = self.subagent.as_deref().ok_or(Error::State)?.into();
            if let Some(s) = input.body() {
                p["body"] = s.into();
            }
            if matches!(input.action(), A::Interrupt | A::Stop | A::Close) {
                p["reason"] = "Requested from MuseBench child controls".into();
            }
        }
        Ok(p)
    }
}
pub(super) fn workflow_children(item: &Value) -> (Vec<WorkflowChildReview>, bool) {
    let Some(cs) = item["children"].as_array() else {
        return (Vec::new(), false);
    };
    let mut rows = BTreeMap::new();
    let mut incomplete = cs.len() > 64;
    for c in cs.iter().take(64) {
        let (Some(id), Some(attempt)) = (super::id(&c["childId"]), super::revision(&c["attempt"]))
        else {
            incomplete = true;
            continue;
        };
        if rows
            .get(id)
            .is_some_and(|old: &WorkflowChildReview| old.attempt >= attempt)
        {
            continue;
        }
        let cut = |v: &Value, n| v.as_str().map(|s| s.chars().take(n).collect());
        rows.insert(
            id.to_owned(),
            WorkflowChildReview {
                child_id: id.into(),
                attempt,
                status: cut(&c["status"], 80).unwrap_or_default(),
                terminal: cut(&c["terminal"], 80),
                label: cut(&c["label"], 200),
            },
        );
    }
    (rows.into_values().collect(), incomplete)
}

#[cfg(test)]
mod reason_tests {
    use super::*;
    fn target() -> ChildReadTarget {
        ChildReadTarget { parent_session: "parent".into(), item_id: "item".into(), revision: 1,
            role: "workflow".into(), status: "inProgress".into(), control_status: None,
            child_session: None, subagent: None, result_available: false, turn_id: None,
            workflow_owned: false, workflow_ended: false, controls_unavailable: false,
            workflow_children: vec![WorkflowChildReview { child_id: "child".into(), attempt: 1,
                status: "pending".into(), terminal: None, label: None }], workflow_run: Some("run".into()) }
    }
    #[test]
    fn workflow_block_reasons_cover_independent_gates_and_statuses() {
        let mut t = target();
        let action = |action| ChildControlInput::WorkflowAttempt {
            action, child_id: "child".into(), attempt: 1,
        };
        for (status, retry, skip) in [
            ("pending", false, true), ("scheduled", false, true),
            ("starting", false, true), ("started", true, true),
            ("running", true, true), ("unknown", false, false),
        ] {
            t.workflow_children[0].status = status.into();
            for (kind, allowed) in [(A::Retry, retry), (A::Skip, skip)] {
                let input = action(kind);
                assert_eq!(t.workflow_control_block_reason(&input).is_none(), allowed);
                assert_eq!(t.allows_control(&input), allowed);
            }
        }
        t.workflow_children[0].status = "running".into();
        t.workflow_run = None;
        assert!(t.workflow_control_block_reason(&action(A::Retry)).unwrap().contains("identity"));
        t.workflow_run = Some("run".into());
        t.status = "completed".into();
        assert!(t.workflow_control_block_reason(&action(A::Skip)).unwrap().contains("progress"));
        t.status = "inProgress".into();
        let stale = ChildControlInput::WorkflowAttempt {
            action: A::Skip, child_id: "child".into(), attempt: 2,
        };
        assert!(t.workflow_control_block_reason(&stale).unwrap().contains("current"));
        assert!(!t.allows_control(&stale));
    }
    #[test]
    fn workflow_reasons_preserve_action_eligibility() {
        let mut t = target();
        let action = |action| ChildControlInput::WorkflowAttempt { action, child_id: "child".into(), attempt: 1 };
        assert!(t.workflow_control_block_reason(&action(A::Retry)).is_some());
        assert!(!t.allows_control(&action(A::Retry)));
        assert!(t.allows_control(&action(A::Skip)));
        t.workflow_children[0].status = "running".into();
        assert!(t.allows_control(&action(A::Retry)));
        t.workflow_children[0].terminal = Some("completed".into());
        assert!(!t.allows_control(&action(A::Skip)));
        assert!(t.workflow_control_block_reason(&action(A::Skip)).unwrap().contains("ended"));
        t.workflow_children[0].terminal = None;
        t.controls_unavailable = true;
        assert!(!t.allows_control(&action(A::Retry)));
    }
}
