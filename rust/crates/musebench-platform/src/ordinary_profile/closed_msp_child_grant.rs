use super::retained_grant::{self, envelope, error, new_id, rejected, reply, Exchange};
use super::*;
use crate::process::{
    ChildControlInput, InteractiveChildAction, InteractiveMspSession, InteractiveReadResult,
    InteractiveReadStatus, ProcessError, ReviewedInteractiveChild,
};
use musebench_core::ordinary_code_protocol::{
    MutationReceipt, OrdinaryCodeChildRetryEvidence, OrdinaryCodeChildSendEvidence,
};
use std::collections::BTreeMap;

const GRANT: &str = "code.ordinary.retained.child-control.v1";
fn method(action: InteractiveChildAction) -> &'static str {
    use InteractiveChildAction::*;
    match action {
        SendMessage => "code.child.send",
        FollowupTask => "code.child.followup",
        ReadResult => "code.child.readResult",
        Stop => "code.child.stop",
        Close => "code.child.close",
        Interrupt => "code.child.interrupt",
        Reopen => "code.child.reopen",
        Retry => "code.child.retry",
        Skip => "code.child.skip",
    }
}
#[derive(Default)]
pub(super) struct ChildGrantState {
    seen: BTreeSet<String>,
    pending: BTreeMap<String, Arc<PendingChildResult>>,
}
impl OrdinaryMspSession {
    pub fn hold_child_control(
        &mut self,
        peer: &InteractiveMspSession,
        item: &str,
        revision: u64,
        input: ChildControlInput,
        until: Instant,
    ) -> Result<Arc<PendingChildResult>> {
        if self.child_grant_state.pending.len() >= 128 {
            return Err(Unsupported);
        }
        let ticket = Arc::new(self.begin_child_submission(peer, item, revision, input, until)?);
        self.child_grant_state
            .pending
            .insert(ticket.command_id().to_owned(), ticket.clone());
        Ok(ticket)
    }
    pub fn record_child_event(
        &mut self,
        r: &InteractiveReadResult,
        until: Instant,
    ) -> Result<bool> {
        let Some(ticket) = self.child_grant_state.pending.get(&r.command_id).cloned() else {
            return Ok(false);
        };
        self.finish_child_control(&ticket, r, until)?;
        // A late acknowledgement can still resolve a persisted unknown receipt.
        if r.status != InteractiveReadStatus::Unconfirmed {
            self.child_grant_state.pending.remove(&r.command_id);
        }
        Ok(true)
    }
    fn retire_pending_child(&mut self, pending: &PendingChildResult) {
        self.retire_unconfirmed_child(pending);
        self.child_grant_state.pending.remove(pending.command_id());
    }
    pub fn retained_child_submission<'a>(
        &'a mut self,
        peer: &'a InteractiveMspSession,
        item: &str,
        revision: u64,
        input: ChildControlInput,
        until: Instant,
    ) -> Exchange<RetainedChildControl<'a>> {
        let name = method(input.action());
        retained_grant::current(self, peer, until)?;
        let target = peer.reviewed_child(item, revision, until)?;
        if self.needs_recovery()
            || target.project() != self.project_id()
            || target.task() != self.task_id()
            || target.target().parent_session != self.session_id()
            || input.requires_owned_turn()
                && (self.owned_active_turn_id().is_none()
                    || self.owned_active_turn_id() != target.target().turn_id.as_deref())
            || !target.target().allows_control(&input)
        {
            return Err(ProcessError::Rejected);
        }
        Ok(RetainedChildControl {
            saved: self,
            peer,
            target,
            input,
            method: name,
            negotiated: false,
            spent: false,
            observed: None,
            #[cfg(test)]
            fail_record_deadline: false,
        })
    }
}
/// A one-use capability minted for one reviewed action and one native child revision.
pub struct RetainedChildControl<'a> {
    saved: &'a mut OrdinaryMspSession,
    peer: &'a InteractiveMspSession,
    target: ReviewedInteractiveChild,
    input: ChildControlInput,
    method: &'static str,
    negotiated: bool,
    spent: bool,
    observed: Option<InteractiveReadStatus>,
    #[cfg(test)]
    fail_record_deadline: bool,
}
impl RetainedChildControl<'_> {
    pub fn generation(&self) -> &str {
        &self.saved.opening_command
    }
    pub fn selection(&self) -> String {
        format!("{}:0", self.generation())
    }
    fn params(&self) -> Value {
        let t = self.target.target();
        let mut p = json!({"target":{"projectId":self.target.project(),"taskId":self.target.task()},"expected":{"selection":self.selection()},
            "taskId":self.target.task(),"sessionId":t.parent_session,"itemId":t.item_id,"revision":t.revision});
        if let Some(body) = self.input.body() {
            p["body"] = json!(body);
        }
        if let Some((child, attempt)) = self.input.workflow_attempt() {
            p["childId"] = json!(child);
            p["attempt"] = json!(attempt);
        }
        p
    }
    fn result(
        &self,
        wire: &Value,
        outcome: &str,
        value: Option<Value>,
        reason: Option<(&str, &str)>,
    ) -> Exchange<Value> {
        let mut receipt = json!({"operationId":wire["requestId"],"method":self.method,"target":wire["params"]["target"],
            "stateRevision":self.saved.source.epoch.to_string(),"outcome":outcome});
        if let Some(v) = value {
            receipt["value"] = v;
        }
        if let Some((code, msg)) = reason {
            receipt["error"] = json!({"code":code,"message":msg});
        }
        if self.input.workflow_attempt().is_some() {
            serde_json::from_value::<MutationReceipt<OrdinaryCodeChildRetryEvidence>>(
                receipt.clone(),
            )
            .map_err(rejected)?;
        } else {
            serde_json::from_value::<MutationReceipt<OrdinaryCodeChildSendEvidence>>(
                receipt.clone(),
            )
            .map_err(rejected)?;
        }
        Ok(reply(wire, receipt))
    }
    pub fn request(&mut self, wire: &Value, until: Instant) -> Exchange<Value> {
        let m = retained_grant::begin(
            &self.saved.opening_command,
            &mut self.saved.child_grant_state.seen,
            wire,
        )?;
        if m == "hello" {
            retained_grant::current(self.saved, self.peer, until)?;
            self.negotiated = wire["params"] == json!({"capabilities":[GRANT]});
            return if self.negotiated {
                Ok(reply(
                    wire,
                    retained_grant::hello(self.generation(), GRANT, &["hello", self.method], false),
                ))
            } else {
                Ok(error(
                    wire,
                    "unavailable",
                    "This child command grant was not negotiated.",
                ))
            };
        }
        if !self.negotiated || m != self.method {
            return Ok(error(
                wire,
                "unavailable",
                "This request is outside the reviewed child command grant.",
            ));
        }
        let t = self.target.target();
        if self.spent
            || wire["params"] != self.params()
            || retained_grant::current(self.saved, self.peer, until).is_err()
            || !self
                .peer
                .reviewed_child(&t.item_id, t.revision, until)
                .is_ok_and(|r| r.target() == t)
        {
            return self.result(
                wire,
                "rejected",
                None,
                Some((
                    "stale",
                    "The selected child or its reviewed action changed.",
                )),
            );
        }
        self.spent = true;
        let pending = match self.saved.hold_child_control(
            self.peer,
            &t.item_id,
            t.revision,
            self.input.clone(),
            until,
        ) {
            Ok(p) => p,
            Err(_) => {
                return self.result(
                    wire,
                    "rejected",
                    None,
                    Some((
                        "stale",
                        "This child command is already recorded or has changed.",
                    )),
                )
            }
        };
        if pending.reviewed_target().target() != t {
            // The durable reservation may already exist even if abandonment
            // cannot be recorded. Preserve its replay fence and retire the
            // in-memory ticket in either case.
            let _ = self.saved.abandon_child_control(&pending, until);
            self.saved.retire_pending_child(&pending);
            return self.result(
                wire,
                "unknown",
                None,
                Some((
                    "unknown",
                    "The saved child revision changed during admission.",
                )),
            );
        }
        let native = match self.peer.control_admitted(&pending, until) {
            Ok(r) => r,
            Err(_) => {
                // Admission may already have reached the child. Even if
                // recording the abandonment fails, the outcome is uncertain.
                let _ = self.saved.abandon_child_control(&pending, until);
                self.saved.retire_pending_child(&pending);
                return self.result(
                    wire,
                    "unknown",
                    None,
                    Some((
                        "unknown",
                        "The native child command could not be confirmed.",
                    )),
                );
            }
        };
        // The command has already reached the native peer. A failed or missing
        // persistence record cannot safely be reported as a rejection: the
        // action may have taken effect and must not be blindly retried.
        #[cfg(test)]
        let record_until = if self.fail_record_deadline { Instant::now() } else { until };
        #[cfg(not(test))]
        let record_until = until;
        if !matches!(self.saved.record_child_event(&native, record_until), Ok(true)) {
            self.saved.retire_pending_child(&pending);
            return self.result(
                wire,
                "unknown",
                None,
                Some(("unknown", "The child command was sent, but its saved result could not be confirmed.")),
            );
        }
        self.observed = Some(native.status.clone());
        match native.status {
            InteractiveReadStatus::Accepted => {
                let mut value = json!({"taskId":self.saved.task_id(),"commandId":pending.command_id(),"sessionId":t.parent_session,
                    "itemId":t.item_id,"revision":t.revision,"action":self.input.action().as_str(),"status":"accepted"});
                if let Some((child, attempt)) = self.input.workflow_attempt() {
                    value["childId"] = json!(child);
                    value["attempt"] = json!(attempt);
                }
                self.result(wire, "applied", Some(value), None)
            }
            InteractiveReadStatus::Rejected => self.result(
                wire,
                "rejected",
                None,
                Some(("unavailable", "Muse rejected the child command.")),
            ),
            InteractiveReadStatus::Unconfirmed => self.result(
                wire,
                "unknown",
                None,
                Some((
                    "unknown",
                    "The native child command could not be confirmed.",
                )),
            ),
        }
    }
    pub fn submit(mut self, until: Instant) -> Exchange<InteractiveReadStatus> {
        self.request(
            &envelope(
                self.generation(),
                &new_id()?,
                "hello",
                json!({"capabilities":[GRANT]}),
            ),
            until,
        )?;
        let result = self.request(
            &envelope(self.generation(), &new_id()?, self.method, self.params()),
            until,
        )?;
        if result["result"]["outcome"] == "rejected" && self.observed.is_none() {
            return Err(ProcessError::Rejected);
        }
        Ok(self.observed.unwrap_or(InteractiveReadStatus::Unconfirmed))
    }
}

#[cfg(test)]
pub(super) fn fixture(
    saved: &mut OrdinaryMspSession,
    peer: &InteractiveMspSession,
    item: &str,
    input: ChildControlInput,
) {
    use std::{
        io::{BufRead, BufReader, Write},
        process::{Command, Stdio},
    };
    let until = || Instant::now() + std::time::Duration::from_secs(8);
    let action = input.action();
    let mut issued = saved
        .retained_child_submission(peer, item, 7, input, until())
        .unwrap();
    let mut child = Command::new("node")
        .arg(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../../test/fixtures/native-retained-child-control-client.mjs"),
        )
        .args([
            issued.generation(),
            action.as_str(),
            &issued.params().to_string(),
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut frames = 0;
    for line in BufReader::new(child.stdout.take().unwrap()).lines() {
        let line = line.unwrap();
        assert!(line.len() < 8192 && frames < 8);
        let wire: Value = serde_json::from_str(&line).unwrap();
        let response = if wire == json!({"fixture":"read-saved-receipt"}) {
            issued.saved.assert_current(until()).unwrap();
            let task = issued.saved.task_record().unwrap();
            task["childControlReceipts"]
                .as_array()
                .unwrap()
                .iter()
                .rev()
                .find(|r| r["itemId"] == item && r["action"] == action.as_str())
                .unwrap()
                .clone()
        } else {
            issued.request(&wire, until()).unwrap_or_else(|e| {
                panic!("{} {} returned {e:?}", action.as_str(), wire["requestId"])
            })
        };
        serde_json::to_writer(&mut stdin, &response).unwrap();
        writeln!(stdin).unwrap();
        stdin.flush().unwrap();
        frames += 1;
    }
    assert!(child.wait().unwrap().success());
    assert_eq!(frames, 5);
}

// Exercise the real admission and persistence path with a deadline expiring
// only after native submission. The durable submitting receipt must fence replay.
#[cfg(test)]
pub(super) fn fixture_post_admission_failure(
    saved: &mut OrdinaryMspSession,
    peer: &InteractiveMspSession,
) {
    let until = || Instant::now() + std::time::Duration::from_secs(10);
    let input = ChildControlInput::Action(InteractiveChildAction::ReadResult);
    let mut issued = saved
        .retained_child_submission(peer, "public-result", 7, input.clone(), until())
        .unwrap();
    issued.request(
        &envelope(issued.generation(), &new_id().unwrap(), "hello",
            json!({"capabilities":[GRANT]})), until(),
    ).unwrap();
    issued.fail_record_deadline = true;
    let wire = envelope(issued.generation(), &new_id().unwrap(), issued.method, issued.params());
    let result = issued.request(&wire, until()).unwrap();
    assert_eq!(result["result"]["outcome"], "unknown");
    assert!(issued.observed.is_none());
    drop(issued);
    let receipt = saved.child_receipts(until()).unwrap().into_iter()
        .rev().find(|r| r.item_id == "public-result" && r.status == "unknown").expect("uncertain receipt");
    assert!(saved.task_record().unwrap()["childControlReceipts"].as_array().unwrap()
        .iter().any(|r| r["commandId"] == receipt.command_id && r["status"] == "submitting"));
    assert!(!receipt.command_id.is_empty());
    assert!(saved.begin_child_submission(peer, "public-result", 7, input, until()).is_err());
}
