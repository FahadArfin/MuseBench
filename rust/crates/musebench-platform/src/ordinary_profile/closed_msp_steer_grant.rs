use super::retained_grant::{self, envelope, error, new_id, rejected, reply, Exchange};
use super::*;
use crate::process::{
    InteractiveMspSession, InteractiveReadStatus, InteractiveSteeringReceipt, ProcessError,
};
use musebench_core::ordinary_code_protocol::{
    MutationReceipt, OrdinaryCodeMessageSteerEvidence, OrdinaryCodeQueueSteerEvidence,
};
use std::collections::BTreeMap;

const GRANT: &str = "code.ordinary.retained.steer.v1";
const MESSAGE: &str = "code.message.steer";
const QUEUE: &str = "code.queue.steer";
#[derive(Default)]
pub(super) struct SteeringState {
    seen: BTreeSet<String>,
    pending: BTreeMap<String, Arc<PendingSteering>>,
}
pub struct RetainedSteering<'a> {
    saved: &'a mut OrdinaryMspSession,
    peer: &'a InteractiveMspSession,
    review: &'a SteeringReview,
    source: Option<SteeringSource>,
    method: &'static str,
    params: Value,
    negotiated: bool,
    observed: Option<InteractiveReadStatus>,
}
impl OrdinaryMspSession {
    pub fn retained_steering<'a>(
        &'a mut self,
        peer: &'a InteractiveMspSession,
        review: &'a SteeringReview,
        source: SteeringSource,
        until: Instant,
    ) -> Exchange<RetainedSteering<'a>> {
        retained_grant::current(self, peer, until)?;
        if !review.can_steer
            || self.needs_recovery()
            || Some(review.root_turn.as_str()) != self.owned_active_turn_id()
        {
            return Err(ProcessError::Rejected);
        }
        let mut params = json!({"target":{"projectId":self.project_id(),"taskId":self.task_id()},"expected":{"selection":format!("{}:0",self.opening_command)},"taskId":self.task_id(),"expectedTurnId":review.turn_id});
        let method = match &source {
            SteeringSource::Correction(text) => {
                params["text"] = text.as_str().into();
                MESSAGE
            }
            SteeringSource::ReviewedAnnotations => {
                let (text, annotations) = review.annotation_params().ok_or(ProcessError::Rejected)?;
                params["text"] = text.into();
                params["annotations"] = annotations.clone();
                MESSAGE
            }
            SteeringSource::QueueHead => {
                let head = review.queue_head.as_ref().ok_or(ProcessError::Rejected)?;
                params["id"] = head.id.as_str().into();
                params["expectedRevision"] = head.revision.into();
                QUEUE
            }
        };
        Ok(RetainedSteering {
            saved: self,
            peer,
            review,
            source: Some(source),
            method,
            params,
            negotiated: false,
            observed: None,
        })
    }
    pub fn record_steering_event(
        &mut self,
        receipt: &InteractiveSteeringReceipt,
        until: Instant,
    ) -> Result<bool> {
        let Some(p) = self
            .steer_grant_state
            .pending
            .get(receipt.command_id())
            .cloned()
        else {
            return Ok(false);
        };
        self.finish_steering(&p, receipt, until)?;
        if receipt.status() != InteractiveReadStatus::Unconfirmed {
            self.steer_grant_state.pending.remove(receipt.command_id());
        }
        Ok(true)
    }
}
impl RetainedSteering<'_> {
    pub fn generation(&self) -> &str {
        &self.saved.opening_command
    }
    pub fn selection(&self) -> String {
        format!("{}:0", self.generation())
    }
    fn result(
        &self,
        wire: &Value,
        outcome: &str,
        value: Option<Value>,
        problem: Option<(&str, &str)>,
    ) -> Exchange<Value> {
        let mut receipt = json!({"operationId":wire["requestId"],"method":self.method,"target":wire["params"]["target"],"stateRevision":self.saved.source.epoch.to_string(),"outcome":outcome});
        if let Some(v) = value {
            receipt["value"] = v;
        }
        if let Some((code, msg)) = problem {
            receipt["error"] = json!({"code":code,"message":msg});
        }
        if self.method == QUEUE {
            serde_json::from_value::<MutationReceipt<OrdinaryCodeQueueSteerEvidence>>(
                receipt.clone(),
            )
            .map_err(rejected)?;
        } else {
            serde_json::from_value::<MutationReceipt<OrdinaryCodeMessageSteerEvidence>>(
                receipt.clone(),
            )
            .map_err(rejected)?;
        }
        Ok(reply(wire, receipt))
    }
    pub fn request(&mut self, wire: &Value, until: Instant) -> Exchange<Value> {
        let m = retained_grant::begin(
            &self.saved.opening_command,
            &mut self.saved.steer_grant_state.seen,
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
                    "This correction grant was not negotiated.",
                ))
            };
        }
        if m != self.method || !self.negotiated {
            return Ok(error(
                wire,
                "unavailable",
                "This request is outside the reviewed correction grant.",
            ));
        }
        let mut p = wire["params"].clone();
        if self.method == MESSAGE && p["annotations"] == json!([]) {
            p.as_object_mut().unwrap().remove("annotations");
        }
        if self.source.is_none()
            || p != self.params
            || self.saved.steer_grant_state.pending.len() >= 20
            // Keep at most one unresolved image payload. A late acknowledgement
            // needs its original byte identity until it can be reconciled.
            || self.method == QUEUE && self.review.queue_head.as_ref().is_some_and(|r| !r.image_names.is_empty())
                && self.saved.steer_grant_state.pending.values().any(|pending| !pending.pictures().is_empty())
            || retained_grant::current(self.saved, self.peer, until).is_err()
        {
            return self.result(
                wire,
                "rejected",
                None,
                Some(("stale", "The selected turn or reviewed correction changed.")),
            );
        }
        let source = self.source.take().ok_or(ProcessError::Rejected)?;
        let pending = match self
            .saved
            .begin_steering(self.peer, self.review, source, until)
        {
            Ok(t) => Arc::new(t),
            Err(_) => {
                return self.result(
                    wire,
                    "rejected",
                    None,
                    Some((
                        "stale",
                        "This turn or queue is no longer ready for the reviewed correction.",
                    )),
                )
            }
        };
        self.saved
            .steer_grant_state
            .pending
            .insert(pending.command_id().into(), pending.clone());
        let status = match self.peer.steer_admitted(&pending, until) {
            Ok(receipt) => {
                self.saved
                    .record_steering_event(&receipt, until)
                    .map_err(rejected)?;
                receipt.status()
            }
            Err(_) => {
                self.saved
                    .abandon_steering(&pending, until)
                    .map_err(rejected)?;
                InteractiveReadStatus::Unconfirmed
            }
        };
        self.observed = Some(status.clone());
        match status {
            InteractiveReadStatus::Accepted => {
                self.saved.assert_current(until).map_err(rejected)?;
                let task = self.saved.task_record().map_err(rejected)?;
                let accepted = task["steeringReceipts"].as_array().is_some_and(|rs| {
                    rs.iter().any(|r| {
                        r["commandId"] == pending.command_id()
                            && r["turnId"] == p["expectedTurnId"]
                            && r["status"] == "accepted"
                    })
                });
                let consumed = self.method != QUEUE
                    || task["promptQueue"]
                        .as_array()
                        .is_some_and(|q| !q.iter().any(|r| r["id"] == p["id"]));
                if !accepted || !consumed {
                    return self.result(
                        wire,
                        "unknown",
                        None,
                        Some(("unknown", "The saved correction could not be confirmed.")),
                    );
                }
                let mut v = json!({"taskId":self.saved.task_id(),"commandId":pending.command_id(),"turnId":p["expectedTurnId"],"status":"accepted"});
                if self.method == QUEUE {
                    v["queuedId"] = p["id"].clone();
                }
                self.result(wire, "applied", Some(v), None)
            }
            InteractiveReadStatus::Rejected => self.result(
                wire,
                "rejected",
                None,
                Some(("unavailable", "Muse declined the correction.")),
            ),
            InteractiveReadStatus::Unconfirmed => self.result(
                wire,
                "unknown",
                None,
                Some((
                    "unknown",
                    "The correction acknowledgment was not confirmed.",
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
        let response = self.request(
            &envelope(
                self.generation(),
                &new_id()?,
                self.method,
                self.params.clone(),
            ),
            until,
        )?;
        match (response["result"]["outcome"].as_str(), self.observed) {
            (Some("applied"), Some(InteractiveReadStatus::Accepted)) => {
                Ok(InteractiveReadStatus::Accepted)
            }
            (Some("rejected"), Some(InteractiveReadStatus::Rejected)) => {
                Ok(InteractiveReadStatus::Rejected)
            }
            (Some("unknown"), _) => Ok(InteractiveReadStatus::Unconfirmed),
            _ => Err(ProcessError::Rejected),
        }
    }
}

#[cfg(test)]
pub(super) fn fixture(
    saved: &mut OrdinaryMspSession,
    peer: &InteractiveMspSession,
    review: &SteeringReview,
    source: SteeringSource,
    status: InteractiveReadStatus,
) {
    let until = || Instant::now() + Duration::from_secs(9);
    let before = saved.task_record().unwrap();
    let mut service = saved
        .retained_steering(peer, review, source, until())
        .unwrap();
    let expected = match status {
        InteractiveReadStatus::Accepted => "applied",
        InteractiveReadStatus::Rejected => "rejected",
        InteractiveReadStatus::Unconfirmed => "unknown",
    };
    let generation = service.generation().to_owned();
    let params = service.params.to_string();
    retained_grant::fixture_client(
        "native-retained-steering-client.mjs",
        &[&generation, service.method, expected, &params],
        |wire| {
            if wire == json!({"fixture":"observed-source"}) {
                service.saved.assert_current(until()).unwrap();
                json!({"before":before,"after":service.saved.task_record().unwrap()})
            } else {
                service.request(&wire, until()).unwrap()
            }
        },
    );
}
