//! Presentation-only state for one Code owner. The source controller admits all work.
use crate::code_protocol::*;
use std::collections::BTreeSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuntimeAdmission {
    Accepted,
    NotSent,
    Unknown,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalIdentity {
    pub session_id: String,
    pub approval_id: String,
    pub revision: u64,
    pub decision_token: String,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InputIdentity {
    pub session_id: String,
    pub user_input_id: String,
    pub turn_id: String,
    pub revision: u64,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnIdentity {
    pub session_id: String,
    pub turn_id: String,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueueIdentity {
    pub id: String,
    pub revision: u64,
}
#[derive(Default)]
pub struct RuntimeViewState {
    pub observed: Option<CodeRuntimeSection>,
    input: String,
    pending_input: Option<(String, String)>,
    unknown_inputs: BTreeSet<String>,
}
impl RuntimeViewState {
    pub fn apply(&mut self, section: CodeRuntimeSection) {
        self.observed = Some(section);
    }
    pub fn input(&self) -> &str {
        &self.input
    }
    pub fn set_input(&mut self, input: String) {
        self.input = input;
    }
    pub fn input_unknown(&self) -> bool {
        !self.unknown_inputs.is_empty()
    }
    pub fn input_admissible(&self) -> bool {
        self.pending_input.is_none() && !self.unknown_inputs.contains(&self.input)
    }
    pub fn begin_input(&mut self, id: String) -> Result<String, &'static str> {
        if !self.input_admissible() {
            return Err("Input receipt unresolved");
        }
        let value = self.input.clone();
        self.pending_input = Some((id, value.clone()));
        Ok(value)
    }
    pub fn finish_input(&mut self, id: &str, outcome: RuntimeAdmission) {
        let Some((pending, value)) = &self.pending_input else {
            return;
        };
        if pending != id {
            return;
        }
        let value = value.clone();
        self.pending_input = None;
        match outcome {
            RuntimeAdmission::Accepted => {
                if self.input == value {
                    self.input.clear();
                }
            }
            RuntimeAdmission::NotSent => {}
            RuntimeAdmission::Unknown => {
                self.unknown_inputs.insert(value);
            }
        }
    }
    pub fn can_connect(&self) -> bool {
        self.observed.as_ref().is_some_and(|r| {
            matches!(r.status.as_deref(), Some("unavailable" | "closed"))
                && r.permission_verified != Some(true)
                && r.cleanup.as_deref() == Some("confirmed")
                && r.operation_busy != Some(true)
                && r.foreground_active != Some(true)
                && r.children_busy != Some(true)
                && r.child_work_pending.unwrap_or(0) == 0
                && r.pending.is_none()
        })
    }
    pub fn can_send(&self) -> bool {
        self.observed.as_ref().is_some_and(|r| {
            r.permission_verified == Some(true)
                && matches!(r.status.as_deref(), Some("idle" | "completed"))
                && r.cleanup.as_deref() == Some("confirmed")
                && r.operation_busy != Some(true)
                && r.foreground_active != Some(true)
                && r.children_busy != Some(true)
                && r.child_work_pending.unwrap_or(0) == 0
                && r.pending.is_none()
        })
    }
    pub fn can_continue(&self) -> bool {
        self.recovery_cleanup_confirmed()
            && self
                .observed
                .as_ref()
                .is_some_and(|r| r.session_seeded == Some(true))
    }
    pub fn recovery_cleanup_confirmed(&self) -> bool {
        self.observed.as_ref().is_some_and(|r| {
            r.cleanup.as_deref() == Some("confirmed")
                && r.pending.is_none()
                && r.foreground_active != Some(true)
                && r.operation_busy != Some(true)
                && r.children_busy != Some(true)
                && r.child_work_pending.unwrap_or(0) == 0
                && !matches!(
                    r.status.as_deref(),
                    Some(
                        "running"
                            | "starting"
                            | "submitting"
                            | "connecting"
                            | "checking-permissions"
                    )
                )
        })
    }
    pub fn effective_access_label(&self) -> &'static str {
        match self.observed.as_ref() {
            Some(r) if r.effective_full_access == Some(false) && r.planning == Some(true) => {
                "Read only (planning)"
            }
            Some(r) if r.effective_full_access == Some(false) => "Read only",
            Some(r) if r.effective_full_access == Some(true) => "Full access",
            _ => "Unknown",
        }
    }
    pub fn approval_identity(&self, token: &str) -> Option<ApprovalIdentity> {
        let runtime = self.observed.as_ref()?;
        let pending = runtime.pending.as_ref()?;
        if pending.kind != "approval" || pending.session_id != runtime.session_id {
            return None;
        }
        let CodeData::Inline(choices) = &pending.available_choices else {
            return None;
        };
        choices
            .iter()
            .any(|c| c.decision_token.as_deref() == Some(token))
            .then_some(())?;
        Some(ApprovalIdentity {
            session_id: pending.session_id.clone()?,
            approval_id: pending.approval_id.clone()?,
            revision: pending.revision?,
            decision_token: token.into(),
        })
    }
    pub fn approval_current(&self, identity: &ApprovalIdentity) -> bool {
        self.approval_identity(&identity.decision_token).as_ref() == Some(identity)
    }
    pub fn input_identity(&self) -> Option<InputIdentity> {
        let runtime = self.observed.as_ref()?;
        let pending = runtime.pending.as_ref()?;
        if runtime.questions_supported != Some(true)
            || pending.kind != "input"
            || pending.session_id != runtime.session_id
        {
            return None;
        }
        Some(InputIdentity {
            session_id: pending.session_id.clone()?,
            user_input_id: pending.user_input_id.clone()?,
            turn_id: pending.turn_id.clone()?,
            revision: pending.revision?,
        })
    }
    pub fn steer_identity(&self) -> Option<TurnIdentity> {
        let r = self.observed.as_ref()?;
        if r.steering_supported != Some(true)
            || r.pending.is_some()
            || r.status.as_deref() != Some("running")
            || r.operation_busy == Some(true)
        {
            return None;
        }
        Some(TurnIdentity {
            session_id: r.session_id.clone()?,
            turn_id: r.turn_id.clone()?,
        })
    }
    pub fn steer_current(&self, identity: &TurnIdentity) -> bool {
        self.steer_identity().as_ref() == Some(identity)
    }
}
#[derive(Default)]
pub struct QueueViewState {
    pub observed: Option<CodeQueueSection>,
}
impl QueueViewState {
    pub fn apply(&mut self, section: CodeQueueSection) {
        self.observed = Some(section);
    }
    pub fn held(&self) -> bool {
        self.observed
            .as_ref()
            .is_some_and(|q| q.queue_hold == Some(true))
    }
    pub fn edit_identity(&self, id: &str) -> Option<QueueIdentity> {
        let CodeData::Inline(items) = &self.observed.as_ref()?.items else {
            return None;
        };
        let row = items.iter().find(|row| row.id == id)?;
        Some(QueueIdentity {
            id: row.id.clone(),
            revision: row.revision.unwrap_or(0),
        })
    }
    pub fn delivery_identity(&self, id: &str) -> Option<QueueIdentity> {
        let CodeData::Inline(items) = &self.observed.as_ref()?.items else {
            return None;
        };
        let row = items.iter().find(|row| row.id == id)?;
        if !matches!(row.delivery.as_deref(), None | Some("ready")) {
            return None;
        }
        self.edit_identity(id)
    }
    pub fn can_resume(&self) -> bool {
        self.observed.as_ref().is_some_and(|q|q.queue_enabled!=Some(false)&&matches!(&q.items,CodeData::Inline(items) if items.iter().all(|row|matches!(row.delivery.as_deref(),None|Some("ready")))))
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChildIdentity {
    pub session_id: String,
    pub item_id: String,
    pub revision: u64,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChildAttemptIdentity {
    pub child: ChildIdentity,
    pub child_id: String,
    pub attempt: u64,
}
#[derive(Default)]
pub struct SessionActivityState {
    pub session: Option<CodeSessionSection>,
    pub activity: Option<CodeActivitySection>,
    children: Option<(String, CodeChildren)>,
}
impl SessionActivityState {
    pub fn apply_session(&mut self, section: CodeSessionSection) {
        self.session = Some(section);
    }
    pub fn apply_activity(&mut self, section: CodeActivitySection) {
        self.activity = Some(section);
    }
    pub fn apply_children(&mut self, session_id: String, children: CodeChildren) {
        self.children = Some((session_id, children));
    }
    pub fn seeded(&self) -> bool {
        self.session
            .as_ref()
            .is_some_and(|s| s.native_session.seeded == Some(true))
    }
    pub fn can_create_reviewer(&self) -> bool {
        self.session.as_ref().is_some_and(|s| {
            s.review_contract.is_none()
                && matches!(&s.review_children,CodeData::Inline(children) if children.len()<3)
        })
    }
    pub fn child_identity(&self, item_id: &str) -> Option<ChildIdentity> {
        let (session_id, children) = self.children.as_ref()?;
        let CodeData::Inline(children) = &children.items else {
            return None;
        };
        let child = children.iter().find(|row| row.item_id == item_id)?;
        Some(ChildIdentity {
            session_id: session_id.clone(),
            item_id: child.item_id.clone(),
            revision: child.revision,
        })
    }
    pub fn attempt_current(&self, identity: &ChildAttemptIdentity) -> bool {
        if self.child_identity(&identity.child.item_id).as_ref() != Some(&identity.child) {
            return false;
        }
        let Some((_, children)) = &self.children else {
            return false;
        };
        let CodeData::Inline(children) = &children.items else {
            return false;
        };
        let Some(child) = children
            .iter()
            .find(|c| c.item_id == identity.child.item_id)
        else {
            return false;
        };
        matches!(&child.children,CodeData::Inline(attempts) if attempts.iter().filter(|a|a.child_id==identity.child_id).map(|a|a.attempt).max()==Some(identity.attempt))
    }
    /// Mirrors the existing source childActions rules for nested workflow attempts.
    /// The source tracker revalidates revision and native workflow identity on dispatch.
    pub fn attempt_action_available(&self, identity: &ChildAttemptIdentity, skip: bool) -> bool {
        if !self.attempt_current(identity) {
            return false;
        }
        let Some((_, children)) = &self.children else {
            return false;
        };
        let CodeData::Inline(children) = &children.items else {
            return false;
        };
        let Some(child) = children
            .iter()
            .find(|c| c.item_id == identity.child.item_id)
        else {
            return false;
        };
        if child.status != "inProgress" || child.controls_unavailable == Some(true) {
            return false;
        }
        let CodeData::Inline(attempts) = &child.children else {
            return false;
        };
        let Some(attempt) = attempts
            .iter()
            .find(|a| a.child_id == identity.child_id && a.attempt == identity.attempt)
        else {
            return false;
        };
        attempt.terminal.is_none()
            && (matches!(attempt.status.as_str(), "started" | "running")
                || (skip
                    && matches!(
                        attempt.status.as_str(),
                        "scheduled" | "starting" | "pending"
                    )))
    }
}
/// Original Muse CLI version output accepted by the pinned runtime.
pub fn matches_muse_version(output: &str) -> bool {
    use crate::msp_handshake::{CURRENT_VERSION, VERSION};
    [CURRENT_VERSION, VERSION].iter().any(|v| matches_muse_version_for(output, v))
}

pub fn matches_muse_version_for(output: &str, expected: &str) -> bool {
    if crate::msp_handshake::fingerprint_for(expected).is_none() { return false; }
    let white = |c: char| (c.is_whitespace() && c != '\u{85}') || c == '\u{feff}';
    let mut line = output.trim_matches(white);
    if let Some((before, metadata)) = line.split_once('(') {
        if !before.ends_with(white) || !metadata.ends_with(')') || metadata.contains(['\r','\n']) { return false; }
        line = before.trim_end_matches(white);
    }
    let Some(prefix) = line.strip_suffix(expected) else { return false; };
    let prefix = prefix.strip_suffix(['v','V']).unwrap_or(prefix);
    if prefix.is_empty() { return true; }
    if !prefix.ends_with(white) { return false; }
    let name = prefix.trim_end_matches(white).to_ascii_lowercase();
    let name = if let Some(before) = name.strip_suffix("cli") {
        if !before.ends_with(white) { return false; }
        before.trim_end_matches(white)
    } else { &name };
    matches!(name, "muse" | "muse-code" | "muse code")
}
