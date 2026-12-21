use super::retained_grant::{self, envelope, error, new_id, rejected, reply, Exchange};
use super::*;
use crate::process::{InteractiveMspSession, ProcessError, SavedRestrictedConnection};
use musebench_core::ordinary_code_protocol::{MutationReceipt, OrdinaryCodeRuntimeAccessEvidence};

const METHOD: &str = "code.runtime.access";
const MSP_GRANT: &str = "code.ordinary.retained.access.v1";
const EXEC_GRANT: &str = "code.ordinary.exec.explicit.v1";

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfirmedRuntimeAccess {
    pub session_id: String,
    pub native_session_id: Option<String>,
    pub full_access: bool,
    pub permission_verified: bool,
}

enum Connection<'a> {
    Interactive(&'a mut OrdinaryMspSession, &'a InteractiveMspSession),
    Restricted(&'a SavedRestrictedConnection, Box<OrdinaryMspReview>),
}

/// A reviewed access check holds the original selection and exact running connection.
pub struct RetainedAccess<'a> {
    owner: Connection<'a>,
    negotiated: bool,
    submitted: bool,
}

impl OrdinaryMspSession {
    pub fn retained_access<'a>(
        &'a mut self,
        peer: &'a InteractiveMspSession,
        deadline: Instant,
    ) -> Exchange<RetainedAccess<'a>> {
        retained_grant::current(self, peer, deadline)?;
        Ok(RetainedAccess {
            owner: Connection::Interactive(self, peer),
            negotiated: false,
            submitted: false,
        })
    }
}
impl SavedRestrictedConnection {
    pub fn reviewed_access<'a>(
        &'a self,
        project: &str,
        task: &str,
        deadline: Instant,
    ) -> Exchange<RetainedAccess<'a>> {
        let selected = self.access_source(project, task, deadline)?;
        Ok(RetainedAccess {
            owner: Connection::Restricted(self, Box::new(selected)),
            negotiated: false,
            submitted: false,
        })
    }
}

impl RetainedAccess<'_> {
    pub fn generation(&self) -> &str {
        match &self.owner {
            Connection::Interactive(saved, _) => &saved.opening_command,
            Connection::Restricted(connection, _) => connection.connection_id(),
        }
    }
    fn source(&self) -> &Source {
        match &self.owner {
            Connection::Interactive(saved, _) => &saved.source,
            Connection::Restricted(_, selected) => &selected.source,
        }
    }
    fn session_id(&self) -> &str {
        match &self.owner {
            Connection::Interactive(saved, _) => saved.session_id(),
            Connection::Restricted(connection, _) => connection.connection_id(),
        }
    }
    fn full_access(&self) -> bool {
        matches!(self.owner, Connection::Interactive(..))
    }
    fn grant(&self) -> &'static str {
        if self.full_access() {
            MSP_GRANT
        } else {
            EXEC_GRANT
        }
    }
    pub fn params(&self, full_access: bool) -> Value {
        let source = self.source();
        json!({"target":{"projectId":source.project,"taskId":source.task},"expected":{"selection":format!("{}:0",self.generation())},
            "taskId":source.task,"fullAccess":full_access})
    }
    fn current(&self, deadline: Instant) -> Exchange<()> {
        match &self.owner {
            Connection::Interactive(saved, peer) => {
                retained_grant::current(saved, peer, deadline)?;
                let prior = saved
                    .source
                    .basis
                    .prior
                    .as_ref()
                    .ok_or(ProcessError::Rejected)?;
                if prior.id != saved.session_id()
                    || prior.transport != "msp"
                    || !prior.full_access
                    || prior.workspace_tools
                    || prior.status != "ready"
                    || saved.needs_recovery()
                {
                    return Err(ProcessError::Rejected);
                }
                Ok(())
            }
            Connection::Restricted(connection, selected) => connection.with_idle_access(|| {
                selected
                    .require_disconnected_exec(deadline)
                    .map_err(rejected)
            }),
        }
    }
    fn receipt(
        &self,
        wire: &Value,
        outcome: std::result::Result<(), (&str, &str)>,
    ) -> Exchange<Value> {
        let mut r = json!({"operationId":wire["requestId"],"method":METHOD,"target":wire["params"]["target"],"stateRevision":self.source().epoch.to_string()});
        match outcome {
            Ok(()) => {
                r["outcome"] = json!("applied");
                r["value"] = json!({"taskId":self.source().task,"fullAccess":self.full_access(),"sessionId":self.session_id()});
            }
            Err((code, message)) => {
                r["outcome"] = json!("rejected");
                r["error"] = json!({"code":code,"message":message});
            }
        }
        serde_json::from_value::<MutationReceipt<OrdinaryCodeRuntimeAccessEvidence>>(r.clone())
            .map_err(rejected)?;
        Ok(reply(wire, r))
    }
    pub fn request(&mut self, wire: &Value, deadline: Instant) -> Exchange<Value> {
        let method = match &mut self.owner {
            Connection::Interactive(saved, _) => {
                retained_grant::begin(&saved.opening_command, &mut saved.access_grant_ids, wire)?
            }
            Connection::Restricted(connection, _) => {
                let mut seen = connection.access_request_ids.try_lock().map_err(rejected)?;
                retained_grant::begin(connection.connection_id(), &mut seen, wire)?
            }
        };
        if method == "hello" {
            self.current(deadline)?;
            self.negotiated =
                wire["params"] == json!({"capabilities":[self.grant()]}) && !self.submitted;
            if !self.negotiated {
                return Ok(error(
                    wire,
                    "unavailable",
                    "Review the current Muse connection first.",
                ));
            }
            let mut hello =
                retained_grant::hello(self.generation(), self.grant(), &["hello", METHOD], false);
            if !self.full_access() {
                hello["capabilities"]["transport"] = json!("exec");
                hello["capabilities"]["msp"] = json!(false);
            }
            return Ok(reply(wire, hello));
        }
        if method != METHOD || !self.negotiated || self.submitted {
            return Ok(error(
                wire,
                "unavailable",
                "This connection has no unused access review.",
            ));
        }
        let requested = wire["params"]["fullAccess"]
            .as_bool()
            .ok_or(ProcessError::Rejected)?;
        if wire["params"] != self.params(requested) || self.current(deadline).is_err() {
            return self.receipt(
                wire,
                Err(("stale", "The selected chat or its Muse connection changed.")),
            );
        }
        if requested != self.full_access() {
            let message = if requested {
                "This restricted connection cannot grant Full access. Review a new connection first."
            } else {
                "Start a fresh native session before changing transport."
            };
            return self.receipt(wire, Err(("unavailable", message)));
        }
        self.submitted = true;
        match &self.owner {
            Connection::Interactive(_, peer) => {
                if peer.confirm_idle_access(deadline).is_ok() && self.current(deadline).is_ok() {
                    return self.receipt(wire, Ok(()));
                }
            }
            Connection::Restricted(connection, selected) => {
                if let Ok(r) = connection.with_idle_access(|| {
                    selected
                        .require_disconnected_exec(deadline)
                        .map_err(rejected)?;
                    self.receipt(wire, Ok(()))
                }) {
                    return Ok(r);
                }
            }
        }
        self.receipt(
            wire,
            Err((
                "unavailable",
                "Muse could not confirm idle access for this same connection.",
            )),
        )
    }
    fn confirmed_snapshot(&self) -> ConfirmedRuntimeAccess {
        ConfirmedRuntimeAccess {
            session_id: self.session_id().into(),
            native_session_id: self.source().basis.prior.as_ref().map(|s| s.id.clone()),
            full_access: self.full_access(),
            permission_verified: true,
        }
    }
    pub fn confirm(mut self, deadline: Instant) -> Exchange<ConfirmedRuntimeAccess> {
        self.request(
            &envelope(
                self.generation(),
                &new_id()?,
                "hello",
                json!({"capabilities":[self.grant()]}),
            ),
            deadline,
        )?;
        let r = self.request(
            &envelope(
                self.generation(),
                &new_id()?,
                METHOD,
                self.params(self.full_access()),
            ),
            deadline,
        )?;
        if r["result"]["outcome"] != "applied" {
            return Err(ProcessError::Rejected);
        }
        Ok(self.confirmed_snapshot())
    }
    #[cfg(test)]
    pub(crate) fn verify_original_fixture(mut self) {
        let until = || Instant::now() + Duration::from_secs(8);
        let generation = self.generation().to_owned();
        let session = self.session_id().to_owned();
        let params = self.params(self.full_access()).to_string();
        retained_grant::fixture_client(
            "native-retained-access-client.mjs",
            &[&generation, &params, &session],
            |wire| self.request(&wire, until()).unwrap(),
        );
        assert!(self
            .request(
                &envelope(
                    &generation,
                    "access-4",
                    METHOD,
                    self.params(self.full_access())
                ),
                until()
            )
            .is_err());
        assert!(self
            .request(
                &envelope(
                    &generation,
                    "access-repeat",
                    METHOD,
                    self.params(self.full_access())
                ),
                until()
            )
            .unwrap()["error"]
            .is_object());
    }
}

#[cfg(test)]
pub(super) fn fixture(saved: &mut OrdinaryMspSession, peer: &InteractiveMspSession) {
    let until = || Instant::now() + Duration::from_secs(8);
    let before = saved.task_record().unwrap();
    saved
        .retained_access(peer, until())
        .unwrap()
        .verify_original_fixture();
    assert_eq!(saved.task_record().unwrap(), before);
    assert!(saved.assert_current(until()).is_ok());
}
