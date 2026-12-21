//! Native review leaf. Owns a facade over the caller's sole HostHandle, never a host/store.
use crate::{
    code_service::{CodeCommand, CodeServiceHandle},
    continuation_shell::{LifecycleBindings, NativeSurface, SurfaceClose, SurfaceHooks},
    host_service::HostHandle,
};
use gpui_kit::{
    component::{
        button::Button,
        input::{InputEvent, Textarea, TextareaState},
        Disableable,
    },
    *,
};
use musebench_core::{code_protocol::*, code_review::*, code_state::*};
use musebench_core::{model::CodeContentDocument, protocol::Revision};
use musebench_platform::background::OwnerReceipt;
use std::{
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
    time::{Duration, Instant},
};
#[derive(Default)]
struct Buffer {
    text: String,
    persisted: String,
}
struct Saved {
    key: String,
    text: String,
}
fn controller_error(result: &CodeResult) -> Option<String> {
    match result {
        CodeResult::CodePlanUpdate(r) => r.error.as_ref(),
        CodeResult::CodePlanApprove(r) => r.error.as_ref(),
        CodeResult::CodeReviewMark(r) => r.error.as_ref(),
        CodeResult::CodeReviewAccept(r) => r.error.as_ref(),
        CodeResult::CodeCheckpointRestore(r) => r.error.as_ref(),
        CodeResult::CodeActionsRun(r) => r.error.as_ref(),
        CodeResult::CodeValidationSave(r) => r.error.as_ref(),
        CodeResult::CodeValidationRun(r) => r.error.as_ref(),
        CodeResult::CodeCheckRun(r) => r.error.as_ref(),
        CodeResult::CodeCheckCancel(r) => r.error.as_ref(),
        CodeResult::CodePreviewStart(r) => r.error.as_ref(),
        CodeResult::CodePreviewStop(r) => r.error.as_ref(),
        CodeResult::CodeRefresh(r) => r.error.as_ref(),
        _ => None,
    }
    .map(|error| error.message.clone())
}
fn hydrated_result(method: CodeMethod, value: serde_json::Value) -> Option<CodeResult> {
    match method {
        CodeMethod::CodeSnapshot => serde_json::from_value(value)
            .ok()
            .map(|v| CodeResult::CodeSnapshot(CodeData::Inline(v))),
        CodeMethod::CodeTaskRead => serde_json::from_value(value)
            .ok()
            .map(|v| CodeResult::CodeTaskRead(CodeData::Inline(v))),
        CodeMethod::CodeReviewFile => serde_json::from_value(value)
            .ok()
            .map(|v| CodeResult::CodeReviewFile(CodeData::Inline(v))),
        CodeMethod::CodeReviewCheckpoint => serde_json::from_value(value)
            .ok()
            .map(|v| CodeResult::CodeReviewCheckpoint(CodeData::Inline(v))),
        CodeMethod::CodeReviewRun => serde_json::from_value(value)
            .ok()
            .map(|v| CodeResult::CodeReviewRun(CodeData::Inline(v))),
        CodeMethod::CodeReviewDiff => serde_json::from_value(value)
            .ok()
            .map(|v| CodeResult::CodeReviewDiff(CodeData::Inline(v))),
        CodeMethod::CodeReviewFilePage => serde_json::from_value(value)
            .ok()
            .map(|v| CodeResult::CodeReviewFilePage(CodeData::Inline(v))),
        CodeMethod::CodeReviewFeedback => serde_json::from_value(value)
            .ok()
            .map(|v| CodeResult::CodeReviewFeedback(CodeData::Inline(v))),
        CodeMethod::CodeOutputRead => serde_json::from_value(value)
            .ok()
            .map(|v| CodeResult::CodeOutputRead(CodeData::Inline(v))),
        CodeMethod::CodeActionsRead => serde_json::from_value(value)
            .ok()
            .map(|v| CodeResult::CodeActionsRead(CodeData::Inline(v))),
        CodeMethod::CodeSourceNavigate => serde_json::from_value(value)
            .ok()
            .map(|v| CodeResult::CodeSourceNavigate(CodeData::Inline(v))),
        _ => None,
    }
}
struct ReviewHydration {
    original: CodeTicket,
    response: CodeResponse,
    document: CodeContentDocument,
    host_revision: Revision,
    chunk_id: Option<String>,
}
pub struct CodeReviewView {
    service: CodeServiceHandle,
    pub state: CodeReviewState,
    inputs: BTreeMap<&'static str, Entity<TextareaState>>,
    buffers: BTreeMap<String, Buffer>,
    saved: BTreeMap<String, Vec<Saved>>,
    subscriptions: Vec<Subscription>,
    selected_restore: BTreeSet<String>,
    status: String,
    started: bool,
    close_request: Option<String>,
    hydration: Option<ReviewHydration>,
    review_next: bool,
    // Retain the original fixture authority through preview initialization and cleanup.
    preview_profile: Option<std::sync::Arc<musebench_platform::profile::PilotProfile>>,
    preview: Option<crate::preview_viewer::PreviewViewer>,
    preview_binding: Option<PreviewBinding>,
    preview_read: Option<(String, PreviewRead)>,
    preview_deferred: Option<DeferredPreviewRead>,
    preview_visible: bool,
    preview_verified: bool,
    preview_reveal_pending: bool,
    preview_retry_allowed: bool,
    preview_retry: Option<(PreviewBinding, Instant)>,
    acknowledgments: ReviewAcknowledgments,
    review_scroll: ScrollHandle,
}
#[derive(Default)]
struct ReviewAcknowledgments {
    desired: Option<Revision>,
    attempted: Option<Revision>,
    pending: Option<(String, Revision)>,
}
impl ReviewAcknowledgments {
    fn queue(&mut self, revision: Revision) {
        if self.attempted.is_none_or(|sent| revision > sent) {
            self.desired = Some(self.desired.map_or(revision, |old| old.max(revision)));
        }
    }
    fn admitted(&mut self, id: String, revision: Revision) {
        self.pending = Some((id, revision));
        self.attempted = Some(revision);
        self.desired = self.desired.filter(|desired| *desired > revision);
    }
}
#[derive(Clone)]
struct PreviewBinding {
    target: Target,
    selection_epoch: u64,
    revision: String,
    lease_id: String,
    url: String,
}
impl PreviewBinding {
    fn matches(&self, other: &Self) -> bool {
        same_target(&Some(self.target.clone()), &Some(other.target.clone()))
            && self.selection_epoch == other.selection_epoch && self.revision == other.revision
            && self.lease_id == other.lease_id && self.url == other.url
    }
}
struct DeferredPreviewRead {
    action: PreviewRead,
    target: Target,
    selection_epoch: u64,
}
impl DeferredPreviewRead {
    fn matches(&self, target: &Option<Target>, selection_epoch: u64) -> bool {
        self.selection_epoch == selection_epoch && same_target(&Some(self.target.clone()), target)
    }
}
#[derive(Clone, Copy)]
enum PreviewRead {
    Open,
    Retry,
    AfterOpen,
    Mark,
}
const FIELDS: [(&str, &str); 12] = [
    ("plan", "Plan"),
    ("criteria", "Criteria (one per line)"),
    ("run", "Captured run ID"),
    ("note", "Review feedback"),
    ("start", "Feedback start line (1)"),
    ("end", "Feedback end line (1)"),
    ("script", "Package script name"),
    ("preview-script", "Preview script from package.json"),
    ("validation", "Validation scripts (one per line)"),
    ("search", "Captured output search"),
    ("line", "Source line (1)"),
    ("column", "Source column (1)"),
];
impl CodeReviewView {
    pub fn new(
        host: HostHandle,
        generation: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut this = Self {
            service: CodeServiceHandle::new(host, generation.clone()),
            state: CodeReviewState::new(generation),
            inputs: BTreeMap::new(),
            buffers: BTreeMap::new(),
            saved: BTreeMap::new(),
            subscriptions: vec![],
            selected_restore: BTreeSet::new(),
            status: String::new(),
            started: false,
            close_request: None,
            hydration: None,
            review_next: false,
            preview_profile: None,
            preview: None,
            preview_binding: None,
            preview_read: None,
            preview_deferred: None,
            preview_visible: true,
            preview_verified: false,
            preview_reveal_pending: false,
            preview_retry_allowed: false,
            preview_retry: None,
            acknowledgments: ReviewAcknowledgments::default(),
            review_scroll: ScrollHandle::new(),
        };
        for (field, label) in FIELDS {
            let input = cx.new(|cx| {
                TextareaState::new(window, cx)
                    .auto_grow(1, 6)
                    .placeholder(label)
            });
            this.subscriptions.push(cx.subscribe_in(
                &input,
                window,
                move |this, input, event, _, cx| {
                    if matches!(event, InputEvent::Change) && !this.state.transport.is_closing() {
                        let key = this.form_key(field);
                        this.buffers.entry(key).or_default().text =
                            input.read(cx).value().to_string();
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
    fn preview_binding(&self) -> Option<PreviewBinding> {
        if !self.state.evidence_current || self.state.transport.is_closing() {
            return None;
        }
        let target = self.target()?;
        let review = self.state.review.as_ref()?;
        let status = review.preview_status.as_ref()?;
        if !matches!(&status.status, CodePreviewStatusKind::Running)
            || status.revision.as_deref() != Some(review.revision.as_str())
        {
            return None;
        }
        let viewer = status.viewer.as_ref()?;
        Some(PreviewBinding {
            target,
            selection_epoch: self.state.transport.selection_epoch,
            revision: review.revision.clone(),
            lease_id: viewer.lease_id.clone(),
            url: viewer.url.clone(),
        })
    }
    fn preview_current(&self) -> bool {
        let Some(old) = self.preview_binding.as_ref() else {
            return false;
        };
        self.preview
            .as_ref()
            .is_some_and(|viewer| viewer.lease_id == old.lease_id && viewer.url == old.url)
            && self.preview_binding().is_some_and(|now| {
                same_target(&Some(old.target.clone()), &Some(now.target))
                    && old.selection_epoch == now.selection_epoch
                    && old.revision == now.revision
                    && old.lease_id == now.lease_id
                    && old.url == now.url
            })
    }
    fn revoke_preview_for_source_change(&mut self) {
        if self.preview.as_ref().is_some_and(|viewer| !viewer.closing()) {
            // Invalidation revokes the old viewer immediately. At most one fresh
            // source read may reopen the same original lease within ten seconds.
            let same_owner = self.preview_binding.as_ref().is_some_and(|binding| {
                binding.selection_epoch == self.state.transport.selection_epoch
                    && same_target(&Some(binding.target.clone()), &self.target())
            });
            if !self.state.evidence_current && same_owner && self.preview_retry_allowed
                && !self.state.transport.is_closing()
            {
                self.preview_retry_allowed = false;
                self.preview_retry = self.preview_binding.clone().map(|binding| (binding, Instant::now() + Duration::from_secs(10)));
                self.status = "Preview source changed; checking the original lease again.".into();
                crate::preview_viewer::preview_diagnostic("source-invalidated-retry");
            } else {
                self.preview_retry = None;
                self.status = "Preview source changed; open the local preview again.".into();
                crate::preview_viewer::preview_diagnostic("source-changed-revoke");
            }
            self.preview_verified = false;
        }
        if let Some(viewer) = self.preview.as_mut() { viewer.revoke(); }
    }
    fn preview_request_read(&mut self, action: PreviewRead, cx: &mut Context<Self>) {
        if self.state.transport.is_closing() {
            self.status = "Preview is unavailable while Review is closing.".into();
            cx.notify();
            return;
        }
        let Some(target) = self.target().filter(|target| target.task_id.is_some()) else {
            self.status = "Select a chat before opening its preview.".into();
            cx.notify();
            return;
        };
        if self.preview_read.is_some() || self.preview_deferred.is_some() {
            // Never overwrite the owner or replay an in-flight inspection.
            return;
        }
        let read = DeferredPreviewRead {
            action,
            target,
            selection_epoch: self.state.transport.selection_epoch,
        };
        if self.service.pending_count() != 0 || self.hydration.is_some() {
            self.preview_deferred = Some(read);
            self.status = "Waiting for the current review read before checking the preview.".into();
            cx.notify();
            return;
        }
        self.preview_start_read(read, cx);
    }
    fn preview_start_read(&mut self, read: DeferredPreviewRead, cx: &mut Context<Self>) {
        if !read.matches(&self.target(), self.state.transport.selection_epoch) {
            self.status = "The selected chat changed; open its preview again.".into();
            cx.notify();
            return;
        }
        let before: BTreeSet<String> = self.service.pending_tickets().map(|t| t.id.clone()).collect();
        self.send(
            CodeOperation::CodeTaskRead(CodeTaskReadParams {
                target: read.target.clone(),
                section: CodeTaskReadParamsSection::Review,
                cursor: None,
            }),
            None,
            &[],
            cx,
        );
        if let Some(ticket) = self.service.pending_tickets().find(|ticket| {
            !before.contains(&ticket.id)
                && ticket.method == CodeMethod::CodeTaskRead
                && ticket.selection_epoch == read.selection_epoch
                && same_target(&ticket.target, &Some(read.target.clone()))
        }) {
            self.preview_read = Some((ticket.id.clone(), read.action));
            if matches!(read.action, PreviewRead::AfterOpen) { crate::preview_viewer::preview_diagnostic("after-open-read-admitted"); }
            self.status = "Checking the current preview lease...".into();
        }
        cx.notify();
    }
    fn preview_read_complete(
        &mut self,
        action: PreviewRead,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            PreviewRead::Open | PreviewRead::Retry => {
                let Some(binding) = self.preview_binding() else {
                    if matches!(action, PreviewRead::Retry) { self.preview_retry = None; }
                    self.status = "Preview is not available for this selection.".into();
                    return;
                };
                if matches!(action, PreviewRead::Retry) {
                    let Some((original, deadline)) = self.preview_retry.take() else { return; };
                    if Instant::now() >= deadline || !original.matches(&binding) {
                        self.status = "The preview source changed; open it again.".into();
                        crate::preview_viewer::preview_diagnostic("retry-source-changed");
                        return;
                    }
                    crate::preview_viewer::preview_diagnostic("retry-source-confirmed");
                } else {
                    self.preview_retry = None;
                    self.preview_retry_allowed = true;
                }
                let Some(profile) = self.preview_profile.clone() else {
                    self.status = "Preview profile unavailable.".into();
                    return;
                };
                match crate::preview_viewer::PreviewViewer::begin(
                    profile,
                    binding.lease_id.clone(),
                    binding.url.clone(),
                ) {
                    Ok(viewer) => {
                        self.preview = Some(viewer);
                        self.preview_binding = Some(binding);
                        self.preview_verified = false;
                        self.preview_reveal_pending = true;
                        crate::preview_viewer::preview_diagnostic("viewer-open-started");
                        self.status = "Opening the local preview...".into();
                    }
                    Err(error) => self.status = error.into(),
                }
            }
            PreviewRead::AfterOpen => {
                if self.preview_current() && self.preview.as_ref().is_some_and(|v| v.witnessed()) {
                    self.preview_verified = self
                        .preview
                        .as_ref()
                        .is_some_and(|viewer| viewer.set_visible(self.preview_visible, cx));
                    if self.preview_reveal_pending && self.preview_verified && self.preview_visible {
                        // The preview is the scroll container's second direct child.
                        self.review_scroll.scroll_to_top_of_item(1);
                    }
                    self.preview_reveal_pending = false;
                    crate::preview_viewer::preview_diagnostic(if self.preview_verified { "after-open-visible" } else { "after-open-visibility-failed" });
                    self.status = if self.preview_verified {"Local preview opened. Review it before marking it inspected."} else {"Preview visibility could not be confirmed."}.into();
                } else {
                    self.preview_reveal_pending = false;
                    crate::preview_viewer::preview_diagnostic("after-open-binding-changed");
                    self.status = "Preview changed before the opened view was verified.".into();
                    if let Some(viewer) = self.preview.as_mut() { viewer.revoke(); }
                    self.preview_verified = false;
                }
            }
            PreviewRead::Mark => {
                if self.preview_visible
                    && self.preview_verified
                    && self.preview_current()
                    && self.preview.as_ref().is_some_and(|v| v.presented(cx))
                {
                    if let Some(binding) = self.preview_binding.clone() {
                        self.send(
                            CodeOperation::CodePreviewInspect(CodePreviewInspectParams {
                                target: binding.target,
                                expected: self.expected(),
                                revision: binding.revision,
                                viewer_lease_id: Some(binding.lease_id),
                            }),
                            None,
                            &[],
                            cx,
                        );
                    }
                } else {
                    self.status =
                        "The preview changed; refresh it before marking it inspected.".into();
                }
            }
        }
        let _ = window;
        cx.notify();
    }
    fn preview_visibility(
        &mut self,
        visible: bool,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        self.preview_visible = visible;
        if let Some(viewer) = &self.preview {
            if !viewer.set_visible(visible && self.preview_verified, cx) {
                self.preview_verified = false;
                return Err("Preview visibility could not be confirmed.");
            }
        }
        cx.notify();
        Ok(())
    }
    fn target(&self) -> Option<Target> {
        self.state.transport.active.clone()
    }
    fn expected(&self) -> CodeProjectCreateParamsExpected {
        CodeProjectCreateParamsExpected {
            selection: self.state.transport.selection.clone(),
        }
    }
    fn form_key(&self, field: &str) -> String {
        let t = self.target();
        format!(
            "{}:{}/{}",
            t.as_ref().map(|t| t.project_id.as_str()).unwrap_or(""),
            t.as_ref().and_then(|t| t.task_id.as_deref()).unwrap_or(""),
            field
        )
    }
    fn value(&self, field: &str, cx: &App) -> String {
        self.inputs[field].read(cx).value().to_string()
    }
    fn dirty(&self) -> bool {
        self.buffers.iter().any(|(key, b)| {
            ["/plan", "/criteria", "/validation", "/note"]
                .iter()
                .any(|s| key.ends_with(s))
                && b.text != b.persisted
        })
    }
    fn capture_inputs(&mut self, cx: &App) {
        // Native setters/IME edits can precede their Change notification. Capture
        // the actual widget before a response changes selection or persisted text.
        for (field, _) in FIELDS {
            let key = self.form_key(field);
            let value = self.value(field, cx);
            if !value.is_empty() || self.buffers.contains_key(&key) {
                self.buffers.entry(key).or_default().text = value;
            }
        }
    }
    fn load_clean_default(&mut self, field: &str, default: String) {
        let key = self.form_key(field);
        let buffer = self.buffers.entry(key).or_insert_with(|| Buffer {
            text: default.clone(),
            persisted: default.clone(),
        });
        if buffer.text == buffer.persisted {
            buffer.text = default.clone();
            buffer.persisted = default;
        }
    }
    fn unavailable(&self, method: CodeMethod) -> bool {
        self.state.transport.is_closing()
            || !self.service.is_ready()
            || self.state.transport.snapshot.as_ref().is_none_or(|s| {
                s.capabilities
                    .availability
                    .get(&method)
                    .is_none_or(|a| !a.available)
            })
    }
    fn send(
        &mut self,
        operation: CodeOperation,
        binding: Option<ReviewBinding>,
        fields: &[&str],
        cx: &mut Context<Self>,
    ) {
        self.capture_inputs(cx);
        let method = operation.method();
        if !method.is_mutation()
            && (self.hydration.is_some()
                || self
                    .service
                    .pending_tickets()
                    .any(|ticket| !ticket.method.is_mutation()))
        {
            self.status = "This read is still outstanding. Wait for its captured result before choosing another page or output.".into();
            cx.notify();
            return;
        }
        if self.state.transport.is_closing()
            || (!matches!(method, CodeMethod::CodeSnapshot) && self.unavailable(method))
            || binding
                .as_ref()
                .is_some_and(|b| !same_target(&Some(b.target.clone()), &self.target()))
        {
            self.status =
                "The controller has not granted this operation, or the review surface is closing."
                    .into();
            cx.notify();
            return;
        }
        if method.is_mutation()
            && self.state.transport.busy(&self.target())
            && !matches!(
                method,
                CodeMethod::CodeCheckCancel | CodeMethod::CodePreviewStop
            )
        {
            self.status="An operation is outstanding or unknown. Its receipt must be reconciled before another mutation.".into();
            cx.notify();
            return;
        }
        let forms = fields
            .iter()
            .map(|f| Saved {
                key: self.form_key(f),
                text: self.value(f, cx),
            })
            .collect::<Vec<_>>();
        match self.service.send(CodeCommand {
            selection_epoch: self.state.transport.selection_epoch,
            target: self.target(),
            operation,
        }) {
            Ok(()) => {
                let ticket = self
                    .service
                    .pending_tickets()
                    .find(|t| !self.state.transport.contains_pending(&t.id))
                    .cloned();
                if let Some(ticket) = ticket {
                    let id = ticket.id.clone();
                    if let Some(source) = binding.as_ref() {
                        let changed = self.state.source.as_ref() != Some(source);
                        if let Err(error) = self
                            .state
                            .apply(CodeReviewEvent::SelectSource(Some(source.clone())))
                        {
                            // Admission already succeeded. Keep its exact ticket
                            // drainable even if a local selection invariant fails.
                            let tracked = self.state.apply(CodeReviewEvent::Begin {
                                ticket,
                                binding: None,
                            });
                            self.status = format!(
                                "Admitted read selection rejected: {error:?}; receipt tracking: {tracked:?}."
                            );
                            cx.notify();
                            return;
                        }
                        if changed {
                            self.selected_restore.clear();
                        }
                    }
                    if let Err(error) = self.state.apply(CodeReviewEvent::Begin { ticket, binding })
                    {
                        self.status =
                            format!("Request tracking rejected: {error:?}; close remains fenced.");
                    } else if !forms.is_empty() {
                        self.saved.insert(id, forms);
                    }
                }
            }
            Err(_) => {
                self.status =
                    "The shared host is busy or unavailable. No request was admitted.".into()
            }
        }
        cx.notify();
    }
    // ACK only an actual delivered invalidation or accepted snapshot. Each
    // admitted ACK is attempted once; newer deliveries remain independently queued.
    fn try_acknowledgment(&mut self, cx: &mut Context<Self>) {
        if self.state.transport.is_closing() || self.acknowledgments.pending.is_some()
            || self.hydration.is_some() || self.service.pending_count() != 0
        { return; }
        let Some(revision) = self.acknowledgments.desired else { return; };
        let before: BTreeSet<String> = self.service.pending_tickets().map(|t| t.id.clone()).collect();
        self.send(CodeOperation::StateAck(StateAckParams { revision }), None, &[], cx);
        if let Some(ticket) = self.service.pending_tickets().find(|t| t.method == CodeMethod::StateAck && !before.contains(&t.id)) {
            self.acknowledgments.admitted(ticket.id.clone(), revision);
        }
    }
    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.send(
            CodeOperation::CodeSnapshot(CodeSnapshotParams {}),
            None,
            &[],
            cx,
        );
    }
    fn refresh_controller(&mut self, cx: &mut Context<Self>) {
        if let Some(target) = self.target() {
            self.send(
                CodeOperation::CodeRefresh(CodePlanApproveParams {
                    target,
                    expected: self.expected(),
                }),
                None,
                &[],
                cx,
            );
        } else {
            self.refresh(cx);
        }
    }
    fn read_sections(&mut self, cx: &mut Context<Self>) {
        if let Some(target) = self.target().filter(|t| t.task_id.is_some()) {
            self.review_next = true;
            self.send(
                CodeOperation::CodeTaskRead(CodeTaskReadParams {
                    target,
                    section: CodeTaskReadParamsSection::Summary,
                    cursor: None,
                }),
                None,
                &[],
                cx,
            );
        }
    }
    fn hydration_failed(job: ReviewHydration, error: CodeFailure) -> CodeEvent {
        CodeEvent::Completed {
            ticket: job.original,
            result: Err(error),
        }
    }
    /// A read stays pending in the model until all its exact retained references
    /// are assembled. Only one document and one chunk request can exist here.
    fn pump_content(&mut self) -> Result<(), CodeFailure> {
        let job = self.hydration.as_mut().ok_or(CodeFailure::Rejected)?;
        let reference = job.document.next_reference().ok_or(CodeFailure::Rejected)?;
        self.service
            .send(CodeCommand {
                selection_epoch: job.original.selection_epoch,
                target: job.original.target.clone(),
                operation: CodeOperation::MessageTextRead(MessageTextReadParams {
                    body_ref: reference.body_ref,
                    cursor: job.document.cursor(),
                }),
            })
            .map_err(|_| CodeFailure::Rejected)?;
        let ticket = self
            .service
            .pending_tickets()
            .find(|ticket| !self.state.transport.contains_pending(&ticket.id))
            .cloned()
            .ok_or(CodeFailure::Rejected)?;
        job.chunk_id = Some(ticket.id.clone());
        self.state
            .apply(CodeReviewEvent::Begin {
                ticket,
                binding: None,
            })
            .map_err(|_| CodeFailure::Rejected)
    }
    fn hydrate_event(&mut self, event: CodeEvent) -> Option<CodeEvent> {
        let CodeEvent::Completed { ticket, result } = event else {
            return Some(event);
        };
        if ticket.method == CodeMethod::MessageTextRead
            && self
                .hydration
                .as_ref()
                .is_some_and(|job| job.chunk_id.as_deref() == Some(ticket.id.as_str()))
        {
            let mut job = self.hydration.take().expect("owned hydration chunk");
            let discharge = self
                .state
                .apply(CodeReviewEvent::Service(CodeEvent::Completed {
                    ticket: ticket.clone(),
                    result: result.clone(),
                }));
            if discharge.is_err()
                || self.state.transport.is_closing()
                || job.original.selection_epoch != self.state.transport.selection_epoch
                || job.host_revision != self.state.transport.revision
                || !same_target(&job.original.target, &self.target())
            {
                self.status = "The retained read was cancelled after its admitted chunk drained; refresh the selected source.".into();
                self.state.refresh_needed = true;
                return Some(Self::hydration_failed(job, CodeFailure::Stale));
            }
            let chunk = result.ok().and_then(|r| match r.result {
                Some(CodeResult::MessageTextRead(CodeData::Inline(CodeTextChunk::Content(
                    chunk,
                )))) => Some(chunk),
                _ => None,
            });
            if chunk.is_none_or(|chunk| job.document.apply(&ticket.generation, chunk).is_err()) {
                self.status =
                    "Retained content failed its generation, identity or capacity checks.".into();
                return Some(Self::hydration_failed(job, CodeFailure::Rejected));
            }
            job.chunk_id = None;
            if job.document.next_reference().is_some() {
                self.hydration = Some(job);
                if let Err(error) = self.pump_content() {
                    return Some(Self::hydration_failed(
                        self.hydration.take().expect("retained failed read"),
                        error,
                    ));
                }
                return None;
            }
            let ReviewHydration {
                original,
                mut response,
                document,
                ..
            } = job;
            let Some(result) = hydrated_result(original.method, document.into_value()) else {
                self.status =
                    "Retained content could not be decoded as its original typed result.".into();
                return Some(CodeEvent::Completed {
                    ticket: original,
                    result: Err(CodeFailure::Rejected),
                });
            };
            response.result = Some(result);
            return Some(CodeEvent::Completed {
                ticket: original,
                result: Ok(Box::new(response)),
            });
        }
        if !ticket.method.is_mutation() && ticket.method != CodeMethod::MessageTextRead {
            if let Ok(mut response) = result {
                if response.error.is_none() {
                    let value = response
                        .result
                        .as_ref()
                        .and_then(|r| serde_json::to_value(r).ok());
                    if let Some(value) = value {
                        match CodeContentDocument::new(
                            self.state.transport.generation.clone(),
                            value,
                        ) {
                            Ok(mut document) => {
                                if document.next_reference().is_some() {
                                    if self.state.transport.is_closing() || self.hydration.is_some()
                                    {
                                        return Some(CodeEvent::Completed {
                                            ticket,
                                            result: Err(CodeFailure::Rejected),
                                        });
                                    }
                                    response.result = None;
                                    self.hydration = Some(ReviewHydration {
                                        original: ticket,
                                        response: *response,
                                        document,
                                        host_revision: self.state.transport.revision,
                                        chunk_id: None,
                                    });
                                    if let Err(error) = self.pump_content() {
                                        return Some(Self::hydration_failed(
                                            self.hydration.take().expect("failed retained read"),
                                            error,
                                        ));
                                    }
                                    return None;
                                }
                            }
                            Err(_) => {
                                return Some(CodeEvent::Completed {
                                    ticket,
                                    result: Err(CodeFailure::Rejected),
                                });
                            }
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
    fn sync_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let defaults = if let Some((plan, criteria)) = self.state.editable_plan() {
            vec![("plan", plan), ("criteria", criteria.join("\n"))]
        } else {
            vec![]
        };
        for (field, default) in defaults {
            self.load_clean_default(field, default);
        }
        let validation = self.state.validation_scripts().map(|v| v.join("\n"));
        if let Some(default) = validation {
            self.load_clean_default("validation", default);
        }
        for (field, _) in FIELDS {
            let key = self.form_key(field);
            let value = self
                .buffers
                .get(&key)
                .map(|b| b.text.clone())
                .unwrap_or_default();
            if self.value(field, cx) != value {
                self.inputs[field].update(cx, |input, cx| input.set_value(value, window, cx));
            }
        }
    }
    fn poll(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.capture_inputs(cx);
        if !self.started && self.service.is_ready() && !self.state.transport.is_closing() {
            self.refresh(cx);
            self.started = self.service.pending_count() > 0;
        }
        let mut changed = false;
        let mut snapshot = false;
        let mut summary = false;
        for event in self.service.poll() {
            changed = true;
            let Some(event) = self.hydrate_event(event) else {
                continue;
            };
            let details = match &event {
                CodeEvent::Completed { ticket, result } => Some((
                    ticket.id.clone(),
                    ticket.method,
                    result
                        .as_ref()
                        .ok()
                        .and_then(|r| r.result.as_ref())
                        .and_then(CodeResult::mutation_identity)
                        .is_some_and(|r| matches!(r.outcome, CodeOutcome::Applied)),
                    result.as_ref().ok().and_then(|r| {
                        r.error
                            .as_ref()
                            .map(|e| e.message.clone())
                            .or_else(|| r.result.as_ref().and_then(controller_error))
                    }),
                )),
                _ => None,
            };
            let preview_completion = match &event {
                CodeEvent::Completed { ticket, result }
                    if self
                        .preview_read
                        .as_ref()
                        .is_some_and(|(id, _)| id == &ticket.id) =>
                {
                    let review = result
                        .as_ref()
                        .ok()
                        .and_then(|r| r.result.as_ref())
                        .is_some_and(|result| match result {
                            CodeResult::CodeTaskRead(CodeData::Inline(page)) => {
                                page.items.iter().any(|item| {
                                    matches!(item, CodeData::Inline(CodeSectionValue::Review(_)))
                                })
                            }
                            _ => false,
                        });
                    Some(review)
                }
                _ => None,
            };
            let invalidation = match &event { CodeEvent::Invalidated { revision, .. } => Some(*revision), _ => None };
            let acknowledgment = match &event {
                CodeEvent::Completed { ticket, result } if ticket.method == CodeMethod::StateAck => Some((ticket.id.clone(), result.clone())),
                _ => None,
            };
            let snapshot_revision = match &event {
                CodeEvent::Completed { result: Ok(response), .. } if response.error.is_none() => match &response.result {
                    Some(CodeResult::CodeSnapshot(CodeData::Inline(snapshot))) => Some(snapshot.revision), _ => None,
                },
                _ => None,
            };
            let before = self.target();
            let accepted = self.state.apply(CodeReviewEvent::Service(event));
            if accepted.is_ok() {
                if let Some(revision) = invalidation { self.acknowledgments.queue(revision); self.revoke_preview_for_source_change(); }
                if let Some(revision) = snapshot_revision { self.acknowledgments.queue(revision); }
            }
            if let Some((id, result)) = acknowledgment {
                if self.acknowledgments.pending.as_ref().is_some_and(|(pending, _)| pending == &id) {
                    let (_, revision) = self.acknowledgments.pending.take().expect("matched ACK");
                    let confirmed = accepted.is_ok() && result.as_ref().is_ok_and(|response| response.error.is_none()
                        && matches!(&response.result, Some(CodeResult::StateAck(CodeData::Inline(receipt))) if receipt.acknowledged_revision == revision));
                    crate::preview_viewer::preview_diagnostic(if confirmed { "source-ack-confirmed" } else { "source-ack-unconfirmed" });
                }
            }
            if let Some(has_review) = preview_completion {
                if let Some((_, action)) = self.preview_read.take() {
                    if accepted.is_ok() && has_review {
                        self.preview_read_complete(action, window, cx);
                    } else {
                        if matches!(action, PreviewRead::Retry) { self.preview_retry = None; }
                        if self.preview_retry.is_none() {
                            self.status = "Preview source read did not confirm the current lease.".into();
                        }
                        crate::preview_viewer::preview_diagnostic("source-read-failed");
                        if let Some(viewer) = self.preview.as_mut() {
                            viewer.revoke();
                        }
                        self.preview_verified = false;
                    }
                }
            }
            changed = true;
            if let Some((id, method, applied, error)) = details {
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
                    self.status=if applied{"Controller confirmed the operation; refreshing evidence."}else{"The operation did not confirm success. Its receipt is retained; unknown mutations are never replayed."}.into();
                }
                if let Some(error) = error {
                    self.status = error;
                }
                if accepted.is_ok() {
                    snapshot |= method == CodeMethod::CodeSnapshot;
                    summary |= method == CodeMethod::CodeTaskRead;
                }
            }
            if let Err(error) = accepted {
                self.status =
                    format!("Review response rejected: {error:?}. Refresh the selected source.");
            }
            if !same_target(&before, &self.target()) {
                self.selected_restore.clear();
                self.sync_inputs(window, cx);
            }
        }
        if snapshot && !self.state.transport.is_closing() {
            self.read_sections(cx);
        }
        if summary {
            self.sync_inputs(window, cx);
        }
        // Flow control precedes new review reads so a resync timer cannot
        // continually revoke a verified preview while Review owns the surface.
        self.try_acknowledgment(cx);
        // A click while a different read is draining retains only this selected
        // owner/epoch. Its actual source read is still admitted and witnessed later.
        if self.preview_deferred.is_some()
            && self.service.pending_count() == 0
            && self.hydration.is_none()
            && self.preview_read.is_none()
            && !self.state.transport.is_closing()
        {
            let read = self.preview_deferred.take().expect("checked deferred preview read");
            self.preview_start_read(read, cx);
        }
        if self.review_next
            && self.hydration.is_none()
            && self.service.pending_count() == 0
            && !self.state.transport.is_closing()
        {
            self.review_next = false;
            if let Some(target) = self.target().filter(|t| t.task_id.is_some()) {
                self.send(
                    CodeOperation::CodeTaskRead(CodeTaskReadParams {
                        target,
                        section: CodeTaskReadParamsSection::Review,
                        cursor: None,
                    }),
                    None,
                    &[],
                    cx,
                );
            }
        }
        if self.state.refresh_needed
            && self.service.pending_count() == 0
            && self.hydration.is_none()
            && self.state.transport.pending_count() == 0
            && !self.state.transport.is_closing()
        {
            self.state.refresh_needed = false;
            self.refresh(cx);
        }
        let current = self.preview_current();
        if !current { self.revoke_preview_for_source_change(); }
        if let Some(viewer) = self.preview.as_mut() {
            viewer.poll(current, window, cx);
        }
        if self.preview.as_ref().is_some_and(|v| v.witnessed())
            && !self.preview_verified
            && self.preview_read.is_none()
            && self.preview_deferred.is_none()
            && current
        {
            crate::preview_viewer::preview_diagnostic("navigation-witnessed-request-review");
            self.preview_request_read(PreviewRead::AfterOpen, cx);
        }
        if self.preview.as_ref().is_some_and(|v| v.failed() || v.navigation_failed()) {
            self.status = "Preview browser could not load the local page.".into();
            if let Some(viewer) = self.preview.as_mut() {
                viewer.revoke();
            }
        }
        if !self.state.transport.is_closing()
            && self
                .preview
                .as_ref()
                .is_some_and(|v| v.closing() && v.settled())
        {
            self.preview = None;
            self.preview_binding = None;
            self.preview_verified = false;
        }
        if let Some((binding, deadline)) = self.preview_retry.as_ref() {
            if Instant::now() >= *deadline || binding.selection_epoch != self.state.transport.selection_epoch
                || !same_target(&Some(binding.target.clone()), &self.target()) || self.state.transport.is_closing()
            {
                self.preview_retry = None;
                self.status = "Preview could not be reconfirmed; open it again.".into();
                crate::preview_viewer::preview_diagnostic("retry-expired-or-selection-changed");
            } else if self.preview.is_none() && self.preview_read.is_none() && self.preview_deferred.is_none()
                && self.state.evidence_current && self.acknowledgments.desired.is_none()
                && self.service.pending_count() == 0 && self.hydration.is_none()
            {
                crate::preview_viewer::preview_diagnostic("retry-source-read");
                self.preview_request_read(PreviewRead::Retry, cx);
            }
        }
        if changed || self.preview.is_some() || self.preview_retry.is_some() {
            cx.notify();
        }
    }
    pub fn close(
        &mut self,
        request: SurfaceClose,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<OwnerReceipt> {
        self.capture_inputs(cx);
        let request_id = match request {
            SurfaceClose::Begin { request_id } => {
                if self
                    .close_request
                    .as_ref()
                    .is_some_and(|r| r != &request_id)
                {
                    return None;
                }
                self.close_request = Some(request_id.clone());
                self.state.transport.begin_close();
                self.service.begin_close();
                self.review_next = false;
                self.preview_read = None;
                self.preview_deferred = None;
                self.preview_retry = None;
                self.preview_retry_allowed = false;
                self.preview_verified = false;
                if let Some(viewer) = self.preview.as_mut() {
                    viewer.revoke();
                }
                for input in self.inputs.values() {
                    input.update(cx, |input, cx| input.set_disabled(true, cx));
                }
                request_id
            }
            SurfaceClose::Poll { request_id } => request_id,
        };
        if self.close_request.as_deref() != Some(request_id.as_str()) {
            return None;
        }
        self.poll(window, cx);
        if self.service.pending_count() != 0
            || self.state.transport.pending_count() != 0
            || self.hydration.is_some()
        {
            return None;
        }
        if self
            .preview
            .as_ref()
            .is_some_and(|viewer| !viewer.settled() && !viewer.unknown())
        {
            return None;
        }
        let dirty = self.dirty();
        let unknown = self.state.transport.has_unknown()
            || self.preview.as_ref().is_some_and(|viewer| viewer.unknown());
        Some(OwnerReceipt {
            owner_id: "code-review".into(),
            persisted: !dirty && !unknown,
            dirty,
            busy: false,
            confirmed: !unknown,
            unknown,
        })
    }
    pub fn resume_close(
        &mut self,
        request_id: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.close_request.as_deref() != Some(request_id)
            || !self.state.transport.is_closing()
            || self.service.pending_count() != 0
            || self.state.transport.pending_count() != 0
            || self.hydration.is_some()
            || self.state.transport.has_unknown()
        {
            return false;
        }
        if !self.service.resume_close() {
            return false;
        }
        if !self.state.transport.resume_close() {
            self.service.begin_close();
            return false;
        }
        self.close_request = None;
        for input in self.inputs.values() {
            input.update(cx, |input, cx| input.set_disabled(false, cx));
        }
        self.status =
            "Review editing resumed. Unsaved forms and operation receipts are retained.".into();
        self.refresh(cx);
        cx.notify();
        true
    }
    pub fn observation(&self, cx: &App) -> serde_json::Value {
        let eligibility = self.state.eligibility();
        let preview_viewing = self.preview_visible
            && self.preview_verified
            && self.preview_current()
            && self
                .preview
                .as_ref()
                .is_some_and(|viewer| viewer.presented(cx));
        let preview_inspection = preview_viewing
            && !self.state.transport.busy(&self.target())
            && self.service.pending_count() == 0
            && self.hydration.is_none()
            && self.preview_read.is_none()
            && self.preview_deferred.is_none()
            && !self.unavailable(CodeMethod::CodePreviewInspect);
        // Status is a source-read snapshot, never a live process or socket proof.
        let preview_process_state = self.state.evidence_current
            && self
                .state
                .review
                .as_ref()
                .and_then(|review| review.preview_status.as_ref())
                .is_some_and(|status| {
                    !matches!(&status.status, CodePreviewStatusKind::Unavailable)
                });
        serde_json::json!({
            "ownerId":"code-review", "target":self.target(),
            "selection":self.state.transport.selection, "selectionEpoch":self.state.transport.selection_epoch,
            "revision":self.state.transport.revision.0.to_string(),
            "ready":self.service.is_ready(), "closing":self.state.transport.is_closing(),
            "dirty":self.dirty(), "unknown":self.state.transport.has_unknown(),
            "pending":self.state.transport.pending_count(), "facadePending":self.service.pending_count(),
            "content":self.hydration.as_ref().map(|job|serde_json::json!({"requestId":job.original.id,"method":job.original.method.as_str(),"retainedBytes":job.document.retained_bytes()})),
            "summaryLoaded":self.state.summary.is_some(), "evidenceCurrent":self.state.evidence_current,
            "reviewRevision":self.state.review.as_ref().map(|review|review.revision.as_str()),
            "planApproved":eligibility.plan_approved, "packageCheckConfirmed":eligibility.current_check_passed,
            "accepted":eligibility.accepted, "previewRevision":self.state.review.as_ref().and_then(|r|r.preview_revision.as_deref()),
            "previewViewingAvailable":preview_viewing, "previewInspectionAvailable":preview_inspection, "previewReadPending":self.preview_read.is_some(), "previewReadDeferred":self.preview_deferred.is_some(), "previewViewerCreated":self.preview.is_some(), "previewVerified":self.preview_verified, "previewProcessStateAvailable":preview_process_state,
            "fileCount":self.state.files.as_ref().map(|files|inline_list(&files.files).len()),
            "source":self.state.source.as_ref().map(|source|serde_json::json!({"target":source.target,"revision":source.revision,"path":source.path,"beforeHash":source.before_hash,"afterHash":source.after_hash,"checkpointId":source.checkpoint_id,"runId":source.run_id})),
            "receipts":self.state.transport.receipts.iter().rev().take(16).map(|r|serde_json::json!({"id":r.id,"method":r.method.as_str(),"target":r.target,"outcome":format!("{:?}",r.outcome)})).collect::<Vec<_>>()
        })
    }
    fn save_plan(&mut self, cx: &mut Context<Self>) {
        if self.state.editable_plan().is_none() {
            self.status = "Plan content is still loading or its bounded read failed. Refresh controller evidence before saving.".into();
            cx.notify();
            return;
        }
        if let Some(target) = self.target() {
            self.send(
                CodeOperation::CodePlanUpdate(CodePlanUpdateParams {
                    target,
                    expected: self.expected(),
                    plan: self.value("plan", cx),
                    criteria: lines(&self.value("criteria", cx)),
                }),
                None,
                &["plan", "criteria"],
                cx,
            );
        }
    }
    fn simple(&mut self, method: CodeMethod, cx: &mut Context<Self>) {
        let Some(target) = self.target() else {
            return;
        };
        let params = CodePlanApproveParams {
            target,
            expected: self.expected(),
        };
        let operation = match method {
            CodeMethod::CodePlanApprove => CodeOperation::CodePlanApprove(params),
            CodeMethod::CodeValidationRun => CodeOperation::CodeValidationRun(params),
            CodeMethod::CodeCheckCancel => CodeOperation::CodeCheckCancel(params),
            CodeMethod::CodePreviewStop => CodeOperation::CodePreviewStop(params),
            _ => return,
        };
        self.send(operation, None, &[], cx);
    }
    fn script_name(&self, preview: bool, cx: &App) -> String {
        if preview {
            let name = self.value("preview-script", cx);
            if !name.trim().is_empty() {
                return name.trim().to_owned();
            }
        }
        self.value("script", cx).trim().to_owned()
    }
    fn script(&mut self, preview: bool, cx: &mut Context<Self>) {
        if let Some(target) = self.target() {
            let p = CodeCheckRunParams {
                target,
                expected: self.expected(),
                script: self.script_name(preview, cx),
            };
            self.send(
                if preview {
                    CodeOperation::CodePreviewStart(p)
                } else {
                    CodeOperation::CodeCheckRun(p)
                },
                None,
                &[],
                cx,
            );
        }
    }
    fn files(&mut self, run: bool, cx: &mut Context<Self>) {
        if let Some(task_id) = self.target().and_then(|t| t.task_id) {
            let run_id = run.then(|| self.value("run", cx));
            self.send(
                CodeOperation::CodeReviewFile(CodeReviewFileParams {
                    task_id,
                    scope: if run {
                        CodeReviewFileParamsScope::Run
                    } else {
                        CodeReviewFileParamsScope::All
                    },
                    run_id,
                }),
                None,
                &[],
                cx,
            );
        }
    }
    fn pick(&mut self, binding: ReviewBinding, page: bool, cx: &mut Context<Self>) {
        if page {
            if let Ok(operation) = self.state.file_page_operation_for(&binding, None) {
                self.send(operation, Some(binding), &[], cx);
            }
        } else if let (Some(task_id), Some(path)) =
            (binding.target.task_id.clone(), binding.path.clone())
        {
            self.send(
                CodeOperation::CodeReviewDiff(CodeReviewDiffParams {
                    task_id,
                    path,
                    revision: binding.revision.clone(),
                    before_hash: binding.before_hash.clone(),
                    after_hash: binding.after_hash.clone(),
                    checkpoint_id: binding.checkpoint_id.clone(),
                }),
                Some(binding),
                &[],
                cx,
            );
        }
    }
    fn page(&mut self, cursor: Option<String>, cx: &mut Context<Self>) {
        if let Ok(operation) = self.state.file_page_operation(cursor) {
            self.send(operation, self.state.source.clone(), &[], cx);
        }
    }
    fn compare(&mut self, id: String, cx: &mut Context<Self>) {
        let (Some(target), Some(review)) = (self.target(), &self.state.review) else {
            return;
        };
        let Some(task_id) = target.task_id.clone() else {
            return;
        };
        let binding = ReviewBinding {
            target,
            revision: review.revision.clone(),
            path: None,
            before_hash: None,
            after_hash: None,
            checkpoint_id: Some(id.clone()),
            run_id: None,
        };
        self.send(
            CodeOperation::CodeReviewCheckpoint(CodeReviewCheckpointParams { task_id, id }),
            Some(binding),
            &[],
            cx,
        );
    }
    fn restore(&mut self, cx: &mut Context<Self>) {
        match self
            .state
            .restore_operation(self.selected_restore.iter().cloned().collect())
        {
            Ok(operation) => self.send(operation, self.state.source.clone(), &[], cx),
            Err(_) => {
                self.status =
                    "Select captured text paths from the current checkpoint comparison.".into();
                cx.notify();
            }
        }
    }
    fn run_review(&mut self, cx: &mut Context<Self>) {
        if let Some(task_id) = self.target().and_then(|t| t.task_id) {
            self.send(
                CodeOperation::CodeReviewRun(CodeReviewRunParams {
                    task_id,
                    run_id: self.value("run", cx),
                }),
                None,
                &[],
                cx,
            );
        }
    }
    fn mark(&mut self, reviewed: bool, cx: &mut Context<Self>) {
        let Some(b) = self.state.source.clone() else {
            return;
        };
        if let (Some(task_id), Some(run_id), Some(path)) =
            (b.target.task_id.clone(), b.run_id.clone(), b.path.clone())
        {
            self.send(
                CodeOperation::CodeReviewMark(CodeReviewMarkParams {
                    target: b.target.clone(),
                    expected: self.expected(),
                    task_id,
                    run_id,
                    revision: b.revision.clone(),
                    path,
                    reviewed,
                }),
                Some(b),
                &[],
                cx,
            );
        }
    }
    fn feedback(&mut self, side: CodeReviewFeedbackParamsSide, cx: &mut Context<Self>) {
        let Some(b) = self.state.source.clone() else {
            return;
        };
        if let (Some(task_id), Some(run_id), Some(path)) =
            (b.target.task_id.clone(), b.run_id.clone(), b.path.clone())
        {
            let (Some(start), Some(end)) = (
                positive(&self.value("start", cx)),
                positive(&self.value("end", cx)),
            ) else {
                self.status = "Choose positive captured line numbers.".into();
                cx.notify();
                return;
            };
            self.send(
                CodeOperation::CodeReviewFeedback(CodeReviewFeedbackParams {
                    task_id,
                    run_id,
                    revision: b.revision.clone(),
                    path,
                    side,
                    start,
                    end,
                    note: self.value("note", cx),
                }),
                Some(b),
                &[],
                cx,
            );
        }
    }
    fn output(&mut self, id: Option<String>, offset: Option<u64>, cx: &mut Context<Self>) {
        if let Some(task_id) = self.target().and_then(|t| t.task_id) {
            let query = self.value("search", cx);
            self.send(
                CodeOperation::CodeOutputRead(CodeOutputReadParams {
                    task_id,
                    id,
                    offset,
                    query: (!query.is_empty()).then_some(query),
                }),
                None,
                &[],
                cx,
            );
        }
    }
    fn actions(&mut self, cx: &mut Context<Self>) {
        if let Some(target) = self.target() {
            if let Some(task_id) = target.task_id {
                self.send(
                    CodeOperation::CodeActionsRead(CodeActionsReadParams {
                        project_id: target.project_id,
                        task_id,
                    }),
                    None,
                    &[],
                    cx,
                );
            }
        }
    }
    fn run_action(&mut self, id: String, cx: &mut Context<Self>) {
        if let (Some(target), Some(actions)) = (self.target(), &self.state.actions) {
            let params = CodeActionsRunParams {
                target: target.clone(),
                expected: self.expected(),
                project_id: actions.project_id.clone(),
                task_id: actions.task_id.clone(),
                revision: actions.revision.clone(),
                action_id: id,
            };
            self.send(CodeOperation::CodeActionsRun(params), None, &[], cx);
        }
    }
    fn validation(&mut self, cx: &mut Context<Self>) {
        if self.state.validation_scripts().is_none() {
            self.status =
                "The selected validation profile is not loaded inline. Nothing was submitted."
                    .into();
            cx.notify();
            return;
        }
        if let Some(target) = self.target() {
            let p = CodeValidationSaveParams {
                project_id: target.project_id.clone(),
                target,
                expected: self.expected(),
                scripts: lines(&self.value("validation", cx)),
            };
            self.send(
                CodeOperation::CodeValidationSave(p),
                None,
                &["validation"],
                cx,
            );
        }
    }
    fn navigate(&mut self, operation: CodeSourceNavigateParamsOperation, cx: &mut Context<Self>) {
        if let Some(b) = self.state.source.clone() {
            if let Some(path) = b.path.clone() {
                let (Some(line), Some(column)) = (
                    positive(&self.value("line", cx)),
                    positive(&self.value("column", cx)),
                ) else {
                    return;
                };
                self.send(
                    CodeOperation::CodeSourceNavigate(CodeSourceNavigateParams {
                        project_id: b.target.project_id.clone(),
                        operation,
                        path,
                        line,
                        column,
                    }),
                    Some(b),
                    &[],
                    cx,
                );
            }
        }
    }
    fn accept(&mut self, cx: &mut Context<Self>) {
        if let (Some(target), Some(review)) = (self.target(), &self.state.review) {
            self.send(
                CodeOperation::CodeReviewAccept(CodeReviewAcceptParams {
                    target,
                    expected: self.expected(),
                    revision: review.revision.clone(),
                }),
                None,
                &[],
                cx,
            );
        }
    }
    fn discard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.state.transport.is_closing() {
            return;
        }
        for b in self.buffers.values_mut() {
            b.text = b.persisted.clone();
        }
        self.sync_inputs(window, cx);
        cx.notify();
    }
}
fn lines(value: &str) -> Vec<String> {
    value
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}
fn positive(value: &str) -> Option<u64> {
    if value.trim().is_empty() {
        Some(1)
    } else {
        value.trim().parse().ok().filter(|n| *n > 0)
    }
}
pub fn native_surface(
    host: &HostHandle,
    generation: &str,
    window: &mut Window,
    cx: &mut App,
) -> Result<NativeSurface, &'static str> {
    let view = cx.new(|cx| CodeReviewView::new(host.clone(), generation.into(), window, cx));
    let closer = view.clone();
    Ok(NativeSurface {
        view: view.into(),
        owner_id: "code-review".into(),
        close: Rc::new(move |request, window, cx| {
            closer.update(cx, |view, cx| view.close(request, window, cx))
        }),
    })
}
pub fn native_surface_with_hooks(
    host: &HostHandle,
    generation: &str,
    lifecycle: &LifecycleBindings,
    window: &mut Window,
    cx: &mut App,
) -> Result<NativeSurface, &'static str> {
    native_surface_with_profile(host, generation, lifecycle, None, window, cx)
}

pub fn native_surface_with_profile(
    host: &HostHandle,
    generation: &str,
    lifecycle: &LifecycleBindings,
    profile: Option<std::sync::Arc<musebench_platform::profile::PilotProfile>>,
    window: &mut Window,
    cx: &mut App,
) -> Result<NativeSurface, &'static str> {
    let surface = native_surface(host, generation, window, cx)?;
    let view = surface
        .view
        .clone()
        .downcast::<CodeReviewView>()
        .map_err(|_| "Native review view identity mismatch")?;
    view.update(cx, |view, _| view.preview_profile = profile);
    let snapshot = view.clone();
    let visibility = view.clone();
    lifecycle.borrow_mut().insert(
        surface.owner_id.clone(),
        SurfaceHooks {
            visibility: Some(Rc::new(move |visible, _, cx| {
                visibility.update(cx, |view, cx| view.preview_visibility(visible, cx))
            })),
            resume_close: Some(Rc::new(move |request, window, cx| {
                view.update(cx, |view, cx| view.resume_close(request, window, cx))
            })),
            snapshot: Some(Rc::new(move |cx| snapshot.read(cx).observation(cx))),
        },
    );
    Ok(surface)
}
impl CodeReviewView {
    // Separate builder temporaries at real call boundaries: the unoptimized
    // all-in-one frame exceeded the Windows GUI thread's 1 MiB stack reserve.
    #[inline(never)]
    fn render_plan(
        &mut self,
        selected: bool,
        closing: bool,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let eligible = self.state.eligibility();
        let content=div().flex().flex_col().flex_shrink_0().gap_3().p_4()
            .child(div().text_xl().child("Code review"))
            .child("Plan, compare captured source, validate and review the selected chat.")
            .child(self.status.clone())
            .child(Button::new("code.review.refresh").label("Refresh controller evidence").disabled(closing||!self.service.is_ready()).on_click(cx.listener(|this,_,_,cx|this.refresh_controller(cx))))
            .child(format!("Controller evidence · plan approved: {} · current check passed: {} · preview inspected: {} · accepted: {}",eligible.plan_approved,eligible.current_check_passed,eligible.preview_inspected,eligible.accepted))
            .child(Textarea::new(&self.inputs["plan"]).aria_label("Review plan").disabled(closing||!selected||self.state.editable_plan().is_none()))
            .child(Textarea::new(&self.inputs["criteria"]).aria_label("Review criteria, one per line").disabled(closing||!selected||self.state.editable_plan().is_none()))
            .child(Button::new("code.plan.update").label("Save plan and criteria").disabled(busy||!selected||self.state.editable_plan().is_none()||self.unavailable(CodeMethod::CodePlanUpdate)).on_click(cx.listener(|this,_,_,cx|this.save_plan(cx))))
            .child(Button::new("code.plan.approve").label("Approve saved plan").disabled(busy||!selected||self.unavailable(CodeMethod::CodePlanApprove)).on_click(cx.listener(|this,_,_,cx|this.simple(CodeMethod::CodePlanApprove,cx))))
            .child(Button::new("code.review.discard").label("Discard unsaved local forms").disabled(closing||!self.dirty()).on_click(cx.listener(|this,_,window,cx|this.discard(window,cx))))
            .child(div().text_lg().child("Changes and captured files"))
            .child(Button::new("code.review.file.all").label("List all workspace files").disabled(!selected||self.unavailable(CodeMethod::CodeReviewFile)).on_click(cx.listener(|this,_,_,cx|this.files(false,cx))))
            .child(Textarea::new(&self.inputs["run"]).aria_label("Captured run identifier").disabled(closing))
            .child(Button::new("code.review.run").label("Inspect captured run").disabled(!selected||self.unavailable(CodeMethod::CodeReviewRun)).on_click(cx.listener(|this,_,_,cx|this.run_review(cx))))
            .child(Button::new("code.review.file.run").label("List captured run files").disabled(!selected||self.unavailable(CodeMethod::CodeReviewFile)).on_click(cx.listener(|this,_,_,cx|this.files(true,cx))));
        content
    }
    #[inline(never)]
    fn render_changes(&mut self, mut content: Div, cx: &mut Context<Self>) -> Div {
        if let (Some(target), Some(review)) = (self.target(), &self.state.review) {
            content = content.child(format!("Source revision: {}", review.revision));
            for (index, file) in inline_list(&review.changes).iter().enumerate() {
                let binding = ReviewBinding {
                    target: target.clone(),
                    revision: review.revision.clone(),
                    path: Some(file.path.clone()),
                    before_hash: file.before_hash.clone(),
                    after_hash: file.after_hash.clone(),
                    checkpoint_id: None,
                    run_id: None,
                };
                content =
                    content.child(
                        Button::new(SharedString::from(format!("code.review.change.{index}")))
                            .label(format!(
                                "Compare {} · +{} −{}{}",
                                file.path,
                                file.additions.unwrap_or(0),
                                file.deletions.unwrap_or(0),
                                if file.binary == Some(true) {
                                    " · binary"
                                } else {
                                    ""
                                }
                            ))
                            .disabled(
                                file.binary == Some(true)
                                    || file.omitted == Some(true)
                                    || self.unavailable(CodeMethod::CodeReviewDiff),
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.pick(binding.clone(), false, cx)
                            })),
                    );
            }
        }
        if let (Some(target), Some(files)) = (self.target(), &self.state.files) {
            content = content.child(format!(
                "File review · {} · {}",
                files.status,
                files.reason.as_deref().unwrap_or("")
            ));
            for (index, file) in inline_list(&files.files).iter().enumerate() {
                let binding = ReviewBinding {
                    target: target.clone(),
                    revision: files.revision.clone(),
                    path: Some(file.path.clone()),
                    before_hash: file.before_hash.clone(),
                    after_hash: file.after_hash.clone(),
                    checkpoint_id: None,
                    run_id: files.run_id.clone(),
                };
                content = content.child(
                    Button::new(SharedString::from(format!("code.review.file.{index}")))
                        .label(format!(
                            "{} · {}{}",
                            file.path,
                            file.status,
                            file.reason
                                .as_ref()
                                .map(|r| format!(" · {r}"))
                                .unwrap_or_default()
                        ))
                        .disabled(
                            !file.available
                                || file.binary == Some(true)
                                || self.unavailable(CodeMethod::CodeReviewFilePage),
                        )
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.pick(binding.clone(), true, cx)),
                        ),
                );
            }
        }
        if let (Some(target), Some(run)) = (self.target(), &self.state.run) {
            content = content.child(format!(
                "Captured run {} · {} · {}",
                run.run_id,
                run.status,
                run.reason.as_deref().unwrap_or("")
            ));
            if let Some(revision) = &run.revision {
                for (index, file) in inline_list(&run.files).iter().enumerate() {
                    let binding = ReviewBinding {
                        target: target.clone(),
                        revision: revision.clone(),
                        path: Some(file.path.clone()),
                        before_hash: file.before_hash.clone(),
                        after_hash: file.after_hash.clone(),
                        checkpoint_id: None,
                        run_id: Some(run.run_id.clone()),
                    };
                    content = content.child(
                        Button::new(SharedString::from(format!("code.review.run.file.{index}")))
                            .label(format!(
                                "{} · reviewed: {} · stale: {}",
                                file.path,
                                file.reviewed.unwrap_or(false),
                                file.stale.unwrap_or(false)
                            ))
                            .disabled(
                                file.binary == Some(true)
                                    || file.omitted == Some(true)
                                    || self.unavailable(CodeMethod::CodeReviewFilePage),
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.pick(binding.clone(), true, cx)
                            })),
                    );
                }
            }
        }
        content
    }
    #[inline(never)]
    fn render_source(&mut self, mut content: Div, cx: &mut Context<Self>) -> Div {
        if let Some(source) = &self.state.source {
            content = content.child(format!(
                "Selected {} · revision {} · before {} · after {} · checkpoint {}",
                source.path.as_deref().unwrap_or("comparison"),
                source.revision,
                source.before_hash.as_deref().unwrap_or("absent"),
                source.after_hash.as_deref().unwrap_or("absent"),
                source.checkpoint_id.as_deref().unwrap_or("none")
            ));
        }
        if let Some(diff) = &self.state.diff {
            content = content
                .child(format!("{} · before", diff.path))
                .child(diff.before.as_ref().map(text).unwrap_or_default())
                .child("After")
                .child(diff.after.as_ref().map(text).unwrap_or_default());
        }
        if let Some(page) = &self.state.page {
            content = content.child(format!(
                "Paged source · {} · {}{}",
                page.status,
                page.reason.as_deref().unwrap_or(""),
                if page.approximate == Some(true) {
                    " · approximate comparison"
                } else {
                    ""
                }
            ));
            for line in inline_list(&page.rows) {
                content = content.child(format!(
                    "{} {}:{} {}{}",
                    line.kind,
                    line.old_line.map(|n| n.to_string()).unwrap_or_default(),
                    line.new_line.map(|n| n.to_string()).unwrap_or_default(),
                    text(&line.text),
                    if line.no_newline == Some(true) {
                        " [no final newline]"
                    } else {
                        ""
                    }
                ));
            }
            if let Some(cursor) = page.next_cursor.clone() {
                content = content.child(
                    Button::new("code.review.filePage.next")
                        .label("Next captured file page")
                        .disabled(self.unavailable(CodeMethod::CodeReviewFilePage))
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.page(Some(cursor.clone()), cx)),
                        ),
                );
            }
        }
        content
    }
    #[inline(never)]
    fn render_feedback(
        &mut self,
        mut content: Div,
        closing: bool,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let run_source = self
            .state
            .source
            .as_ref()
            .is_some_and(|b| b.run_id.is_some() && b.path.is_some());
        content = content
            .child(
                Button::new("code.review.mark")
                    .label("Mark captured file reviewed")
                    .disabled(busy || !run_source || self.unavailable(CodeMethod::CodeReviewMark))
                    .on_click(cx.listener(|this, _, _, cx| this.mark(true, cx))),
            )
            .child(
                Button::new("code.review.unmark")
                    .label("Clear review marker")
                    .disabled(busy || !run_source || self.unavailable(CodeMethod::CodeReviewMark))
                    .on_click(cx.listener(|this, _, _, cx| this.mark(false, cx))),
            )
            .child(
                Textarea::new(&self.inputs["start"])
                    .aria_label("Captured feedback start line")
                    .disabled(closing),
            )
            .child(
                Textarea::new(&self.inputs["end"])
                    .aria_label("Captured feedback end line")
                    .disabled(closing),
            )
            .child(
                Textarea::new(&self.inputs["note"])
                    .aria_label("Captured source feedback")
                    .disabled(closing),
            )
            .child(
                Button::new("code.review.feedback.before")
                    .label("Prepare feedback on before lines")
                    .disabled(!run_source || self.unavailable(CodeMethod::CodeReviewFeedback))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.feedback(CodeReviewFeedbackParamsSide::Before, cx)
                    })),
            )
            .child(
                Button::new("code.review.feedback.after")
                    .label("Prepare feedback on after lines")
                    .disabled(!run_source || self.unavailable(CodeMethod::CodeReviewFeedback))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.feedback(CodeReviewFeedbackParamsSide::After, cx)
                    })),
            );
        if let Some(feedback) = &self.state.feedback {
            content = content
                .child("Prepared feedback (not sent)")
                .child(text(&feedback.text));
        }
        content
    }
    #[inline(never)]
    fn render_checkpoints(
        &mut self,
        mut content: Div,
        closing: bool,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        content = content.child(div().text_lg().child("Checkpoints"));
        if let Some(review) = &self.state.review {
            for (index, checkpoint) in inline_list(&review.checkpoints).iter().enumerate() {
                let id = checkpoint.id.clone();
                content = content.child(
                    Button::new(SharedString::from(format!(
                        "code.review.checkpoint.{index}"
                    )))
                    .label(format!(
                        "Compare {} · {}",
                        checkpoint.title, checkpoint.revision
                    ))
                    .disabled(self.unavailable(CodeMethod::CodeReviewCheckpoint))
                    .on_click(cx.listener(move |this, _, _, cx| this.compare(id.clone(), cx))),
                );
            }
        }
        if let Some(checkpoint) = &self.state.checkpoint {
            let allowed = self.state.restorable_paths();
            for (index, file) in inline_list(&checkpoint.files).iter().enumerate() {
                let path = file.path.clone();
                let picked = self.selected_restore.contains(&path);
                content = content.child(
                    Button::new(SharedString::from(format!(
                        "code.review.restore.path.{index}"
                    )))
                    .label(format!(
                        "{} {}{}",
                        if picked { "☑" } else { "☐" },
                        path,
                        if !allowed.contains(&path) {
                            " · restore unavailable"
                        } else {
                            ""
                        }
                    ))
                    .disabled(closing || !allowed.contains(&path))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.selected_restore.remove(&path) {
                            this.selected_restore.insert(path.clone());
                        }
                        cx.notify();
                    })),
                );
                if let (Some(target), Some(source)) = (self.target(), &self.state.source) {
                    let binding = ReviewBinding {
                        target,
                        revision: checkpoint.revision.clone(),
                        path: Some(file.path.clone()),
                        before_hash: file.before_hash.clone(),
                        after_hash: file.after_hash.clone(),
                        checkpoint_id: source.checkpoint_id.clone(),
                        run_id: None,
                    };
                    content =
                        content.child(
                            Button::new(SharedString::from(format!(
                                "code.review.checkpoint.diff.{index}"
                            )))
                            .label(format!("Compare {}", file.path))
                            .disabled(
                                file.binary == Some(true)
                                    || file.omitted == Some(true)
                                    || self.unavailable(CodeMethod::CodeReviewDiff),
                            )
                            .on_click(cx.listener(
                                move |this, _, _, cx| this.pick(binding.clone(), false, cx),
                            )),
                        );
                }
            }
            for operation in inline_list(&checkpoint.operations) {
                content = content.child(format!(
                    "Restore receipt {} · {} · {}/{}",
                    operation.id, operation.status, operation.completed, operation.total
                ));
            }
        }
        content = content.child(
            Button::new("code.checkpoint.restore")
                .label("Restore selected captured text paths")
                .disabled(
                    busy || self.selected_restore.is_empty()
                        || self.unavailable(CodeMethod::CodeCheckpointRestore),
                )
                .on_click(cx.listener(|this, _, _, cx| this.restore(cx))),
        );
        content
    }
    #[inline(never)]
    fn render_checks(
        &mut self,
        mut content: Div,
        selected: bool,
        closing: bool,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        content = content
            .child(div().text_lg().child("Checks and validation"))
            .child(
                Textarea::new(&self.inputs["script"])
                    .aria_label("Package script for check or preview")
                    .disabled(closing),
            )
            .child(
                Button::new("code.check.run")
                    .label("Run package check")
                    .disabled(busy || !selected || self.unavailable(CodeMethod::CodeCheckRun))
                    .on_click(cx.listener(|this, _, _, cx| this.script(false, cx))),
            )
            .child(
                Button::new("code.check.cancel")
                    .label("Cancel owned check")
                    .disabled(!selected || self.unavailable(CodeMethod::CodeCheckCancel))
                    .on_click(
                        cx.listener(|this, _, _, cx| this.simple(CodeMethod::CodeCheckCancel, cx)),
                    ),
            )
            .child(
                Textarea::new(&self.inputs["validation"])
                    .aria_label("Validation package scripts, one per line")
                    .disabled(closing || self.state.validation_scripts().is_none()),
            )
            .child(
                Button::new("code.validation.save")
                    .label("Save validation profile")
                    .disabled(
                        busy || !selected
                            || self.state.validation_scripts().is_none()
                            || self.unavailable(CodeMethod::CodeValidationSave),
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.validation(cx))),
            )
            .child(
                Button::new("code.validation.run")
                    .label("Run validation profile")
                    .disabled(busy || !selected || self.unavailable(CodeMethod::CodeValidationRun))
                    .on_click(
                        cx.listener(|this, _, _, cx| {
                            this.simple(CodeMethod::CodeValidationRun, cx)
                        }),
                    ),
            );
        if let Some(review) = &self.state.review {
            for check in review
                .check
                .iter()
                .chain(inline_list(&review.checks).iter())
            {
                content = content
                    .child(format!(
                        "Check {} · {} · revision {} · exit {}",
                        check.id,
                        check.status,
                        check.revision,
                        check
                            .exit_code
                            .map(|n| n.to_string())
                            .unwrap_or("unknown".into())
                    ))
                    .child(check.log.as_ref().map(text).unwrap_or_default());
            }
        }
        content
    }
    #[inline(never)]
    fn render_output(
        &mut self,
        mut content: Div,
        selected: bool,
        closing: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        content = content
            .child(div().text_lg().child("Captured output"))
            .child(
                Textarea::new(&self.inputs["search"])
                    .aria_label("Search captured check output")
                    .disabled(closing),
            )
            .child(
                Button::new("code.output.read")
                    .label("Load captured output")
                    .disabled(!selected || self.unavailable(CodeMethod::CodeOutputRead))
                    .on_click(cx.listener(|this, _, _, cx| this.output(None, None, cx))),
            );
        if let Some(output) = &self.state.output {
            for (index, item) in inline_list(&output.items).iter().enumerate() {
                let id = item.id.clone();
                content = content.child(
                    Button::new(SharedString::from(format!("code.output.select.{index}")))
                        .label(format!(
                            "{} · {}{}",
                            item.label,
                            item.status,
                            if item.capture_truncated || item.source_truncated {
                                " · partial capture"
                            } else {
                                ""
                            }
                        ))
                        .disabled(self.unavailable(CodeMethod::CodeOutputRead))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.output(Some(id.clone()), None, cx)
                        })),
                );
            }
            if let Some(selection) = &output.selected {
                content = content
                    .child(format!(
                        "{} · {} · offset {} · received {}{}",
                        selection.label,
                        selection.status,
                        selection.offset,
                        selection.received,
                        if selection.capture_truncated || selection.source_truncated {
                            " · partial capture"
                        } else {
                            ""
                        }
                    ))
                    .child(text(&selection.text));
                if let CodeData::Inline(body) = &selection.text {
                    let offset = selection.offset + body.encode_utf16().count() as u64;
                    if offset < selection.length {
                        let id = selection.id.clone();
                        content = content.child(
                            Button::new("code.output.next")
                                .label("Next output page")
                                .disabled(self.unavailable(CodeMethod::CodeOutputRead))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.output(Some(id.clone()), Some(offset), cx)
                                })),
                        );
                    }
                }
            }
        }
        content
    }
    #[inline(never)]
    fn render_actions(
        &mut self,
        mut content: Div,
        selected: bool,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        content = content
            .child(div().text_lg().child("Reviewed project actions"))
            .child(
                Button::new("code.actions.read")
                    .label("Read portable project action definitions")
                    .disabled(!selected || self.unavailable(CodeMethod::CodeActionsRead))
                    .on_click(cx.listener(|this, _, _, cx| this.actions(cx))),
            );
        if let Some(actions) = &self.state.actions {
            content = content.child(format!(
                "Definition revision {} · {}",
                actions.revision, actions.platform
            ));
            for (index, action) in inline_list(&actions.actions).iter().enumerate() {
                let id = action.id.clone();
                content = content
                    .child(format!(
                        "{} · cwd {} · timeout {}s · {}",
                        action.name,
                        action.cwd,
                        action.timeout_seconds,
                        action.command.as_ref().map(text).unwrap_or_default()
                    ))
                    .child(
                        Button::new(SharedString::from(format!("code.actions.run.{index}")))
                            .label(format!("Run reviewed {}", action.name))
                            .disabled(
                                busy || !action.supported
                                    || self.unavailable(CodeMethod::CodeActionsRun),
                            )
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.run_action(id.clone(), cx)),
                            ),
                    );
            }
        }
        content
    }
    #[inline(never)]
    fn render_semantics(&mut self, mut content: Div, closing: bool, cx: &mut Context<Self>) -> Div {
        content = content
            .child(div().text_lg().child("Source navigation"))
            .child(
                Textarea::new(&self.inputs["line"])
                    .aria_label("Semantic source line")
                    .disabled(closing),
            )
            .child(
                Textarea::new(&self.inputs["column"])
                    .aria_label("Semantic source column")
                    .disabled(closing),
            );
        for (id, label, operation) in [
            (
                "definition",
                "Definition",
                CodeSourceNavigateParamsOperation::Definition,
            ),
            (
                "references",
                "References",
                CodeSourceNavigateParamsOperation::References,
            ),
            (
                "implementation",
                "Implementation",
                CodeSourceNavigateParamsOperation::Implementation,
            ),
            ("hover", "Hover", CodeSourceNavigateParamsOperation::Hover),
        ] {
            content = content.child(
                Button::new(SharedString::from(format!("code.source.{id}")))
                    .label(label)
                    .disabled(
                        self.state.source.as_ref().is_none_or(|s| s.path.is_none())
                            || self.unavailable(CodeMethod::CodeSourceNavigate),
                    )
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.navigate(operation.clone(), cx)),
                    ),
            );
        }
        if let Some(semantic) = &self.state.semantic {
            content = content.child(format!(
                "{} · {} · {}{}",
                semantic.engine,
                semantic.status.as_deref().unwrap_or(""),
                semantic.reason.as_deref().unwrap_or(""),
                if semantic.truncated {
                    " · partial results"
                } else {
                    ""
                }
            ));
            for item in inline_list(&semantic.items) {
                content = content.child(format!("{}:{}:{}", item.path, item.line, item.column));
            }
            if let Some(hover) = &semantic.hover {
                content = content
                    .child(text(&hover.display))
                    .child(text(&hover.documentation));
            }
        }
        content
    }
    #[inline(never)]
    fn render_preview(
        &mut self,
        selected: bool,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        // This is the last current controller read, not a live process monitor.
        let preview_status = self
            .state
            .review
            .as_ref()
            .filter(|_| self.state.evidence_current)
            .and_then(|review| review.preview_status.as_ref())
            .map(|status| match &status.status {
                musebench_core::code_protocol::CodePreviewStatusKind::Stopped => "Stopped",
                musebench_core::code_protocol::CodePreviewStatusKind::Starting => "Starting",
                musebench_core::code_protocol::CodePreviewStatusKind::Running => "Running",
                musebench_core::code_protocol::CodePreviewStatusKind::Failed => "Failed",
                musebench_core::code_protocol::CodePreviewStatusKind::Unavailable => "Unavailable",
            })
            .unwrap_or("Unavailable");
        let mut content=div().id("code.preview.group").role(Role::Group).aria_label("Local preview").flex().flex_col().flex_shrink_0().gap_3().px_4().pb_4()
            .child(div().text_lg().child("Local preview"))
            .child(format!("Preview status at last controller read: {preview_status}"))
            .child(Textarea::new(&self.inputs["preview-script"]).aria_label("Package script for local preview").disabled(!selected || self.state.transport.is_closing()))
            .child(Button::new("code.preview.start").label("Launch controller preview script").disabled(busy||!selected||self.script_name(true,cx).is_empty()||self.unavailable(CodeMethod::CodePreviewStart)).on_click(cx.listener(|this,_,_,cx|this.script(true,cx))))
            .child(Button::new("code.preview.stop").label("Stop owned preview").disabled(!selected||self.unavailable(CodeMethod::CodePreviewStop)).on_click(cx.listener(|this,_,_,cx|{ if let Some(viewer)=this.preview.as_mut() { viewer.revoke(); } this.preview_retry=None; this.preview_retry_allowed=false; this.preview_verified=false; this.simple(CodeMethod::CodePreviewStop,cx) })))
            .child("The preview runs locally. Marking it inspected is your explicit review, not an automated inspection.")
            .child(Button::new("code.preview.open").label("Open local preview").disabled(busy||!selected||self.preview.is_some()||self.preview_read.is_some()||self.preview_deferred.is_some()||self.preview_retry.is_some()||self.preview_profile.is_none()).on_click(cx.listener(|this,_,_,cx|this.preview_request_read(PreviewRead::Open,cx))));
        if let Some(view) = self.preview.as_ref().and_then(|viewer| viewer.entity()) {
            content = content.child(div().id("code.preview.frame").role(Role::Group).aria_label("Local preview content").h(px(360.)).flex_shrink_0().child(view));
        }
        content=content
            .child(Button::new("code.preview.inspect").label("Mark preview inspected").disabled(busy||!selected||!self.preview_verified||!self.preview_visible||!self.preview_current()||!self.preview.as_ref().is_some_and(|viewer|viewer.presented(cx))||self.unavailable(CodeMethod::CodePreviewInspect)).on_click(cx.listener(|this,_,_,cx|this.preview_request_read(PreviewRead::Mark,cx))))
            .child(Button::new("code.review.accept").label("Request controller acceptance for this revision").disabled(busy||!selected||!self.state.evidence_current||self.unavailable(CodeMethod::CodeReviewAccept)).on_click(cx.listener(|this,_,_,cx|this.accept(cx))));
        for receipt in self.state.transport.receipts.iter().rev().take(16) {
            content = content.child(format!(
                "Operation receipt {} · {} · {:?}",
                receipt.id,
                receipt.method.as_str(),
                receipt.outcome
            ));
        }
        content
    }
}
impl Render for CodeReviewView {
    #[inline(never)]
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let selected = self.target().is_some_and(|t| t.task_id.is_some());
        let closing = self.state.transport.is_closing();
        let busy = self.state.transport.busy(&self.target());
        let content = self.render_plan(selected, closing, busy, cx);
        let content = self.render_changes(content, cx);
        let content = self.render_source(content, cx);
        let content = self.render_feedback(content, closing, busy, cx);
        let content = self.render_checkpoints(content, closing, busy, cx);
        let content = self.render_checks(content, selected, closing, busy, cx);
        let content = self.render_output(content, selected, closing, cx);
        let content = self.render_actions(content, selected, busy, cx);
        let content = self.render_semantics(content, closing, cx);
        let preview = self.render_preview(selected, busy, cx);
        div()
            .id("code-review-scroll")
            .size_full()
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .track_scroll(&self.review_scroll)
            .child(content)
            .child(preview)
            .into_any_element()
    }
}
#[cfg(test)]
mod native_review_tests {
    use super::*;
    #[test]
    fn review_acknowledgments_coalesce_deliveries_and_never_replay_an_attempt() {
        let mut a = ReviewAcknowledgments::default();
        a.queue(Revision(3)); a.queue(Revision(5)); a.queue(Revision(4));
        assert_eq!(a.desired, Some(Revision(5)));
        a.admitted("ack".into(), Revision(5));
        a.queue(Revision(5)); assert_eq!(a.desired, None);
        a.queue(Revision(6)); assert_eq!(a.desired, Some(Revision(6)));
        assert_eq!(a.pending.as_ref().map(|x| x.1), Some(Revision(5)));
    }
    #[test]
    fn retry_requires_original_preview_binding() {
        let original=PreviewBinding {target:Target{project_id:"p".into(),task_id:Some("t".into())},selection_epoch:4,revision:"r".into(),lease_id:"a".into(),url:"http://127.0.0.1:1234/".into()};
        assert!(original.matches(&original.clone()));
        let mut changed=original.clone();changed.lease_id="b".into();assert!(!original.matches(&changed));
        changed=original.clone();changed.selection_epoch+=1;assert!(!original.matches(&changed));
        changed=original.clone();changed.revision="new".into();assert!(!original.matches(&changed));
        changed=original.clone();changed.url="http://127.0.0.1:1235/".into();assert!(!original.matches(&changed));
        changed=original.clone();changed.target.task_id=Some("other".into());assert!(!original.matches(&changed));
    }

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
    fn host() -> (
        PathBuf,
        Arc<musebench_platform::profile::PilotProfile>,
        HostOwner,
    ) {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "muse-native-source-review-{}-{}-{}",
            std::process::id(),
            app_control::now_ms(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("profiles/run")).unwrap();
        std::fs::create_dir(root.join("project")).unwrap();
        std::fs::write(root.join(".musebench-rust-pilot-fixture.json"),r#"{"schemaVersion":1,"purpose":"MuseBench disposable Rust migration fixture","seed":20261105}"#).unwrap();
        let profile = Arc::new(
            musebench_platform::profile::PilotProfile::open(&root, &root.join("profiles/run"))
                .unwrap(),
        );
        let (control, _) = app_control::channel("native-review".into());
        let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../..")
            .canonicalize()
            .unwrap();
        let owner = HostOwner::launch(
            profile.clone(),
            HostConfig {
                directory: repo.clone(),
                node: repo.join("artifacts/rust-migration/runtime-download/node.exe"),
                generation: "native-review".into(),
            },
            control,
        )
        .unwrap();
        let until = Instant::now() + Duration::from_secs(20);
        while !owner.handle.is_ready() {
            assert!(Instant::now() < until);
            std::thread::sleep(Duration::from_millis(5));
        }
        (root, profile, owner)
    }
    fn roundtrip(
        service: &mut CodeServiceHandle,
        state: &mut CodeViewState,
        operation: CodeOperation,
    ) {
        let method = operation.method();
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
        let until = Instant::now() + Duration::from_secs(20);
        loop {
            for event in service.poll() {
                if let CodeEvent::Completed { result, .. } = &event {
                    assert!(
                        result.as_ref().is_ok_and(|r| r.error.is_none()),
                        "request failed: {method:?}"
                    );
                }
                state.apply(event).unwrap();
            }
            if service.pending_count() == 0 {
                break;
            }
            assert!(Instant::now() < until);
            std::thread::sleep(Duration::from_millis(5));
        }
        if method.is_mutation() {
            assert_eq!(
                state.receipts.last().unwrap().outcome,
                ReceiptOutcome::Applied
            );
        }
    }
    fn poll(cx: &mut VisualTestContext, panel: &Entity<CodeReviewView>) {
        let until = Instant::now() + Duration::from_secs(20);
        loop {
            cx.update(|window, cx| panel.update(cx, |panel, cx| panel.poll(window, cx)));
            if panel.read_with(cx, |p, _| {
                p.started
                    && p.service.pending_count() == 0
                    && !p.state.refresh_needed
                    && p.state.review.is_some()
            }) {
                break;
            }
            assert!(Instant::now() < until, "review view failed to settle");
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    #[test]
    fn deferred_preview_read_remains_bound_to_selection_epoch_and_owner() {
        let target = Target { project_id: "project".into(), task_id: Some("chat".into()) };
        let pending = DeferredPreviewRead { action: PreviewRead::Open, target: target.clone(), selection_epoch: 3 };
        assert!(pending.matches(&Some(target.clone()), 3));
        assert!(!pending.matches(&Some(target.clone()), 4));
        assert!(!pending.matches(&Some(Target { project_id: target.project_id.clone(), task_id: Some("other".into()) }), 3));
        assert!(!pending.matches(&None, 3));
    }
    #[gpui_kit::test]
    fn fixture_plan_source_and_close_preserve_inflight_edits_and_other_consumer(
        cx: &mut TestAppContext,
    ) {
        cx.update(gpui_kit::init);
        let (fixture, profile, mut owner) = host();
        let mut service = CodeServiceHandle::new(owner.handle.clone(), "native-review".into());
        let mut state = CodeViewState::new("native-review".into());
        roundtrip(
            &mut service,
            &mut state,
            CodeOperation::CodeSnapshot(CodeSnapshotParams {}),
        );
        let initial_selection = state.selection.clone();
        roundtrip(
            &mut service,
            &mut state,
            CodeOperation::CodeProjectCreate(CodeProjectCreateParams {
                target: None,
                expected: CodeProjectCreateParamsExpected {
                    selection: initial_selection,
                },
                name: "Review fixture".into(),
                goals: "Controlled source review".into(),
                context: String::new(),
            }),
        );
        roundtrip(
            &mut service,
            &mut state,
            CodeOperation::CodeSnapshot(CodeSnapshotParams {}),
        );
        let target = state.active.clone();
        let selection = state.selection.clone();
        roundtrip(
            &mut service,
            &mut state,
            CodeOperation::CodeTaskCreate(CodeTaskCreateParams {
                target,
                expected: CodeProjectCreateParamsExpected { selection },
                request: "Native source review".into(),
                mode: CodeTaskCreateParamsMode::Manual,
                run_options: None,
            }),
        );
        let (root, cx) = cx.add_window_view(|window, cx| {
            let panel = cx.new(|cx| {
                CodeReviewView::new(owner.handle.clone(), "native-review".into(), window, cx)
            });
            gpui_kit::component::Root::new(panel, window, cx)
        });
        let panel = root.read_with(cx, |root, _| {
            root.view().clone().downcast::<CodeReviewView>().unwrap()
        });
        poll(cx, &panel);
        // An unrelated in-flight read must not swallow an enabled Open click.
        cx.update(|_, cx| panel.update(cx, |p, cx| {
            p.output(None, None, cx);
            assert!(p.service.pending_count() > 0);
            p.preview_request_read(PreviewRead::Open, cx);
            assert!(p.preview_deferred.is_some());
            assert!(p.status.contains("Waiting"));
        }));
        poll(cx, &panel);
        panel.read_with(cx, |p, _| {
            assert!(p.preview_deferred.is_none());
            assert!(p.preview_read.is_none());
            assert!(p.status.contains("Preview is not available"));
        });
        let saved_plan = "海".repeat(9000);
        cx.update(|_, cx| {
            panel.update(cx, |p, cx| {
                p.output(None, None, cx);
                let pending = p.service.pending_count();
                p.output(None, None, cx);
                assert_eq!(
                    p.service.pending_count(),
                    pending,
                    "a second output selection must not race the first read"
                );
            })
        });
        poll(cx, &panel);
        cx.update(|window, cx| {
            panel.update(cx, |p, cx| {
                p.inputs["plan"].update(cx, |input, cx| {
                    input.set_value(saved_plan.clone(), window, cx)
                });
                p.inputs["criteria"].update(cx, |input, cx| {
                    input.set_value("Compare changed text", window, cx)
                });
                p.save_plan(cx);
                p.inputs["plan"].update(cx, |input, cx| {
                    input.set_value("New unsaved plan while receipt is pending", window, cx)
                });
            })
        });
        poll(cx, &panel);
        panel.read_with(cx, |p, cx| {
            assert_eq!(
                p.value("plan", cx),
                "New unsaved plan while receipt is pending"
            );
            assert_eq!(p.buffers[&p.form_key("plan")].persisted, saved_plan);
            assert!(p.dirty());
            assert_eq!(
                text(p.state.summary.as_ref().unwrap().plan.as_ref().unwrap()),
                saved_plan
            );
            assert!(
                p.unavailable(CodeMethod::CodeCheckRun),
                "this actual host grants no process capability"
            );
        });
        let before_receipts = panel.read_with(cx, |p, _| p.state.transport.receipts.len());
        let dirty_close = cx
            .update(|window, cx| {
                panel.update(cx, |p, cx| {
                    p.close(
                        SurfaceClose::Begin {
                            request_id: "dirty-review-close".into(),
                        },
                        window,
                        cx,
                    )
                })
            })
            .unwrap();
        assert!(
            dirty_close.dirty
                && dirty_close.confirmed
                && !dirty_close.persisted
                && !dirty_close.unknown,
            "settled dirty evidence is confirmed while persistence still blocks close"
        );
        cx.update(|window, cx| {
            panel.update(cx, |p, cx| {
                assert!(!p.resume_close("different-request", window, cx));
                assert!(p.resume_close("dirty-review-close", window, cx));
                assert_eq!(
                    p.state.transport.receipts.len(),
                    before_receipts,
                    "resume cannot discard or replay receipts"
                );
                assert_eq!(
                    p.value("plan", cx),
                    "New unsaved plan while receipt is pending"
                );
            })
        });
        poll(cx, &panel);
        cx.update(|_, cx| panel.update(cx, |p, cx| p.simple(CodeMethod::CodePlanApprove, cx)));
        poll(cx, &panel);
        assert!(panel.read_with(cx, |p, _| p.state.review.as_ref().unwrap().plan_approved));
        std::fs::write(
            fixture.join("project/Review fixture/README.md"),
            "Controlled changed source\n",
        )
        .unwrap();
        for index in 0..105 {
            std::fs::write(
                fixture.join(format!("project/Review fixture/file-{index}.txt")),
                format!("source {index}\n"),
            )
            .unwrap();
        }
        cx.update(|_, cx| {
            panel.update(cx, |p, cx| {
                p.send(
                    CodeOperation::CodeRefresh(CodePlanApproveParams {
                        target: p.target().unwrap(),
                        expected: p.expected(),
                    }),
                    None,
                    &[],
                    cx,
                )
            })
        });
        poll(cx, &panel);
        cx.update(|_, cx| panel.update(cx, |p, cx| p.files(false, cx)));
        poll(cx, &panel);
        assert!(
            panel.read_with(cx, |p, _| inline_list(
                &p.state.files.as_ref().unwrap().files
            )
            .len()
                >= 106),
            "large file lists must hydrate through the existing content reader"
        );
        let binding = panel.read_with(cx, |p, _| {
            let review = p.state.review.as_ref().unwrap();
            let file = inline_list(&review.changes)
                .iter()
                .find(|f| f.path == "README.md")
                .unwrap();
            ReviewBinding {
                target: p.target().unwrap(),
                revision: review.revision.clone(),
                path: Some(file.path.clone()),
                before_hash: file.before_hash.clone(),
                after_hash: file.after_hash.clone(),
                checkpoint_id: None,
                run_id: None,
            }
        });
        cx.update(|_, cx| {
            panel.update(cx, |p, cx| {
                p.pick(binding.clone(), false, cx);
                let pending = p.service.pending_count();
                assert!(pending > 0);
                let mut second = binding.clone();
                second.path = Some("file-0.txt".into());
                p.pick(second, false, cx);
                assert_eq!(p.service.pending_count(), pending);
                assert_eq!(
                    p.state.source.as_ref(),
                    Some(&binding),
                    "a blocked second read cannot replace the admitted source selection"
                );
                p.compare("not-admitted-checkpoint".into(), cx);
                assert_eq!(p.state.source.as_ref(), Some(&binding));
            })
        });
        poll(cx, &panel);
        panel.read_with(cx, |p, _| {
            assert_eq!(
                text(p.state.diff.as_ref().unwrap().after.as_ref().unwrap()),
                "Controlled changed source\n"
            )
        });
        cx.update(|_, cx| {
            panel.update(cx, |p, cx| {
                let selected = p.state.source.clone();
                let mut blocked = selected.clone().unwrap();
                blocked.path = Some("file-0.txt".into());
                p.service.begin_close();
                p.pick(blocked, true, cx);
                p.compare("closed-facade-checkpoint".into(), cx);
                assert_eq!(
                    p.state.source, selected,
                    "rejected admission must preserve the displayed source"
                );
                assert!(p.state.diff.is_some());
                assert!(p.service.resume_close());
            })
        });
        service
            .send(CodeCommand {
                selection_epoch: state.selection_epoch,
                target: state.active.clone(),
                operation: CodeOperation::CodeSnapshot(CodeSnapshotParams {}),
            })
            .unwrap();
        for ticket in service.pending_tickets() {
            if !state.contains_pending(&ticket.id) {
                state.begin(ticket.clone()).unwrap();
            }
        }
        let deadline = Instant::now() + Duration::from_secs(20);
        let events = loop {
            poll(cx, &panel);
            assert_eq!(
                service.pending_count(),
                1,
                "the other facade still owns its ticket"
            );
            let events = service.poll();
            if events
                .iter()
                .any(|event| matches!(event, CodeEvent::Completed { .. }))
            {
                break events;
            }
            assert!(
                Instant::now() < deadline,
                "view consumed another facade's response or host did not answer"
            );
            std::thread::sleep(Duration::from_millis(5));
        };
        assert!(events
            .iter()
            .any(|e| matches!(e, CodeEvent::Completed { .. })));
        for event in events {
            state.apply(event).unwrap();
        }
        cx.update(|window, cx| {
            panel.update(cx, |p, cx| {
                p.discard(window, cx);
                p.files(false, cx);
            })
        });
        let until = Instant::now() + Duration::from_secs(20);
        loop {
            cx.update(|window, cx| panel.update(cx, |p, cx| p.poll(window, cx)));
            if panel.read_with(cx, |p, _| p.hydration.is_some()) {
                break;
            }
            assert!(
                Instant::now() < until,
                "expected a real retained-file chunk"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        panel.read_with(cx, |p, _| {
            assert!(
                p.state.transport.pending_count() >= 2,
                "original read and admitted chunk both stay tracked"
            )
        });
        let first = cx.update(|window, cx| {
            panel.update(cx, |p, cx| {
                p.close(
                    SurfaceClose::Begin {
                        request_id: "close-review".into(),
                    },
                    window,
                    cx,
                )
            })
        });
        let receipt = if let Some(receipt) = first {
            receipt
        } else {
            loop {
                if let Some(receipt) = cx.update(|window, cx| {
                    panel.update(cx, |p, cx| {
                        p.close(
                            SurfaceClose::Poll {
                                request_id: "close-review".into(),
                            },
                            window,
                            cx,
                        )
                    })
                }) {
                    break receipt;
                }
                assert!(Instant::now() < until, "retained read close drain");
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        panel.read_with(cx, |p, _| {
            assert!(
                p.service.pending_count() == 0
                    && p.state.transport.pending_count() == 0
                    && p.hydration.is_none(),
                "a receipt requires the admitted chunk and original read to drain"
            )
        });
        assert!(receipt.confirmed && !receipt.dirty && !receipt.unknown);
        panel.read_with(cx, |p, cx| {
            assert!(p.inputs.values().all(|input| !input.read(cx).is_editable()))
        });
        let cleanup = owner.shutdown();
        assert!(
            cleanup.fully_confirmed(),
            "native review fixture shutdown: {cleanup:?}"
        );
        drop(panel);
        drop(root);
        drop(owner);
        drop(profile);
        std::fs::remove_dir_all(fixture).unwrap();
    }
}
