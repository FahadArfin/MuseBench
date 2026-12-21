use super::exec_runtime::Transition;
use super::*;
use musebench_core::exec_events::{RestrictedMode, RestrictedTurnFold};
use musebench_platform::process::{
    RestrictedTurnEvent, RestrictedTurnFault, RestrictedTurnMode, RestrictedTurnOutcome,
    RestrictedTurnOwner, RestrictedTurnRequest,
};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ComposerTurn {
    Plan,
    ChatNoShell,
}

impl ComposerTurn {
    pub(crate) fn mode(self) -> OrdinaryCodeMessageSendParamsMode {
        match self {
            Self::Plan => OrdinaryCodeMessageSendParamsMode::V1,
            Self::ChatNoShell => OrdinaryCodeMessageSendParamsMode::V0,
        }
    }

    fn frames(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::Plan => (
                "ordinary-exec-plan-read",
                "ordinary-exec-plan-event",
                "ordinary-exec-plan-result",
            ),
            Self::ChatNoShell => (
                "ordinary-exec-chat-read",
                "ordinary-exec-chat-event",
                "ordinary-exec-chat-result",
            ),
        }
    }
}

fn accepts_message(kind: ComposerTurn, p: &OrdinaryCodeMessageSendParams) -> bool {
    matches!(
        (kind, &p.mode),
        (
            ComposerTurn::Plan,
            Some(OrdinaryCodeMessageSendParamsMode::V1)
        ) | (
            ComposerTurn::ChatNoShell,
            Some(OrdinaryCodeMessageSendParamsMode::V0)
        )
    ) && p.target.task_id.is_some()
        && !p.text.trim().is_empty()
        && p.text.encode_utf16().count() <= 16000
        && p.files.as_ref().is_some_and(Vec::is_empty)
        && p.images.as_ref().is_some_and(Vec::is_empty)
        && p.annotations.as_ref().is_some_and(Vec::is_empty)
}

/// Read from the visible queue head and held until the same user submission settles.
pub(crate) struct ReviewedQueuePlan {
    params: OrdinaryCodeQueueSendParams,
    text: String,
    options: Value,
}

impl ReviewedQueuePlan {
    pub(crate) fn from_head(
        owner: &Target,
        selection: &str,
        row: &OrdinaryCodeQueueItem,
    ) -> Option<Self> {
        let OrdinaryCodeData::Inline(text) = &row.text else {
            return None;
        };
        if row.mode != "plan"
            || text.trim().is_empty()
            || text.encode_utf16().count() > 16000
            || !matches!(row.delivery.as_deref(), None | Some("ready"))
            || row.handoff.is_some()
            || row.workflow.is_some()
            || !matches!(&row.files,OrdinaryCodeData::Inline(v) if v.is_empty())
            || !matches!(&row.images,OrdinaryCodeData::Inline(v) if v.is_empty())
            || !matches!(&row.annotations,OrdinaryCodeData::Inline(v) if v.is_empty())
            || row
                .required_checks
                .as_ref()
                .is_some_and(|r| !matches!(r,OrdinaryCodeData::Inline(v) if v.is_empty()))
        {
            return None;
        }
        let Value::Object(mut options) = serde_json::to_value(&row.run_options).ok()? else {
            return None;
        };
        // The original queue omits optional values that the typed DTO maps to None.
        options.retain(|_, value| !value.is_null());
        let options = Value::Object(options);
        if !options["reasoning"].is_string() || !options["approval"].is_string() {
            return None;
        }
        Some(Self {
            params: OrdinaryCodeQueueSendParams {
                target: OrdinaryCodeQueueSendParamsTarget {
                    project_id: owner.project_id.clone(),
                    task_id: owner.task_id.clone(),
                },
                expected: OrdinaryCodeQueueSendParamsExpected {
                    selection: selection.into(),
                },
                task_id: owner.task_id.clone()?,
                id: row.id.clone(),
                expected_revision: row.revision.unwrap_or(0),
            },
            text: text.clone(),
            options,
        })
    }

    pub(super) fn operation(&self) -> OrdinaryCodeOperation {
        OrdinaryCodeOperation::CodeQueueSend(self.params.clone())
    }
}

impl OrdinaryCodeActor {
    pub(crate) fn submit_queued_plan(
        &self,
        head: ReviewedQueuePlan,
        cancel: Arc<AtomicBool>,
    ) -> Result<OrdinaryTicket, HostError> {
        let (reply, ticket) = mpsc::sync_channel(1);
        self.tx
            .try_send(Command::QueuedPlan(head, cancel, reply))
            .map_err(|_| HostError::Rejected)?;
        Ok(OrdinaryTicket(ticket))
    }

    pub(crate) fn submit_composer_turn(
        &self,
        kind: ComposerTurn,
        p: OrdinaryCodeMessageSendParams,
        cancel: Arc<AtomicBool>,
    ) -> Result<OrdinaryTicket, HostError> {
        if !accepts_message(kind, &p) {
            return Err(HostError::Rejected);
        }
        let (reply, ticket) = mpsc::sync_channel(1);
        self.tx
            .try_send(Command::ComposerTurn(kind, p, cancel, reply))
            .map_err(|_| HostError::Rejected)?;
        Ok(OrdinaryTicket(ticket))
    }
}

pub(super) struct Proof {
    pub owner: (String, String),
    pub prompt: String,
    queued: Option<String>,
    pub status: String,
    pub native_session: Option<String>,
    pub run: Option<String>,
    pub accepted: bool,
}

impl Proof {
    pub(super) fn binds(&self, response: &OrdinaryCodeResponse) -> bool {
        if let Some(queued) = &self.queued {
            let Some(OrdinaryCodeResult::CodeQueueSend(receipt)) = response.result.as_ref() else {
                return false;
            };
            return matches!(&receipt.value,Some(OrdinaryCodeData::Inline(v)) if self.accepted && self.run.is_some()
                && v.acceptance=="accepted" && v.task_id==self.owner.1 && v.queued_id==*queued && v.receipt_id==self.prompt && v.run_id==self.run);
        }
        let Some(OrdinaryCodeResult::CodeMessageSend(receipt)) = response.result.as_ref() else {
            return false;
        };
        matches!(&receipt.value,Some(OrdinaryCodeData::Inline(v))
            if self.accepted && self.run.is_some() && v.acceptance=="accepted" && v.task_id==self.owner.1 &&
                v.run_id==self.run && v.receipt_id.as_ref()==Some(&self.prompt) && v.message_id.is_none())
    }
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Options {
    reasoning: String,
    approval: String,
    budget: Option<String>,
    model: Option<String>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Scope {
    project_id: String,
    task_id: String,
    selection: String,
    root: String,
    session_id: String,
    prompt_id: String,
    text: String,
    prompt: String,
    run_options: Options,
    require_catalog: bool,
    queued_id: Option<String>,
    queued_revision: Option<u64>,
}

impl Scope {
    fn checked(
        &self,
        op: &OrdinaryCodeOperation,
        reviewed: Option<&ReviewedQueuePlan>,
        params: &Value,
        kind: ComposerTurn,
    ) -> bool {
        let same = match (op, reviewed) {
            (OrdinaryCodeOperation::CodeMessageSend(p), None) => {
                accepts_message(kind, p)
                    && (kind != ComposerTurn::ChatNoShell || self.run_options.approval == "ask")
                    && params.get("queuedId").is_none()
                    && params.get("queuedRevision").is_none()
                    && self.project_id == p.target.project_id
                    && Some(&self.task_id) == p.target.task_id.as_ref()
                    && self.selection == p.expected.selection
                    && self.text == p.text
            }
            (OrdinaryCodeOperation::CodeQueueSend(p), Some(head)) => {
                kind == ComposerTurn::Plan
                    && self.queued_id.as_ref() == Some(&p.id)
                    && self.queued_revision == Some(p.expected_revision)
                    && self.project_id == p.target.project_id
                    && p.target.task_id.as_ref() == Some(&self.task_id)
                    && self.task_id == p.task_id
                    && self.selection == p.expected.selection
                    && p.id == head.params.id
                    && p.expected_revision == head.params.expected_revision
                    && self.text == head.text
                    && params["runOptions"] == head.options
            }
            _ => false,
        };
        same && !self.prompt.trim().is_empty()
            && self.prompt.encode_utf16().count() <= 64000
            && super::exec_runtime::session_id(&json!(self.prompt_id)).is_some()
            && super::exec_runtime::session_id(&json!(self.session_id)).is_some()
            && matches!(self.run_options.approval.as_str(), "ask" | "auto" | "never")
            && (self.run_options.model.is_none() || self.require_catalog)
    }

    fn bind(&self, result: &mut Value) {
        if let (Some(id), Some(revision)) = (&self.queued_id, self.queued_revision) {
            result["queuedId"] = json!(id);
            result["queuedRevision"] = json!(revision);
        }
        for (k, v) in [
            ("projectId", &self.project_id),
            ("taskId", &self.task_id),
            ("selection", &self.selection),
            ("root", &self.root),
            ("sessionId", &self.session_id),
            ("promptId", &self.prompt_id),
        ] {
            result[k] = json!(v);
        }
    }
}

#[cfg(test)]
mod queue_review_tests {
    use super::*;

    #[test]
    fn independent_chat_requires_reviewed_mode_approval_and_target() {
        let message: OrdinaryCodeMessageSendParams = serde_json::from_value(json!({
            "target":{"projectId":"project","taskId":"task"}, "expected":{"selection":"selected"},
            "text":"Edit café", "mode":"chat", "images":[], "files":[], "annotations":[]
        })).unwrap();
        let id = "00112233-4455-4677-8899-aabbccddeeff";
        let submitted = OrdinaryCodeOperation::CodeMessageSend(message);
        let raw = json!({"projectId":"project","taskId":"task","selection":"selected","root":"chosen",
            "sessionId":id,"promptId":id,"text":"Edit café","prompt":"Prepared text",
            "runOptions":{"approval":"ask","reasoning":"high"},"requireCatalog":false});
        let matches = |v: &Value, kind| {
            serde_json::from_value::<Scope>(v.clone()).unwrap().checked(&submitted,None,v,kind)
        };
        assert!(matches(&raw,ComposerTurn::ChatNoShell));
        assert!(!matches(&raw,ComposerTurn::Plan));
        for (key,value) in [("runOptions",json!({"approval":"auto","reasoning":"high"})),
            ("taskId",json!("other")),("queuedId",json!("unreviewed")),("queuedRevision",json!(0))] {
            let mut changed=raw.clone();
            changed[key]=value;
            assert!(!matches(&changed,ComposerTurn::ChatNoShell));
        }
    }

    #[test]
    fn queued_plan_binds_reviewed_text_revision_options_and_terminal_identity() {
        let owner = Target {
            project_id: "project".into(),
            task_id: Some("task".into()),
        };
        let id = "00112233-4455-4677-8899-aabbccddeeff";
        for options in [
            json!({"reasoning":"high","approval":"ask"}),
            json!({"reasoning":"high","approval":"ask","budget":"extended","model":"selected-model"}),
        ] {
            let row: OrdinaryCodeQueueItem = serde_json::from_value(json!({
                "id":"queue-1","revision":4,"text":"Review café","mode":"plan","files":[],"images":[],
                "annotations":[],"runOptions":options
            })).unwrap();
            let head = ReviewedQueuePlan::from_head(&owner, "selection", &row).unwrap();
            let op = head.operation();
            let scope = json!({"projectId":"project","taskId":"task","selection":"selection","root":"chosen",
                "sessionId":id,"promptId":id,"text":"Review café","prompt":"Prepared reviewed plan",
                "runOptions":options,"requireCatalog":options.get("model").is_some(),"queuedId":"queue-1","queuedRevision":4});
            let matches = |v: &Value| {
                serde_json::from_value::<Scope>(v.clone()).unwrap().checked(
                    &op,
                    Some(&head),
                    v,
                    ComposerTurn::Plan,
                )
            };
            assert!(matches(&scope));
            for (field, different) in [
                ("queuedId", json!("queue-2")),
                ("queuedRevision", json!(5)),
                ("selection", json!("changed")),
                ("text", json!("Review")),
                ("runOptions", json!({"approval":"never","reasoning":"high"})),
            ] {
                let mut changed = scope.clone();
                changed[field] = different;
                assert!(!matches(&changed));
            }
            let mut terminal = json!({});
            serde_json::from_value::<Scope>(scope)
                .unwrap()
                .bind(&mut terminal);
            assert_eq!(terminal["queuedId"], "queue-1");
            assert_eq!(terminal["queuedRevision"], 4);
            let mut chat = row;
            chat.mode = "chat".into();
            assert!(ReviewedQueuePlan::from_head(&owner, "selection", &chat).is_none());
        }
    }
}

struct End {
    outcome: RestrictedTurnOutcome,
    fold: RestrictedTurnFold,
    last: Option<Value>,
}
fn supervised_result(end: End) -> Result<Value, HostError> {
    use RestrictedTurnFault::*;
    let outcome = end.outcome;
    if !outcome.cleanup_confirmed {
        return Err(HostError::UnknownOutcome);
    }
    if !outcome.dispatched {
        return Ok(json!("stale"));
    }
    if let Some(exit) = outcome.exit_code {
        if matches!(
            outcome.fault,
            None | Some(Authentication | Billing | ProcessFailed)
        ) {
            if let Ok(result) = end.fold.finish(exit) {
                if result["inputAccepted"] == true
                    && (result["terminal"] != "completed"
                        || result["text"].as_str().is_some_and(|t| !t.is_empty()))
                {
                    return Ok(result);
                }
            }
        }
    }
    // A force stop or malformed stream with a reaped Job has no provider terminal.
    let observed = end.last.unwrap_or(Value::Null);
    Ok(
        json!({"nativeSessionId":observed["nativeSessionId"],"commandId":observed["commandId"],"runId":observed["runId"],
        "inputAccepted":observed["inputAccepted"]==true,"modelId":null,"providerId":null,"text":"",
        "terminal":"uncertain","reason":match outcome.fault {Some(Cancelled)=>"The user stopped this turn. Its final outcome was not confirmed.",
        Some(Deadline)=>"The turn reached its time limit. Its final outcome was not confirmed.",_=>"Muse did not return a verified final result."},
        "usage":null,"activity":{"items":[],"truncated":false},"cleanup":"confirmed","exitCode":null}),
    )
}

impl Lane {
    fn plan_frame(
        &mut self,
        request: &OrdinaryCodeRequest,
        kind: &str,
        field: &str,
        value: Value,
        deadline: Instant,
    ) -> Result<(), HostError> {
        let frame = Zeroizing::new(encode_frame(
            &json!({"kind":kind,"protocol":1,"generation":self.generation,
            "requestId":request.request_id,(field):value}),
        )?);
        self.worker
            .write_frame(&frame, deadline.min(Instant::now() + TIMEOUT))
            .map_err(|_| HostError::UnknownOutcome)
    }

    pub(super) fn finish_plan(
        &mut self,
        request: &OrdinaryCodeRequest,
        cancel: &AtomicBool,
        raw: Value,
        deadline: Instant,
        queue: Option<&ReviewedQueuePlan>,
        kind: ComposerTurn,
    ) -> Result<(Value, Option<Transition>), HostError> {
        if raw["kind"] == "response" {
            return Ok((raw, None));
        }
        let (read_frame, _, result_frame) = kind.frames();
        if raw["kind"] != read_frame
            || raw["protocol"] != 1
            || raw["generation"] != self.generation
            || raw["requestId"] != request.request_id
            || raw.as_object().is_none_or(|o| o.len() != 5)
        {
            return Err(HostError::UnknownOutcome);
        }
        let scope: Scope =
            serde_json::from_value(raw["params"].clone()).map_err(|_| HostError::UnknownOutcome)?;
        if !scope.checked(&request.operation, queue, &raw["params"], kind) {
            return Err(HostError::UnknownOutcome);
        }
        let owner = if cancel.load(Ordering::Acquire) {
            None
        } else {
            self.exec_sessions.plan_owner(
                &self.worker,
                &scope.project_id,
                &scope.task_id,
                &scope.root,
                &scope.session_id,
            )?
        };
        let mut result = if let Some(owner) = owner {
            self.run_turn(request, &scope, owner, cancel, deadline, kind)?
        } else {
            json!("stale")
        };
        let mut transition = None;
        if result.is_object() {
            scope.bind(&mut result);
            transition = Some(Transition::Plan(Proof {
                owner: (scope.project_id.clone(), scope.task_id.clone()),
                prompt: scope.prompt_id.clone(),
                queued: scope.queued_id.clone(),
                status: result["terminal"]
                    .as_str()
                    .ok_or(HostError::UnknownOutcome)?
                    .into(),
                native_session: result["nativeSessionId"].as_str().map(str::to_owned),
                run: result["runId"].as_str().map(str::to_owned),
                accepted: result["inputAccepted"] == true,
            }));
        }
        self.plan_frame(request, result_frame, "result", result, deadline)?;
        Ok((
            self.receive(deadline.min(Instant::now() + TIMEOUT))?,
            transition,
        ))
    }

    fn run_turn(
        &mut self,
        request: &OrdinaryCodeRequest,
        scope: &Scope,
        owner: RestrictedTurnOwner,
        cancel: &AtomicBool,
        deadline: Instant,
        kind: ComposerTurn,
    ) -> Result<Value, HostError> {
        let (_, event_frame, _) = kind.frames();
        // The Job never blocks on the source pipe. There are at most three small
        // progress frames: dispatch, linked run, and admission for that run.
        let (tx, rx) = mpsc::sync_channel(4);
        thread::scope(|threads| {
            let join = threads.spawn(move || {
                let mut fold = RestrictedTurnFold::new(
                    match kind {
                        ComposerTurn::Plan => RestrictedMode::Plan,
                        ComposerTurn::ChatNoShell => RestrictedMode::ChatNoShell,
                    },
                    scope.run_options.model.as_deref(),
                );
                let mut last = None;
                let opts = RestrictedTurnRequest {
                    mode: match kind {
                        ComposerTurn::Plan => RestrictedTurnMode::Plan,
                        ComposerTurn::ChatNoShell => RestrictedTurnMode::ChatNoShell,
                    },
                    text: &scope.prompt,
                    reasoning: &scope.run_options.reasoning,
                    budget: scope.run_options.budget.as_deref(),
                    model: scope.run_options.model.as_deref(),
                    catalog_loaded: scope.require_catalog,
                };
                let outcome = owner.run(&opts, cancel, deadline, |event| {
                    let mut msg = match event {
                        RestrictedTurnEvent::Dispatched => json!({"phase":"spawned"}),
                        RestrictedTurnEvent::Record(line) => {
                            fold.accept(line).map_err(|_| ())?;
                            let observed = fold.observed();
                            if observed == last {
                                return Ok(());
                            }
                            last = observed.clone();
                            let Some(mut v) = observed else { return Ok(()) };
                            v["phase"] = json!("observed");
                            v
                        }
                    };
                    msg["promptId"] = json!(scope.prompt_id);
                    msg["sessionId"] = json!(scope.session_id);
                    tx.try_send(msg).map_err(|_| ())
                });
                End {
                    outcome,
                    fold,
                    last,
                }
            });
            let mut failed = false;
            for event in rx {
                if !failed
                    && self
                        .plan_frame(request, event_frame, "event", event, deadline)
                        .is_err()
                {
                    failed = true;
                    cancel.store(true, Ordering::Release);
                }
            }
            let end = join.join().map_err(|_| HostError::UnknownOutcome)?;
            if failed {
                return Err(HostError::UnknownOutcome);
            }
            supervised_result(end)
        })
    }
}
