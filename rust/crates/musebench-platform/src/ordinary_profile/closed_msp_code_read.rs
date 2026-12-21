use super::*;
use crate::process::{InteractiveMspSession, ProcessError};
use musebench_core::{
    msp_inventory::Inventory, ordinary_code_protocol::ORDINARY_CODE_METHODS,
    protocol::valid_identifier,
};

const SCOPE: &str = "ordinary-code-v1";
const GRANT: &str = "code.ordinary.retained.read.v1";
const INVENTORY: &str = "code.mcp.read";
const HISTORY: &str = "code.history.find";
const HISTORY_GRANT: &str = "code.ordinary.retained.history.v1";
mod history {
    include!("closed_msp_code_search.rs");
}
pub(super) use history::FindCursors;
fn desktop_request(id: &str, method: &str, params: Value, generation: &str) -> Value {
    json!({"protocol":2,"generation":generation,"kind":"request","requestId":id,"method":method,"params":params})
}

/// A borrowed view of the same peer confirmed by this saved command. No process
/// lookup, alternate connection, or caller-supplied profile is available here.
pub struct RetainedCodeRead<'a> {
    saved: &'a OrdinaryMspSession,
    peer: &'a InteractiveMspSession,
    grant: &'static str,
    negotiated: bool,
    seen: BTreeSet<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RetainedCodeReply {
    protocol: u8,
    generation: String,
    kind: &'static str,
    request_id: String,
    method: String,
    #[serde(flatten)]
    outcome: Outcome,
}
#[derive(Serialize)]
#[serde(rename_all = "lowercase")]
enum Outcome {
    Result(PublicRead),
    Error {
        code: &'static str,
        message: &'static str,
    },
}
#[derive(Serialize)]
#[serde(untagged)]
enum PublicRead {
    Hello(Value),
    History(history::SavedFindResult),
    Inventory {
        #[serde(rename = "sessionId")]
        session_id: String,
        #[serde(rename = "readAt")]
        read_at: String,
        #[serde(flatten)]
        inventory: Inventory,
    },
}

impl OrdinaryMspSession {
    pub fn retained_code<'a>(
        &'a self,
        peer: &'a InteractiveMspSession,
        deadline: Instant,
    ) -> std::result::Result<RetainedCodeRead<'a>, ProcessError> {
        self.open_code_reader(peer, GRANT, deadline)
    }
    pub fn retained_history<'a>(
        &'a self,
        peer: &'a InteractiveMspSession,
        deadline: Instant,
    ) -> std::result::Result<RetainedCodeRead<'a>, ProcessError> {
        self.open_code_reader(peer, HISTORY_GRANT, deadline)
    }
    fn open_code_reader<'a>(
        &'a self,
        peer: &'a InteractiveMspSession,
        grant: &'static str,
        deadline: Instant,
    ) -> std::result::Result<RetainedCodeRead<'a>, ProcessError> {
        let service = RetainedCodeRead {
            saved: self,
            peer,
            grant,
            negotiated: false,
            seen: BTreeSet::new(),
        };
        service.current(deadline)?;
        Ok(service)
    }
}
impl RetainedCodeRead<'_> {
    pub fn generation(&self) -> &str {
        &self.saved.opening_command
    }
    fn current(&self, deadline: Instant) -> std::result::Result<(), ProcessError> {
        let opened = self.peer.opened();
        if Instant::now() >= deadline
            || !self.peer.admits_code_reads()
            || !opened.verified_binding()
            || opened.command_id != self.generation()
            || opened.project != self.saved.project_id()
            || opened.task != self.saved.task_id()
            || opened.session_id != self.saved.session_id()
        {
            return Err(ProcessError::Rejected);
        }
        self.saved
            .assert_current(deadline)
            .map_err(|_| ProcessError::Rejected)
    }
    fn hello(&self) -> Value {
        let methods = [
            "hello",
            if self.grant == GRANT {
                INVENTORY
            } else {
                HISTORY
            },
        ];
        let availability = ORDINARY_CODE_METHODS
            .iter()
            .map(|&name| {
                let value = if methods.contains(&name) {
                    json!({"available":true})
                } else {
                    json!({"available":false,"reason":"Outside this retained session read grant."})
                };
                (name.to_owned(), value)
            })
            .collect::<serde_json::Map<_, _>>();
        json!({"protocol":2,"generation":self.generation(),"methods":methods,"capabilities":{
            "scope":SCOPE,"grant":self.grant,"credentialMode":"cli-owned","transport":"msp",
            "msp":true,"models":false,"appTools":false,"publicWebMcp":false,
            "externalRuntimeAdapter":{"available":false,"reason":"Only the current Muse session is admitted."},
            "methods":methods,"availability":availability}})
    }
    /// Accept the public protocol-2 envelope only on this already-owned service.
    pub fn request(
        &mut self,
        wire: &Value,
        deadline: Instant,
    ) -> std::result::Result<RetainedCodeReply, ProcessError> {
        let envelope = wire.as_object().ok_or(ProcessError::Rejected)?;
        let id = wire["requestId"]
            .as_str()
            .filter(|v| v.len() <= 800 && valid_identifier(v))
            .ok_or(ProcessError::Rejected)?;
        let method = wire["method"].as_str().ok_or(ProcessError::Rejected)?;
        if envelope.len() != 6
            || !envelope.keys().all(|k| {
                [
                    "protocol",
                    "generation",
                    "kind",
                    "requestId",
                    "method",
                    "params",
                ]
                .contains(&k.as_str())
            })
            || wire["protocol"] != 2
            || wire["generation"] != self.generation()
            || wire["kind"] != "request"
            || !ORDINARY_CODE_METHODS.contains(&method)
            || self.seen.len() >= 256
            || !self.seen.insert(id.to_owned())
        {
            return Err(ProcessError::Rejected);
        }
        let params = &wire["params"];
        let outcome = if self.current(deadline).is_err() {
            Outcome::Error {
                code: "stale",
                message: "The selected chat or Muse connection changed.",
            }
        } else if method == "hello" && *params == json!({"capabilities":[self.grant]}) {
            self.negotiated = true;
            Outcome::Result(PublicRead::Hello(self.hello()))
        } else if method == HISTORY && self.grant == HISTORY_GRANT && self.negotiated {
            self.find(wire, deadline)?
        } else if method == INVENTORY && self.grant == GRANT && self.negotiated {
            musebench_core::ordinary_code_protocol::validate_request_value(wire)
                .map_err(|_| ProcessError::Rejected)?;
            if params["taskId"] != self.saved.task_id()
                || params["sessionId"] != self.saved.session_id()
            {
                Outcome::Error {
                    code: "stale",
                    message: "The selected chat or Muse connection changed.",
                }
            } else {
                let inventory = self.peer.optional_inventory(deadline);
                match (self.current(deadline), inventory) {
                    (Err(_), _) => Outcome::Error {
                        code: "stale",
                        message: "The selected chat or Muse connection changed.",
                    },
                    (Ok(()), Err(_)) => Outcome::Error {
                        code: "unavailable",
                        message: "The current Muse session could not supply its tool inventory.",
                    },
                    (Ok(()), Ok(None)) => Outcome::Error {
                        code: "unsupported",
                        message: "This Muse host does not support session MCP inventory.",
                    },
                    (Ok(()), Ok(Some(inventory))) => Outcome::Result(PublicRead::Inventory {
                        session_id: self.saved.session_id().to_owned(),
                        read_at: crate::ordinary_profile::native::closed_work_library::current_utc(
                        ),
                        inventory,
                    }),
                }
            }
        } else {
            Outcome::Error {
                code: "unavailable",
                message: "This request is outside the negotiated retained session read grant.",
            }
        };
        Ok(RetainedCodeReply {
            protocol: 2,
            generation: self.generation().to_owned(),
            kind: "response",
            request_id: id.to_owned(),
            method: method.to_owned(),
            outcome,
        })
    }
    fn negotiate(
        &mut self,
        grant: &str,
        deadline: Instant,
    ) -> std::result::Result<(), ProcessError> {
        let hello = desktop_request(
            "hello",
            "hello",
            json!({"capabilities":[grant]}),
            self.generation(),
        );
        match self.request(&hello, deadline)?.outcome {
            Outcome::Result(PublicRead::Hello(_)) => Ok(()),
            _ => Err(ProcessError::Rejected),
        }
    }
    /// Normal desktop consumer uses the identical negotiated public dispatch.
    pub fn read_mcp_servers(
        self,
        task: &str,
        session: &str,
        deadline: Instant,
    ) -> std::result::Result<Inventory, ProcessError> {
        self.read_mcp_snapshot(task, session, deadline)?
            .map(|(inventory, _)| inventory)
            .ok_or(ProcessError::Rejected)
    }

    /// Preserve the dispatch timestamp and distinguish explicit method absence
    /// from an empty inventory or an unsuccessful session check.
    pub fn read_mcp_snapshot(
        mut self,
        task: &str,
        session: &str,
        deadline: Instant,
    ) -> std::result::Result<Option<(Inventory, String)>, ProcessError> {
        self.negotiate(GRANT, deadline)?;
        let read = desktop_request(
            "inventory",
            INVENTORY,
            json!({"taskId":task,"sessionId":session}),
            self.generation(),
        );
        match self.request(&read, deadline)?.outcome {
            Outcome::Result(PublicRead::Inventory { inventory, session_id, read_at })
                if session_id == session => Ok(Some((inventory, read_at))),
            Outcome::Error { code: "unsupported", .. } => Ok(None),
            _ => Err(ProcessError::Rejected),
        }
    }
}

#[cfg(test)]
mod tests {
    include!("closed_msp_code_read_test.rs");
}
#[cfg(test)]
pub(super) use self::tests::fixture;
