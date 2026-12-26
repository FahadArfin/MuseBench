use super::child_receipts::{ChildDispatchToken, DispatchProof};
use super::*;
use crate::process::{
    InteractiveForkCreated, InteractiveForkRelease, InteractiveMspSession, InteractiveTurnOwner,
    ReviewedInteractiveFork,
};
mod publish_child {
    include!("closed_msp_fork_publish.rs");
}

#[derive(Clone, Debug)]
pub struct SavedForkCut {
    pub message_id: String,
    pub role: String,
    pub text: String,
    pub turn_id: String,
}
#[derive(Clone, Debug)]
pub struct SavedNativeForkReceipt {
    pub command_id: String,
    pub session_id: String,
    pub status: String,
    pub child_session_id: Option<String>,
    pub leave_command_id: Option<String>,
    pub last_turn_id: Option<String>,
    pub reason: Option<String>,
}
pub struct NativeForkReview {
    pub title: String,
    pub workspace_root: String,
    pub cuts: Vec<SavedForkCut>,
    native: ReviewedInteractiveFork,
    epoch: u64,
    revision: String,
}
pub struct PendingNativeFork {
    target: ReviewedInteractiveFork,
    owner: InteractiveTurnOwner,
    command: String,
    cut: Option<String>,
    message: Option<String>,
    index: usize,
    revision: String,
    row: Value,
    dispatch: Arc<DispatchProof>,
}
pub struct PendingForkLeave {
    born: InteractiveForkCreated,
    owner: InteractiveTurnOwner,
    opening: String,
    command: String,
    fork: String,
    child: String,
    dispatch: Arc<DispatchProof>,
}
impl PendingNativeFork {
    pub fn command_id(&self) -> &str {
        &self.command
    }
    pub fn last_turn_id(&self) -> Option<&str> {
        self.cut.as_deref()
    }
    pub(crate) fn reviewed_target(&self) -> &ReviewedInteractiveFork {
        &self.target
    }
    pub(crate) fn actor_owner(&self) -> &InteractiveTurnOwner {
        &self.owner
    }
    pub(crate) fn take_dispatch_token(&self) -> Result<ChildDispatchToken> {
        self.dispatch.claim()
    }
}
impl PendingForkLeave {
    pub fn command_id(&self) -> &str {
        &self.command
    }
    pub fn fork_command_id(&self) -> &str {
        &self.fork
    }
    pub(crate) fn created(&self) -> &InteractiveForkCreated {
        &self.born
    }
    pub(crate) fn actor_owner(&self) -> &InteractiveTurnOwner {
        &self.owner
    }
    pub(crate) fn take_dispatch_token(&self) -> Result<ChildDispatchToken> {
        self.dispatch.claim()
    }
}
impl Drop for PendingNativeFork {
    fn drop(&mut self) {
        self.dispatch.cancel();
    }
}
impl Drop for PendingForkLeave {
    fn drop(&mut self) {
        self.dispatch.cancel();
    }
}
fn receipts(task: &Value) -> Result<Vec<Value>> {
    let rows = task
        .get("forkReceipts")
        .filter(|v| !v.is_null())
        .map(|v| v.as_array().cloned().ok_or(Unsupported))
        .transpose()?
        .unwrap_or_default();
    if rows.len() > 20
        || rows
            .iter()
            .any(|r| r["commandId"].as_str().is_none() || r["sessionId"].as_str().is_none())
    {
        return Err(Unsupported);
    }
    Ok(rows)
}
fn validate_parent(t: &Value) -> Result<()> {
    if t["mode"] != "muse"
        || t["archived"] == true
        || t["nativeSession"]["transport"] != "msp"
        || t["nativeSession"]["status"] != "ready"
        || t["promptQueue"].as_array().is_some_and(|q| !q.is_empty())
        || t["goal"]["driver"]["armed"] == true
        || t["validationRun"]["status"] == "running"
        || t["messages"].as_array().is_none_or(|m| m.len() > 150)
        || t["request"]
            .as_str()
            .is_none_or(|r| r.is_empty() || r.encode_utf16().count() > 12000)
    {
        return Err(Unsupported);
    }
    Ok(())
}
fn cut<'a>(task: &'a Value, selected: Option<&str>) -> Result<(usize, Option<&'a str>)> {
    let messages = task["messages"].as_array().ok_or(Unsupported)?;
    let Some(message) = selected else {
        return Ok((messages.len(), None));
    };
    let mut matches = messages.iter().enumerate().filter(|(_, m)| {
        m["id"] == message && matches!(m["role"].as_str(), Some("user" | "assistant"))
    });
    let (i, m) = matches.next().ok_or(Stale)?;
    if matches.next().is_some() {
        return Err(Stale);
    }
    let index = if m["role"] == "assistant" { i + 1 } else { i };
    let last = messages[..index]
        .iter()
        .rev()
        .find(|m| m["role"] == "assistant")
        .ok_or(Unsupported)?;
    let prompt = last["turnId"]
        .as_str()
        .or(last["id"].as_str())
        .ok_or(Unsupported)?;
    let mut matches = task["runs"]
        .as_array()
        .ok_or(Unsupported)?
        .iter()
        .filter(|r| r["promptId"] == prompt);
    let r = matches.next().ok_or(Unsupported)?;
    if matches.next().is_some() || r["status"] != "completed" {
        return Err(Unsupported);
    }
    Ok((
        index,
        Some(
            r["runId"]
                .as_str()
                .filter(|s| valid_session(s))
                .ok_or(Unsupported)?,
        ),
    ))
}
fn update_row(task: &mut Value, pending: &PendingNativeFork, patch: &Value) -> Result<Value> {
    let mut rows = receipts(task)?;
    let mut hits = rows
        .iter_mut()
        .filter(|r| r["commandId"] == pending.command);
    let row = hits.next().ok_or(Stale)?;
    if hits.next().is_some()
        || ["commandId", "sessionId", "lastTurnId", "at"]
            .iter()
            .any(|k| row[*k] != pending.row[*k])
    {
        return Err(Stale);
    }
    let prior = row["status"].as_str().ok_or(Unsupported)?;
    let status = patch["status"].as_str().ok_or(Unsupported)?;
    if !matches!(
        (prior, status),
        ("submitting", "verifying" | "unknown" | "rejected")
            | ("verifying", "releasing" | "unknown")
            | ("releasing", "released" | "unknown")
            | ("unknown", "unknown")
    ) && prior != status
    {
        return Err(Stale);
    }
    for (key, value) in patch.as_object().ok_or(Unsupported)? {
        if matches!(key.as_str(), "childSessionId" | "leaveCommandId")
            && row.get(key).is_some_and(|v| v != value)
        {
            return Err(Stale);
        }
        row[key] = value.clone();
    }
    let result = row.clone();
    task["forkReceipts"] = Value::Array(rows);
    Ok(result)
}
pub(super) fn interrupt_saved(task: &mut Value) -> Result<()> {
    if let Some(rows) = task.get_mut("forkReceipts").and_then(Value::as_array_mut) {
        for r in rows {
            if matches!(
                r["status"].as_str(),
                Some("submitting" | "verifying" | "releasing")
            ) {
                r["status"] = json!("unknown");
                r["reason"]=json!("Restart interrupted fork confirmation. Inspect the native command and child session before retrying; this fork will not be repeated.");
            }
        }
    }
    Ok(())
}
impl OrdinaryMspSession {
    pub fn saved_fork_receipts(&self, deadline: Instant) -> Result<Vec<SavedNativeForkReceipt>> {
        self.assert_current(deadline)?;
        Ok(receipts(&self.task_record()?)?
            .iter()
            .map(|r| {
                let opt = |k: &str| r[k].as_str().map(|s| s.chars().take(1000).collect());
                SavedNativeForkReceipt {
                    command_id: opt("commandId").unwrap_or_default(),
                    session_id: opt("sessionId").unwrap_or_default(),
                    status: opt("status").unwrap_or_default(),
                    child_session_id: opt("childSessionId"),
                    leave_command_id: opt("leaveCommandId"),
                    last_turn_id: opt("lastTurnId"),
                    reason: opt("reason"),
                }
            })
            .collect())
    }
    pub fn review_native_fork(
        &self,
        peer: &InteractiveMspSession,
        deadline: Instant,
    ) -> Result<NativeForkReview> {
        self.assert_current(deadline)?;
        let t = self.task_record()?;
        validate_parent(&t)?;
        if self.needs_recovery()
            || self.owned_active_turn_id().is_some()
            || !peer.opened().verified_binding()
            || peer.opened().command_id != self.opening_command
            || peer.opened().status != "idle"
            || receipts(&t)?.iter().any(|r| {
                matches!(
                    r["status"].as_str(),
                    Some("submitting" | "unknown" | "verifying" | "releasing")
                )
            })
        {
            return Err(Unsupported);
        }
        let read = peer.review_fork(deadline).map_err(fork_review_error)?;
        if !peer.owns_fork_review(&read)
            || read.project_id() != self.project_id()
            || read.task_id() != self.task_id()
            || read.session_id() != self.session_id()
            || read.opening_command() != self.opening_command
        {
            return Err(Stale);
        }
        let mut cuts = Vec::new();
        for m in t["messages"].as_array().ok_or(Unsupported)? {
            let Some(id) = m["id"].as_str() else {
                return Err(Unsupported);
            };
            if let Ok((_, Some(turn))) = cut(&t, Some(id)) {
                if read.completed_turns().iter().any(|v| v == turn) {
                    cuts.push(SavedForkCut {
                        message_id: id.into(),
                        role: m["role"].as_str().ok_or(Unsupported)?.into(),
                        text: m["text"].as_str().ok_or(Unsupported)?.to_owned(),
                        turn_id: turn.into(),
                    });
                }
            }
        }
        let revision = self.fork_parent_revision(&t, deadline)?;
        Ok(NativeForkReview {
            workspace_root: self.workspace_root().into(),
            title: t["title"].as_str().ok_or(Unsupported)?.into(),
            cuts,
            native: read,
            epoch: self.source.epoch,
            revision,
        })
    }
    pub fn begin_native_fork(
        &mut self,
        peer: &InteractiveMspSession,
        review: &NativeForkReview,
        selected: Option<&str>,
        deadline: Instant,
    ) -> Result<PendingNativeFork> {
        self.assert_current(deadline)?;
        let task = self.task_record()?;
        validate_parent(&task)?;
        if self.source.epoch != review.epoch
            || !peer.owns_fork_review(&review.native)
            || peer.opened().command_id != self.opening_command
            || review.native.session_id() != self.id
            || self.needs_recovery()
            || self.owned_active_turn_id().is_some()
        {
            return Err(Stale);
        }
        let (index, turn) = cut(&task, selected)?;
        if turn.is_some_and(|id| !review.native.completed_turns().iter().any(|t| t == id)) {
            return Err(Stale);
        }
        if self.fork_parent_revision(&task, deadline)? != review.revision {
            return Err(Stale);
        }
        let command = command_uuid_v7()?;
        let at = super::super::super::closed_work_library::current_utc();
        let mut row =
            json!({"sessionId":self.id,"commandId":command,"status":"submitting","at":at});
        if let Some(turn) = turn {
            row["lastTurnId"] = json!(turn);
        }
        self.source.edit(
            deadline,
            |_, t| {
                let mut rows = receipts(t)?;
                if rows
                    .iter()
                    .any(|r| !matches!(r["status"].as_str(), Some("released" | "rejected")))
                {
                    return Err(Unknown);
                }
                if rows.len() == 20 {
                    rows.remove(0);
                }
                rows.push(row.clone());
                t["forkReceipts"] = Value::Array(rows);
                Ok(())
            },
            |_| Ok(()),
        )?;
        Ok(PendingNativeFork {
            target: review.native.clone(),
            owner: peer.turn_owner(),
            command,
            cut: turn.map(str::to_owned),
            message: selected.map(str::to_owned),
            index,
            revision: review.revision.clone(),
            row,
            dispatch: DispatchProof::capture(self, None)?,
        })
    }
    fn record_verifying(
        &mut self,
        p: &PendingNativeFork,
        born: &InteractiveForkCreated,
        deadline: Instant,
    ) -> Result<()> {
        if !born.matches_fork(p) || p.target.opening_command() != self.opening_command {
            return Err(Stale);
        }
        let child = born
            .child_session_id()
            .filter(|id| valid_session(id))
            .ok_or(Unknown)?;
        let rows = receipts(&self.task_record()?)?;
        let row = rows
            .iter()
            .find(|r| r["commandId"] == p.command)
            .ok_or(Stale)?;
        if row["status"] != "submitting" {
            return Ok(());
        }
        self.source.edit(
            deadline,
            |_, task| {
                update_row(
                    task,
                    p,
                    &json!({"status":"verifying","childSessionId":child}),
                )?;
                Ok(())
            },
            |_| Ok(()),
        )
    }
    pub fn begin_fork_leave(
        &mut self,
        peer: &InteractiveMspSession,
        p: &PendingNativeFork,
        born: &InteractiveForkCreated,
        deadline: Instant,
    ) -> Result<PendingForkLeave> {
        self.assert_current(deadline)?;
        if !born.matches_fork(p)
            || born.status() != "verified"
            || !peer.owns_fork_review(&p.target)
            || p.target.opening_command() != self.opening_command
        {
            return Err(Stale);
        }
        let child = born
            .child_session_id()
            .filter(|id| valid_session(id) && *id != self.id)
            .ok_or(Unknown)?
            .to_owned();
        if born.cut_cursor().is_none_or(|s| s.is_empty()) {
            return Err(Unknown);
        }
        p.dispatch.cancel();
        self.record_verifying(p, born, deadline)?;
        let command = command_uuid_v7()?;
        self.source.edit(
            deadline,
            |_, t| {
                if receipts(t)?
                    .iter()
                    .find(|r| r["commandId"] == p.command)
                    .is_none_or(|r| r["status"] != "verifying" || r["childSessionId"] != child)
                {
                    return Err(Stale);
                }
                update_row(
                    t,
                    p,
                    &json!({"status":"releasing","childSessionId":child,"leaveCommandId":command}),
                )?;
                Ok(())
            },
            |_| Ok(()),
        )?;
        Ok(PendingForkLeave {
            born: born.clone(),
            owner: peer.turn_owner(),
            opening: self.opening_command.clone(),
            command,
            fork: p.command.clone(),
            child,
            dispatch: DispatchProof::capture(self, None)?,
        })
    }
    pub fn record_fork_failure(
        &mut self,
        p: &PendingNativeFork,
        born: Option<&InteractiveForkCreated>,
        deadline: Instant,
    ) -> Result<()> {
        self.assert_current(deadline)?;
        if p.target.opening_command() != self.opening_command
            || born.is_some_and(|r| !r.matches_fork(p))
        {
            return Err(Stale);
        }
        p.dispatch.cancel();
        let rejected = born.is_some_and(|r| r.status() == "rejected");
        if let Some(observed) =
            born.filter(|r| !rejected && r.child_session_id().is_some_and(valid_session))
        {
            self.record_verifying(p, observed, deadline)?;
        }
        let mut patch = json!({"status":if rejected{"rejected"}else{"unknown"},"reason":if rejected{"Muse rejected the native fork."}else{"Native child identity or independent release could not be confirmed. This fork will not be repeated."}});
        if let Some(id) = born
            .and_then(|r| r.child_session_id())
            .filter(|id| valid_session(id))
        {
            patch["childSessionId"] = json!(id);
        }
        self.source.edit(
            deadline,
            |_, t| {
                update_row(t, p, &patch)?;
                Ok(())
            },
            |_| Ok(()),
        )
    }
    pub fn observe_late_fork(
        &mut self,
        p: &PendingNativeFork,
        reply: &InteractiveForkCreated,
        deadline: Instant,
    ) -> Result<bool> {
        self.assert_current(deadline)?;
        if !reply.matches_fork(p) || p.target.opening_command() != self.opening_command {
            return Err(Stale);
        }
        let Some(child) = reply
            .child_session_id()
            .filter(|id| valid_session(id) && *id != self.id)
        else {
            return Ok(false);
        };
        let rows = receipts(&self.task_record()?)?;
        let row = rows
            .iter()
            .find(|r| r["commandId"] == p.command)
            .ok_or(Stale)?;
        if row["status"] != "unknown" || !row["childSessionId"].is_null() {
            return Ok(false);
        }
        self.source.edit(deadline, |_,t| {
            update_row(t,p,&json!({"status":"unknown","childSessionId":child,"reason":"Native fork result arrived after confirmation was lost. Inspect this child session before another fork."}))?;
            Ok(())
        }, |_| Ok(()))?;
        Ok(true)
    }
    pub fn finish_native_fork(
        &mut self,
        p: &PendingNativeFork,
        leave: &PendingForkLeave,
        release: &InteractiveForkRelease,
        deadline: Instant,
    ) -> Result<String> {
        self.assert_current(deadline)?;
        if !release.matches_leave(leave)
            || !leave.born.matches_fork(p)
            || leave.fork != p.command
            || leave.opening != self.opening_command
        {
            return Err(Stale);
        }
        leave.dispatch.cancel();
        if release.status() != "released" {
            self.record_fork_failure(p, Some(&leave.born), deadline)?;
            return Err(Unknown);
        }
        let cursor = release
            .view_cursor()
            .filter(|c| c.encode_utf16().count() <= 4096)
            .ok_or(Unknown)?;
        self.source.transaction.as_ref().ok_or(Stale)?.with_write(&self.source.roots,deadline,|owners| {
            let selected=self.source.selected_at(deadline,owners)?;
            publish_child::publish(&selected, p, leave, cursor, deadline)
        })
    }
}

impl OrdinaryMspSession {
    fn fork_parent_revision(&self, task:&Value, deadline:Instant)->Result<String>{
        self.source.transaction.as_ref().ok_or(Stale)?.with_read(&self.source.roots,deadline,|owners|{
            let selected=self.source.selected_at(deadline,owners)?;
            publish_child::preflight(&selected,task,deadline)
        })
    }
}


fn fork_review_error(error: crate::process::ProcessError) -> ColdComposerError {
    use crate::process::ProcessError;
    match error {
        ProcessError::Rejected | ProcessError::ProfileInsideRepository => Unsupported,
        ProcessError::GoalValidation(reason) => {
            use crate::process::GoalValidationFailure::*;
            match reason {
                Deadline | Busy | SelectionChanged | DeclarationChanged | InputsChanged => Stale,
                _ => Unsupported,
            }
        }
        ProcessError::Disconnected => Stale,
        ProcessError::CleanupUnknown | ProcessError::MigrationRecoveryRequired
        | ProcessError::ProjectCheckRecoveryRequired => Unknown,
    }
}

#[cfg(test)]
mod fork_review_error_tests {
    use super::*;
    use crate::process::ProcessError;

    #[test]
    fn fork_review_distinguishes_disconnection_and_uncertain_cleanup() {
        assert_eq!(fork_review_error(ProcessError::Rejected), Unsupported);
        assert_eq!(fork_review_error(ProcessError::Disconnected), Stale);
        use crate::process::GoalValidationFailure;
        assert_eq!(fork_review_error(ProcessError::GoalValidation(GoalValidationFailure::SelectionChanged)), Stale);
        assert_eq!(fork_review_error(ProcessError::GoalValidation(GoalValidationFailure::InvalidDeclaration)), Unsupported);
        assert_eq!(fork_review_error(ProcessError::CleanupUnknown), Unknown);
        assert_eq!(fork_review_error(ProcessError::MigrationRecoveryRequired), Unknown);
        assert_eq!(fork_review_error(ProcessError::ProjectCheckRecoveryRequired), Unknown);
    }
}
