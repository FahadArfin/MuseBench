use super::*;
use crate::process::{
    ChildControlInput, InteractiveChildAction, InteractiveMspSession, InteractiveReadResult,
    InteractiveReadStatus, ReviewedInteractiveChild,
};
use std::{
    collections::BTreeSet,
    sync::{atomic::AtomicU8, Weak},
};
pub(crate) struct ChildDispatchToken {
    proof: Arc<DispatchProof>,
}
pub(super) struct DispatchProof {
    lifecycle: Weak<ChatTransaction>,
    state: AtomicU8,
    roots: OrdinarySourceRoots,
    project: String,
    task: String,
    workspace: Identity,
    file: Identity,
    projection: String,
    task_sha: String,
    marker: Option<(String, OwnedBytes)>,
    source_fence: std::sync::Mutex<Option<SourceFence>>,
    mobile_admission: Option<crate::ordinary_profile::MobileCommandReceipt>,
}
pub(crate) struct ChildDispatchLease {
    _database: File,
    _intent: Option<File>,
    _source: Option<SourceFence>,
    _workspace: OrdinaryModelWorkspace,
    _lifecycle: Arc<ChatTransaction>,
    mobile_admission: Option<crate::ordinary_profile::MobileCommandReceipt>,
}
impl ChildDispatchLease {
    /// The primary actor may perform model and payer checks after the source
    /// lease is acquired. Only a mobile command has this extra admission.
    pub(crate) fn authorize_mobile_dispatch(&self) -> Result<()> {
        if self.mobile_admission.as_ref().is_some_and(|receipt| !receipt.authorized()) {
            return Err(Stale);
        }
        Ok(())
    }
}
impl DispatchProof {
    pub(super) fn capture(
        session: &OrdinaryMspSession,
        marker: Option<(String, OwnedBytes)>,
    ) -> Result<Arc<Self>> {
        Self::make(session, marker, None, None)
    }
    pub(super) fn capture_with_source(
        session: &OrdinaryMspSession,
        source: Option<SourceFence>,
    ) -> Result<Arc<Self>> {
        Self::make(session, None, source, None)
    }
    pub(super) fn capture_primary_source(
        session: &OrdinaryMspSession,
        source: SourceFence,
        mobile_admission: Option<crate::ordinary_profile::MobileCommandReceipt>,
    ) -> Result<Arc<Self>> {
        Self::make(session, None, Some(source), mobile_admission)
    }
    fn make(
        session: &OrdinaryMspSession,
        marker: Option<(String, OwnedBytes)>,
        source: Option<SourceFence>,
        mobile_admission: Option<crate::ordinary_profile::MobileCommandReceipt>,
    ) -> Result<Arc<Self>> {
        let s = &session.source;
        Ok(Arc::new(Self {
            lifecycle: Arc::downgrade(s.transaction.as_ref().ok_or(Stale)?),
            state: AtomicU8::new(0),
            roots: s.roots.clone(),
            project: s.project.clone(),
            task: s.task.clone(),
            workspace: file_identity(&s.workspace.held.last().ok_or(Stale)?.file)
                .map_err(|_| Unknown)?,
            file: s.file,
            projection: s.basis.projection.clone(),
            task_sha: digest(&s.basis.task),
            marker,
            source_fence: std::sync::Mutex::new(source),
            mobile_admission,
        }))
    }
    pub(super) fn claim(self: &Arc<Self>) -> Result<ChildDispatchToken> {
        self.state
            .compare_exchange(0, 1, Ordering::AcqRel, Ordering::Acquire)
            .map_err(|_| Stale)?;
        Ok(ChildDispatchToken {
            proof: self.clone(),
        })
    }
    pub(super) fn cancel(&self) {
        self.state.store(3, Ordering::Release);
        if let Ok(mut fence) = self.source_fence.lock() {
            fence.take();
        }
    }
}
impl ChildDispatchToken {
    pub(crate) fn acquire(self, deadline: Instant) -> Result<ChildDispatchLease> {
        let p = &self.proof;
        let lifecycle = p.lifecycle.upgrade().ok_or(Stale)?;
        if p.state.load(Ordering::Acquire) != 1 {
            return Err(Stale);
        }
        let (database,workspace) = lifecycle.with_read(&p.roots, deadline, |owners| {
            prepare_closed(&p.roots, deadline)?;
            let database=database_file(&p.roots,1)?;
            let (file,_,_,post)=read_closed_db(&p.roots,deadline,|db|
                snapshot_for(db,&p.project,&p.task,SessionKind::RetainedMsp,owners))?;
            let workspace=p.roots.hold_project_workspace(&post.root)?;
            if file != p.file || file_identity(&workspace.held.last().ok_or(Stale)?.file)? != p.workspace
                || post.projection != p.projection || digest(&post.task) != p.task_sha
                { return Err(Stale); }
            allow_other_open(&p.roots,&p.project,&p.task,owners)?;
            Ok((database,workspace))
        })?;
        p.roots.check_project_workspace(&workspace)?;
        let intent = if let Some((leaf, record)) = &p.marker {
            let mut f = nt_open_shared(
                Some(&p.roots.profile.chain.last().file),
                leaf,
                false,
                true,
                Some(1),
            )?;
            check_regular(&f, record.id)?;
            if f.metadata().map_err(|_| Stale)?.len() != record.bytes.len() as u64 {
                return Err(Stale);
            }
            let mut bytes = Vec::with_capacity(record.bytes.len());
            (&mut f)
                .take(RECEIPT_LIMIT + 1)
                .read_to_end(&mut bytes)
                .map_err(|_| Stale)?;
            if bytes != record.bytes {
                return Err(Stale);
            }
            Some(f)
        } else {
            None
        };
        let source = p.source_fence.lock().map_err(|_| Stale)?.take();
        if let Some(check) = &source {
            check(deadline)?;
        }
        if p.mobile_admission.as_ref().is_some_and(|receipt| !receipt.authorized()) {
            return Err(Stale);
        }
        if p.state
            .compare_exchange(1, 2, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return Err(Stale);
        }
        Ok(ChildDispatchLease {
            _database: database,
            _intent: intent,
            _source: source,
            _workspace: workspace,
            _lifecycle: lifecycle,
            mobile_admission: p.mobile_admission.clone(),
        })
    }
}

#[derive(Default)]
pub(super) struct ChildCommands {
    active: BTreeSet<String>,
}
pub struct PendingChildResult {
    observed: ReviewedInteractiveChild,
    input: ChildControlInput,
    owned_turn: Option<String>,
    dispatch: Arc<DispatchProof>,
    row: Value,
}
impl Drop for PendingChildResult {
    fn drop(&mut self) {
        self.dispatch.state.store(3, Ordering::Release);
    }
}
impl PendingChildResult {
    pub(crate) fn reviewed_target(&self) -> &ReviewedInteractiveChild {
        &self.observed
    }
    pub(crate) fn take_dispatch_token(&self) -> Result<ChildDispatchToken> {
        self.dispatch.claim()
    }
    pub fn action(&self) -> InteractiveChildAction {
        self.input.action()
    }
    pub fn control_input(&self) -> &ChildControlInput {
        &self.input
    }
    pub fn owned_turn_id(&self) -> Option<&str> {
        self.owned_turn.as_deref()
    }
    pub fn command_id(&self) -> &str {
        self.row["commandId"].as_str().expect("minted command")
    }
    pub fn item_id(&self) -> &str {
        &self.observed.target().item_id
    }
    pub fn revision(&self) -> u64 {
        self.observed.target().revision
    }
}
#[derive(Clone, Debug, PartialEq)]
pub struct SavedChildReceipt {
    pub command_id: String,
    pub item_id: String,
    pub action: String,
    pub status: String,
    pub session_id: Option<String>,
    pub revision: Option<u64>,
    pub at: Option<String>,
    pub reason: Option<String>,
    pub body: Option<String>,
    pub child_id: Option<String>,
    pub attempt: Option<u64>,
}
const RESTARTED: &str = "The app restarted before command admission was confirmed.";
const UNCONFIRMED: &str = "Child command acknowledgement could not be verified.";

fn normalized(raw: &Value, active: &BTreeSet<String>) -> Vec<Value> {
    // Matches normalizeTask's filtering, cap and restart rule. Preserve body,
    // legacy childId/attempt, extra source fields and item order on valid rows.
    let mut rows: Vec<_> = raw
        .as_array()
        .into_iter()
        .flatten()
        .rev()
        .filter(|r| {
            ["commandId", "itemId", "status", "action"]
                .iter()
                .all(|k| r[*k].is_string())
        })
        .take(40)
        .cloned()
        .collect();
    rows.reverse();
    for r in &mut rows {
        if r["status"] == "submitting" && !active.contains(r["commandId"].as_str().unwrap()) {
            r["status"] = "unknown".into();
            r["reason"] = RESTARTED.into();
        }
    }
    rows
}
fn label(v: &Value, max: usize) -> Option<String> {
    Some(String::from_utf16_lossy(
        &v.as_str()?.encode_utf16().take(max).collect::<Vec<_>>(),
    ))
}
fn display(r: &Value) -> SavedChildReceipt {
    SavedChildReceipt {
        command_id: label(&r["commandId"], 200).unwrap_or_default(),
        item_id: label(&r["itemId"], 200).unwrap_or_default(),
        action: label(&r["action"], 200).unwrap_or_default(),
        status: label(&r["status"], 200).unwrap_or_default(),
        session_id: label(&r["sessionId"], 200),
        revision: r["revision"].as_u64(),
        at: label(&r["at"], 100),
        reason: label(&r["reason"], 1000),
        body: label(&r["body"], 8000),
        child_id: label(&r["childId"], 200),
        attempt: r["attempt"].as_u64(),
    }
}
// Unknown, submitting and accepted retry receipts retain their dispatch fence.
fn evictable_receipt(rows: &[Value]) -> Option<usize> {
    rows.iter().position(|row| {
        row["status"] == "rejected"
            || row["status"] == "accepted" && row["action"] != "retry"
    })
}

fn receipt_capacity_blocked(rows: &[Value]) -> bool {
    rows.len() >= 40 && evictable_receipt(rows).is_none()
}

fn reserve(rows: &mut Vec<Value>, receipt: &Value) -> Result<()> {
    let command = &receipt["commandId"];
    let parent = &receipt["sessionId"];
    let item = &receipt["itemId"];
    if rows.iter().any(|r| {
        r["commandId"] == *command
            || (r["sessionId"] == *parent || r["sessionId"].is_null())
                && r["itemId"] == *item
                // Old receipts and non-workflow controls may lack child identity.
                // Treat that as ambiguous, not evidence of a different child.
                && (r["childId"].is_null() || receipt["childId"].is_null()
                    || r["childId"] == receipt["childId"])
                && (matches!(r["status"].as_str(), Some("submitting" | "unknown"))
                    || r["status"] == "accepted"
                        && r["action"] == "retry"
                        && (r["attempt"].is_null() || receipt["attempt"].is_null()
                            || r["attempt"] == receipt["attempt"]))
    }) {
        return Err(Stale);
    }
    if rows.len() == 40 {
        // Accepted retries also fence the same child attempt. Removing their
        // receipt would permit another dispatch while the child is unchanged.
        let index = evictable_receipt(rows).ok_or(Unsupported)?;
        rows.remove(index);
    }
    rows.push(receipt.clone());
    Ok(())
}
fn resolve(
    rows: &mut Vec<Value>,
    receipt: &Value,
    status: &str,
    reason: Option<&str>,
) -> Result<()> {
    let mut found = rows
        .iter()
        .enumerate()
        .filter(|(_, r)| r["commandId"] == receipt["commandId"]);
    let (i, row) = found.next().ok_or(Stale)?;
    if found.next().is_some()
        || [
            "key",
            "itemId",
            "sessionId",
            "action",
            "revision",
            "at",
            "body",
            "childId",
            "attempt",
        ]
        .iter()
        .any(|k| row[*k] != receipt[*k])
    {
        return Err(Stale);
    }
    let prior = row["status"].as_str().ok_or(Unsupported)?;
    if prior == status {
        return Ok(());
    }
    if !matches!(prior, "submitting" | "unknown") {
        return Err(Stale);
    }
    let mut row = rows.remove(i);
    row["status"] = status.into();
    if let Some(reason) = reason {
        row["reason"] = reason.into();
    } else {
        row.as_object_mut().ok_or(Unsupported)?.remove("reason");
    }
    rows.push(row);
    Ok(())
}

#[cfg(test)]
mod receipt_fence_tests {
    use super::*;

    fn row(command: &str, child: &str, attempt: u64, status: &str) -> Value {
        json!({"commandId":command,"sessionId":"session","itemId":"item",
            "childId":child,"attempt":attempt,"action":"retry","status":status})
    }

    #[test]
    fn restart_fences_unconfirmed_child_across_attempts() {
        let old = row("first", "child", 1, "submitting");
        let mut rows = normalized(&json!([old]), &BTreeSet::new());
        assert_eq!(rows[0]["status"], "unknown");
        assert_eq!(reserve(&mut rows, &row("next", "child", 2, "submitting")), Err(Stale));
        assert!(reserve(&mut rows, &row("other", "other-child", 2, "submitting")).is_ok());
    }

    #[test]
    fn missing_child_identity_fences_ambiguous_retry_after_restart() {
        let mut legacy = row("legacy", "child", 1, "submitting");
        legacy.as_object_mut().unwrap().remove("childId");
        let mut rows = normalized(&json!([legacy]), &BTreeSet::new());
        assert_eq!(rows[0]["status"], "unknown");
        assert_eq!(reserve(&mut rows, &row("retry", "child", 2, "submitting")), Err(Stale));
        let mut other_item = row("other", "child", 2, "submitting");
        other_item["itemId"] = "other-item".into();
        assert!(reserve(&mut rows, &other_item).is_ok());
        let mut known = vec![row("known", "child", 1, "unknown")];
        let mut no_child = row("no-child", "child", 2, "submitting");
        no_child.as_object_mut().unwrap().remove("childId");
        assert_eq!(reserve(&mut known, &no_child), Err(Stale));
        let mut accepted = row("accepted", "child", 1, "accepted");
        accepted.as_object_mut().unwrap().remove("attempt");
        assert_eq!(reserve(&mut vec![accepted], &row("retry", "child", 2, "submitting")), Err(Stale));
    }

    #[test]
    fn full_ledger_never_evicts_ambiguous_oldest_receipt() {
        let mut rows = vec![row("ambiguous", "child", 1, "unknown")];
        rows.extend((0..39).map(|i| row(&format!("done-{i}"), "other", i, "accepted")));
        let before = rows.clone();
        assert_eq!(reserve(&mut rows, &row("next", "new-child", 1, "submitting")), Err(Unsupported));
        assert_eq!(rows, before);
    }

    #[test]
    fn capacity_guidance_matches_reservation_without_losing_fences() {
        let mut rows = vec![row("unknown", "child", 1, "unknown")];
        rows.extend((0..39).map(|i| row(&format!("retry-{i}"), "other", i, "accepted")));
        assert!(receipt_capacity_blocked(&rows));
        let before = rows.clone();
        assert_eq!(reserve(&mut rows, &row("next", "new", 1, "submitting")), Err(Unsupported));
        assert_eq!(rows, before);
        rows[5]["status"] = "rejected".into();
        assert!(!receipt_capacity_blocked(&rows));
        assert!(reserve(&mut rows, &row("next", "new", 1, "submitting")).is_ok());
        assert_eq!(reserve(&mut rows, &row("again", "child", 2, "submitting")), Err(Stale));
    }

    #[test]
    fn full_ledger_preserves_accepted_retry_fence() {
        let mut rows = vec![row("first", "child", 1, "accepted")];
        rows.extend((0..39).map(|i| row(&format!("done-{i}"), "other", i, "accepted")));
        assert_eq!(reserve(&mut rows, &row("next", "new-child", 1, "submitting")), Err(Unsupported));
        assert_eq!(reserve(&mut rows, &row("repeat", "child", 1, "submitting")), Err(Stale));
        rows[1]["status"] = "rejected".into();
        assert!(reserve(&mut rows, &row("next", "new-child", 1, "submitting")).is_ok());
        assert_eq!(reserve(&mut rows, &row("repeat", "child", 1, "submitting")), Err(Stale));
    }

    #[test]
    fn accepted_retry_survives_resolution_restart_and_ledger_pressure() {
        let mut rows = vec![row("retry", "child", 3, "submitting")];
        let pending = rows[0].clone();
        resolve(&mut rows, &pending, "unknown", Some(UNCONFIRMED)).unwrap();
        let mut rows = normalized(&Value::Array(rows), &BTreeSet::new());
        assert_eq!(reserve(&mut rows, &row("repeat", "child", 4, "submitting")), Err(Stale));
        resolve(&mut rows, &pending, "accepted", None).unwrap();
        for i in 0..39 {
            let mut disposable = row(&format!("done-{i}"), "other", i, "accepted");
            disposable["action"] = "stop".into();
            rows.push(disposable);
        }
        let mut rows = normalized(&Value::Array(rows), &BTreeSet::new());
        let next = row("next", "independent", 1, "submitting");
        reserve(&mut rows, &next).unwrap();
        assert_eq!(rows.len(), 40);
        assert!(rows.iter().any(|r| r["commandId"] == "retry"));
        assert_eq!(reserve(&mut rows, &row("repeat", "child", 3, "submitting")), Err(Stale));
        assert!(reserve(&mut rows, &row("new-attempt", "child", 4, "submitting")).is_ok());
        assert_eq!(reserve(&mut rows, &row("repeat-new", "child", 4, "submitting")), Err(Stale));
    }

    #[test]
    fn accepted_retry_fences_same_attempt_only() {
        let mut rows = vec![row("first", "child", 1, "accepted")];
        assert_eq!(reserve(&mut rows, &row("same", "child", 1, "submitting")), Err(Stale));
        assert!(reserve(&mut rows, &row("new", "child", 2, "submitting")).is_ok());
    }
}
impl OrdinaryMspSession {
    /// Check the same bounded ledger policy used at admission. This is guidance
    /// only; reserve rechecks the current record before any dispatch.
    pub fn child_receipt_capacity_blocked(&self, deadline: Instant) -> Result<bool> {
        self.assert_current(deadline)?;
        let task = self.task_record()?;
        let rows = normalized(&task["childControlReceipts"], &self.child_commands.active);
        Ok(receipt_capacity_blocked(&rows))
    }
    pub fn child_receipts(&self, deadline: Instant) -> Result<Vec<SavedChildReceipt>> {
        self.assert_current(deadline)?;
        let task = self.task_record()?;
        Ok(
            normalized(&task["childControlReceipts"], &self.child_commands.active)
                .iter()
                .map(display)
                .collect(),
        )
    }
    pub fn begin_child_result(
        &mut self,
        peer: &InteractiveMspSession,
        item: &str,
        revision: u64,
        deadline: Instant,
    ) -> Result<PendingChildResult> {
        self.begin_child_control(
            peer,
            item,
            revision,
            InteractiveChildAction::ReadResult,
            deadline,
        )
    }
    pub fn begin_child_control(
        &mut self,
        peer: &InteractiveMspSession,
        item: &str,
        revision: u64,
        action: InteractiveChildAction,
        deadline: Instant,
    ) -> Result<PendingChildResult> {
        self.begin_child_submission(
            peer,
            item,
            revision,
            ChildControlInput::Action(action),
            deadline,
        )
    }
    pub fn begin_child_submission(
        &mut self,
        peer: &InteractiveMspSession,
        item: &str,
        revision: u64,
        input: ChildControlInput,
        deadline: Instant,
    ) -> Result<PendingChildResult> {
        self.assert_current(deadline)?;
        let control = input.clone().normalized().map_err(|_| Unsupported)?;
        let action = control.action();
        if self.needs_recovery() {
            return Err(Unsupported);
        }
        let observed = peer
            .reviewed_child(item, revision, deadline)
            .map_err(|_| Stale)?;
        let t = observed.target();
        if !peer.opened().verified_binding()
            || peer.opened().command_id != self.opening_command
            || observed.project() != self.project_id()
            || observed.task() != self.task_id()
            || t.parent_session != self.session_id()
            || t.item_id != item
            || t.revision != revision
            || !t.allows_control(&control)
            || !valid_session(item)
        {
            return Err(Stale);
        }
        let owned_turn = if control.requires_owned_turn() {
            let turn = self.owned_active_turn_id().ok_or(Stale)?;
            if t.turn_id.as_deref() != Some(turn) {
                return Err(Stale);
            }
            Some(turn.to_owned())
        } else {
            None
        };
        if !matches!(
            action,
            InteractiveChildAction::Stop
                | InteractiveChildAction::Close
                | InteractiveChildAction::Interrupt
        ) && self.owned_active_turn_id().is_some()
        {
            let pending = peer.pending_requests(deadline).map_err(|_| Stale)?;
            if pending.active_turn_id.as_deref() != self.owned_active_turn_id()
                || pending.awaiting != 0
                || !pending.requests.is_empty()
            {
                return Err(Stale);
            }
        }
        let command = command_uuid_v7()?;
        let task = self.task_record()?;
        let raw = &task["childControlReceipts"];
        let mut rows = normalized(raw, &self.child_commands.active);
        let at = super::super::super::closed_work_library::current_utc();
        let attempt = input.workflow_attempt();
        let key = format!("{item}:{}", attempt.map(|(child, _)| child).unwrap_or(""));
        let mut row = json!({"key":key,"commandId":command,"itemId":item,"sessionId":self.session_id(),"revision":revision,"action":action.as_str(),"status":"submitting","at":at});
        if let Some(body) = input.body() {
            row["body"] = json!(body);
        }
        if let Some((child, attempt)) = attempt {
            row["childId"] = json!(child);
            row["attempt"] = json!(attempt);
        }

        reserve(&mut rows, &row)?;
        self.set_child_receipts(raw, &Value::Array(rows), deadline)?;
        self.child_commands.active.insert(command);
        let dispatch = DispatchProof::capture(self, None)?;
        Ok(PendingChildResult {
            observed,
            input: control,
            owned_turn,
            row,
            dispatch,
        })
    }
    pub fn finish_child_result(
        &mut self,
        pending: &PendingChildResult,
        reply: &InteractiveReadResult,
        deadline: Instant,
    ) -> Result<()> {
        if pending.action() != InteractiveChildAction::ReadResult {
            return Err(Stale);
        }
        self.finish_child_control(pending, reply, deadline)
    }
    pub fn finish_child_control(
        &mut self,
        pending: &PendingChildResult,
        reply: &InteractiveReadResult,
        deadline: Instant,
    ) -> Result<()> {
        if !reply.matches_submission(
            &pending.observed,
            pending.command_id(),
            pending.control_input(),
        ) {
            return Err(Stale);
        }
        let (status, reason) = match reply.status {
            InteractiveReadStatus::Accepted => ("accepted", None),
            InteractiveReadStatus::Rejected => {
                ("rejected", Some("Muse rejected the child command."))
            }
            InteractiveReadStatus::Unconfirmed => ("unknown", Some(UNCONFIRMED)),
        };
        self.record_child_result(pending, status, reason, deadline)
    }
    pub fn abandon_child_result(
        &mut self,
        pending: &PendingChildResult,
        deadline: Instant,
    ) -> Result<()> {
        if pending.action() != InteractiveChildAction::ReadResult {
            return Err(Stale);
        }
        self.abandon_child_control(pending, deadline)
    }
    pub fn abandon_child_control(
        &mut self,
        pending: &PendingChildResult,
        deadline: Instant,
    ) -> Result<()> {
        self.record_child_result(pending, "unknown", Some(UNCONFIRMED), deadline)
    }
    // Persistence failed after the native command was admitted. Keep the
    // durable submitting row as a replay fence and expose it as uncertain.
    pub(super) fn retire_unconfirmed_child(&mut self, pending: &PendingChildResult) {
        pending.dispatch.cancel();
        self.child_commands.active.remove(pending.command_id());
    }
    fn record_child_result(
        &mut self,
        pending: &PendingChildResult,
        status: &str,
        reason: Option<&str>,
        deadline: Instant,
    ) -> Result<()> {
        if pending.observed.project() != self.project_id()
            || pending.observed.task() != self.task_id()
            || pending.observed.target().parent_session != self.session_id()
        {
            return Err(Stale);
        }
        pending.dispatch.state.store(3, Ordering::Release);
        if Instant::now() >= deadline {
            return Err(Stale);
        }
        let row = &pending.row;
        self.assert_current(deadline)?;
        let task = self.task_record()?;
        let raw = &task["childControlReceipts"];
        let mut rows = normalized(raw, &self.child_commands.active);
        resolve(&mut rows, row, status, reason)?;
        let result = Value::Array(rows);
        if &result != raw {
            self.set_child_receipts(raw, &result, deadline)?;
        }
        self.child_commands
            .active
            .remove(row["commandId"].as_str().ok_or(Unsupported)?);
        Ok(())
    }
}

#[cfg(test)]
pub(super) fn fixture_child_ledger(
    session: &mut OrdinaryMspSession,
    peer: &InteractiveMspSession,
    deadline: impl Fn() -> Instant,
) {
    assert!(session
        .begin_child_control(
            peer,
            "parent-item",
            7,
            InteractiveChildAction::Stop,
            deadline()
        )
        .is_err());
    let closing = session
        .begin_child_control(
            peer,
            "parent-item",
            7,
            InteractiveChildAction::Close,
            deadline(),
        )
        .unwrap();
    assert_eq!(closing.action(), InteractiveChildAction::Close);
    assert_eq!(session.abandon_child_result(&closing, deadline()), Err(Stale));
    let reply = peer.control_admitted(&closing, deadline()).unwrap();
    assert_eq!(
        session.finish_child_result(&closing, &reply, deadline()),
        Err(Stale)
    );
    session
        .finish_child_control(&closing, &reply, deadline())
        .unwrap();
    assert!(peer.control_admitted(&closing, deadline()).is_err());
    for (item,action) in [("run-item",InteractiveChildAction::Interrupt),("start-item",InteractiveChildAction::Stop),("second-result",InteractiveChildAction::Close),("public-result",InteractiveChildAction::ReadResult)]{
        super::public_child::fixture(session,peer,item,ChildControlInput::Action(action));
    }
    let mut commands = Vec::new();
    for expected in ["accepted", "unknown"] {
        let pending = session
            .begin_child_result(peer, "parent-item", 7, deadline())
            .unwrap();
        assert!(uuid_v7(pending.command_id()));
        commands.push(pending.command_id().to_owned());
        assert_eq!(
            session
                .child_receipts(deadline())
                .unwrap()
                .last()
                .unwrap()
                .status,
            "submitting"
        );
        assert!(session
            .begin_child_result(peer, "parent-item", 7, deadline())
            .is_err());
        let reply = peer.control_admitted(&pending, deadline()).unwrap();
        if expected == "accepted" {
            session.abandon_child_result(&pending, deadline()).unwrap();
            assert!(session
                .begin_child_result(peer, "parent-item", 7, deadline())
                .is_err());
            let mut changed = reply.clone();
            changed.revision += 1;
            assert_eq!(
                session.finish_child_result(&pending, &changed, deadline()),
                Err(Stale)
            );
        }
        session
            .finish_child_result(&pending, &reply, deadline())
            .unwrap();
        session
            .finish_child_result(&pending, &reply, deadline())
            .unwrap();
        assert_eq!(
            session
                .child_receipts(deadline())
                .unwrap()
                .last()
                .unwrap()
                .status,
            expected
        );
    }
    assert_ne!(commands[0], commands[1]);
    let legacy = session.task_record().unwrap()["childControlReceipts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["commandId"] == "legacy-command")
        .unwrap()
        .clone();
    assert_eq!(legacy["legacyTag"], "keep");
    assert_eq!(legacy["body"], "Original retained note");
    let rows = normalized(
        &json!([false,{"commandId":"older","itemId":"old","action":"stop","status":"submitting","opaque":1}]),
        &BTreeSet::new(),
    );
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["reason"], RESTARTED);
    assert_eq!(rows[0]["opaque"], 1);
    persisted_restart_fence_fixture(session, deadline());
}

// Exercise the same SQLite write and retained-session snapshot used on reconnect.
// This fixture restores the ledger afterward so other cold-session assertions
// continue to inspect their original source.
#[cfg(test)]
pub(super) fn persisted_restart_fence_fixture(session: &mut OrdinaryMspSession, deadline: Instant) {
    let original = session.task_record().unwrap()["childControlReceipts"].clone();
    let parent = session.session_id().to_owned();
    for status in ["submitting", "unknown"] {
        let receipt = json!({
            "commandId":"interrupted-fixture", "sessionId":parent,
            "itemId":"fixture-item", "childId":"fixture-child",
            "attempt":1, "action":"retry", "status":status
        });
        session.set_child_receipts(&original, &json!([receipt]), deadline).unwrap();
        let source = &session.source;
        let persisted = source.transaction.as_ref().unwrap().with_read(
            &source.roots, deadline, |owners| {
                let (_, _, _, basis) = read_closed_db(&source.roots, deadline, |db| {
                    snapshot_for(db, &source.project, &source.task, SessionKind::RetainedMsp, owners)
                })?;
                Ok(basis)
            },
        ).unwrap();
        assert_eq!(persisted.prior.as_ref().unwrap().id, parent);
        let task: Value = serde_json::from_str(&persisted.task).unwrap();
        // A new controller has no in-flight command IDs.
        let mut restored = normalized(&task["childControlReceipts"], &BTreeSet::new());
        assert_eq!(restored[0]["status"], "unknown");
        assert_eq!(restored[0]["sessionId"], parent);
        let mut retry = json!({
            "commandId":"new-fixture-command", "sessionId":parent,
            "itemId":"fixture-item", "childId":"fixture-child",
            "attempt":2, "action":"retry", "status":"submitting"
        });
        assert_eq!(reserve(&mut restored, &retry), Err(Stale));
        retry["childId"] = json!("different-child");
        assert!(reserve(&mut restored, &retry).is_ok());
        let current = session.task_record().unwrap()["childControlReceipts"].clone();
        session.set_child_receipts(&current, &original, deadline).unwrap();
    }
}
