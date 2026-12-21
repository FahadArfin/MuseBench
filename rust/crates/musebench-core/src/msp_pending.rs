//! Correlate bounded native request redelivery with the verified running parent.
//! A restored pointer is only an indication to wait; it cannot authorize a response.
#[path = "msp_pending_prompt.rs"]
mod prompt;
use crate::msp_handshake::Error;
pub use prompt::*;
use serde_json::{json, Value};
use std::collections::{BTreeSet, HashSet};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PendingReview {
    pub request: PendingRequest,
    pub original_prompt: Value,
}
struct Record {
    review: PendingReview,
    raw: Value,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RequestSettlement {
    pub session_id: String,
    pub request_id: String,
    pub command_id: Option<String>,
    pub outcome: String,
    pub confirmed_answers: Option<Value>,
    pub approval: bool,
}
#[derive(Clone, Debug)]
pub struct ResponseSubmission {
    pub(crate) method: &'static str,
    pub(crate) params: Value,
    command_id: String,
    request_id: String,
}
impl ResponseSubmission {
    pub fn method(&self) -> &'static str {
        self.method
    }
    pub(crate) fn classify(&self, reply: &Value) -> &'static str {
        if reply.get("result").is_some() == reply.get("error").is_some() {
            return "unknown";
        }
        if let Some(err) = reply.get("error") {
            return if self.method.starts_with("userInput/")
                && err["code"] == -32057
                && err["message"].is_string() && err["data"]["kind"].is_string()
            {
                "rejected"
            } else {
                "unknown"
            };
        }
        let r = &reply["result"];
        if r["commandId"] != self.command_id || r["status"] != "accepted" {
            return "unknown";
        }
        if self.method == "approval/decide" {
            if r["approvalId"] != self.request_id || !r["terminal"].is_boolean() {
                return "unknown";
            }
        } else if r["userInputId"] != self.request_id {
            return "unknown";
        }
        "accepted"
    }
}
pub struct PendingState {
    session: String,
    active: Option<String>,
    awaiting: BTreeSet<(bool, String)>,
    records: Vec<Record>,
    settled: HashSet<(bool, String)>,
    attempts: HashSet<(bool, String, u64)>,
    commands: HashSet<String>,
    pub generation: u64,
}
impl PendingState {
    pub fn restored(
        session: &str,
        active: Option<&str>,
        pointers: &[Value],
    ) -> Result<Self, Error> {
        if pointers.len() > 32 {
            return Err(Error::Capacity);
        }
        let mut state = Self {
            session: session.into(),
            active: active.map(str::to_owned),
            awaiting: Default::default(),
            records: Vec::new(),
            settled: Default::default(),
            attempts: Default::default(),
            commands: Default::default(),
            generation: 0,
        };
        for p in pointers {
            let approval = match p["kind"].as_str() {
                Some("approval") => true,
                Some("userInput") => false,
                _ => return Err(Error::Protocol),
            };
            let field = if approval {
                "approvalId"
            } else {
                "userInputId"
            };
            state
                .awaiting
                .insert((approval, prompt::id(&p[field], 200)?.into()));
        }
        if state.active.is_none() && !state.awaiting.is_empty() {
            return Err(Error::State);
        }
        Ok(state)
    }
    pub fn active_turn(&self) -> Option<&str> {
        self.active.as_deref()
    }
    pub fn session_id(&self) -> &str {
        &self.session
    }
    pub fn has_pending(&self) -> bool {
        self.active.is_some() && (!self.records.is_empty() || !self.awaiting.is_empty())
    }
    pub fn finish_observed_turn(&mut self, params: &Value) -> Result<(), Error> {
        if params["sessionId"] != self.session
            || self.active.is_none()
            || params["turnId"].as_str() != self.active_turn()
            || !matches!(
                params["terminal"].as_str(),
                Some("completed" | "failed" | "cancelled")
            )
        {
            return Err(Error::Protocol);
        }
        self.active = None;
        // Completed turns expose no actionable prompts. Keep the private
        // bounded record long enough to verify a late settlement's answers.
        self.awaiting.clear();
        self.generation += 1;
        Ok(())
    }
    pub fn awaiting(&self) -> usize {
        self.awaiting.len()
    }
    pub fn reviews(&self) -> impl Iterator<Item = &PendingReview> {
        self.records
            .iter()
            .filter(|_| self.active.is_some())
            .map(|v| &v.review)
    }
    pub fn handles(method: &str) -> bool {
        matches!(
            method,
            "approval/request"
                | "approval/requested"
                | "approval/updated"
                | "approval/resolved"
                | "userInput/request"
                | "userInput/requested"
                | "userInput/settled"
        )
    }
    pub fn receive(
        &mut self,
        method: &str,
        params: &Value,
    ) -> Result<Option<RequestSettlement>, Error> {
        if !Self::handles(method) || !params.is_object() || params["sessionId"] != self.session {
            return Err(Error::Protocol);
        }
        let approval = method.starts_with("approval/");
        let rid = prompt::id(
            &params[if approval {
                "approvalId"
            } else {
                "userInputId"
            }],
            200,
        )?
        .to_owned();
        let key = (approval, rid.clone());
        let pos = self.records.iter().position(|r| {
            r.review.request.request_id == rid
                && matches!(r.review.request.body, PendingRequestBody::Approval(_)) == approval
        });
        if matches!(method, "approval/resolved" | "userInput/settled") {
            if self.settled.len() >= 4096 && !self.settled.contains(&key) {
                return Err(Error::Capacity);
            }
            if self.settled.contains(&key) {
                return Ok(None);
            }
            // A malformed terminal event must not consume the live request or
            // suppress a later valid settlement for the same identifier.
            let outcome =
                prompt::id(&params[if approval { "decision" } else { "outcome" }], 80)?.to_owned();
            self.settled.insert(key.clone());
            self.awaiting.remove(&key);
            let record = pos.map(|i| self.records.remove(i));
            self.generation += 1;
            let command_id = params
                .get("decidedByCommandId")
                .and_then(Value::as_str)
                .filter(|s| crate::msp_open::valid_command_id(s))
                .map(str::to_owned);
            let confirmed_answers = record.as_ref().and_then(|record| {
                let PendingRequestBody::Input(questions) = &record.review.request.body else {
                    return None;
                };
                if outcome != "answered" {
                    return None;
                }
                let answers: Vec<InputAnswer> =
                    serde_json::from_value(params.get("answers")?.clone()).ok()?;
                prompt::validate_answers(questions, &answers).ok()?;
                serde_json::to_value(answers).ok()
            });
            return Ok(Some(RequestSettlement {
                session_id: self.session.clone(),
                request_id: rid,
                command_id,
                outcome,
                confirmed_answers,
                approval,
            }));
        }
        if self.settled.contains(&key) {
            return Ok(None);
        }
        if method == "approval/updated" && pos.is_none() {
            return Ok(None);
        }
        let active = self.active.as_deref().ok_or(Error::State)?;
        let mut raw = if let Some(i) = pos.filter(|_| method == "approval/updated") {
            self.records[i].raw.clone()
        } else {
            json!({})
        };
        let object = raw.as_object_mut().ok_or(Error::Protocol)?;
        object.extend(params.as_object().ok_or(Error::Protocol)?.clone());
        if raw["turnId"] != active {
            return Err(Error::Protocol);
        }
        let bytes = serde_json::to_vec(&raw).map_err(|_| Error::Protocol)?;
        if bytes.len() > 262144 {
            return Err(Error::Capacity);
        }
        let body = if approval {
            PendingRequestBody::Approval(prompt::approval(&raw)?)
        } else {
            PendingRequestBody::Input(prompt::questions(&raw)?)
        };
        if let Some(i) = pos {
            let old = &self.records[i];
            if let (PendingRequestBody::Approval(previous), PendingRequestBody::Approval(now)) =
                (&old.review.request.body, &body)
            {
                if now.source_index < previous.source_index {
                    return Ok(None);
                }
            }
            if serde_json::to_vec(&old.raw).map_err(|_| Error::Protocol)? == bytes {
                return Ok(None);
            }
        } else if self.records.len() >= 32 {
            return Err(Error::Capacity);
        }
        self.generation += 1;
        let request = PendingRequest {
            session_id: self.session.clone(),
            turn_id: active.into(),
            request_id: rid.clone(),
            revision: self.generation,
            body,
        };
        let original_prompt = if approval {
            json!({"kind":"approval","sessionId":self.session,"turnId":active,"approvalId":rid,"currentRequirementId":raw["currentRequirementId"]})
        } else {
            json!({"kind":"input","sessionId":self.session,"turnId":active,"userInputId":rid,"questions":raw["questions"]})
        };
        let record = Record {
            review: PendingReview {
                request,
                original_prompt,
            },
            raw,
        };
        match pos {
            Some(i) => self.records[i] = record,
            None => self.records.push(record),
        }
        self.awaiting.remove(&key);
        Ok(None)
    }
    pub fn prepare(
        &mut self,
        review: &PendingRequest,
        action: &PendingResponseAction,
        command: &str,
    ) -> Result<ResponseSubmission, Error> {
        if !crate::msp_open::valid_command_id(command)
            || self.commands.contains(command)
            || self.active.as_deref() != Some(review.turn_id.as_str())
            || !review.allows(action)
        {
            return Err(Error::State);
        }
        if self.commands.len() >= 4096 {
            return Err(Error::Capacity);
        }
        let record = self
            .records
            .iter()
            .find(|r| r.review.request == *review)
            .ok_or(Error::State)?;
        if matches!(action, PendingResponseAction::DenyAndClose)
            && !self
                .records
                .first()
                .is_some_and(|r| r.review.request == *review)
        {
            return Err(Error::State);
        }
        let approval = matches!(review.body, PendingRequestBody::Approval(_));
        let stage = match &review.body {
            PendingRequestBody::Approval(a) => a.source_index,
            _ => 0,
        };
        let attempt = (approval, review.request_id.clone(), stage);
        if self.attempts.contains(&attempt) {
            return Err(Error::State);
        }
        let mut params = json!({"sessionId":self.session,"commandId":command});
        let method = match (&review.body, action) {
            (PendingRequestBody::Approval(p), a) => {
                let chosen = match a {
                    PendingResponseAction::Choice { choice_id } => choice_id,
                    PendingResponseAction::DenyAndClose => {
                        &p.choices
                            .iter()
                            .find(|c| c.decision == "denied")
                            .or_else(|| p.choices.iter().find(|c| c.decision == "abort"))
                            .ok_or(Error::State)?
                            .choice_id
                    }
                    _ => return Err(Error::State),
                };
                params["approvalId"] = review.request_id.clone().into();
                params["requirementId"] = record.raw["currentRequirementId"].clone();
                params["choiceId"] = chosen.clone().into();
                "approval/decide"
            }
            (PendingRequestBody::Input(_), PendingResponseAction::CancelInput) => {
                params["userInputId"] = review.request_id.clone().into();
                "userInput/cancel"
            }
            (PendingRequestBody::Input(_), PendingResponseAction::Answer { answers }) => {
                params["userInputId"] = review.request_id.clone().into();
                params["answers"] = serde_json::to_value(answers).map_err(|_| Error::Protocol)?;
                "userInput/answer"
            }
            _ => return Err(Error::State),
        };
        self.commands.insert(command.into());
        self.attempts.insert(attempt);
        Ok(ResponseSubmission {
            method,
            params,
            command_id: command.into(),
            request_id: review.request_id.clone(),
        })
    }
    pub fn confirmed_input_rejection(&mut self, issued: &ResponseSubmission) {
        if issued.method.starts_with("userInput/") && self.commands.contains(&issued.command_id) {
            self.attempts.remove(&(false, issued.request_id.clone(), 0));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn malformed_settlement_preserves_pointer_until_valid_settlement() {
        for (kind, method, id_field, outcome_field) in [
            ("approval", "approval/resolved", "approvalId", "decision"),
            ("userInput", "userInput/settled", "userInputId", "outcome"),
        ] {
            let mut pointer = json!({"kind":kind});
            pointer[id_field] = "a".into();
            let mut state = PendingState::restored("p", Some("t"), &[pointer]).unwrap();
            let mut event = json!({"sessionId":"p"});
            event[id_field] = "a".into();
            assert!(state.receive(method, &event).is_err());
            assert_eq!(state.awaiting(), 1);
            assert_eq!(state.generation, 0);
            event[outcome_field] = "cancelled".into();
            assert!(state.receive(method, &event).unwrap().is_some());
            assert_eq!(state.awaiting(), 0);
            assert_eq!(state.generation, 1);
            assert!(state.receive(method, &event).unwrap().is_none());
        }
    }

    #[test]
    fn a_saved_pointer_needs_live_redelivery_and_a_new_approval_stage_needs_new_consent() {
        let pointer = json!({"kind":"approval","approvalId":"a","viewCursor":"old"});
        let mut state = PendingState::restored("p", Some("t"), &[pointer]).unwrap();
        assert_eq!(state.awaiting(), 1);
        assert_eq!(state.reviews().count(), 0);
        let request = json!({"sessionId":"p","turnId":"t","approvalId":"a","currentRequirementId":{"approvalId":"a","sourceIndex":0},
          "subject":"Read the report","toolName":"read","rawArgs":"{}","availableChoices":[{"choiceId":"allow","scope":"once","decision":"approved"},{"choiceId":"always","scope":"session","decision":"approved"}]});
        state.receive("approval/request", &request).unwrap();
        let review = state.reviews().next().unwrap().request.clone();
        let generation = state.generation;
        assert!(state.receive("approval/resolved", &json!({"sessionId":"p","approvalId":"a"})).is_err());
        assert_eq!(state.generation, generation);
        assert_eq!(state.reviews().next().unwrap().request, review);
        assert_eq!(state.awaiting(), 0);
        assert!(!review.allows(&PendingResponseAction::Choice {
            choice_id: "always".into()
        }));
        let action = PendingResponseAction::Choice {
            choice_id: "allow".into(),
        };
        let command = "019acc17-57c3-730f-a838-84c9ee44b1da";
        let old = state.prepare(&review, &action, command).unwrap();
        assert_eq!(old.params["requirementId"], request["currentRequirementId"]);
        assert!(state
            .prepare(&review, &action, "019acc17-57c3-730f-a838-84c9ee44b1db")
            .is_err());
        state.receive("approval/updated",&json!({"sessionId":"p","approvalId":"a","currentRequirementId":{"approvalId":"a","sourceIndex":1}})).unwrap();
        assert!(state.prepare(&review, &action, command).is_err());
        let latest = state.reviews().next().unwrap().request.clone();
        assert!(latest.revision > review.revision);
        let new = state
            .prepare(&latest, &action, "019acc17-57c3-730f-a838-84c9ee44b1db")
            .unwrap();
        assert_eq!(new.params["requirementId"]["sourceIndex"], 1);
        assert_eq!(new.classify(&json!({"result":{"commandId":"wrong","approvalId":"a","status":"accepted","terminal":true}})),"unknown");
    }
}
