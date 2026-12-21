use super::retained_grant::{self, envelope, error, new_id, rejected, reply, Exchange};
use super::*;
use crate::process::{InteractiveMspSession, ProcessError};
use musebench_core::ordinary_code_protocol::OrdinaryCodeResponse;
use std::collections::BTreeSet;

const GRANT: &str = "code.ordinary.retained.models.v1";
const REFRESH: &str = "code.runtime.models";
const CONTENT: &str = "messageText.read";
const METHODS: [&str; 3] = ["hello", REFRESH, CONTENT];

#[derive(Default)]
pub(super) struct ModelsState {
    revision: u64,
    seen: BTreeSet<String>,
    catalog: Option<CachedModels>,
}
struct CachedModels {
    source_epoch: u64,
    complete: Value,
    content: Option<super::content::RetainedContent>,
}
fn receipt(wire: &Value, revision: u64, outcome: &str) -> Value {
    json!({"operationId":wire["requestId"],"method":REFRESH,"target":wire["params"]["target"],
        "stateRevision":revision.to_string(),"outcome":outcome})
}

impl CachedModels {
    fn project(complete: Value, source_epoch: u64) -> Exchange<(Self, Value)> {
        let models = complete["models"]
            .as_array()
            .ok_or(ProcessError::Rejected)?;
        let mut projected = complete.clone();
        let content = if models.len() > 100 {
            let text = serde_json::to_string(models).map_err(rejected)?;
            let (content, reference)=super::content::RetainedContent::new(text,"json",Some(models.len()))?;
            projected["models"]=reference;
            Some(content)
        } else {
            None
        };
        Ok((
            Self {
                complete,
                content,
                source_epoch,
            },
            projected,
        ))
    }
}
/// The original ordinary model refresh is a selected-state mutation. Only the
/// holder of both this saved owner and its verified native pipe can negotiate it.
pub struct RetainedCodeModels<'a> {
    saved: &'a mut OrdinaryMspSession,
    peer: &'a InteractiveMspSession,
    negotiated: bool,
}
impl OrdinaryMspSession {
    pub fn retained_models<'a>(
        &'a mut self,
        peer: &'a InteractiveMspSession,
        deadline: Instant,
    ) -> Exchange<RetainedCodeModels<'a>> {
        let service = RetainedCodeModels {
            saved: self,
            peer,
            negotiated: false,
        };
        service.current(deadline)?;
        Ok(service)
    }
}
impl RetainedCodeModels<'_> {
    pub fn generation(&self) -> &str {
        &self.saved.opening_command
    }
    pub fn selection(&self) -> String {
        format!("{}:0", self.generation())
    }
    fn target(&self) -> Value {
        json!({"projectId":self.saved.project_id(),"taskId":self.saved.task_id()})
    }
    fn current(&self, deadline: Instant) -> Exchange<()> {
        retained_grant::current(self.saved, self.peer, deadline)
    }
    fn idle_source(&self, deadline: Instant) -> Exchange<()> {
        self.current(deadline).inspect_err(|_| { #[cfg(test)] eprintln!("retained-models: current"); })?;
        if self.saved.needs_recovery() || self.saved.owned_active_turn_id().is_some() {
            #[cfg(test)] eprintln!("retained-models: active-or-recovery");
            return Err(ProcessError::Rejected);
        }
        let s = &self.saved.source;
        let blocked=s.read_owned(deadline,|db|{
            let busy:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM tasks WHERE
                json_extract(json,'$.goal.driver.armed')=1 OR
                (json_array_length(json,'$.promptQueue')>0 AND coalesce(json_extract(json,'$.queuePaused'),0)=0)
                OR json_extract(json,'$.nativeSession.status') IN ('running','needs-recovery')
                OR json_extract(json,'$.check.status')='running' OR json_extract(json,'$.validationRun.status')='running'
                OR EXISTS(SELECT 1 FROM json_each(tasks.json,'$.forkReceipts') f WHERE json_extract(f.value,'$.status') IN ('submitting','verifying','releasing','unknown'))
                OR EXISTS(SELECT 1 FROM json_each(tasks.json,'$.runs') r WHERE json_extract(r.value,'$.status') IN ('running','starting','pending')))",[],|r|r.get(0))?;
            Ok(busy)
        }).map_err(|error| { #[cfg(test)] eprintln!("retained-models: idle-source-read"); rejected(error) })?;
        if blocked {
            #[cfg(test)] eprintln!("retained-models: idle-source-blocked");
            return Err(ProcessError::Rejected);
        }
        Ok(())
    }
    pub fn request(&mut self, wire: &Value, deadline: Instant) -> Exchange<Value> {
        let method = retained_grant::begin(
            &self.saved.opening_command,
            &mut self.saved.model_state.seen,
            wire,
        )?;
        self.current(deadline)?;
        if method == "hello" {
            self.negotiated = wire["params"] == json!({"capabilities":[GRANT]});
            return if self.negotiated {
                Ok(reply(
                    wire,
                    retained_grant::hello(self.generation(), GRANT, &METHODS, true),
                ))
            } else {
                Ok(error(
                    wire,
                    "unavailable",
                    "This model grant was not negotiated.",
                ))
            };
        }
        if !self.negotiated || !METHODS.contains(&method) {
            return Ok(error(
                wire,
                "unavailable",
                "This request is outside the retained model grant.",
            ));
        }
        if method == CONTENT {
            let result = self
                .saved
                .model_state
                .catalog
                .as_ref()
                .filter(|c| c.source_epoch == self.saved.source.epoch)
                .and_then(|c| c.content.as_ref())
                .and_then(|c| c.chunk(&wire["params"]));
            return match result {
                Some(chunk) => validated(reply(wire, chunk)),
                None => Ok(error(wire, "stale", "This catalog page expired.")),
            };
        }
        let rev = self.saved.model_state.revision;
        if wire["params"]["target"] != self.target()
            || wire["params"]["expected"]["selection"] != self.selection()
        {
            return failure(
                wire,
                rev,
                "stale",
                "The selected chat or Muse session changed.",
            );
        }
        if self.idle_source(deadline).is_err() {
            #[cfg(test)] eprintln!("retained-models: before-peer");
            return failure(
                wire,
                rev,
                "unavailable",
                "Finish running or queued work before refreshing models.",
            );
        }
        let native = self.peer.refresh_idle_models(deadline);
        #[cfg(test)] if native.is_err() { eprintln!("retained-models: peer-refresh"); }
        if self.idle_source(deadline).is_err() {
            #[cfg(test)] eprintln!("retained-models: after-peer");
            return failure(
                wire,
                rev,
                "stale",
                "The selected chat or Muse session changed.",
            );
        }
        let Some(catalog) = native.ok().and_then(|v| v.code_projection().inspect_err(|_| {
            #[cfg(test)] eprintln!("retained-models: catalog-projection");
        }).ok()) else {
            return failure(
                wire,
                rev,
                "unavailable",
                "The current Muse session could not return a supported model catalog.",
            );
        };
        let (entry, projected) = CachedModels::project(catalog, self.saved.source.epoch)?;
        let next = rev.checked_add(1).ok_or(ProcessError::Rejected)?;
        let mut applied = receipt(wire, next, "applied");
        applied["value"] = json!({"catalog":projected});
        let result = validated(reply(wire, applied))?;
        if self.idle_source(deadline).is_err() {
            #[cfg(test)] eprintln!("retained-models: before-commit");
            return failure(
                wire,
                rev,
                "stale",
                "The selected chat or Muse session changed.",
            );
        }
        self.saved.model_state.catalog = Some(entry);
        self.saved.model_state.revision = next;
        Ok(result)
    }
    /// Normal desktop path uses the same mutation receipt as a negotiated client.
    pub fn refresh(mut self, deadline: Instant) -> Exchange<Value> {
        let hello = envelope(
            self.generation(),
            &new_id()?,
            "hello",
            json!({"capabilities":[GRANT]}),
        );
        self.request(&hello, deadline).inspect_err(|_| { #[cfg(test)] eprintln!("retained-models: hello"); })?;
        let request = envelope(
            self.generation(),
            &new_id()?,
            REFRESH,
            json!({"target":self.target(),"expected":{"selection":self.selection()}}),
        );
        let reply = self.request(&request, deadline).inspect_err(|_| { #[cfg(test)] eprintln!("retained-models: request"); })?;
        if reply["result"]["outcome"] != "applied" {
            #[cfg(test)] eprintln!("retained-models: outcome-not-applied");
            return Err(ProcessError::Rejected);
        }
        Ok(self
            .saved
            .model_state
            .catalog
            .as_ref()
            .ok_or(ProcessError::Rejected)?
            .complete
            .clone())
    }
}
#[cfg(test)]
pub(super) fn fixture(saved: &mut OrdinaryMspSession, peer: &InteractiveMspSession) {
    use std::{
        io::{BufRead, BufReader, Write},
        process::{Command, Stdio},
    };
    let deadline = || Instant::now() + std::time::Duration::from_secs(8);
    let project = saved.project_id().to_owned();
    let task = saved.task_id().to_owned();
    let mut svc = saved.retained_models(peer, deadline()).unwrap();
    let mut child = Command::new("node")
        .arg(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../../test/fixtures/native-retained-model-client.mjs"),
        )
        .args([svc.generation(), &project, &task, &svc.selection()])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut requests = 0;
    for line in BufReader::new(child.stdout.take().unwrap()).lines() {
        let line = line.unwrap();
        assert!(line.len() < 8192 && requests < 15);
        let wire: Value = serde_json::from_str(&line).unwrap();
        let response = svc.request(&wire, deadline()).unwrap();
        serde_json::to_writer(&mut input, &response).unwrap();
        writeln!(input).unwrap();
        input.flush().unwrap();
        requests += 1;
    }
    assert!(child.wait().unwrap().success());
    assert!(requests >= 5);
    assert_eq!(svc.saved.model_state.revision, 1);
    let replay = envelope(
        svc.generation(),
        "session-model-3",
        REFRESH,
        json!({"target":svc.target(),"expected":{"selection":svc.selection()}}),
    );
    assert!(svc.request(&replay, deadline()).is_err());
}
fn failure(wire: &Value, revision: u64, code: &str, message: &str) -> Exchange<Value> {
    let mut result = receipt(wire, revision, "rejected");
    result["error"] = json!({"code":code,"message":message});
    validated(reply(wire, result))
}
fn validated(value: Value) -> Exchange<Value> {
    OrdinaryCodeResponse::from_value(value.clone()).map_err(rejected)?;
    Ok(value)
}
