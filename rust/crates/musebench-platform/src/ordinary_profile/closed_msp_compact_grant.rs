use super::retained_grant::{self, envelope, error, new_id, rejected, reply, Exchange};
use super::*;
use crate::process::{InteractiveCompaction, InteractiveMspSession, ProcessError};
use musebench_core::ordinary_code_protocol::{MutationReceipt, OrdinaryCodeSessionCompactEvidence};

const GRANT: &str = "code.ordinary.retained.compact.v1";
const METHOD: &str = "code.session.compact";

pub struct RetainedCompaction<'a> {
    saved: &'a mut OrdinaryMspSession,
    peer: &'a InteractiveMspSession,
    target: &'a InteractiveCompaction,
    params: Value,
    negotiated: bool,
    used: bool,
    observed: Option<InteractiveCompaction>,
}
impl OrdinaryMspSession {
    pub fn retained_compaction<'a>(
        &'a mut self,
        peer: &'a InteractiveMspSession,
        target: &'a InteractiveCompaction,
        until: Instant,
    ) -> Exchange<RetainedCompaction<'a>> {
        retained_grant::current(self, peer, until)?;
        let turn = target
            .view()
            .terminal_turn
            .as_deref()
            .ok_or(ProcessError::Rejected)?;
        if !target.from_peer(peer)
            || !target.view().eligible
            || target.session() != self.session_id()
            || Some(turn) != self.owned_active_turn_id()
            || self.needs_recovery()
        {
            return Err(ProcessError::Rejected);
        }
        let params = json!({"target":{"projectId":self.project_id(),"taskId":self.task_id()},"expected":{"selection":format!("{}:0",self.opening_command)},"taskId":self.task_id(),"sessionId":self.session_id(),"turnId":turn});
        Ok(RetainedCompaction {
            saved: self,
            peer,
            target,
            params,
            negotiated: false,
            used: false,
            observed: None,
        })
    }
}
impl RetainedCompaction<'_> {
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
        let mut receipt = json!({"operationId":wire["requestId"],"method":METHOD,"target":wire["params"]["target"],"stateRevision":self.saved.source.epoch.to_string(),"outcome":outcome});
        if let Some(v) = value {
            receipt["value"] = v;
        }
        if let Some((code, msg)) = problem {
            receipt["error"] = json!({"code":code,"message":msg});
        }
        serde_json::from_value::<MutationReceipt<OrdinaryCodeSessionCompactEvidence>>(
            receipt.clone(),
        )
        .map_err(rejected)?;
        Ok(reply(wire, receipt))
    }
    pub fn request(&mut self, wire: &Value, until: Instant) -> Exchange<Value> {
        let m = retained_grant::begin(
            &self.saved.opening_command,
            &mut self.saved.compact_grant_ids,
            wire,
        )?;
        if m == "hello" {
            retained_grant::current(self.saved, self.peer, until)?;
            self.negotiated = wire["params"] == json!({"capabilities":[GRANT]});
            return if self.negotiated {
                Ok(reply(
                    wire,
                    retained_grant::hello(self.generation(), GRANT, &["hello", METHOD], false),
                ))
            } else {
                Ok(error(
                    wire,
                    "unavailable",
                    "This compaction grant was not negotiated.",
                ))
            };
        }
        if m != METHOD || !self.negotiated {
            return Ok(error(
                wire,
                "unavailable",
                "This request is outside the reviewed compaction grant.",
            ));
        }
        if self.used
            || wire["params"] != self.params
            || retained_grant::current(self.saved, self.peer, until).is_err()
        {
            return self.result(
                wire,
                "rejected",
                None,
                Some(("stale", "The reviewed native session or turn changed.")),
            );
        }
        self.used = true;
        let pending = match self.saved.begin_compaction(self.peer, self.target, until) {
            Ok(t) => t,
            Err(_) => {
                return self.result(
                    wire,
                    "rejected",
                    None,
                    Some((
                        "stale",
                        "The selected turn is no longer ready for compaction.",
                    )),
                )
            }
        };
        let actual = match self.peer.compact_admitted(&pending, until) {
            Ok(actual) => actual,
            Err(err) => {
                let unsent = err == ProcessError::Rejected;
                self.saved
                    .fail_compaction(&pending, unsent, until)
                    .map_err(rejected)?;
                return if unsent {
                    self.result(
                        wire,
                        "rejected",
                        None,
                        Some((
                            "unavailable",
                            "The selected turn declined compaction before dispatch.",
                        )),
                    )
                } else {
                    self.result(
                        wire,
                        "unknown",
                        None,
                        Some((
                            "unknown",
                            "Compaction delivery is unknown. Review its saved command.",
                        )),
                    )
                };
            }
        };
        self.saved
            .observe_compaction(self.peer, &actual, until)
            .map_err(rejected)?;
        let r = actual
            .view()
            .receipt
            .as_ref()
            .ok_or(ProcessError::Rejected)?
            .clone();
        self.observed = Some(actual);
        let task = self.saved.task_record().map_err(rejected)?;
        let same = task["compactionReceipts"].as_array().is_some_and(|rows| {
            rows.iter().any(|s| {
                s["commandId"] == pending.command()
                    && s["sessionId"] == r["sessionId"]
                    && s["turnId"] == r["turnId"]
                    && s["admission"] == r["admission"]
                    && s["status"] == r["status"]
            })
        });
        if !same
            || r["commandId"] != pending.command()
            || r["turnId"] != self.params["turnId"]
            || r["sessionId"] != self.params["sessionId"]
        {
            return self.result(
                wire,
                "unknown",
                None,
                Some((
                    "unknown",
                    "The saved compaction record could not be confirmed.",
                )),
            );
        }
        if matches!(r["admission"].as_str(), Some("accepted" | "noop")) {
            let v = json!({"taskId":self.saved.task_id(),"sessionId":r["sessionId"],"turnId":r["turnId"],"commandId":r["commandId"],"admission":r["admission"],"status":r["status"]});
            self.result(wire, "applied", Some(v), None)
        } else if r["status"] == "rejected" {
            self.result(
                wire,
                "rejected",
                None,
                Some(("unavailable", "Muse rejected compaction for this turn.")),
            )
        } else {
            self.result(
                wire,
                "unknown",
                None,
                Some(("unknown", "Muse did not confirm compaction admission.")),
            )
        }
    }
    pub fn submit(mut self, until: Instant) -> Exchange<InteractiveCompaction> {
        self.request(
            &envelope(
                self.generation(),
                &new_id()?,
                "hello",
                json!({"capabilities":[GRANT]}),
            ),
            until,
        )?;
        let r = self.request(
            &envelope(self.generation(), &new_id()?, METHOD, self.params.clone()),
            until,
        )?;
        self.observed.take().ok_or_else(|| {
            if r["result"]["outcome"] == "rejected" {
                ProcessError::Rejected
            } else {
                ProcessError::Disconnected
            }
        })
    }
}

#[cfg(test)]
pub(super) fn fixture(
    saved: &mut OrdinaryMspSession,
    peer: &InteractiveMspSession,
    current: &InteractiveCompaction,
    expected: &str,
) -> InteractiveCompaction {
    let until = || Instant::now() + Duration::from_secs(9);
    let before = current.view().receipt.clone();
    let mut service = saved.retained_compaction(peer, current, until()).unwrap();
    let generation = service.generation().to_owned();
    let params = service.params.to_string();
    retained_grant::fixture_client(
        "native-retained-compaction-client.mjs",
        &[&generation, expected, &params],
        |wire| {
            if wire == json!({"fixture":"observed-source"}) {
                service.saved.assert_current(until()).unwrap();
                let row = service.saved.task_record().unwrap()["compactionReceipts"]
                    .as_array()
                    .unwrap()
                    .last()
                    .cloned()
                    .unwrap();
                json!({"before":before,"after":row})
            } else {
                service.request(&wire, until()).unwrap()
            }
        },
    );
    service.observed.unwrap()
}
