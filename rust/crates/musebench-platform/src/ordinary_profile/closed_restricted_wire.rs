use super::msp_session::retained_grant::{begin, envelope, error, hello, new_id, reply};
use super::*;
use crate::process::ProcessError;
use musebench_core::ordinary_code_protocol::{
    MutationReceipt, OrdinaryCodeQueueResumeEvidence, OrdinaryCodeReviewerCancelEvidence,
    OrdinaryCodeReviewerCreateEvidence,
};

pub(crate) type Exchange<T> = std::result::Result<T, ProcessError>;
pub(crate) enum Request {
    Reply(Value),
    Dispatch,
}
/// A single explicit operation on an already acquired, checked restricted-process owner.
pub(crate) type RestrictedWire = ReviewedActionWire;
pub(crate) struct ReviewedActionWire {
    saved_msp: bool,
    pub(crate) generation: String,
    method: &'static str,
    grant: &'static str,
    pub(crate) params: Value,
    negotiated: bool,
    spent: bool,
    seen: BTreeSet<String>,
}
impl ReviewedActionWire {
    pub(crate) fn saved_msp(method: &'static str, grant: &'static str, project: &str, task: &str, extra: Value) -> Exchange<Self> {
        let mut wire = Self::new(method, grant, project, task, extra)?;
        wire.saved_msp = true;
        Ok(wire)
    }
    pub(crate) fn new(
        method: &'static str,
        grant: &'static str,
        project: &str,
        task: &str,
        mut extra: Value,
    ) -> Exchange<Self> {
        let generation = new_id()?;
        extra["target"] = json!({"projectId":project,"taskId":task});
        extra["expected"] = json!({"selection":format!("{generation}:0")});
        Ok(Self {
            saved_msp: false,
            generation,
            method,
            grant,
            params: extra,
            negotiated: false,
            spent: false,
            seen: BTreeSet::new(),
        })
    }
    pub(crate) fn hello_request(&self) -> Exchange<Value> {
        Ok(envelope(
            &self.generation,
            &new_id()?,
            "hello",
            json!({"capabilities":[self.grant]}),
        ))
    }
    pub(crate) fn submission(&self) -> Exchange<Value> {
        Ok(envelope(
            &self.generation,
            &new_id()?,
            self.method,
            self.params.clone(),
        ))
    }
    pub(crate) fn admit(&mut self, wire: &Value) -> Exchange<Request> {
        let m = begin(&self.generation, &mut self.seen, wire)?;
        if m == "hello" {
            self.negotiated = !self.spent && wire["params"] == json!({"capabilities":[self.grant]});
            let result = if self.negotiated {
                let mut h = hello(&self.generation, self.grant, &["hello", self.method], false);
                if !self.saved_msp {
                    h["capabilities"]["transport"] = json!("exec");
                    h["capabilities"]["msp"] = json!(false);
                }
                reply(wire, h)
            } else {
                error(
                    wire,
                    "unavailable",
                    "The selected action was not negotiated.",
                )
            };
            return Ok(Request::Reply(result));
        }
        if m != self.method || !self.negotiated {
            return Ok(Request::Reply(error(
                wire,
                "unavailable",
                "This operation is outside the selected action grant.",
            )));
        }
        if self.spent || wire["params"] != self.params {
            return Ok(Request::Reply(self.failure(
                wire,
                "rejected",
                "stale",
                "The reviewed action or selected source changed.",
            )?));
        }
        self.spent = true;
        Ok(Request::Dispatch)
    }
    pub(crate) fn applied(&self, wire: &Value, epoch: u64, value: Value) -> Exchange<Value> {
        self.result(wire, epoch, "applied", Some(value), None)
    }
    pub(crate) fn failure(
        &self,
        wire: &Value,
        outcome: &str,
        code: &str,
        msg: &str,
    ) -> Exchange<Value> {
        self.result(wire, 0, outcome, None, Some((code, msg)))
    }
    fn result(
        &self,
        wire: &Value,
        epoch: u64,
        outcome: &str,
        value: Option<Value>,
        reason: Option<(&str, &str)>,
    ) -> Exchange<Value> {
        let mut result = json!({"operationId":wire["requestId"],"method":self.method,"target":wire["params"]["target"],"stateRevision":epoch.to_string(),"outcome":outcome});
        if let Some(v) = value {
            result["value"] = v;
        }
        if let Some((code, msg)) = reason {
            result["error"] = json!({"code":code,"message":msg});
        }
        let valid = match self.method {
            "code.session.recover" if self.saved_msp => serde_json::from_value::<MutationReceipt<musebench_core::ordinary_code_protocol::OrdinaryCodeSessionRecoverEvidence>>(result.clone()).is_ok(),
            "code.goal.continue" => serde_json::from_value::<MutationReceipt<musebench_core::ordinary_code_protocol::OrdinaryCodeGoalContinueEvidence>>(result.clone()).is_ok(),
            "code.queue.resume" => serde_json::from_value::<
                MutationReceipt<OrdinaryCodeQueueResumeEvidence>,
            >(result.clone())
            .is_ok(),
            "code.reviewer.create" => serde_json::from_value::<
                MutationReceipt<OrdinaryCodeReviewerCreateEvidence>,
            >(result.clone())
            .is_ok(),
            "code.reviewer.cancel" => serde_json::from_value::<
                MutationReceipt<OrdinaryCodeReviewerCancelEvidence>,
            >(result.clone())
            .is_ok(),
            _ => false,
        };
        if !valid {
            return Err(ProcessError::Rejected);
        }
        Ok(reply(wire, result))
    }
}
