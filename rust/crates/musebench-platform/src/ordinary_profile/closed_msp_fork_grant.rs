use super::retained_grant::{self, envelope, error, new_id, rejected, reply, Exchange};
use super::*;
use crate::process::{InteractiveForkCreated, InteractiveMspSession, ProcessError};
use musebench_core::ordinary_code_protocol::{MutationReceipt, OrdinaryCodeChatForkEvidence};

const METHOD: &str = "code.chat.fork";
const GRANT: &str = "code.ordinary.retained.fork.v1";
#[derive(Default)]
pub(super) struct ForkGrantState {
    seen: BTreeSet<String>,
    attempt: Option<Arc<PendingNativeFork>>,
}
pub struct RetainedChatFork<'a> {
    saved: &'a mut OrdinaryMspSession,
    peer: &'a InteractiveMspSession,
    review: &'a NativeForkReview,
    message: Option<String>,
    params: Value,
    negotiated: bool,
    used: bool,
    child: Option<String>,
}
impl OrdinaryMspSession {
    pub fn retained_chat_fork<'a>(
        &'a mut self,
        peer: &'a InteractiveMspSession,
        review: &'a NativeForkReview,
        selected: Option<&str>,
        until: Instant,
    ) -> Exchange<RetainedChatFork<'a>> {
        retained_grant::current(self, peer, until)?;
        if self.owned_active_turn_id().is_some()
            || self.needs_recovery()
            || peer.opened().status != "idle"
            || selected.is_some_and(|id| !review.cuts.iter().any(|c| c.message_id == id))
        {
            return Err(ProcessError::Rejected);
        }
        let mut params = json!({"target":{"projectId":self.project_id(),"taskId":self.task_id()},"expected":{"selection":format!("{}:0",self.opening_command)},"taskId":self.task_id()});
        if let Some(id) = selected {
            params["messageId"] = id.into();
        }
        Ok(RetainedChatFork {
            saved: self,
            peer,
            review,
            message: selected.map(str::to_owned),
            params,
            negotiated: false,
            used: false,
            child: None,
        })
    }
    pub fn record_fork_observation(
        &mut self,
        receipt: &InteractiveForkCreated,
        until: Instant,
    ) -> Result<bool> {
        let Some(p) = self.fork_grant_state.attempt.clone() else {
            return Ok(false);
        };
        if !receipt.matches_fork(&p) {
            return Ok(false);
        }
        self.observe_late_fork(&p, receipt, until)
    }
}
impl RetainedChatFork<'_> {
    pub fn generation(&self) -> &str {
        &self.saved.opening_command
    }
    pub fn selection(&self) -> String {
        format!("{}:0", self.generation())
    }
    fn result(
        &self,
        frame: &Value,
        epoch: u64,
        outcome: &str,
        value: Option<Value>,
        problem: Option<(&str, &str)>,
    ) -> Exchange<Value> {
        let mut r = json!({"operationId":frame["requestId"],"method":METHOD,"target":frame["params"]["target"],"stateRevision":epoch.to_string(),"outcome":outcome});
        if let Some(v) = value {
            r["value"] = v;
        }
        if let Some((code, msg)) = problem {
            r["error"] = json!({"code":code,"message":msg});
        }
        serde_json::from_value::<MutationReceipt<OrdinaryCodeChatForkEvidence>>(r.clone())
            .map_err(rejected)?;
        Ok(reply(frame, r))
    }
    fn failure(&self, frame: &Value, outcome: &str, code: &str, msg: &str) -> Exchange<Value> {
        self.result(
            frame,
            self.saved.source.epoch,
            outcome,
            None,
            Some((code, msg)),
        )
    }
    pub fn request(&mut self, frame: &Value, until: Instant) -> Exchange<Value> {
        let m = retained_grant::begin(
            &self.saved.opening_command,
            &mut self.saved.fork_grant_state.seen,
            frame,
        )?;
        if m == "hello" {
            retained_grant::current(self.saved, self.peer, until)?;
            self.negotiated = frame["params"] == json!({"capabilities":[GRANT]});
            return if self.negotiated {
                Ok(reply(
                    frame,
                    retained_grant::hello(self.generation(), GRANT, &["hello", METHOD], false),
                ))
            } else {
                Ok(error(
                    frame,
                    "unavailable",
                    "The reviewed native fork was not negotiated.",
                ))
            };
        }
        if m != METHOD || !self.negotiated {
            return Ok(error(
                frame,
                "unavailable",
                "This operation is outside the reviewed fork.",
            ));
        }
        if self.used
            || frame["params"] != self.params
            || retained_grant::current(self.saved, self.peer, until).is_err()
        {
            return self.failure(
                frame,
                "rejected",
                "stale",
                "The selected source chat or reviewed message changed.",
            );
        }
        self.used = true;
        let fork = match self.saved.begin_native_fork(
            self.peer,
            self.review,
            self.message.as_deref(),
            until,
        ) {
            Ok(p) => Arc::new(p),
            Err(_) => {
                return self.failure(
                    frame,
                    "rejected",
                    "stale",
                    "The reviewed source or native transcript changed.",
                )
            }
        };
        self.saved.fork_grant_state.attempt = Some(fork.clone());
        // The remote deadline limits new commands. A timed-out command still needs
        // its own bounded local record so reconnecting cannot replay it.
        let settlement=||Instant::now()+Duration::from_secs(8);
        let born = match self.peer.fork_admitted(&fork, until) {
            Ok(v) => v,
            Err(_) => {
                self.saved
                    .record_fork_failure(&fork, None, settlement())
                    .map_err(rejected)?;
                return self.failure(
                    frame,
                    "unknown",
                    "unknown",
                    "The native fork was not confirmed. Review the source receipt.",
                );
            }
        };
        if born.status() != "verified" {
            self.saved
                .record_fork_failure(&fork, Some(&born), settlement())
                .map_err(rejected)?;
            return if born.status() == "rejected" {
                self.failure(frame, "rejected", "unavailable", "Muse declined the fork.")
            } else {
                self.failure(
                    frame,
                    "unknown",
                    "unknown",
                    "The native fork identity was not confirmed. Review its saved receipt.",
                )
            };
        }
        let leave = match self.saved.begin_fork_leave(self.peer, &fork, &born, until) {
            Ok(t) => t,
            Err(_) => {
                self.saved
                    .record_fork_failure(&fork, Some(&born), settlement())
                    .map_err(rejected)?;
                return self.failure(
                    frame,
                    "unknown",
                    "unknown",
                    "The verified child could not be prepared for independent release.",
                );
            }
        };
        let release = match self.peer.leave_fork_admitted(&leave, until) {
            Ok(v) => v,
            Err(_) => {
                self.saved
                    .record_fork_failure(&fork, Some(&born), settlement())
                    .map_err(rejected)?;
                return self.failure(
                    frame,
                    "unknown",
                    "unknown",
                    "The independent child release is uncertain. Review the source receipt.",
                );
            }
        };
        let child = match self
            .saved
            .finish_native_fork(&fork, &leave, &release, settlement())
        {
            Ok(id) => id,
            Err(_) => {
                return self.failure(
                    frame,
                    "unknown",
                    "unknown",
                    "The independent child release or local publication is unconfirmed.",
                )
            }
        };
        let s = &self.saved.source;
        let proof = read_closed_db(&s.roots, settlement(), |db| {
            let basis = snapshot(db, &s.project, &child)?;
            let c: Value = serde_json::from_str(&basis.task).map_err(|_| Unsupported)?;
            let r = c["forkReceipts"]
                .as_array()
                .and_then(|rs| rs.iter().find(|r| r["commandId"] == fork.command_id()))
                .ok_or(Stale)?;
            if c["id"] != child
                || c["id"] == s.task
                || c["projectId"] != s.project
                || c["chatRelation"]["kind"] != "fork"
                || c["chatRelation"]["parentTaskId"] != s.task
                || c["chatRelation"].get("messageId").and_then(Value::as_str)
                    != self.message.as_deref()
                || c["nativeSession"]["id"] == self.saved.id
                || r["childSessionId"] != c["nativeSession"]["id"]
                || r["sessionId"] != self.saved.id
                || r["status"] != "released"
                || r["leaveCommandId"] != leave.command_id()
            {
                return Err(Stale);
            }
            Ok(
                json!({"projectId":s.project,"taskId":child,"sourceTaskId":s.task,"relation":c["chatRelation"]["kind"]}),
            )
        });
        let Ok((file, _, epoch, value)) = proof else {
            return self.failure(
                frame,
                "unknown",
                "unknown",
                "The selected fork could not be verified after publication.",
            );
        };
        if file != s.file {
            return self.failure(
                frame,
                "unknown",
                "unknown",
                "The saved source changed after publication.",
            );
        }
        let out = self.result(frame, epoch, "applied", Some(value), None)?;
        self.child = Some(child);
        self.saved.fork_grant_state.attempt = None;
        Ok(out)
    }
    pub fn submit(mut self, until: Instant) -> Exchange<String> {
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
        self.child.take().ok_or_else(|| {
            if r["result"]["outcome"] == "rejected" {
                ProcessError::Rejected
            } else {
                ProcessError::Disconnected
            }
        })
    }
}

#[cfg(test)]
impl OrdinaryMspSession {
    pub(crate) fn original_public_fork_fixture(
        &mut self,
        peer: &InteractiveMspSession,
        review: &NativeForkReview,
        selected: &str,
        ok: bool,
        late: bool,
    ) {
        let until = || Instant::now() + Duration::from_secs(14);
        let before: Value = serde_json::from_str(&self.source.basis.app).unwrap();
        let mut grant = self
            .retained_chat_fork(peer, review, Some(selected), until())
            .unwrap();
        let gen = grant.generation().to_owned();
        let params = grant.params.to_string();
        retained_grant::fixture_client(
            "native-retained-fork-client.mjs",
            &[&gen, if ok { "applied" } else { "unknown" }, &params],
            |frame| {
                if frame == json!({"fixture":"observed-source"}) {
                    let roots = &grant.saved.source.roots;
                    let after = read_closed_db(roots, until(), |db| {
                        let app: String =
                            db.query_row("SELECT json FROM app WHERE id=1", [], |r| r.get(0))?;
                        serde_json::from_str::<Value>(&app).map_err(|_| Unsupported)
                    })
                    .unwrap()
                    .3;
                    json!({"before":before,"after":after})
                } else {
                    let deadline = if late && frame["method"] == METHOD && frame["params"] == grant.params {
                        Instant::now() + Duration::from_secs(5)
                    } else {
                        until()
                    };
                    grant.request(&frame, deadline).unwrap()
                }
            },
        );
        assert_eq!(grant.child.is_some(), ok);
        if late{
            let deadline=until();
            let result=loop{
                assert!(Instant::now()<deadline,"missing late native child identity");
                if let Some(crate::process::InteractiveMspEvent::ForkCreated(r))=peer.try_event(){
                    if r.child_session_id().is_some(){break r;}
                }
                std::thread::sleep(Duration::from_millis(15));
            };
            assert!(grant.saved.record_fork_observation(&result,until()).unwrap());
            assert!(!grant.saved.record_fork_observation(&result,until()).unwrap());
            let attempt=grant.saved.fork_grant_state.attempt.clone().unwrap();
            assert!(grant.saved.begin_fork_leave(peer,&attempt,&result,until()).is_err());
        }
    }
}
