//! Native runtime controls over the closed Code registry and the single owned host.
//! No runtime factory, executable discovery, process owner or persistence lives here.
use crate::{
    code_service::{CodeCommand, CodeServiceHandle},
    continuation_shell::{LifecycleBindings, NativeSurface, SurfaceClose, SurfaceHooks},
    host_service::HostHandle,
};
use gpui_kit::{
    component::{
        button::Button,
        input::{Input, InputEvent, InputState},
        Disableable,
    },
    *,
};
use musebench_core::{
    code_protocol::*, code_state::*, model::CodeContentDocument, protocol::Revision,
    runtime_state::*,
};
use musebench_platform::background::OwnerReceipt;
use std::{
    collections::{BTreeMap, VecDeque},
    rc::Rc,
    time::Duration,
};
#[derive(Clone, Copy)]
pub enum RuntimePanelKind {
    Runtime,
    Queue,
    Activity,
}
impl RuntimePanelKind {
    fn owner(self) -> &'static str {
        match self {
            Self::Runtime => "code-runtime",
            Self::Queue => "code-queue",
            Self::Activity => "code-session-activity",
        }
    }
}
#[derive(Default)]
struct OwnerState {
    runtime: RuntimeViewState,
    queue: QueueViewState,
    activity: SessionActivityState,
    forms: BTreeMap<&'static str, String>,
    persisted_forms: BTreeMap<&'static str, String>,
    inspection: Option<CodeChildInspection>,
}
#[derive(Clone)]
struct Control {
    operation: CodeOperation,
    epoch: u64,
    target: Option<Target>,
}
struct RuntimeHydration {
    original: CodeTicket,
    response: CodeResponse,
    document: CodeContentDocument,
    host_revision: Revision,
    chunk_id: Option<String>,
    inspection: bool,
}
struct SavedRuntimeForms {
    owner: String,
    fields: Vec<(&'static str, String)>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InputAcknowledgement {
    RuntimeAccepted,
    LocalJournalSaved,
    NotSent,
    Unknown,
}
impl InputAcknowledgement {
    fn admission(self) -> RuntimeAdmission {
        match self {
            // This consumes an acknowledged input buffer, not an execution receipt.
            Self::RuntimeAccepted | Self::LocalJournalSaved => RuntimeAdmission::Accepted,
            Self::NotSent => RuntimeAdmission::NotSent,
            Self::Unknown => RuntimeAdmission::Unknown,
        }
    }
}
fn input_acknowledgement(
    ticket: &CodeTicket,
    result: &Result<Box<CodeResponse>, CodeFailure>,
) -> InputAcknowledgement {
    use InputAcknowledgement::*;
    let response = match result {
        Err(CodeFailure::Rejected | CodeFailure::Stale | CodeFailure::Conflict) => return NotSent,
        Err(_) => return Unknown,
        Ok(response) => response,
    };
    let Some(CodeResult::CodeMessageSend(receipt)) = &response.result else {
        return Unknown;
    };
    if ticket.method != CodeMethod::CodeMessageSend
        || response.protocol != 2
        || response.kind != "response"
        || response.method != ticket.method
        || response.request_id != ticket.id
        || response.generation != ticket.generation
        || response.error.is_some()
        || receipt.operation_id != ticket.id
        || receipt.method != ticket.method
        || !same_target(&receipt.target, &ticket.target)
    {
        return Unknown;
    }
    match receipt.outcome {
        CodeOutcome::Rejected => {
            return if receipt.value.is_none() {
                NotSent
            } else {
                Unknown
            };
        }
        CodeOutcome::Unknown => return Unknown,
        CodeOutcome::Applied => {}
    }
    if receipt.error.is_some() {
        return Unknown;
    }
    let Some(CodeData::Inline(value)) = &receipt.value else {
        return Unknown;
    };
    if ticket
        .target
        .as_ref()
        .and_then(|target| target.task_id.as_ref())
        != Some(&value.task_id)
    {
        return Unknown;
    }
    let valid_id = musebench_core::protocol::valid_identifier;
    match value.acceptance.as_str() {
        "local-journal"
            if value.message_id.as_deref().is_some_and(valid_id)
                && value.receipt_id.is_none()
                && value.run_id.is_none() =>
        {
            LocalJournalSaved
        }
        "accepted"
            if value.receipt_id.as_deref().is_some_and(valid_id)
                && value.message_id.is_none()
                && value.run_id.as_deref().is_none_or(valid_id) =>
        {
            RuntimeAccepted
        }
        _ => Unknown,
    }
}
pub struct RuntimePanel {
    service: CodeServiceHandle,
    pub state: CodeViewState,
    kind: RuntimePanelKind,
    owners: BTreeMap<String, OwnerState>,
    inputs: BTreeMap<&'static str, Entity<InputState>>,
    subscriptions: Vec<Subscription>,
    input_requests: BTreeMap<String, (String, String)>,
    form_requests: BTreeMap<String, SavedRuntimeForms>,
    // Transport ticket -> source deduplication identity. Unknown outcomes retain it.
    operation_requests: BTreeMap<String, String>,
    hydration: VecDeque<RuntimeHydration>,
    visible: bool,
    full_access: bool,
    selected_transport: CodeRuntimeConnectParamsTransport,
    close_request: Option<String>,
    started: bool,
    refresh_needed: bool,
    status: String,
}
const FIELDS: [(&str, &str); 8] = [
    ("text", "Message, queue edit or child follow-up"),
    (
        "options",
        "Run options JSON: model, budget, reasoning, approval",
    ),
    ("goal", "Goal objective"),
    ("answer", "Question answers (JSON array)"),
    ("review", "Reviewer question"),
    ("workflow", "Workflow definition (JSON)"),
    ("handoff", "Handoff recipient chat ID"),
    ("workflow_objective", "Workflow objective"),
];
// String limits in the source protocol count JavaScript UTF-16 units, not UTF-8 bytes.
// JSON editor buffers are structural input: their nested limits are checked by the
// closed DTO validator, independently of the byte budget for the serialized frame.
fn field_text_valid(field: &str, text: &str) -> bool {
    if text.contains('\0') {
        return false;
    }
    let limit = match field {
        "text" => 16000,
        "goal" => 1000,
        "review" => 2000,
        "workflow_objective" => 3000,
        "handoff" => 200,
        "options" | "answer" | "workflow" => {
            return text.len() <= musebench_core::protocol::MAX_FRAME_BYTES;
        }
        _ => return false,
    };
    text.encode_utf16().count() <= limit
}
fn fresh_operation_id() -> Result<String, &'static str> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes)
        .map_err(|_| "A fresh operation identity could not be allocated.")?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}
fn owner_key(target: &Target) -> String {
    format!(
        "{}:{}:{}",
        target.project_id.len(),
        target.project_id,
        target.task_id.as_deref().unwrap_or("")
    )
}
#[allow(
    dead_code,
    reason = "Compatibility constructor retained; registered workspace uses native_surface_with_hooks"
)]
pub fn native_surface(
    host: &HostHandle,
    generation: &str,
    window: &mut Window,
    cx: &mut App,
) -> Result<NativeSurface, &'static str> {
    RuntimePanel::surface(
        CodeServiceHandle::new(host.clone(), generation.into()),
        CodeViewState::new(generation.into()),
        RuntimePanelKind::Runtime,
        window,
        cx,
    )
}
pub fn native_surface_with_hooks(
    host: &HostHandle,
    generation: &str,
    lifecycle: &LifecycleBindings,
    window: &mut Window,
    cx: &mut App,
) -> Result<NativeSurface, &'static str> {
    RuntimePanel::surface_with_hooks(
        CodeServiceHandle::new(host.clone(), generation.into()),
        CodeViewState::new(generation.into()),
        RuntimePanelKind::Runtime,
        lifecycle,
        window,
        cx,
    )
}
// Failed completion may still consume a stale ticket. Check the exact
// pending ID before reporting that the receipt remains unresolved.
fn settle_hydration(state: &mut CodeViewState, ticket: CodeTicket, error: CodeFailure) -> bool {
    let id = ticket.id.clone();
    let result = state.apply(CodeEvent::Completed { ticket, result: Err(error) });
    result.is_ok() || !state.contains_pending(&id)
}

impl RuntimePanel {
    fn fail_hydration(&mut self, job: RuntimeHydration, error: CodeFailure) -> bool {
        let settled = job.inspection || settle_hydration(&mut self.state, job.original, error);
        if !settled {
            self.status = "The retained request could not be settled. Close and reopen the runtime panel to recover.".into();
        }
        self.refresh_needed = true;
        settled
    }
    fn hydration_current(&self, job: &RuntimeHydration) -> bool {
        !self.state.is_closing()
            && job.original.selection_epoch == self.state.selection_epoch
            && job.host_revision == self.state.revision
            && same_target(&job.original.target, &self.state.active)
    }
    /// Reads only this consumer's exact generation/owner-bound chunks, one at a time.
    fn pump_hydration(&mut self) {
        loop {
            let Some(job) = self.hydration.front() else {
                return;
            };
            if job.chunk_id.is_some() {
                return;
            }
            if !self.hydration_current(job) || self.state.pending_count() >= 32 {
                let job = self.hydration.pop_front().unwrap();
                self.fail_hydration(job, CodeFailure::Stale);
                continue;
            }
            if !self.visible {
                return;
            }
            let job = self.hydration.front_mut().unwrap();
            let Some(reference) = job.document.next_reference() else {
                let job = self.hydration.pop_front().unwrap();
                self.fail_hydration(job, CodeFailure::Rejected);
                continue;
            };
            let command = CodeCommand {
                selection_epoch: job.original.selection_epoch,
                target: job.original.target.clone(),
                operation: CodeOperation::MessageTextRead(MessageTextReadParams {
                    body_ref: reference.body_ref,
                    cursor: job.document.cursor(),
                }),
            };
            if self.service.send(command).is_err() {
                let job = self.hydration.pop_front().unwrap();
                if self.fail_hydration(job, CodeFailure::Rejected) {
                    self.status =
                        "Retained text was not admitted; refresh when the host is available.".into();
                }
                return;
            }
            let Some(ticket) = self
                .service
                .pending_tickets()
                .find(|t| !self.state.contains_pending(&t.id))
                .cloned()
            else {
                return;
            };
            self.hydration.front_mut().unwrap().chunk_id = Some(ticket.id.clone());
            if self.state.begin(ticket).is_err() {
                self.status = "Retained-read request tracking failed; close remains fenced.".into();
            }
            return;
        }
    }
    fn hydrated_result(method: CodeMethod, value: serde_json::Value) -> Option<CodeResult> {
        match method {
            CodeMethod::CodeSnapshot => serde_json::from_value(value)
                .ok()
                .map(|v| CodeResult::CodeSnapshot(CodeData::Inline(v))),
            CodeMethod::CodeTaskRead => serde_json::from_value(value)
                .ok()
                .map(|v| CodeResult::CodeTaskRead(CodeData::Inline(v))),
            CodeMethod::CodeChildInspect => serde_json::from_value(value)
                .ok()
                .map(CodeResult::CodeChildInspect),
            _ => None,
        }
    }
    fn hydrate_event(&mut self, event: CodeEvent) -> Option<CodeEvent> {
        let CodeEvent::Completed { ticket, result } = event else {
            return Some(event);
        };
        if let Some(mut job) = self
            .hydration
            .pop_front_if(|job| job.chunk_id.as_deref() == Some(&ticket.id))
        {
            let accepted = self
                .state
                .apply(CodeEvent::Completed {
                    ticket: ticket.clone(),
                    result: result.clone(),
                })
                .is_ok();
            if !accepted || !self.hydration_current(&job) {
                self.fail_hydration(job, CodeFailure::Stale);
                return None;
            }
            let chunk = result.ok().and_then(|r| match r.result {
                Some(CodeResult::MessageTextRead(CodeData::Inline(CodeTextChunk::Content(
                    chunk,
                )))) => Some(chunk),
                _ => None,
            });
            if chunk.is_none_or(|chunk| job.document.apply(&ticket.generation, chunk).is_err()) {
                if self.fail_hydration(job, CodeFailure::Rejected) {
                    self.status = "Retained content failed its identity or capacity checks.".into();
                }
                return None;
            }
            job.chunk_id = None;
            if job.document.next_reference().is_some() {
                self.hydration.push_front(job);
                return None;
            }
            let Some(result) =
                Self::hydrated_result(job.original.method, job.document.into_value())
            else {
                let settled = job.inspection
                    || settle_hydration(&mut self.state, job.original, CodeFailure::Rejected);
                self.refresh_needed = true;
                self.status = if settled {
                    "Retained content did not match its original typed result."
                } else {
                    "The retained request could not be settled. Close and reopen the runtime panel to recover."
                }.into();
                return None;
            };
            if job.inspection {
                if let CodeResult::CodeChildInspect(receipt) = result {
                    if let Some(CodeData::Inline(value)) = receipt.value {
                        if let Some(target) = job.original.target {
                            if let Some(owner) = self.owners.get_mut(&owner_key(&target)) {
                                if owner.runtime.observed.as_ref().is_some_and(|r| r.session_id.as_deref() == Some(&value.session_id) && matches!(&r.children.items, CodeData::Inline(children) if children.iter().any(|c| c.item_id == value.item_id && c.revision == value.revision))) { owner.inspection = Some(value); }
                            }
                        }
                    }
                }
                return None;
            }
            let mut response = job.response;
            response.result = Some(result);
            return Some(CodeEvent::Completed {
                ticket: job.original,
                result: Ok(Box::new(response)),
            });
        }
        let inspection = ticket.method == CodeMethod::CodeChildInspect;
        if matches!(
            ticket.method,
            CodeMethod::CodeSnapshot | CodeMethod::CodeTaskRead | CodeMethod::CodeChildInspect
        ) {
            if let Ok(response) = &result {
                if response.error.is_none() {
                    if let Some(value) = response
                        .result
                        .as_ref()
                        .and_then(|r| serde_json::to_value(r).ok())
                    {
                        match CodeContentDocument::new(self.state.generation.clone(), value) {
                            Ok(mut document) => {
                                if document.next_reference().is_some() {
                                    if self.state.is_closing() || self.hydration.len() >= 8 {
                                        self.status = "Retained content is unavailable while closing or at capacity.".into();
                                        if !inspection {
                                            return Some(CodeEvent::Completed {
                                                ticket,
                                                result: Err(CodeFailure::Rejected),
                                            });
                                        }
                                    } else {
                                        let mut header = (**response).clone();
                                        header.result = None;
                                        self.hydration.push_back(RuntimeHydration {
                                            original: ticket.clone(),
                                            response: header,
                                            document,
                                            host_revision: self.state.revision,
                                            chunk_id: None,
                                            inspection,
                                        });
                                        if !inspection {
                                            return None;
                                        }
                                    }
                                }
                            }
                            Err(_) => {
                                self.status =
                                    "Retained content exceeded the bounded document budget.".into();
                                if !inspection {
                                    return Some(CodeEvent::Completed {
                                        ticket,
                                        result: Err(CodeFailure::Rejected),
                                    });
                                }
                            }
                        }
                    }
                }
            }
        }
        Some(CodeEvent::Completed { ticket, result })
    }
    pub fn surface_with_hooks(
        service: CodeServiceHandle,
        state: CodeViewState,
        kind: RuntimePanelKind,
        lifecycle: &LifecycleBindings,
        window: &mut Window,
        cx: &mut App,
    ) -> Result<NativeSurface, &'static str> {
        let surface = Self::surface(service, state, kind, window, cx)?;
        let view = surface
            .view
            .clone()
            .downcast::<RuntimePanel>()
            .map_err(|_| "Runtime view identity mismatch")?;
        let visibility = view.clone();
        let resume = view.clone();
        lifecycle.borrow_mut().insert(
            surface.owner_id.clone(),
            SurfaceHooks {
                visibility: Some(Rc::new(move |visible, _, cx| {
                    visibility.update(cx, |view, cx| {
                        view.visible = visible;
                        if visible && !view.state.is_closing() {
                            view.refresh_needed = true;
                        }
                        cx.notify();
                        Ok(())
                    })
                })),
                resume_close: Some(Rc::new(move |request, window, cx| {
                    resume.update(cx, |view, cx| view.resume_close(request, window, cx))
                })),
                snapshot: Some(Rc::new(move |cx| view.read(cx).observation())),
            },
        );
        Ok(surface)
    }
    fn dirty(&self) -> bool {
        self.owners.values().any(|o| {
            o.forms.iter().any(|(field, value)| {
                value.as_str() != o.persisted_forms.get(field).map_or("", String::as_str)
            })
        })
    }
    pub fn observation(&self) -> serde_json::Value {
        let owner = self.owner();
        serde_json::json!({"fixtureOnly":true,"realProviders":false,"ownerId":self.kind.owner(),"generation":self.state.generation,"active":self.state.active,"selectionEpoch":self.state.selection_epoch,"pending":self.service.pending_count(),"statePending":self.state.pending_count(),"retainedReads":self.hydration.len(),"visible":self.visible,"closing":self.state.is_closing(),"dirty":self.dirty(),"unknown":self.state.has_unknown()||self.owners.values().any(|o|o.runtime.input_unknown()),"status":self.status,"runtimeStatus":owner.and_then(|o|o.runtime.observed.as_ref()).and_then(|r|r.status.as_ref()),"cleanup":owner.and_then(|o|o.runtime.observed.as_ref()).and_then(|r|r.cleanup.as_ref()),"queueHold":owner.is_some_and(|o|o.queue.held()),"childPending":owner.and_then(|o|o.runtime.observed.as_ref()).and_then(|r|r.child_work_pending)})
    }
    pub fn resume_close(
        &mut self,
        request: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.close_request.as_deref() != Some(request)
            || !self.state.is_closing()
            || self.service.pending_count() != 0
            || self.state.pending_count() != 0
            || !self.hydration.is_empty()
            || self.state.has_unknown()
            || self.owners.values().any(|o| o.runtime.input_unknown())
        {
            return false;
        }
        if !self.service.resume_close() {
            return false;
        }
        if !self.state.resume_close() {
            self.service.begin_close();
            return false;
        }
        self.close_request = None;
        for input in self.inputs.values() {
            input.update(cx, |input, cx| input.set_disabled(false, cx));
        }
        if self.visible {
            self.refresh_needed = true;
        }
        cx.notify();
        true
    }
    fn queue_body(
        &self,
        mut body: Div,
        target: &Target,
        task_id: &str,
        expected: &CodeProjectCreateParamsExpected,
        plain: &CodePlanApproveParams,
        cx: &Context<Self>,
    ) -> Div {
        let owner = self.owner();
        let queue = owner.and_then(|o| o.queue.observed.as_ref());
        body = body
            .child(format!(
                "Queue enabled {:?} · paused {:?} · explicit hold {:?}",
                queue.and_then(|q| q.queue_enabled),
                queue.and_then(|q| q.queue_paused),
                queue.and_then(|q| q.queue_hold)
            ))
            .child(Input::new(&self.inputs["text"]).disabled(self.state.is_closing()))
            .child(self.button(
                "queue.add".into(),
                "Queue current message".into(),
                CodeOperation::CodeQueueAdd(CodeQueueAddParams {
                    target: target.clone(),
                    expected: expected.clone(),
                    text: self.value("text", cx),
                    mode: None,
                    files: None,
                    images: None,
                    annotations: None,
                    run_options: None,
                }),
                queue.is_some_and(|q| q.queue_enabled != Some(false)),
                cx,
            ))
            .child(self.button(
                "queue.pause".into(),
                "Hold queue".into(),
                CodeOperation::CodeQueuePause(plain.clone()),
                true,
                cx,
            ))
            .child(self.button(
                "queue.resume".into(),
                "Resume held queue".into(),
                CodeOperation::CodeQueueResume(plain.clone()),
                owner.is_some_and(|o| o.queue.can_resume()),
                cx,
            ))
            .child(self.button(
                "queue.enabled".into(),
                "Toggle queuing".into(),
                CodeOperation::CodeQueueEnabled(CodeQueueEnabledParams {
                    target: target.clone(),
                    expected: expected.clone(),
                    task_id: task_id.into(),
                    enabled: queue.and_then(|q| q.queue_enabled) == Some(false),
                }),
                queue.is_some(),
                cx,
            ));
        if let Some(CodeData::Inline(items)) = queue.map(|q| &q.items) {
            for (index, item) in items.iter().enumerate() {
                body = body.child(format!(
                    "{} · revision {:?} · {} · {}",
                    item.id,
                    item.revision,
                    item.delivery.as_deref().unwrap_or("ready"),
                    text(&item.text)
                ));
                let edit = CodeQueueBeginEditParams {
                    target: target.clone(),
                    expected: expected.clone(),
                    task_id: task_id.into(),
                    id: item.id.clone(),
                    expected_revision: item.revision.unwrap_or(0),
                };
                body = body
                    .child(self.button(
                        format!("queue.edit-start.{}", item.id),
                        "Begin edit / hold".into(),
                        CodeOperation::CodeQueueBeginEdit(edit.clone()),
                        true,
                        cx,
                    ))
                    .child(self.button(
                        format!("queue.edit.{}", item.id),
                        "Replace text with current input".into(),
                        CodeOperation::CodeQueueEdit(CodeQueueEditParams {
                            target: target.clone(),
                            expected: expected.clone(),
                            task_id: task_id.into(),
                            id: item.id.clone(),
                            expected_revision: item.revision.unwrap_or(0),
                            text: self.value("text", cx),
                            mode: if item.mode == "plan" {
                                CodeDraftSaveParamsMode::Plan
                            } else {
                                CodeDraftSaveParamsMode::Chat
                            },
                            annotations: None,
                        }),
                        queue.and_then(|q| q.queue_hold) == Some(true),
                        cx,
                    ))
                    .child(self.button(
                        format!("queue.send.{}", item.id),
                        "Send chosen prompt".into(),
                        CodeOperation::CodeQueueSend(edit.clone()),
                        owner.is_some_and(|o| {
                            o.queue.delivery_identity(&item.id).is_some() && o.runtime.can_send()
                        }),
                        cx,
                    ))
                    .child(self.button(
                        format!("queue.side.{}", item.id),
                        "Move chosen prompt to side chat".into(),
                        CodeOperation::CodeQueueSide(edit),
                        true,
                        cx,
                    ))
                    .child(self.button(
                        format!("queue.remove.{}", item.id),
                        "Remove chosen prompt".into(),
                        CodeOperation::CodeQueueRemove(CodeQueueRemoveParams {
                            target: target.clone(),
                            expected: expected.clone(),
                            id: item.id.clone(),
                            task_id: Some(task_id.into()),
                            expected_revision: Some(item.revision.unwrap_or(0)),
                        }),
                        true,
                        cx,
                    ));
                if index > 0 {
                    body = body.child(self.button(
                        format!("queue.move.{}", item.id),
                        "Move up".into(),
                        CodeOperation::CodeQueueMove(CodeQueueMoveParams {
                            target: target.clone(),
                            expected: expected.clone(),
                            task_id: task_id.into(),
                            id: item.id.clone(),
                            before_id: Some(items[index - 1].id.clone()),
                        }),
                        true,
                        cx,
                    ));
                }
                if let Some(turn) = owner.and_then(|o| o.runtime.steer_identity()) {
                    body = body.child(self.button(
                        format!("queue.steer.{}", item.id),
                        format!("Steer turn {} with chosen prompt", turn.turn_id),
                        CodeOperation::CodeQueueSteer(CodeQueueSteerParams {
                            target: target.clone(),
                            expected: expected.clone(),
                            task_id: task_id.into(),
                            id: item.id.clone(),
                            expected_revision: item.revision.unwrap_or(0),
                            expected_turn_id: turn.turn_id,
                        }),
                        item.mode != "plan"
                            && owner.is_some_and(|o| o.queue.delivery_identity(&item.id).is_some()),
                        cx,
                    ));
                }
            }
        }
        body = body
            .child(self.button(
                "chat.fork".into(),
                "Fork this chat".into(),
                CodeOperation::CodeChatFork(CodeChatForkParams {
                    target: target.clone(),
                    expected: expected.clone(),
                    task_id: Some(task_id.into()),
                    message_id: None,
                }),
                true,
                cx,
            ))
            .child(self.button(
                "chat.side".into(),
                "Create side chat from current input".into(),
                CodeOperation::CodeChatSide(CodeChatSideParams {
                    target: target.clone(),
                    expected: expected.clone(),
                    task_id: task_id.into(),
                    text: Some(self.value("text", cx)),
                }),
                true,
                cx,
            ))
            .child(Input::new(&self.inputs["workflow"]).disabled(self.state.is_closing()));
        if let Ok(workflow) =
            serde_json::from_str::<CodeWorkflowSaveParamsWorkflow>(&self.value("workflow", cx))
        {
            body = body.child(self.button(
                "workflow.save".into(),
                "Save workflow definition".into(),
                CodeOperation::CodeWorkflowSave(CodeWorkflowSaveParams {
                    target: target.clone(),
                    expected: expected.clone(),
                    workflow,
                }),
                true,
                cx,
            ));
        }
        body = body.child(
            Input::new(&self.inputs["workflow_objective"]).disabled(self.state.is_closing()),
        );
        if let Some(CodeData::Inline(workflows)) =
            self.state.snapshot.as_ref().map(|s| &s.workflows)
        {
            for workflow in workflows {
                body = body
                    .child(self.button(
                        format!("workflow.queue.{}", workflow.id),
                        format!("Queue {}", workflow.title),
                        CodeOperation::CodeWorkflowQueue(CodeWorkflowQueueParams {
                            target: target.clone(),
                            expected: expected.clone(),
                            id: String::new(), // Assigned at dispatch, never from the reusable definition.
                            task_id: task_id.into(),
                            workflow_id: workflow.id.clone(),
                            objective: self.value("workflow_objective", cx),
                        }),
                        true,
                        cx,
                    ))
                    .child(self.button(
                        format!("workflow.delete.{}", workflow.id),
                        format!("Delete {}", workflow.title),
                        CodeOperation::CodeWorkflowDelete(CodeImportRemoveParams {
                            target: target.clone(),
                            expected: expected.clone(),
                            id: workflow.id.clone(),
                        }),
                        true,
                        cx,
                    ));
            }
        }
        body = body.child(Input::new(&self.inputs["handoff"]).disabled(self.state.is_closing()));
        let recipient = self.value("handoff", cx);
        if !recipient.is_empty() {
            body = body.child(self.button(
                "context.handoff".into(),
                "Hand off current input".into(),
                CodeOperation::CodeContextHandoff(CodeContextHandoffParams {
                    target: target.clone(),
                    expected: expected.clone(),
                    id: String::new(), // A genuinely new click receives a distinct identity.
                    source_task_id: task_id.into(),
                    target_task_id: recipient,
                    text: self.value("text", cx),
                    files: vec![],
                }),
                true,
                cx,
            ));
        }
        body
    }
    fn activity_body(
        &self,
        mut body: Div,
        target: &Target,
        task_id: &str,
        expected: &CodeProjectCreateParamsExpected,
        plain: &CodePlanApproveParams,
        cx: &Context<Self>,
    ) -> Div {
        let owner = self.owner();
        let observed = owner.and_then(|o| o.runtime.observed.as_ref());
        let session = owner.and_then(|o| o.activity.session.as_ref());
        body = body
            .child(format!(
                "Native session {:?} · seeded {:?} · root {:?} · pending children {:?}",
                observed.and_then(|r| r.session_id.as_ref()),
                observed.and_then(|r| r.session_seeded),
                observed.and_then(|r| r.status.as_ref()),
                observed.and_then(|r| r.child_work_pending)
            ))
            .child(
                self.button(
                    "session.recover.continue".into(),
                    "Continue seeded session".into(),
                    CodeOperation::CodeSessionRecover(CodeSessionRecoverParams {
                        target: target.clone(),
                        expected: expected.clone(),
                        choice: CodeSessionRecoverParamsChoice::Continue,
                    }),
                    owner.is_some_and(|o| {
                        o.runtime.recovery_cleanup_confirmed() && o.activity.seeded()
                    }),
                    cx,
                ),
            )
            .child(self.button(
                "session.recover.fresh".into(),
                "Start fresh session".into(),
                CodeOperation::CodeSessionRecover(CodeSessionRecoverParams {
                    target: target.clone(),
                    expected: expected.clone(),
                    choice: CodeSessionRecoverParamsChoice::Fresh,
                }),
                owner.is_some_and(|o| o.runtime.recovery_cleanup_confirmed()),
                cx,
            ));
        if let Some(runtime) = observed {
            if let (Some(session_id), Some(turn_id)) = (&runtime.session_id, &runtime.turn_id) {
                body = body.child(self.button(
                    "session.compact".into(),
                    "Compact this session".into(),
                    CodeOperation::CodeSessionCompact(CodeSessionCompactParams {
                        target: target.clone(),
                        expected: expected.clone(),
                        task_id: task_id.into(),
                        session_id: session_id.clone(),
                        turn_id: turn_id.clone(),
                    }),
                    runtime.compaction_supported == Some(true)
                        && runtime.foreground_active != Some(true)
                        && runtime.pending.is_none(),
                    cx,
                ));
            }
            if let Some(session_id) = &runtime.session_id {
                if let CodeData::Inline(children) = &runtime.children.items {
                    for child in children {
                        body = body.child(format!(
                            "Child {} · revision {} · {} · {}",
                            child.item_id,
                            child.revision,
                            child.status,
                            text(
                                &child
                                    .result
                                    .summary
                                    .clone()
                                    .unwrap_or(CodeData::Inline(String::new()))
                            )
                        ));
                        if let Some(inspection) =
                            owner.and_then(|o| o.inspection.as_ref()).filter(|i| {
                                i.session_id == *session_id
                                    && i.item_id == child.item_id
                                    && i.revision == child.revision
                                    && child
                                        .child_session_id
                                        .as_ref()
                                        .is_none_or(|id| id == &i.child_session_id)
                            })
                        {
                            body=body.child(format!("Inspection {} · child session {} · token total {:?} · cleanup {:?}",inspection.status,inspection.child_session_id,inspection.data.tokens.total_tokens,inspection.data.worktree.cleanup_state));
                            match &inspection.data.history.items {CodeData::Inline(items)=>{for item in items{body=body.child(format!("{} · {}",item.kind,text(&item.text)));}},CodeData::Reference(_)=>body=body.child("Child history requires bounded content paging; the inspection remains unavailable here.")}
                        }
                        let params = CodeChildInspectParams {
                            target: target.clone(),
                            expected: expected.clone(),
                            task_id: task_id.into(),
                            session_id: session_id.clone(),
                            item_id: child.item_id.clone(),
                            revision: child.revision,
                        };
                        let available = runtime.child_controls_supported == Some(true)
                            && child.controls_unavailable != Some(true);
                        body = body.child(self.button(
                            format!("child.inspect.{}", child.item_id),
                            "Inspect exact child".into(),
                            CodeOperation::CodeChildInspect(params.clone()),
                            available,
                            cx,
                        ));
                        for (name, operation) in [
                            (
                                "interrupt",
                                CodeOperation::CodeChildInterrupt(params.clone()),
                            ),
                            ("stop", CodeOperation::CodeChildStop(params.clone())),
                            ("reopen", CodeOperation::CodeChildReopen(params.clone())),
                            ("close", CodeOperation::CodeChildClose(params.clone())),
                            (
                                "readResult",
                                CodeOperation::CodeChildReadResult(params.clone()),
                            ),
                        ] {
                            let offered = matches!(&child.actions,CodeData::Inline(actions) if actions.iter().any(|a|a==name));
                            body = body.child(self.button(
                                format!("child.{name}.{}", child.item_id),
                                name.into(),
                                operation,
                                available && offered,
                                cx,
                            ));
                        }
                        for (name, followup) in [("sendMessage", false), ("followupTask", true)] {
                            let params = CodeChildSendParams {
                                target: target.clone(),
                                expected: expected.clone(),
                                task_id: task_id.into(),
                                session_id: session_id.clone(),
                                item_id: child.item_id.clone(),
                                revision: child.revision,
                                body: self.value("text", cx),
                            };
                            let operation = if followup {
                                CodeOperation::CodeChildFollowup(params)
                            } else {
                                CodeOperation::CodeChildSend(params)
                            };
                            let offered = matches!(&child.actions,CodeData::Inline(actions) if actions.iter().any(|a|a==name));
                            body = body.child(self.button(
                                format!("child.{name}.{}", child.item_id),
                                name.into(),
                                operation,
                                available && offered,
                                cx,
                            ));
                        }
                        if let CodeData::Inline(attempts) = &child.children {
                            for attempt in attempts {
                                for skip in [false, true] {
                                    let name = if skip { "skip" } else { "retry" };
                                    let params = CodeChildRetryParams {
                                        target: target.clone(),
                                        expected: expected.clone(),
                                        task_id: task_id.into(),
                                        session_id: session_id.clone(),
                                        item_id: child.item_id.clone(),
                                        revision: child.revision,
                                        child_id: attempt.child_id.clone(),
                                        attempt: attempt.attempt,
                                    };
                                    let identity = ChildAttemptIdentity {
                                        child: ChildIdentity {
                                            session_id: session_id.clone(),
                                            item_id: child.item_id.clone(),
                                            revision: child.revision,
                                        },
                                        child_id: attempt.child_id.clone(),
                                        attempt: attempt.attempt,
                                    };
                                    let offered = owner.is_some_and(|o| {
                                        o.activity.attempt_action_available(&identity, skip)
                                    });
                                    body = body.child(self.button(
                                        format!(
                                            "child.{name}.{}.{}.{}",
                                            child.item_id, attempt.child_id, attempt.attempt
                                        ),
                                        format!(
                                            "{name} {} attempt {}",
                                            attempt.child_id, attempt.attempt
                                        ),
                                        if skip {
                                            CodeOperation::CodeChildSkip(params)
                                        } else {
                                            CodeOperation::CodeChildRetry(params)
                                        },
                                        available && offered,
                                        cx,
                                    ));
                                }
                            }
                        }
                    }
                }
            }
        }
        body=body.child(Input::new(&self.inputs["text"]).disabled(self.state.is_closing())).child(Input::new(&self.inputs["goal"]).disabled(self.state.is_closing()))
            .child(self.button("goal.set".into(),"Save goal".into(),CodeOperation::CodeGoalSet(CodeGoalSetParams{target:target.clone(),expected:expected.clone(),objective:self.value("goal",cx),status:CodeGoalSetParamsStatus::Active}),field_text_valid("goal", &self.value("goal",cx)) && !self.value("goal",cx).is_empty(),cx))
            .child(self.button("goal.continue".into(),"Continue goal: 1 round / 1 minute".into(),CodeOperation::CodeGoalContinue(CodeGoalContinueParams{target:target.clone(),expected:expected.clone(),max_rounds:1,minutes:1}),session.is_some_and(|s|s.goal.is_some()),cx))
            .child(self.button("goal.pause".into(),"Pause goal".into(),CodeOperation::CodeGoalPause(plain.clone()),session.is_some_and(|s|s.goal.is_some()),cx))
            .child(Input::new(&self.inputs["review"]).disabled(self.state.is_closing()))
            .child("Independent reviewers: 3 lifetime slots, at most 9 minutes / 24 steps. Reviewer chats cannot delegate.");
        for (role, label) in [
            (CodeReviewerCreateParamsRole::Correctness, "Correctness"),
            (CodeReviewerCreateParamsRole::Tests, "Tests"),
            (CodeReviewerCreateParamsRole::Investigator, "Investigator"),
        ] {
            body = body.child(self.button(
                format!("reviewer.create.{role:?}"),
                format!("Create {label} reviewer"),
                CodeOperation::CodeReviewerCreate(CodeReviewerCreateParams {
                    target: target.clone(),
                    expected: expected.clone(),
                    parent_task_id: task_id.into(),
                    project_id: target.project_id.clone(),
                    role,
                    question: self.value("review", cx),
                }),
                owner.is_some_and(|o| o.activity.can_create_reviewer()),
                cx,
            ));
        }
        body = body
            .child(self.button(
                "reviewer.integrate".into(),
                "Integrate confirmed reviewer findings".into(),
                CodeOperation::CodeReviewerIntegrate(CodeReviewerIntegrateParams {
                    target: target.clone(),
                    expected: expected.clone(),
                    task_id: task_id.into(),
                }),
                session.is_some_and(|s| s.review_contract.is_some()),
                cx,
            ))
            .child(self.button(
                "reviewer.cancel".into(),
                "Stop this parent's reviewers".into(),
                CodeOperation::CodeReviewerCancel(plain.clone()),
                true,
                cx,
            ));
        if let Some(CodeData::Inline(work)) = owner
            .and_then(|o| o.activity.activity.as_ref())
            .map(|a| &a.items)
        {
            for item in work {
                body = body.child(format!("{} · {} · {}", item.title, item.kind, item.label));
                if let Some(control_id) = &item.control_id {
                    let stop_target = Target {
                        project_id: item.project_id.clone(),
                        task_id: Some(item.task_id.clone()),
                    };
                    body = body.child(self.button(
                        format!("work.stop.{}", item.id),
                        format!("Stop exact activity {}", item.title),
                        CodeOperation::CodeWorkStop(CodeWorkStopParams {
                            target: stop_target,
                            expected: expected.clone(),
                            task_id: item.task_id.clone(),
                            id: item.id.clone(),
                            control_id: control_id.clone(),
                        }),
                        item.can_stop,
                        cx,
                    ));
                }
            }
        }
        if let Some(goal) = session.and_then(|s| s.goal.as_ref()) {
            body = body.child(format!(
                "Goal: {} · {} · driver {:?} · rounds {:?}/{:?} · minutes {:?} · reason {}",
                text(&goal.objective),
                goal.status,
                goal.driver.phase,
                goal.driver.rounds,
                goal.driver.max_rounds,
                goal.driver.minutes,
                goal.driver.reason.as_ref().map(text).unwrap_or_default()
            ));
        }
        if let Some(session) = session {
            for value in [&session.compaction_receipts] {
                if let CodeData::Inline(receipts) = value {
                    for receipt in receipts.iter().rev().take(4) {
                        body = body.child(format!(
                            "Compaction {} · {} · {}",
                            receipt.command_id, receipt.session_id, receipt.status
                        ));
                    }
                }
            }
            if let CodeData::Inline(receipts) = &session.execution_receipts {
                for receipt in receipts.iter().rev().take(8) {
                    body = body.child(format!(
                        "Input {} · acceptance {:?} · delivery {:?} · result {:?}",
                        receipt.id, receipt.acceptance, receipt.delivery, receipt.result
                    ));
                }
            }
            if let CodeData::Inline(receipts) = &session.input_receipts {
                for receipt in receipts.iter().rev().take(8) {
                    body=body.child(format!("Question receipt {} · session {} · request {} · turn {} · revision {:?} · {}",receipt.command_id,receipt.session_id,receipt.user_input_id,receipt.turn_id,receipt.prompt.as_ref().map(|p|p.revision),receipt.status));
                }
            }
            if let CodeData::Inline(receipts) = &session.steering_receipts {
                for receipt in receipts.iter().rev().take(8) {
                    body = body.child(format!(
                        "Steer receipt {} · exact turn {} · {}",
                        receipt.command_id, receipt.turn_id, receipt.status
                    ));
                }
            }
            if let CodeData::Inline(receipts) = &session.fork_receipts {
                for receipt in receipts.iter().rev().take(8) {
                    body = body.child(format!(
                        "Fork receipt {} · source {:?} · child {:?} · release {:?} · {}",
                        receipt.command_id,
                        receipt.source_session_id,
                        receipt.child_session_id,
                        receipt.release.as_ref().map(|r| &r.outcome),
                        receipt.status
                    ));
                }
            }
        }
        if let Some(CodeData::Inline(events)) = owner
            .and_then(|o| o.activity.activity.as_ref())
            .map(|a| &a.events)
        {
            for event in events {
                body = body
                    .child(format!("{} · {} · {}", event.title, event.kind, event.at))
                    .child(
                        self.button(
                            format!("activity.mark.{}", event.id),
                            if event.read_at.is_some() {
                                "Mark unread"
                            } else {
                                "Mark read"
                            }
                            .into(),
                            CodeOperation::CodeActivityMark(CodeActivityMarkParams {
                                target: target.clone(),
                                expected: expected.clone(),
                                ids: vec![event.id.clone()],
                                read: event.read_at.is_none(),
                            }),
                            true,
                            cx,
                        ),
                    );
            }
        }
        body
    }
    pub fn surface(
        service: CodeServiceHandle,
        state: CodeViewState,
        kind: RuntimePanelKind,
        window: &mut Window,
        cx: &mut App,
    ) -> Result<NativeSurface, &'static str> {
        let view = cx.new(|cx| Self::new(service, state, kind, window, cx));
        let close = view.clone();
        Ok(NativeSurface {
            view: view.into(),
            owner_id: kind.owner().into(),
            close: Rc::new(move |request, window, cx| {
                close.update(cx, |this, cx| this.close(request, window, cx))
            }),
        })
    }
    pub fn new(
        service: CodeServiceHandle,
        state: CodeViewState,
        kind: RuntimePanelKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut this = Self {
            service,
            state,
            kind,
            owners: BTreeMap::new(),
            inputs: BTreeMap::new(),
            subscriptions: vec![],
            input_requests: BTreeMap::new(),
            form_requests: BTreeMap::new(),
            operation_requests: BTreeMap::new(),
            hydration: VecDeque::new(),
            visible: true,
            full_access: false,
            selected_transport: CodeRuntimeConnectParamsTransport::Exec,
            close_request: None,
            started: false,
            refresh_needed: false,
            status: String::new(),
        };
        for (field, label) in FIELDS {
            let input = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(label)
                    .validate(move |text, _| field_text_valid(field, text))
            });
            this.subscriptions.push(cx.subscribe_in(
                &input,
                window,
                move |this, input, event, _, cx| {
                    if matches!(event, InputEvent::Change) && !this.state.is_closing() {
                        if let Some(key) = this.key() {
                            let value = input.read(cx).value().to_string();
                            let owner = this.owners.entry(key).or_default();
                            owner.forms.insert(field, value.clone());
                            if field == "text" {
                                owner.runtime.set_input(value);
                            }
                            cx.notify();
                        }
                    }
                },
            ));
            this.inputs.insert(field, input);
        }
        cx.spawn_in(window, async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(25))
                .await;
            if this
                .update_in(cx, |this, window, cx| this.poll(window, cx))
                .is_err()
            {
                break;
            }
        })
        .detach();
        this
    }
    fn key(&self) -> Option<String> {
        self.state.active.as_ref().map(owner_key)
    }
    fn owner(&self) -> Option<&OwnerState> {
        self.owners.get(&self.key()?)
    }
    fn expected(&self) -> CodeProjectCreateParamsExpected {
        CodeProjectCreateParamsExpected {
            selection: self.state.selection.clone(),
        }
    }
    fn plain(&self) -> Option<CodePlanApproveParams> {
        Some(CodePlanApproveParams {
            target: self.state.active.clone()?,
            expected: self.expected(),
        })
    }
    fn value(&self, field: &str, cx: &App) -> String {
        self.inputs[field].read(cx).value().to_string()
    }
    fn allowed(&self, method: CodeMethod) -> bool {
        self.service.is_ready()
            && !self.state.is_closing()
            && self.state.snapshot.as_ref().is_some_and(|s| {
                s.capabilities
                    .availability
                    .get(&method)
                    .is_some_and(|a| a.available)
            })
    }
    fn control(&self, operation: CodeOperation) -> Control {
        Control {
            operation,
            epoch: self.state.selection_epoch,
            target: self.state.active.clone(),
        }
    }
    fn send(&mut self, operation: CodeOperation) -> Option<String> {
        if self
            .service
            .send(CodeCommand {
                selection_epoch: self.state.selection_epoch,
                target: match &operation {
                    CodeOperation::CodeWorkStop(params) => Some(params.target.clone()),
                    _ => self.state.active.clone(),
                },
                operation,
            })
            .is_err()
        {
            self.status = "Shared host did not admit the request.".into();
            return None;
        }
        let ticket = self
            .service
            .pending_tickets()
            .find(|t| !self.state.contains_pending(&t.id))
            .cloned()?;
        let id = ticket.id.clone();
        if self.state.begin(ticket).is_err() {
            self.status = "Request tracking failed; close is blocked.".into();
            return None;
        }
        Some(id)
    }
    fn dispatch(&mut self, control: Control, cx: &mut Context<Self>) {
        if control.epoch != self.state.selection_epoch
            || !same_target(&control.target, &self.state.active)
            || !self.allowed(control.operation.method())
            || (self.state.busy(&control.target) && !cleanup_control(control.operation.method()))
        {
            self.status =
                "The selected owner changed, or this control is unavailable or busy.".into();
            cx.notify();
            return;
        }
        let key = self.key();
        let saved_fields: &[&'static str] = match control.operation.method() {
            CodeMethod::CodeRuntimeOptions => &["options"],
            CodeMethod::CodeGoalSet => &["goal"],
            CodeMethod::CodeWorkflowSave => &["workflow"],
            CodeMethod::CodeQueueAdd
            | CodeMethod::CodeQueueEdit
            | CodeMethod::CodeChatSide
            | CodeMethod::CodeChildSend
            | CodeMethod::CodeChildFollowup => &["text"],
            CodeMethod::CodeContextHandoff => &["text", "handoff"],
            CodeMethod::CodeReviewerCreate => &["review"],
            CodeMethod::CodeWorkflowQueue => &["workflow_objective"],
            CodeMethod::CodeRuntimeInput => &["answer"],
            _ => &[],
        };
        let saved: Vec<_> = saved_fields
            .iter()
            .map(|field| (*field, self.value(field, cx)))
            .collect();
        let text_send = matches!(control.operation, CodeOperation::CodeMessageSend(_));
        if let CodeOperation::CodeMessageSend(params) = &control.operation {
            if params.text != self.value("text", cx)
                || self
                    .owner()
                    .is_none_or(|owner| owner.runtime.input() != params.text)
            {
                self.status =
                    "Message input changed; review the current input before sending.".into();
                cx.notify();
                return;
            }
        }
        if text_send && self.owner().is_none_or(|o| !o.runtime.input_admissible()) {
            self.status =
                "Resolve the unknown input receipt before submitting this input again.".into();
            return;
        }
        // Allocate only after all replay/owner guards. The emitted identity stays
        // attached to its ticket while pending or unknown; no automatic replay exists.
        let mut operation = control.operation;
        let source_identity = match &mut operation {
            CodeOperation::CodeWorkflowQueue(params) => Some(&mut params.id),
            CodeOperation::CodeContextHandoff(params) => Some(&mut params.id),
            _ => None,
        };
        let operation_id = if let Some(identity) = source_identity {
            let Ok(id) = fresh_operation_id() else {
                self.status = "A fresh operation identity could not be allocated.".into();
                cx.notify();
                return;
            };
            *identity = id.clone();
            Some(id)
        } else {
            None
        };
        if let Some(id) = self.send(operation) {
            if let Some(operation_id) = operation_id {
                self.operation_requests.insert(id.clone(), operation_id);
            }
            if !saved.is_empty() {
                if let Some(key) = key.clone() {
                    self.form_requests.insert(
                        id.clone(),
                        SavedRuntimeForms {
                            owner: key,
                            fields: saved,
                        },
                    );
                }
            }
            if text_send {
                if let Some(key) = key {
                    let owner = self.owners.entry(key.clone()).or_default();
                    if let Ok(text) = owner.runtime.begin_input(id.clone()) {
                        self.input_requests.insert(id, (key, text));
                    }
                }
            }
        }
        cx.notify();
    }
    fn button(
        &self,
        id: String,
        label: String,
        operation: CodeOperation,
        enabled: bool,
        cx: &Context<Self>,
    ) -> Button {
        let allowed = enabled
            && self.allowed(operation.method())
            && (!self.state.busy(&self.state.active) || cleanup_control(operation.method()));
        let control = self.control(operation);
        Button::new(SharedString::from(id))
            .label(label)
            .disabled(!allowed)
            .on_click(cx.listener(move |this, _, _, cx| this.dispatch(control.clone(), cx)))
    }
    fn refresh(&mut self) {
        if !self.state.is_closing() {
            self.send(CodeOperation::CodeSnapshot(CodeSnapshotParams {}));
        }
    }
    fn sections(&mut self) {
        if let Some(target) = self.state.active.clone() {
            if target.task_id.is_some() {
                for section in [
                    CodeTaskReadParamsSection::Runtime,
                    CodeTaskReadParamsSection::Queue,
                    CodeTaskReadParamsSection::Session,
                    CodeTaskReadParamsSection::Activity,
                ] {
                    self.send(CodeOperation::CodeTaskRead(CodeTaskReadParams {
                        target: target.clone(),
                        section,
                        cursor: None,
                    }));
                }
            }
        }
    }
    fn poll(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.started && self.service.is_ready() && self.visible {
            self.started = true;
            self.refresh();
        }
        let before = self.key();
        let mut snapshot = false;
        let mut changed = false;
        for event in self.service.poll() {
            let Some(event) = self.hydrate_event(event) else {
                changed = true;
                continue;
            };
            let mut section = None;
            let mut input_result = None;
            let mut form_result = None;
            let mut known_operation = None;
            let mut inspection = None;
            match &event {
                CodeEvent::Invalidated { .. } => self.refresh_needed = true,
                CodeEvent::Completed { ticket, result } => {
                    let applied = result
                        .as_ref()
                        .ok()
                        .and_then(|r| r.result.as_ref())
                        .and_then(CodeResult::mutation_identity)
                        .is_some_and(|r| matches!(r.outcome, CodeOutcome::Applied));
                    form_result = Some((ticket.id.clone(), applied));
                    let known = match result {
                        Ok(response) => response
                            .result
                            .as_ref()
                            .and_then(CodeResult::mutation_identity)
                            .is_some_and(|receipt| {
                                matches!(
                                    receipt.outcome,
                                    CodeOutcome::Applied | CodeOutcome::Rejected
                                )
                            }),
                        Err(CodeFailure::Rejected | CodeFailure::Conflict | CodeFailure::Stale) => {
                            true
                        }
                        Err(CodeFailure::Disconnected | CodeFailure::Unknown) => false,
                    };
                    if known {
                        known_operation = Some(ticket.id.clone());
                    }
                    if ticket.method.is_mutation() {
                        self.refresh_needed = true;
                    }
                    if let Ok(response) = result {
                        if ticket.selection_epoch == self.state.selection_epoch
                            && same_target(&ticket.target, &self.state.active)
                        {
                            if let Some(CodeResult::CodeTaskRead(CodeData::Inline(page))) =
                                &response.result
                            {
                                section = Some(page.clone());
                            }
                            if let Some(CodeResult::CodeChildInspect(receipt)) = &response.result {
                                if matches!(receipt.outcome, CodeOutcome::Applied) {
                                    if let Some(CodeData::Inline(value)) = &receipt.value {
                                        if let Some(key) = ticket.target.as_ref().map(owner_key) {
                                            inspection = Some((key, value.clone()));
                                        }
                                    }
                                }
                            }
                        }
                        snapshot |= matches!(
                            response.result,
                            Some(CodeResult::CodeSnapshot(CodeData::Inline(_)))
                        );
                    }
                    if self.input_requests.contains_key(&ticket.id) {
                        input_result = Some((
                            ticket.id.clone(),
                            if ticket.target.as_ref().map(owner_key).as_ref()
                                == self.input_requests.get(&ticket.id).map(|(key, _)| key)
                            {
                                input_acknowledgement(ticket, result)
                            } else {
                                InputAcknowledgement::Unknown
                            },
                        ));
                    }
                }
            }
            if self.state.apply(event).is_err() {
                self.status = "Stale or invalid response was excluded from this view.".into();
                continue;
            }
            if let Some(id) = known_operation {
                self.operation_requests.remove(&id);
            }
            if let Some((id, applied)) = form_result {
                if let Some(SavedRuntimeForms {
                    owner: key,
                    fields: forms,
                }) = self.form_requests.remove(&id)
                {
                    if applied {
                        let owner = self.owners.entry(key).or_default();
                        for (field, value) in forms {
                            owner.persisted_forms.insert(field, value);
                        }
                    }
                }
            }
            if let Some((key, inspection)) = inspection {
                self.owners.entry(key).or_default().inspection = Some(inspection);
            }
            if let Some((id, outcome)) = input_result {
                if let Some((key, text)) = self.input_requests.remove(&id) {
                    let current_owner = self.key().as_ref() == Some(&key);
                    let admission = outcome.admission();
                    let owner = self.owners.entry(key.clone()).or_default();
                    owner.runtime.finish_input(&id, admission);
                    if admission == RuntimeAdmission::Accepted
                        && owner.forms.get("text") == Some(&text)
                    {
                        owner.forms.insert("text", String::new());
                        owner.persisted_forms.insert("text", String::new());
                        if current_owner {
                            self.inputs["text"]
                                .update(cx, |input, cx| input.set_value("", window, cx));
                        }
                    }
                    if current_owner {
                        self.status = match outcome {
                            InputAcknowledgement::RuntimeAccepted => "Message accepted by runtime.",
                            InputAcknowledgement::LocalJournalSaved => "Saved to local journal.",
                            InputAcknowledgement::NotSent => {
                                "Message was not sent; input retained."
                            }
                            InputAcknowledgement::Unknown => {
                                "Input outcome unknown; retained without replay."
                            }
                        }
                        .into();
                    }
                }
            }
            if let Some(page) = section {
                let owner = self.owners.entry(owner_key(&page.target)).or_default();
                for item in page.items {
                    if let CodeData::Inline(value) = item {
                        match value {
                            CodeSectionValue::Runtime(r) => {
                                if let Some(session_id) = &r.session_id {
                                    owner
                                        .activity
                                        .apply_children(session_id.clone(), r.children.clone());
                                }
                                owner.runtime.apply(*r)
                            }
                            CodeSectionValue::Queue(q) => owner.queue.apply(*q),
                            CodeSectionValue::Session(s) => owner.activity.apply_session(*s),
                            CodeSectionValue::Activity(a) => owner.activity.apply_activity(*a),
                            _ => {}
                        }
                    }
                }
            }
            changed = true;
        }
        self.pump_hydration();
        if before != self.key() {
            self.full_access = false;
            self.selected_transport = CodeRuntimeConnectParamsTransport::Exec;
            for (field, _) in FIELDS {
                let value = self
                    .owner()
                    .and_then(|o| o.forms.get(field))
                    .cloned()
                    .unwrap_or_default();
                self.inputs[field].update(cx, |input, cx| input.set_value(value, window, cx));
            }
        }
        if snapshot && !self.state.is_closing() && self.visible {
            self.sections();
        }
        if self.refresh_needed
            && self.state.pending_count() == 0
            && !self.state.is_closing()
            && self.visible
        {
            self.refresh_needed = false;
            self.refresh();
        }
        if changed {
            cx.notify();
        }
    }
    pub fn close(
        &mut self,
        request: SurfaceClose,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<OwnerReceipt> {
        let id = match request {
            SurfaceClose::Begin { request_id } => {
                if self
                    .close_request
                    .as_ref()
                    .is_some_and(|id| id != &request_id)
                {
                    return None;
                }
                self.close_request = Some(request_id.clone());
                let values: Vec<_> = FIELDS
                    .iter()
                    .map(|(field, _)| (*field, self.value(field, cx)))
                    .collect();
                if let Some(key) = self.key() {
                    let owner = self.owners.entry(key).or_default();
                    for (field, value) in values {
                        if field == "text" {
                            owner.runtime.set_input(value.clone());
                        }
                        owner.forms.insert(field, value);
                    }
                }
                for input in self.inputs.values() {
                    input.update(cx, |input, cx| input.set_disabled(true, cx));
                }
                self.state.begin_close();
                self.service.begin_close();
                request_id
            }
            SurfaceClose::Poll { request_id } => request_id,
        };
        if self.close_request.as_deref() != Some(&id) {
            return None;
        }
        self.poll(window, cx);
        if self.service.pending_count() != 0
            || self.state.pending_count() != 0
            || !self.hydration.is_empty()
        {
            return None;
        }
        let dirty = self.dirty();
        let unknown =
            self.state.has_unknown() || self.owners.values().any(|o| o.runtime.input_unknown());
        Some(OwnerReceipt {
            owner_id: self.kind.owner().into(),
            persisted: !dirty && !unknown,
            dirty,
            busy: false,
            confirmed: !unknown,
            unknown,
        })
    }
}
impl Render for RuntimePanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut body = div()
            .flex()
            .flex_col()
            .gap_2()
            .p_4()
            .child(self.kind.owner())
            .child("Injected runtime fixtures · live provider verification unavailable")
            .child(self.status.clone());
        let Some(target) = self.state.active.clone() else {
            return scrolled(body.child("Select a Code chat."), self.kind.owner());
        };
        let Some(task_id) = target.task_id.clone() else {
            return scrolled(body.child("Select a Code chat."), self.kind.owner());
        };
        let expected = self.expected();
        let owner = self.owner();
        let runtime = owner.and_then(|o| o.runtime.observed.as_ref());
        let plain = self.plain().unwrap();
        let choice_epoch = self.state.selection_epoch;
        let transport_selection = self.state.selection.clone();
        let transport_target = target.clone();
        let access_selection = self.state.selection.clone();
        let access_target = target.clone();
        body = body.child(
            Button::new("runtime.refresh")
                .label("Refresh observed state")
                .disabled(self.state.is_closing() || self.state.pending_count() > 0)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.refresh();
                    cx.notify();
                })),
        );
        match self.kind {
            RuntimePanelKind::Runtime => {
                body = body
                    .child(format!(
                        "Observed: {} · transport {} · cleanup {}",
                        runtime
                            .and_then(|r| r.status.as_deref())
                            .unwrap_or("unknown"),
                        runtime
                            .and_then(|r| r.transport.as_deref())
                            .unwrap_or("unknown"),
                        runtime
                            .and_then(|r| r.cleanup.as_deref())
                            .unwrap_or("unknown")
                    ))
                    .child(format!(
                        "Observed selected access: {} · Effective access: {}",
                        match runtime.and_then(|r| r.full_access) {
                            Some(true) => "Full access",
                            Some(false) => "Read only",
                            None => "Unknown",
                        },
                        owner.map_or("Unknown", |o| o.runtime.effective_access_label())
                    ))
                    .child(format!(
                        "Next connection access choice: {}",
                        if self.full_access {
                            "Full access"
                        } else {
                            "Read only"
                        }
                    ))
                    .child(
                        Button::new("runtime.transport")
                            .label(format!("Connection: {:?}", self.selected_transport))
                            .disabled(
                                owner.is_none_or(|o| !o.runtime.can_connect())
                                    || (self.selected_transport
                                        == CodeRuntimeConnectParamsTransport::Exec
                                        && runtime
                                            .is_none_or(|r| r.interactive_available != Some(true))),
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if this.state.is_closing()
                                    || this.state.selection_epoch != choice_epoch
                                    || this.state.selection != transport_selection
                                    || !same_target(
                                        &this.state.active,
                                        &Some(transport_target.clone()),
                                    )
                                {
                                    return;
                                }
                                this.selected_transport = if this.selected_transport
                                    == CodeRuntimeConnectParamsTransport::Exec
                                {
                                    CodeRuntimeConnectParamsTransport::Msp
                                } else {
                                    CodeRuntimeConnectParamsTransport::Exec
                                };
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("runtime.access-choice")
                            .label(if self.full_access {
                                "Use read only"
                            } else {
                                "Explicitly choose Full access"
                            })
                            .disabled(self.state.is_closing())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if this.state.is_closing()
                                    || this.state.selection_epoch != choice_epoch
                                    || this.state.selection != access_selection
                                    || !same_target(
                                        &this.state.active,
                                        &Some(access_target.clone()),
                                    )
                                {
                                    return;
                                }
                                this.full_access = !this.full_access;
                                cx.notify();
                            })),
                    )
                    .child(
                        self.button(
                            "runtime.connect".into(),
                            "Connect".into(),
                            CodeOperation::CodeRuntimeConnect(CodeRuntimeConnectParams {
                                target: target.clone(),
                                expected: expected.clone(),
                                binary_capability: None,
                                transport: self.selected_transport.clone(),
                                full_access: self.full_access,
                                workspace_tools: None,
                                workspace_toolset: None,
                                tool_discovery: None,
                            }),
                            owner.is_some_and(|o| o.runtime.can_connect())
                                && (self.selected_transport
                                    != CodeRuntimeConnectParamsTransport::Msp
                                    || (self.full_access
                                        && runtime.is_some_and(|r| {
                                            r.interactive_available == Some(true)
                                        }))),
                            cx,
                        ),
                    )
                    .child(self.button(
                        "runtime.disconnect".into(),
                        "Disconnect this chat".into(),
                        CodeOperation::CodeRuntimeDisconnect(plain.clone()),
                        true,
                        cx,
                    ))
                    .child(self.button(
                        "runtime.access".into(),
                        "Save explicit access choice for this chat".into(),
                        CodeOperation::CodeRuntimeAccess(CodeRuntimeAccessParams {
                            target: target.clone(),
                            expected: expected.clone(),
                            task_id: task_id.clone(),
                            full_access: self.full_access,
                        }),
                        true,
                        cx,
                    ))
                    .child(Input::new(&self.inputs["options"]).disabled(self.state.is_closing()))
                    .child(self.button(
                        "runtime.models".into(),
                        "Refresh models".into(),
                        CodeOperation::CodeRuntimeModels(plain.clone()),
                        runtime.is_some_and(|r| r.models_supported == Some(true)),
                        cx,
                    ));
                if let Some(runtime) = runtime {
                    body = body.child(format!(
                        "Observed run options: {}",
                        serde_json::to_string(&runtime.run_options).unwrap_or_default()
                    ));
                    if let Some(catalog) = &runtime.model_catalog {
                        body = body.child(format!(
                            "Models: {} · {}",
                            catalog.status.as_deref().unwrap_or("unknown"),
                            catalog.reason.as_deref().unwrap_or("")
                        ));
                        match &catalog.models {
                            CodeData::Inline(models) => {
                                for model in models {
                                    body = body.child(format!(
                                        "{} · {} · context {:?}",
                                        model.id,
                                        model.label.as_deref().unwrap_or(""),
                                        model.context_limit
                                    ));
                                }
                            }
                            CodeData::Reference(_) => {
                                body = body
                                    .child("The model catalog is awaiting bounded content reading.")
                            }
                        }
                    }
                }
                if let Ok(run_options) = serde_json::from_str::<CodeTaskCreateParamsRunOptions>(
                    &self.value("options", cx),
                ) {
                    body = body.child(self.button(
                        "runtime.options".into(),
                        "Save run options".into(),
                        CodeOperation::CodeRuntimeOptions(CodeRuntimeOptionsParams {
                            target: target.clone(),
                            expected: expected.clone(),
                            run_options,
                        }),
                        true,
                        cx,
                    ));
                }
                body = body
                    .child(Input::new(&self.inputs["text"]).disabled(self.state.is_closing()))
                    .child(self.button(
                        "runtime.send".into(),
                        "Send message".into(),
                        CodeOperation::CodeMessageSend(CodeMessageSendParams {
                            target: target.clone(),
                            expected: expected.clone(),
                            text: self.value("text", cx),
                            mode: None,
                            files: None,
                            images: None,
                            annotations: None,
                        }),
                        owner.is_some_and(|o| o.runtime.can_send() && o.runtime.input_admissible())
                            && !self.value("text", cx).trim().is_empty(),
                        cx,
                    ));
                if let Some(turn) = owner.and_then(|o| o.runtime.steer_identity()) {
                    body = body.child(self.button(
                        "runtime.steer".into(),
                        format!("Steer exact turn {}", turn.turn_id),
                        CodeOperation::CodeMessageSteer(CodeMessageSteerParams {
                            target: target.clone(),
                            expected: expected.clone(),
                            task_id: task_id.clone(),
                            expected_turn_id: turn.turn_id,
                            text: self.value("text", cx),
                            annotations: None,
                        }),
                        true,
                        cx,
                    ));
                }
                if let Some(pending) = runtime.and_then(|r| r.pending.as_ref()) {
                    body = body.child(format!(
                        "Pending {} · session {:?} · revision {:?}",
                        pending.kind, pending.session_id, pending.revision
                    ));
                    if let Some(description) = &pending.description {
                        body = body.child(text(description));
                    }
                    if let CodeData::Inline(choices) = &pending.available_choices {
                        for (index, choice) in choices.iter().enumerate() {
                            if let Some(identity) = choice
                                .decision_token
                                .as_deref()
                                .and_then(|token| owner?.runtime.approval_identity(token))
                            {
                                body =
                                    body.child(self.button(
                                        format!("runtime.approval.{index}"),
                                        choice.label.clone().unwrap_or_else(|| {
                                            "Submit exact approval decision".into()
                                        }),
                                        CodeOperation::CodeRuntimeApproval(
                                            CodeRuntimeApprovalParams {
                                                target: target.clone(),
                                                expected: expected.clone(),
                                                session_id: identity.session_id,
                                                approval_id: identity.approval_id,
                                                revision: identity.revision,
                                                decision_token: identity.decision_token,
                                            },
                                        ),
                                        true,
                                        cx,
                                    ));
                            }
                        }
                    }
                    if let Some(identity) = owner.and_then(|o| o.runtime.input_identity()) {
                        if let CodeData::Inline(questions) = &pending.questions {
                            for question in questions {
                                body = body.child(format!(
                                    "{}: {}",
                                    question.id,
                                    text(&question.question)
                                ));
                                body = body.child(format!(
                                    "Selection {:?} · minimum {:?} · maximum {:?}",
                                    question.selection.mode,
                                    question.selection.min_selections,
                                    question.selection.max_selections
                                ));
                                if let CodeData::Inline(options) = &question.options {
                                    for option in options {
                                        body = body.child(format!(
                                            "{}: {}",
                                            option.label,
                                            option
                                                .description
                                                .as_ref()
                                                .map(text)
                                                .unwrap_or_default()
                                        ));
                                    }
                                }
                            }
                        }
                        body = body.child(
                            Input::new(&self.inputs["answer"]).disabled(self.state.is_closing()),
                        );
                        for (operation, label) in [
                            (CodeRuntimeInputParamsOperation::Answer, "Answer questions"),
                            (CodeRuntimeInputParamsOperation::Cancel, "Cancel questions"),
                            (CodeRuntimeInputParamsOperation::Engage, "Engage questions"),
                        ] {
                            let answers = serde_json::from_str::<
                                Vec<CodeRuntimeInputParamsAnswersItem>,
                            >(&self.value("answer", cx))
                            .ok();
                            let valid = operation != CodeRuntimeInputParamsOperation::Answer
                                || answers.is_some();
                            body = body.child(self.button(
                                format!("runtime.input.{operation:?}"),
                                label.into(),
                                CodeOperation::CodeRuntimeInput(CodeRuntimeInputParams {
                                    target: target.clone(),
                                    expected: expected.clone(),
                                    task_id: task_id.clone(),
                                    session_id: identity.session_id.clone(),
                                    user_input_id: identity.user_input_id.clone(),
                                    turn_id: identity.turn_id.clone(),
                                    revision: identity.revision,
                                    operation,
                                    answers,
                                }),
                                valid,
                                cx,
                            ));
                        }
                    }
                }
            }
            RuntimePanelKind::Queue => {
                body = self.queue_body(body, &target, &task_id, &expected, &plain, cx);
            }
            RuntimePanelKind::Activity => {
                body = self.activity_body(body, &target, &task_id, &expected, &plain, cx);
            }
        }
        for receipt in self.state.receipts.iter().rev().take(8) {
            body = body.child(format!(
                "{} · {} · owner {:?} · {:?}",
                receipt.id,
                receipt.method.as_str(),
                receipt
                    .target
                    .as_ref()
                    .and_then(|target| target.task_id.as_ref()),
                receipt.outcome
            ));
        }
        let methods = match self.kind {
            RuntimePanelKind::Runtime => vec![
                CodeMethod::CodeRuntimeConnect,
                CodeMethod::CodeRuntimeModels,
                CodeMethod::CodeRuntimeApproval,
                CodeMethod::CodeRuntimeInput,
            ],
            RuntimePanelKind::Queue => vec![
                CodeMethod::CodeQueueAdd,
                CodeMethod::CodeQueueSteer,
                CodeMethod::CodeContextHandoff,
            ],
            RuntimePanelKind::Activity => vec![
                CodeMethod::CodeChildInspect,
                CodeMethod::CodeChildResume,
                CodeMethod::CodeSessionRecover,
                CodeMethod::CodeReviewerCreate,
            ],
        };
        if let Some(snapshot) = &self.state.snapshot {
            for method in methods {
                if let Some(availability) = snapshot.capabilities.availability.get(&method) {
                    if !availability.available {
                        body = body.child(format!(
                            "{}: {}",
                            method.as_str(),
                            availability
                                .reason
                                .as_deref()
                                .unwrap_or("Unavailable in this host")
                        ));
                    }
                }
            }
        }
        scrolled(body, self.kind.owner())
    }
}
fn scrolled(body: Div, id: &'static str) -> impl IntoElement {
    div().id(id).size_full().overflow_y_scroll().child(body)
}
fn cleanup_control(method: CodeMethod) -> bool {
    matches!(
        method,
        CodeMethod::CodeRuntimeDisconnect
            | CodeMethod::CodeWorkStop
            | CodeMethod::CodeChildStop
            | CodeMethod::CodeChildInterrupt
            | CodeMethod::CodeGoalPause
            | CodeMethod::CodeReviewerCancel
    )
}
fn text(value: &CodeText) -> String {
    match value {
        CodeData::Inline(s) => s.clone(),
        CodeData::Reference(_) => "Content requires paging; unavailable here.".into(),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        app_control,
        host_service::{HostConfig, HostOwner},
    };
    use ::core::prelude::v1::test;
    use std::{
        path::{Path, PathBuf},
        sync::Arc,
        time::Instant,
    };
    #[test]
    fn malformed_or_foreign_journal_evidence_keeps_input_unknown() {
        let target = Target {
            project_id: "project".into(),
            task_id: Some("task".into()),
        };
        let ticket = CodeTicket {
            id: "send-1".into(),
            generation: "generation".into(),
            selection_epoch: 4,
            target: Some(target.clone()),
            method: CodeMethod::CodeMessageSend,
            tasks_query: None,
        };
        let base = CodeResponse {
            protocol: 2,
            generation: ticket.generation.clone(),
            kind: "response".into(),
            request_id: ticket.id.clone(),
            method: ticket.method,
            error: None,
            result: Some(CodeResult::CodeMessageSend(MutationReceipt {
                operation_id: ticket.id.clone(),
                method: ticket.method,
                target: Some(target),
                outcome: CodeOutcome::Applied,
                state_revision: Revision(8),
                error: None,
                value: Some(CodeData::Inline(CodeMessageSendEvidence {
                    task_id: "task".into(),
                    receipt_id: None,
                    run_id: None,
                    message_id: Some("message-1".into()),
                    acceptance: "local-journal".into(),
                })),
            })),
        };
        assert_eq!(
            input_acknowledgement(&ticket, &Ok(Box::new(base.clone()))),
            InputAcknowledgement::LocalJournalSaved
        );
        let mut rejected = base.clone();
        let Some(CodeResult::CodeMessageSend(receipt)) = &mut rejected.result else {
            unreachable!()
        };
        receipt.outcome = CodeOutcome::Rejected;
        receipt.value = None;
        receipt.error = Some(CodeError {
            code: CodeErrorCode::Stale,
            message: "The selected owner changed".into(),
        });
        assert_eq!(
            input_acknowledgement(&ticket, &Ok(Box::new(rejected))),
            InputAcknowledgement::NotSent,
            "An explicit source rejection keeps input without inventing uncertainty"
        );
        for defect in [
            "generation",
            "request",
            "operation",
            "target",
            "task",
            "missing-message",
            "empty-message",
            "control-message",
            "runtime-receipt",
            "runtime-run",
            "unknown-acceptance",
            "unknown-outcome",
            "missing-value",
            "applied-error",
            "rejected-journal-value",
            "rejected-runtime-value",
            "rejected-foreign-value",
            "rejected-malformed-value",
        ] {
            let mut response = base.clone();
            if defect == "generation" {
                response.generation = "older-generation".into();
            }
            if defect == "request" {
                response.request_id = "old-send".into();
            }
            let Some(CodeResult::CodeMessageSend(receipt)) = &mut response.result else {
                unreachable!()
            };
            match defect {
                "operation" => receipt.operation_id = "old-send".into(),
                "target" => receipt.target.as_mut().unwrap().task_id = Some("other-task".into()),
                "unknown-outcome" => receipt.outcome = CodeOutcome::Unknown,
                "rejected-journal-value"
                | "rejected-runtime-value"
                | "rejected-foreign-value"
                | "rejected-malformed-value" => receipt.outcome = CodeOutcome::Rejected,
                "missing-value" => receipt.value = None,
                "applied-error" => {
                    receipt.error = Some(CodeError {
                        code: CodeErrorCode::Unknown,
                        message: "Unconfirmed".into(),
                    })
                }
                _ => {}
            }
            if let Some(CodeData::Inline(value)) = &mut receipt.value {
                match defect {
                    "task" => value.task_id = "other-task".into(),
                    "missing-message" => value.message_id = None,
                    "empty-message" => value.message_id = Some(String::new()),
                    "control-message" => value.message_id = Some("message\n".into()),
                    "runtime-receipt" => value.receipt_id = Some("execution-1".into()),
                    "runtime-run" => value.run_id = Some("run-1".into()),
                    "unknown-acceptance" => value.acceptance = "saved-maybe".into(),
                    "rejected-runtime-value" => {
                        value.acceptance = "accepted".into();
                        value.message_id = None;
                        value.receipt_id = Some("execution-1".into());
                        value.run_id = Some("run-1".into());
                    }
                    "rejected-foreign-value" => value.task_id = "other-task".into(),
                    "rejected-malformed-value" => value.message_id = Some(String::new()),
                    _ => {}
                }
            }
            let acknowledgement = input_acknowledgement(&ticket, &Ok(Box::new(response)));
            assert_eq!(acknowledgement, InputAcknowledgement::Unknown, "{defect}");
            let mut runtime = RuntimeViewState::default();
            runtime.set_input("Retain exact submitted text".into());
            runtime.begin_input(ticket.id.clone()).unwrap();
            runtime.finish_input(&ticket.id, acknowledgement.admission());
            assert_eq!(runtime.input(), "Retain exact submitted text", "{defect}");
            assert!(
                runtime.input_unknown() && !runtime.input_admissible(),
                "{defect}"
            );
        }
    }
    fn fixture_root_at(now_ms: u64) -> PathBuf {
        static NEXT_FIXTURE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        std::env::temp_dir().join(format!(
            "muse-runtime-panel-{}-{}-{}",
            std::process::id(),
            now_ms,
            NEXT_FIXTURE.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ))
    }
    #[test]
    fn fixture_roots_are_distinct_when_the_clock_millisecond_is_identical() {
        let roots: std::collections::BTreeSet<_> = (0..64)
            .map(|_| fixture_root_at(1_794_245_000_000))
            .collect();
        assert_eq!(
            roots.len(),
            64,
            "same-process fixtures must never share a root at the same clock millisecond"
        );
    }
    fn fixture_host() -> (
        PathBuf,
        Arc<musebench_platform::profile::PilotProfile>,
        HostOwner,
    ) {
        fixture_host_mode(false, None)
    }
    fn fixture_host_mode(
        runtime: bool,
        host_subdir: Option<&str>,
    ) -> (
        PathBuf,
        Arc<musebench_platform::profile::PilotProfile>,
        HostOwner,
    ) {
        let root = fixture_root_at(app_control::now_ms());
        std::fs::create_dir_all(root.join("profiles/run")).unwrap();
        std::fs::create_dir(root.join("project")).unwrap();
        std::fs::write(
            root.join("project/fixture.txt"),
            "Disposable synthetic runtime panel",
        )
        .unwrap();
        std::fs::write(root.join(".musebench-rust-pilot-fixture.json"),r#"{"schemaVersion":1,"purpose":"MuseBench disposable Rust migration fixture","seed":20261105}"#).unwrap();
        let profile = Arc::new(
            musebench_platform::profile::PilotProfile::open(&root, &root.join("profiles/run"))
                .unwrap(),
        );
        let (control, _) = app_control::channel("runtime-panel".into());
        let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../..")
            .canonicalize()
            .unwrap();
        let launch = if runtime {
            HostOwner::launch_native_runtime_fixture
        } else {
            HostOwner::launch
        };
        let owner = launch(
            profile.clone(),
            HostConfig {
                directory: host_subdir.map_or_else(|| repo.clone(), |dir| repo.join(dir)),
                node: repo.join("artifacts/rust-migration/runtime-download/node.exe"),
                generation: "runtime-panel".into(),
            },
            control,
        )
        .unwrap();
        let end = Instant::now() + Duration::from_secs(15);
        while !owner.handle.is_ready() {
            assert!(Instant::now() < end);
            std::thread::sleep(Duration::from_millis(5));
        }
        (root, profile, owner)
    }
    fn roundtrip(
        service: &mut CodeServiceHandle,
        state: &mut CodeViewState,
        operation: CodeOperation,
    ) {
        let mutation = operation.method().is_mutation();
        service
            .send(CodeCommand {
                selection_epoch: state.selection_epoch,
                target: state.active.clone(),
                operation,
            })
            .unwrap();
        for ticket in service.pending_tickets() {
            if !state.contains_pending(&ticket.id) {
                state.begin(ticket.clone()).unwrap();
            }
        }
        let end = Instant::now() + Duration::from_secs(15);
        loop {
            for event in service.poll() {
                state.apply(event).unwrap();
            }
            if service.pending_count() == 0 {
                break;
            }
            assert!(Instant::now() < end);
            std::thread::sleep(Duration::from_millis(5));
        }
        if mutation {
            assert_eq!(
                state.receipts.last().unwrap().outcome,
                ReceiptOutcome::Applied
            );
        }
    }
    fn poll_panel(cx: &mut VisualTestContext, panel: &Entity<RuntimePanel>) {
        let end = Instant::now() + Duration::from_secs(15);
        loop {
            cx.update(|window, cx| panel.update(cx, |panel, cx| panel.poll(window, cx)));
            if panel.read_with(cx, |panel, _| {
                panel.service.pending_count() == 0 && !panel.refresh_needed
            }) {
                break;
            }
            assert!(Instant::now() < end);
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    fn fixture_state(host: &HostHandle) -> (CodeServiceHandle, CodeViewState) {
        fixture_state_mode(host, CodeTaskCreateParamsMode::Muse)
    }
    fn fixture_state_mode(
        host: &HostHandle,
        mode: CodeTaskCreateParamsMode,
    ) -> (CodeServiceHandle, CodeViewState) {
        let mut service = CodeServiceHandle::new(host.clone(), "runtime-panel".into());
        let mut state = CodeViewState::new("runtime-panel".into());
        roundtrip(
            &mut service,
            &mut state,
            CodeOperation::CodeSnapshot(CodeSnapshotParams {}),
        );
        let create = CodeOperation::CodeProjectCreate(CodeProjectCreateParams {
            target: state.active.clone(),
            expected: CodeProjectCreateParamsExpected {
                selection: state.selection.clone(),
            },
            name: "Owned runtime panel".into(),
            goals: "Synthetic queue".into(),
            context: String::new(),
        });
        roundtrip(&mut service, &mut state, create);
        roundtrip(
            &mut service,
            &mut state,
            CodeOperation::CodeSnapshot(CodeSnapshotParams {}),
        );
        let create = CodeOperation::CodeTaskCreate(CodeTaskCreateParams {
            target: state.active.clone(),
            expected: CodeProjectCreateParamsExpected {
                selection: state.selection.clone(),
            },
            request: "Queue owner".into(),
            mode,
            run_options: None,
        });
        roundtrip(&mut service, &mut state, create);
        roundtrip(
            &mut service,
            &mut state,
            CodeOperation::CodeSnapshot(CodeSnapshotParams {}),
        );
        assert!(!state.snapshot.as_ref().unwrap().capabilities.real_providers);
        (service, state)
    }
    fn runtime_input_roundtrip(
        cx: &mut TestAppContext,
        mode: CodeTaskCreateParamsMode,
        unknown: bool,
        stale_control: bool,
    ) {
        cx.update(gpui_kit::init);
        let (fixture, profile, mut host) = fixture_host_mode(true, None);
        let manual = mode == CodeTaskCreateParamsMode::Manual;
        let (mut service, mut state) = fixture_state_mode(&host.handle, mode);
        let target = state.active.clone().unwrap();
        let expected = CodeProjectCreateParamsExpected {
            selection: state.selection.clone(),
        };
        roundtrip(
            &mut service,
            &mut state,
            CodeOperation::CodeRuntimeConnect(CodeRuntimeConnectParams {
                target: target.clone(),
                expected,
                transport: CodeRuntimeConnectParamsTransport::Exec,
                full_access: false,
                binary_capability: None,
                workspace_tools: None,
                workspace_toolset: None,
                tool_discovery: None,
            }),
        );
        let (root, cx) = cx.add_window_view(|window, cx| {
            let panel = cx
                .new(|cx| RuntimePanel::new(service, state, RuntimePanelKind::Runtime, window, cx));
            gpui_kit::component::Root::new(panel, window, cx)
        });
        let panel = root.read_with(cx, |root, _| {
            root.view().clone().downcast::<RuntimePanel>().unwrap()
        });
        poll_panel(cx, &panel);
        let submitted = if unknown {
            "[[fixture:unknown]]"
        } else {
            "[[fixture:complete]]"
        };
        for edit_after_dispatch in [false, true] {
            cx.update(|window, cx| {
                panel.update(cx, |panel, cx| {
                    panel.inputs["text"]
                        .update(cx, |input, cx| input.replace_all(submitted, window, cx));
                })
            });
            cx.update(|_, cx| {
                panel.update(cx, |panel, cx| {
                    assert!(panel.owner().unwrap().runtime.can_send());
                    assert_eq!(panel.owner().unwrap().runtime.input(), submitted);
                    if stale_control {
                        let stale = panel.control(CodeOperation::CodeMessageSend(CodeMessageSendParams {
                            target: target.clone(), expected: panel.expected(), text: "Old rendered input".into(),
                            mode: None, files: None, images: None, annotations: None,
                        }));
                        panel.dispatch(stale, cx);
                        assert_eq!(panel.service.pending_count(), 0, "A stale rendered Send must not dispatch older text or own the newer input");
                        assert_eq!(panel.input_requests.len(), 0);
                    }
                    let op = CodeOperation::CodeMessageSend(CodeMessageSendParams {
                        target: target.clone(),
                        expected: panel.expected(),
                        text: panel.value("text", cx),
                        mode: None,
                        files: None,
                        images: None,
                        annotations: None,
                    });
                    panel.dispatch(panel.control(op), cx);
                    assert_eq!(panel.input_requests.len(), 1);
                })
            });
            if edit_after_dispatch {
                cx.update(|window, cx| {
                    panel.update(cx, |panel, cx| {
                        panel.inputs["text"].update(cx, |input, cx| {
                            input.replace_all("Later unsent input", window, cx)
                        });
                    })
                });
            }
            poll_panel(cx, &panel);
            panel.read_with(cx, |panel, cx| {
                assert_eq!(panel.value("text", cx), if unknown { submitted } else if edit_after_dispatch { "Later unsent input" } else { "" }, "Only a known acknowledgement of the exact submitted text may clear the native input");
                assert_eq!(panel.owner().unwrap().runtime.input_unknown(), unknown);
                if manual {
                    assert!(panel.status.contains("Saved to local journal"), "Actual status after journal acknowledgement: {:?}", panel.status);
                    assert!(!panel.status.contains("accepted by runtime"));
                    assert!(matches!(&panel.owner().unwrap().activity.session.as_ref().unwrap().execution_receipts, CodeData::Inline(receipts) if receipts.is_empty()), "Saving a journal message must not invent runtime execution acceptance");
                }
            });
            if unknown {
                cx.update(|_, cx| {
                    panel.update(cx, |panel, cx| {
                        assert!(
                            !panel.state.is_closing(),
                            "Exercise the unknown fence while the panel is open"
                        );
                        let count = panel.state.receipts.len();
                        let op = CodeOperation::CodeMessageSend(CodeMessageSendParams {
                            target: target.clone(),
                            expected: panel.expected(),
                            text: submitted.into(),
                            mode: None,
                            files: None,
                            images: None,
                            annotations: None,
                        });
                        panel.dispatch(panel.control(op), cx);
                        assert_eq!(
                            panel.service.pending_count(),
                            0,
                            "Unknown input must not replay before close"
                        );
                        assert_eq!(panel.input_requests.len(), 0);
                        assert_eq!(panel.state.receipts.len(), count);
                        assert_eq!(panel.value("text", cx), submitted);
                        assert!(panel.owner().unwrap().runtime.input_unknown());
                    })
                });
            }
            let close_id = format!("input-close-{edit_after_dispatch}");
            let receipt = cx
                .update(|window, cx| {
                    panel.update(cx, |panel, cx| {
                        panel.close(
                            SurfaceClose::Begin {
                                request_id: close_id.clone(),
                            },
                            window,
                            cx,
                        )
                    })
                })
                .unwrap();
            assert_eq!(receipt.unknown, unknown);
            assert_eq!(receipt.confirmed, !unknown);
            assert_eq!(receipt.persisted, !unknown && !edit_after_dispatch);
            assert_eq!(receipt.dirty, unknown || edit_after_dispatch);
            if unknown {
                cx.update(|window, cx| {
                    panel.update(cx, |panel, cx| {
                        assert!(!panel.resume_close(&close_id, window, cx));
                        let count = panel.state.receipts.len();
                        let op = CodeOperation::CodeMessageSend(CodeMessageSendParams {
                            target: target.clone(),
                            expected: panel.expected(),
                            text: submitted.into(),
                            mode: None,
                            files: None,
                            images: None,
                            annotations: None,
                        });
                        panel.dispatch(panel.control(op), cx);
                        assert_eq!(panel.service.pending_count(), 0);
                        assert_eq!(
                            panel.state.receipts.len(),
                            count,
                            "Unknown input must never replay"
                        );
                    })
                });
                break;
            }
            cx.update(|window, cx| {
                panel.update(cx, |panel, cx| {
                    assert!(panel.resume_close(&close_id, window, cx))
                })
            });
            poll_panel(cx, &panel);
        }
        assert!(host.shutdown().fully_confirmed());
        drop(panel);
        drop(root);
        drop(host);
        drop(profile);
        std::fs::remove_dir_all(fixture).unwrap();
    }
    #[gpui_kit::test]
    fn actual_manual_local_journal_receipt_clears_exact_input_and_confirms_close(
        cx: &mut TestAppContext,
    ) {
        runtime_input_roundtrip(cx, CodeTaskCreateParamsMode::Manual, false, false);
    }
    #[gpui_kit::test]
    fn actual_muse_accepted_receipt_preserves_later_input(cx: &mut TestAppContext) {
        runtime_input_roundtrip(cx, CodeTaskCreateParamsMode::Muse, false, false);
    }
    #[gpui_kit::test]
    fn actual_uncertain_runtime_input_stays_fenced_without_replay(cx: &mut TestAppContext) {
        runtime_input_roundtrip(cx, CodeTaskCreateParamsMode::Muse, true, false);
    }
    #[gpui_kit::test]
    fn actual_stale_rendered_send_cannot_own_newer_input(cx: &mut TestAppContext) {
        runtime_input_roundtrip(cx, CodeTaskCreateParamsMode::Manual, false, true);
    }
    #[gpui_kit::test]
    fn actual_queue_control_holds_exact_owner_and_close_drains(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (fixture, profile, mut owner) = fixture_host();
        let (mut service, mut state) = fixture_state(&owner.handle);
        let target = state.active.clone().unwrap();
        let expected = CodeProjectCreateParamsExpected {
            selection: state.selection.clone(),
        };
        let long_text = "界".repeat(7000);
        roundtrip(
            &mut service,
            &mut state,
            CodeOperation::CodeQueueAdd(CodeQueueAddParams {
                target: target.clone(),
                expected: expected.clone(),
                text: long_text.clone(),
                mode: None,
                files: None,
                images: None,
                annotations: None,
                run_options: None,
            }),
        );
        let (root, cx) = cx.add_window_view(|window, cx| {
            let panel =
                cx.new(|cx| RuntimePanel::new(service, state, RuntimePanelKind::Queue, window, cx));
            gpui_kit::component::Root::new(panel, window, cx)
        });
        let panel = root.read_with(cx, |root, _| {
            root.view().clone().downcast::<RuntimePanel>().unwrap()
        });
        poll_panel(cx, &panel);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                let control = panel.control(CodeOperation::CodeQueuePause(panel.plain().unwrap()));
                panel.dispatch(control, cx);
            })
        });
        poll_panel(cx, &panel);
        panel.read_with(cx, |panel, _| {
            assert!(panel.owner().unwrap().queue.held());
            let CodeData::Inline(items) = &panel
                .owner()
                .unwrap()
                .queue
                .observed
                .as_ref()
                .unwrap()
                .items
            else {
                panic!("The bounded queue list must be hydrated");
            };
            assert!(
                matches!(&items[0].text,CodeData::Inline(text) if text==&long_text),
                "Long Unicode queue text must be read exactly through the existing content reader"
            );
            assert_eq!(
                panel.state.receipts.last().unwrap().outcome,
                ReceiptOutcome::Applied
            );
        });
        // Inject an unresolved presentation receipt. The real host remains fixture-only;
        // granting the local control does not grant the source runtime capability.
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.state.receipts.push(CodeReceipt {
                    id: "fixture-unknown".into(),
                    method: CodeMethod::CodeMessageSend,
                    target: Some(target.clone()),
                    outcome: ReceiptOutcome::Unknown,
                });
                panel
                    .state
                    .snapshot
                    .as_mut()
                    .unwrap()
                    .capabilities
                    .availability
                    .insert(
                        CodeMethod::CodeRuntimeDisconnect,
                        CodeAvailability {
                            available: true,
                            reason: None,
                        },
                    );
                let before = panel.service.pending_count();
                let replay = panel.control(CodeOperation::CodeQueuePause(panel.plain().unwrap()));
                panel.dispatch(replay, cx);
                assert_eq!(panel.service.pending_count(), before);
                let disconnect =
                    panel.control(CodeOperation::CodeRuntimeDisconnect(panel.plain().unwrap()));
                panel.dispatch(disconnect, cx);
                assert_eq!(
                    panel.service.pending_count(),
                    before + 1,
                    "Cleanup must reach the real host while replay is fenced"
                );
            })
        });
        poll_panel(cx, &panel);
        panel.read_with(cx, |panel, _| {
            assert!(
                panel.state.has_unknown(),
                "Cleanup and refresh cannot erase the unresolved receipt"
            )
        });
        cx.update(|_, cx| {
            panel.update(cx, |panel, _| {
                panel.state.receipts.retain(|r| r.id != "fixture-unknown")
            })
        });
        // Capture a real callback, navigate locally, and prove it cannot admit into the replacement selection.
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                let control = panel.control(CodeOperation::CodeQueuePause(panel.plain().unwrap()));
                let before = panel.service.pending_count();
                panel.state.select(Some(Target {
                    project_id: target.project_id.clone(),
                    task_id: Some("replacement".into()),
                }));
                panel.dispatch(control, cx);
                assert_eq!(panel.service.pending_count(), before);
            })
        });
        let receipt = cx
            .update(|window, cx| {
                panel.update(cx, |panel, cx| {
                    assert!(panel
                        .close(
                            SurfaceClose::Poll {
                                request_id: "foreign".into()
                            },
                            window,
                            cx
                        )
                        .is_none());
                    panel.close(
                        SurfaceClose::Begin {
                            request_id: "close-owned".into(),
                        },
                        window,
                        cx,
                    )
                })
            })
            .unwrap();
        assert!(receipt.confirmed && !receipt.busy && !receipt.unknown);
        assert_eq!(receipt.owner_id, "code-queue");
        assert!(owner.shutdown().fully_confirmed());
        drop(panel);
        drop(root);
        drop(owner);
        drop(profile);
        std::fs::remove_dir_all(fixture).unwrap();
    }
    #[gpui_kit::test]
    fn all_runtime_surface_hooks_preserve_dirty_buffers_and_exact_close(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (fixture, profile, mut owner) = fixture_host();
        let (setup_service, setup_state) = fixture_state(&owner.handle);
        drop(setup_service);
        drop(setup_state);
        let lifecycle: LifecycleBindings = Rc::new(std::cell::RefCell::new(BTreeMap::new()));
        for kind in [
            RuntimePanelKind::Runtime,
            RuntimePanelKind::Queue,
            RuntimePanelKind::Activity,
        ] {
            let (root, cx) = cx.add_window_view(|window, cx| {
                let surface = match kind {
                    RuntimePanelKind::Runtime => native_surface_with_hooks(
                        &owner.handle,
                        "runtime-panel",
                        &lifecycle,
                        window,
                        cx,
                    ),
                    RuntimePanelKind::Queue => crate::prompt_queue::native_surface_with_hooks(
                        &owner.handle,
                        "runtime-panel",
                        &lifecycle,
                        window,
                        cx,
                    ),
                    RuntimePanelKind::Activity => {
                        crate::session_activity::native_surface_with_hooks(
                            &owner.handle,
                            "runtime-panel",
                            &lifecycle,
                            window,
                            cx,
                        )
                    }
                }
                .unwrap();
                assert_eq!(surface.owner_id, kind.owner());
                gpui_kit::component::Root::new(surface.view, window, cx)
            });
            let panel = root.read_with(cx, |root, _| {
                root.view().clone().downcast::<RuntimePanel>().unwrap()
            });
            poll_panel(cx, &panel);
            let hooks = lifecycle.borrow().get(kind.owner()).cloned().unwrap();
            let visibility = hooks.visibility.unwrap();
            let resume = hooks.resume_close.unwrap();
            let snapshot = hooks.snapshot.unwrap();
            cx.update(|window, cx| {
                visibility(false, window, cx).unwrap();
                panel.update(cx, |panel, cx| {
                    panel.inputs["text"].update(cx, |input, cx| {
                        input.set_value("Retain this private fixture buffer", window, cx)
                    })
                });
            });
            let observation = cx.update(|_, cx| snapshot(cx));
            assert_eq!(observation["visible"], false);
            assert!(!observation
                .to_string()
                .contains("Retain this private fixture buffer"));
            let request = format!("{}-close", kind.owner());
            let receipt = cx
                .update(|window, cx| {
                    panel.update(cx, |panel, cx| {
                        panel.close(
                            SurfaceClose::Begin {
                                request_id: request.clone(),
                            },
                            window,
                            cx,
                        )
                    })
                })
                .unwrap();
            assert!(
                receipt.confirmed
                    && receipt.dirty
                    && !receipt.persisted
                    && !receipt.unknown
                    && !receipt.busy
            );
            panel.read_with(cx, |panel, cx| {
                assert!(panel
                    .inputs
                    .values()
                    .all(|input| !input.read(cx).is_editable()))
            });
            cx.update(|window, cx| {
                assert!(!resume("foreign", window, cx));
                assert!(resume(&request, window, cx));
                panel.update(cx, |panel, cx| {
                    assert_eq!(
                        panel.value("text", cx),
                        "Retain this private fixture buffer"
                    );
                    assert!(panel.inputs["text"].read(cx).is_editable());
                    panel.inputs["text"].update(cx, |input, cx| input.set_value("", window, cx));
                });
                visibility(true, window, cx).unwrap();
            });
            poll_panel(cx, &panel);
            let receipt = cx
                .update(|window, cx| {
                    panel.update(cx, |panel, cx| {
                        panel.close(
                            SurfaceClose::Begin {
                                request_id: format!("{}-final", kind.owner()),
                            },
                            window,
                            cx,
                        )
                    })
                })
                .unwrap();
            assert!(receipt.confirmed && receipt.persisted && !receipt.dirty && !receipt.unknown);
            drop(panel);
            drop(root);
        }
        assert!(owner.shutdown().fully_confirmed());
        drop(owner);
        drop(profile);
        std::fs::remove_dir_all(fixture).unwrap();
    }
    fn successive_native_operations(cx: &mut TestAppContext, handoff: bool) {
        cx.update(gpui_kit::init);
        // The later ordinary host requires reviewedWorkflow, which the pilot
        // adapter cannot supply. Exercise the last matching pilot controller
        // (compat-fixtures.py workflow), including its real queue receipts.
        let (fixture, profile, mut owner) = if handoff {
            fixture_host()
        } else {
            fixture_host_mode(false, Some("rust/target/workflow-pilot-294bbeed"))
        };
        let (mut service, mut state) = fixture_state(&owner.handle);
        let source = state.active.clone().unwrap();
        let recipient = if handoff {
            let expected = CodeProjectCreateParamsExpected {
                selection: state.selection.clone(),
            };
            roundtrip(
                &mut service,
                &mut state,
                CodeOperation::CodeTaskCreate(CodeTaskCreateParams {
                    target: Some(source.clone()),
                    expected,
                    request: "Owned recipient".into(),
                    mode: CodeTaskCreateParamsMode::Muse,
                    run_options: None,
                }),
            );
            roundtrip(
                &mut service,
                &mut state,
                CodeOperation::CodeSnapshot(CodeSnapshotParams {}),
            );
            let recipient = state.active.as_ref().unwrap().task_id.clone().unwrap();
            let select = CodeOperation::CodeTaskSelect(CodeProjectSelectParams {
                target: state.active.clone(),
                expected: CodeProjectCreateParamsExpected {
                    selection: state.selection.clone(),
                },
                id: source.task_id.clone().unwrap(),
            });
            roundtrip(&mut service, &mut state, select);
            roundtrip(
                &mut service,
                &mut state,
                CodeOperation::CodeSnapshot(CodeSnapshotParams {}),
            );
            recipient
        } else {
            let save = CodeOperation::CodeWorkflowSave(CodeWorkflowSaveParams {
                target: source.clone(), expected: CodeProjectCreateParamsExpected { selection: state.selection.clone() },
                workflow: serde_json::from_value(serde_json::json!({"id":"repeat-workflow","title":"Repeat workflow","scope":[],"checks":["test"],"phases":[{"title":"Inspect","instructions":"Inspect the objective","budget":"standard"}]})).unwrap(),
            });
            roundtrip(&mut service, &mut state, save);
            String::new()
        };
        let (root, cx) = cx.add_window_view(|window, cx| {
            let panel =
                cx.new(|cx| RuntimePanel::new(service, state, RuntimePanelKind::Queue, window, cx));
            gpui_kit::component::Root::new(panel, window, cx)
        });
        let panel = root.read_with(cx, |root, _| {
            root.view().clone().downcast::<RuntimePanel>().unwrap()
        });
        poll_panel(cx, &panel);
        let mut operation_ids = Vec::new();
        for text in ["First distinct objective", "Second distinct objective"] {
            let operation_id = cx.update(|_, cx| {
                panel.update(cx, |panel, cx| {
                    let operation = if handoff {
                        CodeOperation::CodeContextHandoff(CodeContextHandoffParams {
                            target: source.clone(),
                            expected: panel.expected(),
                            id: format!("handoff-{}", source.task_id.as_deref().unwrap()),
                            source_task_id: source.task_id.clone().unwrap(),
                            target_task_id: recipient.clone(),
                            text: text.into(),
                            files: vec![],
                        })
                    } else {
                        CodeOperation::CodeWorkflowQueue(CodeWorkflowQueueParams {
                            target: source.clone(),
                            expected: panel.expected(),
                            id: "repeat-workflow".into(),
                            task_id: source.task_id.clone().unwrap(),
                            workflow_id: "repeat-workflow".into(),
                            objective: text.into(),
                        })
                    };
                    let callback = panel.control(operation);
                    panel.dispatch(callback.clone(), cx);
                    let admitted = panel.service.pending_count();
                    panel.dispatch(callback, cx);
                    assert_eq!(
                        panel.service.pending_count(),
                        admitted,
                        "Pending operation cannot replay"
                    );
                    assert_eq!(panel.operation_requests.len(), 1);
                    panel.operation_requests.values().next().unwrap().clone()
                })
            });
            assert!(
                !operation_ids.contains(&operation_id),
                "Every new operation requires a fresh source identity"
            );
            operation_ids.push(operation_id);
            poll_panel(cx, &panel);
            panel.read_with(cx, |panel, _| assert!(panel.operation_requests.is_empty()));
        }
        if handoff {
            cx.update(|_, cx| {
                panel.update(cx, |panel, cx| {
                    let select = CodeOperation::CodeTaskSelect(CodeProjectSelectParams {
                        target: panel.state.active.clone(),
                        expected: panel.expected(),
                        id: recipient.clone(),
                    });
                    panel.send(select).unwrap();
                    cx.notify();
                })
            });
            poll_panel(cx, &panel);
        }
        let items = panel.read_with(cx, |panel, _| {
            let CodeData::Inline(items) = &panel
                .owner()
                .unwrap()
                .queue
                .observed
                .as_ref()
                .unwrap()
                .items
            else {
                panic!("Queue hydration");
            };
            items.clone()
        });
        assert_eq!(
            items.len(),
            2,
            "Distinct native operations must each reach the real controller"
        );
        for (item, text) in items
            .iter()
            .zip(["First distinct objective", "Second distinct objective"])
        {
            assert!(matches!(&item.text, CodeData::Inline(value) if value.contains(text)));
        }
        let uncertain = cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                let operation = CodeOperation::CodeWorkflowQueue(CodeWorkflowQueueParams {
                    target: panel.state.active.clone().unwrap(),
                    expected: panel.expected(),
                    id: "uncertain-template".into(),
                    task_id: panel
                        .state
                        .active
                        .as_ref()
                        .unwrap()
                        .task_id
                        .clone()
                        .unwrap(),
                    workflow_id: "missing-owned-workflow".into(),
                    objective: "Retain the unknown operation".into(),
                });
                let callback = panel.control(operation);
                panel.dispatch(callback.clone(), cx);
                callback
            })
        });
        poll_panel(cx, &panel);
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                assert!(
                    panel.state.has_unknown(),
                    "Real controller failure remains uncertain"
                );
                let pending = panel.service.pending_count();
                let retained_identity = panel.operation_requests.clone();
                assert_eq!(
                    retained_identity.len(),
                    1,
                    "Unknown outcome keeps its exact source identity"
                );
                panel.dispatch(uncertain, cx);
                assert_eq!(
                    panel.operation_requests, retained_identity,
                    "Unknown operation identity must not be replaced"
                );
                assert_eq!(
                    panel.service.pending_count(),
                    pending,
                    "Uncertain callback cannot acquire a fresh identity and replay"
                );
            })
        });
        assert!(owner.shutdown().fully_confirmed());
        drop(panel);
        drop(root);
        drop(owner);
        drop(profile);
        std::fs::remove_dir_all(fixture).unwrap();
    }
    #[gpui_kit::test]
    fn successive_native_workflows_are_distinct(cx: &mut TestAppContext) {
        successive_native_operations(cx, false);
    }
    #[gpui_kit::test]
    fn successive_native_handoffs_are_distinct(cx: &mut TestAppContext) {
        successive_native_operations(cx, true);
    }
    #[gpui_kit::test]
    fn native_inputs_use_source_utf16_limits(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (fixture, profile, mut owner) = fixture_host();
        let (service, state) = fixture_state(&owner.handle);
        let (root, cx) = cx.add_window_view(|window, cx| {
            let panel =
                cx.new(|cx| RuntimePanel::new(service, state, RuntimePanelKind::Queue, window, cx));
            gpui_kit::component::Root::new(panel, window, cx)
        });
        let panel = root.read_with(cx, |root, _| {
            root.view().clone().downcast::<RuntimePanel>().unwrap()
        });
        poll_panel(cx, &panel);
        for text in ["界".repeat(7000), "🦀".repeat(8000)] {
            cx.update(|window, cx| {
                panel.update(cx, |panel, cx| {
                    panel.inputs["text"]
                        .update(cx, |input, cx| input.replace_all(text.clone(), window, cx));
                    assert!(
                        panel.value("text", cx) == text,
                        "Source-valid UTF-16 text must survive real InputState validation"
                    );
                    let operation = CodeOperation::CodeQueueAdd(CodeQueueAddParams {
                        target: panel.state.active.clone().unwrap(),
                        expected: panel.expected(),
                        text: panel.value("text", cx),
                        mode: None,
                        files: None,
                        images: None,
                        annotations: None,
                        run_options: None,
                    });
                    panel.dispatch(panel.control(operation), cx);
                })
            });
            poll_panel(cx, &panel);
            panel.read_with(cx, |panel, _| {
                assert_eq!(
                    panel.state.receipts.last().unwrap().outcome,
                    ReceiptOutcome::Applied
                )
            });
        }
        cx.update(|window, cx| {
            panel.update(cx, |panel, cx| {
                let before = panel.value("text", cx);
                panel.inputs["text"].update(cx, |input, cx| {
                    input.replace_all("🦀".repeat(8001), window, cx)
                });
                assert_eq!(
                    panel.value("text", cx),
                    before,
                    "Supplementary scalars count as two UTF-16 units"
                );
                let goal = "界".repeat(400);
                panel.inputs["goal"]
                    .update(cx, |input, cx| input.replace_all(goal.clone(), window, cx));
                assert_eq!(panel.value("goal", cx), goal);
                assert!(
                    field_text_valid("goal", &panel.value("goal", cx)),
                    "The native goal action must admit 400 CJK units"
                );
                panel.inputs["goal"].update(cx, |input, cx| {
                    input.replace_all("界".repeat(1001), window, cx)
                });
                assert_eq!(
                    panel.value("goal", cx),
                    goal,
                    "Goal edit limit is 1000 UTF-16 units"
                );
                let operation = CodeOperation::CodeGoalSet(CodeGoalSetParams {
                    target: panel.state.active.clone().unwrap(),
                    expected: panel.expected(),
                    objective: panel.value("goal", cx),
                    status: CodeGoalSetParamsStatus::Active,
                });
                panel.dispatch(panel.control(operation), cx);
            })
        });
        poll_panel(cx, &panel);
        panel.read_with(cx, |panel, _| {
            assert_eq!(
                panel.state.receipts.last().unwrap().outcome,
                ReceiptOutcome::Applied
            )
        });
        assert!(owner.shutdown().fully_confirmed());
        drop(panel);
        drop(root);
        drop(owner);
        drop(profile);
        std::fs::remove_dir_all(fixture).unwrap();
    }
}

#[cfg(test)]
mod hydration_settlement_tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn hydration_settlement_preserves_foreign_ticket() {
        let mut state = CodeViewState::new("generation".into());
        let ticket = CodeTicket {
            id: "request".into(), generation: "generation".into(),
            selection_epoch: 0, target: None, method: CodeMethod::CodeSnapshot,
            tasks_query: None,
        };
        state.begin(ticket.clone()).unwrap();
        let mut foreign = ticket.clone();
        foreign.selection_epoch = 1;
        assert!(!settle_hydration(&mut state, foreign, CodeFailure::Rejected));
        assert!(state.contains_pending("request"));
        assert!(settle_hydration(&mut state, ticket, CodeFailure::Rejected));
        assert!(!state.contains_pending("request"));
    }
}
