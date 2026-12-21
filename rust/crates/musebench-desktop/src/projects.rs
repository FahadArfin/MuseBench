//! Native project/task/worktree navigation over safe Code DTOs only.
#[path = "project_folder.rs"]
mod project_folder;
use crate::{
    code_service::{CodeCommand, CodeServiceHandle},
    continuation_shell::{NativeSurface, SurfaceClose},
    host_service::HostHandle,
};
use gpui_kit::{
    component::{
        button::Button,
        input::{Input, InputEvent, InputState, Textarea, TextareaState},
        Disableable,
    },
    prelude::FluentBuilder,
    *,
};
use musebench_core::{code_protocol::*, code_state::*, model::CodeContentDocument, protocol::Revision};
use sha2::{Digest, Sha256};
use musebench_platform::background::OwnerReceipt;
use std::{collections::BTreeMap, rc::Rc, time::{Duration, Instant}};
#[derive(Default)]
struct Buffer {
    text: String,
    persisted: String,
}
struct SavedForm {
    key: String,
    text: String,
}
struct PendingProjectFolder {generation:String,selection:String,target:Option<Target>,deadline:Instant}
impl PendingProjectFolder {
    fn matches(&self,generation:&str,selection:&str,target:&Option<Target>)->bool {
        self.generation==generation && self.selection==selection && same_target(&self.target,target)
    }
}
fn project_folder_failure_outcome(failure:&CodeFailure)->Option<CodeOutcome>{
    match failure {
        CodeFailure::Rejected | CodeFailure::Conflict | CodeFailure::Stale=>Some(CodeOutcome::Rejected),
        CodeFailure::Disconnected | CodeFailure::Unknown=>None,
    }
}
fn content_host_failure(error: musebench_bridge::HostError) -> CodeFailure {
    use musebench_bridge::HostError;
    match error {
        HostError::Rejected => CodeFailure::Rejected,
        HostError::Conflict => CodeFailure::Conflict,
        HostError::Stale => CodeFailure::Stale,
        HostError::Disconnected => CodeFailure::Disconnected,
        HostError::UnknownOutcome => CodeFailure::Unknown,
    }
}
fn content_state_failure(error: CodeStateError) -> CodeFailure {
    match error {
        CodeStateError::StaleGeneration | CodeStateError::StaleSelection => CodeFailure::Stale,
        _ => CodeFailure::Rejected,
    }
}
struct ProjectsHydration {
    original: CodeTicket,
    response: CodeResponse,
    document: CodeContentDocument,
    host_revision: Revision,
    chunk_id: Option<String>,
    digest: Option<Sha256>,
}

fn content_digest_chunk(
    digest: &mut Option<Sha256>,
    encoding: &ContentEncoding,
    text: &str,
    last: bool,
) -> Result<Option<String>, ()> {
    let digest = digest.get_or_insert_with(|| {
        let mut value = Sha256::new();
        value.update(b"{\"encoding\":");
        value.update(serde_json::to_vec(encoding).expect("fixed content encoding"));
        value.update(b",\"text\":\"");
        value
    });
    let escaped = serde_json::to_string(text).map_err(|_| ())?;
    digest.update(&escaped.as_bytes()[1..escaped.len() - 1]);
    if !last {
        return Ok(None);
    }
    digest.update(b"\"}");
    Ok(Some(format!("{:x}", digest.clone().finalize())))
}

fn hydrated_projects_result(method: CodeMethod, value: serde_json::Value) -> Option<CodeResult> {
    match method {
        CodeMethod::CodeSnapshot => serde_json::from_value(value)
            .ok()
            .map(|v| CodeResult::CodeSnapshot(CodeData::Inline(v))),
        CodeMethod::CodeProjectsPage => serde_json::from_value(value)
            .ok()
            .map(|v| CodeResult::CodeProjectsPage(CodeData::Inline(v))),
        CodeMethod::CodeTasksPage => serde_json::from_value(value)
            .ok()
            .map(|v| CodeResult::CodeTasksPage(CodeData::Inline(v))),
        CodeMethod::CodeWorktreesRead => serde_json::from_value(value)
            .ok()
            .map(|v| CodeResult::CodeWorktreesRead(CodeData::Inline(v))),
        _ => None,
    }
}

pub struct ProjectsView {
    service: CodeServiceHandle,
    pub state: CodeViewState,
    inputs: BTreeMap<&'static str, Entity<InputState>>,
    long_inputs: BTreeMap<&'static str, Entity<TextareaState>>,
    buffers: BTreeMap<String, Buffer>,
    task_modes: BTreeMap<String, CodeTaskCreateParamsMode>,
    saved: BTreeMap<String, Vec<SavedForm>>,
    subscriptions: Vec<Subscription>,
    started: bool,
    refresh_needed: bool,
    hydrations: BTreeMap<String, ProjectsHydration>,
    content_unavailable: bool,
    status: String,
    close_request: Option<String>,
    project_folder: Option<project_folder::ProjectFolder>,
    folder_host: Option<HostHandle>,
    folder_visible: bool,
    pending_project_folder: Option<PendingProjectFolder>,
}
const FIELDS: [(&str, &str); 12] = [
    ("name", "New project name"),
    ("goals", "Project goals"),
    ("context", "Project context"),
    ("task", "New chat request"),
    ("title", "Rename selected chat"),
    ("instructions", "Project instructions"),
    ("memories", "Global lessons and memory"),
    ("branch", "New worktree branch"),
    ("base", "Base branch or commit (HEAD)"),
    ("lesson_title", "Lesson title"),
    ("lesson_text", "Lesson text"),
    ("lesson_message", "Source message ID"),
];
impl ProjectsView {
    pub fn new(
        service: CodeServiceHandle,
        state: CodeViewState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut this = Self {
            service,
            state,
            inputs: BTreeMap::new(),
            long_inputs: BTreeMap::new(),
            buffers: BTreeMap::new(),
            task_modes: BTreeMap::new(),
            saved: BTreeMap::new(),
            subscriptions: vec![],
            started: false,
            refresh_needed: false,
            hydrations: BTreeMap::new(),
            content_unavailable: false,
            status: String::new(),
            close_request: None,
            project_folder: None,
            folder_host: None,
            folder_visible: true,
            pending_project_folder: None,
        };
        for (field, label) in FIELDS {
            if matches!(field, "instructions" | "memories") {
                let input = cx.new(|cx| TextareaState::new(window, cx).auto_grow(3, 8).placeholder(label));
                this.subscriptions.push(cx.subscribe_in(&input, window, move |this, input, event, _, cx| {
                    if matches!(event, InputEvent::Change) && !this.state.is_closing() {
                        let key = this.form_key(field);
                        this.buffers.entry(key).or_default().text = input.read(cx).value().to_string();
                        cx.notify();
                    }
                }));
                this.long_inputs.insert(field, input);
                continue;
            }
            let input = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(label)
                    .validate(|text, _| text.len() <= 16384)
            });
            this.subscriptions.push(cx.subscribe_in(
                &input,
                window,
                move |this, input, event, _, cx| {
                    if matches!(event, InputEvent::Change) && !this.state.is_closing() {
                        let key = this.form_key(field);
                        let value = input.read(cx).value().to_string();
                        let buffer = this.buffers.entry(key).or_default();
                        buffer.text = value;
                        cx.notify();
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
    fn form_key(&self, field: &str) -> String {
        let owner = if field == "memories" {
            String::new()
        } else {
            self.state.active.as_ref().map_or_else(String::new, |t| {
                format!(
                    "{}:{}:{}",
                    t.project_id.len(),
                    t.project_id,
                    t.task_id.as_deref().unwrap_or("")
                )
            })
        };
        format!("{owner}/{field}")
    }
    fn value(&self, field: &str, cx: &App) -> String {
        if let Some(input) = self.long_inputs.get(field) { input.read(cx).value().to_string() }
        else { self.inputs[field].read(cx).value().to_string() }
    }
    fn target(&self) -> Option<Target> {
        self.state.active.clone()
    }
    fn expected(&self) -> CodeProjectCreateParamsExpected {
        CodeProjectCreateParamsExpected {
            selection: self.state.selection.clone(),
        }
    }
    fn task_mode(&self) -> CodeTaskCreateParamsMode {
        self.task_modes
            .get(&self.form_key("task"))
            .cloned()
            .unwrap_or(CodeTaskCreateParamsMode::Manual)
    }
    fn create_task(&mut self, cx: &mut Context<Self>) {
        self.dispatch(
            CodeOperation::CodeTaskCreate(CodeTaskCreateParams {
                target: self.target(),
                expected: self.expected(),
                request: self.value("task", cx),
                mode: self.task_mode(),
                run_options: None,
            }),
            &["task"],
            cx,
        );
    }
    // Keep the creation controls erased at this boundary: Projects' main
    // render frame must retain room on the native 1 MiB stack.
    #[inline(never)]
    fn render_task_creation(&self, cx: &mut Context<Self>) -> AnyElement {
        let mode = self.task_mode();
        let busy = self.state.busy(&self.target());
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child("New chat mode")
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        Button::new("code.task.mode.manual")
                            .debug_selector(|| "code.task.mode.manual".into())
                            .label(if mode == CodeTaskCreateParamsMode::Manual { "• Manual" } else { "Manual" })
                            .disabled(self.state.is_closing())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.task_modes.insert(this.form_key("task"), CodeTaskCreateParamsMode::Manual);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("code.task.mode.muse")
                            .debug_selector(|| "code.task.mode.muse".into())
                            .label(if mode == CodeTaskCreateParamsMode::Muse { "• Muse" } else { "Muse" })
                            .disabled(self.state.is_closing())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.task_modes.insert(this.form_key("task"), CodeTaskCreateParamsMode::Muse);
                                cx.notify();
                            })),
                    ),
            )
            .child(if mode == CodeTaskCreateParamsMode::Muse {
                "Muse chat · Create saves the chat. Connect and Send are separate runtime actions; access and approval settings apply there."
            } else {
                "Manual chat · Keep a local journal for work you perform yourself."
            })
            .child(Input::new(&self.inputs["task"]).aria_label("New chat request"))
            .child(
                Button::new("code.task.create")
                    .debug_selector(|| "code.task.create".into())
                    .label(if mode == CodeTaskCreateParamsMode::Muse { "Create Muse chat" } else { "Create manual chat" })
                    .disabled(busy || self.target().is_none() || self.availability(CodeMethod::CodeTaskCreate).is_some())
                    .on_click(cx.listener(|this, _, _, cx| this.create_task(cx))),
            )
            .into_any_element()
    }
    fn availability(&self, method: CodeMethod) -> Option<String> {
        if self.state.is_closing() {
            return Some("Code is draining outstanding operations.".into());
        }
        if !self.service.is_ready() {
            return Some("Waiting for the owned fixture host.".into());
        }
        let Some(snapshot) = &self.state.snapshot else {
            return Some("Waiting for a current Code snapshot.".into());
        };
        match snapshot.capabilities.availability.get(&method) {
            Some(a) if a.available => None,
            Some(a) => {
                Some(a.reason.clone().unwrap_or_else(|| {
                    "This capability is unavailable in the fixture host.".into()
                }))
            }
            None => Some("The host did not grant this capability.".into()),
        }
    }
    fn dispatch(&mut self, operation: CodeOperation, fields: &[&str], cx: &mut Context<Self>) {
        let method = operation.method();
        if matches!(&operation, CodeOperation::CodeInstructionsSet(_) | CodeOperation::CodeMemoriesSet(_)) && !self.content_current() {
            self.status = "Project content is not current and complete. Nothing was submitted.".into();
            cx.notify();
            return;
        }
        if let CodeOperation::CodeMemoriesSet(params) = &operation {
            if self.state.snapshot.as_ref().is_none_or(|s| inline_text(&s.memories).is_none()) || params.text.encode_utf16().count() > 1500 {
                self.status = "Global memory is not fully loaded or exceeds its save limit. Nothing was submitted.".into();
                cx.notify();
                return;
            }
        }
        if let CodeOperation::CodeInstructionsSet(params) = &operation {
            if !self.instructions_available()
                || params.text.encode_utf16().count() > 4000
                || self
                    .target()
                    .is_none_or(|target| target.project_id != params.project_id)
                || !same_target(&Some(params.target.clone()), &self.target())
            {
                self.status =
                    "The selected project's instructions are not loaded. Nothing was submitted."
                        .into();
                cx.notify();
                return;
            }
        }
        if let CodeOperation::CodeTasksPage(params) = &operation {
            let expected = self.state.tasks_page_params(params.cursor.is_some());
            if expected.as_ref().is_none_or(|expected| {
                expected.project_id != params.project_id
                    || expected.include_archived != params.include_archived
                    || expected.cursor != params.cursor
            }) {
                self.status = "The chat page no longer matches the current project and archive filter. Nothing was submitted.".into();
                cx.notify();
                return;
            }
        }
        if let Some(reason) = self.availability(method) {
            self.status = reason;
            return;
        }
        let target = self.target();
        if method.is_mutation()
            && !matches!(
                method,
                CodeMethod::CodeProjectSelect | CodeMethod::CodeTaskSelect
            )
            && self.state.busy(&target)
        {
            self.status = "This target already has an outstanding operation.".into();
            return;
        }
        let forms: Vec<_> = fields
            .iter()
            .map(|field| SavedForm {
                key: self.form_key(field),
                text: self.value(field, cx),
            })
            .collect();
        self.send(operation, forms);
        cx.notify();
    }
    fn content_current(&self) -> bool {
        self.hydrations.is_empty() && !self.content_unavailable && !self.refresh_needed
            && !self.service.pending_tickets().any(|ticket| matches!(ticket.method, CodeMethod::CodeSnapshot | CodeMethod::CodeProjectsPage))
            && self.state.snapshot.as_ref().is_some_and(|s| s.revision >= self.state.revision)
    }
    fn instructions_available(&self) -> bool {
        self.content_current() && self.state.selected_instructions().is_some()
    }
    fn next_chats_params(&self) -> Option<CodeTasksPageParams> {
        self.state.tasks_page_params(true)
    }
    fn toggle_archived_chats(&mut self, cx: &mut Context<Self>) {
        self.state
            .set_include_archived(!self.state.include_archived);
        if let Some(params) = self.state.tasks_page_params(false) {
            self.dispatch(CodeOperation::CodeTasksPage(params), &[], cx);
        }
        cx.notify();
    }
    fn navigation_busy(&self) -> bool {
        self.service.pending_tickets().any(|ticket| {
            matches!(
                ticket.method,
                CodeMethod::CodeProjectSelect
                    | CodeMethod::CodeTaskSelect
                    | CodeMethod::CodeProjectCreate
                    | CodeMethod::CodeProjectOpen
                    | CodeMethod::CodeTaskCreate
                    | CodeMethod::CodeWorktreeOpen
                    | CodeMethod::CodeWorktreeCreate
                    | CodeMethod::CodeWorktreeRecover
            )
        })
    }
    fn send(&mut self, operation: CodeOperation, forms: Vec<SavedForm>) {
        match self.service.send(CodeCommand {
            selection_epoch: self.state.selection_epoch,
            target: self.target(),
            operation,
        }) {
            Ok(()) => {
                for ticket in self.service.pending_tickets() {
                    if !self.state.contains_pending(&ticket.id) {
                        if self.state.begin(ticket.clone()).is_err() {
                            self.status =
                                "Code operation tracking is unavailable; close remains blocked."
                                    .into();
                            return;
                        }
                        if !forms.is_empty() {
                            self.saved.insert(ticket.id.clone(), forms);
                            break;
                        }
                    }
                }
            }
            Err(_) => {
                self.status =
                    "The shared host is busy or unavailable. No operation was admitted.".into()
            }
        }
    }
    fn hydration_failed(&mut self, job: ProjectsHydration, failure: CodeFailure) -> CodeEvent {
        self.content_unavailable = true;
        self.status = match failure {
            CodeFailure::Disconnected => "The project connection was lost. Reconnect and refresh before editing.",
            CodeFailure::Unknown => "The project content read could not be confirmed. Refresh before editing.",
            CodeFailure::Stale | CodeFailure::Conflict => "Project content changed during loading. Refresh before editing.",
            CodeFailure::Rejected => "Referenced project content could not be loaded safely. Refresh before editing.",
        }.into();
        CodeEvent::Completed {
            ticket: job.original,
            result: Err(failure),
        }
    }
    fn pump_content(&mut self, job: &mut ProjectsHydration) -> Result<(), CodeFailure> {
        if self.state.is_closing() || self.state.pending_count() >= 31 {
            return Err(CodeFailure::Rejected);
        }
        let reference = job.document.next_reference().ok_or(CodeFailure::Rejected)?;
        let before: std::collections::BTreeSet<_> = self
            .service
            .pending_tickets()
            .map(|t| t.id.clone())
            .collect();
        self.service
            .send(CodeCommand {
                selection_epoch: job.original.selection_epoch,
                target: job.original.target.clone(),
                operation: CodeOperation::MessageTextRead(MessageTextReadParams {
                    body_ref: reference.body_ref,
                    cursor: job.document.cursor(),
                }),
            })
            .map_err(content_host_failure)?;
        let ticket = self
            .service
            .pending_tickets()
            .find(|t| !before.contains(&t.id))
            .cloned()
            .ok_or(CodeFailure::Rejected)?;
        job.chunk_id = Some(ticket.id.clone());
        self.state.begin(ticket).map_err(content_state_failure)
    }
    fn hydrate_event(&mut self, event: CodeEvent) -> Option<CodeEvent> {
        let CodeEvent::Completed { ticket, result } = event else {
            return Some(event);
        };
        let key = self
            .hydrations
            .iter()
            .find(|(_, job)| job.chunk_id.as_deref() == Some(ticket.id.as_str()))
            .map(|(id, _)| id.clone());
        if let Some(key) = key {
            let mut job = self.hydrations.remove(&key).expect("owned content read");
            let discharged = self.state.apply(CodeEvent::Completed {
                ticket: ticket.clone(),
                result: result.clone(),
            });
            if discharged.is_err()
                || self.state.is_closing()
                || job.original.selection_epoch != self.state.selection_epoch
                || job.host_revision != self.state.revision
                || !same_target(&job.original.target, &self.target())
            {
                self.refresh_needed = true;
                return Some(self.hydration_failed(job, CodeFailure::Stale));
            }
            let response = match result {
                Ok(response) => response,
                Err(failure) => return Some(self.hydration_failed(job, failure)),
            };
            let Some(chunk) = (match response.result {
                Some(CodeResult::MessageTextRead(CodeData::Inline(CodeTextChunk::Content(
                    chunk,
                )))) => Some(chunk),
                _ => None,
            }) else {
                return Some(self.hydration_failed(job, CodeFailure::Rejected));
            };
            let Some(reference) = job.document.next_reference() else {
                return Some(self.hydration_failed(job, CodeFailure::Rejected));
            };
            let retained = self
                .hydrations
                .values()
                .map(|h| h.document.retained_bytes())
                .sum::<usize>();
            if retained
                .saturating_add(job.document.retained_bytes())
                .saturating_add(chunk.text.len())
                > 8 * 1024 * 1024
            {
                return Some(self.hydration_failed(job, CodeFailure::Rejected));
            }
            let final_chunk = chunk.next_cursor.is_none();
            let digest = match content_digest_chunk(
                &mut job.digest,
                &reference.encoding,
                &chunk.text,
                final_chunk,
            ) {
                Ok(value) => value,
                Err(_) => return Some(self.hydration_failed(job, CodeFailure::Rejected)),
            };
            if job.document.apply(&ticket.generation, chunk).is_err()
                || digest
                    .as_ref()
                    .is_some_and(|value| value != &reference.hash)
                || retained.saturating_add(job.document.retained_bytes()) > 8 * 1024 * 1024
            {
                return Some(self.hydration_failed(job, CodeFailure::Rejected));
            }
            if final_chunk {
                job.digest = None;
            }
            job.chunk_id = None;
            if job.document.next_reference().is_some() {
                if let Err(error) = self.pump_content(&mut job) {
                    return Some(self.hydration_failed(job, error));
                }
                self.hydrations.insert(key, job);
                return None;
            }
            let ProjectsHydration {
                original,
                mut response,
                document,
                ..
            } = job;
            let Some(value) = hydrated_projects_result(original.method, document.into_value())
            else {
                self.content_unavailable = true;
                return Some(CodeEvent::Completed {
                    ticket: original,
                    result: Err(CodeFailure::Rejected),
                });
            };
            response.result = Some(value);
            return Some(CodeEvent::Completed {
                ticket: original,
                result: Ok(Box::new(response)),
            });
        }
        if matches!(
            ticket.method,
            CodeMethod::CodeSnapshot
                | CodeMethod::CodeProjectsPage
                | CodeMethod::CodeTasksPage
                | CodeMethod::CodeWorktreesRead
        ) {
            if let Ok(mut response) = result {
                if response.error.is_none() {
                    if let Some(value) = response
                        .result
                        .as_ref()
                        .and_then(|value| serde_json::to_value(value).ok())
                    {
                        let Ok(mut document) =
                            CodeContentDocument::new(self.state.generation.clone(), value)
                        else {
                            self.content_unavailable = true;
                            return Some(CodeEvent::Completed {
                                ticket,
                                result: Err(CodeFailure::Rejected),
                            });
                        };
                        if document.next_reference().is_some() {
                            if self.state.is_closing()
                                || self.hydrations.len() >= 4
                                || self
                                    .hydrations
                                    .values()
                                    .map(|h| h.document.retained_bytes())
                                    .sum::<usize>()
                                    .saturating_add(document.retained_bytes())
                                    > 8 * 1024 * 1024
                            {
                                self.content_unavailable = true;
                                return Some(CodeEvent::Completed {
                                    ticket,
                                    result: Err(CodeFailure::Rejected),
                                });
                            }
                            response.result = None;
                            let key = ticket.id.clone();
                            let mut job = ProjectsHydration {
                                original: ticket,
                                response: *response,
                                document,
                                host_revision: self.state.revision,
                                chunk_id: None,
                                digest: None,
                            };
                            if let Err(error) = self.pump_content(&mut job) {
                                return Some(self.hydration_failed(job, error));
                            }
                            self.hydrations.insert(key, job);
                            return None;
                        }
                    }
                }
                return Some(CodeEvent::Completed {
                    ticket,
                    result: Ok(response),
                });
            }
            return Some(CodeEvent::Completed { ticket, result });
        }
        Some(CodeEvent::Completed { ticket, result })
    }
    fn refresh(&mut self) {
        if self.state.is_closing() {
            return;
        }
        self.send(CodeOperation::CodeSnapshot(CodeSnapshotParams {}), vec![]);
    }
    fn sync_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.hydrate_inputs(window, cx, true);
    }
    fn hydrate_inputs(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        refresh_clean_buffers: bool,
    ) {
        let instruction = self.state.selected_instructions().map(str::to_owned);
        let memories = self
            .state
            .snapshot
            .as_ref()
            .and_then(|s| inline_text(&s.memories))
            .map(str::to_owned);
        for (field, _) in FIELDS {
            let default = match field {
                "instructions" => {
                    let Some(text) = &instruction else {
                        let key = self.form_key(field);
                        let text = self
                            .buffers
                            .get(&key)
                            .map_or_else(String::new, |buffer| buffer.text.clone());
                        self.long_inputs[field]
                            .update(cx, |input, cx| input.set_value(text, window, cx));
                        continue;
                    };
                    text.clone()
                }
                "memories" => {
                    let Some(text) = &memories else {
                        let key = self.form_key(field);
                        let text = self.buffers.get(&key).map_or_else(String::new, |buffer| buffer.text.clone());
                        self.long_inputs[field].update(cx, |input, cx| input.set_value(text, window, cx));
                        continue;
                    };
                    text.clone()
                },
                "base" => "HEAD".into(),
                _ => String::new(),
            };
            let key = self.form_key(field);
            let buffer = self.buffers.entry(key).or_insert_with(|| Buffer {
                text: default.clone(),
                persisted: default.clone(),
            });
            // A later safe snapshot may refresh a clean persisted editor. It
            // must never overwrite text edited since the submitted save.
            if refresh_clean_buffers
                && matches!(field, "instructions" | "memories")
                && buffer.text == buffer.persisted
            {
                buffer.text = default.clone();
                buffer.persisted = default;
            }
            let text = buffer.text.clone();
            if let Some(input) = self.long_inputs.get(field) {
                input.update(cx, |input, cx| input.set_value(text.clone(), window, cx));
                if input.read(cx).value().as_ref() != text.as_str() {
                    self.content_unavailable = true;
                    self.status = "The editor could not preserve the loaded text. Editing and saving are disabled.".into();
                }
            } else {
                self.inputs[field].update(cx, |input, cx| input.set_value(text, window, cx));
            }
        }
    }
    pub(crate) fn request_project_folder(&mut self,generation:String,selection:String,target:Option<Target>,window:&mut Window,cx:&mut Context<Self>){
        if !self.folder_visible || self.state.is_closing() || self.close_request.is_some() || generation!=self.state.generation || selection.is_empty() {return;}
        if self.project_folder.is_none(){self.status="Project folder picker unavailable.".into();cx.notify();return;}
        let Some(deadline)=Instant::now().checked_add(Duration::from_secs(8)) else {return};
        self.pending_project_folder=Some(PendingProjectFolder{generation,selection,target,deadline});
        self.status="Preparing the project folder picker.".into();
        self.drive_project_folder_intent(window,cx);
    }
    fn set_project_visible(&mut self,visible:bool,cx:&mut Context<Self>){
        // Hidden retained views still consume outstanding receipts, but do not
        // start background metadata reads. Reopening gets the current owner.
        if visible && !self.folder_visible { self.refresh_needed=true; }
        self.folder_visible=visible;
        if !visible && self.pending_project_folder.take().is_some() {self.status="Project folder request cancelled.".into();}
        if let Some(folder)=self.project_folder.as_mut(){folder.set_visible(visible);}
        cx.notify();
    }
    fn drive_project_folder_intent(&mut self,window:&mut Window,cx:&mut Context<Self>){
        let Some(intent)=self.pending_project_folder.as_ref() else{return};
        if !self.folder_visible || self.state.is_closing() || self.close_request.is_some() || self.service.is_closed() || Instant::now()>=intent.deadline {
            self.pending_project_folder=None;self.status="Project folder request expired or was cancelled.".into();cx.notify();return;
        }
        if self.state.snapshot.is_none() || !self.service.is_ready() || self.navigation_busy(){return;}
        if !intent.matches(&self.state.generation,&self.state.selection,&self.target()) {
            self.pending_project_folder=None;self.status="Project selection changed; no folder opened.".into();cx.notify();return;
        }
        if let Some(reason)=self.availability(CodeMethod::CodeProjectOpen) {
            self.pending_project_folder=None;self.status=reason;cx.notify();return;
        }
        if self.project_folder.as_ref().is_some_and(|folder|folder.unknown()) {
            self.pending_project_folder=None;self.status="Project folder operation requires review.".into();cx.notify();return;
        }
        if self.project_folder.as_ref().is_none_or(|folder|!folder.ready()){return;}
        self.pending_project_folder=None;
        self.begin_project_folder(window,cx);
    }
    pub(crate) fn begin_project_folder(&mut self,window:&mut Window,cx:&mut Context<Self>){
        if !self.folder_visible || self.state.is_closing() || self.navigation_busy() || self.availability(CodeMethod::CodeProjectOpen).is_some(){return;}
        let binding=project_folder::Binding{target:self.target(),selection:self.state.selection.clone()};
        if let Some(folder)=self.project_folder.as_mut(){if folder.begin(binding,window,cx){self.status="Choose a folder within the disposable fixture.".into();}}
        cx.notify();
    }
    fn poll_project_folder(&mut self,window:&mut Window,cx:&mut Context<Self>){
        let binding=project_folder::Binding{target:self.target(),selection:self.state.selection.clone()};
        let Some((captured,capability))=self.project_folder.as_mut().and_then(|folder|folder.poll(&binding,window,cx)) else{return};
        if self.state.is_closing() || self.navigation_busy() || self.availability(CodeMethod::CodeProjectOpen).is_some(){if let Some(folder)=self.project_folder.as_mut(){folder.discard_ready();}return;}
        let before:std::collections::BTreeSet<_>=self.service.pending_tickets().map(|t|t.id.clone()).collect();
        let operation=CodeOperation::CodeProjectOpen(CodeProjectOpenParams{target:captured.target.clone(),expected:CodeProjectCreateParamsExpected{selection:captured.selection},project_capability:capability});
        let sent=self.service.send(CodeCommand{selection_epoch:self.state.selection_epoch,target:captured.target,operation}).is_ok();
        let ticket=if sent {self.service.pending_tickets().find(|t|t.method==CodeMethod::CodeProjectOpen&&!before.contains(&t.id)).cloned()} else {None};
        match ticket {Some(ticket)=>{let id=ticket.id.clone();if let Some(folder)=self.project_folder.as_mut(){folder.dispatched(id);}if self.state.begin(ticket).is_err(){self.status="Project open tracking unavailable; retained owner requires review.".into();}},None=>{if let Some(folder)=self.project_folder.as_mut(){folder.discard_ready();}self.status="Project open was not admitted.".into();}}
    }
    fn poll(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.poll_project_folder(window,cx);
        if self.folder_visible && !self.started && self.service.is_ready() && !self.state.is_closing() {
            self.refresh();
            self.started = self.service.pending_count() > 0;
            if self.started { self.refresh_needed = false; }
        }
        let events = self.service.poll();
        // A save may settle while closing and defer its safe read. Idle polls
        // must still reach the refresh condition after editing is resumed.
        let before = self.target();
        let mut changed = false;
        let mut snapshot = false;
        let mut project_page = false;
        for event in events {
            let Some(event) = self.hydrate_event(event) else { changed = true; continue; };
            let folder_outcome=match &event {
                CodeEvent::Completed{ticket,result} if ticket.method==CodeMethod::CodeProjectOpen => {
                    let outcome=match result {
                        Ok(response)=>response.result.as_ref().and_then(CodeResult::mutation_identity).map(|r|r.outcome.clone()).or_else(||response.error.as_ref().filter(|error|!matches!(error.code,CodeErrorCode::Unknown)).map(|_|CodeOutcome::Rejected)),
                        Err(failure)=>project_folder_failure_outcome(failure),
                    };
                    Some((ticket.id.clone(),outcome))
                },
                _=>None,
            };
            let completion = match &event {
                CodeEvent::Completed { ticket, result } => Some((
                    ticket.id.clone(),
                    ticket.method,
                    result
                        .as_ref()
                        .ok()
                        .and_then(|r| r.result.as_ref())
                        .and_then(CodeResult::mutation_identity)
                        .is_some_and(|r| matches!(r.outcome, CodeOutcome::Applied)),
                    result.is_err(),
                    result
                        .as_ref()
                        .ok()
                        .and_then(|r| r.result.as_ref())
                        .is_some_and(|result| {
                            matches!(
                                result,
                                CodeResult::CodeSnapshot(CodeData::Inline(_))
                                    | CodeResult::CodeProjectsPage(CodeData::Inline(_))
                            )
                        }),
                )),
                _ => None,
            };
            let invalidated = matches!(event, CodeEvent::Invalidated { .. });
            let accepted = self.state.apply(event);
            if let Some((id,outcome))=folder_outcome {if let Some(folder)=self.project_folder.as_mut(){folder.receipt(&id,if accepted.is_ok(){outcome.as_ref()}else{None});}}
            if let Err(error) = accepted {
                if !matches!(error, CodeStateError::StaleSelection) {
                    self.status = "Code rejected a response identity; close remains blocked if its receipt is outstanding.".into();
                }
                changed = true;
                continue;
            }
            if let Some((id, method, applied, failed, loaded)) = completion {
                snapshot |= loaded && method == CodeMethod::CodeSnapshot;
                project_page |= loaded && method == CodeMethod::CodeProjectsPage;
                if let Some(forms) = self.saved.remove(&id) {
                    if applied {
                        for form in forms {
                            if let Some(buffer) = self.buffers.get_mut(&form.key) {
                                buffer.persisted = form.text;
                            }
                        }
                    }
                }
                if method.is_mutation() {
                    self.refresh_needed = true;
                    self.status = if applied {
                        "Operation applied; refreshing safe project data."
                    } else {
                        "Operation did not confirm success. See the retained operation receipt."
                    }
                    .into();
                }
                if failed {
                    self.status="The Code request did not complete successfully. Check retained receipts before retrying.".into();
                }
            }
            if invalidated {
                self.refresh_needed = true;
            }
            changed = true;
        }
        if snapshot { self.content_unavailable = false; }
        if (snapshot || project_page) && !self.state.is_closing() {
            self.sync_inputs(window, cx);
        }
        if snapshot && self.folder_visible && !self.state.is_closing() {
            if self.state.include_archived {
                if let Some(params) = self.state.tasks_page_params(false) {
                    self.dispatch(CodeOperation::CodeTasksPage(params), &[], cx);
                }
            }
            if let Some(target) = self.target() {
                self.send(
                    CodeOperation::CodeWorktreesRead(CodeWorktreesReadParams {
                        project_id: target.project_id,
                    }),
                    vec![],
                );
            }
        }
        if !same_target(&before, &self.target()) && !snapshot {
            self.sync_inputs(window, cx);
        }
        if self.folder_visible && self.refresh_needed && self.state.pending_count() == 0 && !self.state.is_closing() {
            self.refresh_needed = false;
            self.refresh();
        }
        self.drive_project_folder_intent(window,cx);
        if changed {
            cx.notify();
        }
    }
    pub fn resume_close(
        &mut self,
        request_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.project_folder.as_mut().is_some_and(|folder|!folder.close_ready()) {return false;}
        if self.close_request.as_deref() != Some(request_id)
            || !self.state.is_closing()
            || self.service.pending_count() != 0
            || self.state.pending_count() != 0
            || self.state.has_unknown()
            || self.project_folder.as_ref().is_some_and(|folder|folder.unknown())
            || !self.service.resume_close()
        {
            return false;
        }
        if !self.state.resume_close() {
            return false;
        }
        if let Some(host)=&self.folder_host {self.project_folder=project_folder::ProjectFolder::new(host,window).ok();}
        self.close_request = None;
        // Preserve settled saves even if their snapshot is stale, while also
        // initializing forms first loaded by a snapshot that settled in close.
        self.hydrate_inputs(window, cx, false);
        cx.notify();
        true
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
                self.pending_project_folder=None;
                if let Some(folder)=self.project_folder.as_mut(){folder.begin_close();}
                self.state.begin_close();
                self.service.begin_close();
                request_id
            }
            SurfaceClose::Poll { request_id } => request_id,
        };
        if self.close_request.as_deref() != Some(id.as_str()) {
            return None;
        }
        self.poll(window, cx);
        if self.service.pending_count() != 0 || self.state.pending_count() != 0 || self.project_folder.as_mut().is_some_and(|folder|!folder.close_ready()) {
            return None;
        }
        let dirty =
            self.buffers.values().any(|b| b.text != b.persisted) || self.state.has_dirty_drafts();
        let unknown = self.state.has_unknown() || self.project_folder.as_ref().is_some_and(|folder|folder.unknown());
        Some(OwnerReceipt {
            owner_id: "code-projects".into(),
            persisted: !dirty && !unknown,
            dirty,
            busy: false,
            confirmed: !unknown,
            unknown,
        })
    }
    fn set_task_flags(&mut self, action: &str, cx: &mut Context<Self>) {
        let (pinned, archived) = match action {
            "pin" => (Some(true), None),
            "unpin" => (Some(false), None),
            "archive" => (None, Some(true)),
            "restore" => (None, Some(false)),
            _ => return,
        };
        if let Some(target) = self.target() {
            if let Some(id) = target.task_id.clone() {
                self.dispatch(
                    CodeOperation::CodeTaskFlags(CodeTaskFlagsParams {
                        target,
                        expected: self.expected(),
                        id,
                        pinned,
                        archived,
                    }),
                    &[],
                    cx,
                );
            }
        }
    }
    fn select_project(&mut self, id: String, cx: &mut Context<Self>) {
        self.dispatch(
            CodeOperation::CodeProjectSelect(CodeProjectSelectParams {
                target: self.target(),
                expected: self.expected(),
                id,
            }),
            &[],
            cx,
        );
    }
    fn select_task(&mut self, id: String, cx: &mut Context<Self>) {
        self.dispatch(
            CodeOperation::CodeTaskSelect(CodeProjectSelectParams {
                target: self.target(),
                expected: self.expected(),
                id,
            }),
            &[],
            cx,
        );
    }
    fn worktree(&mut self, id: String, action: &str, cx: &mut Context<Self>) {
        let Some(target) = self.target() else { return };
        let params = CodeWorktreeOpenParams {
            project_id: target.project_id.clone(),
            target,
            expected: self.expected(),
            id,
        };
        let operation = match action {
            "archive" => CodeOperation::CodeWorktreeArchive(params),
            "restore" => CodeOperation::CodeWorktreeRestore(params),
            _ => CodeOperation::CodeWorktreeOpen(params),
        };
        self.dispatch(operation, &[], cx);
    }
}
fn inline_text(text: &CodeText) -> Option<&str> {
    match text {
        CodeData::Inline(text) => Some(text),
        CodeData::Reference(_) => None,
    }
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
    native_surface_with_hooks(host, generation, &Default::default(), window, cx)
}
pub fn native_surface_with_hooks(
    host: &HostHandle,
    generation: &str,
    lifecycle: &crate::continuation_shell::LifecycleBindings,
    window: &mut Window,
    cx: &mut App,
) -> Result<NativeSurface, &'static str> {
    let service = CodeServiceHandle::new(host.clone(), generation.into());
    let state = CodeViewState::new(generation.into());
    let folder=project_folder::ProjectFolder::new(host,window).ok();
    let view = cx.new(|cx| {let mut view=ProjectsView::new(service, state, window, cx);view.folder_host=Some(host.clone());view.project_folder=folder;view});
    let close_view = view.clone();
    let resume_view = view.clone();
    let snapshot_view = view.clone();
    let visibility_view = view.downgrade();
    lifecycle.borrow_mut().insert("code-projects".into(), crate::continuation_shell::SurfaceHooks {
        visibility: Some(Rc::new(move |visible,_,cx| visibility_view.update(cx,|view,cx|view.set_project_visible(visible,cx)).map_err(|_|"Projects view unavailable"))),
        resume_close: Some(Rc::new(move |id, window, cx| {
            resume_view.update(cx, |view, cx| view.resume_close(id, window, cx))
        })),
        snapshot: Some(Rc::new(move |cx| {
            let view = snapshot_view.read(cx);
            serde_json::json!({"pending":view.service.pending_count(),"closing":view.close_request.is_some(),"unknown":view.state.has_unknown()})
        })),
        ..Default::default()
    });
    Ok(NativeSurface {
        view: view.into(),
        owner_id: "code-projects".into(),
        close: Rc::new(move |request, window, cx| {
            close_view.update(cx, |view, cx| view.close(request, window, cx))
        }),
    })
}
// Each helper finishes its builder temporaries before the next section is
// constructed. Keep the same Div/child order; no extra layout wrappers or state.
impl ProjectsView {
    #[inline(never)]
    fn render_sidebar(&self, cx: &mut Context<Self>) -> AnyElement {
        let target = self.target();
        let busy = self.state.busy(&target);
        let ready = self.state.snapshot.is_some() && !self.state.is_closing();
        let navigation_busy = self.navigation_busy();
        let mut projects = div()
            .w_64()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .child("Projects and chats")
            .child(
                Button::new("code.tasks.archived")
                    .label(if self.state.include_archived {
                        "Hide archived chats"
                    } else {
                        "Show archived chats"
                    })
                    .disabled(
                        target.is_none() || self.availability(CodeMethod::CodeTasksPage).is_some(),
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_archived_chats(cx))),
            );
        if let Some(snapshot) = &self.state.snapshot {
            for project in &snapshot.projects.items {
                if let CodeData::Inline(project) = project {
                    let id = project.id.clone();
                    let selected = target.as_ref().is_some_and(|t| t.project_id == id);
                    projects = projects.child(
                        Button::new(SharedString::from(format!("code.project.{}", project.id)))
                            .label(format!(
                                "{}{}",
                                if selected { "• " } else { "" },
                                project.name
                            ))
                            .disabled(
                                !ready
                                    || navigation_busy
                                    || self.availability(CodeMethod::CodeProjectSelect).is_some(),
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.select_project(id.clone(), cx)
                            })),
                    );
                } else {
                    projects = projects.child("Project details require native content paging and are unavailable in this view.");
                }
            }
            for task in &snapshot.tasks.items {
                if let CodeData::Inline(task) = task {
                    let id = task.id.clone();
                    let selected = target
                        .as_ref()
                        .is_some_and(|t| t.task_id.as_ref() == Some(&id));
                    projects = projects.child(
                        Button::new(SharedString::from(format!("code.task.{}", task.id)))
                            .label(format!(
                                "{}{}{}",
                                if selected { "• " } else { "" },
                                task.title,
                                if task.archived == Some(true) {
                                    " (archived)"
                                } else {
                                    ""
                                }
                            ))
                            .disabled(
                                !ready
                                    || navigation_busy
                                    || self.availability(CodeMethod::CodeTaskSelect).is_some(),
                            )
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.select_task(id.clone(), cx)),
                            ),
                    );
                } else {
                    projects = projects.child("Chat details require native content paging and are unavailable in this view.");
                }
            }
            if let Some(cursor) = &snapshot.projects.next_cursor {
                let cursor = cursor.clone();
                projects = projects.child(
                    Button::new("code.projects.more")
                        .label("Next projects page")
                        .disabled(busy)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.dispatch(
                                CodeOperation::CodeProjectsPage(CodeProjectsPageParams {
                                    cursor: Some(cursor.clone()),
                                    page_size: Some(50),
                                }),
                                &[],
                                cx,
                            )
                        })),
                );
            }
            if self.next_chats_params().is_some() {
                projects = projects.child(
                    Button::new("code.tasks.more")
                        .label("Next chats page")
                        .disabled(busy)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(params) = this.next_chats_params() {
                                this.dispatch(CodeOperation::CodeTasksPage(params), &[], cx);
                            }
                        })),
                );
            }
        }
        projects
            .id("code.projects.sidebar")
            .overflow_y_scroll()
            .into_any_element()
    }
    #[inline(never)]
    fn render_project_creation(&self, cx: &mut Context<Self>) -> Div {
        let target = self.target();
        let busy = self.state.busy(&target);
        let fields = &self.inputs;
        let content=div().flex_1().min_w_0().flex().flex_col().gap_2().p_4().child("Code · Projects and worktrees").child("Fixture workspace · Muse CLI remains authoritative for runtime and provider access.")
   .child(Button::new("code.refresh").label("Refresh projects").disabled(self.state.is_closing()||!self.service.is_ready()||self.state.pending_count()!=0).on_click(cx.listener(|this,_,_,cx|{this.refresh();cx.notify();})))
   .child(Input::new(&fields["name"]).aria_label("New project name"))
   .child(Input::new(&fields["goals"]).aria_label("Project goals"))
   .child(Input::new(&fields["context"]).aria_label("Project context"))
   .child(Button::new("code.project.create").label("Create project").disabled(busy||self.availability(CodeMethod::CodeProjectCreate).is_some()).on_click(cx.listener(|this,_,_,cx|this.dispatch(CodeOperation::CodeProjectCreate(CodeProjectCreateParams{target:this.target(),expected:this.expected(),name:this.value("name",cx),goals:this.value("goals",cx),context:this.value("context",cx)}),&["name","goals","context"],cx))))
   .child(Button::new("code.project.open").label("Open fixture folder").disabled(busy||self.pending_project_folder.is_some()||self.navigation_busy()||self.availability(CodeMethod::CodeProjectOpen).is_some()||self.project_folder.as_ref().is_none_or(|folder|!folder.ready())).on_click(cx.listener(|this,_,window,cx|this.begin_project_folder(window,cx))))
   .child("Folder opening is limited to the disposable fixture workspace.")
   .when_some(self.project_folder.as_ref(),|view,folder|view.child(folder.status.clone()))
;
        content
    }
    #[inline(never)]
    fn render_task_actions(&self, mut content: Div, cx: &mut Context<Self>) -> Div {
        let target = self.target();
        let busy = self.state.busy(&target);
        let fields = &self.inputs;
        content = content
            .child(Input::new(&fields["title"]).aria_label("Rename selected chat"))
            .child(
                Button::new("code.task.rename")
                    .label("Rename selected chat")
                    .disabled(
                        busy || target.as_ref().and_then(|t| t.task_id.as_ref()).is_none()
                            || self.availability(CodeMethod::CodeTaskRename).is_some(),
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(target) = this.target() {
                            this.dispatch(
                                CodeOperation::CodeTaskRename(CodeTaskRenameParams {
                                    id: target.task_id.clone(),
                                    target,
                                    expected: this.expected(),
                                    title: this.value("title", cx),
                                }),
                                &["title"],
                                cx,
                            );
                        }
                    })),
            );
        for (action, label) in [
            ("archive", "Archive chat"),
            ("restore", "Restore chat"),
            ("pin", "Pin chat"),
            ("unpin", "Unpin chat"),
        ] {
            content = content.child(
                Button::new(SharedString::from(format!("code.task.{action}")))
                    .label(label)
                    .disabled(
                        busy || target.as_ref().and_then(|t| t.task_id.as_ref()).is_none()
                            || self.availability(CodeMethod::CodeTaskFlags).is_some(),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| this.set_task_flags(action, cx))),
            );
        }
        content
    }
    #[inline(never)]
    fn render_instructions_and_lessons(&self, mut content: Div, cx: &mut Context<Self>) -> Div {
        let target = self.target();
        let busy = self.state.busy(&target) || !self.content_current();
        let fields = &self.inputs;
        let instructions_available = self.instructions_available();
        content=content.child(Textarea::new(&self.long_inputs["instructions"]).aria_label("Project instructions").disabled(!instructions_available))
   .child(Button::new("code.instructions.set").label("Save project instructions").disabled(busy||target.is_none()||!instructions_available||self.value("instructions",cx).encode_utf16().count()>4000||self.availability(CodeMethod::CodeInstructionsSet).is_some()).on_click(cx.listener(|this,_,_,cx|{if let Some(target)=this.target(){this.dispatch(CodeOperation::CodeInstructionsSet(CodeInstructionsSetParams{project_id:target.project_id.clone(),target,expected:this.expected(),text:this.value("instructions",cx)}),&["instructions"],cx);}})))
   .when(!instructions_available,|d|d.child("The selected project or its instructions are not yet available. Editing and Save remain disabled while loading or after a failed read."))
   .child(Textarea::new(&self.long_inputs["memories"]).aria_label("Global lessons and memory").disabled(busy||self.state.snapshot.as_ref().is_none_or(|s|inline_text(&s.memories).is_none())))
   .child(Button::new("code.memories.set").label("Save global memory").disabled(busy||target.is_none()||self.state.snapshot.as_ref().is_none_or(|s|inline_text(&s.memories).is_none())||self.value("memories",cx).encode_utf16().count()>1500||self.availability(CodeMethod::CodeMemoriesSet).is_some()).on_click(cx.listener(|this,_,_,cx|{if let Some(target)=this.target(){this.dispatch(CodeOperation::CodeMemoriesSet(CodeMemoriesSetParams{target,expected:this.expected(),text:this.value("memories",cx)}),&["memories"],cx);}})))
   .child(Input::new(&fields["lesson_title"]).aria_label("Lesson title"))
   .child(Input::new(&fields["lesson_text"]).aria_label("Lesson text"))
   .child(Input::new(&fields["lesson_message"]).aria_label("Source message ID"))
   .child(Button::new("code.lesson.propose").label("Propose lesson from selected chat").disabled(busy||target.as_ref().and_then(|t|t.task_id.as_ref()).is_none()||self.availability(CodeMethod::CodeLessonPropose).is_some()).on_click(cx.listener(|this,_,_,cx|{if let Some(target)=this.target(){if let Some(task_id)=target.task_id.clone(){this.dispatch(CodeOperation::CodeLessonPropose(CodeLessonProposeParams{project_id:target.project_id.clone(),task_id,target,expected:this.expected(),message_id:this.value("lesson_message",cx),title:this.value("lesson_title",cx),text:this.value("lesson_text",cx),applicability:"project".into()}),&["lesson_title","lesson_text","lesson_message"],cx);}}})));
        if self
            .state
            .snapshot
            .as_ref()
            .is_some_and(|s| inline_text(&s.memories).is_none())
        {
            content = content.child("Global memory is not yet available. Saving remains disabled while loading or after a failed read.");
        }
        if let Some(snapshot) = &self.state.snapshot {
            for p in &snapshot.projects.items {
                if let CodeData::Inline(project) = p {
                    if target.as_ref().is_some_and(|t| t.project_id == project.id) {
                        if let CodeData::Inline(lessons) = &project.lessons {
                            for lesson in lessons {
                                let id = lesson.id.clone();
                                content = content.child(div().child(format!(
                                    "{} · {}",
                                    inline_text(&lesson.title).unwrap_or("Referenced lesson"),
                                    lesson.status
                                )));
                                for (action, decision) in [
                                    ("Accept", CodeLessonDecideParamsDecision::Accept),
                                    ("Reject", CodeLessonDecideParamsDecision::Reject),
                                    ("Revoke", CodeLessonDecideParamsDecision::Revoke),
                                ] {
                                    let id = id.clone();
                                    content =
                                        content.child(
                                            Button::new(SharedString::from(format!(
                                                "code.lesson.{id}.{action}"
                                            )))
                                            .label(action)
                                            .disabled(
                                                busy || self
                                                    .availability(CodeMethod::CodeLessonDecide)
                                                    .is_some(),
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if let Some(target) = this.target() {
                                                    this.dispatch(
                                                        CodeOperation::CodeLessonDecide(
                                                            CodeLessonDecideParams {
                                                                project_id: target
                                                                    .project_id
                                                                    .clone(),
                                                                target,
                                                                expected: this.expected(),
                                                                id: id.clone(),
                                                                decision: decision.clone(),
                                                            },
                                                        ),
                                                        &[],
                                                        cx,
                                                    );
                                                }
                                            })),
                                        );
                                }
                            }
                        }
                    }
                }
            }
        }
        content
    }
    #[inline(never)]
    fn render_sidebar_actions(&self, mut content: Div, cx: &mut Context<Self>) -> Div {
        let target = self.target();
        let busy = self.state.busy(&target);
        for (kind, label) in [
            (CodeSidebarMoveParamsKind::Project, "Move project to top"),
            (CodeSidebarMoveParamsKind::Chat, "Move chat to top"),
        ] {
            content = content.child(
                Button::new(SharedString::from(format!("code.sidebar.{label}")))
                    .label(label)
                    .disabled(
                        busy || target.is_none()
                            || self.availability(CodeMethod::CodeSidebarMove).is_some(),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(target) = this.target() {
                            let (id, section) = match kind {
                                CodeSidebarMoveParamsKind::Project => (
                                    Some(target.project_id.clone()),
                                    CodeSidebarMoveParamsSection::Projects,
                                ),
                                CodeSidebarMoveParamsKind::Chat => (
                                    target.task_id.clone(),
                                    CodeSidebarMoveParamsSection::Project,
                                ),
                            };
                            if let Some(id) = id {
                                let before_id =
                                    this.state.snapshot.as_ref().and_then(|s| match kind {
                                        CodeSidebarMoveParamsKind::Project => {
                                            s.projects.items.iter().find_map(|p| match p {
                                                CodeData::Inline(p) if p.id != id => {
                                                    Some(p.id.clone())
                                                }
                                                _ => None,
                                            })
                                        }
                                        CodeSidebarMoveParamsKind::Chat => {
                                            s.tasks.items.iter().find_map(|t| match t {
                                                CodeData::Inline(t)
                                                    if t.project_id == target.project_id
                                                        && t.id != id =>
                                                {
                                                    Some(t.id.clone())
                                                }
                                                _ => None,
                                            })
                                        }
                                    });
                                this.dispatch(
                                    CodeOperation::CodeSidebarMove(CodeSidebarMoveParams {
                                        project_id: Some(target.project_id.clone()),
                                        target,
                                        expected: this.expected(),
                                        kind: kind.clone(),
                                        id,
                                        section,
                                        before_id,
                                    }),
                                    &[],
                                    cx,
                                );
                            }
                        }
                    })),
            );
        }
        content
    }
    #[inline(never)]
    fn render_worktree_creation(&self, mut content: Div, cx: &mut Context<Self>) -> Div {
        let target = self.target();
        let busy = self.state.busy(&target);
        let fields = &self.inputs;
        content = content
            .child("Worktrees")
            .child(Input::new(&fields["branch"]).aria_label("New worktree branch"))
            .child(Input::new(&fields["base"]).aria_label("Base branch or commit"))
            .child(
                Button::new("code.worktree.create")
                    .label("Create isolated worktree")
                    .disabled(
                        busy || target.is_none()
                            || self.availability(CodeMethod::CodeWorktreeCreate).is_some(),
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(target) = this.target() {
                            this.dispatch(
                                CodeOperation::CodeWorktreeCreate(CodeWorktreeCreateParams {
                                    project_id: target.project_id.clone(),
                                    target,
                                    expected: this.expected(),
                                    branch: this.value("branch", cx),
                                    base: this.value("base", cx),
                                }),
                                &["branch", "base"],
                                cx,
                            );
                        }
                    })),
            );
        content
    }
    #[inline(never)]
    fn render_project_scripts(&self, mut content: Div, cx: &mut Context<Self>) -> Div {
        let target = self.target();
        let busy = self.state.busy(&target);
        if let Some(snapshot) = &self.state.snapshot {
            for project in &snapshot.projects.items {
                if let CodeData::Inline(project) = project {
                    if target.as_ref().is_some_and(|t| t.project_id == project.id) {
                        if let CodeData::Inline(scripts) = &project.scripts {
                            for script in scripts {
                                let name = script.name.clone();
                                content = content.child(
                                    Button::new(SharedString::from(format!(
                                        "code.worktree.setup.{name}"
                                    )))
                                    .label(format!("Run selected project script: {name}"))
                                    .disabled(
                                        busy || self
                                            .availability(CodeMethod::CodeWorktreeSetup)
                                            .is_some(),
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(target) = this.target() {
                                            this.dispatch(
                                                CodeOperation::CodeWorktreeSetup(
                                                    CodeWorktreeSetupParams {
                                                        project_id: target.project_id.clone(),
                                                        target,
                                                        expected: this.expected(),
                                                        script: name.clone(),
                                                    },
                                                ),
                                                &[],
                                                cx,
                                            );
                                        }
                                    })),
                                );
                            }
                        }
                    }
                }
            }
        }
        content
    }
    #[inline(never)]
    fn render_worktrees(&self, mut content: Div, cx: &mut Context<Self>) -> Div {
        let target = self.target();
        let busy = self.state.busy(&target);
        if let Some(worktrees) = &self.state.worktrees {
            content = content.child(format!(
                "Source branch: {} · {}",
                worktrees.branch.as_deref().unwrap_or("detached"),
                if worktrees.dirty {
                    "uncommitted source changes retained"
                } else {
                    "clean source"
                }
            ));
            if let CodeData::Inline(rows) = &worktrees.items {
                for row in rows {
                    content = content.child(format!(
                        "{} · {}{}",
                        row.branch,
                        row.status,
                        if row.locked == Some(true) {
                            " · locked"
                        } else {
                            ""
                        }
                    ));
                    for (action, label, method) in [
                        ("open", "Open worktree", CodeMethod::CodeWorktreeOpen),
                        (
                            "archive",
                            "Archive worktree",
                            CodeMethod::CodeWorktreeArchive,
                        ),
                        (
                            "restore",
                            "Restore worktree",
                            CodeMethod::CodeWorktreeRestore,
                        ),
                    ] {
                        let id = row.id.clone();
                        content = content.child(
                            Button::new(SharedString::from(format!(
                                "code.worktree.{}.{action}",
                                row.id
                            )))
                            .label(label)
                            .disabled(
                                busy || row.available != Some(true)
                                    || row.locked == Some(true)
                                    || self.availability(method).is_some(),
                            )
                            .on_click(cx.listener(
                                move |this, _, _, cx| this.worktree(id.clone(), action, cx),
                            )),
                        );
                    }
                    if row.status == "needs-attention" {
                        content=content.child("Creation was interrupted. Retained worktree data requires inspection; this view does not retry automatically.");
                    }
                    if row.archive_commit.is_some() {
                        let id = row.id.clone();
                        content = content.child(
                            Button::new(SharedString::from(format!(
                                "code.worktree.{}.recover",
                                row.id
                            )))
                            .label("Recover archive to branch entered above")
                            .disabled(
                                busy || self
                                    .availability(CodeMethod::CodeWorktreeRecover)
                                    .is_some(),
                            )
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    if let Some(target) = this.target() {
                                        this.dispatch(
                                            CodeOperation::CodeWorktreeRecover(
                                                CodeWorktreeRecoverParams {
                                                    project_id: target.project_id.clone(),
                                                    target,
                                                    expected: this.expected(),
                                                    id: id.clone(),
                                                    branch: this.value("branch", cx),
                                                },
                                            ),
                                            &["branch"],
                                            cx,
                                        );
                                    }
                                },
                            )),
                        );
                    }
                }
            } else {
                content = content
                    .child("Worktrees are loading or could not be loaded safely.");
            }
        }
        content
    }
    #[inline(never)]
    fn render_status(&self, mut content: Div, _cx: &mut Context<Self>) -> Div {
        for receipt in self.state.receipts.iter().rev().take(16) {
            content = content.child(format!(
                "{} · {} · {:?}",
                receipt.id,
                receipt.method.as_str(),
                receipt.outcome
            ));
        }
        let mut unavailable = std::collections::BTreeSet::new();
        for method in [
            CodeMethod::CodeProjectCreate,
            CodeMethod::CodeProjectSelect,
            CodeMethod::CodeTaskCreate,
            CodeMethod::CodeTaskRename,
            CodeMethod::CodeTaskFlags,
            CodeMethod::CodeInstructionsSet,
            CodeMethod::CodeMemoriesSet,
            CodeMethod::CodeLessonPropose,
            CodeMethod::CodeLessonDecide,
            CodeMethod::CodeWorktreeCreate,
            CodeMethod::CodeWorktreeOpen,
            CodeMethod::CodeWorktreeArchive,
            CodeMethod::CodeWorktreeRestore,
            CodeMethod::CodeWorktreeRecover,
            CodeMethod::CodeWorktreeSetup,
            CodeMethod::CodeSidebarMove,
        ] {
            if let Some(reason) = self.availability(method) {
                unavailable.insert(format!("{}: {reason}", method.as_str()));
            }
        }
        for reason in unavailable {
            content = content.child(reason);
        }
        if self.state.has_unknown() {
            content = content.child("A mutation outcome is unknown. Its target remains blocked; refresh does not authorize replay or confirm persistence.");
        }
        content = content
            .child(format!(
                "{} outstanding operation(s)",
                self.state.pending_count()
            ))
            .child(self.status.clone());
        content
    }
}
impl Render for ProjectsView {
    #[inline(never)]
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let projects = self.render_sidebar(cx);
        let content = self.render_project_creation(cx);
        let content = content.child(self.render_task_creation(cx));
        let content = self.render_task_actions(content, cx);
        let content = self.render_instructions_and_lessons(content, cx);
        let content = self.render_sidebar_actions(content, cx);
        let content = self.render_worktree_creation(content, cx);
        let content = self.render_project_scripts(content, cx);
        let content = self.render_worktrees(content, cx);
        let content = self.render_status(content, cx);
        div()
            .size_full()
            .flex()
            .child(projects)
            .child(
                div()
                    .id("code.projects.content")
                    .flex_1()
                    .overflow_y_scroll()
                    .child(content.into_any_element()),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod projects_review_tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn referenced_content_hash_matches_source_projection_across_unicode_chunks() {
        let mut digest = None;
        assert_eq!(content_digest_chunk(&mut digest, &ContentEncoding::Utf8, "🧭\n", false), Ok(None));
        assert_eq!(content_digest_chunk(&mut digest, &ContentEncoding::Utf8, "界", true).unwrap().as_deref(), Some("d87896ddce2600a4666dd436815dd56fdc108731b244224f3fd1cecc07eaaf09"));
    }
    use crate::{
        app_control,
        host_service::{HostConfig, HostOwner},
    };
    use ::core::prelude::v1::test;
    use serde_json::json;
    use std::{
        path::{Path, PathBuf},
        sync::Arc,
        time::Instant,
    };
    #[test]
    fn project_folder_intent_binds_captured_generation_selection_and_target() {
        let target=Some(Target{project_id:"project-a".into(),task_id:Some("task-a".into())});
        let pending=PendingProjectFolder{generation:"generation".into(),selection:"selection-a".into(),target:target.clone(),deadline:Instant::now()+Duration::from_secs(8)};
        assert!(pending.matches("generation","selection-a",&target));
        assert!(!pending.matches("other","selection-a",&target));
        assert!(!pending.matches("generation","selection-b",&target));
        assert!(!pending.matches("generation","selection-a",&None));
    }
    #[::core::prelude::v1::test]
    fn content_admission_retains_transport_failure() {
        use musebench_bridge::HostError;
        for (error, expected) in [
            (HostError::Rejected, CodeFailure::Rejected),
            (HostError::Conflict, CodeFailure::Conflict),
            (HostError::Stale, CodeFailure::Stale),
            (HostError::Disconnected, CodeFailure::Disconnected),
            (HostError::UnknownOutcome, CodeFailure::Unknown),
        ] {
            assert_eq!(content_host_failure(error), expected);
        }
        assert_eq!(content_state_failure(CodeStateError::StaleSelection), CodeFailure::Stale);
    }
    #[test]
    fn project_folder_failure_classification_preserves_uncertain_outcomes() {
        for failure in [CodeFailure::Rejected,CodeFailure::Conflict,CodeFailure::Stale] {
            assert!(matches!(project_folder_failure_outcome(&failure),Some(CodeOutcome::Rejected)));
        }
        for failure in [CodeFailure::Unknown,CodeFailure::Disconnected] {
            assert!(project_folder_failure_outcome(&failure).is_none());
        }
    }
    fn fixture_host() -> (
        PathBuf,
        Arc<musebench_platform::profile::PilotProfile>,
        HostOwner,
    ) {
        fixture_host_mode(false)
    }
    fn fixture_host_mode(
        runtime: bool,
    ) -> (
        PathBuf,
        Arc<musebench_platform::profile::PilotProfile>,
        HostOwner,
    ) {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "muse-code-review-{}-{}-{}",
            std::process::id(),
            app_control::now_ms(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("profiles/run")).unwrap();
        std::fs::create_dir(root.join("project")).unwrap();
        std::fs::write(root.join("project/note.txt"), "Synthetic review fixture").unwrap();
        std::fs::write(root.join(".musebench-rust-pilot-fixture.json"),r#"{"schemaVersion":1,"purpose":"MuseBench disposable Rust migration fixture","seed":20261105}"#).unwrap();
        let profile = Arc::new(
            musebench_platform::profile::PilotProfile::open(&root, &root.join("profiles/run"))
                .unwrap(),
        );
        let (control, _) = app_control::channel("code-review".into());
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
                directory: repo.clone(),
                node: repo.join("artifacts/rust-migration/runtime-download/node.exe"),
                generation: "code-review".into(),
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
    // Controlled transport completion: these tickets exercise the real Projects
    // assembler and CodeViewState join; they are not actual host admissions.
    fn arm_controlled_reference(
        panel: &mut ProjectsView,
        method: CodeMethod,
        mut value: serde_json::Value,
        pointer: &str,
        text: &str,
    ) -> CodeEvent {
        let mut digest = None;
        let hash = content_digest_chunk(&mut digest, &ContentEncoding::Json, text, true)
            .unwrap()
            .unwrap();
        *value.pointer_mut(pointer).unwrap() = json!({
            "kind":"contentRef", "bodyRef":"code-content:controlled", "encoding":"json",
            "bytes":text.len(), "characters":text.encode_utf16().count(), "hash":hash
        });
        let original = CodeTicket {
            id: "controlled-original".into(),
            generation: panel.state.generation.clone(),
            selection_epoch: panel.state.selection_epoch,
            target: panel.target(),
            method,
            tasks_query: None,
        };
        let chunk_ticket = CodeTicket {
            id: "controlled-chunk".into(),
            generation: panel.state.generation.clone(),
            selection_epoch: panel.state.selection_epoch,
            target: panel.target(),
            method: CodeMethod::MessageTextRead,
            tasks_query: None,
        };
        panel.state.begin(original.clone()).unwrap();
        panel.state.begin(chunk_ticket.clone()).unwrap();
        let mut document = CodeContentDocument::new(panel.state.generation.clone(), value).unwrap();
        document.next_reference().unwrap();
        let response = CodeResponse {
            protocol: 2,
            generation: panel.state.generation.clone(),
            kind: "response".into(),
            request_id: original.id.clone(),
            method,
            result: None,
            error: None,
        };
        panel.hydrations.insert(
            original.id.clone(),
            ProjectsHydration {
                original,
                response,
                document,
                host_revision: panel.state.revision,
                chunk_id: Some(chunk_ticket.id.clone()),
                digest: None,
            },
        );
        let chunk: CodeContentChunk = serde_json::from_value(json!({
            "kind":"contentChunk", "bodyRef":"code-content:controlled", "encoding":"json", "hash":hash,
            "offset":0, "totalCharacters":text.encode_utf16().count(), "text":text, "nextCursor":null
        })).unwrap();
        CodeEvent::Completed {
            ticket: chunk_ticket.clone(),
            result: Ok(Box::new(CodeResponse {
                protocol: 2,
                generation: panel.state.generation.clone(),
                kind: "response".into(),
                request_id: chunk_ticket.id,
                method: CodeMethod::MessageTextRead,
                result: Some(CodeResult::MessageTextRead(CodeData::Inline(
                    CodeTextChunk::Content(chunk),
                ))),
                error: None,
            })),
        }
    }
    #[gpui_kit::test]
    fn controlled_reference_snapshot_and_worktree_apply_only_after_chunk(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (fixture, profile, mut owner) = fixture_host();
        let service = CodeServiceHandle::new(owner.handle.clone(), "code-review".into());
        let state = CodeViewState::new("code-review".into());
        let (root, cx) = cx.add_window_view(|window, cx| {
            let panel = cx.new(|cx| {
                let mut panel = ProjectsView::new(service, state, window, cx);
                panel.started = true;
                panel
            });
            gpui_kit::component::Root::new(panel, window, cx)
        });
        let panel = root.read_with(cx, |root, _| {
            root.view().clone().downcast::<ProjectsView>().unwrap()
        });
        cx.update(|window, cx| panel.update(cx, |panel, cx| {
            let project = json!({"id":"hidden-project","name":"Hydrated","instructions":"first 日本\nsecond 🧭","scripts":[],"lessons":[]});
            let text = serde_json::to_string(&project).unwrap();
            let mut value = serde_json::to_value(snapshot(json!([project]))).unwrap();
            value["memories"] = json!("memory 日本\nline 🧭");
            let event = arm_controlled_reference(panel, CodeMethod::CodeSnapshot, value, "/projects/items/0", &text);
            assert_eq!(panel.state.pending_count(), 2);
            assert!(panel.state.snapshot.is_none());
            let original = panel.hydrate_event(event).expect("completed original");
            panel.state.apply(original).unwrap();
            assert_eq!(panel.state.pending_count(), 0);
            panel.sync_inputs(window, cx);
            assert_eq!(panel.value("instructions", cx), "first 日本\nsecond 🧭");
            assert_eq!(panel.value("memories", cx), "memory 日本\nline 🧭");
            let rows = json!([{"id":"wt-1","branch":"topic","base":null,"commit":null,"createdAt":null,"status":"active","available":true,"locked":false,"archiveCommit":null,"archivedAt":null,"recoveredFrom":null}]);
            let text = serde_json::to_string(&rows).unwrap();
            let value = json!({"branch":"main","head":null,"dirty":false,"items":[]});
            let event = arm_controlled_reference(panel, CodeMethod::CodeWorktreesRead, value, "/items", &text);
            assert_eq!(panel.state.pending_count(), 2);
            let original = panel.hydrate_event(event).expect("completed worktree original");
            panel.state.apply(original).unwrap();
            assert_eq!(panel.state.pending_count(), 0);
            assert!(matches!(&panel.state.worktrees.as_ref().unwrap().items, CodeData::Inline(rows) if rows.len() == 1 && rows[0].branch == "topic"));
        }));
        assert!(owner.shutdown().fully_confirmed());
        drop(panel);
        drop(root);
        drop(owner);
        drop(profile);
        std::fs::remove_dir_all(fixture).unwrap();
    }
    #[gpui_kit::test]
    fn controlled_inflight_reference_drains_on_close_selection_or_revision_change(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (fixture, profile, mut owner) = fixture_host();
        let service = CodeServiceHandle::new(owner.handle.clone(), "code-review".into());
        let state = CodeViewState::new("code-review".into());
        let (root, cx) = cx.add_window_view(|window, cx| {
            let panel = cx.new(|cx| {
                let mut panel = ProjectsView::new(service, state, window, cx);
                panel.started = true;
                panel
            });
            gpui_kit::component::Root::new(panel, window, cx)
        });
        let panel = root.read_with(cx, |root, _| {
            root.view().clone().downcast::<ProjectsView>().unwrap()
        });
        cx.update(|_, cx| panel.update(cx, |panel, _| {
            for change in ["selection", "revision", "close"] {
                let project = json!({"id":"hidden-project","name":"Never apply","instructions":"x","scripts":[],"lessons":[]});
                let text = serde_json::to_string(&project).unwrap();
                let value = serde_json::to_value(snapshot(json!([project]))).unwrap();
                let event = arm_controlled_reference(panel, CodeMethod::CodeSnapshot, value, "/projects/items/0", &text);
                match change {
                    "selection" => panel.state.select(Some(Target{project_id:"different".into(),task_id:None})),
                    "revision" => panel.state.apply(CodeEvent::Invalidated{generation:panel.state.generation.clone(),revision:Revision(panel.state.revision.0 + 1)}).unwrap(),
                    _ => panel.state.begin_close(),
                }
                let original = panel.hydrate_event(event).expect("stale original is discharged");
                let _ = panel.state.apply(original);
                assert_eq!(panel.state.pending_count(), 0);
                assert!(panel.hydrations.is_empty());
                assert!(panel.state.snapshot.is_none());
            }
        }));
        assert!(owner.shutdown().fully_confirmed());
        drop(panel);
        drop(root);
        drop(owner);
        drop(profile);
        std::fs::remove_dir_all(fixture).unwrap();
    }
    fn snapshot(projects: serde_json::Value) -> CodeSnapshot {
        serde_json::from_value(json!({"revision":"1","selection":"owned-selection","active":{"projectId":"hidden-project","taskId":"selected-task"},"projects":{"items":projects,"nextCursor":null},"tasks":{"items":[],"nextCursor":"snapshot-false-cursor"},"memories":"","workflows":[],"capabilities":{"fixture":true,"realProviders":false,"methods":["code.instructions.set","code.tasks.page"],"availability":{"code.instructions.set":{"available":true,"reason":null},"code.tasks.page":{"available":true,"reason":null}}}})).unwrap()
    }
    fn reference() -> serde_json::Value {
        json!({"kind":"contentRef","bodyRef":"code-content:owned-project","encoding":"json","bytes":40000,"characters":40000,"hash":"a".repeat(64),"records":1})
    }
    fn text_reference() -> serde_json::Value {
        let mut reference = reference();
        reference["encoding"] = json!("utf8");
        reference
    }
    fn selected_state(projects: serde_json::Value) -> CodeViewState {
        let mut state = CodeViewState::new("code-review".into());
        let ticket = CodeTicket {
            id: "initial-snapshot".into(),
            generation: "code-review".into(),
            selection_epoch: 0,
            target: None,
            method: CodeMethod::CodeSnapshot,
            tasks_query: None,
        };
        state.begin(ticket.clone()).unwrap();
        state
            .apply(CodeEvent::Completed {
                ticket,
                result: Ok(Box::new(CodeResponse {
                    protocol: 2,
                    generation: "code-review".into(),
                    kind: "response".into(),
                    request_id: "initial-snapshot".into(),
                    method: CodeMethod::CodeSnapshot,
                    result: Some(CodeResult::CodeSnapshot(CodeData::Inline(snapshot(
                        projects,
                    )))),
                    error: None,
                })),
            })
            .unwrap();
        state
    }
    fn unseen_case(cx: &mut TestAppContext, rows: serde_json::Value) {
        cx.update(gpui_kit::init);
        let (fixture, profile, mut owner) = fixture_host();
        let service = CodeServiceHandle::new(owner.handle.clone(), "code-review".into());
        let state = selected_state(rows);
        let (root, cx) = cx.add_window_view(|window, cx| {
            let panel = cx.new(|cx| {
                let mut panel = ProjectsView::new(service, state, window, cx);
                panel.started = true;
                panel
            });
            gpui_kit::component::Root::new(panel, window, cx)
        });
        let panel = root.read_with(cx, |root, _| {
            root.view().clone().downcast::<ProjectsView>().unwrap()
        });
        let observed = cx.update(|window, cx| {
            panel.update(cx, |panel, cx| {
                let key = panel.form_key("instructions");
                panel.buffers.insert(
                    key,
                    Buffer {
                        text: "previously loaded instructions".into(),
                        persisted: "previously loaded instructions".into(),
                    },
                );
                panel.sync_inputs(window, cx);
                let preserved = panel.value("instructions", cx) == "previously loaded instructions";
                let writable = panel.instructions_available();
                let target = panel.target().unwrap();
                let before = panel.service.pending_count();
                panel.dispatch(
                    CodeOperation::CodeInstructionsSet(CodeInstructionsSetParams {
                        project_id: target.project_id.clone(),
                        target,
                        expected: panel.expected(),
                        text: String::new(),
                    }),
                    &["instructions"],
                    cx,
                );
                (preserved, writable, panel.service.pending_count() == before)
            })
        });
        assert!(owner.shutdown().fully_confirmed());
        drop(panel);
        drop(root);
        drop(owner);
        drop(profile);
        std::fs::remove_dir_all(fixture).unwrap();
        assert_eq!(
            observed,
            (true, false, true),
            "unseen instructions must preserve editor text, disable Save, and reject before host admission"
        );
    }
    #[gpui_kit::test]
    fn off_page_selected_instructions_preserve_buffer_and_reject_host_admission(
        cx: &mut TestAppContext,
    ) {
        unseen_case(cx, json!([]));
    }
    #[gpui_kit::test]
    fn refused_dirty_close_resumes_exact_request_without_discarding_buffer(
        cx: &mut TestAppContext,
    ) {
        cx.update(gpui_kit::init);
        let (fixture, profile, mut owner) = fixture_host();
        let service = CodeServiceHandle::new(owner.handle.clone(), "code-review".into());
        let mut state = selected_state(json!([]));
        state.set_draft("retained local edit".into()).unwrap();
        let (root, cx) = cx.add_window_view(|window, cx| {
            let panel = cx.new(|cx| {
                let mut panel = ProjectsView::new(service, state, window, cx);
                panel.started = true;
                panel
            });
            gpui_kit::component::Root::new(panel, window, cx)
        });
        let panel = root.read_with(cx, |root, _| {
            root.view().clone().downcast::<ProjectsView>().unwrap()
        });
        cx.update(|window, cx| {
            panel.update(cx, |panel, cx| {
                let receipt = panel
                    .close(
                        SurfaceClose::Begin {
                            request_id: "dirty-close".into(),
                        },
                        window,
                        cx,
                    )
                    .unwrap();
                assert!(
                    receipt.dirty && receipt.confirmed && !receipt.persisted && !receipt.unknown
                );
                assert!(!panel.resume_close("wrong-close", window, cx));
                assert!(panel.resume_close("dirty-close", window, cx));
                assert_eq!(panel.state.draft(), "retained local edit");
                assert!(panel.state.has_dirty_drafts());
                assert!(!panel.resume_close("dirty-close", window, cx));
                panel
                    .state
                    .set_draft("editable after refusal".into())
                    .unwrap();
            })
        });
        assert!(owner.shutdown().fully_confirmed());
        drop(panel);
        drop(root);
        drop(owner);
        drop(profile);
        std::fs::remove_dir_all(fixture).unwrap();
    }
    fn saved_form_operation(state: &CodeViewState, field: &str, text: &str) -> CodeOperation {
        let target = state.active.clone().unwrap();
        let expected = CodeProjectCreateParamsExpected {
            selection: state.selection.clone(),
        };
        match field {
            "instructions" => CodeOperation::CodeInstructionsSet(CodeInstructionsSetParams {
                project_id: target.project_id.clone(),
                target,
                expected,
                text: text.into(),
            }),
            "memories" => CodeOperation::CodeMemoriesSet(CodeMemoriesSetParams {
                target,
                expected,
                text: text.into(),
            }),
            _ => panic!("unsupported saved form"),
        }
    }
    #[gpui_kit::test]
    fn first_snapshot_settling_during_close_initializes_missing_forms_on_resume(
        cx: &mut TestAppContext,
    ) {
        // Restoring only existing buffers must fail: the first snapshot was
        // accepted while closing, before either persisted editor was hydrated.
        cx.update(gpui_kit::init);
        let (fixture, profile, mut owner) = fixture_host();
        let mut bootstrap = CodeServiceHandle::new(owner.handle.clone(), "code-review".into());
        let mut seed = CodeViewState::new("code-review".into());
        roundtrip(
            &mut bootstrap,
            &mut seed,
            CodeOperation::CodeSnapshot(CodeSnapshotParams {}),
        );
        let create = CodeOperation::CodeProjectCreate(CodeProjectCreateParams {
            target: seed.active.clone(),
            expected: CodeProjectCreateParamsExpected {
                selection: seed.selection.clone(),
            },
            name: "First snapshot close fixture".into(),
            goals: "Synthetic fixture".into(),
            context: String::new(),
        });
        roundtrip(&mut bootstrap, &mut seed, create);
        roundtrip(
            &mut bootstrap,
            &mut seed,
            CodeOperation::CodeSnapshot(CodeSnapshotParams {}),
        );
        for (field, text) in [
            ("instructions", "Loaded instructions 日本"),
            ("memories", "Loaded memory 🧭"),
        ] {
            let operation = saved_form_operation(&seed, field, text);
            roundtrip(&mut bootstrap, &mut seed, operation);
        }
        roundtrip(
            &mut bootstrap,
            &mut seed,
            CodeOperation::CodeSnapshot(CodeSnapshotParams {}),
        );
        let revision = seed.snapshot.as_ref().unwrap().revision;
        roundtrip(
            &mut bootstrap,
            &mut seed,
            CodeOperation::StateAck(StateAckParams { revision }),
        );
        drop(bootstrap);
        let mut service = CodeServiceHandle::new(owner.handle.clone(), "code-review".into());
        // Consume this new facade's retained invalidation cursor before its
        // first read. Read/ack above prevents later notifications from hiding
        // the missing hydration with another snapshot.
        assert!(service
            .poll()
            .into_iter()
            .all(|event| matches!(event, CodeEvent::Invalidated { .. })));
        let state = CodeViewState::new("code-review".into());
        let (root, cx) = cx.add_window_view(|window, cx| {
            let panel = cx.new(|cx| ProjectsView::new(service, state, window, cx));
            gpui_kit::component::Root::new(panel, window, cx)
        });
        let panel = root.read_with(cx, |root, _| {
            root.view().clone().downcast::<ProjectsView>().unwrap()
        });
        cx.update(|window, cx| {
            panel.update(cx, |panel, cx| {
                assert!(panel.buffers.is_empty() && panel.state.snapshot.is_none());
                panel.refresh();
                panel.started = true;
                assert_eq!(
                    panel.service.pending_count(),
                    1,
                    "initial snapshot admitted"
                );
                // No view poll may consume the snapshot until this close fence.
                panel.close(
                    SurfaceClose::Begin {
                        request_id: "initial-read-close".into(),
                    },
                    window,
                    cx,
                );
            })
        });
        let deadline = Instant::now() + Duration::from_secs(15);
        let receipt = loop {
            let receipt = cx.update(|window, cx| {
                panel.update(cx, |panel, cx| {
                    panel.close(
                        SurfaceClose::Poll {
                            request_id: "initial-read-close".into(),
                        },
                        window,
                        cx,
                    )
                })
            });
            if let Some(receipt) = receipt {
                break receipt;
            }
            assert!(
                Instant::now() < deadline,
                "initial snapshot must settle during close"
            );
            std::thread::sleep(Duration::from_millis(5));
        };
        assert!(receipt.persisted && receipt.confirmed && !receipt.dirty && !receipt.unknown);
        let (instructions, memories, clean_buffers, final_receipt) = cx.update(|window, cx| {
            panel.update(cx, |panel, cx| {
                assert!(
                    panel.buffers.is_empty(),
                    "closing snapshot deliberately deferred initial hydration"
                );
                assert_eq!(
                    panel.state.selected_instructions(),
                    Some("Loaded instructions 日本")
                );
                assert_eq!(
                    inline_text(&panel.state.snapshot.as_ref().unwrap().memories),
                    Some("Loaded memory 🧭")
                );
                assert!(!panel.refresh_needed && panel.started);
                assert!(
                    panel.service.poll().is_empty(),
                    "no event may rescue hydration"
                );
                assert!(!panel.resume_close("foreign-close", window, cx));
                assert!(panel.resume_close("initial-read-close", window, cx));
                panel.poll(window, cx);
                assert!(panel.service.pending_count() == 0 && !panel.refresh_needed);
                let clean_buffers = [
                    ("instructions", "Loaded instructions 日本"),
                    ("memories", "Loaded memory 🧭"),
                ]
                .into_iter()
                .all(|(field, text)| {
                    panel
                        .buffers
                        .get(&panel.form_key(field))
                        .is_some_and(|buffer| buffer.text == text && buffer.persisted == text)
                });
                let instructions = panel.value("instructions", cx);
                let memories = panel.value("memories", cx);
                let receipt = panel
                    .close(
                        SurfaceClose::Begin {
                            request_id: "hydrated-close".into(),
                        },
                        window,
                        cx,
                    )
                    .unwrap();
                (instructions, memories, clean_buffers, receipt)
            })
        });
        assert!(owner.shutdown().fully_confirmed());
        drop(panel);
        drop(root);
        drop(owner);
        drop(profile);
        std::fs::remove_dir_all(fixture).unwrap();
        eprintln!("first snapshot: instructions={instructions:?}, memories={memories:?}, clean_buffers={clean_buffers}");
        assert_eq!(
            instructions, "Loaded instructions 日本",
            "resume must initialize instructions from its first accepted snapshot"
        );
        assert_eq!(
            memories, "Loaded memory 🧭",
            "resume must initialize memory from its first accepted snapshot"
        );
        assert!(
            clean_buffers,
            "loaded forms must initialize matching clean persisted buffers"
        );
        assert!(
            final_receipt.persisted
                && final_receipt.confirmed
                && !final_receipt.dirty
                && !final_receipt.unknown
        );
    }
    fn resumed_saved_form_case(cx: &mut TestAppContext, field: &'static str) {
        // Replacing a clean buffer from the old snapshot on resume must fail
        // this regression, as must leaving the deferred read behind on idle polls.
        cx.update(gpui_kit::init);
        let (fixture, profile, mut owner) = fixture_host();
        let mut service = CodeServiceHandle::new(owner.handle.clone(), "code-review".into());
        let mut state = CodeViewState::new("code-review".into());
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
            name: "Refused close form fixture".into(),
            goals: "Synthetic fixture".into(),
            context: String::new(),
        });
        roundtrip(&mut service, &mut state, create);
        roundtrip(
            &mut service,
            &mut state,
            CodeOperation::CodeSnapshot(CodeSnapshotParams {}),
        );
        let initial = saved_form_operation(&state, field, "persisted A");
        roundtrip(&mut service, &mut state, initial);
        roundtrip(
            &mut service,
            &mut state,
            CodeOperation::CodeSnapshot(CodeSnapshotParams {}),
        );
        let (root, cx) = cx.add_window_view(|window, cx| {
            let panel = cx.new(|cx| {
                let mut panel = ProjectsView::new(service, state, window, cx);
                panel.started = true;
                panel.sync_inputs(window, cx);
                panel
            });
            gpui_kit::component::Root::new(panel, window, cx)
        });
        let panel = root.read_with(cx, |root, _| {
            root.view().clone().downcast::<ProjectsView>().unwrap()
        });
        cx.update(|window, cx| {
            panel.update(cx, |panel, cx| {
                assert_eq!(panel.value(field, cx), "persisted A");
                panel.long_inputs[field].update(cx, |input, cx| {
                    input.replace_all("saved B 日本", window, cx)
                });
                panel.inputs["name"].update(cx, |input, cx| {
                    input.replace_all("unrelated unsaved form", window, cx)
                });
            })
        });
        cx.run_until_parked();
        cx.update(|window, cx| {
            panel.update(cx, |panel, cx| {
                assert_eq!(panel.buffers[&panel.form_key(field)].text, "saved B 日本");
                let operation = saved_form_operation(&panel.state, field, &panel.value(field, cx));
                panel.dispatch(operation, &[field], cx);
                assert_eq!(panel.service.pending_count(), 1, "actual save was admitted");
                // Fence before any poll can consume the admitted save's completion.
                panel.close(
                    SurfaceClose::Begin {
                        request_id: "settling-save-close".into(),
                    },
                    window,
                    cx,
                );
            })
        });
        let deadline = Instant::now() + Duration::from_secs(15);
        let receipt = loop {
            let receipt = cx.update(|window, cx| {
                panel.update(cx, |panel, cx| {
                    panel.close(
                        SurfaceClose::Poll {
                            request_id: "settling-save-close".into(),
                        },
                        window,
                        cx,
                    )
                })
            });
            if let Some(receipt) = receipt {
                break receipt;
            }
            assert!(Instant::now() < deadline, "admitted form save must settle");
            std::thread::sleep(Duration::from_millis(5));
        };
        assert!(receipt.dirty && receipt.confirmed && !receipt.persisted && !receipt.unknown);
        // Quiesce the real source's coalesced invalidations through a separate
        // facade on the SAME host. Its read/ack is only a fixture barrier: the
        // closing panel deliberately retains snapshot A. Without the ack the
        // source's two-second invalidation resend could rescue a broken poll.
        let mut barrier_service =
            CodeServiceHandle::new(owner.handle.clone(), "code-review".into());
        let mut barrier_state = CodeViewState::new("code-review".into());
        roundtrip(
            &mut barrier_service,
            &mut barrier_state,
            CodeOperation::CodeSnapshot(CodeSnapshotParams {}),
        );
        let revision = barrier_state.snapshot.as_ref().unwrap().revision;
        roundtrip(
            &mut barrier_service,
            &mut barrier_state,
            CodeOperation::StateAck(StateAckParams { revision }),
        );
        drop(barrier_service);
        let (resumed_text, mutation_receipts) = cx.update(|window, cx| {
            panel.update(cx, |panel, cx| {
                panel.poll(window, cx);
                let buffer = &panel.buffers[&panel.form_key(field)];
                assert_eq!(buffer.text, "saved B 日本");
                assert_eq!(
                    buffer.persisted, "saved B 日本",
                    "save settled while closing"
                );
                assert!(panel.refresh_needed);
                assert!(
                    panel.service.poll().is_empty(),
                    "all external events already consumed"
                );
                assert!(!panel.resume_close("foreign-close", window, cx));
                assert!(panel.resume_close("settling-save-close", window, cx));
                assert!(!panel.resume_close("settling-save-close", window, cx));
                (panel.value(field, cx), panel.state.receipts.len())
            })
        });
        // Only idle native polling follows. No mutation, host event injection,
        // manual refresh or other UI action may rescue the deferred read.
        let deadline = Instant::now() + Duration::from_secs(2);
        let refreshed = loop {
            cx.update(|window, cx| panel.update(cx, |panel, cx| panel.poll(window, cx)));
            let refreshed = panel.read_with(cx, |panel, _| {
                panel.service.pending_count() == 0 && !panel.refresh_needed
            });
            if refreshed || Instant::now() >= deadline {
                break refreshed;
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        let (final_text, snapshot_text, retained_dirty, final_receipts) =
            panel.read_with(cx, |panel, cx| {
                let snapshot_text = if field == "instructions" {
                    panel.state.selected_instructions().unwrap().to_owned()
                } else {
                    inline_text(&panel.state.snapshot.as_ref().unwrap().memories)
                        .unwrap()
                        .to_owned()
                };
                let unrelated = &panel.buffers[&panel.form_key("name")];
                (
                    panel.value(field, cx),
                    snapshot_text,
                    panel.value("name", cx) == "unrelated unsaved form"
                        && unrelated.text != unrelated.persisted,
                    panel.state.receipts.len(),
                )
            });
        let cleanup = owner.shutdown();
        assert!(
            cleanup.fully_confirmed(),
            "resumed {field} fixture shutdown: {cleanup:?}"
        );
        drop(panel);
        drop(root);
        drop(owner);
        drop(profile);
        std::fs::remove_dir_all(fixture).unwrap();
        eprintln!("{field}: immediate={resumed_text:?}, refreshed={refreshed}, final={final_text:?}, snapshot={snapshot_text:?}, unrelated_dirty={retained_dirty}, receipts={mutation_receipts}->{final_receipts}");
        assert_eq!(
            resumed_text, "saved B 日本",
            "resume must hydrate retained form text without stale snapshot defaults"
        );
        assert!(
            refreshed,
            "idle polling must service the deferred safe read"
        );
        assert_eq!(snapshot_text, "saved B 日本");
        assert_eq!(final_text, "saved B 日本");
        assert!(retained_dirty, "unrelated unsaved form must remain dirty");
        assert_eq!(
            final_receipts, mutation_receipts,
            "resume must never replay a mutation"
        );
    }
    #[gpui_kit::test]
    fn refused_close_preserves_instructions_saved_during_close_and_refreshes_when_idle(
        cx: &mut TestAppContext,
    ) {
        resumed_saved_form_case(cx, "instructions");
    }
    #[gpui_kit::test]
    fn refused_close_preserves_memories_saved_during_close_and_refreshes_when_idle(
        cx: &mut TestAppContext,
    ) {
        resumed_saved_form_case(cx, "memories");
    }
    #[gpui_kit::test]
    fn referenced_selected_project_preserves_buffer_and_rejects_host_admission(
        cx: &mut TestAppContext,
    ) {
        unseen_case(cx, json!([reference()]));
    }
    #[gpui_kit::test]
    fn referenced_instructions_preserve_buffer_and_reject_host_admission(cx: &mut TestAppContext) {
        unseen_case(
            cx,
            json!([{"id":"hidden-project","name":"Large instructions","instructions":text_reference(),"scripts":[],"lessons":[]}]),
        );
    }
    #[gpui_kit::test]
    fn snapshot_next_chats_carries_the_snapshot_archive_filter(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (fixture, profile, mut owner) = fixture_host();
        let service = CodeServiceHandle::new(owner.handle.clone(), "code-review".into());
        let state = selected_state(json!([]));
        let (root, cx) = cx.add_window_view(|window, cx| {
            let panel = cx.new(|cx| {
                let mut panel = ProjectsView::new(service, state, window, cx);
                panel.started = true;
                panel
            });
            gpui_kit::component::Root::new(panel, window, cx)
        });
        let panel = root.read_with(cx, |root, _| {
            root.view().clone().downcast::<ProjectsView>().unwrap()
        });
        let request = cx.update(|_, cx| panel.update(cx, |panel, _| panel.next_chats_params()));
        assert!(owner.shutdown().fully_confirmed());
        drop(panel);
        drop(root);
        drop(owner);
        drop(profile);
        std::fs::remove_dir_all(fixture).unwrap();
        let request = request.unwrap();
        assert_eq!(request.cursor.as_deref(), Some("snapshot-false-cursor"));
        assert!(
            !request.include_archived,
            "snapshot cursors are bound to includeArchived:false"
        );
        assert_eq!(request.project_id.as_deref(), Some("hidden-project"));
    }
    fn roundtrip(
        service: &mut CodeServiceHandle,
        state: &mut CodeViewState,
        operation: CodeOperation,
    ) -> serde_json::Value {
        let method = operation.method();
        let mut result_value = serde_json::Value::Null;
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
                if let CodeEvent::Completed { result, .. } = &event {
                    assert!(
                        result
                            .as_ref()
                            .is_ok_and(|response| response.error.is_none()),
                        "fixture request failed: {method:?}"
                    );
                    result_value =
                        serde_json::to_value(result.as_ref().unwrap().result.as_ref().unwrap())
                            .unwrap();
                }
                state.apply(event).unwrap();
            }
            if service.pending_count() == 0 {
                break;
            }
            assert!(Instant::now() < end, "fixture request deadline");
            std::thread::sleep(Duration::from_millis(5));
        }
        if method.is_mutation() {
            assert_eq!(
                state.receipts.last().unwrap().outcome,
                ReceiptOutcome::Applied
            );
        }
        result_value
    }
    fn poll_view(cx: &mut VisualTestContext, panel: &Entity<ProjectsView>) {
        let end = Instant::now() + Duration::from_secs(15);
        loop {
            cx.update(|window, cx| panel.update(cx, |panel, cx| panel.poll(window, cx)));
            if panel.read_with(cx, |panel, _| {
                panel.service.pending_count() == 0 && !panel.refresh_needed
            }) {
                break;
            }
            assert!(Instant::now() < end, "native Code fixture page deadline");
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    #[gpui_kit::test]
    fn hidden_projects_defer_reads_and_reopen_on_current_owner(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (fixture, profile, mut owner) = fixture_host();
        let mut external = CodeServiceHandle::new(owner.handle.clone(), "code-review".into());
        let mut external_state = CodeViewState::new("code-review".into());
        roundtrip(&mut external, &mut external_state, CodeOperation::CodeSnapshot(CodeSnapshotParams {}));
        let initial = CodeOperation::CodeProjectCreate(CodeProjectCreateParams {
            target: external_state.active.clone(),
            expected: CodeProjectCreateParamsExpected { selection: external_state.selection.clone() },
            name: "Initial Projects owner".into(),
            goals: "Owned source regression".into(),
            context: String::new(),
        });
        roundtrip(&mut external, &mut external_state, initial);
        roundtrip(&mut external, &mut external_state, CodeOperation::CodeSnapshot(CodeSnapshotParams {}));
        let service = CodeServiceHandle::new(owner.handle.clone(), "code-review".into());
        let state = CodeViewState::new("code-review".into());
        let (root, cx) = cx.add_window_view(|window, cx| {
            let panel = cx.new(|cx| {
                let mut panel = ProjectsView::new(service, state, window, cx);
                panel.set_project_visible(false, cx);
                panel
            });
            gpui_kit::component::Root::new(panel, window, cx)
        });
        let panel = root.read_with(cx, |root, _| root.view().clone().downcast::<ProjectsView>().unwrap());
        cx.update(|window, cx| panel.update(cx, |panel, cx| {
            panel.poll(window, cx);
            assert_eq!(panel.service.pending_count(), 0, "hidden first poll must not start reads");
            panel.set_project_visible(true, cx);
            panel.poll(window, cx);
            assert!(panel.service.pending_tickets().any(|ticket| ticket.method == CodeMethod::CodeSnapshot));
            // The already admitted read must settle while hidden without
            // starting a new worktree inspection from its completion.
            panel.set_project_visible(false, cx);
        }));
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            let loaded = cx.update(|window, cx| panel.update(cx, |panel, cx| {
                panel.poll(window, cx);
                assert!(!panel.service.pending_tickets().any(|ticket| ticket.method == CodeMethod::CodeWorktreesRead));
                panel.state.snapshot.is_some() && panel.service.pending_count() == 0
            }));
            if loaded { break; }
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
        roundtrip(&mut external, &mut external_state, CodeOperation::CodeSnapshot(CodeSnapshotParams {}));
        let operation = CodeOperation::CodeProjectCreate(CodeProjectCreateParams {
            target: external_state.active.clone(),
            expected: CodeProjectCreateParamsExpected { selection: external_state.selection.clone() },
            name: "Owner changed while Projects hidden".into(),
            goals: "Owned source regression".into(),
            context: String::new(),
        });
        roundtrip(&mut external, &mut external_state, operation);
        roundtrip(&mut external, &mut external_state, CodeOperation::CodeSnapshot(CodeSnapshotParams {}));
        cx.update(|window, cx| panel.update(cx, |panel, cx| {
            panel.poll(window, cx);
            assert_eq!(panel.service.pending_count(), 0, "hidden invalidation must defer new reads");
            panel.set_project_visible(true, cx);
        }));
        let deadline = Instant::now() + Duration::from_secs(15);
        let mut inspected_visible_owner = false;
        loop {
            let settled = cx.update(|window, cx| panel.update(cx, |panel, cx| {
                panel.poll(window, cx);
                inspected_visible_owner |= panel.service.pending_tickets().any(|ticket| ticket.method == CodeMethod::CodeWorktreesRead);
                panel.service.pending_count() == 0 && !panel.refresh_needed
            }));
            if settled { break; }
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(inspected_visible_owner, "visible snapshot still refreshes actual worktree metadata");
        panel.read_with(cx, |panel, _| assert!(same_target(&panel.state.active, &external_state.active)));
        assert!(owner.shutdown().fully_confirmed());
        drop(panel); drop(root); drop(owner); drop(profile);
        std::fs::remove_dir_all(fixture).unwrap();
    }
    fn click_projects(cx: &mut VisualTestContext, id: &'static str) {
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let bounds = cx
            .debug_bounds(id)
            .unwrap_or_else(|| panic!("missing native control: {id}"));
        cx.simulate_click(bounds.center(), Modifiers::default());
        cx.run_until_parked();
    }
    #[gpui_kit::test]
    fn native_chat_mode_default_manual_and_explicit_muse_use_source_persistence(
        cx: &mut TestAppContext,
    ) {
        // Hard-coding Manual at the native creation boundary must fail this test.
        cx.update(gpui_kit::init);
        let (fixture, profile, mut owner) = fixture_host_mode(true);
        let mut service = CodeServiceHandle::new(owner.handle.clone(), "code-review".into());
        let mut state = CodeViewState::new("code-review".into());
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
            name: "Native mode fixture".into(),
            goals: "Synthetic only".into(),
            context: String::new(),
        });
        roundtrip(&mut service, &mut state, create);
        roundtrip(
            &mut service,
            &mut state,
            CodeOperation::CodeSnapshot(CodeSnapshotParams {}),
        );
        let (root, cx) = cx.add_window_view(|window, cx| {
            let panel = cx.new(|cx| {
                let mut panel = ProjectsView::new(service, state, window, cx);
                panel.started = true;
                panel.sync_inputs(window, cx);
                panel
            });
            gpui_kit::component::Root::new(panel, window, cx)
        });
        let panel = root.read_with(cx, |root, _| {
            root.view().clone().downcast::<ProjectsView>().unwrap()
        });
        cx.update(|window, cx| {
            panel.update(cx, |panel, cx| {
                panel.inputs["task"].update(cx, |input, cx| {
                    input.replace_all("Default Manual native fixture", window, cx)
                })
            })
        });
        cx.run_until_parked();
        click_projects(cx, "code.task.create");
        poll_view(cx, &panel);
        panel.read_with(cx, |panel, _| {
            assert!(panel.state.snapshot.as_ref().unwrap().tasks.items.iter().any(|task| matches!(task, CodeData::Inline(task) if task.title == "Default Manual native fixture" && task.mode.as_deref() == Some("manual"))));
        });
        cx.update(|window, cx| {
            panel.update(cx, |panel, cx| {
                panel.inputs["task"].update(cx, |input, cx| {
                    input.replace_all("Explicit Muse native fixture", window, cx)
                })
            })
        });
        cx.run_until_parked();
        click_projects(cx, "code.task.mode.muse");
        click_projects(cx, "code.task.create");
        poll_view(cx, &panel);
        panel.read_with(cx, |panel, _| {
            assert!(panel.state.snapshot.as_ref().unwrap().tasks.items.iter().any(|task| matches!(task, CodeData::Inline(task) if task.title == "Explicit Muse native fixture" && task.mode.as_deref() == Some("muse"))));
            assert_eq!(panel.service.pending_count(), 0);
            assert_eq!(panel.state.receipts.iter().filter(|receipt| receipt.method == CodeMethod::CodeRuntimeConnect || receipt.method == CodeMethod::CodeMessageSend).count(), 0, "creation must remain deferred");
        });
        // A second test facade reads the SAME owned source. No provider exists:
        // only the explicit closed-v1 runtime accepts this literal fixture input.
        let mut runtime_service =
            CodeServiceHandle::new(owner.handle.clone(), "code-review".into());
        let mut runtime_state = CodeViewState::new("code-review".into());
        roundtrip(
            &mut runtime_service,
            &mut runtime_state,
            CodeOperation::CodeSnapshot(CodeSnapshotParams {}),
        );
        let read_runtime = |state: &CodeViewState| {
            CodeOperation::CodeTaskRead(CodeTaskReadParams {
                target: state.active.clone().unwrap(),
                section: CodeTaskReadParamsSection::Runtime,
                cursor: None,
            })
        };
        let read = read_runtime(&runtime_state);
        let before = roundtrip(&mut runtime_service, &mut runtime_state, read);
        assert_ne!(
            before["items"][0]["permissionVerified"],
            json!(true),
            "Muse creation cannot connect"
        );
        let connect = CodeOperation::CodeRuntimeConnect(CodeRuntimeConnectParams {
            target: runtime_state.active.clone().unwrap(),
            expected: CodeProjectCreateParamsExpected {
                selection: runtime_state.selection.clone(),
            },
            binary_capability: None,
            transport: CodeRuntimeConnectParamsTransport::Exec,
            full_access: false,
            workspace_tools: None,
            workspace_toolset: None,
            tool_discovery: None,
        });
        roundtrip(&mut runtime_service, &mut runtime_state, connect);
        let send = CodeOperation::CodeMessageSend(CodeMessageSendParams {
            target: runtime_state.active.clone().unwrap(),
            expected: CodeProjectCreateParamsExpected {
                selection: runtime_state.selection.clone(),
            },
            text: "[[fixture:complete]]".into(),
            mode: None,
            files: None,
            images: None,
            annotations: None,
        });
        roundtrip(&mut runtime_service, &mut runtime_state, send);
        let deadline = Instant::now() + Duration::from_secs(5);
        let complete = loop {
            let read = read_runtime(&runtime_state);
            let result = roundtrip(&mut runtime_service, &mut runtime_state, read);
            if result["items"][0]["status"] == "completed" {
                break result;
            }
            assert!(
                Instant::now() < deadline,
                "source synthetic completion deadline"
            );
            std::thread::sleep(Duration::from_millis(5));
        };
        assert_eq!(complete["items"][0]["simulation"], json!(true));
        assert_eq!(complete["items"][0]["liveVerified"], json!(false));
        assert_eq!(complete["items"][0]["effectiveFullAccess"], json!(false));
        let session = CodeOperation::CodeTaskRead(CodeTaskReadParams {
            target: runtime_state.active.clone().unwrap(),
            section: CodeTaskReadParamsSection::Session,
            cursor: None,
        });
        let session = roundtrip(&mut runtime_service, &mut runtime_state, session);
        assert_eq!(
            session["items"][0]["executionReceipts"]
                .as_array()
                .unwrap()
                .last()
                .unwrap()["acceptance"],
            json!("accepted")
        );
        eprintln!("Native choices persisted Manual/Muse; deferred creation; explicit closed-v1 Exec read-only completion accepted.");
        poll_view(cx, &panel);
        cx.update(|window, cx| {
            panel.update(cx, |panel, cx| {
                panel.inputs["task"].update(cx, |input, cx| {
                    input.replace_all("Retained Muse form 日本", window, cx)
                })
            })
        });
        cx.run_until_parked();
        click_projects(cx, "code.task.mode.muse");
        let before_count = panel.read_with(cx, |panel, _| {
            panel.state.snapshot.as_ref().unwrap().tasks.items.len()
        });
        // The source owns stale selection refusal; the view keeps the unsent
        // request and the explicit mode while refreshing that safe identity.
        cx.update(|_, cx| {
            panel.update(cx, |panel, _| {
                panel.state.selection = "obsolete-selection".into()
            })
        });
        click_projects(cx, "code.task.create");
        poll_view(cx, &panel);
        panel.read_with(cx, |panel, cx| {
            assert_eq!(panel.value("task", cx), "Retained Muse form 日本");
            assert_eq!(
                panel.state.snapshot.as_ref().unwrap().tasks.items.len(),
                before_count
            );
            assert_eq!(
                panel.state.receipts.last().unwrap().outcome,
                ReceiptOutcome::Rejected
            );
        });
        // Model a lost admitted creation receipt at the existing state boundary.
        // Both an outstanding operation and its unknown completion forbid retry.
        let ticket = panel.read_with(cx, |panel, _| CodeTicket {
            id: "lost-create-receipt".into(),
            generation: "code-review".into(),
            selection_epoch: panel.state.selection_epoch,
            target: panel.target(),
            method: CodeMethod::CodeTaskCreate,
            tasks_query: None,
        });
        cx.update(|_, cx| panel.update(cx, |panel, _| panel.state.begin(ticket.clone()).unwrap()));
        click_projects(cx, "code.task.create");
        panel.read_with(cx, |panel, cx| {
            assert_eq!(
                panel.service.pending_count(),
                0,
                "busy create cannot be admitted"
            );
            assert_eq!(panel.value("task", cx), "Retained Muse form 日本");
        });
        cx.update(|_, cx| {
            panel.update(cx, |panel, _| {
                panel
                    .state
                    .apply(CodeEvent::Completed {
                        ticket,
                        result: Err(CodeFailure::Unknown),
                    })
                    .unwrap()
            })
        });
        click_projects(cx, "code.task.create");
        panel.read_with(cx, |panel, cx| {
            assert_eq!(
                panel.service.pending_count(),
                0,
                "unknown create cannot be retried"
            );
            assert_eq!(panel.value("task", cx), "Retained Muse form 日本");
            assert!(panel.state.has_unknown());
        });
        eprintln!("Stale source selection rejected; busy/unknown creation refused; unsent Unicode form retained.");
        assert!(owner.shutdown().fully_confirmed());
        drop(panel);
        drop(root);
        drop(owner);
        drop(profile);
        std::fs::remove_dir_all(fixture).unwrap();
    }
    #[gpui_kit::test]
    fn explicit_archive_navigation_selects_and_restores_an_actual_fixture_chat(
        cx: &mut TestAppContext,
    ) {
        cx.update(gpui_kit::init);
        let (fixture, profile, mut owner) = fixture_host();
        let mut service = CodeServiceHandle::new(owner.handle.clone(), "code-review".into());
        let mut state = CodeViewState::new("code-review".into());
        roundtrip(
            &mut service,
            &mut state,
            CodeOperation::CodeSnapshot(CodeSnapshotParams {}),
        );
        assert!(!state.snapshot.as_ref().unwrap().capabilities.real_providers);
        let create = CodeOperation::CodeProjectCreate(CodeProjectCreateParams {
            target: state.active.clone(),
            expected: CodeProjectCreateParamsExpected {
                selection: state.selection.clone(),
            },
            name: "Archive navigation owned project".into(),
            goals: "Synthetic fixture".into(),
            context: String::new(),
        });
        roundtrip(&mut service, &mut state, create);
        roundtrip(
            &mut service,
            &mut state,
            CodeOperation::CodeSnapshot(CodeSnapshotParams {}),
        );
        for request in ["Archived navigation fixture", "Visible navigation fixture"] {
            let operation = CodeOperation::CodeTaskCreate(CodeTaskCreateParams {
                target: state.active.clone(),
                expected: CodeProjectCreateParamsExpected {
                    selection: state.selection.clone(),
                },
                request: request.into(),
                mode: CodeTaskCreateParamsMode::Manual,
                run_options: None,
            });
            roundtrip(&mut service, &mut state, operation);
            roundtrip(
                &mut service,
                &mut state,
                CodeOperation::CodeSnapshot(CodeSnapshotParams {}),
            );
        }
        let archived_id = state
            .snapshot
            .as_ref()
            .unwrap()
            .tasks
            .items
            .iter()
            .find_map(|task| match task {
                CodeData::Inline(task) if task.title.contains("Archived navigation fixture") => {
                    Some(task.id.clone())
                }
                _ => None,
            })
            .expect("owned manual chat");
        let target = state.active.clone().unwrap();
        let expected = CodeProjectCreateParamsExpected {
            selection: state.selection.clone(),
        };
        roundtrip(
            &mut service,
            &mut state,
            CodeOperation::CodeTaskFlags(CodeTaskFlagsParams {
                target,
                expected,
                id: archived_id.clone(),
                pinned: None,
                archived: Some(true),
            }),
        );
        roundtrip(
            &mut service,
            &mut state,
            CodeOperation::CodeSnapshot(CodeSnapshotParams {}),
        );
        assert!(state
            .snapshot
            .as_ref()
            .unwrap()
            .tasks
            .items
            .iter()
            .all(|task| !matches!(task, CodeData::Inline(task) if task.id == archived_id)));
        let (root, cx) = cx.add_window_view(|window, cx| {
            let panel = cx.new(|cx| {
                let mut panel = ProjectsView::new(service, state, window, cx);
                panel.started = true;
                panel
            });
            gpui_kit::component::Root::new(panel, window, cx)
        });
        let panel = root.read_with(cx, |root, _| {
            root.view().clone().downcast::<ProjectsView>().unwrap()
        });
        cx.update(|_, cx| panel.update(cx, |panel, cx| panel.toggle_archived_chats(cx)));
        poll_view(cx, &panel);
        panel.read_with(cx, |panel, _| {
            assert!(panel.state.include_archived);
            assert!(panel.state.tasks_query.as_ref().unwrap().include_archived);
            assert!(panel.state.snapshot.as_ref().unwrap().tasks.items.iter().any(|task| matches!(task, CodeData::Inline(task) if task.id == archived_id && task.archived == Some(true))));
        });
        cx.update(|_, cx| panel.update(cx, |panel, cx| panel.select_task(archived_id.clone(), cx)));
        poll_view(cx, &panel);
        assert_eq!(
            panel.read_with(cx, |panel, _| panel
                .state
                .active
                .as_ref()
                .unwrap()
                .task_id
                .clone()),
            Some(archived_id.clone())
        );
        cx.update(|_, cx| panel.update(cx, |panel, cx| panel.set_task_flags("restore", cx)));
        poll_view(cx, &panel);
        panel.read_with(cx, |panel, _| {
            assert_eq!(panel.state.receipts.last().unwrap().outcome, ReceiptOutcome::Applied);
            assert!(panel.state.snapshot.as_ref().unwrap().tasks.items.iter().any(|task| matches!(task, CodeData::Inline(task) if task.id == archived_id && task.archived == Some(false))));
        });
        assert!(owner.shutdown().fully_confirmed());
        drop(panel);
        drop(root);
        drop(owner);
        drop(profile);
        std::fs::remove_dir_all(fixture).unwrap();
    }
}
