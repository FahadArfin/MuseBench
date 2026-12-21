use super::retained_grant::{self, envelope, error, new_id, rejected, reply, Exchange};
use super::*;
use crate::process::{
    InteractiveMspSession, InteractivePendingReceipt, PendingResponseAction, ProcessError,
    ReviewedInteractiveRequest,
};
use musebench_core::ordinary_code_protocol::{MutationReceipt, OrdinaryCodeRuntimeInputEvidence};
use std::collections::BTreeMap;

const GRANT: &str = "code.ordinary.retained.input.v1";
const INPUT: &str = "code.runtime.input";
const METHODS: [&str; 2] = ["hello", INPUT];

#[derive(Default)]
pub(super) struct InputGrantState {
    seen: BTreeSet<String>,
    responses: BTreeMap<String, Arc<PendingInteractiveResponse>>,
}
impl OrdinaryMspSession {
    /// Notify Muse of focus without reserving a response or issuing a mutation receipt.
    pub fn engage_pending_input(
        &self,
        peer: &InteractiveMspSession,
        target: &ReviewedInteractiveRequest,
        deadline: Instant,
    ) -> Exchange<()> {
        if self.needs_recovery()
            || target.root_turn_id().is_none()
            || self.owned_active_turn_id() != target.root_turn_id()
            || !peer.owns_request(target)
            || self
                .input_grant_state
                .responses
                .values()
                .any(|p| p.reviewed_target().same(target))
        {
            return Err(ProcessError::Rejected);
        }
        retained_grant::current(self, peer, deadline)?;
        // An acknowledged or interrupted submission may outlive its actor.
        // Respect the same session/input lock that protects a new response.
        let task = self.task_record().map_err(rejected)?;
        if let Some(rows) = task.get("inputReceipts") {
            let rows = rows.as_array().ok_or(ProcessError::Rejected)?;
            if rows.iter().any(|row| {
                row["sessionId"] == target.session_id()
                    && row["userInputId"] == target.request_id()
                    && row["status"] != "rejected"
            }) {
                return Err(ProcessError::Rejected);
            }
        }
        peer.engage_pending_input(target, deadline)
    }

    pub fn hold_pending_response(
        &mut self,
        peer: &InteractiveMspSession,
        target: &ReviewedInteractiveRequest,
        action: PendingResponseAction,
        deadline: Instant,
    ) -> Result<Arc<PendingInteractiveResponse>> {
        if self.input_grant_state.responses.len() >= 128 {
            return Err(Unsupported);
        }
        let pending = Arc::new(self.begin_pending_response(peer, target, action, deadline)?);
        self.input_grant_state
            .responses
            .insert(pending.command_id().to_owned(), pending.clone());
        Ok(pending)
    }
    pub fn record_pending_event(
        &mut self,
        r: &InteractivePendingReceipt,
        deadline: Instant,
    ) -> Result<bool> {
        let Some(ticket) = self
            .input_grant_state
            .responses
            .get(r.command_id())
            .cloned()
        else {
            return Ok(false);
        };
        self.finish_pending_response(&ticket, r, deadline)?;
        if matches!(r.status(), "rejected" | "settled") {
            self.input_grant_state.responses.remove(r.command_id());
        }
        Ok(true)
    }
    /// Bound to the question and exact response already reviewed by the user.
    /// A later pending request may still use the original individually targeted
    /// UI, but is outside the public method's first-pending-request contract.
    pub fn retained_input<'a>(
        &'a mut self,
        peer: &'a InteractiveMspSession,
        review: &ReviewedInteractiveRequest,
        action: &PendingResponseAction,
        deadline: Instant,
    ) -> Exchange<Option<RetainedCodeInput<'a>>> {
        if !matches!(
            action,
            PendingResponseAction::Answer { .. } | PendingResponseAction::CancelInput
        ) || !review.allows(action)
            || self.needs_recovery()
            || self.owned_active_turn_id() != review.root_turn_id() || review.root_turn_id().is_none()
        {
            return Err(ProcessError::Rejected);
        }
        retained_grant::current(self, peer, deadline)?;
        let Some(first) = peer.primary_request(review, deadline)? else {
            return Ok(None);
        };
        Ok(Some(RetainedCodeInput {
            saved: self,
            peer,
            review: first,
            action: action.clone(),
            negotiated: false,
            spent: false,
            observed: None,
        }))
    }
}
pub struct RetainedCodeInput<'a> {
    saved: &'a mut OrdinaryMspSession,
    peer: &'a InteractiveMspSession,
    review: ReviewedInteractiveRequest,
    action: PendingResponseAction,
    negotiated: bool,
    spent: bool,
    observed: Option<InteractivePendingReceipt>,
}
impl RetainedCodeInput<'_> {
    pub fn generation(&self) -> &str {
        &self.saved.opening_command
    }
    pub fn selection(&self) -> String {
        format!("{}:0", self.generation())
    }
    fn params(&self) -> Value {
        let mut p = json!({"target":{"projectId":self.review.project(),"taskId":self.review.task()},"expected":{"selection":self.selection()},
           "taskId":self.review.task(),"sessionId":self.review.session_id(),"turnId":self.review.turn_id(),
           "userInputId":self.review.request_id(),"revision":self.review.revision(),
           "operation":if matches!(self.action,PendingResponseAction::CancelInput){"cancel"}else{"answer"}});
        if let Some(a) = self.action.submitted_answers() {
            p["answers"] = a;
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
        let mut receipt = json!({"operationId":wire["requestId"],"method":INPUT,"target":wire["params"]["target"],
            "stateRevision":self.saved.source.epoch.to_string(),"outcome":outcome});
        if let Some(v) = value {
            receipt["value"] = v;
        }
        if let Some((code, msg)) = reason {
            receipt["error"] = json!({"code":code,"message":msg});
        }
        serde_json::from_value::<MutationReceipt<OrdinaryCodeRuntimeInputEvidence>>(
            receipt.clone(),
        )
        .map_err(rejected)?;
        Ok(reply(wire, receipt))
    }
    pub fn request(&mut self, wire: &Value, deadline: Instant) -> Exchange<Value> {
        let method = retained_grant::begin(
            &self.saved.opening_command,
            &mut self.saved.input_grant_state.seen,
            wire,
        )?;
        if method == "hello" {
            retained_grant::current(self.saved, self.peer, deadline)?;
            self.negotiated = wire["params"] == json!({"capabilities":[GRANT]});
            return if self.negotiated {
                Ok(reply(
                    wire,
                    retained_grant::hello(self.generation(), GRANT, &METHODS, false),
                ))
            } else {
                Ok(error(
                    wire,
                    "unavailable",
                    "This question response grant was not negotiated.",
                ))
            };
        }
        if !self.negotiated || method != INPUT {
            return Ok(error(
                wire,
                "unavailable",
                "This request is outside the reviewed question response grant.",
            ));
        }
        let mut offered = wire["params"].clone();
        if matches!(self.action, PendingResponseAction::CancelInput)
            && offered["answers"] == json!([])
        {
            offered
                .as_object_mut()
                .ok_or(ProcessError::Rejected)?
                .remove("answers");
        }
        if self.spent
            || offered != self.params()
            || retained_grant::current(self.saved, self.peer, deadline).is_err()
            || self.peer.primary_request(&self.review, deadline)?.is_none()
        {
            return self.result(
                wire,
                "rejected",
                None,
                Some(("stale", "The reviewed native question or response changed.")),
            );
        }
        self.spent = true;
        let pending = match self.saved.hold_pending_response(
            self.peer,
            &self.review,
            self.action.clone(),
            deadline,
        ) {
            Ok(ticket) => ticket,
            Err(_) => {
                return self.result(
                    wire,
                    "rejected",
                    None,
                    Some((
                        "stale",
                        "The response was already recorded or the selected chat changed.",
                    )),
                )
            }
        };
        let outcome = self.peer.respond_admitted(&pending, deadline);
        let reply = match outcome {
            Ok(r) => r,
            Err(_) => {
                self.saved
                    .abandon_pending_response(&pending, deadline)
                    .map_err(rejected)?;
                return self.result(
                    wire,
                    "unknown",
                    None,
                    Some(("unknown", "The native response could not be confirmed.")),
                );
            }
        };
        self.saved
            .record_pending_event(&reply, deadline)
            .map_err(rejected)?;
        let status = reply.status();
        self.observed = Some(reply);
        if status == "accepted" {
            let p = &wire["params"];
            return self.result(wire,"applied",Some(json!({"taskId":p["taskId"],"commandId":pending.command_id(),"sessionId":p["sessionId"],
                "userInputId":p["userInputId"],"turnId":p["turnId"],"operation":p["operation"],"status":"accepted"})),None);
        }
        if status == "rejected" {
            return self.result(
                wire,
                "rejected",
                None,
                Some(("unavailable", "Muse rejected this question response.")),
            );
        }
        // The original public postcondition requires a live accepted inputResponse.
        // A settlement that already superseded the ACK remains durable in the
        // task but cannot be presented as this particular public postimage.
        self.result(
            wire,
            "unknown",
            None,
            Some(("unknown", "There was no current accepted response receipt.")),
        )
    }
    pub fn submit(mut self, deadline: Instant) -> Exchange<Option<InteractivePendingReceipt>> {
        self.request(
            &envelope(
                self.generation(),
                &new_id()?,
                "hello",
                json!({"capabilities":[GRANT]}),
            ),
            deadline,
        )?;
        let result = self.request(
            &envelope(self.generation(), &new_id()?, INPUT, self.params()),
            deadline,
        )?;
        if result["result"]["outcome"] == "rejected" && self.observed.is_none() {
            return Err(ProcessError::Rejected);
        }
        Ok(self.observed)
    }
}

#[cfg(test)]
pub(super) fn fixture(
    saved: &mut OrdinaryMspSession,
    peer: &InteractiveMspSession,
    review: &ReviewedInteractiveRequest,
    action: &PendingResponseAction,
) -> String {
    use std::{
        io::{BufRead, BufReader, Write},
        process::{Command, Stdio},
    };
    let until = || Instant::now() + std::time::Duration::from_secs(8);
    let mut issued = saved
        .retained_input(peer, review, action, until())
        .unwrap()
        .unwrap();
    let mut child = Command::new("node")
        .arg(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../../test/fixtures/native-retained-input-client.mjs"),
        )
        .args([issued.generation(), &issued.params().to_string()])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut frames = 0;
    let mut command = None;
    for line in BufReader::new(child.stdout.take().unwrap()).lines() {
        let line = line.unwrap();
        assert!(line.len() < 16384 && frames < 8);
        let wire: Value = serde_json::from_str(&line).unwrap();
        let result = if wire == json!({"fixture":"read-saved-receipt"}) {
            issued.saved.assert_current(until()).unwrap();
            let task = issued.saved.task_record().unwrap();
            let row = task["inputReceipts"]
                .as_array()
                .unwrap()
                .iter()
                .find(|r| {
                    r["sessionId"] == review.session_id() && r["userInputId"] == review.request_id()
                })
                .unwrap();
            command = Some(row["commandId"].as_str().unwrap().to_owned());
            row.clone()
        } else {
            issued.request(&wire, until()).unwrap()
        };
        serde_json::to_writer(&mut stdin, &result).unwrap();
        writeln!(stdin).unwrap();
        stdin.flush().unwrap();
        frames += 1;
    }
    assert!(child.wait().unwrap().success());
    assert_eq!(frames, 5);
    command.unwrap()
}
