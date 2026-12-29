//! Native chat/context over a private consumer of the sole owned protocol host.
#[path = "code_context_hydration.rs"]
mod hydration;
use hydration::hydrated_result;
#[path = "code_context/measurement_idle.rs"]
pub(crate) mod measurement_idle;
#[path = "image_annotation_editor.rs"]
pub(crate) mod image_annotation_editor;
use crate::{
    chat::{markdown_budget_fits, message_content, SelectionCopy},
    code_platform::{CodeActionBinding, CodeAssetKind},
    code_platform_ui::{CodePlatformEvent, CodePlatformUi},
    code_service::{CodeCommand, CodeServiceHandle},
    composer::{FullDraftChanged, FullDraftComposer},
    continuation_measurement_code::{
        CodeDraftAttachment, CodeDraftFacts, CodeDraftMeasurement, CodeInputEvidence, CodeHistoryFacts, CodeInputOwner,
        CodeSaveAdmissionFacts, CodeSaveAttachment, CodeSaveMeasurement, CodeSavePersistenceFacts,
        CodeSaveReadParent, CodeSelectAttachment, CodeSelectFacts, CodeSelectMeasurement,
        CodeSelectPaintBinding, CodeSelectPaintFacts, CodeSelectReadParent,
    },
    continuation_measurement_contract::{MeasurementAction, MeasurementError},
    continuation_shell::{LifecycleBindings, NativeSurface, SurfaceClose, SurfaceHooks},
    host_service::HostHandle,
};
use base64::Engine;
use gpui_kit::{
    component::{
        button::Button,
        input::{Input, InputEvent, InputState},
        text::{TextView, TextViewState},
        Disableable,
    },
    prelude::FluentBuilder,
    *,
};
use musebench_core::{code_protocol::*, code_state::*, model::*};
use musebench_platform::background::OwnerReceipt;
use std::{
    cell::RefCell,
    collections::BTreeMap,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

fn image_chunk_remaining(total: u64, retained: usize, encoded: usize) -> Option<usize> {
    if total > 8 * 1024 * 1024 { return None; }
    let remaining = (total as usize).checked_sub(retained)?;
    (encoded <= ((remaining + 2) / 3) * 4).then_some(remaining)
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn image_chunk_encoded_input_is_bounded_before_decode() {
    assert_eq!(image_chunk_remaining(4, 1, 4), Some(3));
    assert_eq!(image_chunk_remaining(4, 1, 8), None);
    assert_eq!(image_chunk_remaining(0, 1, 0), None);
    assert_eq!(image_chunk_remaining(8 * 1024 * 1024 + 1, 0, 4), None);
}

fn owner_key(target: &Target) -> String {
    format!(
        "{}:{}:{}",
        target.project_id.len(),
        target.project_id,
        target.task_id.as_deref().unwrap_or("")
    )
}
// A history prepend changes the active page frontier. Mutations and any
// pending read of that same (or unknown) history remain exclusive. Other
// reads keep their own tickets and are revalidated by the normal model path.
fn measurement_history_conflict(ticket: &CodeTicket, generation: &str, target: &Target) -> bool {
    ticket.generation != generation || ticket.method.is_mutation()
        || ticket.method == CodeMethod::HistoryRead
            && (ticket.target.is_none() || same_target(&ticket.target, &Some(target.clone())))
}
// The original selection ticket must be the one newly admitted and tracked;
// pre-existing read tickets are not part of this comparison.
fn measured_selection_ticket_tracked(added: &[CodeTicket], admitted: Option<&str>, state: &CodeViewState) -> bool {
    added.len() == 1 && admitted == Some(added[0].id.as_str()) && state.contains_pending(&added[0].id)
}
fn same_shelf_applied(a: &CodeTicket, b: &CodeTicket) -> bool {
    a.id == b.id
        && a.generation == b.generation
        && a.method == b.method
        && a.selection_epoch == b.selection_epoch
        && same_target(&a.target, &b.target)
        && a.tasks_query == b.tasks_query
}
fn text(value: &CodeText) -> String {
    match value {
        CodeData::Inline(s) => s.clone(),
        CodeData::Reference(_) => "Stored text requires content paging.".into(),
    }
}
fn safe_markdown(id: &'static str, value: String) -> TextView {
    TextView::markdown(id, value)
        .selectable(true)
        .image_source(|_| ImageSource::Custom(Arc::new(|_, _| None)))
}
struct AnnotationSession {
    image_snapshot: String,
    initial_marks: String,
    editor: image_annotation_editor::Editor,
}
impl AnnotationSession {
    fn is_dirty(&self) -> bool {
        self.editor.pending.is_some()
            || serde_json::to_string(&self.editor.marks).ok().as_deref()
                != Some(self.initial_marks.as_str())
    }
}
fn annotation_replacement_index(
    images: &[CodeDraftSaveParamsImagesItem],
    snapshot: &str,
    imported: &CodeDraftSaveParamsImagesItem,
    owner_current: bool,
) -> Option<usize> {
    if !owner_current {
        return None;
    }
    let index = images
        .iter()
        .position(|image| serde_json::to_string(image).ok().as_deref() == Some(snapshot))?;
    if images
        .iter()
        .enumerate()
        .any(|(i, image)| i != index && image.id == imported.id)
    {
        return None;
    }
    Some(index)
}
struct AnnotationPending {
    key: String,
    image_snapshot: String,
    source: CodeDraftSaveParamsImagesItemAnnotationSource,
    marks: Vec<CodeDraftSaveParamsImagesItemAnnotationMarksItem>,
    binding: CodeActionBinding,
    request_id: Option<String>,
    generated_receipt: Option<(String, u64)>,
}
struct Row {
    state: Entity<TextViewState>,
    source: String,
    selection: Rc<RefCell<SelectionCopy>>,
    used: u64,
}
struct MeasuredHistoryPage {
    action_id: String,
    owner: CodeInputOwner,
    ticket: CodeTicket,
    baseline_revision: u64,
    before_first: String,
    before_ids: std::collections::BTreeSet<String>,
    removed_sha256: String,
    anchor: MessageKey,
    anchor_offset_milli_px: i64,
    applied: bool,
    paint: Option<CodeHistoryFacts>,
    failed: bool,
    retry: bool,
    completion_barrier: bool,
    source: crate::host_service::MeasurementHistorySnapshot,
}
struct MeasuredHistoryReturn { ticket: CodeTicket, target: Target, applied: bool, failed: bool }
enum ReadMeta {
    Page(PageTicket, String),
    Body(BodyTicket),
    Find(HistoryFindTicket),
    Library(u64),
    Image(CodeDraftSaveParamsImagesItem, CodeDraftSaveParamsImagesItem, u64),
    Inspection(u64),
    Shelf(ShelfRead),
    SelectSnapshot(CodeSelectReadParent),
    Import(String, u64),
    Content(Box<DeferredContent>),
}
struct ShelfRead {
    serial: u64,
    parent: Option<CodeSaveReadParent>,
    after_applied: Option<CodeTicket>,
}
enum ShelfAdmission {
    Deferred,
    Admitted(CodeTicket, u64),
    Failed,
}
struct DeferredContent {
    ticket: CodeTicket,
    document: CodeContentDocument,
    meta: Option<ReadMeta>,
    before: Option<Target>,
}
/// Paint of the existing FullDraft container, after the child's own paint.
/// This is application-container evidence, never pixels or physical input.
struct CodeSaveMeasuredComposer {
    inner: AnyElement,
    owner: WeakEntity<CodeContextView>,
    generation: u64,
    binding: (String, String),
    autosave: bool,
}
impl IntoElement for CodeSaveMeasuredComposer {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}
impl Element for CodeSaveMeasuredComposer {
    type RequestLayoutState = ();
    type PrepaintState = ();
    fn id(&self) -> Option<ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }
    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.inner.request_layout(window, cx), ())
    }
    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.inner.prepaint(window, cx);
    }
    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.inner.paint(window, cx);
        fn values(bounds: Bounds<Pixels>) -> [f32; 4] {
            [
                f32::from(bounds.origin.x),
                f32::from(bounds.origin.y),
                f32::from(bounds.size.width),
                f32::from(bounds.size.height),
            ]
        }
        let viewport = Bounds::new(point(px(0.), px(0.)), window.viewport_size());
        let mask = window.content_mask().bounds;
        let _ = self.owner.update(cx, |this, cx| {
            if this.measurement_render != self.generation {
                return;
            }
            let validated = if self.autosave {
                this.measurement_validate_draft(cx)
            } else {
                this.measurement_validate_save(cx)
            };
            if validated.is_err() {
                return;
            }
            let epoch = this
                .composer()
                .map_or(0, |c| c.read(cx).measurement_layout_epoch());
            let visible = this.tab == "history"
                && this.close_request.is_none()
                && window.is_window_active()
                && window.is_visible();
            let measurement = if self.autosave {
                this.measurement_draft.as_mut().map(|m| &mut m.persistence)
            } else {
                this.measurement_save.as_mut()
            };
            if let Some(m) = measurement {
                let _ = m.observe_paint(
                    &self.binding,
                    epoch,
                    values(bounds),
                    values(viewport),
                    values(mask),
                    visible,
                );
            }
        });
    }
}
/// Actual selected history-body child paint. This witnesses application
/// container layout, never loaded rows, textarea contents or displayed pixels.
struct CodeSelectMeasuredHistory {
    inner: AnyElement,
    owner: WeakEntity<CodeContextView>,
    generation: u64,
    binding: CodeSelectPaintBinding,
}
struct CodePrependMeasuredHistory { inner: AnyElement, owner: WeakEntity<CodeContextView>, generation: u64 }
impl IntoElement for CodePrependMeasuredHistory { type Element = Self; fn into_element(self) -> Self { self } }
impl Element for CodePrependMeasuredHistory {
    type RequestLayoutState = (); type PrepaintState = ();
    fn id(&self) -> Option<ElementId> { None }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> { None }
    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) { (self.inner.request_layout(window, cx), ()) }
    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), window: &mut Window, cx: &mut App) { self.inner.prepaint(window, cx); }
    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, bounds: Bounds<Pixels>, _: &mut (), _: &mut (), window: &mut Window, cx: &mut App) {
        self.inner.paint(window, cx);
        if !window.is_visible() || !window.is_window_active() || bounds.size.width <= px(0.) || bounds.size.height <= px(0.) { return; }
        let viewport = Bounds::new(point(px(0.), px(0.)), window.viewport_size());
        let mask = window.content_mask().bounds;
        let overlap = |a: Bounds<Pixels>, b: Bounds<Pixels>| a.origin.x < b.origin.x + b.size.width && b.origin.x < a.origin.x + a.size.width && a.origin.y < b.origin.y + b.size.height && b.origin.y < a.origin.y + a.size.height;
        if !overlap(bounds, viewport) || !overlap(bounds, mask) { return; }
        let _ = self.owner.update(cx, |this, _| {
            if this.measurement_render != self.generation || this.tab != "history" || this.close_request.is_some() { return; }
            let Some(serial) = this.measurement_select_paint.checked_add(1) else { return; };
            this.measurement_select_paint = serial;
            if let Ok(owner) = this.measurement_owner(false) { this.measurement_activity_history = Some((owner.view, owner.source_id, serial)); }
            this.measurement_history_painted(serial);
        });
    }
}
impl IntoElement for CodeSelectMeasuredHistory {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}
impl Element for CodeSelectMeasuredHistory {
    type RequestLayoutState = ();
    type PrepaintState = ();
    fn id(&self) -> Option<ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }
    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.inner.request_layout(window, cx), ())
    }
    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.inner.prepaint(window, cx);
    }
    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.inner.paint(window, cx);
        fn values(b: Bounds<Pixels>) -> [f32; 4] {
            [
                f32::from(b.origin.x),
                f32::from(b.origin.y),
                f32::from(b.size.width),
                f32::from(b.size.height),
            ]
        }
        let viewport = Bounds::new(point(px(0.), px(0.)), window.viewport_size());
        let mask = window.content_mask().bounds;
        let _ = self.owner.update(cx, |this, _| {
            if this.measurement_render != self.generation
                || this.measurement_validate_select().is_err()
            {
                return;
            }
            let Some(serial) = this.measurement_select_paint.checked_add(1) else {
                if let Some(m) = &mut this.measurement_select {
                    let _ = m.fail::<()>("selection paint capacity");
                }
                return;
            };
            this.measurement_select_paint = serial;
            if let Some(m) = &mut this.measurement_select {
                let _ = m.observe_paint(
                    &self.binding,
                    serial,
                    self.generation,
                    values(bounds),
                    values(viewport),
                    values(mask),
                    window.is_window_active(),
                    window.is_visible(),
                    this.tab == "history",
                );
            }
        });
    }
}
// One actual refresh ticket remains owned until its completion has passed
// CodeViewState.apply; disappearance from the service queue is not success.
enum CodeRefresh {
    Idle,
    Admitted {
        ticket: CodeTicket,
        generation: Option<u64>,
    },
    Blocked,
}
struct CodeAcknowledgment {
    ticket: CodeTicket,
    revision: musebench_core::protocol::Revision,
}
#[derive(Default)]
struct CodeAcknowledgments {
    desired: Option<musebench_core::protocol::Revision>,
    attempted: Option<musebench_core::protocol::Revision>,
    pending: Option<CodeAcknowledgment>,
}
struct CodeStartupRoute {
    plan_sha256: String,
    owner: crate::continuation_measurement_code::CodeInputOwner,
    target: Target,
    composer: Entity<FullDraftComposer>,
    request: Option<crate::continuation_measurement_ledger::InputRequest>,
}
pub(crate) struct OpenFixtureProjectFolder {pub generation:String,pub selection:String,pub target:Option<Target>}
impl EventEmitter<OpenFixtureProjectFolder> for CodeContextView {}
pub struct CodeContextView {
    #[cfg(test)]
    measurement_selection_red: Option<tests::task2b_selection_red::RedSelection>,
    #[cfg(test)]
    measurement_draft_red: Option<tests::task2b_autosave_red::RedDraft>,
    measurement_select: Option<CodeSelectMeasurement>,
    measurement_pre_enqueue_refused: bool,
    measurement_select_retry_reported: bool,
    measurement_select_snapshot_retry_reported: bool,
    measurement_select_paint: u64,
    measurement_history: Option<MeasuredHistoryPage>,
    measurement_history_return: Option<MeasuredHistoryReturn>,
    measurement_activity_history: Option<(crate::continuation_measurement_ledger::ViewIdentity, String, u64)>,
    measurement_anchor_floor: Option<u64>,
    measurement_history_preparing: bool,
    measurement_history_retiring: bool,
    measurement_history_guard: Option<crate::host_service::MeasurementHistorySnapshot>,
    measurement_history_generation: u64,
    measurement_history_forced_generation: u64,
    measurement_history_acknowledged_forced: u64,
    measurement_history_checked: Option<u64>,
    measurement_history_refresh: Option<(u64, u64)>,
    measurement_history_guard_failed: bool,
    measurement_history_trace_mask: u32,
    measurement_preparation_final_generation: Option<u64>,
    #[cfg(test)]
    measurement_closure: Option<tests::task2b_autosave_red::task2b_closure::ClosureGate>,
    measurement_draft: Option<CodeDraftMeasurement>,
    measurement_draft_composer: Option<Entity<FullDraftComposer>>,
    measurement_draft_observed_revision: Option<u64>,
    measurement_startup: Option<CodeStartupRoute>,
    measurement_save: Option<CodeSaveMeasurement>,
    measurement_composer: Option<Entity<FullDraftComposer>>,
    measurement_render: u64,
    platform: Option<CodePlatformUi>,
    service: CodeServiceHandle,
    pub state: CodeViewState,
    pub context: CodeContextState,
    pub find: HistoryFindState,
    cache: ChatCache,
    composers: BTreeMap<String, Entity<FullDraftComposer>>,
    shelf_serial: BTreeMap<String, u64>,
    shelf_applied: BTreeMap<String, CodeTicket>,
    draft_due: BTreeMap<String, Instant>,
    subscriptions: Vec<Subscription>,
    meta: BTreeMap<String, ReadMeta>,
    search: Entity<InputState>,
    image_note: Entity<InputState>,
    library_serial: u64,
    inspection_serial: u64,
    library: Option<CodePage<CodeChatSearchRow>>,
    imports: BTreeMap<String, CodeImportPreview>,
    import_read: Option<CodeImportRead>,
    import_selection: Option<(String, String)>,
    import_serial: u64,
    image_grant: Option<(String, String)>,
    import_grant: Option<String>,
    annotation_grant: Option<CodeContextInspectParamsAnnotationsItem>,
    preview: Option<(CodeDraftSaveParamsImagesItem, Arc<Image>)>,
    annotation_sessions: BTreeMap<String, AnnotationSession>,
    annotation_pending: Option<AnnotationPending>,
    image_bytes: Vec<u8>,
    image_serial: u64,
    image_expected_offset: u64,
    image_hash: Option<String>,
    rows: BTreeMap<MessageKey, Row>,
    used: u64,
    list: ListState,
    jump: Option<String>,
    archive: Option<String>,
    tab: &'static str,
    status: String,
    started: bool,
    refresh_needed: bool,
    refresh: CodeRefresh,
    refresh_generation: u64,
    acknowledgments: CodeAcknowledgments,
    history_refresh_needed: bool,
    close_request: Option<String>,
    background_new_chat: bool,
}
impl CodeContextView {
    pub fn new(
        service: CodeServiceHandle,
        generation: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Find in full history or chat library")
        });
        let image_note = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Image comment")
                .validate(|value, _| value.encode_utf16().count() <= 1000 && !value.contains('\0'))
        });
        let subscription = cx.subscribe_in(&search, window, |this, input, event, _, cx| {
            if matches!(event, InputEvent::Change) && this.close_request.is_none() {
                this.find.set_query(&input.read(cx).value());
                this.library_serial += 1;
                this.library = None;
                cx.notify();
            }
        });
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
        Self {
            #[cfg(test)]
            measurement_selection_red: None,
            #[cfg(test)]
            measurement_draft_red: None,
            measurement_select: None,
            measurement_pre_enqueue_refused: false,
            measurement_select_retry_reported: false,
            measurement_select_snapshot_retry_reported: false,
            measurement_select_paint: 0,
            measurement_history: None,
            measurement_history_return: None,
            measurement_activity_history: None,
            measurement_anchor_floor: None,
            measurement_history_preparing: false,
            measurement_history_retiring: false,
            measurement_history_guard: None,
            measurement_history_generation: 0,
            measurement_history_forced_generation: 0,
            measurement_history_acknowledged_forced: 0,
            measurement_history_checked: None,
            measurement_history_refresh: None,
            measurement_history_guard_failed: false,
            measurement_history_trace_mask: 0,
            measurement_preparation_final_generation: None,
            #[cfg(test)]
            measurement_closure: None,
            measurement_draft: None,
            measurement_draft_composer: None,
            measurement_draft_observed_revision: None,
            measurement_startup: None,
            measurement_save: None,
            measurement_composer: None,
            measurement_render: 0,
            platform: None,
            service,
            state: CodeViewState::new(generation.into()),
            context: CodeContextState::new(generation.into()),
            find: HistoryFindState::new(generation.into()),
            cache: ChatCache::new(generation),
            composers: BTreeMap::new(),
            shelf_serial: BTreeMap::new(),
            shelf_applied: BTreeMap::new(),
            draft_due: BTreeMap::new(),
            subscriptions: vec![subscription],
            meta: BTreeMap::new(),
            search,
            image_note,
            library_serial: 0,
            inspection_serial: 0,
            library: None,
            imports: BTreeMap::new(),
            import_read: None,
            import_selection: None,
            import_serial: 0,
            image_grant: None,
            import_grant: None,
            annotation_grant: None,
            preview: None,
            annotation_sessions: BTreeMap::new(),
            annotation_pending: None,
            image_bytes: vec![],
            image_serial: 0,
            image_expected_offset: 0,
            image_hash: None,
            rows: BTreeMap::new(),
            used: 0,
            list: ListState::new(0, ListAlignment::Top, px(400.)),
            jump: None,
            archive: None,
            tab: "history",
            status: "Waiting for the owned Code host.".into(),
            started: false,
            refresh_needed: false,
            refresh: CodeRefresh::Idle,
            refresh_generation: 0,
            acknowledgments: CodeAcknowledgments::default(),
            history_refresh_needed: false,
            close_request: None,
            background_new_chat: false,
        }
    }
    pub(crate) fn measurement_attach_select(
        &mut self,
        attachment: CodeSelectAttachment,
    ) -> Result<(), MeasurementError> {
        if self.measurement_select.is_some()
            || self.state.snapshot.is_none()
            || attachment.owner.generation != self.state.generation
            || attachment.owner.selection_epoch != self.state.selection_epoch
            || attachment.owner.view.epoch != self.state.selection_epoch
            || self.close_request.is_some()
            || self.state.is_closing()
            || self.tab != "history"
        {
            return Err(MeasurementError("invalid selection owner attachment"));
        }
        let target = self
            .target()
            .ok_or(MeasurementError("selection owner target absent"))?;
        self.measurement_select = Some(CodeSelectMeasurement::new(attachment, target)?);
        Ok(())
    }
    fn measurement_validate_select(&mut self) -> Result<(), MeasurementError> {
        let target = self.target();
        let open =
            self.close_request.is_none() && !self.state.is_closing() && self.tab == "history";
        if let Some(m) = &mut self.measurement_select {
            m.validate_current(
                &self.state.generation,
                self.state.selection_epoch,
                target,
                open,
            )?;
        }
        Ok(())
    }
    pub(crate) fn measurement_arm_select(
        &mut self,
        action: &MeasurementAction,
    ) -> Result<bool, MeasurementError> {
        self.measurement_validate_select()?;
        // Only a known same-owner in-flight mutation is a transient local
        // blocker. This happens before arm or source enqueue; the caller keeps
        // the original ledger action and deadline. Unknown outcomes, closing,
        // missing grants and unavailable hosts remain fenced.
        if self.measurement_select.is_none() { return Err(MeasurementError("selection owner unattached")); }
        let current = self.target();
        if self.state.has_unknown() || self.close_request.is_some() || self.state.is_closing() || !self.service.is_ready() {
            return Err(MeasurementError("selection owner unavailable"));
        }
        if self.state.snapshot.as_ref().is_none_or(|s| s.capabilities.availability.get(&CodeMethod::CodeTaskSelect).is_none_or(|a| !a.available)) {
            return Err(MeasurementError("selection capability unavailable"));
        }
        if self.state.busy(&current) {
            self.measurement_select = None;
            return Ok(false);
        }
        let target = self
            .measurement_select
            .as_mut()
            .ok_or(MeasurementError("selection owner unattached"))?
            .arm(action, self.state.revision.0, self.measurement_select_paint)?;
        let current = self.target();
        let before: std::collections::BTreeSet<_> = self
            .service
            .pending_tickets()
            .map(|t| t.id.clone())
            .collect();
        self.measurement_pre_enqueue_refused = false;
        let diagnostic_busy = self.state.busy(&current);
        let diagnostic_unknown = self.state.has_unknown();
        let diagnostic_ready = self.service.is_ready();
        let diagnostic_closing = self.close_request.is_some() || self.state.is_closing();
        let diagnostic_granted = self.state.snapshot.as_ref().is_some_and(|s| s.capabilities.availability.get(&CodeMethod::CodeTaskSelect).is_some_and(|a| a.available));
        let prior_methods = self.service.pending_tickets().map(|ticket| ticket.method.as_str()).collect::<Vec<_>>().join(",");
        let admitted = self.send(
            CodeOperation::CodeTaskSelect(CodeProjectSelectParams {
                target: current.clone(),
                expected: self.expected(),
                id: target.task_id.unwrap(),
            }),
            current,
            None,
        );
        let added: Vec<_> = self
            .service
            .pending_tickets()
            .filter(|t| !before.contains(&t.id))
            .cloned()
            .collect();
        if added.is_empty() && admitted.is_none() && self.measurement_pre_enqueue_refused {
            // HostHandle::submit rejected before enqueue; the local arm owns no
            // ticket. Retire only that unadmitted arm and retain the same ledger
            // action and original deadline for a later attempt.
            self.measurement_select = None;
            self.measurement_pre_enqueue_refused = false;
            if !self.measurement_select_retry_reported {
                eprintln!("measurement-code: stage=select-preenqueue-retry");
                self.measurement_select_retry_reported = true;
            }
            return Ok(false);
        }
        if !measured_selection_ticket_tracked(&added, admitted.as_deref(), &self.state) {
            // Fixed method names and booleans only. A post-enqueue owner failure
            // remains terminal and is never retried by this diagnostic.
            let added_methods=added.iter().map(|ticket|ticket.method.as_str()).collect::<Vec<_>>().join(",");
            eprintln!("measurement-select: stage=admission-uncertain prior_count={} prior_methods={} added_count={} added_methods={} returned={} tracked={} pre_enqueue_refused={} busy={} unknown={} host_ready={} closing={} granted={}",before.len(),prior_methods,added.len(),added_methods,admitted.is_some(),added.first().is_some_and(|ticket|self.state.contains_pending(&ticket.id)),self.measurement_pre_enqueue_refused,diagnostic_busy,diagnostic_unknown,diagnostic_ready,diagnostic_closing,diagnostic_granted);
            return self
                .measurement_select
                .as_mut()
                .unwrap()
                .fail("selection was not uniquely admitted and tracked");
        }
        self.measurement_select
            .as_mut()
            .unwrap()
            .admit(added.into_iter().next().unwrap())?;
        Ok(true)
    }
    pub(crate) fn measurement_select_prior_paint(&self) -> Option<CodeSelectPaintFacts> {
        self.measurement_select.as_ref()?.prior_paint()
    }
    pub(crate) fn measurement_select_wait_stage(&self) -> &'static str {
        self.measurement_select.as_ref().map_or("selection-owner", CodeSelectMeasurement::wait_stage)
    }
    pub(crate) fn measurement_take_select_facts(
        &mut self,
    ) -> Result<Option<CodeSelectFacts>, MeasurementError> {
        self.measurement_validate_select()?;
        self.measurement_select
            .as_mut()
            .ok_or(MeasurementError("selection owner unattached"))?
            .take()
    }
    pub(crate) fn measurement_release_select(&mut self) {
        self.measurement_select = None;
    }
    pub(crate) fn measurement_owner(&self, input: bool) -> Result<CodeInputOwner, MeasurementError> {
        let target = self.target().ok_or(MeasurementError("Code target absent"))?;
        let task = target.task_id.as_deref().ok_or(MeasurementError("Code task absent"))?;
        if input {
            if let Some(route) = &self.measurement_startup {
                if same_target(&Some(route.target.clone()), &Some(target.clone())) && route.owner.selection_epoch == self.state.selection_epoch {
                    return Ok(route.owner.clone());
                }
            }
        }
        let view_id = if input {
            format!("code-composer-{}", self.composer().ok_or(MeasurementError("Code composer absent"))?.entity_id())
        } else { "code-history-container".to_string() };
        Ok(CodeInputOwner { id:"guarded-code-owner".into(), generation:self.state.generation.clone(), view:crate::continuation_measurement_ledger::ViewIdentity { id:view_id, epoch:self.state.selection_epoch }, source_id:format!("{}:{}:{}",if input {"code-draft"} else {"code-history"},target.project_id,task), selection_epoch:self.state.selection_epoch })
    }
    pub(crate) fn measurement_target(&self) -> Option<Target> { self.target() }
    pub(crate) fn measurement_history_snapshot(&self) -> Result<Option<crate::host_service::MeasurementHistorySnapshot>, MeasurementError> {
        let source=match self.service.measurement_history_baseline() {
            Ok(value)=>value,
            Err(musebench_bridge::HostError::Rejected)=>None,
            Err(_)=>return Err(MeasurementError("history source unavailable")),
        };
        Ok(match (source,self.measurement_history_guard.as_ref()) {
            (Some(baseline),Some(current)) if Self::measurement_same_history_source(&baseline,current) => Some(current.clone()),
            _ => None,
        })
    }
    pub(crate) fn measurement_release_draft(&mut self) { self.measurement_draft = None; self.measurement_draft_composer = None; self.measurement_draft_observed_revision = None; }
    pub(crate) fn measurement_release_save(&mut self) { self.measurement_save = None; self.measurement_composer = None; }
    pub(crate) fn measurement_composer_baseline(&self, cx: &App) -> Option<(u64,u64)> {
        let composer = self.composer()?; let c = composer.read(cx);
        Some((c.model.draft.expected_draft_revision.0, c.measurement_layout_epoch()))
    }
    pub(crate) fn measurement_activity_paint(&mut self, view: &crate::continuation_measurement_ledger::ViewIdentity, source: &str, window: &mut Window, cx: &mut Context<Self>) -> Option<u64> {
        if !window.is_visible() || !window.is_window_active() || self.close_request.is_some() || self.tab != "history" { return None; }
        if let Some((v, s, serial)) = &self.measurement_activity_history {
            if v == view && s == source && self.measurement_owner(false).ok().is_some_and(|o| o.view == *view && o.source_id == source) { return Some(*serial); }
        }
        let composer = self.composer()?;
        composer.update(cx, |c,cx| c.measurement_activity_paint(view,source,window,cx))
    }
    /// Bounded fixture diagnostics report state only, never target identities or content.
    pub(crate) fn measurement_return_wait_diagnostic(&self, desired: &Target) {
        let returned=self.measurement_history_return.as_ref();
        eprintln!("measurement-history-action: stage=return-wait target_current={} pending={} return_tracked={} return_applied={} return_pending={} unknown={} closing={}",
            same_target(&self.target(),&Some(desired.clone())),self.service.pending_count(),returned.is_some(),returned.is_some_and(|p|p.applied),returned.is_some_and(|p|self.state.contains_pending(&p.ticket.id)),self.state.has_unknown(),self.close_request.is_some());
    }
    pub(crate) fn measurement_position_wait_diagnostic(&self) {
        let chat=self.cache.active();let position=self.list.logical_scroll_top();
        eprintln!("measurement-history-action: stage=position-wait history_active={} rows={} total={} position={} paint={} floor={} pending={}",
            self.cache.active_task_id()==Some("fixture-history"),chat.map_or(0,|c|c.messages.len()),chat.map_or(0,|c|c.total),position.item_ix,self.measurement_select_paint,self.measurement_anchor_floor.map_or("none".to_owned(),|n|n.to_string()),self.service.pending_count());
    }
    pub(crate) fn measurement_completion_wait_diagnostic(&self) {
        let page=self.measurement_history.as_ref();
        eprintln!("measurement-history-action: stage=completion-wait tracked={} applied={} retry={} painted={} barrier={} ticket_pending={} service_pending={} guard_checked={} refresh={}",
            page.is_some(),page.is_some_and(|p|p.applied),page.is_some_and(|p|p.retry),page.is_some_and(|p|p.paint.is_some()),page.is_some_and(|p|p.completion_barrier),page.is_some_and(|p|self.state.contains_pending(&p.ticket.id)),self.service.pending_count(),self.measurement_history_checked.is_some(),self.measurement_history_refresh.is_some());
    }
    pub(crate) fn measurement_arm_wait_diagnostic(&self) {
        let target=self.target();
        let methods=self.service.pending_tickets().map(|ticket|format!("{}:{}",ticket.method.as_str(),if target.as_ref().is_none_or(|owner|measurement_history_conflict(ticket,&self.state.generation,owner)){"blocks"}else{"independent"})).collect::<Vec<_>>().join(",");
        eprintln!("measurement-history-action: stage=admission-wait pending={} unknown={} closing={} history_active={} methods={}",self.service.pending_count(),self.state.has_unknown(),self.close_request.is_some(),self.cache.active_task_id()==Some("fixture-history"),methods);
    }
    fn measurement_history_has_conflict(&self, target: &Target) -> bool {
        self.service.pending_tickets().any(|ticket| measurement_history_conflict(ticket, &self.state.generation, target))
            || self.meta.values().any(|meta| matches!(meta, ReadMeta::Content(content)
                if measurement_history_conflict(&content.ticket, &self.state.generation, target)))
    }
    pub(crate) fn measurement_return_target(&mut self, desired: &Target) -> Result<bool, MeasurementError> {
        if let Some(p) = &self.measurement_history_return {
            if !same_target(&Some(p.target.clone()), &Some(desired.clone())) { return Err(MeasurementError("return target changed")); }
            if p.failed { return Err(MeasurementError("history selection failed")); }
            if p.applied && same_target(&self.target(), &Some(desired.clone())) && !self.state.contains_pending(&p.ticket.id) {
                self.measurement_history_return = None; return Ok(true);
            }
            return Ok(false);
        }
        if same_target(&self.target(), &Some(desired.clone())) { return Ok(true); }
        if self.state.has_unknown() || self.close_request.is_some() || self.measurement_history_has_conflict(desired) { return Ok(false); }
        let current = self.target();
        let before: std::collections::BTreeSet<_> = self.service.pending_tickets().map(|t|t.id.clone()).collect();
        let id = desired.task_id.clone().ok_or(MeasurementError("return task absent"))?;
        self.measurement_pre_enqueue_refused = false;
        let admitted = self.send(CodeOperation::CodeTaskSelect(CodeProjectSelectParams { target:current.clone(), expected:self.expected(), id }), current, None);
        let added: Vec<_> = self.service.pending_tickets().filter(|t| !before.contains(&t.id)).cloned().collect();
        if added.is_empty() && admitted.is_none() && self.measurement_pre_enqueue_refused { return Ok(false); }
        if added.len()!=1 || admitted.as_ref()!=Some(&added[0].id) || !self.state.contains_pending(&added[0].id) { return Err(MeasurementError("history return not admitted")); }
        self.measurement_history_return = Some(MeasuredHistoryReturn {ticket:added[0].clone(),target:desired.clone(),applied:false,failed:false}); Ok(false)
    }
    pub(crate) fn measurement_position_history(&mut self, cx: &mut Context<Self>) -> Result<bool, MeasurementError> {
        let chat=self.cache.active().ok_or(MeasurementError("history absent"))?;
        if self.cache.active_task_id()!=Some("fixture-history") || chat.messages.len()!=600 || chat.total!=10000 { return Ok(false); }
        if let Some(floor)=self.measurement_anchor_floor {
            if self.measurement_select_paint>floor && self.list.logical_scroll_top().item_ix<500 {
                self.measurement_anchor_floor=None; return Ok(true);
            }
            return Ok(false);
        }
        self.measurement_anchor_floor=Some(self.measurement_select_paint);
        self.list.scroll_to(ListOffset {item_ix:100,offset_in_item:px(0.)}); cx.notify(); Ok(false)
    }
    pub(crate) fn measurement_history_armable(&self) -> bool {
        !self.state.has_unknown() && self.close_request.is_none()
            && self.target().as_ref().is_some_and(|target| !self.measurement_history_has_conflict(target))
            && self.cache.active_task_id()==Some("fixture-history")
    }
    fn measurement_try_select_snapshot(&mut self) {
        let Some(parent) = self
            .measurement_select
            .as_ref()
            .and_then(CodeSelectMeasurement::waiting_snapshot)
        else {
            return;
        };
        // A pending ordinary snapshot may settle normally, but is never retagged.
        if self.service.pending_tickets().any(|t| t.method == CodeMethod::CodeSnapshot)
            || self.meta.values().any(|m| matches!(m, ReadMeta::Content(c) if c.ticket.method == CodeMethod::CodeSnapshot))
        { return; }
        self.measurement_pre_enqueue_refused = false;
        let id = self.send(
            CodeOperation::CodeSnapshot(CodeSnapshotParams {}),
            self.target(),
            Some(ReadMeta::SelectSnapshot(parent.clone())),
        );
        if id.is_none() && self.measurement_pre_enqueue_refused {
            // No request entered the host; retain the same Applied parent and
            // original action deadline for the next ordinary poll.
            if !self.measurement_select_snapshot_retry_reported {
                eprintln!("measurement-code: stage=select-snapshot-preenqueue-retry");
                self.measurement_select_snapshot_retry_reported = true;
            }
            return;
        }
        let ticket = id
            .and_then(|id| self.service.pending_tickets().find(|t| t.id == id).cloned())
            .filter(|t| self.state.contains_pending(&t.id));
        let m = self.measurement_select.as_mut().unwrap();
        if let Some(ticket) = ticket {
            let _ = m.admit_snapshot(ticket, parent);
        } else {
            let _ = m.fail::<()>("selection causal snapshot admission failed");
        }
    }
    // This preflight reports only whether the real current composer can be attached.
    // Read-only operator guidance. This is not an input permit or readiness proof.
    pub(crate) fn measurement_startup_focus_target(&self, window: &Window, cx: &App) -> Option<serde_json::Value> {
        if self.measurement_draft.is_some() || self.close_request.is_some() || self.state.is_closing()
            || self.tab != "history" || !self.service.is_ready() || self.target().is_none()
            || !window.is_visible() || !window.is_window_active() { return None; }
        if self.measurement_startup.as_ref().is_some_and(|route| route.request.is_some()) { return None; }
        if self.measurement_startup.is_some() && self.measurement_validate_startup(cx).is_err() { return None; }
        let composer = self.composer()?;
        let c = composer.read(cx);
        c.diagnose_fixture_focus(window, cx);
        let input = c.input.read(cx);
        if c.closing || c.error.is_some() || c.model.shelf.is_none() || c.model.is_pending()
            || c.model.is_unknown() || c.model.generation != self.state.generation
            || !input.is_editable() || input.focus_handle(cx).is_focused(window) { return None; }
        Some(serde_json::json!({"kind":"startup-focus", "accessibilityId":"code.chat.composer",
            "viewId":format!("code-composer-{}", composer.entity_id()),
            "sourceId":format!("code-input-{}", composer.entity_id()), "epoch":self.state.selection_epoch}))
    }
    pub(crate) fn measurement_startup_attachable(&self, window: &Window, cx: &App) -> bool {
        if self.measurement_startup.is_some() || self.measurement_draft.is_some() || self.close_request.is_some()
            || self.state.is_closing() || self.tab != "history" || !self.service.is_ready()
            || self.target().is_none() || !window.is_visible() || !window.is_window_active() { return false; }
        self.composer().is_some_and(|composer| {
            let c = composer.read(cx);
            let input = c.input.read(cx);
            !c.closing && c.error.is_none() && c.model.shelf.is_some() && !c.model.is_pending()
                && !c.model.is_unknown() && c.model.generation == self.state.generation
                && input.is_editable() && input.focus_handle(cx).is_focused(window)
        })
    }
    pub(crate) fn measurement_startup_armable(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Result<bool, MeasurementError> {
        self.measurement_validate_startup(cx)?;
        let route = self.measurement_startup.as_ref().ok_or(MeasurementError("startup owner unattached"))?;
        if route.request.is_some() { return Err(MeasurementError("startup already armed")); }
        route.composer.update(cx, |c, cx| c.measurement_startup_armable(window, cx))
    }
    pub(crate) fn measurement_attach_startup(
        &mut self,
        plan: crate::continuation_measurement_contract::ValidatedMeasurementPlan,
        clock: crate::continuation_measurement_code::CodeInputClock,
        cx: &mut Context<Self>,
    ) -> Result<(), MeasurementError> {
        if self.measurement_startup.is_some() || self.measurement_draft.is_some()
            || self.close_request.is_some() || self.state.is_closing() || self.tab != "history"
            || !self.service.is_ready() {
            return Err(MeasurementError("invalid startup owner attachment"));
        }
        let target = self.target().ok_or(MeasurementError("startup target absent"))?;
        let composer = self.composer().ok_or(MeasurementError("startup composer absent"))?;
        // These identify the actual retained in-process input owner and source.
        // They are not an authenticated Node/source-owner bootstrap identity.
        let owner = crate::continuation_measurement_code::CodeInputOwner {
            id: format!("code-context-{}", cx.entity().entity_id()),
            generation: self.state.generation.clone(),
            view: crate::continuation_measurement_ledger::ViewIdentity {
                id: format!("code-composer-{}", composer.entity_id()),
                epoch: self.state.selection_epoch,
            },
            source_id: format!("code-input-{}", composer.entity_id()),
            selection_epoch: self.state.selection_epoch,
        };
        let c = composer.read(cx);
        if c.closing || c.error.is_some() || c.model.shelf.is_none() || c.model.is_pending()
            || c.model.is_unknown() || c.model.generation != owner.generation {
            return Err(MeasurementError("startup composer unavailable"));
        }
        let plan_sha256=plan.plan_sha256().to_string();
        composer.update(cx, |c, _| c.measurement_attach(plan, owner.clone(), clock))?;
        self.measurement_startup = Some(CodeStartupRoute { plan_sha256, owner, target, composer, request: None });
        Ok(())
    }
    fn measurement_validate_startup(&self, cx: &App) -> Result<(), MeasurementError> {
        let route = self.measurement_startup.as_ref().ok_or(MeasurementError("startup owner unattached"))?;
        let current = self.composer().ok_or(MeasurementError("startup composer absent"))?;
        let c = current.read(cx);
        if self.close_request.is_some() || self.state.is_closing() || self.tab != "history"
            || self.state.generation != route.owner.generation || self.state.selection_epoch != route.owner.selection_epoch
            || !same_target(&self.target(), &Some(route.target.clone())) || current.entity_id() != route.composer.entity_id()
            || c.closing || c.error.is_some() || c.model.is_unknown() || c.model.shelf.is_none()
            || c.model.generation != route.owner.generation {
            return Err(MeasurementError("startup owner changed"));
        }
        Ok(())
    }
    pub(crate) fn measurement_arm_startup(&mut self, window: &mut Window, cx: &mut Context<Self>)
        -> Result<crate::continuation_measurement_ledger::InputRequest, MeasurementError> {
        self.measurement_validate_startup(cx)?;
        let route = self.measurement_startup.as_ref().ok_or(MeasurementError("startup owner unattached"))?;
        if route.request.is_some() { return Err(MeasurementError("startup already armed")); }
        let c = route.composer.read(cx);
        let request = crate::continuation_measurement_ledger::InputRequest {
            action_id: "startup".into(), view: route.owner.view.clone(), source_id: route.owner.source_id.clone(),
            baseline_revision: c.model.draft.expected_draft_revision.0, input_serial: 1,
            layout_epoch: c.measurement_layout_epoch(),
        };
        route.composer.update(cx, |c, cx| c.measurement_arm_startup(request.clone(), window, cx))?;
        self.measurement_startup.as_mut().ok_or(MeasurementError("startup owner detached during arm"))?.request = Some(request.clone());
        Ok(request)
    }
    pub(crate) fn measurement_startup_status(&mut self, window: &mut Window, cx: &mut Context<Self>)
        -> Result<crate::continuation_measurement_code::CodeArmStatus, MeasurementError> {
        self.measurement_validate_startup(cx)?;
        self.measurement_startup.as_ref().unwrap().composer.update(cx, |c, cx| c.measurement_arm_status(window, cx))
    }
    pub(crate) fn measurement_startup_proof_current(&self, proof: &crate::continuation_measurement_code::CodeStartupProof, cx: &App) -> Result<Option<crate::continuation_measurement_code::CodeStartupContinuity>, MeasurementError> {
        self.measurement_validate_startup(cx)?;
        let route = self.measurement_startup.as_ref().unwrap();
        Ok(route.composer.read(cx).measurement_startup_proof_current(proof, cx))
    }
    pub(crate) fn measurement_take_startup_input(&mut self, window: &mut Window, cx: &mut Context<Self>)
        -> Result<Option<crate::continuation_measurement_code::CodeStartupProof>, MeasurementError> {
        self.measurement_validate_startup(cx)?;
        let route = self.measurement_startup.as_ref().unwrap();
        let Some(request) = &route.request else { return Err(MeasurementError("startup input not armed")); };
        let evidence = route.composer.update(cx, |c, cx| c.measurement_take_startup_input(window, cx))?;
        match evidence {
            Some(proof) if { let e = proof.evidence(); e.action_id == request.action_id && e.owner == route.owner
                && e.baseline_revision == request.baseline_revision && e.input_serial == request.input_serial
                && e.text_sha256 == crate::continuation_measurement_contract::digest(crate::continuation_measurement_code::STARTUP_INPUT.as_bytes())
                && e.layout_epoch > request.layout_epoch } => Ok(Some(proof)),
            Some(_) => Err(MeasurementError("startup input evidence mismatch")),
            None => Ok(None),
        }
    }
    // Controlled GPUI fixture focus; this creates no input or paint evidence.
    #[cfg(test)]
    pub(crate) fn measurement_startup_focus_fixture(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(composer) = self.composer() else { return false; };
        composer.update(cx, |c, cx| c.input.update(cx, |input, cx| input.focus(window, cx)));
        true
    }
    // Controlled GPUI test input through the real retained input handler; not physical input.
    #[cfg(test)]
    pub(crate) fn measurement_startup_input_fixture(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        use gpui_kit::EntityInputHandler;
        let Some(composer) = self.composer() else { return false; };
        composer.update(cx, |c, cx| c.input.update(cx, |input, cx| {
            let len = input.value().encode_utf16().count();
            input.replace_text_in_range(Some(0..len), text, window, cx);
        }));
        true
    }
    #[cfg(test)]
    pub(crate) fn measurement_startup_composer_id_fixture(&self) -> Option<EntityId> {
        self.composer().map(|composer| composer.entity_id())
    }
    #[cfg(test)]
    pub(crate) fn measurement_startup_attached_fixture(&self) -> bool { self.measurement_startup.is_some() }
    #[cfg(test)]
    pub(crate) fn measurement_startup_poll_fixture(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.poll(window, cx);
        self.service.is_ready() && self.service.pending_count() == 0 && !self.refresh_needed
            && self.composer().is_some_and(|composer| { let c = composer.read(cx); c.model.shelf.is_some()
                && !c.model.is_pending() && !c.model.is_dirty() && !c.model.is_unknown() && !c.closing && c.error.is_none() })
    }
    pub(crate) fn measurement_draft_wait_diagnostic(&self, target: &Target, window: &Window, cx: &App) {
        let expected_epoch=self.measurement_draft.as_ref().map(CodeDraftMeasurement::diagnostic_selection_epoch);
        eprintln!("measurement-draft: expected_target_selected={} bound_epoch={expected_epoch:?} selection_epoch={} bound_code_revision={:?} code_revision={} pending={} unknown={} closing={} history_tab={}",
            same_target(&self.target(),&Some(target.clone())), self.state.selection_epoch, self.measurement_draft_observed_revision, self.state.revision.0, self.service.pending_count(), self.state.has_unknown(), self.close_request.is_some()||self.state.is_closing(), self.tab=="history");
        match self.composer() { Some(composer)=>composer.read(cx).measurement_wait_diagnostic(window,cx), None=>eprintln!("measurement-draft: composer_present=false") }
    }
    pub(crate) fn measurement_draft_attachable(&self, cx: &App) -> bool {
        if self.measurement_draft.is_some() || self.close_request.is_some() || self.state.is_closing()
            || self.tab != "history" || !self.service.is_ready() || self.target().is_none() { return false; }
        self.composer().is_some_and(|composer| {
            let c = composer.read(cx);
            !c.closing && c.error.is_none() && c.model.shelf.is_some() && !c.model.is_pending()
                && !c.model.is_unknown() && c.model.generation == self.state.generation
        })
    }
    pub(crate) fn measurement_draft_armable(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Result<bool, MeasurementError> {
        self.measurement_validate_draft(cx)?;
        let composer = self.measurement_draft_composer.as_ref().ok_or(MeasurementError("draft composer absent"))?.clone();
        composer.update(cx, |c, cx| c.measurement_startup_armable(window, cx))
    }
    // Guidance only. Focus itself must be delivered externally and later paint
    // and actual input remain mandatory for the original measurement.
    pub(crate) fn measurement_draft_focus_target(&self, action_id: &str, window: &Window, cx: &App) -> Option<serde_json::Value> {
        self.measurement_validate_draft_readonly(cx)?;
        if !window.is_visible() || !window.is_window_active() { return None; }
        let composer = self.measurement_draft_composer.as_ref()?;
        let c = composer.read(cx); let input = c.input.read(cx);
        if !input.is_editable() || input.focus_handle(cx).is_focused(window) { return None; }
        let owner = self.measurement_owner(true).ok()?;
        Some(serde_json::json!({"kind":"draft-focus", "actionId":action_id, "accessibilityId":"code.chat.composer",
            "viewId":owner.view.id, "sourceId":owner.source_id, "epoch":owner.view.epoch}))
    }
    fn measurement_validate_draft_readonly(&self, cx: &App) -> Option<()> {
        let current = self.composer()?;
        let retained = self.measurement_draft_composer.as_ref()?;
        if self.measurement_draft.is_none() || current.entity_id() != retained.entity_id()
            || self.close_request.is_some() || self.state.is_closing() || self.tab != "history" { return None; }
        let c = current.read(cx);
        if c.closing || c.error.is_some() || c.model.is_unknown() || c.model.generation != self.state.generation { return None; }
        Some(())
    }
    pub(crate) fn measurement_attach_draft(
        &mut self,
        attachment: CodeDraftAttachment,
        cx: &mut Context<Self>,
    ) -> Result<(), MeasurementError> {
        if self.measurement_draft.is_some()
            || self.close_request.is_some()
            || self.state.is_closing()
            || self.tab != "history"
            || attachment.owner.generation != self.state.generation
            || attachment.owner.selection_epoch != self.state.selection_epoch
            || attachment.owner.view.epoch != self.state.selection_epoch
        {
            return Err(MeasurementError("invalid autosave owner attachment"));
        }
        let target = self
            .target()
            .ok_or(MeasurementError("autosave owner target absent"))?;
        let composer = self
            .composer()
            .ok_or(MeasurementError("autosave composer absent"))?;
        let c = composer.read(cx);
        if c.closing
            || c.error.is_some()
            || c.model.shelf.is_none()
            || c.model.is_pending()
            || c.model.is_unknown()
            || c.model.generation != attachment.owner.generation
        {
            return Err(MeasurementError("autosave composer unavailable"));
        }
        let plan = attachment.plan.clone();
        let owner = attachment.owner.clone();
        let clock = attachment.clock.clone();
        let measurement = CodeDraftMeasurement::new(attachment, target)?;
        composer.update(cx, |c, _| c.measurement_attach(plan, owner, clock))?;
        self.measurement_draft = Some(measurement);
        self.measurement_draft_composer = Some(composer);
        self.measurement_draft_observed_revision = Some(self.state.revision.0);
        Ok(())
    }
    fn measurement_validate_draft(&mut self, cx: &App) -> Result<(), MeasurementError> {
        if self.measurement_draft.is_none() {
            return Ok(());
        }
        let composer = self.composer();
        let current = composer.as_ref().map(|c| c.read(cx));
        let same = composer
            .as_ref()
            .zip(self.measurement_draft_composer.as_ref())
            .is_some_and(|(a, b)| a.entity_id() == b.entity_id());
        let open = self.close_request.is_none()
            && !self.state.is_closing()
            && self.tab == "history"
            && same
            && current.as_ref().is_some_and(|c| {
                !c.closing
                    && c.error.is_none()
                    && !c.model.is_unknown()
                    && c.model.generation == self.state.generation
            });
        let target = self.target();
        let shelf_serial = target
            .as_ref()
            .and_then(|target| self.shelf_serial.get(&owner_key(target)))
            .copied();
        let buffer = current
            .as_ref()
            .map(|c| c.input.read(cx).value().to_string());
        self.measurement_draft
            .as_mut()
            .unwrap()
            .persistence
            .validate_current(
                (&self.state.generation, self.state.selection_epoch),
                target,
                open,
                current.as_ref().map(|c| &c.model.draft),
                buffer.as_deref(),
                shelf_serial,
            )
    }
    pub(crate) fn measurement_arm_draft(
        &mut self,
        action: &MeasurementAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<crate::continuation_measurement_ledger::InputRequest, MeasurementError> {
        self.measurement_validate_draft(cx)?;
        let composer = self
            .composer()
            .ok_or(MeasurementError("autosave composer absent"))?;
        let c = composer.read(cx);
        let baseline = c.model.draft.expected_draft_revision.0;
        let floor = c.measurement_layout_epoch();
        let m = self
            .measurement_draft
            .as_mut()
            .ok_or(MeasurementError("autosave owner unattached"))?;
        let request = m.arm(action, baseline, floor)?;
        let origin = m.origin_ms();
        if let Err(e) = composer.update(cx, |c, cx| {
            c.measurement_arm_action(action, request.clone(), origin, window, cx)
        }) {
            return self
                .measurement_draft
                .as_mut()
                .ok_or(MeasurementError("autosave owner detached during arm"))?
                .persistence
                .fail(e.0);
        }
        Ok(request)
    }
    fn measurement_capture_draft_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), MeasurementError> {
        self.measurement_validate_draft(cx)?;
        if !self
            .measurement_draft
            .as_ref()
            .is_some_and(CodeDraftMeasurement::awaiting_input)
        {
            return Ok(());
        }
        let composer = self
            .composer()
            .ok_or(MeasurementError("autosave composer absent"))?;
        let captured = composer.update(cx, |c, cx| {
            c.measurement_take_input(window, cx)
                .map(|input| (input, c.model.draft.clone()))
        });
        match captured {
            Ok((Some(input), request)) => self
                .measurement_draft
                .as_mut()
                .ok_or(MeasurementError("autosave owner detached during input capture"))?
                .receive_input(input, request),
            Ok((None, _)) => Ok(()),
            Err(e) => self
                .measurement_draft
                .as_mut()
                .ok_or(MeasurementError("autosave owner detached during input capture"))?
                .persistence
                .fail(e.0),
        }
    }
    pub(crate) fn measurement_draft_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Option<CodeInputEvidence>, MeasurementError> {
        self.measurement_capture_draft_input(window, cx)?;
        Ok(self
            .measurement_draft
            .as_ref()
            .ok_or(MeasurementError("autosave owner unattached"))?
            .input())
    }
    pub(crate) fn measurement_draft_status(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Result<crate::continuation_measurement_code::CodeArmStatus, MeasurementError> {
        self.measurement_validate_draft(cx)?;
        let composer=self.measurement_draft_composer.as_ref().ok_or(MeasurementError("draft composer absent"))?.clone();
        composer.update(cx, |c,cx| c.measurement_arm_status(window,cx))
    }
    pub(crate) fn measurement_take_draft_facts(
        &mut self,
        cx: &App,
    ) -> Result<Option<CodeDraftFacts>, MeasurementError> {
        self.measurement_validate_draft(cx)?;
        self.measurement_draft
            .as_mut()
            .ok_or(MeasurementError("autosave owner unattached"))?
            .take()
    }
    pub(crate) fn measurement_attach_save(
        &mut self,
        attachment: CodeSaveAttachment,
        cx: &App,
    ) -> Result<(), MeasurementError> {
        if self.measurement_save.is_some()
            || attachment.owner.generation != self.state.generation
            || attachment.owner.selection_epoch != self.state.selection_epoch
            || self.close_request.is_some()
        {
            return Err(MeasurementError("invalid save owner attachment"));
        }
        let target = self
            .target()
            .ok_or(MeasurementError("save owner target absent"))?;
        let composer = self
            .composer()
            .ok_or(MeasurementError("save composer absent"))?;
        let c = composer.read(cx);
        if c.closing
            || c.error.is_some()
            || c.model.shelf.is_none()
            || c.model.generation != attachment.owner.generation
        {
            return Err(MeasurementError("save composer unavailable"));
        }
        self.measurement_save = Some(CodeSaveMeasurement::new(attachment, target)?);
        self.measurement_composer = Some(composer);
        Ok(())
    }
    fn measurement_validate_save(&mut self, cx: &App) -> Result<(), MeasurementError> {
        if self.measurement_save.is_none() {
            return Ok(());
        }
        let composer = self.composer();
        let current = composer.as_ref().map(|c| c.read(cx));
        let same_composer = composer
            .as_ref()
            .zip(self.measurement_composer.as_ref())
            .is_some_and(|(a, b)| a.entity_id() == b.entity_id());
        let open = self.close_request.is_none()
            && !self.state.is_closing()
            && self.tab == "history"
            && same_composer
            && current.as_ref().is_some_and(|c| {
                !c.closing
                    && c.error.is_none()
                    && !c.model.is_unknown()
                    && c.model.generation == self.state.generation
            });
        let target = self.target();
        let shelf_serial = target
            .as_ref()
            .and_then(|target| self.shelf_serial.get(&owner_key(target)))
            .copied();
        let buffer = current
            .as_ref()
            .map(|c| c.input.read(cx).value().to_string());
        self.measurement_save.as_mut().unwrap().validate_current(
            (&self.state.generation, self.state.selection_epoch),
            target,
            open,
            current.as_ref().map(|c| &c.model.draft),
            buffer.as_deref(),
            shelf_serial,
        )
    }
    #[cfg(test)]
    fn task2b_diagnostic(&self, cx: &App) -> serde_json::Value {
        let composer = self.composer();
        let current = composer.as_ref().map(|c| c.read(cx));
        serde_json::json!({
            "save":self.measurement_save.as_ref().map(CodeSaveMeasurement::task2b_diagnostic),
            "status":self.status,"tab":self.tab,"render":self.measurement_render,
            "servicePending":self.service.pending_tickets().map(|t| serde_json::json!({"id":t.id,"method":t.method.as_str()})).collect::<Vec<_>>(),
            "metadata":self.meta.iter().map(|(id,meta)| match meta {
                ReadMeta::Content(c)=>serde_json::json!({"id":id,"original":c.ticket.id,"method":c.ticket.method.as_str(),"bytes":c.document.retained_bytes()}),
                ReadMeta::Shelf(s)=>serde_json::json!({"id":id,"serial":s.serial,"parent":s.parent.as_ref().map(|p|&p.ticket_id)}),
                _=>serde_json::json!({"id":id})
            }).collect::<Vec<_>>(),
            "composer":current.as_ref().map(|c|serde_json::json!({"state":format!("{:?}",c.model.state),
                "error":c.error,"pending":c.model.is_pending(),"dirty":c.model.is_dirty(),
                "layout":c.measurement_layout_epoch(),"baseline":c.model.draft.expected_draft_revision.0,
                "textLength":c.model.draft.text.len(),"annotations":c.model.draft.annotations.len()}))
        })
    }
    pub(crate) fn measurement_arm_save(
        &mut self,
        action: &MeasurementAction,
        baseline: u64,
        floor: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<bool, MeasurementError> {
        self.measurement_validate_save(cx)?;
        let composer = self
            .composer()
            .ok_or(MeasurementError("save composer absent"))?;
        let c = composer.read(cx);
        if c.measurement_layout_epoch() != floor
            || c.model.draft.expected_draft_revision.0 != baseline
        {
            return Err(MeasurementError("save baseline/layout mismatch"));
        }
        self.measurement_save
            .as_mut()
            .ok_or(MeasurementError("save owner unattached"))?
            .arm(action, baseline, floor)?;
        self.measurement_pre_enqueue_refused = false;
        self.save(window, cx);
        let m = self.measurement_save.as_mut().ok_or(MeasurementError("save owner detached during submission"))?;
        if m.awaiting_admission() && self.measurement_pre_enqueue_refused {
            // No source ticket was admitted; discard only the unadmitted local arm.
            self.measurement_save = None;
            self.measurement_composer = None;
            return Ok(false);
        }
        if m.awaiting_admission() {
            return m.fail("explicit save was not admitted");
        }
        m.check()?;
        Ok(true)
    }
    pub(crate) fn measurement_save_admission(&self) -> Option<CodeSaveAdmissionFacts> {
        self.measurement_save.as_ref()?.admission()
    }
    pub(crate) fn measurement_take_save_facts(
        &mut self,
        cx: &App,
    ) -> Result<Option<CodeSavePersistenceFacts>, MeasurementError> {
        self.measurement_validate_save(cx)?;
        self.measurement_save
            .as_mut()
            .ok_or(MeasurementError("save owner unattached"))?
            .take()
    }
    fn measurement_fail(&mut self, reason: &'static str) {
        if let Some(m) = &mut self.measurement_save {
            let _ = m.fail::<()>(reason);
        }
    }
    fn measurement_original<'a>(
        ticket: &'a CodeTicket,
        meta: Option<&'a ReadMeta>,
    ) -> &'a CodeTicket {
        if let Some(ReadMeta::Content(content)) = meta {
            &content.ticket
        } else {
            ticket
        }
    }
    fn measurement_fail_owned(
        &mut self,
        ticket: &CodeTicket,
        meta: Option<&ReadMeta>,
        reason: &'static str,
    ) {
        let original = Self::measurement_original(ticket, meta);
        if self
            .measurement_draft
            .as_ref()
            .is_some_and(|m| m.persistence.owns(original))
        {
            let _ = self
                .measurement_draft
                .as_mut()
                .unwrap()
                .persistence
                .fail::<()>(reason);
        }
        if self
            .measurement_select
            .as_ref()
            .is_some_and(|m| m.owns(original))
        {
            let _ = self.measurement_select.as_mut().unwrap().fail::<()>(reason);
        }
        if self
            .measurement_save
            .as_ref()
            .is_some_and(|m| m.owns(original))
        {
            self.measurement_fail(reason);
        }
    }
    fn measurement_fail_refresh(&mut self, reason: &'static str) {
        for autosave in [false, true] {
            let measurement = if autosave {
                self.measurement_draft.as_mut().map(|m| &mut m.persistence)
            } else {
                self.measurement_save.as_mut()
            };
            let Some(m) = measurement else {
                continue;
            };
            if m.awaiting_causal_read() && m.check().is_ok() {
                let _ = m.fail::<()>(reason);
            }
        }
    }
    fn measurement_try_read(&mut self) {
        // The actual source snapshot refresh must settle before the causal
        // shelf child. Its later ordinary read would otherwise supersede the
        // child's source serial before a qualifying frame can be observed.
        let refresh_pending = self.refresh_needed
            || !matches!(self.refresh, CodeRefresh::Idle)
            || self
                .service
                .pending_tickets()
                .any(|ticket| ticket.method == CodeMethod::CodeSnapshot);
        for autosave in [false, true] {
            let measurement = if autosave {
                self.measurement_draft.as_mut().map(|m| &mut m.persistence)
            } else {
                self.measurement_save.as_mut()
            };
            let waiting = measurement.and_then(|m| m.check().ok().and_then(|_| m.waiting_read()));
            let Some((target, parent)) = waiting else {
                continue;
            };
            if refresh_pending {
                continue;
            }
            let admitted = self.read_shelf_with_parent(target, Some(parent.clone()));
            let measurement = if autosave {
                self.measurement_draft.as_mut().map(|m| &mut m.persistence)
            } else {
                self.measurement_save.as_mut()
            };
            let Some(m) = measurement else {
                continue;
            };
            match admitted {
                ShelfAdmission::Deferred => {}
                ShelfAdmission::Admitted(ticket, serial) => {
                    let _ = m.admit_read(ticket, serial, parent);
                }
                ShelfAdmission::Failed => {
                    let _ = m.fail::<()>("causal shelf admission failed");
                }
            }
        }
    }
    fn platform_binding(&self, cx: &App) -> Option<CodeActionBinding> {
        use sha2::{Digest, Sha256};
        let platform = self.platform.as_ref()?;
        let composer = self.composer()?;
        let c = composer.read(cx);
        let bytes = serde_json::to_vec(&serde_json::json!({"payload":c.model.draft,"buffer":c.input.read(cx).value().as_ref()})).ok()?;
        Some(CodeActionBinding {
            generation: self.state.generation.clone(),
            window_id: platform.window_id.clone(),
            view_id: "code-chat-context".into(),
            document_epoch: platform.epoch,
            target: self.target()?,
            selection: self.state.selection.clone(),
            draft_revision: c.model.draft.expected_draft_revision.0,
            payload_fingerprint: format!("{:x}", Sha256::digest(bytes)),
            action_id: platform.action_id.clone(),
        })
    }
    fn begin_platform_action(
        &mut self,
        kind: Option<CodeAssetKind>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.close_request.is_some() || self.state.has_unknown() {
            return;
        }
        let Some(composer) = self.composer() else {
            return;
        };
        if composer.read(cx).has_unsaved_buffer(cx) || composer.read(cx).model.can_begin().is_err()
        {
            self.status =
                "Wait for the current draft to save before choosing a file or pasting.".into();
            return;
        }
        let method = match kind {
            Some(CodeAssetKind::Image) => CodeMethod::CodeImageImport,
            Some(CodeAssetKind::Conversation) => CodeMethod::CodeImportPrepare,
            None => CodeMethod::CodeDraftSave,
        };
        if !self.allowed(method) {
            return;
        }
        if self
            .platform
            .as_mut()
            .and_then(CodePlatformUi::next_action)
            .is_none()
        {
            self.status =
                "Native platform action unavailable or another file action is pending.".into();
            return;
        }
        let Some(binding) = self.platform_binding(cx) else {
            self.status = "Native file action unavailable. Restore the current Code draft and try again.".into();
            cx.notify();
            return;
        };
        let platform = self.platform.as_mut().unwrap();
        match kind {
            Some(kind) => {
                platform.choose(binding, kind, window, cx);
            }
            None => {
                platform.read_clipboard(binding);
            }
        }
        cx.notify();
    }
    fn poll_platform(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let before = self
            .platform
            .as_ref()
            .map(|p| (p.status.clone(), p.ready(), p.is_busy()));
        let current = self.platform_binding(cx);
        let event = self
            .platform
            .as_mut()
            .and_then(|platform| platform.poll(current.as_ref(), window, cx));
        if before
            != self
                .platform
                .as_ref()
                .map(|p| (p.status.clone(), p.ready(), p.is_busy()))
        {
            cx.notify();
        }
        match event {
            Some(CodePlatformEvent::Asset(grant)) => {
                if !current
                    .as_ref()
                    .is_some_and(|now| grant.binding.matches(now))
                    || !grant.native_current()
                {
                    return;
                }
                match grant.kind {
                    CodeAssetKind::Image => {
                        self.set_picker_grants(
                            &grant.binding.generation,
                            &grant.binding.target,
                            Some((grant.capability, grant.name)),
                            None,
                        );
                    }
                    CodeAssetKind::Conversation => {
                        self.set_picker_grants(
                            &grant.binding.generation,
                            &grant.binding.target,
                            None,
                            Some(grant.capability),
                        );
                    }
                }
                self.status =
                    "Selected file staged. Use Attach selected image or Preview selected export."
                        .into();
            }
            Some(CodePlatformEvent::Generated(grant)) => {
                let valid = self.annotation_pending.as_ref().is_some_and(|pending| {
                    pending.binding.matches(&grant.binding) && pending.request_id.is_none()
                }) && current
                    .as_ref()
                    .is_some_and(|now| grant.binding.matches(now));
                if valid {
                    if let Some(pending) = self.annotation_pending.as_mut() {
                        pending.generated_receipt = grant.generated_receipt.clone();
                    }
                    let target = grant.binding.target.clone();
                    let operation = CodeOperation::CodeImageImport(CodeImageImportParams {
                        owner: target.clone(),
                        asset_capability: grant.capability,
                        name: grant.name,
                    });
                    let id = self.send_platform(operation, Some(target), cx);
                    if id.is_none() {
                        // send_admitted can refuse after enqueue if ticket tracking
                        // fails; do not revoke or replay an ambiguous import.
                        if let Some(platform) = &mut self.platform {
                            platform.fence_generated_receipt();
                        }
                        self.annotation_pending = None;
                    } else if let Some(pending) = self.annotation_pending.as_mut() {
                        pending.request_id = id;
                    }
                } else {
                    if let Some(platform) = &mut self.platform {
                        platform.abandon_generated();
                    }
                    self.annotation_pending = None;
                    self.status = "Draft changed; image annotations retained for review.".into();
                }
            }
            Some(CodePlatformEvent::Clipboard(binding, text)) => {
                if !current.as_ref().is_some_and(|now| binding.matches(now)) {
                    return;
                }
                let Some(composer) = self.composer() else {
                    return;
                };
                let pasted = composer.update(cx, |c, cx| {
                    let inserted = c.input.update(cx, |input, cx| {
                        let selected = input
                            .selected_text_range(false, window, cx)
                            .map_or(0, |range| range.range.len());
                        if input
                            .value()
                            .encode_utf16()
                            .count()
                            .saturating_sub(selected)
                            + text.encode_utf16().count()
                            > 16000
                        {
                            return false;
                        }
                        input.replace_text_in_range(None, &text, window, cx);
                        true
                    });
                    inserted && c.capture(window, cx)
                });
                if pasted {
                    self.draft_due.insert(
                        owner_key(&binding.target),
                        Instant::now() + Duration::from_millis(250),
                    );
                } else {
                    self.status =
                        "Clipboard text would exceed the draft limit; original draft retained."
                            .into();
                }
            }
            Some(CodePlatformEvent::Released(grant)) => {
                self.imports.remove(&owner_key(&grant.binding.target));
                if self
                    .image_grant
                    .as_ref()
                    .is_some_and(|(cap, _)| cap == &grant.capability)
                {
                    self.image_grant = None;
                }
                if self.import_grant.as_ref() == Some(&grant.capability) {
                    self.import_grant = None;
                }
                if same_target(&Some(grant.binding.target), &self.target()) {
                    self.import_read = None;
                    self.import_selection = None;
                }
            }
            None => {}
        }
        if self.annotation_pending.as_ref().is_some_and(|pending| pending.request_id.is_none())
            && self.platform.as_ref().is_some_and(|platform| platform.ready() || platform.is_unknown())
        {
            self.annotation_pending = None;
            self.status = "Image staging did not complete; annotations retained.".into();
        }
    }
    fn target(&self) -> Option<Target> {
        self.state.active.clone().map(|mut target| {
            if self.background_new_chat {
                target.task_id = None;
            }
            target
        })
    }
    pub(crate) fn background_tray(
        &mut self,
        command: &musebench_platform::background::TrayCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<bool> {
        use musebench_platform::background::TrayCommand;
        if self.state.has_unknown() || self.close_request.is_some() {
            return Some(false);
        }
        if !self.started || self.service.pending_count() != 0 {
            return None;
        }
        let desired = matches!(command, TrayCommand::NewChat);
        if desired != self.background_new_chat {
            self.background_new_chat = desired;
            self.activate(window, cx);
            cx.notify();
            return None;
        }
        if let TrayCommand::OpenChat { task_id, .. } = command {
            if self.target().and_then(|t| t.task_id).as_deref() != Some(task_id.as_str()) {
                self.refresh();
                return None;
            }
        }
        let composer = self.composer()?;
        composer.read(cx).model.shelf.as_ref()?;
        if composer.read(cx).error.is_some() || composer.read(cx).model.is_unknown() {
            return Some(false);
        }
        composer.update(cx, |composer, cx| {
            composer
                .input
                .update(cx, |input, cx| input.focus(window, cx))
        });
        Some(true)
    }
    fn composer(&self) -> Option<Entity<FullDraftComposer>> {
        if self.archive.is_some() {
            return None;
        }
        self.target()
            .and_then(|t| self.composers.get(&owner_key(&t)).cloned())
    }
    fn expected(&self) -> CodeProjectCreateParamsExpected {
        CodeProjectCreateParamsExpected {
            selection: self.state.selection.clone(),
        }
    }
    fn allowed(&self, method: CodeMethod) -> bool {
        self.allowed_for(method, &self.target())
    }
    fn allowed_for(&self, method: CodeMethod, target: &Option<Target>) -> bool {
        self.close_request.is_none()
            && self.service.is_ready()
            && (!method.is_mutation() || !self.state.busy(target))
            && self.state.snapshot.as_ref().is_some_and(|s| {
                s.capabilities
                    .availability
                    .get(&method)
                    .is_some_and(|a| a.available)
            })
    }
    // Closed list of mutations this view owns. Admission uses the payload's
    // frozen owner, including when a background draft belongs to another tab.
    fn mutation_target(operation: &CodeOperation) -> Option<Option<Target>> {
        let target = match operation {
            CodeOperation::CodeDraftSave(p) => p.owner.clone(),
            CodeOperation::CodeImageImport(p) => p.owner.clone(),
            CodeOperation::CodeDraftTransfer(p) => Target {
                project_id: p.project_id.clone(),
                task_id: p.task_id.clone(),
            },
            CodeOperation::CodePromptsPark(p) => Target {
                project_id: p.project_id.clone(),
                task_id: p.task_id.clone(),
            },
            CodeOperation::CodePromptsRestore(p) => Target {
                project_id: p.project_id.clone(),
                task_id: p.task_id.clone(),
            },
            CodeOperation::CodePromptsRemove(p) => Target {
                project_id: p.project_id.clone(),
                task_id: p.task_id.clone(),
            },
            CodeOperation::CodeImportPrepare(p) => p.target.clone(),
            CodeOperation::CodeImportConfirm(p) => p.target.clone(),
            CodeOperation::CodeImportDiscard(p) => p.target.clone(),
            CodeOperation::CodeContextRecentPrepare(p) => p.target.clone(),
            CodeOperation::CodeContextRecentStage(p) => p.target.clone(),
            CodeOperation::CodeContextRecentRemove(p) => p.target.clone(),
            CodeOperation::CodeContextRecentPreference(p) => p.target.clone(),
            CodeOperation::CodeMessageSend(p) => p.target.clone(),
            CodeOperation::CodeTaskSelect(p) => return Some(p.target.clone()),
            _ => return None,
        };
        Some(Some(target))
    }
    fn send_platform(
        &mut self,
        operation: CodeOperation,
        target: Option<Target>,
        cx: &App,
    ) -> Option<String> {
        let current = self.platform_binding(cx);
        if self
            .platform
            .as_mut()
            .is_some_and(|platform| !platform.admit_source(current.as_ref()))
        {
            self.status =
                "Native file binding changed; original draft retained while staging is released."
                    .into();
            return None;
        }
        self.send_admitted(operation, target, None)
    }
    fn send(
        &mut self,
        operation: CodeOperation,
        target: Option<Target>,
        meta: Option<ReadMeta>,
    ) -> Option<String> {
        // Native file mutations require the synchronous composer/input check in
        // send_platform. Internal callers cannot bypass it through ordinary send.
        if matches!(
            operation.method(),
            CodeMethod::CodeImageImport
                | CodeMethod::CodeImportPrepare
                | CodeMethod::CodeImportConfirm
                | CodeMethod::CodeImportDiscard
        ) && self.platform.is_some()
        {
            self.status = "Use the current native file action to submit this operation.".into();
            return None;
        }
        self.send_admitted(operation, target, meta)
    }
    fn send_admitted(
        &mut self,
        operation: CodeOperation,
        target: Option<Target>,
        meta: Option<ReadMeta>,
    ) -> Option<String> {
        if operation.method().is_mutation() {
            let actual = Self::mutation_target(&operation)?;
            if !same_target(&actual, &target) || !self.allowed_for(operation.method(), &actual) {
                self.status =
                    "Review the target's outstanding operation before submitting another mutation."
                        .into();
                return None;
            }
        }
        if self.close_request.is_some()
            && !matches!(
                operation.method(),
                CodeMethod::CodePromptsRead | CodeMethod::MessageTextRead
            )
        {
            return None;
        }
        let method = operation.method();
        #[cfg(test)]
        let ack_revision = match &operation {
            CodeOperation::StateAck(params) => Some(params.revision),
            _ => None,
        };
        #[cfg(test)]
        if self.closure_reject_content_send(method, meta.as_ref()) {
            return None;
        }
        let expected_target = target.clone();
        let before: std::collections::BTreeSet<_> = self
            .service
            .pending_tickets()
            .map(|ticket| ticket.id.clone())
            .collect();
        self.measurement_pre_enqueue_refused = false;
        if let Err(error) = self.service.send(CodeCommand {
            selection_epoch: self.state.selection_epoch,
            target,
            operation,
        }) {
            if matches!(error, musebench_bridge::HostError::Rejected) {
                // Rejected from CodeService::send/HostHandle::submit is before
                // enqueue; Disconnected/unknown remain terminal.
                self.measurement_pre_enqueue_refused = true;
            }
            self.status = "Shared host busy or unavailable; no request admitted.".into();
            return None;
        }
        let added: Vec<_> = self
            .service
            .pending_tickets()
            .filter(|ticket| !before.contains(&ticket.id))
            .cloned()
            .collect();
        if added.len() != 1
            || added[0].method != method
            || added[0].generation != self.state.generation
            || added[0].selection_epoch != self.state.selection_epoch
            || !same_target(&added[0].target, &expected_target)
        {
            self.status =
                "Admitted request identity is ambiguous; no replacement was submitted.".into();
            if method == CodeMethod::CodeSnapshot {
                self.measurement_fail_refresh("refresh request tracking failed");
            }
            self.measurement_fail("admitted ticket capture failed");
            return None;
        }
        let ticket = added.into_iter().next().unwrap();
        #[cfg(test)]
        let tracking = if self.closure_reject_snapshot_tracking(&ticket) {
            Err(CodeStateError::Busy) // Labeled post-enqueue bookkeeping fault.
        } else {
            self.state.begin(ticket.clone())
        };
        #[cfg(not(test))]
        let tracking = self.state.begin(ticket.clone());
        if tracking.is_err() {
            self.status = "Request tracking failed; close remains blocked.".into();
            if method == CodeMethod::CodeSnapshot {
                self.measurement_fail_refresh("refresh request tracking failed");
            }
            return None;
        }
        #[cfg(test)]
        self.closure_trace_ack_admission(&ticket, ack_revision);
        #[cfg(test)]
        self.draft_red_trace_send(&ticket, meta.as_ref());
        #[cfg(test)]
        self.closure_trace_send(&ticket, meta.as_ref());
        if let Some(meta) = meta {
            self.meta.insert(ticket.id.clone(), meta);
        }
        if matches!(
            ticket.method,
            CodeMethod::CodeImageImport
                | CodeMethod::CodeImportPrepare
                | CodeMethod::CodeImportConfirm
                | CodeMethod::CodeImportDiscard
        ) {
            if let Some(platform) = &mut self.platform {
                platform.source_started(ticket.id.clone(), ticket.method);
            }
        }
        Some(ticket.id)
    }
    fn require_refresh(&mut self) {
        if let Some(generation) = self.refresh_generation.checked_add(1) {
            self.refresh_generation = generation;
        } else {
            self.measurement_fail_refresh("refresh invalidation counter overflow");
            self.refresh = CodeRefresh::Blocked;
        }
        self.refresh_needed = true;
    }
    fn refresh(&mut self) -> bool {
        match &self.refresh {
            CodeRefresh::Blocked => return false,
            CodeRefresh::Admitted { ticket, generation } => {
                if generation.is_some() && !self.state.contains_pending(&ticket.id) {
                    self.measurement_fail_refresh("refresh request tracking failed");
                }
                return false;
            }
            CodeRefresh::Idle => {}
        }
        let pending = self
            .service
            .pending_tickets()
            .find(|ticket| ticket.method == CodeMethod::CodeSnapshot)
            .cloned();
        let (ticket, generation) = if let Some(ticket) = pending {
            if !self.state.contains_pending(&ticket.id) {
                self.measurement_fail_refresh("refresh request tracking failed");
                return false;
            }
            // An independent admission predates this owner requirement. It
            // remains a real blocker, never evidence of serving a newer one.
            (ticket, None)
        } else {
            let Some(id) = self.send(
                CodeOperation::CodeSnapshot(CodeSnapshotParams {}),
                self.target(),
                None,
            ) else {
                return false;
            };
            let Some(ticket) = self
                .service
                .pending_tickets()
                .find(|t| t.id == id)
                .filter(|t| self.state.contains_pending(&t.id))
                .cloned()
            else {
                self.measurement_fail_refresh("refresh request tracking failed");
                return false;
            };
            (ticket, Some(self.refresh_generation))
        };
        #[cfg(test)]
        let preexisting = generation.is_none();
        self.refresh = CodeRefresh::Admitted { ticket, generation };
        #[cfg(test)]
        self.closure_refresh_diagnostic(
            if preexisting {
                "refresh-adopted"
            } else {
                "refresh-sent"
            },
            None,
            None,
        );
        true
    }
    fn complete_refresh(
        &mut self,
        ticket: &CodeTicket,
        result: &Result<Box<CodeResponse>, CodeFailure>,
        applied: bool,
    ) {
        let CodeRefresh::Admitted {
            ticket: expected,
            generation,
        } = &self.refresh
        else {
            return;
        };
        if expected.id != ticket.id {
            return;
        }
        let covered = *generation;
        let failure = if !applied || !same_shelf_applied(expected, ticket) {
            Some("refresh response state tracking failed")
        } else {
            match result {
                Err(_) => Some("refresh source request failed"),
                Ok(response) if response.error.is_some() => {
                    Some("refresh source returned an error")
                }
                Ok(response)
                    if matches!(
                        response.result,
                        Some(CodeResult::CodeSnapshot(CodeData::Inline(_)))
                    ) =>
                {
                    None
                }
                Ok(_) => Some("refresh snapshot missing or invalid"),
            }
        };
        #[cfg(test)]
        self.closure_refresh_diagnostic("refresh-completed", Some(ticket), failure);
        self.refresh = CodeRefresh::Idle;
        if let Some(generation) = covered {
            // A completed required generation settles once, successfully or
            // terminally. Newer actual requirements remain queued.
            if generation == self.refresh_generation {
                self.refresh_needed = false;
            }
            if let Some(reason) = failure {
                self.measurement_fail_refresh(reason);
            }
        }
        // An older independent snapshot can become stale normally. Its outcome
        // cannot serve or fail the newer required refresh/measurement.
    }
    fn queue_acknowledgment(&mut self, revision: musebench_core::protocol::Revision) {
        if self
            .acknowledgments
            .attempted
            .is_some_and(|sent| revision <= sent)
        {
            return;
        }
        self.acknowledgments.desired = Some(
            self.acknowledgments
                .desired
                .map_or(revision, |old| old.max(revision)),
        );
    }
    fn try_acknowledgment(&mut self) {
        if self.close_request.is_some()
            || self.acknowledgments.pending.is_some()
            || self
                .service
                .pending_tickets()
                .any(|t| t.method == CodeMethod::StateAck)
        {
            return;
        }
        let Some(revision) = self.acknowledgments.desired else {
            return;
        };
        if self
            .acknowledgments
            .attempted
            .is_some_and(|sent| revision <= sent)
        {
            self.acknowledgments.desired = None;
            return;
        }
        let id = self.send(
            CodeOperation::StateAck(StateAckParams { revision }),
            self.target(),
            None,
        );
        // A successful source enqueue can precede failed owner bookkeeping.
        // Retain that actual ticket too; it is an attempted flow-control ACK,
        // never permission to resend the same revision or claim application.
        let pending = self
            .service
            .pending_tickets()
            .find(|ticket| {
                ticket.method == CodeMethod::StateAck
                    && id.as_ref().is_none_or(|id| *id == ticket.id)
            })
            .cloned();
        let Some(ticket) = pending else {
            return;
        }; // No enqueue: retain desired for a later poll.
        self.acknowledgments.pending = Some(CodeAcknowledgment { ticket, revision });
        self.acknowledgments.attempted = Some(revision);
        if self
            .acknowledgments
            .desired
            .is_some_and(|desired| desired <= revision)
        {
            self.acknowledgments.desired = None;
        }
    }
    fn complete_acknowledgment(
        &mut self,
        ticket: &CodeTicket,
        result: &Result<Box<CodeResponse>, CodeFailure>,
        applied: bool,
    ) -> bool {
        let Some(pending) = &self.acknowledgments.pending else {
            return false;
        };
        if pending.ticket.id != ticket.id {
            return false;
        }
        let accepted = applied && same_shelf_applied(&pending.ticket, ticket)
            && result.as_ref().is_ok_and(|response| response.error.is_none()
                && matches!(&response.result, Some(CodeResult::StateAck(CodeData::Inline(receipt)))
                    if receipt.acknowledged_revision == pending.revision));
        self.acknowledgments.pending = None;
        if !accepted {
            // Stale/error/unknown flow-control completion is not a data receipt.
            // The attempted revision never replays; a newer actual delivery can
            // still queue its own ACK. Source/model/measurement facts stay intact.
            self.acknowledgments.desired = self.acknowledgments.desired.filter(|revision| {
                self.acknowledgments
                    .attempted
                    .is_none_or(|sent| *revision > sent)
            });
        }
        true
    }
    fn prune_shelf_applied(&mut self) {
        // Same lifetime and owner bound as the retained editors; no per-read log.
        let generation = &self.state.generation;
        let composers = &self.composers;
        self.shelf_applied.retain(|key, ticket| {
            ticket.generation == *generation
                && ticket.method == CodeMethod::CodeDraftSave
                && composers.contains_key(key)
                && ticket
                    .target
                    .as_ref()
                    .is_some_and(|target| owner_key(target) == *key)
        });
    }
    fn record_shelf_applied(&mut self, ticket: &CodeTicket) {
        self.prune_shelf_applied();
        let Some(target) = &ticket.target else {
            return;
        };
        let key = owner_key(target);
        if ticket.generation == self.state.generation
            && ticket.method == CodeMethod::CodeDraftSave
            && self.composers.contains_key(&key)
            && (self.shelf_applied.contains_key(&key) || self.shelf_applied.len() < 100)
        {
            self.shelf_applied.insert(key, ticket.clone());
        }
    }
    fn read_shelf(&mut self, target: Target) {
        // Keep measured child admission at the end of poll, after the entire
        // real response/invalidation batch and any resulting snapshot refresh.
        if self
            .measurement_draft
            .as_ref()
            .and_then(|m| m.persistence.waiting_read())
            .is_some_and(|(owner, _)| same_target(&Some(owner), &Some(target.clone())))
        {
            return;
        }
        if self
            .measurement_save
            .as_ref()
            .and_then(CodeSaveMeasurement::waiting_read)
            .is_some_and(|(owner, _)| same_target(&Some(owner), &Some(target.clone())))
        {
            return;
        }
        // Deferred reads are already in flight. Failed admission leaves the
        // service's rejection status visible; no measurement child is owned here.
        match self.read_shelf_with_parent(target, None) {
            ShelfAdmission::Deferred | ShelfAdmission::Admitted(..) => {}
            ShelfAdmission::Failed => {
                if self.status.is_empty() {
                    self.status = "Code shelf refresh was not admitted. Refresh again.".into();
                }
            }
        }
    }
    fn read_shelf_with_parent(
        &mut self,
        target: Target,
        parent: Option<CodeSaveReadParent>,
    ) -> ShelfAdmission {
        if self.service.pending_tickets().any(|t| {
            t.method == CodeMethod::CodePromptsRead
                && t.selection_epoch == self.state.selection_epoch
                && same_target(&t.target, &Some(target.clone()))
        }) {
            return ShelfAdmission::Deferred;
        }
        // A deferred original shelf response is still an older request even
        // after its original service ticket has moved into chunk hydration.
        if self.meta.values().any(|meta| {
            matches!(meta,
            ReadMeta::Content(content) if content.ticket.method == CodeMethod::CodePromptsRead
                && content.ticket.selection_epoch == self.state.selection_epoch
                && same_target(&content.ticket.target, &Some(target.clone())))
        }) {
            return ShelfAdmission::Deferred;
        }
        self.prune_shelf_applied();
        let key = owner_key(&target);
        let after_applied = self.shelf_applied.get(&key).cloned();
        let Some(serial) = self
            .shelf_serial
            .get(&key)
            .copied()
            .unwrap_or(0)
            .checked_add(1)
        else {
            self.status = "Code shelf refresh limit reached. Reopen Code before refreshing again.".into();
            return ShelfAdmission::Failed;
        };
        let id = self.send(
            CodeOperation::CodePromptsRead(CodeTaskReadParamsTarget {
                project_id: target.project_id.clone(),
                task_id: target.task_id.clone(),
            }),
            Some(target),
            Some(ReadMeta::Shelf(ShelfRead {
                serial,
                parent,
                after_applied,
            })),
        );
        match id.and_then(|id| {
            self.service
                .pending_tickets()
                .find(|ticket| ticket.id == id)
                .cloned()
        }) {
            Some(ticket) => {
                // Only a real admitted service ticket supersedes prior reads.
                self.shelf_serial.insert(key, serial);
                ShelfAdmission::Admitted(ticket, serial)
            }
            None => ShelfAdmission::Failed,
        }
    }
    fn activate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.history_refresh_needed = false;
        self.context
            .select(self.target(), self.state.selection_epoch);
        self.find.select(self.target(), self.state.selection_epoch);
        self.preview = None;
        self.image_bytes.clear();
        self.image_serial += 1;
        self.import_read = None;
        self.import_selection = None;
        self.import_serial += 1;
        self.image_grant = None;
        self.import_grant = None;
        self.annotation_grant = None;
        self.jump = None;
        self.archive = None;
        let Some(target) = self.target() else {
            return;
        };
        let key = owner_key(&target);
        if !self.composers.contains_key(&key) {
            // Limit retained view-owned editors; never evict dirty/unknown editors.
            if self.composers.len() >= 100 {
                self.status =
                    "Native draft capacity reached. Save and close a draft before opening another."
                        .into();
                return;
            }
            let draft = CodeDraftSaveParams {
                owner: target.clone(),
                expected_draft_revision: musebench_core::protocol::Revision(0),
                text: String::new(),
                mode: CodeDraftSaveParamsMode::Chat,
                files: vec![],
                images: vec![],
                annotations: vec![],
            };
            let generation = self.state.generation.clone();
            let composer = cx.new(|cx| FullDraftComposer::new(generation, draft, window, cx));
            let draft_key = key.clone();
            self.subscriptions.push(cx.subscribe(
                &composer,
                move |this, _, _: &FullDraftChanged, cx| {
                    this.draft_due.insert(
                        draft_key.clone(),
                        Instant::now() + Duration::from_millis(250),
                    );
                    this.inspection_serial += 1;
                    this.context.inspection = None;
                    cx.notify();
                },
            ));
            self.composers.insert(key, composer);
        }
        self.read_shelf(target.clone());
        if let Some(task) = &target.task_id {
            self.cache.activate(task);
            self.list
                .reset(self.cache.active().map_or(0, |c| c.messages.len()));
            // Only the fixed measured history may retain its rolling window;
            // all use of that window remains gated on the causal H3 refresh.
            if !(self.measurement_history_preparing && task == "fixture-history" && self.cache.active().is_some_and(|c| !c.messages.is_empty())) {
                self.load_page(PageKind::Latest);
            }
            self.send(
                CodeOperation::CodeTaskRead(CodeTaskReadParams {
                    target: target.clone(),
                    section: CodeTaskReadParamsSection::Session,
                    cursor: None,
                }),
                Some(target),
                None,
            );
        }
    }
    fn load_page(&mut self, kind: PageKind) {
        if self
            .service
            .pending_tickets()
            .any(|t| t.method == CodeMethod::HistoryRead && same_target(&t.target, &self.target()))
        {
            return;
        }
        let Some(task_id) = self.cache.active_task_id().map(str::to_owned) else {
            return;
        };
        if let Ok(ticket) = self.cache.begin_page(kind) {
            let cursor = ticket.cursor().map(str::to_owned);
            self.send(
                CodeOperation::HistoryRead(HistoryReadParams {
                    task_id: task_id.clone(),
                    cursor,
                    page_size: Some(100),
                }),
                self.target(),
                Some(ReadMeta::Page(ticket, task_id)),
            );
        }
    }
    fn measurement_same_history_source(a: &crate::host_service::MeasurementHistorySnapshot, b: &crate::host_service::MeasurementHistorySnapshot) -> bool {
        a.source_owner_id == b.source_owner_id && a.source_generation == b.source_generation
            && a.lease_id == b.lease_id && a.source_owner_epoch == b.source_owner_epoch
            && a.store_generation == b.store_generation && a.project_id == b.project_id
            && a.task_id == b.task_id && a.revision == b.revision
            && b.source_serial >= a.source_serial && b.barrier >= a.barrier
    }
    fn measurement_force_history_barrier(&mut self) -> Result<u64, MeasurementError> {
        self.measurement_history_generation=self.measurement_history_generation.checked_add(1).ok_or(MeasurementError("history barrier capacity"))?;
        self.measurement_history_checked=None;
        self.measurement_history_forced_generation=self.measurement_history_generation;
        Ok(self.measurement_history_generation)
    }
    /// A refresh request is issued after the most recently consumed Code
    /// invalidation. An older acknowledged observation never clears this gate.
    pub(crate) fn measurement_history_wait_diagnostic(&self) {
        eprintln!("measurement-history-guard: stage=action-wait actor={} generation={} checked={} revision={} refresh={}", self.service.measurement_history_stage(), self.measurement_history_generation, self.measurement_history_checked.is_some(), self.state.revision.0, self.measurement_history_refresh.is_some());
    }
    fn measurement_history_trace(&mut self, bit: u32, stage: &'static str) {
        if self.measurement_history_trace_mask & bit == 0 {
            self.measurement_history_trace_mask |= bit;
            eprintln!("measurement-history-guard: stage={stage} generation={} checked={} revision={} refresh={}", self.measurement_history_generation, self.measurement_history_checked.is_some(), self.state.revision.0, self.measurement_history_refresh.is_some());
        }
    }
    fn measurement_causal_page_unchanged(baseline: &crate::host_service::MeasurementHistorySnapshot, current: &crate::host_service::MeasurementHistorySnapshot, revision: u64) -> bool {
        current.code_revision.is_some_and(|watermark| watermark >= revision)
            && Self::measurement_same_history_source(baseline,current)
    }
    pub(crate) fn measurement_causal_covers(baseline: &crate::host_service::MeasurementHistorySnapshot, current: &crate::host_service::MeasurementHistorySnapshot, revision: u64, forced: u64, acknowledged_forced: u64) -> bool {
        forced <= acknowledged_forced && Self::measurement_causal_page_unchanged(baseline,current,revision)
    }
    fn measurement_try_causal_history(&mut self) -> bool {
        let Some(baseline)=self.measurement_history_guard.as_ref() else { return false; };
        let Ok(Some(current))=self.service.measurement_history_causal_snapshot() else { return false; };
        if !Self::measurement_causal_covers(baseline,&current,self.state.revision.0,self.measurement_history_forced_generation,self.measurement_history_acknowledged_forced) { return false; }
        self.measurement_history_guard=Some(current);
        self.measurement_history_checked=Some(self.measurement_history_generation);
        true
    }
    pub(crate) fn measurement_history_guard_ready(&mut self) -> Result<bool, MeasurementError> {
        if self.measurement_history_guard_failed { return Err(MeasurementError("history source guard failed")); }
        if self.measurement_history_retiring { return Ok(false); }
        if !self.measurement_history_preparing { return Err(MeasurementError("history preparation not started")); }
        if let Some((token, generation)) = self.measurement_history_refresh {
            match self.service.measurement_history_refresh(token) {
                Ok(None) => {
                    self.measurement_history_trace(1, "refresh-pending");
                    // A real current Code event may extend the ACKed baseline
                    // during an unrelated refresh. A forced barrier remains
                    // blocked by measurement_try_causal_history until its ACK.
                    return Ok(self.measurement_try_causal_history());
                },
                Err(musebench_bridge::HostError::Rejected) => { self.measurement_history_trace(2, "refresh-poll-rejected"); return Ok(false); },
                Err(_) => { self.measurement_history_guard_failed=true; return Err(MeasurementError("history source refresh failed")); }
                Ok(Some(current)) => {
                    self.measurement_history_refresh=None;
                    if current.project_id != "fixture-project-history" || current.task_id != "fixture-history"
                        || self.measurement_history_guard.as_ref().is_some_and(|prior| !Self::measurement_same_history_source(prior,&current) && !Self::measurement_same_history_source(&current,prior)) {
                        self.measurement_history_guard_failed=true;
                        return Err(MeasurementError("history source revision or owner changed"));
                    }
                    // The ACKed observation is a baseline even if a later Code
                    // event overtook it. It cannot itself authorize the action.
                    if generation >= self.measurement_history_forced_generation {
                        self.measurement_history_acknowledged_forced=self.measurement_history_forced_generation;
                    }
                    let covers=current.code_revision.is_some_and(|revision| revision >= self.state.revision.0);
                    self.measurement_history_guard=Some(current);
                    if generation >= self.measurement_history_forced_generation && (generation == self.measurement_history_generation || covers) {
                        self.measurement_history_checked=Some(self.measurement_history_generation);
                    }
                    self.measurement_history_trace(8, "refresh-accepted");
                }
            }
        }
        if self.measurement_history_checked == Some(self.measurement_history_generation)
            && self.measurement_history_guard.as_ref().is_some_and(|guard|guard.code_revision.is_some_and(|revision|revision>=self.state.revision.0)) { return Ok(true); }
        // Advance only through an actually delivered matching Code event on
        // the same owner/lease, preserving the ACKed baseline and forced ACKs.
        if self.measurement_try_causal_history() { return Ok(true); }
        match self.service.request_measurement_history_refresh() {
            Ok(token) => { self.measurement_history_refresh=Some((token,self.measurement_history_generation)); self.measurement_history_trace(16, "refresh-admitted"); Ok(false) }
            Err(musebench_bridge::HostError::Rejected) => { self.measurement_history_trace(32, "refresh-admission-rejected"); Ok(false) },
            Err(_) => { self.measurement_history_guard_failed=true; Err(MeasurementError("history source refresh unavailable")) }
        }
    }
    pub(crate) fn retire_finished_history_guard(&mut self) -> Result<bool, MeasurementError> {
        if self.measurement_history.is_some() || self.measurement_history_guard_failed {
            return Err(MeasurementError("history source guard failed"));
        }
        // All history actions have their final source ACK. Stop generating
        // observations while the source finishes its guard interval, but join
        // any observation that already belongs to this retained view.
        self.measurement_history_retiring = true;
        if let Some((token, _)) = self.measurement_history_refresh {
            match self.service.measurement_history_refresh(token) {
                Ok(None) => return Ok(false),
                Ok(Some(current)) if self.measurement_history_guard.as_ref().is_some_and(|prior|
                    Self::measurement_same_history_source(prior, &current) || Self::measurement_same_history_source(&current, prior)
                ) => self.measurement_history_refresh = None,
                _ => return Err(MeasurementError("history source refresh failed")),
            }
        }
        Ok(true)
    }
    /// Before READY, load the actual fixed history via ordinary 100-row pages
    /// and hydrate each incomplete body. Call again until it returns true.
    pub(crate) fn measurement_prepare_history(&mut self, cx: &mut Context<Self>) -> Result<bool, MeasurementError> {
        self.measurement_history_preparing=true;
        if !self.measurement_history_guard_ready()? { return Ok(false); }
        if self.close_request.is_some() || self.state.has_unknown() { return Err(MeasurementError("history preparation owner unavailable")); }
        if !self.target().is_some_and(|t| t.project_id=="fixture-project-history" && t.task_id.as_deref()==Some("fixture-history"))
            || self.cache.active_task_id()!=Some("fixture-history") { return Ok(false); }
        if self.service.pending_tickets().any(|t| t.method==CodeMethod::HistoryRead && same_target(&t.target,&self.target())) { return Ok(false); }
        let Some(chat)=self.cache.active() else { return Ok(false); };
        if chat.messages.is_empty() { self.measurement_preparation_final_generation=None; self.load_page(PageKind::Latest); cx.notify(); return Ok(false); }
        if chat.total!=10000 || chat.messages.len()>600 { return Err(MeasurementError("history preparation window mismatch")); }
        if chat.messages.len()<600 {
            if chat.next_cursor.is_none() { return Err(MeasurementError("history preparation cursor unavailable")); }
            self.measurement_preparation_final_generation=None; self.load_page(PageKind::Prepend); cx.notify(); return Ok(false);
        }
        let missing:Vec<_>=chat.messages.iter().filter(|m| m.preview.preview_incomplete && (m.body.is_none() || m.body.as_ref().is_some_and(|b|b.next_cursor.is_some()))).take(4).map(|m|m.key.clone()).collect();
        if !missing.is_empty() { self.measurement_preparation_final_generation=None; for key in missing { self.load_body(&key); } cx.notify(); return Ok(false); }
        if self.meta.values().any(|m|matches!(m,ReadMeta::Body(_))) { return Ok(false); }
        let ids:std::collections::BTreeSet<_>=chat.messages.iter().map(|m|&m.key.message_id).collect();
        if ids.len()!=600 { return Err(MeasurementError("history preparation duplicate identities")); }
        if self.measurement_preparation_final_generation != Some(self.measurement_history_generation) {
            let generation=self.measurement_force_history_barrier()?;
            self.measurement_preparation_final_generation=Some(generation); return Ok(false);
        }
        Ok(true)
    }
    /// Starts exactly one real rolling prepend on the selected history owner.
    /// An unrelated invalidation remains an ordinary invalidation and will
    /// invalidate the pending page; no caller-supplied source authority is used.
    pub(crate) fn measurement_arm_history(&mut self, action: &MeasurementAction, owner: CodeInputOwner, source: crate::host_service::MeasurementHistorySnapshot) -> Result<bool, MeasurementError> {
        if !self.measurement_history_guard_ready()? || self.measurement_history_guard.as_ref().is_none_or(|guard| !Self::measurement_same_history_source(guard,&source))
            || !matches!(action.operation, crate::continuation_measurement_contract::MeasurementOperation::CodeHistoryPrepend(_))
            || self.measurement_history.is_some() || self.state.has_unknown() || self.close_request.is_some()
            || self.tab != "history" || owner.generation != self.state.generation
            || owner.selection_epoch != self.state.selection_epoch || owner.view.epoch != self.state.selection_epoch
            || self.target().as_ref().is_none_or(|target| self.measurement_history_has_conflict(target)) || self.cache.active_task_id() != Some("fixture-history")
            || source.project_id != "fixture-project-history" || source.task_id != "fixture-history" {
            return Err(MeasurementError("history owner unavailable"));
        }
        let chat = self.cache.active().ok_or(MeasurementError("history absent"))?;
        if chat.total != 10000 || chat.messages.len() != 600 || chat.next_cursor.is_none() {
            return Err(MeasurementError("history window not prepared"));
        }
        let position = self.list.logical_scroll_top();
        if position.item_ix >= 500 { return Err(MeasurementError("history anchor must be in retained rows")); }
        let anchor = chat.messages[position.item_ix].key.clone();
        let offset = f32::from(position.offset_in_item);
        if !offset.is_finite() { return Err(MeasurementError("history anchor offset invalid")); }
        let before_first = chat.messages[0].key.message_id.clone();
        let before_ids = chat.messages.iter().map(|m| m.key.message_id.clone()).collect();
        let old = chat.messages.clone();
        // Preserve local epochs, frontiers and retained rows until admission is
        // known. This snapshot is never used as evidence of source state.
        let original_cache = self.cache.clone();
        let baseline_revision = self.state.revision.0;
        let removed = self.cache.retain_oldest("fixture-history", 500).map_err(|_| MeasurementError("history trim rejected"))?;
        if removed.len() != 100 { return Err(MeasurementError("history trim count mismatch")); }
        self.sync_list(&old);
        let removed_ids: Vec<_> = removed.iter().map(|key| &key.message_id).collect();
        let removed_sha256 = crate::continuation_measurement_contract::digest(&serde_json::to_vec(&removed_ids).map_err(|_| MeasurementError("history digest unavailable"))?);
        self.measurement_pre_enqueue_refused = false;
        self.load_page(PageKind::Prepend);
        let tickets: Vec<_> = self.service.pending_tickets().filter(|t| t.method == CodeMethod::HistoryRead && same_target(&t.target, &self.target())).cloned().collect();
        if tickets.is_empty() && self.measurement_pre_enqueue_refused {
            let trimmed = self.cache.active().ok_or(MeasurementError("history trim owner absent"))?.messages.clone();
            self.cache = original_cache;
            self.sync_list(&trimmed);
            return Ok(false);
        }
        if tickets.len() != 1 || !self.state.contains_pending(&tickets[0].id) { return Err(MeasurementError("history page admission failed")); }
        self.measurement_history = Some(MeasuredHistoryPage { action_id: action.id.clone(), owner, ticket: tickets[0].clone(), baseline_revision, before_first, before_ids, removed_sha256, anchor, anchor_offset_milli_px: (offset * 1000.).round() as i64, applied: false, paint: None, failed: false, retry: false, completion_barrier: false, source });
        Ok(true)
    }
    pub(crate) fn measurement_take_history_facts(&mut self, source: Option<&crate::host_service::MeasurementHistorySnapshot>) -> Result<Option<CodeHistoryFacts>, MeasurementError> {
        if self.measurement_history.as_ref().is_some_and(|p| p.failed) { return Err(MeasurementError("history page invalidated")); }
        if !self.measurement_history_guard_ready()? { return Ok(None); }
        let Some(current) = source else { return Ok(None); };
        if let Some(p) = &self.measurement_history {
            let previous = &p.source;
            if current.source_owner_id != previous.source_owner_id || current.source_generation != previous.source_generation || current.lease_id != previous.lease_id || current.source_owner_epoch != previous.source_owner_epoch || current.store_generation != previous.store_generation || current.project_id != previous.project_id || current.task_id != previous.task_id || current.revision != previous.revision || current.source_serial < previous.source_serial || current.barrier < previous.barrier { return Err(MeasurementError("history source changed")); }
        }
        if self.measurement_history.as_ref().is_some_and(|p| p.retry) {
            if self.service.pending_tickets().any(|t| t.method == CodeMethod::HistoryRead && same_target(&t.target,&self.target())) { return Ok(None); }
            if self.cache.active_task_id()!=Some("fixture-history") || self.cache.active().is_none_or(|c|c.messages.len()!=500 || c.total!=10000) { return Err(MeasurementError("invalidated history retry owner changed")); }
            self.measurement_pre_enqueue_refused = false;
            self.load_page(PageKind::Prepend);
            let tickets:Vec<_>=self.service.pending_tickets().filter(|t|t.method==CodeMethod::HistoryRead && same_target(&t.target,&self.target())).cloned().collect();
            if tickets.is_empty() && self.measurement_pre_enqueue_refused { return Ok(None); }
            if tickets.len()!=1 || !self.state.contains_pending(&tickets[0].id) { return Err(MeasurementError("history retry admission failed")); }
            let p=self.measurement_history.as_mut().unwrap(); p.ticket=tickets[0].clone(); p.retry=false; p.source=current.clone();
            return Ok(None);
        }
        if self.measurement_history.as_ref().is_some_and(|p| p.paint.is_some()) {
            if self.measurement_history.as_ref().is_some_and(|p| !p.completion_barrier) {
                self.measurement_history.as_mut().unwrap().completion_barrier=true;
                self.measurement_force_history_barrier()?;
                return Ok(None);
            }
            Ok(self.measurement_history.take().and_then(|p| p.paint))
        } else { Ok(None) }
    }
    /// Ask the actual retained view to paint after its source guard recovers.
    /// This schedules no receipt: the normal visible/anchor paint hook still
    /// checks the live guard, exact page and selection before recording facts.
    pub(crate) fn measurement_request_history_repaint(&self, cx: &mut Context<Self>) -> bool {
        let needed = self.measurement_history.as_ref().is_some_and(|page| {
            page.applied && !page.failed && !page.retry && page.paint.is_none()
                && self.measurement_history_checked == Some(self.measurement_history_generation)
                && self.close_request.is_none() && !self.state.has_unknown()
        });
        if needed { cx.notify(); }
        needed
    }
    fn measurement_history_painted(&mut self, layout_epoch: u64) {
        let Some(p) = self.measurement_history.as_ref() else { return; };
        if !p.applied || p.failed || p.retry || p.paint.is_some() || self.measurement_history_checked != Some(self.measurement_history_generation) || self.tab != "history" || self.close_request.is_some()
            || self.state.has_unknown() || self.state.generation != p.owner.generation
            || self.state.selection_epoch != p.owner.selection_epoch || self.cache.active_task_id() != Some("fixture-history") { return; }
        let Some(chat) = self.cache.active() else { return; };
        if chat.total != 10000 || chat.messages.len() != 600 { return; }
        let position = self.list.logical_scroll_top();
        let Some(anchor) = chat.messages.get(position.item_ix) else { return; };
        let offset = f32::from(position.offset_in_item);
        if anchor.key != p.anchor || !offset.is_finite() || ((offset * 1000.).round() as i64 - p.anchor_offset_milli_px).abs() > 1000 { return; }
        let ids: Vec<_> = chat.messages.iter().map(|m| m.key.message_id.clone()).collect();
        let unique: std::collections::BTreeSet<_> = ids.iter().cloned().collect();
        let added: Vec<_> = ids.iter().filter(|id| !p.before_ids.contains(*id)).collect();
        if unique.len() != 600 || added.len() != 100 || ids[0] == p.before_first { return; }
        let Ok(bytes) = serde_json::to_vec(&added) else { return; };
        let facts = CodeHistoryFacts { action_id:p.action_id.clone(), owner:p.owner.clone(), ticket:p.ticket.clone(), baseline_revision:p.baseline_revision, revision:self.state.revision.0, before_first:p.before_first.clone(), after_first:ids[0].clone(), removed_sha256:p.removed_sha256.clone(), added_sha256:crate::continuation_measurement_contract::digest(&bytes), anchor_id:p.anchor.message_id.clone(), anchor_offset_milli_px:p.anchor_offset_milli_px, layout_epoch, removed_count:100, added_count:added.len(), loaded_count:ids.len(), total:chat.total };
        self.measurement_history.as_mut().unwrap().paint = Some(facts);
    }
    fn invalidate_history(&mut self, code_event: bool) {
        if self.measurement_history_preparing {
            match self.measurement_history_generation.checked_add(1) { Some(next)=>self.measurement_history_generation=next, None=>self.measurement_history_guard_failed=true }
            self.measurement_history_checked=None;
            // A mutation receipt is not a source Code-event proof. It needs
            // a fresh observe/ACK even when its numeric revision is unchanged.
            if !code_event { self.measurement_history_forced_generation=self.measurement_history_generation; }
            // A delivered event can prove the already painted page is unchanged
            // while its final observation is in flight. Preserve that page
            // without treating the event as the required post-paint ACK.
            let awaiting_painted_page_ack = code_event
                && self.measurement_history.as_ref().is_some_and(|page| page.completion_barrier && page.paint.is_some())
                && self.measurement_history_forced_generation > self.measurement_history_acknowledged_forced;
            let unchanged_during_ack = awaiting_painted_page_ack
                && self.service.measurement_history_causal_snapshot().ok().flatten().is_some_and(|current| {
                    self.measurement_history_guard.as_ref().is_some_and(|prior| Self::measurement_causal_page_unchanged(prior, &current, self.state.revision.0))
                });
            if code_event && (unchanged_during_ack || self.measurement_try_causal_history()) {
                // The causal lease covers only the fixed history task. Every
                // other cached task still receives the ordinary resync fence.
                self.cache.apply_invalidation_with_unchanged_task(&self.state.generation, &musebench_core::protocol::Invalidation { revision:self.state.revision, changed_task_ids:vec![], resync:true }, "fixture-history");
                if self.cache.active_task_id()!=Some("fixture-history") { self.history_refresh_needed=true; }
                return;
            }
            if let Some(p) = &mut self.measurement_history { if !p.applied { p.retry=true; } p.paint=None; p.completion_barrier=false; }
        }
        // Code's shared invalidation is a latest-revision signal. Resync all
        // eight bounded cache entries; old page/body tickets cannot be reused.
        self.cache.apply_invalidation(
            &self.state.generation,
            &musebench_core::protocol::Invalidation {
                revision: self.state.revision,
                changed_task_ids: vec![],
                resync: true,
            },
        );
        self.history_refresh_needed = true;
    }
    fn refresh_history(&mut self) {
        if !self.history_refresh_needed || self.close_request.is_some() || !self.service.is_ready()
        {
            return;
        }
        if self.cache.active_task_id().is_none() {
            self.history_refresh_needed = false;
            return;
        }
        if self.measurement_history_preparing && self.cache.active_task_id()==Some("fixture-history") {
            if !self.measurement_history_guard_ready().unwrap_or(false) { return; }
            if self.cache.active().is_some_and(|c| !c.messages.is_empty()) { self.history_refresh_needed=false; return; }
        }
        if self.service.pending_tickets().any(|t| {
            t.method == CodeMethod::CodeSnapshot
                || (t.method == CodeMethod::HistoryRead && same_target(&t.target, &self.target()))
        }) {
            return;
        }
        self.load_page(PageKind::Latest);
        // One outstanding page represents any number of coalesced source
        // changes. Capacity rejection retains the flag for a later admission.
        if self
            .service
            .pending_tickets()
            .any(|t| t.method == CodeMethod::HistoryRead && same_target(&t.target, &self.target()))
        {
            self.history_refresh_needed = false;
        }
    }
    fn load_body(&mut self, key: &MessageKey) {
        if self
            .meta
            .values()
            .any(|m| matches!(m,ReadMeta::Body(t) if &t.key==key))
        {
            return;
        }
        let cursor = self
            .cache
            .active()
            .and_then(|c| c.messages.iter().find(|m| &m.key == key))
            .and_then(|m| m.body.as_ref())
            .and_then(|b| b.next_cursor.clone());
        if let Ok(ticket) = self.cache.begin_body(key, cursor.clone()) {
            self.send(
                CodeOperation::MessageTextRead(MessageTextReadParams {
                    body_ref: ticket.body_ref.clone(),
                    cursor,
                }),
                self.target(),
                Some(ReadMeta::Body(ticket)),
            );
        }
    }
    fn sync_list(&self, old: &[Arc<MessageModel>]) {
        let Some(chat) = self.cache.active() else {
            return;
        };
        let new = &chat.messages;
        let position = self.list.logical_scroll_top();
        let anchor = old.get(position.item_ix).map(|m| &m.key);
        let prefix = old
            .iter()
            .zip(new)
            .take_while(|(a, b)| Arc::ptr_eq(a, b))
            .count();
        let suffix = old[prefix..]
            .iter()
            .rev()
            .zip(new[prefix..].iter().rev())
            .take_while(|(a, b)| Arc::ptr_eq(a, b))
            .count();
        if prefix + suffix != old.len() || prefix + suffix != new.len() {
            self.list
                .splice(prefix..old.len() - suffix, new.len() - prefix - suffix);
            if let Some(item_ix) = anchor.and_then(|key| new.iter().position(|m| &m.key == key)) {
                self.list.scroll_to(ListOffset {
                    item_ix,
                    offset_in_item: position.offset_in_item,
                });
            }
        }
    }
    fn search_history(&mut self, direction: CodeHistoryFindParamsDirection) {
        if self.archive.is_some() {
            self.status="Search imported history through the chat library; archive reads preserve the selected draft.".into();
            return;
        }
        if let Ok(ticket) = self.find.begin(direction) {
            self.send(
                CodeOperation::CodeHistoryFind(ticket.params.clone()),
                self.target(),
                Some(ReadMeta::Find(ticket)),
            );
        }
    }
    fn search_library(&mut self, cursor: Option<String>, cx: &App) {
        self.library_serial += 1;
        let serial = self.library_serial;
        self.send(
            CodeOperation::CodeChatsSearch(CodeChatsSearchParams {
                query: self.search.read(cx).value().to_string(),
                include_archived: true,
                cursor,
                page_size: Some(50),
            }),
            self.target(),
            Some(ReadMeta::Library(serial)),
        );
    }
    fn inspect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(composer) = self.composer() else {
            return;
        };
        if !composer.update(cx, |c, cx| c.capture(window, cx)) {
            return;
        }
        let draft = composer.read(cx).model.draft.clone();
        self.inspection_serial += 1;
        self.send(
            CodeOperation::CodeContextInspect(CodeContextInspectParams {
                project_id: draft.owner.project_id,
                task_id: draft.owner.task_id,
                text: draft.text,
                files: draft.files,
                annotations: Some(draft.annotations),
            }),
            self.target(),
            Some(ReadMeta::Inspection(self.inspection_serial)),
        );
    }
    fn draft_operation(
        &mut self,
        operation: CodeOperation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(composer) = self.composer() else {
            return;
        };
        if !composer.update(cx, |c, cx| {
            c.capture(window, cx) && c.model.can_begin().is_ok()
        }) {
            self.status =
                "Finish composition and review outstanding draft operations first.".into();
            return;
        }
        let method = operation.method();
        if !self.allowed(method) {
            self.status = "This operation is unavailable in the owned host.".into();
            return;
        }
        let measured = method == CodeMethod::CodeDraftSave
            && self
                .measurement_save
                .as_ref()
                .is_some_and(CodeSaveMeasurement::awaiting_admission);
        if measured {
            if let CodeOperation::CodeDraftSave(request) = &operation {
                if let Err(error) = self
                    .measurement_save
                    .as_mut()
                    .unwrap()
                    .freeze_request(request.clone())
                {
                    self.measurement_fail(error.0);
                    return;
                }
            }
        }
        if let Some(id) = self.send(operation, self.target(), None) {
            let tracked = composer.update(cx, |c, _| c.model.begin(&id, method).is_ok());
            if measured {
                let ticket = self
                    .service
                    .pending_tickets()
                    .find(|ticket| ticket.id == id)
                    .cloned();
                if !tracked {
                    self.measurement_fail("admitted save composer tracking failed");
                } else if let Some(ticket) = ticket {
                    let _ = self.measurement_save.as_mut().unwrap().admit_save(ticket);
                } else {
                    self.measurement_fail("admitted save ticket disappeared");
                }
            }
        } else if measured && !self.measurement_pre_enqueue_refused {
            self.measurement_fail("explicit save admission failed");
        }
    }
    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(composer) = self.composer() else {
            return;
        };
        if !composer.update(cx, |c, cx| c.capture(window, cx)) {
            return;
        }
        let draft = composer.read(cx).model.draft.clone();
        self.draft_operation(CodeOperation::CodeDraftSave(draft), window, cx);
    }
    fn save_owner(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(composer) = self.composers.get(key).cloned() else {
            return true;
        };
        if !composer.update(cx, |c, cx| c.capture(window, cx)) {
            return false;
        }
        let c = composer.read(cx);
        if !c.model.is_dirty() {
            return true;
        }
        if c.model.shelf.is_none() || c.model.can_begin().is_err() {
            return c.model.is_unknown() || matches!(c.model.state, DraftSaveState::Conflict);
        }
        if !self.allowed_for(
            CodeMethod::CodeDraftSave,
            &Some(c.model.draft.owner.clone()),
        ) {
            return false;
        }
        let draft = c.model.draft.clone();
        let target = Some(draft.owner.clone());
        let measured = self
            .measurement_draft
            .as_ref()
            .is_some_and(|m| m.persistence.awaiting_admission())
            && self
                .measurement_draft_composer
                .as_ref()
                .is_some_and(|c| c.entity_id() == composer.entity_id());
        // A later coalesced edit invalidates measurement while ordinary autosave
        // still preserves that actual user buffer. It is never relabeled.
        let measured = measured
            && self
                .measurement_draft
                .as_mut()
                .unwrap()
                .prepare_autosave(&draft)
                .is_ok();
        #[cfg(test)]
        let measured_request = draft.clone();
        // A local eligibility check can return before send_admitted touches this flag.
        self.measurement_pre_enqueue_refused = false;
        if let Some(id) = self.send(CodeOperation::CodeDraftSave(draft), target, None) {
            #[cfg(test)]
            self.draft_red_trace_autosave(&id, measured_request);
            let tracked = composer.update(cx, |c, _| {
                c.model.begin(&id, CodeMethod::CodeDraftSave).is_ok()
            });
            if measured {
                let ticket = self.service.pending_tickets().find(|t| t.id == id).cloned();
                let m = &mut self.measurement_draft.as_mut().unwrap().persistence;
                if !tracked {
                    let _ = m.fail::<()>("admitted autosave composer tracking failed");
                    return true; // Do not automatically replace an admitted, unjoined operation.
                } else if let Some(ticket) = ticket {
                    if m.admit_save(ticket).is_err() {
                        return true;
                    }
                } else {
                    let _ = m.fail::<()>("admitted autosave ticket disappeared");
                    return true;
                }
            }
        } else if measured && !self.measurement_pre_enqueue_refused {
            let _ = self
                .measurement_draft
                .as_mut()
                .unwrap()
                .persistence
                .fail::<()>("autosave admission failed");
            return true;
        }
        // Keep a definitely unqueued save due. The next poll checks the same
        // frozen payload and original deadline before attempting admission.
        false
    }
    fn park(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(c) = self.composer() else {
            return;
        };
        if !c.update(cx, |c, cx| c.capture(window, cx)) {
            return;
        }
        let draft = c.read(cx).model.draft.clone();
        let expected = c.read(cx).model.expected();
        if c.read(cx).model.is_dirty() {
            self.status = "Save the complete draft before parking it.".into();
            return;
        }
        self.draft_operation(
            CodeOperation::CodePromptsPark(CodePromptsParkParams {
                project_id: draft.owner.project_id,
                task_id: draft.owner.task_id,
                expected,
            }),
            window,
            cx,
        );
    }
    fn restore(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(c) = self.composer() else {
            return;
        };
        if !c.update(cx, |c, cx| c.capture(window, cx)) {
            return;
        }
        if c.read(cx).model.is_dirty() {
            self.status =
                "Save the current draft before restoring; the shelf preserves both prompts.".into();
            return;
        }
        let draft = c.read(cx).model.draft.clone();
        let expected = c.read(cx).model.expected();
        self.draft_operation(
            CodeOperation::CodePromptsRestore(CodePromptsRestoreParams {
                project_id: draft.owner.project_id,
                task_id: draft.owner.task_id,
                id,
                expected,
            }),
            window,
            cx,
        );
    }
    fn transfer(&mut self, target_task_id: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(c) = self.composer() else {
            return;
        };
        if !c.update(cx, |c, cx| c.capture(window, cx)) || c.read(cx).model.is_dirty() {
            self.status = "Save the new-chat draft before transferring.".into();
            return;
        }
        let owner = c.read(cx).model.draft.owner.clone();
        if owner.task_id.is_some() {
            return;
        }
        self.draft_operation(
            CodeOperation::CodeDraftTransfer(CodeDraftTransferParams {
                project_id: owner.project_id,
                task_id: None,
                target_task_id,
                expected: c.read(cx).model.expected(),
            }),
            window,
            cx,
        );
    }
    fn send_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(c) = self.composer() else {
            return;
        };
        if !c.update(cx, |c, cx| c.capture(window, cx)) {
            return;
        }
        let d = c.read(cx).model.draft.clone();
        let Some(target) = self.target() else {
            return;
        };
        self.draft_operation(
            CodeOperation::CodeMessageSend(CodeMessageSendParams {
                target,
                expected: self.expected(),
                text: d.text,
                mode: Some(d.mode),
                files: Some(d.files),
                images: Some(d.images),
                annotations: Some(d.annotations),
            }),
            window,
            cx,
        );
    }
    pub fn set_picker_grants(
        &mut self,
        generation: &str,
        target: &Target,
        image: Option<(String, String)>,
        conversation: Option<String>,
    ) -> bool {
        if generation != self.state.generation
            || !same_target(&Some(target.clone()), &self.target())
            || self.close_request.is_some()
        {
            return false;
        }
        self.image_grant = image;
        self.import_grant = conversation;
        true
    }
    #[allow(
        dead_code,
        reason = "Retained annotation grant entrypoint; annotation picker integration is not accepted"
    )]
    pub fn set_annotation_grant(
        &mut self,
        generation: &str,
        target: &Target,
        annotation: CodeContextInspectParamsAnnotationsItem,
    ) -> bool {
        if generation != self.state.generation
            || !same_target(&Some(target.clone()), &self.target())
            || self.close_request.is_some()
        {
            return false;
        }
        self.annotation_grant = Some(annotation);
        true
    }
    fn attach_image(&mut self, cx: &App) {
        if !self.allowed(CodeMethod::CodeImageImport) {
            return;
        }
        let (Some(owner), Some((asset_capability, name))) =
            (self.target(), self.image_grant.clone())
        else {
            return;
        };
        if self
            .send_platform(
                CodeOperation::CodeImageImport(CodeImageImportParams {
                    owner: owner.clone(),
                    asset_capability,
                    name,
                }),
                Some(owner),
                cx,
            )
            .is_some()
        {
            self.image_grant = None;
        }
    }
    fn prepare_import(&mut self, cx: &App) {
        if !self.allowed(CodeMethod::CodeImportPrepare) {
            return;
        }
        let (Some(target), Some(source_capability)) = (self.target(), self.import_grant.clone())
        else {
            return;
        };
        if self
            .send_platform(
                CodeOperation::CodeImportPrepare(CodeImportPrepareParams {
                    target: target.clone(),
                    expected: self.expected(),
                    source_capability,
                }),
                Some(target),
                cx,
            )
            .is_some()
        {
            self.import_grant = None;
        }
    }
    fn read_import(&mut self, token: String, id: String, before: Option<String>) {
        self.import_serial += 1;
        self.import_selection = Some((token.clone(), id.clone()));
        self.send(
            CodeOperation::CodeImportRead(CodeImportReadParams {
                token: token.clone(),
                id,
                before,
                message_id: None,
                offset: None,
                limit: Some(20),
            }),
            self.target(),
            Some(ReadMeta::Import(token, self.import_serial)),
        );
    }
    fn preview_image(&mut self, image: CodeDraftSaveParamsImagesItem) {
        let Some(owner) = self.target() else {
            return;
        };
        self.image_serial += 1;
        self.image_bytes.clear();
        self.image_expected_offset = 0;
        self.image_hash = None;
        self.preview = None;
        let source = image.annotation.as_ref().map(|a| CodeDraftSaveParamsImagesItem {
            id: a.source.id.clone(), name: a.source.name.clone(), mime: a.source.mime.clone(),
            bytes: a.source.bytes, annotation: None,
        }).unwrap_or_else(|| image.clone());
        self.send(
            CodeOperation::CodeImageRead(CodeImageReadParams {
                project_id: owner.project_id, image: source.clone(), cursor: None,
            }),
            self.target(),
            Some(ReadMeta::Image(image, source, self.image_serial)),
        );
    }
    fn begin_annotation_apply(
        &mut self,
        key: String,
        rendered: Arc<RenderImage>,
        cx: &mut Context<Self>,
    ) {
        if self.annotation_pending.is_some()
            || self.close_request.is_some()
            || self.state.has_unknown()
        {
            return;
        }
        let Some((image, _)) = self.preview.clone() else {
            return;
        };
        let Some(composer) = self.composer() else {
            return;
        };
        let Some(session) = self.annotation_sessions.get(&key) else {
            return;
        };
        let snapshot = session.image_snapshot.clone();
        let marks = session.editor.marks.clone();
        if session.editor.pending.is_some()
            || serde_json::to_string(&image).ok().as_deref() != Some(snapshot.as_str())
            || !composer
                .read(cx)
                .model
                .draft
                .images
                .iter()
                .any(|item| serde_json::to_string(item).ok().as_deref() == Some(snapshot.as_str()))
        {
            self.status = "The image or draft changed; annotations retained for review.".into();
            return;
        }
        let source = image
            .annotation
            .as_ref()
            .map(|a| a.source.clone())
            .unwrap_or_else(|| CodeDraftSaveParamsImagesItemAnnotationSource {
                id: image.id.clone(),
                name: image.name.clone(),
                mime: image.mime.clone(),
                bytes: image.bytes,
            });
        if marks.is_empty() {
            let replacement = CodeDraftSaveParamsImagesItem {
                id: source.id,
                name: source.name,
                mime: source.mime,
                bytes: source.bytes,
                annotation: None,
            };
            let mut applied = false;
            composer.update(cx, |c, cx| {
                let mut draft = c.model.draft.clone();
                if let Some(index) = draft.images.iter().position(|item| {
                    serde_json::to_string(item).ok().as_deref() == Some(snapshot.as_str())
                }) {
                    if !draft
                        .images
                        .iter()
                        .enumerate()
                        .any(|(i, item)| i != index && item.id == replacement.id)
                    {
                        draft.images[index] = replacement;
                        applied = c.model.edit_payload(draft).is_ok();
                    }
                }
                cx.notify();
            });
            if applied {
                self.annotation_sessions.remove(&key);
                self.preview = None;
                if let Some(target) = self.target() {
                    self.draft_due.insert(
                        owner_key(&target),
                        Instant::now() + Duration::from_millis(250),
                    );
                }
            } else {
                self.status = "Could not apply annotations; local edits retained.".into();
            }
            return;
        }
        if composer.read(cx).has_unsaved_buffer(cx)
            || composer.read(cx).model.can_begin().is_err()
            || !self.allowed(CodeMethod::CodeImageImport)
        {
            self.status =
                "Wait for the current draft to save before applying image annotations.".into();
            return;
        }
        let dimensions = rendered.size(0);
        let width = dimensions.width.0;
        let height = dimensions.height.0;
        if width <= 0 || height <= 0 || (width as u64) * (height as u64) > 16_000_000 {
            self.status = "Image is too large to annotate; edits retained.".into();
            return;
        }
        let Some(bytes) = rendered.as_bytes(0).map(|bytes| bytes.to_vec()) else {
            return;
        };
        if self
            .platform
            .as_mut()
            .and_then(CodePlatformUi::next_action)
            .is_none()
        {
            self.status = "Another file action is pending; annotations retained.".into();
            return;
        }
        let Some(binding) = self.platform_binding(cx) else {
            return;
        };
        let started = self.platform.as_mut().is_some_and(|platform| {
            platform.stage_generated_image(
                binding.clone(),
                width as u32,
                height as u32,
                bytes,
                marks.clone(),
            )
        });
        if started {
            self.annotation_pending = Some(AnnotationPending {
                key,
                image_snapshot: snapshot,
                source,
                marks,
                binding,
                request_id: None,
                generated_receipt: None,
            });
        } else {
            self.status = "Image annotation staging unavailable; edits retained.".into();
        }
    }
    fn edit_attachment(
        &mut self,
        edit: impl FnOnce(&mut CodeDraftSaveParams),
        cx: &mut Context<Self>,
    ) {
        if let Some(composer) = self.composer() {
            composer.update(cx, |c, cx| {
                if c.closing {
                    return;
                }
                let mut draft = c.model.draft.clone();
                edit(&mut draft);
                if c.model.edit_payload(draft).is_err() {
                    c.error = Some("Attachment limit reached; current draft retained.".into());
                }
                cx.notify();
            });
            self.inspection_serial += 1;
            self.context.inspection = None;
            if let Some(target) = self.target() {
                self.draft_due.insert(
                    owner_key(&target),
                    Instant::now() + Duration::from_millis(250),
                );
            }
        }
    }
    fn poll(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.prune_shelf_applied();
        // Validation methods retain their measurement failure in the owner.
        // Capture can also fail before a persistence owner exists.
        let save_validation = self.measurement_validate_save(cx);
        let select_validation = self.measurement_validate_select();
        let draft_capture = self.measurement_capture_draft_input(window, cx);
        if let Some(error) = [save_validation.err(), select_validation.err(), draft_capture.err()].into_iter().flatten().next() {
            let status = format!("Code measurement unavailable: {}", error.0);
            if self.status != status {
                self.status = status;
                cx.notify();
            }
        }
        self.poll_platform(window, cx);
        if self.close_request.is_none() {
            let due: Vec<_> = self
                .draft_due
                .iter()
                .filter(|(_, at)| **at <= Instant::now())
                .map(|(key, _)| key.clone())
                .collect();
            for key in due {
                if self.save_owner(&key, window, cx) {
                    self.draft_due.remove(&key);
                }
            }
        }
        if !self.started && self.service.is_closed() && self.close_request.is_none() {
            let status =
                "Owned Code host closed before it became ready; this session is unavailable.";
            if self.status != status {
                self.status = status.into();
                cx.notify();
            }
            return;
        }
        if !self.started && self.service.is_ready() && self.close_request.is_none() {
            // Retry the initial snapshot only when the host definitely refused
            // it before enqueue. Ambiguous or admitted requests stay fenced.
            self.measurement_pre_enqueue_refused = false;
            let admitted = self.refresh();
            self.started = admitted || !self.measurement_pre_enqueue_refused;
        }
        #[cfg(test)]
        let held_snapshot = self.closure_held_service_snapshot();
        #[cfg(test)]
        let events = self.service.poll_holding_for_test(held_snapshot.as_deref());
        #[cfg(not(test))]
        let events = self.service.poll();
        #[cfg(test)]
        let events = self.closure_gate_events(events);
        if events.is_empty() {
            // A refused refresh produced no event. Retain and retry that real
            // work before permitting the measured causal child to proceed.
            if self.refresh_needed && self.close_request.is_none() {
                self.refresh();
            }
            self.measurement_try_read();
            self.measurement_try_select_snapshot();
            self.refresh_history();
            self.try_acknowledgment();
            return;
        }
        for event in events {
            let before = self.target();
            let completion = match &event {
                CodeEvent::Completed { ticket, result } => Some((ticket.clone(), result.clone())),
                _ => None,
            };
            #[cfg(test)]
            self.select_red_trace_event(&event);
            #[cfg(test)]
            self.draft_red_trace_event(&event);
            let invalidation = match &event {
                CodeEvent::Invalidated { revision, .. } => Some(*revision),
                _ => None,
            };
            let applied = self.state.apply(event);
            if let Some((ticket, result)) = &completion {
                self.complete_refresh(ticket, result, applied.is_ok());
                if applied.is_ok() {
                    if let Ok(response) = result {
                        if response.error.is_none() {
                            if let Some(CodeResult::CodeSnapshot(CodeData::Inline(snapshot))) =
                                &response.result
                            {
                                self.queue_acknowledgment(snapshot.revision);
                            }
                        }
                    }
                }
                if self.complete_acknowledgment(ticket, result, applied.is_ok()) {
                    if applied.is_ok() {
                        if let Some((ticket, Ok(response))) = completion {
                            if response.error.is_none() {
                                self.deliver(ticket, response.result, None, before, window, cx);
                            }
                        }
                    }
                    continue;
                }
            }
            if let Err(error) = applied {
                if let Some((ticket, _)) = &completion {
                    if self.measurement_draft.as_ref().is_some_and(|m| {
                        m.persistence.owns(Self::measurement_original(
                            ticket,
                            self.meta.get(&ticket.id),
                        ))
                    }) {
                        let _ = self
                            .measurement_draft
                            .as_mut()
                            .unwrap()
                            .persistence
                            .fail::<()>(match error {
                                CodeStateError::StaleGeneration => "autosave response state stale generation",
                                CodeStateError::StaleSelection => "autosave response state stale selection",
                                CodeStateError::InvalidResponse => "autosave response state invalid",
                                _ => "autosave response state tracking failed",
                            });
                    }
                }
                if let Some((ticket, _)) = &completion {
                    if self.measurement_select.as_ref().is_some_and(|m| {
                        m.owns(Self::measurement_original(
                            ticket,
                            self.meta.get(&ticket.id),
                        ))
                    }) {
                        let _ = self
                            .measurement_select
                            .as_mut()
                            .unwrap()
                            .fail::<()>("selection response state tracking failed");
                    }
                }
                if completion.as_ref().is_some_and(|(ticket, _)| {
                    self.measurement_save.as_ref().is_some_and(|m| {
                        m.owns(Self::measurement_original(
                            ticket,
                            self.meta.get(&ticket.id),
                        ))
                    })
                }) {
                    self.measurement_fail(match error {
                        CodeStateError::StaleGeneration => "save response state stale generation",
                        CodeStateError::StaleSelection => "save response state stale selection",
                        CodeStateError::InvalidResponse => "save response state invalid",
                        _ => "save response state tracking failed",
                    });
                }
                // These reads finish one captured owner's exact revision lookup.
                let owned_read = matches!(error, CodeStateError::StaleSelection)
                    && completion.as_ref().is_some_and(|(ticket, _)| {
                        ticket.generation == self.state.generation
                            && (ticket.method == CodeMethod::CodePromptsRead
                                || matches!(self.meta.get(&ticket.id), Some(ReadMeta::Content(_))))
                    });
                if !owned_read {
                    if let Some((ticket, _)) = completion {
                        self.meta.remove(&ticket.id);
                    }
                    continue;
                }
            }
            if let Some(revision) = invalidation {
                self.require_refresh();
                self.queue_acknowledgment(revision);
                #[cfg(test)]
                self.closure_refresh_diagnostic("actual-invalidation", None, None);
                self.invalidate_history(true);
            }
            let Some((ticket, result)) = completion else {
                continue;
            };
            let meta = self.meta.remove(&ticket.id);
            let composer = ticket
                .target
                .as_ref()
                .and_then(|t| self.composers.get(&owner_key(t)))
                .cloned();
            let response = match result {
                Ok(response) => response,
                Err(failure) => {
                    self.measurement_fail_owned(
                        &ticket,
                        meta.as_ref(),
                        match failure {
                            CodeFailure::Rejected => "save source request rejected",
                            CodeFailure::Conflict => "save source request conflict",
                            CodeFailure::Stale => "save source request stale",
                            CodeFailure::Disconnected => "save source request disconnected",
                            CodeFailure::Unknown => "save source request unknown",
                        },
                    );
                    if let Some(platform) = &mut self.platform {
                        let outcome = if matches!(
                            failure,
                            CodeFailure::Unknown | CodeFailure::Disconnected
                        ) {
                            CodeOutcome::Unknown
                        } else {
                            CodeOutcome::Rejected
                        };
                        platform.source_receipt(&ticket.id, ticket.method, &outcome);
                    }
                    if let Some(c) = composer {
                        c.update(cx, |c, cx| {
                            if ticket.method.is_mutation() {
                                if matches!(
                                    failure,
                                    CodeFailure::Unknown | CodeFailure::Disconnected
                                ) {
                                    let _ = c.model.mark_unknown(&ticket.id);
                                } else {
                                    let _ = c.model.reject(
                                        &ticket.id,
                                        matches!(
                                            failure,
                                            CodeFailure::Conflict | CodeFailure::Stale
                                        ),
                                    );
                                }
                            }
                            cx.notify();
                        });
                    }
                    if self.annotation_pending.as_ref().is_some_and(|pending| pending.request_id.as_deref() == Some(ticket.id.as_str())) { self.annotation_pending = None; }
                    self.status = format!(
                        "Code request {:?}; retained drafts and attachments require review.",
                        failure
                    );
                    continue;
                }
            };
            if let Some(error) = &response.error {
                self.measurement_fail_owned(
                    &ticket,
                    meta.as_ref(),
                    match &error.code {
                        CodeErrorCode::Invalid => "save source returned invalid",
                        CodeErrorCode::Stale => "save source request stale",
                        CodeErrorCode::Conflict => "save source request conflict",
                        CodeErrorCode::Unavailable => "save source returned unavailable",
                        CodeErrorCode::Denied => "save source returned denied",
                        CodeErrorCode::Unknown => "save source request unknown",
                        CodeErrorCode::Capacity => "save source returned capacity",
                    },
                );
                if let Some(platform) = &mut self.platform {
                    platform.source_receipt(&ticket.id, ticket.method, &CodeOutcome::Rejected);
                }
                if self.annotation_pending.as_ref().is_some_and(|pending| pending.request_id.as_deref() == Some(ticket.id.as_str())) { self.annotation_pending = None; }
                self.status = error.message.clone();
                if let Some(c) = &composer {
                    c.update(cx, |c, _| {
                        let _ = c.model.reject(
                            &ticket.id,
                            matches!(error.code, CodeErrorCode::Conflict | CodeErrorCode::Stale),
                        );
                    });
                }
                continue;
            }
            if let Some(identity) = response
                .result
                .as_ref()
                .and_then(CodeResult::mutation_identity)
            {
                self.status = format!("{}: {:?}", identity.method.as_str(), identity.outcome);
                self.require_refresh();
                #[cfg(test)]
                self.closure_refresh_diagnostic("actual-mutation-receipt", Some(&ticket), None);
                self.invalidate_history(false);
            }
            self.deliver(ticket, response.result, meta, before, window, cx);
        }
        self.measurement_try_select_snapshot();
        if self.refresh_needed && self.close_request.is_none() {
            self.refresh();
        }
        self.measurement_try_read();
        self.refresh_history();
        self.try_acknowledgment();
        cx.notify();
    }
    fn deliver(
        &mut self,
        ticket: CodeTicket,
        result: Option<CodeResult>,
        meta: Option<ReadMeta>,
        before: Option<Target>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let _ = self.measurement_validate_save(cx);
        let _ = self.measurement_validate_draft(cx);
        #[cfg(test)]
        self.closure_trace_resolved(&ticket, result.as_ref(), meta.as_ref());
        if matches!(&meta, Some(ReadMeta::Content(_)))
            && !matches!(
                &result,
                Some(CodeResult::MessageTextRead(CodeData::Inline(
                    CodeTextChunk::Content(_)
                )))
            )
        {
            self.measurement_fail_owned(&ticket, meta.as_ref(), "save content result malformed");
        }
        if ticket.generation != self.state.generation {
            self.measurement_fail_owned(&ticket, meta.as_ref(), "save response generation changed");
            return;
        }
        if !ticket.method.is_mutation()
            && !matches!(
                ticket.method,
                CodeMethod::CodeSnapshot
                    | CodeMethod::CodePromptsRead
                    | CodeMethod::MessageTextRead
            )
            && (ticket.selection_epoch != self.state.selection_epoch
                || !same_target(&ticket.target, &self.target()))
        {
            return;
        }
        let composer = ticket
            .target
            .as_ref()
            .and_then(|t| self.composers.get(&owner_key(t)))
            .cloned();
        if let Some(value) = result
            .as_ref()
            .filter(|_| {
                !matches!(
                    ticket.method,
                    CodeMethod::CodeSnapshot | CodeMethod::MessageTextRead
                )
            })
            .and_then(|r| serde_json::to_value(r).ok())
        {
            if let Ok(mut document) = CodeContentDocument::new(self.state.generation.clone(), value)
            {
                if document.next_reference().is_some() {
                    self.read_content(DeferredContent {
                        ticket,
                        document,
                        meta,
                        before,
                    });
                    return;
                }
            }
        }
        let accept_platform_image = self
            .platform
            .as_ref()
            .is_none_or(|platform| platform.receipt_accepts_draft(&ticket.id));
        if let Some(identity) = result.as_ref().and_then(CodeResult::mutation_identity) {
            if let Some(platform) = &mut self.platform {
                platform.source_receipt(&ticket.id, ticket.method, identity.outcome);
            }
        }
        match result {
            Some(CodeResult::CodeTaskSelect(receipt)) => {
                if let Some(p) = &mut self.measurement_history_return {
                    if same_shelf_applied(&p.ticket, &ticket) {
                        p.applied = receipt.operation_id == ticket.id && receipt.method == CodeMethod::CodeTaskSelect
                            && matches!(receipt.outcome, CodeOutcome::Applied) && receipt.error.is_none()
                            && matches!(&receipt.value, Some(CodeData::Inline(v)) if v.project_id == p.target.project_id && Some(&v.task_id) == p.target.task_id.as_ref());
                        p.failed = !p.applied;
                    }
                }
                if let Some(m) = &mut self.measurement_select {
                    let _ = m.applied(&ticket, &receipt);
                }
            }
            Some(CodeResult::CodeSnapshot(snapshot)) => {
                if let Some(m) = &mut self.measurement_select {
                    if let CodeData::Inline(snapshot) = &snapshot {
                        let parent = match &meta {
                            Some(ReadMeta::SelectSnapshot(p)) => Some(p),
                            _ => None,
                        };
                        let _ = m.snapshot(&ticket, parent, snapshot, self.state.selection_epoch);
                    } else if m.owns(&ticket) {
                        let _ = m.fail::<()>("selection snapshot unresolved");
                    }
                }
                if self.status == "Waiting for the owned Code host." {
                    self.status =
                        "Owned Code controller connected; loading the selected chat and draft."
                            .into();
                }
                if !same_target(&before, &self.target()) {
                    self.activate(window, cx);
                } else if let Some(target) = self.target() {
                    self.read_shelf(target.clone());
                    if target.task_id.is_some() {
                        self.send(
                            CodeOperation::CodeTaskRead(CodeTaskReadParams {
                                target: target.clone(),
                                section: CodeTaskReadParamsSection::Session,
                                cursor: None,
                            }),
                            Some(target),
                            None,
                        );
                    }
                }
            }
            Some(CodeResult::CodePromptsRead(CodeData::Inline(shelf))) => {
                let Some(ReadMeta::Shelf(read)) = meta else {
                    self.measurement_fail_owned(&ticket, None, "save read metadata missing");
                    return;
                };
                if ticket
                    .target
                    .as_ref()
                    .and_then(|t| self.shelf_serial.get(&owner_key(t)))
                    != Some(&read.serial)
                {
                    self.measurement_fail_owned(&ticket, None, "save shelf serial superseded");
                    return;
                }
                let floor = composer
                    .as_ref()
                    .map_or(0, |c| c.read(cx).measurement_layout_epoch());
                if let Some(m) = &mut self.measurement_save {
                    let _ = m.shelf(&ticket, read.serial, read.parent.as_ref(), &shelf, floor);
                }
                if let Some(m) = &mut self.measurement_draft {
                    let _ = m.persistence.shelf(
                        &ticket,
                        read.serial,
                        read.parent.as_ref(),
                        &shelf,
                        floor,
                    );
                }
                let read_preceded_applied = ticket
                    .target
                    .as_ref()
                    .and_then(|target| self.shelf_applied.get(&owner_key(target)))
                    .is_some_and(|latest| {
                        read.after_applied
                            .as_ref()
                            .is_none_or(|before| !same_shelf_applied(before, latest))
                    });
                if let Some(c) = composer {
                    let (read_again, saved_status) = c.update(cx, |c, cx| {
                        let captured = c.capture(window, cx);
                        let loaded = c.model.load_read(shelf, read_preceded_applied);
                        if loaded.is_err() && !c.model.can_review_conflict() {
                            c.error = Some(
                                "Draft content could not be decoded; current buffer retained."
                                    .into(),
                            );
                        } else if captured {
                            c.error = None;
                        }
                        if captured {
                            c.sync(window, cx);
                        }
                        cx.notify();
                        let saved_status = c.model.take_verified_draft_commit().map(|_| c.has_unsaved_buffer(cx));
                        (loaded.unwrap_or(false), saved_status)
                    });
                    if let Some(newer_edits) = saved_status {
                        self.status = if newer_edits {
                            "Earlier draft saved; newer edits remain unsaved."
                        } else {
                            "Draft saved and confirmed."
                        }.into();
                    }
                    if read_again {
                        if let Some(target) = &ticket.target {
                            self.read_shelf(target.clone());
                        }
                    }
                }
                if self.status
                    == "Owned Code controller connected; loading the selected chat and draft."
                    && self.composer().is_some_and(|c| {
                        c.read(cx).model.shelf.is_some() && c.read(cx).error.is_none()
                    })
                {
                    self.status =
                        "Native chat and complete draft loaded from the owned controller.".into();
                }
            }
            Some(CodeResult::CodeDraftSave(receipt)) => {
                if let Some(c) = composer {
                    let applied = matches!(receipt.outcome, CodeOutcome::Applied);
                    let measured = self
                        .measurement_save
                        .as_ref()
                        .is_some_and(|m| m.owns(&ticket));
                    if measured {
                        if let Some(m) = &mut self.measurement_save {
                            let _ = m.applied(&ticket, &receipt);
                        }
                    }
                    let measured_draft = self
                        .measurement_draft
                        .as_ref()
                        .is_some_and(|m| m.persistence.owns(&ticket));
                    if measured_draft {
                        if let Some(m) = &mut self.measurement_draft {
                            let _ = m.persistence.applied(&ticket, &receipt);
                        }
                    }
                    let tracked = c.update(cx, |c, cx| {
                        let tracked = c.model.saved(receipt).is_ok();
                        cx.notify();
                        tracked
                    });
                    if applied && tracked {
                        self.record_shelf_applied(&ticket);
                    }
                    if measured && !tracked {
                        self.measurement_fail("save Applied composer tracking failed");
                    }
                    if measured_draft && !tracked {
                        let _ = self
                            .measurement_draft
                            .as_mut()
                            .unwrap()
                            .persistence
                            .fail::<()>("autosave Applied composer tracking failed");
                    }
                    if applied {
                        if let Some(target) = ticket.target {
                            self.read_shelf(target);
                        }
                    }
                }
            }
            Some(
                CodeResult::CodePromptsPark(receipt)
                | CodeResult::CodePromptsRestore(receipt)
                | CodeResult::CodePromptsRemove(receipt),
            ) => {
                if let Some(c) = composer {
                    c.update(cx, |c, cx| {
                        let captured = c.capture(window, cx);
                        let _ = c.model.apply(receipt);
                        if captured {
                            c.sync(window, cx);
                        }
                        cx.notify();
                    });
                }
            }
            Some(CodeResult::CodeDraftTransfer(receipt)) => {
                if let Some(c) = composer {
                    c.update(cx, |c, cx| {
                        match receipt.outcome {
                            CodeOutcome::Applied => {
                                let _ = c.model.awaiting_authoritative_read(&ticket.id);
                            }
                            CodeOutcome::Unknown => {
                                let _ = c.model.mark_unknown(&ticket.id);
                            }
                            CodeOutcome::Rejected => {
                                let _ = c.model.reject(&ticket.id, true);
                            }
                        }
                        cx.notify();
                    });
                    if let Some(target) = ticket.target {
                        self.read_shelf(target);
                    }
                }
            }
            Some(CodeResult::CodeMessageSend(receipt)) => {
                if let Some(c) = composer {
                    c.update(cx, |c, cx| {
                        match receipt.outcome {
                            CodeOutcome::Applied => {
                                let _ = c.model.awaiting_authoritative_read(&ticket.id);
                            }
                            CodeOutcome::Unknown => {
                                let _ = c.model.mark_unknown(&ticket.id);
                            }
                            CodeOutcome::Rejected => {
                                let _ = c.model.reject(&ticket.id, true);
                            }
                        }
                        cx.notify();
                    });
                    if let Some(target) = ticket.target {
                        self.read_shelf(target);
                    }
                }
            }
            Some(CodeResult::CodeTaskRead(CodeData::Inline(page))) => {
                let _ = self.context.apply(&ticket, page);
            }
            Some(CodeResult::CodeContextInspect(CodeData::Inline(context))) => {
                if matches!(meta,Some(ReadMeta::Inspection(serial))if serial==self.inspection_serial)
                {
                    self.context.inspection = Some(context);
                }
            }
            Some(CodeResult::CodeHistoryFind(CodeData::Inline(result))) => {
                if let Some(ReadMeta::Find(find)) = meta {
                    if self.find.apply(&find, result).is_ok() {
                        self.jump = self
                            .find
                            .result
                            .as_ref()
                            .and_then(|r| r.hit.as_ref())
                            .map(|h| h.message_id.clone());
                        self.jump_to_result();
                    }
                }
            }
            Some(CodeResult::CodeChatsSearch(CodeData::Inline(page))) => {
                if matches!(meta,Some(ReadMeta::Library(serial))if serial==self.library_serial) {
                    self.library = Some(page);
                }
            }
            Some(CodeResult::HistoryRead(CodeData::Inline(page))) => {
                if let Some(ReadMeta::Page(page_ticket, task_id)) = meta {
                    let old = self
                        .cache
                        .active()
                        .map_or_else(Vec::new, |c| c.messages.clone());
                    match self.cache.apply_page(&task_id, &page_ticket, page) {
                        Ok(()) => {
                            self.sync_list(&old);
                            if let Some(p) = &mut self.measurement_history {
                                if same_shelf_applied(&p.ticket, &ticket) { p.applied = true; }
                            }
                            self.jump_to_result();
                        }
                        Err(e) => {
                            self.status = format!("History retained within native capacity: {e:?}")
                        }
                    }
                }
            }
            Some(CodeResult::MessageTextRead(CodeData::Inline(CodeTextChunk::Content(chunk)))) => {
                if let Some(ReadMeta::Content(mut content)) = meta {
                    if content.document.apply(&ticket.generation, chunk).is_err() {
                        self.measurement_fail_owned(
                            &content.ticket,
                            None,
                            "save content hydration failed",
                        );
                        self.status="Stored content identity or capacity check failed; local edits retained.".into();
                        if let Some(c) = composer {
                            c.update(cx, |c, cx| {
                                c.error = Some("Stored content needs review before saving.".into());
                                cx.notify();
                            });
                        }
                    } else if content.document.next_reference().is_some() {
                        self.read_content(*content);
                    } else {
                        let DeferredContent {
                            ticket,
                            document,
                            meta,
                            before,
                        } = *content;
                        if let Some(result) = hydrated_result(ticket.method, document.into_value())
                        {
                            self.deliver(ticket, Some(result), meta, before, window, cx);
                        } else {
                            self.measurement_fail_owned(
                                &ticket,
                                None,
                                "save hydrated result malformed",
                            );
                        }
                    }
                }
            }
            Some(CodeResult::MessageTextRead(CodeData::Inline(CodeTextChunk::History(chunk)))) => {
                if let Some(ReadMeta::Body(body)) = meta {
                    let old = self
                        .cache
                        .active()
                        .map_or_else(Vec::new, |c| c.messages.clone());
                    if self.cache.apply_text(&body, chunk).is_ok() {
                        self.sync_list(&old);
                    }
                }
            }
            Some(CodeResult::CodeImageImport(receipt)) => {
                if self.annotation_pending.as_ref().is_some_and(|pending| {
                    pending.request_id.as_deref() == Some(ticket.id.as_str())
                }) {
                    let pending = self.annotation_pending.take().unwrap();
                    let current = self.platform_binding(cx);
                    let still_current = accept_platform_image
                        && current
                            .as_ref()
                            .is_some_and(|now| pending.binding.matches(now));
                    if let (
                        true,
                        Some(composer),
                        CodeOutcome::Applied,
                        Some(CodeData::Inline(imported)),
                    ) = (still_current, composer, receipt.outcome, receipt.value)
                    {
                        if let Ok(mut imported) =
                            serde_json::from_value::<CodeDraftSaveParamsImagesItem>(
                                serde_json::to_value(imported).unwrap_or_default(),
                            )
                        {
                            if !pending
                                .generated_receipt
                                .as_ref()
                                .is_some_and(|(hash, bytes)| {
                                    imported.id == *hash
                                        && imported.bytes == *bytes
                                        && imported.name == "annotated.png"
                                        && imported.mime
                                            == CodeDraftSaveParamsImagesItemMime::ImagePng
                                })
                            {
                                if let Some(platform) = &mut self.platform {
                                    platform.fence_generated_receipt();
                                }
                                self.status = "Image receipt did not match; annotations retained and the file action is fenced.".into();
                                return;
                            }
                            imported.annotation = Some(CodeDraftSaveParamsImagesItemAnnotation {
                                source: pending.source,
                                marks: pending.marks,
                            });
                            let mut replaced = false;
                            composer.update(cx, |c, cx| {
                                let mut draft = c.model.draft.clone();
                                if let Some(index) = annotation_replacement_index(
                                    &draft.images,
                                    &pending.image_snapshot,
                                    &imported,
                                    still_current,
                                ) {
                                    draft.images[index] = imported;
                                    replaced = c.model.edit_payload(draft).is_ok();
                                }
                                cx.notify();
                            });
                            if replaced {
                                self.annotation_sessions.remove(&pending.key);
                                self.preview = None;
                                if let Some(target) = &ticket.target {
                                    self.draft_due.insert(
                                        owner_key(target),
                                        Instant::now() + Duration::from_millis(250),
                                    );
                                }
                                self.status =
                                    "Image annotations applied to the current draft.".into();
                                return;
                            }
                        }
                    }
                    self.status = "Image annotations retained; the draft changed or import was not confirmed.".into();
                    return;
                }
                if !accept_platform_image {
                    self.status =
                        "Image source receipt retained; newer draft was preserved.".into();
                    return;
                }
                if let (Some(c), CodeOutcome::Applied, Some(CodeData::Inline(image))) =
                    (composer, receipt.outcome, receipt.value)
                {
                    if let Ok(image) = serde_json::from_value::<CodeDraftSaveParamsImagesItem>(
                        serde_json::to_value(image).unwrap_or_default(),
                    ) {
                        c.update(cx, |c, cx| {
                            let mut draft = c.model.draft.clone();
                            if !draft.images.iter().any(|i| i.id == image.id) {
                                draft.images.push(image);
                                let _ = c.model.edit_payload(draft);
                            }
                            cx.notify();
                        });
                        if let Some(target) = &ticket.target {
                            self.draft_due.insert(
                                owner_key(target),
                                Instant::now() + Duration::from_millis(250),
                            );
                        }
                    }
                }
            }
            Some(CodeResult::CodeImageRead(CodeData::Inline(chunk))) => {
                if let Some(ReadMeta::Image(image, source, serial)) = meta {
                    self.apply_image_chunk(image, source, serial, chunk);
                }
            }
            Some(CodeResult::CodeImportPrepare(receipt)) => {
                if let (Some(target), CodeOutcome::Applied, Some(CodeData::Inline(preview))) =
                    (ticket.target, receipt.outcome, receipt.value)
                {
                    self.imports.insert(owner_key(&target), preview);
                }
            }
            Some(CodeResult::CodeImportRead(CodeData::Inline(read))) => {
                if let Some(ReadMeta::Import(token, serial)) = meta {
                    if self
                        .target()
                        .and_then(|t| self.imports.get(&owner_key(&t)))
                        .is_some_and(|p| p.token == token)
                        && serial == self.import_serial
                    {
                        self.import_read = Some(read);
                    }
                }
            }
            Some(CodeResult::CodeImportConfirm(receipt)) => {
                if matches!(receipt.outcome, CodeOutcome::Applied) {
                    if let Some(CodeData::Inline(value)) = receipt.value {
                        self.status = format!(
                            "{} conversation(s) imported · {} skipped",
                            value.imported, value.skipped
                        );
                    }
                }
            }
            Some(CodeResult::CodeImportDiscard(receipt)) => {
                if matches!(receipt.outcome, CodeOutcome::Applied) {
                    if let Some(target) = ticket.target {
                        self.imports.remove(&owner_key(&target));
                    }
                    self.import_read = None;
                }
            }
            _ => {
                self.measurement_fail_owned(&ticket, meta.as_ref(), "save expected result missing");
            }
        }
    }
    fn read_content(&mut self, mut content: DeferredContent) {
        let Some(reference) = content.document.next_reference() else {
            return;
        };
        let cursor = content.document.cursor();
        let target = content.ticket.target.clone();
        let original = content.ticket.clone();
        let admitted = self.send(
            CodeOperation::MessageTextRead(MessageTextReadParams {
                body_ref: reference.body_ref,
                cursor,
            }),
            target,
            Some(ReadMeta::Content(Box::new(content))),
        );
        if admitted.is_none() {
            self.measurement_fail_owned(&original, None, "save content request admission failed");
        }
    }
    fn jump_to_result(&mut self) {
        let Some(id) = self.jump.clone() else {
            return;
        };
        if let Some(ix) = self
            .cache
            .active()
            .and_then(|c| c.messages.iter().position(|m| m.key.message_id == id))
        {
            self.list.scroll_to_reveal_item(ix);
            self.jump = None;
        } else if self
            .cache
            .active()
            .is_some_and(|c| c.next_cursor.is_some() && c.messages.len() < 2000)
        {
            self.load_page(PageKind::Prepend);
        } else {
            self.status="Match excerpt is shown; full history remains bounded by the native loaded-message limit.".into();
            self.jump = None;
        }
    }
    fn apply_image_chunk(
        &mut self,
        image: CodeDraftSaveParamsImagesItem,
        source: CodeDraftSaveParamsImagesItem,
        serial: u64,
        chunk: CodeImageChunk,
    ) {
        if serial != self.image_serial
            || chunk.image_id != source.id
            || chunk.total_bytes > 8 * 1024 * 1024
            || chunk.offset != self.image_expected_offset
            || self
                .image_hash
                .as_ref()
                .is_some_and(|hash| hash != &chunk.hash)
        {
            return;
        }
        // Bound the encoded input before decoding: checking the decoded size
        // alone permits a hostile response to allocate arbitrarily much memory.
        let Some(remaining) = image_chunk_remaining(chunk.total_bytes, self.image_bytes.len(), chunk.base64.len()) else { return; };
        let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(&chunk.base64) else {
            return;
        };
        if bytes.len() > remaining {
            return;
        }
        self.image_bytes.extend(bytes);
        self.image_expected_offset = self.image_bytes.len() as u64;
        self.image_hash = Some(chunk.hash);
        if let Some(cursor) = chunk.next_cursor {
            if let Some(target) = self.target() {
                self.send(
                    CodeOperation::CodeImageRead(CodeImageReadParams {
                        project_id: target.project_id,
                        image: source.clone(),
                        cursor: Some(cursor),
                    }),
                    self.target(),
                    Some(ReadMeta::Image(image, source, serial)),
                );
            }
        } else if self.image_expected_offset == chunk.total_bytes {
            let (format, header_format) = match (&source.mime, chunk.mime.as_str()) {
                (CodeDraftSaveParamsImagesItemMime::ImagePng, "image/png") => (ImageFormat::Png, image::ImageFormat::Png),
                (CodeDraftSaveParamsImagesItemMime::ImageJpeg, "image/jpeg") => (ImageFormat::Jpeg, image::ImageFormat::Jpeg),
                (CodeDraftSaveParamsImagesItemMime::ImageWebp, "image/webp") => (ImageFormat::Webp, image::ImageFormat::WebP),
                _ => { self.image_bytes.clear(); self.status = "Image format did not match its source; attachment retained.".into(); return; },
            };
            let bytes = std::mem::take(&mut self.image_bytes);
            if image_annotation_editor::preview_dimensions(&bytes, header_format).is_none() {
                self.status = "Image preview unavailable: invalid, animated, or over the 16 million pixel limit; attachment retained.".into();
                return;
            }
            let native = Arc::new(Image::from_bytes(format, bytes));
            self.preview = Some((image, native));
        }
    }
    fn row(&mut self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(model) = self
            .cache
            .active()
            .and_then(|c| c.messages.get(ix))
            .cloned()
        else {
            return div().into_any_element();
        };
        self.used += 1;
        let reparse = self
            .rows
            .get(&model.key)
            .is_none_or(|r| r.source != model.text());
        if reparse {
            loop {
                let replaced = self.rows.get(&model.key).map_or(0, |r| r.source.len());
                let bytes = self.rows.values().map(|r| r.source.len()).sum();
                if markdown_budget_fits(
                    self.rows.len(),
                    bytes,
                    replaced,
                    model.text().len(),
                    !self.rows.contains_key(&model.key),
                ) {
                    break;
                }
                let Some(old) = self
                    .rows
                    .iter()
                    .filter(|(k, _)| *k != &model.key)
                    .min_by_key(|(_, r)| r.used)
                    .map(|(k, _)| k.clone())
                else {
                    return div()
                        .child("Native text cache capacity reached.")
                        .into_any_element();
                };
                self.rows.remove(&old);
            }
            let source = model.text().to_string();
            let state = cx.new(|cx| {
                TextViewState::markdown(&source, cx)
                    .selectable(true)
                    .scrollable(false)
            });
            self.rows.insert(
                model.key.clone(),
                Row {
                    state,
                    source,
                    selection: Rc::default(),
                    used: self.used,
                },
            );
        }
        let row = self.rows.get_mut(&model.key).expect("reserved row");
        row.used = self.used;
        let mut element = div()
            .id(SharedString::from(model.key.element_id()))
            .p_3()
            .border_1()
            .rounded_md()
            .child(message_content(
                row.state.clone(),
                row.source.clone(),
                model.key.element_id(),
                format!("{} · {}", model.preview.role, model.preview.at),
                row.selection.clone(),
            ));
        if model.preview.capture_truncated
            || model.body.as_ref().is_some_and(|b| b.capture_truncated)
        {
            element = element.child("Capture truncated: only retained text is available.");
        }
        if model.preview.preview_incomplete
            && model.body.as_ref().is_none_or(|b| b.next_cursor.is_some())
        {
            let key = model.key.clone();
            element = element.child("Stored preview is incomplete.").child(
                Button::new(SharedString::from(format!(
                    "code.body.{}",
                    model.key.element_id()
                )))
                .label("Load stored text")
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.load_body(&key);
                    cx.notify();
                })),
            );
        }
        element.into_any_element()
    }
    pub fn observation(&self, cx: &App) -> serde_json::Value {
        let draft=self.composer().map(|c|{let c=c.read(cx);serde_json::json!({"utf16Length":c.input.read(cx).value().encode_utf16().count(),"state":format!("{:?}",c.model.state),"dirty":c.has_unsaved_buffer(cx),"unknown":c.model.is_unknown(),"draftRevision":c.model.draft.expected_draft_revision.0.to_string(),"files":c.model.draft.files.len(),"images":c.model.draft.images.len(),"annotations":c.model.draft.annotations.len()})});
        serde_json::json!({"fixtureOnly":true,"realProviders":false,"generation":self.state.generation,"active":self.target(),"selectionEpoch":self.state.selection_epoch,"loadedMessages":self.cache.active().map_or(0,|c|c.messages.len()),"retainedTotal":self.cache.active().map_or(0,|c|c.total),"pending":self.service.pending_count(),"unknown":self.state.has_unknown(),"platform":self.platform.as_ref().map(|p|serde_json::json!({"busy":p.is_busy(),"unknown":p.is_unknown(),"epoch":p.epoch,"status":p.status})),"draft":draft,"status":self.status})
    }
    fn continuation_action(
        &mut self,
        action: crate::continuation_workloads::surfaces::Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<crate::continuation_workloads::surfaces::Observation, String> {
        use crate::continuation_workloads::surfaces::{Action, InputView, Observation};
        if crate::continuation_workloads::surfaces::lifecycle_enabled()
            && !matches!(action, Action::Startup | Action::Observe)
        {
            return self.continuation_lifecycle_action(action, window, cx);
        }
        if self.target().and_then(|t| t.task_id).as_deref() != Some("fixture-history") {
            return Ok(Observation::Pending);
        }
        if self.state.has_unknown() {
            return Err("native Code source state unknown".into());
        }
        let Some(chat) = self.cache.active() else {
            return Ok(Observation::Pending);
        };
        if chat.messages.len() < 600 {
            self.load_page(PageKind::Prepend);
            return Ok(Observation::Pending);
        }
        if chat.messages.len() != 600 || chat.total != 10000 {
            return Err("native Code history window/count mismatch".into());
        }
        let missing = chat
            .messages
            .iter()
            .filter(|m| {
                m.preview.preview_incomplete
                    && (m.body.is_none()
                        || m.body.as_ref().is_some_and(|b| b.next_cursor.is_some()))
            })
            .take(4)
            .map(|m| m.key.clone())
            .collect::<Vec<_>>();
        if !missing.is_empty() {
            for key in missing {
                self.load_body(&key);
            }
            return Ok(Observation::Pending);
        }
        let Some(composer) = self.composer() else {
            return Ok(Observation::Pending);
        };
        if self.service.pending_count() != 0
            && !(action == Action::Observe
                && crate::continuation_workloads::surfaces::lifecycle_enabled())
        {
            return Ok(Observation::Pending);
        }
        match action {
            Action::Startup | Action::CodeDraft => {
                let epoch = self.state.selection_epoch + 1;
                let input = composer.update(cx, |c, cx| {
                    c.continuation_view = Some(("native-code-composer".into(), epoch));
                    c.input.update(cx, |input, cx| input.focus(window, cx));
                    InputView {
                        view_id: "native-code-composer".into(),
                        epoch,
                        text: c.input.read(cx).value().to_string(),
                        focused: window.is_window_active()
                            && c.input.read(cx).focus_handle(cx).is_focused(window),
                        visible: window.is_visible(),
                        editable: !c.closing,
                    }
                });
                Ok(Observation::Input(input))
            }
            Action::CodeHistory => Ok(Observation::Complete),
            Action::CodeSave => {
                let c = composer.read(cx);
                if c.input.read(cx).value().as_ref() != "Continuation saved Code draft" {
                    return Err("native actual draft text differs".into());
                }
                if c.has_unsaved_buffer(cx) || c.model.is_pending() || c.model.is_unknown() {
                    Ok(Observation::Pending)
                } else {
                    Ok(Observation::Complete)
                }
            }
            Action::Observe => {
                let chat = self.cache.active().ok_or("native chat disappeared")?;
                let c = composer.read(cx);
                if !crate::continuation_workloads::surfaces::lifecycle_enabled()
                    && (c.has_unsaved_buffer(cx) || c.model.is_pending() || c.model.is_unknown())
                {
                    return Ok(Observation::Pending);
                }
                let rows = chat
                    .messages
                    .iter()
                    .map(|m| {
                        serde_json::json!([
                            m.key.message_id,
                            m.preview.role,
                            m.preview.at,
                            m.text()
                        ])
                    })
                    .collect::<Vec<_>>();
                use sha2::{Digest, Sha256};
                let bytes = serde_json::to_vec(&rows).map_err(|e| e.to_string())?;
                let mut semantic = serde_json::json!({"selectedTaskId":"fixture-history","retainedCount":chat.total,"loadedIds":chat.messages.iter().map(|m|m.key.message_id.clone()).collect::<Vec<_>>(),"contentSha256":format!("{:x}",Sha256::digest(bytes)),"draftText":c.model.draft.text,"draftRevision":c.model.draft.expected_draft_revision.0});
                if crate::continuation_workloads::surfaces::lifecycle_enabled() {
                    let mut drafts = Vec::new();
                    for i in 0..5 {
                        let target = Target {
                            project_id: if i == 0 {
                                "fixture-project-history".into()
                            } else {
                                format!("fixture-project-stream-{}", i - 1)
                            },
                            task_id: Some(if i == 0 {
                                "fixture-history".into()
                            } else {
                                format!("fixture-stream-{}", i - 1)
                            }),
                        };
                        let retained = self
                            .composers
                            .get(&owner_key(&target))
                            .ok_or("lifecycle retained draft owner missing")?
                            .read(cx);
                        if retained.model.is_unknown() {
                            return Err("lifecycle retained draft outcome unknown".into());
                        }
                        drafts.push(serde_json::json!({"projectId":target.project_id,"taskId":target.task_id,"text":retained.input.read(cx).value().to_string(),"draftRevision":retained.model.draft.expected_draft_revision.0}));
                    }
                    semantic["drafts"] = serde_json::json!(drafts);
                    semantic["draftText"] = serde_json::json!(c.input.read(cx).value().to_string());
                    semantic["dirtyAtClose"] = serde_json::json!(c.has_unsaved_buffer(cx));
                    semantic["pending"] = serde_json::json!(self.service.pending_count());
                }
                Ok(Observation::Semantic(semantic))
            }
            _ => Err("unsupported fixed native Code action".into()),
        }
    }
    // Finite continuation fixture actions reuse normal selection and compositor
    // admission. Text is never assigned here; only root-owned keyboard input can
    // satisfy the shared action ledger.
    fn continuation_lifecycle_action(
        &mut self,
        action: crate::continuation_workloads::surfaces::Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<crate::continuation_workloads::surfaces::Observation, String> {
        use crate::continuation_workloads::surfaces::{Action, InputView, Observation};
        if self.state.has_unknown() || self.close_request.is_some() {
            return Err("lifecycle Code owner unavailable".into());
        }
        if action == Action::LifecycleHide {
            if self.composers.len() < 5 {
                return Err("hidden lifecycle draft owner missing".into());
            }
            return Ok(Observation::Complete);
        }
        let (task, input) = match action {
            Action::LifecycleHistory | Action::LifecycleReturn => {
                ("fixture-history".to_owned(), false)
            }
            Action::LifecycleStream(i) if i < 4 => (format!("fixture-stream-{i}"), false),
            Action::LifecycleDraftHistory | Action::LifecycleCloseDraft => {
                ("fixture-history".to_owned(), true)
            }
            Action::LifecycleDraft(i) if i < 4 => (format!("fixture-stream-{i}"), true),
            _ => return Err("unsupported finite lifecycle action".into()),
        };
        if self.target().and_then(|t| t.task_id).as_deref() != Some(task.as_str()) {
            if input {
                return Err("lifecycle input selection changed".into());
            }
            if self.service.pending_count() != 0 {
                return Ok(Observation::Pending);
            }
            let target = self.target().ok_or("lifecycle current selection absent")?;
            if self
                .send(
                    CodeOperation::CodeTaskSelect(CodeProjectSelectParams {
                        target: Some(target.clone()),
                        expected: self.expected(),
                        id: task,
                    }),
                    Some(target),
                    None,
                )
                .is_none()
            {
                return Ok(Observation::Pending);
            }
            return Ok(Observation::Pending);
        }
        if self.service.pending_count() != 0 {
            return Ok(Observation::Pending);
        }
        if !input {
            return Ok(Observation::Complete);
        }
        let composer = self.composer().ok_or("lifecycle actual composer missing")?;
        let epoch = self.state.selection_epoch + 1;
        Ok(Observation::Input(composer.update(cx, |c, cx| {
            c.continuation_view = Some(("native-code-composer".into(), epoch));
            c.input.update(cx, |input, cx| input.focus(window, cx));
            InputView {
                view_id: "native-code-composer".into(),
                epoch,
                text: c.input.read(cx).value().to_string(),
                focused: window.is_window_active()
                    && c.input.read(cx).focus_handle(cx).is_focused(window),
                visible: window.is_visible(),
                editable: !c.closing,
            }
        })))
    }
    pub fn resume_close(
        &mut self,
        request_id: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.close_request.as_deref() != Some(request_id)
            || self.service.pending_count() != 0
            || self.state.pending_count() != 0
            || self.state.has_unknown()
            || !self.state.is_closing()
            || self
                .composers
                .values()
                .any(|c| c.read(cx).model.is_unknown() || c.read(cx).model.is_pending())
        {
            return false;
        }
        if self
            .platform
            .as_mut()
            .is_some_and(|platform| !platform.resume())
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
        for composer in self.composers.values() {
            composer.update(cx, |c, cx| {
                c.closing = false;
                c.input
                    .update(cx, |input, cx| input.set_disabled(false, cx));
                cx.notify();
            });
        }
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
                let keys: Vec<_> = self.composers.keys().cloned().collect();
                for key in keys {
                    self.save_owner(&key, window, cx);
                }
                // Freeze actual native buffers before fencing service admission. Dirty
                // buffers remain an explicit blocker; no implicit retry on close.
                for c in self.composers.values() {
                    c.update(cx, |c, cx| {
                        c.capture(window, cx);
                        c.fence(cx);
                    });
                }
                self.close_request = Some(request_id.clone());
                if let Some(platform) = &mut self.platform {
                    platform.begin_close();
                }

                request_id
            }
            SurfaceClose::Poll { request_id } => request_id,
        };
        if self.close_request.as_ref() != Some(&id) {
            return None;
        }
        self.poll(window, cx);
        if self.service.pending_count() != 0 || self.state.pending_count() != 0 {
            return None;
        }
        if self
            .platform
            .as_mut()
            .is_some_and(|platform| !platform.close_ready())
        {
            return None;
        }
        self.state.begin_close();
        self.service.begin_close();
        let dirty = self
            .composers
            .values()
            .any(|c| c.read(cx).has_unsaved_buffer(cx))
            || self.annotation_sessions.values().any(AnnotationSession::is_dirty);
        let unknown = self
            .platform
            .as_ref()
            .is_some_and(CodePlatformUi::is_unknown)
            || self.state.has_unknown()
            || self
                .composers
                .values()
                .any(|c| c.read(cx).model.is_unknown() || c.read(cx).model.is_pending());
        Some(OwnerReceipt {
            owner_id: "code-chat-context".into(),
            persisted: !dirty && !unknown,
            dirty,
            busy: false,
            confirmed: !unknown,
            unknown,
        })
    }
}

pub fn native_surface(
    host: &HostHandle,
    generation: &str,
    window: &mut Window,
    cx: &mut App,
) -> Result<NativeSurface, &'static str> {
    let service = CodeServiceHandle::new(host.clone(), generation.into());
    let view = cx.new(|cx| CodeContextView::new(service, generation, window, cx));
    view.update(cx, |view, _| match CodePlatformUi::new(host, window) {
        Ok(platform) => view.platform = Some(platform),
        Err(reason) => view.status = reason.into(),
    });
    let close = view.clone();
    Ok(NativeSurface {
        view: view.into(),
        owner_id: "code-chat-context".into(),
        close: Rc::new(move |request, window, cx| {
            close.update(cx, |view, cx| view.close(request, window, cx))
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
    let surface = native_surface(host, generation, window, cx)?;
    let view = surface
        .view
        .clone()
        .downcast::<CodeContextView>()
        .map_err(|_| "Native chat view identity mismatch")?;
    let snapshot = view.clone();
    let visibility = view.clone();
    let fixture = view.downgrade();
    crate::continuation_workloads::surfaces::register(
        "code-chat-context",
        Rc::new(move |action, window, cx| {
            fixture
                .update(cx, |view, cx| view.continuation_action(action, window, cx))
                .map_err(|_| "native Code context closed".to_owned())?
        }),
    );
    lifecycle.borrow_mut().insert(
        surface.owner_id.clone(),
        SurfaceHooks {
            visibility: Some(Rc::new(move |visible, _, cx| {
                visibility.update(cx, |view, cx| {
                    if let Some(platform) = &mut view.platform {
                        platform.set_visible(visible);
                    }
                    cx.notify();
                });
                Ok(())
            })),
            resume_close: Some(Rc::new(move |request, window, cx| {
                view.update(cx, |view, cx| view.resume_close(request, window, cx))
            })),
            snapshot: Some(Rc::new(move |cx| snapshot.read(cx).observation(cx))),
        },
    );
    Ok(surface)
}

impl CodeContextView {
    // Keep fluent-builder temporaries in separate non-inlined frames. The
    // Windows GUI thread has a 1 MiB stack, unlike the headless test worker.
    #[inline(never)]
    fn chat_body() -> Stateful<Div> {
        div()
            .id("code.chat.body")
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap_2()
    }
    #[inline(never)]
    fn render_history(&mut self, closing: bool, cx: &mut Context<Self>) -> AnyElement {
        let mut body = Self::chat_body();
        if let Some(result) = &self.find.result {
            body = body.child(format!(
                "Coverage: {}{}",
                result.coverage,
                if result.wrapped { " · wrapped" } else { "" }
            ));
            if let Some(hit) = &result.hit {
                let excerpt = text(&hit.excerpt);
                body = body
                    .child(format!(
                        "{} · UTF-16 offset {}{}",
                        hit.message_id,
                        hit.offset,
                        if hit.capture_truncated == Some(true) {
                            " · capture truncated"
                        } else {
                            ""
                        }
                    ))
                    .child(safe_markdown("code.find.excerpt", excerpt));
            } else {
                body = body.child("No retained history match.");
            }
        }
        let weak = cx.entity().downgrade();
        let count = self.cache.active().map_or(0, |c| c.messages.len());
        let total = self.cache.active().map_or(0, |c| c.total);
        body = body
            .child(format!("{count} loaded of {total} retained messages"))
            .child(
                div().flex_1().min_h_0().child(
                    list(self.list.clone(), move |ix, _, cx| {
                        weak.update(cx, |this, cx| this.row(ix, cx))
                            .unwrap_or_else(|_| div().into_any_element())
                    })
                    .size_full(),
                ),
            )
            .child(
                Button::new("code.history.older")
                    .label("Load older history")
                    .disabled(
                        closing || !self.cache.active().is_some_and(|c| c.next_cursor.is_some()),
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.load_page(PageKind::Prepend);
                        cx.notify();
                    })),
            );
        body.into_any_element()
    }
    #[inline(never)]
    fn render_library(&mut self, closing: bool, cx: &mut Context<Self>) -> AnyElement {
        let mut body = Self::chat_body();
        body = body.overflow_y_scroll().child(
            Button::new("code.library.search")
                .label("Search chat library")
                .disabled(closing)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.search_library(None, cx);
                    cx.notify();
                })),
        );
        if let Some(page) = &self.library {
            for row in &page.items {
                match row {
                    CodeData::Inline(row) => {
                        let id = row.id.clone();
                        let mut card = div().p_2().border_1().child(row.title.clone());
                        if let Some(snippet) = &row.snippet {
                            card = card.child(text(snippet));
                        }
                        if row.imported.is_some() {
                            let title = row.title.clone();
                            card =
                                card.child("Imported archive").child(
                                    Button::new(SharedString::from(format!(
                                        "code.library.archive.{id}"
                                    )))
                                    .label("Read imported archive")
                                    .disabled(closing)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.archive = Some(title.clone());
                                        this.cache.activate(&id);
                                        this.list.reset(0);
                                        this.load_page(PageKind::Latest);
                                        this.tab = "history";
                                        cx.notify();
                                    })),
                                );
                        } else {
                            card = card.child(
                                Button::new(SharedString::from(format!("code.library.open.{id}")))
                                    .label("Open chat")
                                    .disabled(!self.allowed(CodeMethod::CodeTaskSelect))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(target) = this.target() {
                                            this.send(
                                                CodeOperation::CodeTaskSelect(
                                                    CodeProjectSelectParams {
                                                        target: Some(target.clone()),
                                                        expected: this.expected(),
                                                        id: id.clone(),
                                                    },
                                                ),
                                                Some(target),
                                                None,
                                            );
                                        }
                                        cx.notify();
                                    })),
                            );
                        }
                        body = body.child(card);
                    }
                    CodeData::Reference(_) => {
                        body = body.child("Referenced library row requires content paging.")
                    }
                }
            }
            if let Some(cursor) = page.next_cursor.clone() {
                body = body.child(
                    Button::new("code.library.more")
                        .label("Next library page")
                        .disabled(closing)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.search_library(Some(cursor.clone()), cx);
                            cx.notify();
                        })),
                );
            }
        }
        body = body.child(
            Button::new("code.import.prepare")
                .label("Preview selected conversation export")
                .disabled(
                    closing
                        || self.import_grant.is_none()
                        || !self.allowed(CodeMethod::CodeImportPrepare),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.prepare_import(cx);
                    cx.notify();
                })),
        );
        if let Some(preview) = self
            .target()
            .and_then(|t| self.imports.get(&owner_key(&t)))
            .cloned()
        {
            body = body.child(format!(
                "{} · source {}",
                preview.source_name, preview.source_digest
            ));
            if let CodeData::Inline(rows) = preview.conversations {
                for row in rows {
                    let token = preview.token.clone();
                    let id = row.id.clone();
                    let confirm_id = id.clone();
                    let confirm_token = token.clone();
                    body = body.child(
                        div()
                            .child(format!(
                                "{} · {} messages · {} omitted",
                                row.title, row.message_count, row.omitted_messages
                            ))
                            .child(
                                Button::new(SharedString::from(format!("code.import.read.{id}")))
                                    .label("Review messages")
                                    .disabled(closing)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.read_import(token.clone(), id.clone(), None);
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new(SharedString::from(format!(
                                    "code.import.confirm.{confirm_id}"
                                )))
                                .label("Import conversation")
                                .debug_selector(|| format!("code.import.confirm.{confirm_id}"))
                                .disabled(!self.allowed(CodeMethod::CodeImportConfirm))
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        if let Some(target) = this.target() {
                                            this.send_platform(
                                                CodeOperation::CodeImportConfirm(
                                                    CodeImportConfirmParams {
                                                        target: target.clone(),
                                                        expected: this.expected(),
                                                        token: confirm_token.clone(),
                                                        ids: vec![confirm_id.clone()],
                                                    },
                                                ),
                                                Some(target),
                                                cx,
                                            );
                                        }
                                        cx.notify();
                                    },
                                )),
                            ),
                    );
                }
            }
            let token = preview.token;
            body = body.child(
                Button::new("code.import.discard")
                    .label("Discard import preview")
                    .disabled(!self.allowed(CodeMethod::CodeImportDiscard))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(target) = this.target() {
                            this.send_platform(
                                CodeOperation::CodeImportDiscard(CodeImportDiscardParams {
                                    target: target.clone(),
                                    expected: this.expected(),
                                    token: token.clone(),
                                }),
                                Some(target),
                                cx,
                            );
                        }
                        cx.notify();
                    })),
            );
        }
        if let Some(read) = &self.import_read {
            body = body.child(format!("Preview coverage: {}", read.coverage));
            if let CodeData::Inline(rows) = &read.messages {
                for row in rows {
                    body = body.child(format!("{}: {}", row.role, text(&row.text)));
                }
                if let (Some(before), Some((token, id))) =
                    (read.before.clone(), self.import_selection.clone())
                {
                    body = body.child(
                        Button::new("code.import.older")
                            .label("Older preview messages")
                            .disabled(closing)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.read_import(token.clone(), id.clone(), Some(before.clone()));
                                cx.notify();
                            })),
                    );
                }
            }
        }
        body.into_any_element()
    }
    #[inline(never)]
    fn render_context(&mut self, closing: bool, busy: bool, cx: &mut Context<Self>) -> AnyElement {
        let mut body = Self::chat_body();
        body = body.overflow_y_scroll().child(
            Button::new("code.context.inspect")
                .label("Review complete prompt context")
                .disabled(closing)
                .on_click(cx.listener(|this, _, window, cx| this.inspect(window, cx))),
        );
        if let Some(context) = &self.context.inspection {
            body=body.child(format!("{} characters · about {} tokens · {} messages included · {} omitted · {} truncated",context.characters,context.estimated_tokens,context.included_messages,context.omitted_messages,context.truncated_messages)).child(safe_markdown("code.context.prompt",text(&context.prompt)));
            if let CodeData::Inline(files) = &context.files {
                for file in files {
                    let path = file.path.clone();
                    let hash = file.hash.clone();
                    body = body.child(
                        Button::new(SharedString::from(format!("code.context.file.{path}")))
                            .label(format!("Attach {} ({} characters)", path, file.characters))
                            .disabled(closing || busy)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let path = path.clone();
                                let hash = hash.clone();
                                this.edit_attachment(
                                    move |draft| {
                                        if !draft.files.iter().any(|f| f.path == path) {
                                            draft.files.push(CodeContextInspectParamsFilesItem {
                                                path,
                                                hash,
                                            });
                                        }
                                    },
                                    cx,
                                );
                                cx.notify();
                            })),
                    );
                }
            }
        }
        if let Some(session) = &self.context.session {
            if let Some(recent) = &session.recent_context {
                body = body.child(format!(
                    "Recent excerpts: {} · auto prepare {}",
                    recent.count, recent.auto_prepare
                ));
                let enabled = !recent.auto_prepare;
                body = body.child(
                    Button::new("code.context.preference")
                        .label(if enabled {
                            "Enable automatic recent excerpt preparation"
                        } else {
                            "Disable automatic recent excerpt preparation"
                        })
                        .disabled(closing || !self.allowed(CodeMethod::CodeContextRecentPreference))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(target) = this.target() {
                                if let Some(task_id) = target.task_id.clone() {
                                    this.send(
                                        CodeOperation::CodeContextRecentPreference(
                                            CodeContextRecentPreferenceParams {
                                                target: target.clone(),
                                                expected: this.expected(),
                                                project_id: target.project_id.clone(),
                                                task_id,
                                                enabled,
                                            },
                                        ),
                                        Some(target),
                                        None,
                                    );
                                }
                            }
                            cx.notify();
                        })),
                );
                if let Some(capsule) = &recent.prepared {
                    let digest = capsule.digest.clone();
                    body = body
                        .child(
                            safe_markdown("code.context.recent", text(&capsule.section))
                                .selectable(true),
                        )
                        .child(
                            Button::new("code.context.stage")
                                .label("Stage reviewed recent excerpts")
                                .disabled(
                                    closing || !self.allowed(CodeMethod::CodeContextRecentStage),
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(target) = this.target() {
                                        if let Some(task_id) = target.task_id.clone() {
                                            this.send(
                                                CodeOperation::CodeContextRecentStage(
                                                    CodeContextRecentStageParams {
                                                        target: target.clone(),
                                                        expected: this.expected(),
                                                        project_id: target.project_id.clone(),
                                                        task_id,
                                                        digest: digest.clone(),
                                                    },
                                                ),
                                                Some(target),
                                                None,
                                            );
                                        }
                                    }
                                    cx.notify();
                                })),
                        );
                }
            }
            if let CodeData::Inline(receipts) = &session.compaction_receipts {
                for receipt in receipts {
                    body = body.child(format!(
                        "Context receipt: {}",
                        serde_json::to_string(receipt).unwrap_or_default()
                    ));
                }
            }
        }
        body = body
            .child(
                Button::new("code.context.prepare")
                    .label("Prepare 5 recent excerpts for review")
                    .disabled(closing || !self.allowed(CodeMethod::CodeContextRecentPrepare))
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(target) = this.target() {
                            if let Some(task_id) = target.task_id.clone() {
                                this.send(
                                    CodeOperation::CodeContextRecentPrepare(
                                        CodeContextRecentPrepareParams {
                                            target: target.clone(),
                                            expected: this.expected(),
                                            project_id: target.project_id.clone(),
                                            task_id,
                                            count: 5,
                                        },
                                    ),
                                    Some(target),
                                    None,
                                );
                            }
                        }
                        cx.notify();
                    })),
            )
            .child(
                Button::new("code.context.remove")
                    .label("Remove staged recent excerpts")
                    .disabled(closing || !self.allowed(CodeMethod::CodeContextRecentRemove))
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(target) = this.target() {
                            if let Some(task_id) = target.task_id.clone() {
                                this.send(
                                    CodeOperation::CodeContextRecentRemove(
                                        CodeContextRecentRemoveParams {
                                            target: target.clone(),
                                            expected: this.expected(),
                                            project_id: target.project_id.clone(),
                                            task_id,
                                        },
                                    ),
                                    Some(target),
                                    None,
                                );
                            }
                        }
                        cx.notify();
                    })),
            );
        body.into_any_element()
    }
    #[inline(never)]
    fn render_shelf(
        &mut self,
        composer: &Option<Entity<FullDraftComposer>>,
        closing: bool,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut body = Self::chat_body();
        body = body.overflow_y_scroll().child(
            "Saved prompts preserve complete attachments and swap the occupied draft on restore.",
        );
        if let Some(target) = self.target().filter(|t| t.task_id.is_none()) {
            if let Some(snapshot) = &self.state.snapshot {
                for task in &snapshot.tasks.items {
                    if let CodeData::Inline(task) = task {
                        if task.project_id == target.project_id {
                            let id = task.id.clone();
                            body = body.child(
                                Button::new(SharedString::from(format!(
                                    "code.draft.transfer.{id}"
                                )))
                                .label(format!("Transfer saved new-chat draft to {}", task.title))
                                .disabled(closing || busy)
                                .on_click(cx.listener(
                                    move |this, _, window, cx| {
                                        this.transfer(id.clone(), window, cx)
                                    },
                                )),
                            );
                        }
                    }
                }
            }
        }
        if let Some(c) = composer {
            if let Some(shelf) = &c.read(cx).model.shelf {
                for entry in shelf.entries_inline() {
                    let id = entry.id.clone();
                    let remove_id = id.clone();
                    body =
                        body.child(
                            div()
                                .child(text(&entry.draft.text))
                                .child(
                                    Button::new(SharedString::from(format!(
                                        "code.prompts.restore.{id}"
                                    )))
                                    .label("Restore prompt")
                                    .disabled(closing || busy)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.restore(id.clone(), window, cx)
                                    })),
                                )
                                .child(
                                    Button::new(SharedString::from(format!(
                                        "code.prompts.remove.{remove_id}"
                                    )))
                                    .label("Remove saved prompt")
                                    .disabled(closing || busy)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        if let Some(target) = this.target() {
                                            this.draft_operation(
                                                CodeOperation::CodePromptsRemove(
                                                    CodePromptsRemoveParams {
                                                        project_id: target.project_id,
                                                        task_id: target.task_id,
                                                        id: remove_id.clone(),
                                                    },
                                                ),
                                                window,
                                                cx,
                                            );
                                        }
                                    })),
                                ),
                        );
                }
            }
        }
        body.into_any_element()
    }
    #[inline(never)]
    fn render_attachments(
        &mut self,
        composer: &Option<Entity<FullDraftComposer>>,
        closing: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut attachments = div().flex().flex_col().gap_1();
        if let Some(c) = composer {
            if matches!(c.read(cx).model.state, DraftSaveState::Conflict) {
                attachments=attachments.child("Saved draft changed; local edits and attachments are retained. Review the saved draft before saving these edits.");
                if let Some(saved) = c
                    .read(cx)
                    .model
                    .shelf
                    .as_ref()
                    .and_then(|s| s.draft.as_ref())
                {
                    attachments = attachments
                        .child(safe_markdown("code.chat.conflict.saved", text(&saved.text)));
                }
                attachments = attachments.child(
                    Button::new("code.chat.conflict.review")
                        .label("Save retained edits against reviewed draft")
                        .disabled(closing || !c.read(cx).model.can_review_conflict())
                        .on_click(cx.listener(|this, _, window, cx| {
                            if let Some(c) = this.composer() {
                                let reviewed =
                                    c.update(cx, |c, _| c.model.review_conflict().is_ok());
                                if reviewed {
                                    this.save(window, cx);
                                }
                            }
                        })),
                );
            }
            let draft = c.read(cx).model.draft.clone();
            for file in draft.files {
                let path = file.path.clone();
                attachments = attachments.child(
                    Button::new(SharedString::from(format!("code.file.remove.{path}")))
                        .label(format!("Remove file {}", file.path))
                        .disabled(closing)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.edit_attachment(|draft| draft.files.retain(|f| f.path != path), cx)
                        })),
                );
            }
            for image in draft.images {
                let preview = image.clone();
                let id = image.id.clone();
                attachments = attachments.child(
                    div()
                        .flex()
                        .gap_2()
                        .child(
                            Button::new(SharedString::from(format!("code.image.preview.{id}")))
                                .label(format!("Preview {}", image.name))
                                .disabled(closing)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.preview_image(preview.clone());
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new(SharedString::from(format!("code.image.remove.{id}")))
                                .label("Remove image")
                                .disabled(closing)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let dirty = this.target().map(|target| format!("{}:{}", owner_key(&target), id))
                                        .and_then(|key| this.annotation_sessions.get(&key))
                                        .is_some_and(AnnotationSession::is_dirty);
                                    if dirty {
                                        this.status = "Apply or discard local image annotations before removing the image.".into();
                                        cx.notify();
                                    } else {
                                        this.edit_attachment(|d| d.images.retain(|i| i.id != id), cx)
                                    }
                                })),
                        ),
                );
            }
            for annotation in draft.annotations {
                let id = annotation.id;
                attachments = attachments.child(
                    Button::new(SharedString::from(format!("code.annotation.remove.{id}")))
                        .label(format!("Remove annotation: {}", annotation.note))
                        .disabled(closing)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.edit_attachment(|d| d.annotations.retain(|a| a.id != id), cx)
                        })),
                );
            }
        }
        if let Some((image, native)) = self.preview.clone() {
            use image_annotation_editor::{Editor, ImageBounds, Tool};
            let key = self
                .target()
                .map(|target| format!("{}:{}", owner_key(&target), image.id));
            if let (Some(key), Some(rendered)) = (key, native.use_render_image(window, cx)) {
                let snapshot = serde_json::to_string(&image).unwrap_or_default();
                if !self.annotation_sessions.contains_key(&key)
                    && self.annotation_sessions.len() < 100
                {
                    let marks = image
                        .annotation
                        .as_ref()
                        .map(|a| a.marks.clone())
                        .unwrap_or_default();
                    let initial_marks = serde_json::to_string(&marks).unwrap_or_default();
                    self.annotation_sessions.insert(
                        key.clone(),
                        AnnotationSession {
                            image_snapshot: snapshot.clone(),
                            initial_marks,
                            editor: Editor::new(marks),
                        },
                    );
                }
                if let Some(session) = self.annotation_sessions.get(&key) {
                    let current_image = composer.as_ref().is_some_and(|c| {
                        c.read(cx).model.draft.images.iter().any(|item| {
                            serde_json::to_string(item).ok().as_deref() == Some(snapshot.as_str())
                        })
                    });
                    let enabled = !closing
                        && self.annotation_pending.is_none()
                        && current_image
                        && session.image_snapshot == snapshot;
                    let marks = session.editor.marks.clone();
                    let pending = session.editor.pending.clone();
                    let selected = session.editor.selected;
                    let bounds = Rc::new(RefCell::new(None::<ImageBounds>));
                    let bounds_paint = bounds.clone();
                    let bounds_down = bounds.clone();
                    let bounds_move = bounds.clone();
                    let down_key = key.clone();
                    let move_key = key.clone();
                    let up_key = key.clone();
                    let out_key = key.clone();
                    let size = rendered.size(0);
                    let iw = (size.width.0.max(1)) as f32;
                    let ih = (size.height.0.max(1)) as f32;
                    let scale = (320.0 / iw).min(180.0 / ih).min(1.0);
                    let canvas = canvas(
                        move |bounds, _, _| {
                            *bounds_paint.borrow_mut() = Some(ImageBounds {
                                x: f32::from(bounds.origin.x),
                                y: f32::from(bounds.origin.y),
                                width: f32::from(bounds.size.width),
                                height: f32::from(bounds.size.height),
                            });
                        },
                        move |bounds, _, window, _| {
                            image_annotation_editor::paint_marks(
                                window,
                                bounds,
                                &marks,
                                pending.as_ref(),
                                selected,
                            )
                        },
                    )
                    .absolute()
                    .size_full();
                    attachments = attachments.child(
                        div().id("code.image.annotation.canvas").relative().w(px(iw * scale)).h(px(ih * scale))
                            .child(img(rendered.clone()).size_full())
                            .child(canvas)
                            .on_mouse_down(MouseButton::Left, cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                                if !enabled { return; }
                                let Some(bounds) = *bounds_down.borrow() else { return; };
                                let Some(point) = bounds.normalize(f32::from(event.position.x), f32::from(event.position.y), false) else { return; };
                                let note = this.image_note.read(cx).value().to_string();
                                if let Some(session) = this.annotation_sessions.get_mut(&down_key) {
                                    match session.editor.tool {
                                        Tool::Select => session.editor.selected = image_annotation_editor::hit_test(&session.editor.marks, bounds, f32::from(event.position.x), f32::from(event.position.y)),
                                        Tool::Comment => if !session.editor.add_comment(point, &note) { this.status = "Enter a comment of up to 1,000 characters; image edits retained.".into(); },
                                        _ => { if !session.editor.start_drawing(point) { this.status = "Drawing could not start. Finish the current stroke or remove an existing mark.".into(); } }
                                    }
                                    cx.notify();
                                }
                            }))
                            .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                                if !enabled || !event.dragging() { return; }
                                let Some(bounds) = *bounds_move.borrow() else { return; };
                                let Some(point) = bounds.normalize(f32::from(event.position.x), f32::from(event.position.y), true) else { return; };
                                if let Some(session) = this.annotation_sessions.get_mut(&move_key) { session.editor.move_drawing(point); cx.notify(); }
                            }))
                            .on_mouse_up(MouseButton::Left, cx.listener(move |this, _, _, cx| { if let Some(session) = this.annotation_sessions.get_mut(&up_key) { session.editor.finish_drawing(); cx.notify(); } }))
                            .on_mouse_up_out(MouseButton::Left, cx.listener(move |this, _, _, cx| { if let Some(session) = this.annotation_sessions.get_mut(&out_key) { session.editor.finish_drawing(); cx.notify(); } }))
                    );
                    attachments = attachments
                        .child(format!("Image annotation tool: {:?}", session.editor.tool));
                    attachments = attachments.child(
                        Input::new(&self.image_note).aria_label("Comment for selected image"),
                    );
                    let mut toolbar = div().flex().gap_1();
                    for (id, label, tool) in [
                        ("select", "Select", Tool::Select),
                        ("comment", "Comment", Tool::Comment),
                        ("pen", "Pen", Tool::Pen),
                        ("arrow", "Arrow", Tool::Arrow),
                        ("rect", "Rectangle", Tool::Rectangle),
                    ] {
                        let action_key = key.clone();
                        toolbar = toolbar.child(
                            Button::new(SharedString::from(format!("code.image.tool.{id}")))
                                .label(label)
                                .disabled(!enabled)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(session) =
                                        this.annotation_sessions.get_mut(&action_key)
                                    {
                                        session.editor.pending = None;
                                        session.editor.tool = tool;
                                        cx.notify();
                                    }
                                })),
                        );
                    }
                    for (id, label) in [
                        ("delete", "Delete selected"),
                        ("undo", "Undo"),
                        ("redo", "Redo"),
                    ] {
                        let action_key = key.clone();
                        toolbar = toolbar.child(
                            Button::new(SharedString::from(format!("code.image.{id}")))
                                .label(label)
                                .disabled(!enabled)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(session) =
                                        this.annotation_sessions.get_mut(&action_key)
                                    {
                                        match id {
                                            "delete" => {
                                                session.editor.delete_selected();
                                            }
                                            "undo" => {
                                                session.editor.undo();
                                            }
                                            _ => {
                                                session.editor.redo();
                                            }
                                        }
                                        cx.notify();
                                    }
                                })),
                        );
                    }
                    attachments = attachments.child(toolbar);
                    for (index, mark) in session.editor.marks.iter().enumerate() {
                        if let CodeDraftSaveParamsImagesItemAnnotationMarksItem::V0(comment) = mark
                        {
                            let action_key = key.clone();
                            attachments =
                                attachments.child(
                                    Button::new(SharedString::from(format!(
                                        "code.image.comment.{index}"
                                    )))
                                    .label(format!("Comment: {}", comment.text))
                                    .disabled(!enabled)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(session) =
                                            this.annotation_sessions.get_mut(&action_key)
                                        {
                                            session.editor.selected = Some(index);
                                            cx.notify();
                                        }
                                    })),
                                );
                        }
                    }
                    let apply_key = key.clone();
                    attachments = attachments.child(
                        Button::new("code.image.apply")
                            .label("Apply image annotations")
                            .disabled(!enabled)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.begin_annotation_apply(
                                    apply_key.clone(),
                                    rendered.clone(),
                                    cx,
                                );
                                cx.notify();
                            })),
                    );
                    let discard_key = key.clone();
                    attachments = attachments.child(
                        Button::new("code.image.discard")
                            .label("Discard local image edits")
                            .disabled(closing || self.annotation_pending.is_some())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.annotation_sessions.remove(&discard_key);
                                this.preview = None;
                                cx.notify();
                            })),
                    );
                    if !current_image || session.image_snapshot != snapshot {
                        attachments = attachments
                            .child("Image changed; local annotations are retained for review.");
                    }
                } else {
                    attachments = attachments
                        .child("Image annotation capacity reached; existing edits are retained.");
                }
            } else {
                attachments = attachments.child("Loading image for annotation…");
            }
        }
        if let Some(target) = self.target() {
            let prefix = format!("{}:", owner_key(&target));
            let retained: Vec<_> = self
                .annotation_sessions
                .iter()
                .filter(|(key, session)| key.starts_with(&prefix) && session.is_dirty())
                .map(|(key, _)| key.clone())
                .collect();
            for (index, key) in retained.into_iter().enumerate() {
                attachments = attachments.child(
                    Button::new(SharedString::from(format!(
                        "code.image.retained.discard.{index}"
                    )))
                    .label("Discard retained local image edits")
                    .disabled(closing || self.annotation_pending.is_some())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.annotation_sessions.remove(&key);
                        this.preview = None;
                        cx.notify();
                    })),
                );
            }
        }
        attachments.into_any_element()
    }
    #[inline(never)]
    fn render_header(&mut self, closing: bool, cx: &mut Context<Self>) -> Div {
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .child(
                div()
                    .id("code.chat.status")
                    .role(Role::Status)
                    .aria_label(self.status.clone())
                    .child(self.status.clone()),
            )
            .when_some(self.platform.as_ref(), |view, platform| {
                view.child(
                    div()
                        .id("code.chat.platform-status")
                        .role(Role::Status)
                        .aria_label(platform.status.clone())
                        .child(platform.status.clone()),
                )
            })
            .child(Button::new("code.chat.open-fixture-folder").label("Open fixture folder").disabled(closing || !self.allowed(CodeMethod::CodeProjectOpen)).on_click(cx.listener(|this,_,_,cx|cx.emit(OpenFixtureProjectFolder{generation:this.state.generation.clone(),selection:this.state.selection.clone(),target:this.target()}))))
            .child("Desktop capture and dictation are unavailable.")
            .when_some(self.archive.clone(), |view, title| {
                view.child(
                    div()
                        .child(format!("Imported archive: {title} · read only"))
                        .child(
                            Button::new("code.archive.return")
                                .label("Return to selected chat draft")
                                .disabled(closing)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.archive = None;
                                    this.activate(window, cx);
                                    cx.notify();
                                })),
                        ),
                )
            })
            .child(
                div().flex().gap_2().children(
                    [
                        ("history", "History"),
                        ("library", "Library / import"),
                        ("context", "Context review"),
                        ("shelf", "Prompt shelf"),
                    ]
                    .into_iter()
                    .map(|(tab, label)| {
                        Button::new(SharedString::from(format!("code.chat.tab.{tab}")))
                            .label(label)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.tab = tab;
                                cx.notify();
                            }))
                    }),
                ),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        Input::new(&self.search)
                            .accessibility_id("code.chat.find")
                            .aria_label("Find throughout retained chat history"),
                    )
                    .child(
                        Button::new("code.chat.find.previous")
                            .label("Previous")
                            .disabled(closing)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.search_history(CodeHistoryFindParamsDirection::Previous);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("code.chat.find.next")
                            .label("Next")
                            .disabled(closing)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.search_history(CodeHistoryFindParamsDirection::Next);
                                cx.notify();
                            })),
                    ),
            )
    }
    #[inline(never)]
    fn render_controls(&mut self, closing: bool, busy: bool, cx: &mut Context<Self>) -> AnyElement {
        div()
            .flex()
            .gap_2()
            .child(
                Button::new("code.chat.save")
                    .label("Save complete draft")
                    .disabled(closing || busy)
                    .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
            )
            .child(
                Button::new("code.chat.send")
                    .label("Send prompt")
                    .disabled(closing || busy || !self.allowed(CodeMethod::CodeMessageSend))
                    .on_click(cx.listener(|this, _, window, cx| this.send_prompt(window, cx))),
            )
            .child(
                Button::new("code.chat.park")
                    .label("Park prompt")
                    .disabled(closing || busy)
                    .on_click(cx.listener(|this, _, window, cx| this.park(window, cx))),
            )
            .child(
                Button::new("code.chat.mode")
                    .label("Chat / Plan")
                    .disabled(closing)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.edit_attachment(
                            |d| {
                                d.mode = if matches!(d.mode, CodeDraftSaveParamsMode::Chat) {
                                    CodeDraftSaveParamsMode::Plan
                                } else {
                                    CodeDraftSaveParamsMode::Chat
                                }
                            },
                            cx,
                        )
                    })),
            )
            .child(
                Button::new("code.chat.choose-image")
                    .label("Choose image")
                    .disabled(
                        closing
                            || busy
                            || self
                                .platform
                                .as_ref()
                                .is_none_or(|platform| !platform.ready()),
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.begin_platform_action(Some(CodeAssetKind::Image), window, cx)
                    })),
            )
            .child(
                Button::new("code.chat.choose-conversation")
                    .label("Choose conversation export")
                    .disabled(
                        closing
                            || busy
                            || self
                                .platform
                                .as_ref()
                                .is_none_or(|platform| !platform.ready()),
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.begin_platform_action(Some(CodeAssetKind::Conversation), window, cx)
                    })),
            )
            .child(
                Button::new("code.chat.paste-native")
                    .label("Paste clipboard text")
                    .disabled(
                        closing
                            || busy
                            || self
                                .platform
                                .as_ref()
                                .is_none_or(|platform| !platform.ready()),
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.begin_platform_action(None, window, cx)
                    })),
            )
            .child(
                Button::new("code.chat.attach-image")
                    .label("Attach selected image")
                    .disabled(
                        self.image_grant.is_none() || !self.allowed(CodeMethod::CodeImageImport),
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.attach_image(cx);
                        cx.notify();
                    })),
            )
            .child(
                Button::new("code.chat.attach-annotation")
                    .label("Attach selected annotation")
                    .disabled(closing || self.annotation_grant.is_none())
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(annotation) = this.annotation_grant.take() {
                            this.edit_attachment(move |d| d.annotations.push(annotation), cx);
                        }
                    })),
            )
            .into_any_element()
    }
}
impl Render for CodeContextView {
    #[inline(never)]
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let closing = self.close_request.is_some();
        let composer = self.composer();
        let busy = composer.as_ref().is_none_or(|c| {
            c.read(cx).model.shelf.is_none() || c.read(cx).model.can_begin().is_err()
        });
        self.measurement_render = self.measurement_render.saturating_add(1);
        let body = match self.tab {
            "history" => self.render_history(closing, cx),
            "library" => self.render_library(closing, cx),
            "context" => self.render_context(closing, busy, cx),
            _ => self.render_shelf(&composer, closing, busy, cx),
        };
        let body = if let Some(binding) = self
            .measurement_select
            .as_ref()
            .and_then(CodeSelectMeasurement::paint_binding)
        {
            CodeSelectMeasuredHistory {
                inner: body,
                owner: cx.entity().downgrade(),
                generation: self.measurement_render,
                binding,
            }
            .into_any_element()
        } else {
            body
        };
        let body = CodePrependMeasuredHistory { inner:body, owner:cx.entity().downgrade(), generation:self.measurement_render }.into_any_element();
        let attachments = self.render_attachments(&composer, closing, window, cx);
        let composer = composer.map(|composer| {
            let inner = composer.into_any_element();
            let paint = self
                .measurement_save
                .as_ref()
                .and_then(CodeSaveMeasurement::paint_binding)
                .map(|b| (b, false))
                .or_else(|| {
                    self.measurement_draft
                        .as_ref()
                        .and_then(|m| m.persistence.paint_binding())
                        .map(|b| (b, true))
                });
            if let Some((binding, autosave)) = paint {
                CodeSaveMeasuredComposer {
                    inner,
                    owner: cx.entity().downgrade(),
                    generation: self.measurement_render,
                    binding,
                    autosave,
                }
                .into_any_element()
            } else {
                inner
            }
        });
        self.render_header(closing, cx)
            .child(body)
            .child(attachments)
            .children(composer)
            .child(self.render_controls(closing, busy, cx))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn annotation_replacement_requires_the_original_draft_and_current_owner() {
        use super::*;
        let image = CodeDraftSaveParamsImagesItem { id: "original".into(), name: "original.png".into(), mime: CodeDraftSaveParamsImagesItemMime::ImagePng, bytes: 10, annotation: None };
        let imported = CodeDraftSaveParamsImagesItem { id: "generated".into(), name: "annotated.png".into(), mime: CodeDraftSaveParamsImagesItemMime::ImagePng, bytes: 20, annotation: None };
        let snapshot = serde_json::to_string(&image).unwrap();
        assert_eq!(annotation_replacement_index(&[image.clone()], &snapshot, &imported, true), Some(0));
        assert_eq!(annotation_replacement_index(&[image.clone()], &snapshot, &imported, false), None);
        let mut changed = image.clone(); changed.name = "newer draft.png".into();
        assert_eq!(annotation_replacement_index(&[changed], &snapshot, &imported, true), None);
        assert_eq!(annotation_replacement_index(&[image, imported.clone()], &snapshot, &imported, true), None);
    }
    #[test]
    fn local_image_edits_block_close_until_applied_or_undone() {
        use super::*;
        let mut session = AnnotationSession { image_snapshot: "image".into(), initial_marks: "[]".into(), editor: image_annotation_editor::Editor::new(vec![]) };
        assert!(!session.is_dirty());
        assert!(session.editor.add_comment(CodeDraftSaveParamsImagesItemAnnotationMarksItemV1PointsItem { x: 0.5, y: 0.5 }, "note"));
        assert!(session.is_dirty());
        assert!(session.editor.undo());
        assert!(!session.is_dirty());
    }
    #[test]
    fn guarded_history_source_requires_same_lease_revision_and_forward_barrier() {
        use super::CodeContextView;
        use crate::host_service::MeasurementHistorySnapshot;
        let baseline = MeasurementHistorySnapshot { source_owner_id:"owner".into(), source_generation:"generation".into(), lease_id:"lease".into(), source_owner_epoch:"epoch".into(), store_generation:"store".into(), project_id:"fixture-project-history".into(), task_id:"fixture-history".into(), revision:serde_json::json!({"status":"current","taskRevision":7,"databaseEpoch":1}), source_serial:4, code_revision:Some(1), barrier:5 };
        let mut next=baseline.clone(); next.source_serial=5; next.barrier=6;
        assert!(CodeContextView::measurement_same_history_source(&baseline,&next));
        next.code_revision=Some(12);
        assert!(CodeContextView::measurement_causal_covers(&baseline,&next,12,3,3));
        assert!(!CodeContextView::measurement_causal_covers(&baseline,&next,13,3,3), "lagging source watermark cannot cover applied Code");
        assert!(!CodeContextView::measurement_causal_covers(&baseline,&next,12,4,3), "a forced barrier requires a new ACK");
        next.code_revision=None;
        assert!(!CodeContextView::measurement_causal_covers(&baseline,&next,12,3,3), "a non-Code observation cannot authorize an invalidation");
        next.revision["taskRevision"]=serde_json::json!(8);
        assert!(!CodeContextView::measurement_same_history_source(&baseline,&next));
        next=baseline.clone(); next.lease_id="other".into();
        assert!(!CodeContextView::measurement_same_history_source(&baseline,&next));
        next=baseline.clone(); next.barrier=4;
        assert!(!CodeContextView::measurement_same_history_source(&baseline,&next));
    }
    pub(super) mod task2b_autosave_red {
        include!("../tests/continuation_measurement/task2b_autosave_red.rs");
    }
    pub(super) mod task2b_selection_red {
        include!("../tests/continuation_measurement/task2b_selection_red.rs");
    }
    pub(super) mod task2b_persistence_red {
        include!("../tests/continuation_measurement/task2b_persistence_red.rs");
    }
    use super::*;
    use crate::{
        app_control,
        host_service::{HostConfig, HostOwner},
    };
    use ::core::prelude::v1::test;
    use std::{path::Path, time::Instant};
    #[gpui_kit::test]
    fn guarded_history_view_progresses_during_refresh_and_requires_post_force_ack(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (host,baseline)=crate::host_service::tests::inflight_guard_fixture();
        let service=CodeServiceHandle::new(host.clone(),"generation".into());
        let (root,cx)=cx.add_window_view(|window,cx| { let panel=cx.new(|cx|CodeContextView::new(service,"generation",window,cx)); gpui_kit::component::Root::new(panel,window,cx) });
        let panel=root.read_with(cx,|root,_|root.view().clone().downcast::<CodeContextView>().unwrap());
        cx.update(|_,cx|panel.update(cx,|view,_| {
            view.measurement_history_preparing=true;view.measurement_history_guard=Some(baseline);view.measurement_history_refresh=Some((1,0));view.measurement_history_generation=1;view.state.revision=musebench_core::protocol::Revision(10);
            view.cache.activate("fixture-history");
            let initial=view.cache.begin_page(PageKind::Latest).unwrap();
            let page:musebench_core::protocol::HistoryPage=serde_json::from_value(serde_json::json!({"messages":[{"id":"newest","role":"user","at":"now","textPreview":"saved","previewIncomplete":false,"captureTruncated":false,"bodyRef":"body","attachments":[]}],"nextCursor":"older","coverage":"app-received","total":10000})).unwrap();
            view.cache.apply_page("fixture-history",&initial,page).unwrap();
            assert!(view.measurement_history_guard_ready().unwrap(),"a current delivered source event extends the ACKed baseline while refresh remains pending");
            assert!(view.measurement_history_snapshot().unwrap().is_some());
            assert!(view.cache.begin_page(PageKind::Prepend).is_ok(),"the logical prepend can be admitted");
            view.measurement_force_history_barrier().unwrap();
            assert!(!view.measurement_history_guard_ready().unwrap(),"final barrier cannot use the prior event");
            crate::host_service::tests::inflight_guard_set_ready(&host,3);
            assert!(!view.measurement_history_guard_ready().unwrap(),"the older in-flight observation cannot satisfy the later barrier");
            assert!(view.measurement_history_refresh.is_some(),"a post-barrier observation must be admitted");
            crate::host_service::tests::inflight_guard_set_ready(&host,4);
            assert!(view.measurement_history_guard_ready().unwrap(),"the post-barrier ACK permits progress");
            assert!(view.cache.begin_page(PageKind::Prepend).is_ok());
        }));
    }
    #[gpui_kit::test]
    fn guarded_history_repaint_rearms_only_after_each_real_causal_guard(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (host,baseline)=crate::host_service::tests::inflight_guard_fixture();
        let service=CodeServiceHandle::new(host,"generation".into());
        let (root,cx)=cx.add_window_view(|window,cx|{let panel=cx.new(|cx|CodeContextView::new(service,"generation",window,cx));gpui_kit::component::Root::new(panel,window,cx)});
        let panel=root.read_with(cx,|root,_|root.view().clone().downcast::<CodeContextView>().unwrap());
        cx.update(|_,cx|panel.update(cx,|view,cx|{
            let target=Target{project_id:"fixture-project-history".into(),task_id:Some("fixture-history".into())};
            view.state.select(Some(target.clone()));view.state.revision=musebench_core::protocol::Revision(10);
            let owner=CodeInputOwner{id:"owner".into(),generation:"generation".into(),view:crate::continuation_measurement_ledger::ViewIdentity{id:"history".into(),epoch:view.state.selection_epoch},source_id:"history-source".into(),selection_epoch:view.state.selection_epoch};
            let ticket=CodeTicket{id:"history-read".into(),generation:"generation".into(),selection_epoch:view.state.selection_epoch,target:Some(target),method:CodeMethod::HistoryRead,tasks_query:None};
            view.measurement_history_preparing=true;view.measurement_history_guard=Some(baseline.clone());view.measurement_history_refresh=Some((1,0));
            view.measurement_history=Some(MeasuredHistoryPage{action_id:"action".into(),owner,ticket,baseline_revision:0,before_first:"before".into(),before_ids:Default::default(),removed_sha256:"a".repeat(64),anchor:MessageKey{task_id:"fixture-history".into(),message_id:"anchor".into()},anchor_offset_milli_px:0,applied:true,paint:None,failed:false,retry:false,completion_barrier:false,source:baseline});
            for generation in 1..=100 {
                view.measurement_history_generation=generation;view.measurement_history_checked=None;
                assert!(!view.measurement_request_history_repaint(cx),"unchecked guard cannot request a qualifying paint");
                assert!(view.measurement_history_guard_ready().unwrap(),"actual retained causal observation covers the Code watermark");
                assert!(view.measurement_request_history_repaint(cx),"current guard must request a fresh view paint");
                let page=view.measurement_history.as_ref().unwrap();assert!(page.paint.is_none()&&!page.completion_barrier,"notification is not paint or forced ACK evidence");
            }
            view.measurement_history_forced_generation=101;view.measurement_history_checked=None;
            assert!(!view.measurement_history_guard_ready().unwrap(),"a forced barrier still needs its own ACK");
            assert!(!view.measurement_request_history_repaint(cx));
            let page=view.measurement_history.as_mut().unwrap();
            page.paint=Some(CodeHistoryFacts {
                action_id:page.action_id.clone(), owner:page.owner.clone(), ticket:page.ticket.clone(),
                baseline_revision:0, revision:10, before_first:"old".into(), after_first:"new".into(),
                removed_sha256:"a".repeat(64), added_sha256:"b".repeat(64), anchor_id:"anchor".into(),
                anchor_offset_milli_px:0, layout_epoch:1, removed_count:100, added_count:100, loaded_count:600, total:10000,
            });
            page.completion_barrier=true;
            view.invalidate_history(true);
            assert!(view.measurement_history.as_ref().unwrap().paint.is_some());
            assert!(!view.measurement_history_guard_ready().unwrap(),"retaining an unchanged paint must not satisfy its final ACK");
            view.invalidate_history(false);
            assert!(view.measurement_history.as_ref().unwrap().paint.is_none(),"an unproved mutation still invalidates the paint");
        }));
    }
    #[gpui_kit::test]
    fn code_host_closed_before_initial_ready_leaves_waiting_status(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let host = crate::host_service::tests::disconnected_before_hello();
        let service = CodeServiceHandle::new(host, "generation".into());
        let (root, cx) = cx.add_window_view(|window, cx| {
            let panel = cx.new(|cx| CodeContextView::new(service, "generation", window, cx));
            gpui_kit::component::Root::new(panel, window, cx)
        });
        let panel = root.read_with(cx, |root, _| {
            root.view().clone().downcast::<CodeContextView>().unwrap()
        });
        cx.update(|window, cx| panel.update(cx, |view, cx| {
            assert_eq!(view.status, "Waiting for the owned Code host.");
            for _ in 0..2 {
                view.poll(window, cx);
                assert_eq!(view.status, "Owned Code host closed before it became ready; this session is unavailable.");
                assert!(!view.started);
                assert_eq!(view.service.pending_count(), 0);
                assert_eq!(view.state.pending_count(), 0);
                assert!(view.composer().is_none());
            }
        }));
    }
    fn send_wait(
        service: &mut CodeServiceHandle,
        operation: CodeOperation,
        target: Option<Target>,
    ) -> CodeResponse {
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            match service.send(CodeCommand {
                selection_epoch: 0,
                target: target.clone(),
                operation: operation.clone(),
            }) {
                Ok(()) => break,
                // Known pre-admission lock/budget contention has no source
                // request to replay. Never retry an unknown/terminal receipt.
                Err(musebench_bridge::HostError::Rejected) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(error) => panic!("fixture source admission failed: {error:?}"),
            }
        }
        loop {
            for event in service.poll() {
                if let CodeEvent::Completed { result, .. } = event {
                    return *result.unwrap();
                }
            }
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    fn snapshot(service: &mut CodeServiceHandle) -> CodeSnapshot {
        match send_wait(
            service,
            CodeOperation::CodeSnapshot(CodeSnapshotParams {}),
            None,
        )
        .result
        .unwrap()
        {
            CodeResult::CodeSnapshot(CodeData::Inline(snapshot)) => snapshot,
            _ => panic!("fixture snapshot"),
        }
    }
    fn poll_view(cx: &mut VisualTestContext, panel: &Entity<CodeContextView>) {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            cx.update(|window, cx| panel.update(cx, |panel, cx| panel.poll(window, cx)));
            if panel.read_with(cx, |panel, cx| {
                panel.service.pending_count() == 0
                    && !panel.refresh_needed
                    && panel.composer().is_some_and(|c| {
                        c.read(cx).model.shelf.is_some()
                            && !c.read(cx).model.is_pending()
                            && !c.read(cx).model.is_dirty()
                    })
            }) {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "native chat fixture request did not settle"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    fn drain_view(cx: &mut VisualTestContext, panel: &Entity<CodeContextView>) {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            cx.update(|window, cx| panel.update(cx, |p, cx| p.poll(window, cx)));
            if panel.read_with(cx, |p, _| {
                p.service.pending_count() == 0 && !p.refresh_needed
            }) {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "response delivery did not settle"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    fn assert_oversized_retained(cx: &mut VisualTestContext, panel: &Entity<CodeContextView>) {
        panel.read_with(cx, |p, cx| {
            let c = p.composer().unwrap();
            assert!(
                c.read(cx).input.read(cx).value().as_ref() == "x".repeat(16001),
                "async reply discarded the native buffer"
            );
            assert!(
                c.read(cx).error.is_some(),
                "async reply erased the buffer validation error"
            );
            assert!(
                !c.read(cx).model.is_pending(),
                "known receipt must finish bookkeeping"
            );
        });
    }
    #[gpui_kit::test]
    fn review_async_shelf_retains_oversized_native_buffer(cx: &mut TestAppContext) {
        native_fixture(cx, |cx, panel, _, _| {
            cx.update(|window, cx| {
                panel.update(cx, |p, cx| {
                    p.read_shelf(p.target().unwrap());
                    assert!(p
                        .service
                        .pending_tickets()
                        .any(|t| t.method == CodeMethod::CodePromptsRead));
                    p.composer().unwrap().update(cx, |c, cx| {
                        c.input
                            .update(cx, |i, cx| i.set_value("x".repeat(16001), window, cx))
                    });
                })
            });
            drain_view(cx, panel);
            assert_oversized_retained(cx, panel);
        });
    }
    #[gpui_kit::test]
    fn review_async_prompt_receipt_retains_oversized_native_buffer(cx: &mut TestAppContext) {
        native_fixture(cx, |cx, panel, _, _| {
            cx.update(|window, cx| {
                panel.update(cx, |p, cx| {
                    p.composer().unwrap().update(cx, |c, cx| {
                        c.input.update(cx, |i, cx| {
                            i.set_value("Park this owned prompt", window, cx)
                        })
                    });
                    p.save(window, cx);
                })
            });
            poll_view(cx, panel);
            cx.update(|window, cx| {
                panel.update(cx, |p, cx| {
                    p.park(window, cx);
                    assert!(p
                        .service
                        .pending_tickets()
                        .any(|t| t.method == CodeMethod::CodePromptsPark));
                    p.composer().unwrap().update(cx, |c, cx| {
                        c.input
                            .update(cx, |i, cx| i.set_value("x".repeat(16001), window, cx))
                    });
                })
            });
            drain_view(cx, panel);
            assert_oversized_retained(cx, panel);
            panel.read_with(cx, |p, cx| {
                assert_eq!(
                    p.composer()
                        .unwrap()
                        .read(cx)
                        .model
                        .shelf
                        .as_ref()
                        .unwrap()
                        .entries_inline()
                        .len(),
                    1
                )
            });
        });
    }
    #[gpui_kit::test]
    fn review_same_selection_refreshes_owned_controller_history(cx: &mut TestAppContext) {
        native_fixture(cx, |cx, panel, bootstrap, fixture| {
            let selected = snapshot(bootstrap);
            let target = selected.active.clone().unwrap();
            let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../..")
                .canonicalize()
                .unwrap();
            let write_history = |text: &str, append: bool| {
                // Mutate only this marked disposable fixture through the source's
                // real retained-history store, never a provider or installed DB.
                let output = std::process::Command::new(repo.join("artifacts/rust-migration/runtime-download/node.exe"))
                    .current_dir(&repo).arg("--input-type=module").arg("-e")
                    .arg("import {DatabaseSync} from 'node:sqlite'; import {createHistoryStore} from './src/controller/chat-history.mjs'; const db=new DatabaseSync(process.argv[1]); const h=createHistoryStore(db), task=process.argv[2]; for(let i=0;i<60;i++)h.put(task,{id:'review-before-'+i,role:'assistant',text:'Retained before '+i}); h.put(task,{id:'review-owned-old',role:'assistant',text:process.argv[3]}); for(let i=0;i<60;i++)h.put(task,{id:'review-after-'+i,role:'assistant',text:'Retained after '+i}); if(process.argv[4]==='true')h.put(task,{id:'review-owned-new',role:'assistant',text:'Appended while selected'}); db.close();")
                    .arg(fixture.join("profiles/run/musebench.sqlite")).arg(target.task_id.as_ref().unwrap()).arg(text).arg(append.to_string()).output().unwrap();
                assert!(
                    output.status.success(),
                    "{}",
                    String::from_utf8_lossy(&output.stderr)
                );
            };
            write_history("Before source change", false);
            cx.update(|_, cx| panel.update(cx, |p, _| p.load_page(PageKind::Latest)));
            drain_view(cx, panel);
            let (stale, epoch, anchor) = cx.update(|_, cx| {
                panel.update(cx, |p, _| {
                    let item_ix = p
                        .cache
                        .active()
                        .unwrap()
                        .messages
                        .iter()
                        .position(|m| m.key.message_id == "review-owned-old")
                        .unwrap();
                    p.list.scroll_to(ListOffset {
                        item_ix,
                        offset_in_item: px(7.),
                    });
                    (
                        p.cache.begin_page(PageKind::Latest).unwrap(),
                        p.state.selection_epoch,
                        p.list.logical_scroll_top(),
                    )
                })
            });
            let old_page = match send_wait(
                bootstrap,
                CodeOperation::HistoryRead(HistoryReadParams {
                    task_id: target.task_id.clone().unwrap(),
                    cursor: None,
                    page_size: Some(100),
                }),
                Some(target.clone()),
            )
            .result
            .unwrap()
            {
                CodeResult::HistoryRead(CodeData::Inline(page)) => page,
                _ => panic!("history page"),
            };
            // Retain an admitted read across the source change: refresh must
            // coalesce behind it rather than losing the invalidation.
            cx.update(|_, cx| {
                panel.update(cx, |p, _| {
                    p.load_page(PageKind::Latest);
                    assert!(p
                        .service
                        .pending_tickets()
                        .any(|t| t.method == CodeMethod::HistoryRead));
                })
            });
            write_history("Changed while selected", true);
            let refreshed = send_wait(
                bootstrap,
                CodeOperation::CodeRefresh(CodePlanApproveParams {
                    target: target.clone(),
                    expected: CodeProjectCreateParamsExpected {
                        selection: selected.selection,
                    },
                }),
                Some(target.clone()),
            );
            let changed_revision = match refreshed.result {
                Some(CodeResult::CodeRefresh(receipt)) => {
                    assert!(matches!(receipt.outcome, CodeOutcome::Applied));
                    receipt.state_revision
                }
                _ => panic!("owned refresh did not produce its receipt"),
            };
            // The source may coalesce an earlier unacknowledged invalidation
            // until its existing two-second resync deadline. A quiet consumer
            // is not evidence that this external revision has been delivered.
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                cx.update(|window, cx| panel.update(cx, |p, cx| p.poll(window, cx)));
                if panel.read_with(cx, |p, _| {
                    p.state.revision >= changed_revision
                        && p.service.pending_count() == 0
                        && !p.refresh_needed
                        && !p.history_refresh_needed
                }) {
                    break;
                }
                assert!(
                    Instant::now() < deadline,
                    "external source revision did not settle"
                );
                std::thread::sleep(Duration::from_millis(5));
            }
            cx.update(|_, cx| {
                panel.update(cx, |p, _| {
                    assert_eq!(p.state.selection_epoch, epoch);
                    assert!(same_target(&p.target(), &Some(target)));
                    let messages = &p.cache.active().unwrap().messages;
                    assert!(
                        messages
                            .iter()
                            .any(|m| m.key.message_id == "review-owned-new"),
                        "selected history missed appended source message"
                    );
                    assert!(messages
                        .iter()
                        .any(|m| m.key.message_id == "review-owned-old"
                            && m.preview.text_preview == "Changed while selected"));
                    let position = p.list.logical_scroll_top();
                    assert_eq!(position.item_ix, anchor.item_ix);
                    assert_eq!(position.offset_in_item, anchor.offset_in_item);
                    let task_id = p.cache.active_task_id().unwrap().to_owned();
                    assert_eq!(
                        p.cache.apply_page(&task_id, &stale, old_page),
                        Err(ModelError::Stale)
                    );
                })
            });
        });
    }
    #[gpui_kit::test]
    fn review_unknown_import_blocks_second_native_confirm_and_direct_mutations(
        cx: &mut TestAppContext,
    ) {
        native_fixture(cx, |cx, panel, _, _| {
            cx.update(|window, cx| {
                panel.update(cx, |p, cx| {
                    p.tab = "library";
                    let target = p.target().unwrap();
                    // This fake-response scenario grants presentation only;
                    // the source still rejects the invented import token.
                    for method in [
                        CodeMethod::CodeImportConfirm,
                        CodeMethod::CodeImportDiscard,
                        CodeMethod::CodeImageImport,
                    ] {
                        p.state
                            .snapshot
                            .as_mut()
                            .unwrap()
                            .capabilities
                            .availability
                            .get_mut(&method)
                            .unwrap()
                            .available = true;
                    }
                    p.imports.insert(
                        owner_key(&target),
                        CodeImportPreview {
                            token: "review-token".into(),
                            source_name: "Owned fake-response preview".into(),
                            source_digest: "fixture-digest".into(),
                            expires_at: "2099-01-01T00:00:00Z".into(),
                            skipped_conversations: 0,
                            text_bytes: 4,
                            simulation: None,
                            conversations: CodeData::Inline(vec![CodeImportConversation {
                                id: "review-confirm".into(),
                                title: "Owned conversation".into(),
                                format: "fixture".into(),
                                message_count: 1,
                                text_bytes: 4,
                                index_terms: 1,
                                omitted_messages: 0,
                                omitted_blocks: 0,
                                snippet: Some(CodeData::Inline("Text".into())),
                                duplicate: false,
                            }]),
                        },
                    );
                    cx.notify();
                });
                window.draw(cx).clear(cx);
            });
            let bounds = cx
                .debug_bounds("code.import.confirm.review-confirm")
                .unwrap();
            cx.simulate_click(bounds.center(), Modifiers::default());
            cx.update(|window, cx| {
                panel.update(cx, |p, _| {
                    let ticket = p
                        .service
                        .pending_tickets()
                        .find(|t| t.method == CodeMethod::CodeImportConfirm)
                        .unwrap()
                        .clone();
                    // The fake completion models a lost confirmation receipt;
                    // it deliberately never reconciles or replays that effect.
                    p.state
                        .apply(CodeEvent::Completed {
                            ticket,
                            result: Err(CodeFailure::Unknown),
                        })
                        .unwrap();
                });
                window.draw(cx).clear(cx);
            });
            cx.simulate_click(bounds.center(), Modifiers::default());
            cx.update(|_, cx| {
                panel.update(cx, |p, _| {
                    assert_eq!(
                        p.service
                            .pending_tickets()
                            .filter(|t| t.method == CodeMethod::CodeImportConfirm)
                            .count(),
                        1,
                        "second native confirm was submitted after Unknown"
                    );
                    let target = p.target().unwrap();
                    assert!(p
                        .send(
                            CodeOperation::CodeImportDiscard(CodeImportDiscardParams {
                                target: target.clone(),
                                expected: p.expected(),
                                token: "review-token".into()
                            }),
                            Some(target.clone()),
                            None
                        )
                        .is_none());
                    assert!(p
                        .send(
                            CodeOperation::CodeImageImport(CodeImageImportParams {
                                owner: target.clone(),
                                asset_capability: "fake-owned-grant".into(),
                                name: "fixture.png".into()
                            }),
                            Some(target.clone()),
                            None
                        )
                        .is_none());
                    let foreign = Target {
                        project_id: "another-owned-view".into(),
                        task_id: None,
                    };
                    p.state.select(Some(foreign.clone()));
                    // The frozen owner must remain fenced even after a route
                    // change, and caller metadata cannot disguise that owner.
                    for supplied in [target.clone(), foreign] {
                        assert!(p
                            .send(
                                CodeOperation::CodeImportConfirm(CodeImportConfirmParams {
                                    target: target.clone(),
                                    expected: p.expected(),
                                    token: "review-token".into(),
                                    ids: vec!["review-confirm".into()]
                                }),
                                Some(supplied),
                                None
                            )
                            .is_none());
                    }
                });
            });
        });
    }
    mod startup_route {
        include!("../tests/continuation_measurement/startup_route.rs");
    }
    fn native_fixture(
        cx: &mut TestAppContext,
        run: impl FnOnce(
            &mut VisualTestContext,
            &Entity<CodeContextView>,
            &mut CodeServiceHandle,
            &Path,
        ),
    ) {
        native_fixture_host(cx, |cx, panel, bootstrap, fixture, _| {
            run(cx, panel, bootstrap, fixture)
        });
    }
    fn native_fixture_host(
        cx: &mut TestAppContext,
        run: impl FnOnce(
            &mut VisualTestContext,
            &Entity<CodeContextView>,
            &mut CodeServiceHandle,
            &Path,
            &crate::host_service::HostHandle,
        ),
    ) {
        cx.update(gpui_kit::init);
        static NEXT_FIXTURE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let fixture = std::env::temp_dir().join(format!(
            "muse-native-chat-{}-{}-{}",
            std::process::id(),
            app_control::now_ms(),
            NEXT_FIXTURE.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir_all(fixture.join("profiles/run")).unwrap();
        std::fs::create_dir(fixture.join("project")).unwrap();
        std::fs::write(fixture.join(".musebench-rust-pilot-fixture.json"),r#"{"schemaVersion":1,"purpose":"MuseBench disposable Rust migration fixture","seed":20261105}"#).unwrap();
        let profile = Arc::new(
            musebench_platform::profile::PilotProfile::open(
                &fixture,
                &fixture.join("profiles/run"),
            )
            .unwrap(),
        );
        let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../..")
            .canonicalize()
            .unwrap();
        let (control, _) = app_control::channel("native-chat-test".into());
        let mut owner = HostOwner::launch(
            profile.clone(),
            HostConfig {
                directory: repo.clone(),
                node: repo.join("artifacts/rust-migration/runtime-download/node.exe"),
                generation: "native-chat-test".into(),
            },
            control,
        )
        .unwrap();
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let deadline = Instant::now() + Duration::from_secs(15);
            while !owner.handle.is_ready() {
                assert!(Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(5));
            }
            let mut bootstrap =
                CodeServiceHandle::new(owner.handle.clone(), "native-chat-test".into());
            let initial = snapshot(&mut bootstrap);
            let created = send_wait(
                &mut bootstrap,
                CodeOperation::CodeProjectCreate(CodeProjectCreateParams {
                    target: initial.active,
                    expected: CodeProjectCreateParamsExpected {
                        selection: initial.selection,
                    },
                    name: "Owned native chat".into(),
                    goals: "Fixture".into(),
                    context: String::new(),
                }),
                None,
            );
            assert!(matches!(
                created.result,
                Some(CodeResult::CodeProjectCreate(MutationReceipt {
                    outcome: CodeOutcome::Applied,
                    ..
                }))
            ));
            let selected = snapshot(&mut bootstrap);
            let target = selected.active.clone();
            let task = send_wait(
                &mut bootstrap,
                CodeOperation::CodeTaskCreate(CodeTaskCreateParams {
                    target: target.clone(),
                    expected: CodeProjectCreateParamsExpected {
                        selection: selected.selection,
                    },
                    request: "Owned local task".into(),
                    mode: CodeTaskCreateParamsMode::Manual,
                    run_options: None,
                }),
                target,
            );
            assert!(matches!(
                task.result,
                Some(CodeResult::CodeTaskCreate(MutationReceipt {
                    outcome: CodeOutcome::Applied,
                    ..
                }))
            ));
            let service = CodeServiceHandle::new(owner.handle.clone(), "native-chat-test".into());
            let (root, cx) = cx.add_window_view(|window, cx| {
                let panel =
                    cx.new(|cx| CodeContextView::new(service, "native-chat-test", window, cx));
                gpui_kit::component::Root::new(panel, window, cx)
            });
            let panel = root.read_with(cx, |root, _| {
                root.view().clone().downcast::<CodeContextView>().unwrap()
            });
            poll_view(cx, &panel);
            run(cx, &panel, &mut bootstrap, &fixture, &owner.handle);
            drop(panel);
            drop(root);
            drop(bootstrap);
        }));
        let cleanup = owner.shutdown();
        let confirmed = cleanup.fully_confirmed();
        let abort = if confirmed {
            None
        } else {
            Some(owner.abort_unknown())
        };
        drop(owner);
        drop(profile);
        if outcome.is_ok() && confirmed {
            std::fs::remove_dir_all(&fixture).unwrap();
        } else {
            eprintln!(
                "native fixture retained at {}: normal={cleanup:?}, abort={abort:?}",
                fixture.display()
            );
        }
        if let Err(panic) = outcome {
            std::panic::resume_unwind(panic);
        }
        assert!(
            confirmed,
            "native chat fixture shutdown failed: {cleanup:?}; abort={abort:?}"
        );
    }
    fn stage_native_platform(
        cx: &mut VisualTestContext,
        panel: &Entity<CodeContextView>,
        host: &crate::host_service::HostHandle,
        fixture: &Path,
        kind: CodeAssetKind,
    ) -> Box<dyn Fn()> {
        use crate::{code_platform::CodeUploadTask, code_platform_ui::test_support};
        let (binding, file_host) = cx.update(|_, cx| {
            panel.update(cx, |p, cx| {
                p.platform = Some(test_support::empty(host));
                p.platform.as_mut().unwrap().next_action().unwrap();
                (
                    p.platform_binding(cx).unwrap(),
                    test_support::file_host(p.platform.as_ref().unwrap()),
                )
            })
        });
        let (name, bytes) = match kind {
            CodeAssetKind::Image => ("platform.png", base64::engine::general_purpose::STANDARD.decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+/l9sAAAAASUVORK5CYII=").unwrap()),
            CodeAssetKind::Conversation => ("platform.json", br#"[{"name":"Native preview","chat_messages":[{"sender":"human","text":"Retained native fixture"}]}]"#.to_vec()),
        };
        let path = fixture.join(name);
        std::fs::write(&path, bytes).unwrap();
        let (grant, keep_epoch) = crate::platform_runtime::code_test_support::retained_grant(
            binding.document_epoch,
            kind.platform_purpose(),
        );
        let mut upload = CodeUploadTask::start(
            std::fs::File::open(path).unwrap(),
            file_host,
            binding,
            kind,
            Arc::new(std::sync::atomic::AtomicBool::new(true)),
            grant,
        )
        .unwrap();
        let deadline = Instant::now() + Duration::from_secs(15);
        let staged = loop {
            if let Some(result) = upload.poll() {
                break result.unwrap();
            }
            assert!(
                Instant::now() < deadline,
                "native platform test staging did not finish"
            );
            std::thread::sleep(Duration::from_millis(5));
        };
        cx.update(|_, cx| {
            panel.update(cx, |p, _| {
                let generation = p.state.generation.clone();
                let target = p.target().unwrap();
                let image = (kind == CodeAssetKind::Image)
                    .then(|| (staged.capability.clone(), staged.name.clone()));
                let conversation =
                    (kind == CodeAssetKind::Conversation).then(|| staged.capability.clone());
                assert!(p.set_picker_grants(&generation, &target, image, conversation));
                test_support::hold(p.platform.as_mut().unwrap(), staged);
            })
        });
        Box::new(keep_epoch)
    }
    #[gpui_kit::test]
    fn native_platform_attach_rechecks_actual_buffer_before_poll(cx: &mut TestAppContext) {
        native_fixture_host(cx, |cx, panel, _, fixture, host| {
            let _epoch = stage_native_platform(cx, panel, host, fixture, CodeAssetKind::Image);
            cx.update(|window, cx| {
                panel.update(cx, |p, cx| {
                    assert_eq!(p.service.pending_count(), 0);
                    assert!(p.allowed(CodeMethod::CodeImageImport));
                    let composer = p.composer().unwrap();
                    composer.update(cx, |c, cx| {
                        c.input.update(cx, |input, cx| {
                            input.set_value("Changed before next platform poll", window, cx)
                        })
                    });
                    p.attach_image(cx);
                    assert_eq!(
                        p.service.pending_count(),
                        0,
                        "stale native buffer admitted an image source request before poll"
                    );
                    assert_eq!(p.state.pending_count(), 0);
                })
            });
        });
    }
    #[gpui_kit::test]
    fn native_platform_prepare_rechecks_actual_mode_before_poll(cx: &mut TestAppContext) {
        native_fixture_host(cx, |cx, panel, _, fixture, host| {
            let _epoch =
                stage_native_platform(cx, panel, host, fixture, CodeAssetKind::Conversation);
            cx.update(|_, cx| {
                panel.update(cx, |p, cx| {
                    assert!(p.allowed(CodeMethod::CodeImportPrepare));
                    p.edit_attachment(|draft| draft.mode = CodeDraftSaveParamsMode::Plan, cx);
                    p.prepare_import(cx);
                    assert_eq!(
                        p.service.pending_count(),
                        0,
                        "stale native mode admitted import prepare before poll"
                    );
                    assert_eq!(p.state.pending_count(), 0);
                })
            });
        });
    }
    #[gpui_kit::test]
    fn native_platform_confirm_rechecks_actual_buffer_before_poll(cx: &mut TestAppContext) {
        native_fixture_host(cx, |cx, panel, _, fixture, host| {
            let _epoch =
                stage_native_platform(cx, panel, host, fixture, CodeAssetKind::Conversation);
            cx.update(|_, cx| panel.update(cx, |p, cx| p.prepare_import(cx)));
            drain_view(cx, panel);
            cx.update(|window, cx| {
                panel.update(cx, |p, cx| {
                    let target = p.target().unwrap();
                    assert!(p.allowed(CodeMethod::CodeImportConfirm));
                    let preview = p.imports.get(&owner_key(&target)).unwrap().clone();
                    let id = match preview.conversations {
                        CodeData::Inline(rows) => rows[0].id.clone(),
                        _ => panic!("inline owned preview"),
                    };
                    p.composer().unwrap().update(cx, |c, cx| {
                        c.input.update(cx, |input, cx| {
                            input.set_value("Changed after actual preview", window, cx)
                        })
                    });
                    assert!(
                        p.send_platform(
                            CodeOperation::CodeImportConfirm(CodeImportConfirmParams {
                                target: target.clone(),
                                expected: p.expected(),
                                token: preview.token,
                                ids: vec![id]
                            }),
                            Some(target),
                            cx
                        )
                        .is_none(),
                        "stale native buffer admitted import confirmation before poll"
                    );
                    assert_eq!(p.service.pending_count(), 0);
                    assert_eq!(p.state.pending_count(), 0);
                })
            });
        });
    }
    #[gpui_kit::test]
    fn native_platform_known_rejected_discard_recovers_but_unknown_stays_fenced(
        cx: &mut TestAppContext,
    ) {
        use crate::code_platform_ui::test_support;
        native_fixture_host(cx, |cx, panel, _, fixture, host| {
            let _epoch =
                stage_native_platform(cx, panel, host, fixture, CodeAssetKind::Conversation);
            cx.update(|_, cx| panel.update(cx, |p, cx| p.prepare_import(cx)));
            drain_view(cx, panel);
            cx.update(|_, cx| {
                panel.update(cx, |p, _| {
                    assert!(p.imports.contains_key(&owner_key(&p.target().unwrap())));
                    let platform = p.platform.as_mut().unwrap();
                    // The source expiry test supplies the actual expired-discard
                    // rejection; inject that terminal receipt at the native owner.
                    platform
                        .source_started("expired-discard".into(), CodeMethod::CodeImportDiscard);
                    platform.source_receipt(
                        "expired-discard",
                        CodeMethod::CodeImportDiscard,
                        &CodeOutcome::Rejected,
                    );
                })
            });
            let deadline = Instant::now() + Duration::from_secs(3);
            loop {
                cx.update(|window, cx| panel.update(cx, |p, cx| p.poll_platform(window, cx)));
                if panel.read_with(cx, |p, _| p.platform.as_ref().unwrap().ready()) {
                    break;
                }
                assert!(
                    Instant::now() < deadline,
                    "known rejected discard did not revoke staging and restore readiness"
                );
                std::thread::sleep(Duration::from_millis(5));
            }
            panel.read_with(cx, |p, _| {
                assert!(
                    p.imports.is_empty(),
                    "released native preview remained locally actionable"
                );
                assert!(!test_support::retains_grant(p.platform.as_ref().unwrap()));
            });
            assert_eq!(
                std::fs::read_dir(fixture.join("profiles/run/native-file-staging"))
                    .unwrap()
                    .count(),
                0
            );
            let _unknown_epoch =
                stage_native_platform(cx, panel, host, fixture, CodeAssetKind::Conversation);
            cx.update(|window, cx| {
                panel.update(cx, |p, cx| {
                    let platform = p.platform.as_mut().unwrap();
                    platform
                        .source_started("unknown-discard".into(), CodeMethod::CodeImportDiscard);
                    platform.source_receipt(
                        "unknown-discard",
                        CodeMethod::CodeImportDiscard,
                        &CodeOutcome::Unknown,
                    );
                    p.poll_platform(window, cx);
                    assert!(p.platform.as_ref().unwrap().is_unknown());
                    assert!(!p.platform.as_ref().unwrap().ready());
                    assert!(test_support::retains_grant(p.platform.as_ref().unwrap()));
                    let receipt = p
                        .close(
                            SurfaceClose::Begin {
                                request_id: "unknown-platform-close".into(),
                            },
                            window,
                            cx,
                        )
                        .unwrap();
                    assert!(receipt.unknown && !receipt.confirmed && !receipt.persisted);
                })
            });
            assert_eq!(
                std::fs::read_dir(fixture.join("profiles/run/native-file-staging"))
                    .unwrap()
                    .count(),
                1
            );
        });
    }
    #[gpui_kit::test]
    fn actual_controller_native_full_draft_unicode_hydration_park_restore_and_close(
        cx: &mut TestAppContext,
    ) {
        native_fixture(cx, |cx, panel, _, _| {
            // 24 KiB UTF-8 fits the source's 16,000 UTF-16 draft limit and forces a
            // real CodeText ContentRef through the actual source controller.
            let text = "界".repeat(8000);
            cx.update(|window, cx| {
                panel.update(cx, |panel, cx| {
                    let composer = panel.composer().unwrap();
                    composer.update(cx, |c, cx| {
                        c.input
                            .update(cx, |input, cx| input.set_value(text.clone(), window, cx));
                    });
                    panel.save(window, cx);
                })
            });
            poll_view(cx, panel);
            panel.read_with(cx, |p, cx| {
                let c = p.composer().unwrap();
                assert_eq!(c.read(cx).model.draft.text, text);
                assert!(!c.read(cx).model.is_dirty());
                assert!(!c.read(cx).model.is_pending());
                assert!(matches!(c.read(cx).model.state, DraftSaveState::Saved));
            });
            cx.update(|window, cx| panel.update(cx, |p, cx| p.park(window, cx)));
            poll_view(cx, panel);
            let id = panel.read_with(cx, |p, cx| {
                let c = p.composer().unwrap();
                assert_eq!(c.read(cx).model.draft.text, "");
                c.read(cx).model.shelf.as_ref().unwrap().entries_inline()[0]
                    .id
                    .clone()
            });
            cx.update(|window, cx| panel.update(cx, |p, cx| p.restore(id, window, cx)));
            poll_view(cx, panel);
            panel.read_with(cx, |p, cx| {
                assert_eq!(p.composer().unwrap().read(cx).model.draft.text, text)
            });
            cx.update(|window, cx| {
                panel.update(cx, |p, cx| {
                    let c = p.composer().unwrap();
                    c.update(cx, |c, cx| {
                        c.input.update(cx, |input, cx| {
                            input.replace_all("Autosaved 日本 🧭", window, cx)
                        })
                    });
                })
            });
            poll_view(cx, panel);
            panel.read_with(cx, |p, cx| {
                let c = p.composer().unwrap();
                assert_eq!(c.read(cx).model.draft.text, "Autosaved 日本 🧭");
                assert!(!c.read(cx).model.is_dirty());
            });
            let close = cx
                .update(|window, cx| {
                    panel.update(cx, |p, cx| {
                        p.close(
                            SurfaceClose::Begin {
                                request_id: "owned-close".into(),
                            },
                            window,
                            cx,
                        )
                    })
                })
                .unwrap();
            assert!(close.persisted && close.confirmed && !close.unknown);
            cx.update(|window, cx| {
                panel.update(cx, |p, cx| {
                    assert!(!p.resume_close("foreign-close", window, cx));
                    assert!(p.resume_close("owned-close", window, cx));
                    let c = p.composer().unwrap();
                    assert!(!c.read(cx).closing);
                    assert_eq!(c.read(cx).input.read(cx).value(), "Autosaved 日本 🧭");
                })
            });
            cx.update(|window, cx| {
                panel.update(cx, |p, cx| {
                    let c = p.composer().unwrap();
                    c.update(cx, |c, cx| {
                        c.input.update(cx, |input, cx| {
                            input.set_value("x".repeat(16001), window, cx)
                        })
                    });
                    let receipt = p
                        .close(
                            SurfaceClose::Begin {
                                request_id: "dirty-close".into(),
                            },
                            window,
                            cx,
                        )
                        .unwrap();
                    assert!(
                        receipt.dirty
                            && receipt.confirmed
                            && !receipt.persisted
                            && !receipt.unknown
                    );
                    assert!(p.resume_close("dirty-close", window, cx));
                    assert_eq!(
                        c.read(cx).input.read(cx).value().encode_utf16().count(),
                        16001
                    );
                    c.update(cx, |c, cx| {
                        c.input.update(cx, |input, cx| {
                            input.replace_all("Saved after resuming a dirty close", window, cx)
                        })
                    });
                })
            });
            poll_view(cx, panel);
        });
    }
}

#[cfg(test)]
mod measurement_history_admission_tests {
    fn ticket(method:super::CodeMethod,target:Option<super::Target>)->super::CodeTicket { super::CodeTicket{id:"ticket".into(),generation:"generation".into(),selection_epoch:1,target,method,tasks_query:None} }
    #[test]
    fn only_actual_history_conflicts_block_admission() {
        use super::*;
        let history=Target{project_id:"p".into(),task_id:Some("history".into())};
        let other=Target{project_id:"p".into(),task_id:Some("other".into())};
        for method in [CodeMethod::StateAck,CodeMethod::CodeSnapshot,CodeMethod::CodeTaskRead,CodeMethod::CodePromptsRead,CodeMethod::MessageTextRead] {
            assert!(!measurement_history_conflict(&ticket(method,Some(history.clone())),"generation",&history),"{method:?}");
        }
        assert!(measurement_history_conflict(&ticket(CodeMethod::HistoryRead,Some(history.clone())),"generation",&history));
        assert!(measurement_history_conflict(&ticket(CodeMethod::HistoryRead,None),"generation",&history));
        assert!(!measurement_history_conflict(&ticket(CodeMethod::HistoryRead,Some(other)),"generation",&history));
        assert!(measurement_history_conflict(&ticket(CodeMethod::CodeTaskSelect,Some(history.clone())),"generation",&history));
        assert!(measurement_history_conflict(&ticket(CodeMethod::CodeSnapshot,Some(history.clone())),"another-generation",&history));
    }
}

#[cfg(test)]
mod measurement_selection_admission_diagnostics_tests {
    fn ticket(id:&str,method:super::CodeMethod)->super::CodeTicket {
        super::CodeTicket{id:id.into(),generation:"generation".into(),selection_epoch:0,target:None,method,tasks_query:None}
    }
    #[test]
    fn unrelated_pending_read_does_not_hide_the_original_select_ticket() {
        use super::*;
        let mut state=CodeViewState::new("generation".into());
        let read=ticket("ordinary-read",CodeMethod::CodeSnapshot);
        state.begin(read.clone()).unwrap();
        let before=std::collections::BTreeSet::from([read.id.clone()]);
        let select=ticket("measured-select",CodeMethod::CodeTaskSelect);
        state.begin(select.clone()).unwrap();
        let pending=[read,select.clone()];
        let added=pending.iter().filter(|ticket|!before.contains(&ticket.id)).cloned().collect::<Vec<_>>();
        assert!(measured_selection_ticket_tracked(&added,Some("measured-select"),&state));
        assert!(!measured_selection_ticket_tracked(&added,None,&state));
        let untracked=ticket("untracked-select",CodeMethod::CodeTaskSelect);
        assert!(!measured_selection_ticket_tracked(&[untracked],Some("untracked-select"),&state));
        assert!(!measured_selection_ticket_tracked(&[],None,&state));
    }
}
