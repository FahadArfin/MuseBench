//! Native Work library. The injected mailbox is serviced by the shell's single host actor.
use crate::continuation_measurement_contract::{
    MeasurementAction, MeasurementError, MeasurementOperation, ValidatedMeasurementPlan,
};
use crate::continuation_measurement_ledger::{InputRequest, ViewIdentity};
use crate::continuation_measurement_work::*;
use crate::work_service::{WorkEvent, WorkServiceError, WorkServiceHandle, WorkTicket};
use gpui_kit::{
    component::{
        button::Button,
        input::{Input, InputEvent, InputState},
        Disableable,
    },
    prelude::FluentBuilder,
    *,
};
use musebench_core::{work_library::*, work_protocol::*};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, rc::Rc, time::Duration};

enum Pending {
    Page(LibraryTicket),
    Select(String, u64),
    Duplicate(String),
    Create { ticket: WorkTicket, kind: WorkKind },
    Refresh,
    Templates(u64),
    TemplateMutation,
    Office(WorkKind, u64, u64),
    Report(String, u64),
    Chunk(Box<Transfer>),
}
// Metadata from the actual sole-writer receipt, not a native-created document.
// The original mutation ticket survives chunk continuations. No capability is exposed.
struct CreatedDocument {
    ticket: WorkTicket,
    item_id: String,
    kind: WorkKind,
}
impl CreatedDocument {
    fn observed(ticket: WorkTicket, kind: WorkKind, value: &Value) -> Option<Self> {
        let item_id = value["itemId"].as_str()?;
        if !receipt_identity(&value["itemId"])
            || value["document"]["id"].as_str() != Some(item_id)
            || value["document"]["kind"] != serde_json::to_value(&kind).ok()?
            || value["revision"].as_u64() != Some(0)
            || value["document"]["revision"].as_u64() != Some(0)
            || value["canceled"] == true
            || value["cancelled"] == true
        {
            return None;
        }
        Some(Self {
            ticket,
            item_id: item_id.into(),
            kind,
        })
    }
    fn snapshot(&self) -> Value {
        json!({"generation":self.ticket.generation,"requestId":self.ticket.id,"itemId":self.item_id,"kind":self.kind,"revision":0})
    }
}
fn create_pending(purpose: &Pending) -> bool {
    match purpose {
        Pending::Create { .. } => true,
        Pending::Chunk(transfer) => create_pending(&transfer.purpose),
        _ => false,
    }
}
fn page_pending(purpose: &Pending) -> bool {
    match purpose {
        Pending::Page(_) => true,
        Pending::Chunk(transfer) => page_pending(&transfer.purpose),
        _ => false,
    }
}
struct Transfer {
    handle: String,
    total: usize,
    hash: String,
    text: String,
    purpose: Pending,
}
fn receipt_identity(value: &Value) -> bool {
    value.as_str().is_some_and(|id| {
        WorkRequest::ItemCommand(WorkItemCommand::Select { item_id: id.into() })
            .validate()
            .is_ok()
    })
}
fn document_receipt(value: &Value) -> bool {
    [
        &value["itemId"],
        &value["document"]["id"],
        &value["item"]["id"],
    ]
    .into_iter()
    .any(receipt_identity)
}
fn template_receipt(value: &Value) -> bool {
    value["removed"] == true
        || receipt_identity(&value["id"])
            && (value["favorite"].is_boolean()
                || value["title"].is_string() && value["kind"].is_string())
}
struct GoldenCreateAdmission {
    action_id: u64,
    ticket: WorkTicket,
    kind: WorkKind,
    empty_inventory: Value,
}
struct MeasuredWork {
    state: Rc<std::cell::RefCell<WorkMeasurementState>>,
    scroll: UniformListScrollHandle,
    layout: Rc<std::cell::Cell<u64>>,
    page: Option<(LibraryTicket, WorkTicket)>,
    input_visible: Rc<std::cell::Cell<bool>>,
    input_layout: Rc<std::cell::Cell<u64>>,
    input_paint: Rc<std::cell::Cell<u64>>,
    input_event: Rc<std::cell::RefCell<Option<(WorkInputEvidence, u64)>>>,
    // Populated only for an exact direct terminal receipt in the current poll.
    // The ordinary Pending::Select acceptance branch consumes it; transfers never do.
    direct_selection: Option<WorkTicket>,
}
enum WorkRowObserver {
    Search {
        visible: Rc<std::cell::Cell<bool>>,
        serial: Rc<std::cell::Cell<u64>>,
        layout: Rc<std::cell::Cell<u64>>,
        input_paint: Rc<std::cell::Cell<u64>>,
        input_event: Rc<std::cell::RefCell<Option<(WorkInputEvidence, u64)>>>,
        text: String,
        input: Option<Entity<InputState>>,
        state: Rc<std::cell::RefCell<WorkMeasurementState>>,
        view: ViewIdentity,
    },
    Consumer {
        state: Rc<std::cell::RefCell<WorkMeasurementState>>,
        serial: Rc<std::cell::Cell<u64>>,
        evidence: WorkRowLayoutEvidence,
    },
    #[cfg(test)]
    Probe {
        rows: Rc<std::cell::RefCell<Vec<String>>>,
        id: String,
    },
}
struct MeasuredWorkRow {
    inner: AnyElement,
    observer: WorkRowObserver,
}
impl IntoElement for MeasuredWorkRow {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}
impl Element for MeasuredWorkRow {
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
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.inner.prepaint(window, cx);
        let clip = window.content_mask().bounds;
        let viewport = Bounds::new(point(px(0.), px(0.)), window.viewport_size());
        let values = |r: Bounds<Pixels>| {
            [
                f32::from(r.origin.x),
                f32::from(r.origin.y),
                f32::from(r.size.width),
                f32::from(r.size.height),
            ]
        };
        // Only the real row's prepaint reaches here. measure_item only layouts its child.
        match &self.observer {
            WorkRowObserver::Search {
                visible,
                serial,
                layout,
                input_paint,
                input_event,
                text,
                input,
                state,
                view,
            } => {
                let state = state.borrow();
                if !state.deactivated() && state.view() == view {
                    let Some(next) = serial.get().checked_add(1) else { return; };
                    serial.set(next);
                    layout.set(next);
                    visible.set(
                        window.is_visible()
                            && bounds.intersects(&clip)
                            && bounds.intersects(&viewport)
                            && bounds.size.width > px(0.)
                            && bounds.size.height > px(0.),
                    );
                    if visible.get() && input_paint.get() == 0 && window.is_window_active()
                        && input.as_ref().is_some_and(|input| input.read(cx).focus_handle(cx).is_focused(window)) {
                        if let Some((event, handler_layout)) = input_event.borrow().as_ref() {
                            if &event.view == view && state.retained_action_id() == Some(event.action_id.as_str())
                                && text == &event.text && state.expected_query() == text.as_str() && next > *handler_layout {
                                input_paint.set(next);
                            }
                        }
                    }
                }
            }
            WorkRowObserver::Consumer {
                state,
                serial,
                evidence,
            } => {
                let Some(next) = serial.get().checked_add(1) else {
                    state.borrow_mut().fail("Work layout serial overflow");
                    return;
                };
                serial.set(next);
                let mut evidence = evidence.clone();
                evidence.layout_epoch = next;
                evidence.row_bounds = values(bounds);
                evidence.clip_bounds = values(clip);
                evidence.viewport_bounds = values(viewport);
                evidence.window_active = window.is_window_active();
                evidence.window_visible = window.is_visible();
                let mut state = state.borrow_mut();
                if state.observe_row_prepaint(evidence).is_err() {
                    state.fail("Work row prepaint rejected");
                }
            }
            #[cfg(test)]
            WorkRowObserver::Probe { rows, id } => {
                if bounds.intersects(&clip)
                    && bounds.intersects(&viewport)
                    && bounds.size.width > px(0.)
                    && bounds.size.height > px(0.)
                {
                    let mut rows = rows.borrow_mut();
                    if rows.len() < 32 && !rows.contains(id) {
                        rows.push(id.clone());
                    }
                }
            }
        }
    }
    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.inner.paint(window, cx);
    }
}
pub struct WorkPanel {
    files: Option<crate::work_files::WorkFiles>,
    file_purpose: Option<Pending>,
    pub model: WorkLibraryModel,
    service: WorkServiceHandle,
    navigation: Rc<dyn Fn(WorkNavigation)>,
    pending: BTreeMap<u64, Pending>,
    deferred_page: Option<LibraryTicket>,
    created: Option<CreatedDocument>,
    golden_creation: Option<GoldenCreateAdmission>,
    search: Option<Entity<InputState>>,
    rename: Option<Entity<InputState>>,
    subscriptions: Vec<Subscription>,
    templates_open: bool,
    favorites: bool,
    template_query: String,
    status: String,
    conversion_report: Option<String>,
    focus: Option<FocusHandle>,
    office_epoch: u64,
    template_epoch: u64,
    unresolved_mutation: bool,
    closing: bool,
    continuation_library: Option<Vec<Value>>,
    continuation_visible: Vec<String>,
    continuation_opened: Option<String>,
    measurement: Option<MeasuredWork>,
}
/// Local library drain only; document buffers and process cleanup have other owners.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WorkCloseState {
    pub pending: usize,
    pub unknown: bool,
    pub dirty: bool,
}
impl WorkPanel {
    pub fn close_state(&self) -> WorkCloseState {
        WorkCloseState {
            pending: self.pending.len()
                + usize::from(
                    self.files
                        .as_ref()
                        .is_some_and(|files| files.busy() && !files.unknown()),
                ),
            unknown: self.unresolved_mutation
                || self.files.as_ref().is_some_and(|files| files.unknown()),
            dirty: false,
        }
    }
    pub fn begin_close(&mut self) {
        if let Some(files) = &mut self.files {
            files.begin_close();
        }
        self.closing = true;
        if let Some(ticket) = self.deferred_page.take() {
            self.model.fail(&ticket, "Work search closed.");
        }
        self.deactivate();
    }
    /// Cancel only the local input fence after all admitted replies settled.
    pub fn resume_close(&mut self) -> bool {
        if self
            .files
            .as_mut()
            .is_some_and(|files| !files.resume_close())
        {
            return false;
        }
        if !self.pending.is_empty() || self.unresolved_mutation {
            return false;
        }
        self.closing = false;
        true
    }
    pub fn new(service: WorkServiceHandle, navigation: impl Fn(WorkNavigation) + 'static) -> Self {
        Self {
            files: None,
            file_purpose: None,
            model: WorkLibraryModel::new(service.generation()),
            service,
            navigation: Rc::new(navigation),
            pending: BTreeMap::new(),
            deferred_page: None,
            created: None,
            golden_creation: None,
            search: None,
            rename: None,
            subscriptions: vec![],
            templates_open: false,
            favorites: false,
            template_query: String::new(),
            status: String::new(),
            conversion_report: None,
            focus: None,
            office_epoch: 0,
            template_epoch: 0,
            unresolved_mutation: false,
            closing: false,
            continuation_library: None,
            continuation_visible: vec![],
            continuation_opened: None,
            measurement: None,
        }
    }
    pub fn attach_files(
        &mut self,
        host: &crate::host_service::HostHandle,
        profile: std::sync::Arc<musebench_platform::profile::PilotProfile>,
        window: &Window,
    ) -> Result<(), &'static str> {
        match crate::work_files::WorkFiles::new(host, profile, None, window) {
            Ok(files) => {
                self.files = Some(files);
                Ok(())
            }
            Err(error) => {
                self.status = "Native Work file picker unavailable.".into();
                Err(error)
            }
        }
    }
    fn pick_import(&mut self, kind: Option<WorkKind>) {
        if !self.files.as_ref().is_some_and(|files| files.ready()) {
            self.status = "Native Work picker unavailable.".into();
            return;
        }
        self.model.review = None;
        self.office_epoch += 1;
        if let Some(kind) = kind {
            self.file_purpose = Some(Pending::Office(
                kind.clone(),
                self.model.scope(),
                self.office_epoch,
            ));
            let extension = if matches!(&kind, WorkKind::Slides) {
                "pptx"
            } else {
                "docx"
            };
            self.files.as_mut().unwrap().import(
                "workOffice",
                json!({"type":"importOffice","kind":kind}),
                &[extension],
            );
        } else {
            self.file_purpose = Some(Pending::Refresh);
            self.files.as_mut().unwrap().import(
                "workPackage",
                json!({"type":"packageImport"}),
                &["musework"],
            );
        }
    }
    fn poll_files(&mut self, window: &mut Window, cx: &mut App) {
        let result = self.files.as_mut().and_then(|files| files.poll(window, cx));
        if let Some(value) = result {
            if let Some(purpose) = self.file_purpose.take() {
                self.result(purpose, value);
            }
        }
        if let Some(files) = &mut self.files {
            if files.unknown() {
                self.unresolved_mutation = true;
            }
            if self.closing && files.closed().is_err() {
                // A failed drain cannot be treated as an indefinitely pending
                // operation: its outcome is unknown and must block safe close.
                self.unresolved_mutation = true;
            }
        }
    }
    fn submit(&mut self, request: WorkRequest, purpose: Pending) {
        // A fetched chunk remains owned by its original request. Fencing new
        // commands must not discard an in-flight mutation's actual receipt.
        if self.closing && !matches!(purpose, Pending::Chunk(_)) {
            return;
        }
        match self.service.try_request(request) {
            Ok(t) => {
                if let Some(measured) = &mut self.measurement {
                    match &purpose {
                        Pending::Page(page) => measured.page = Some((page.clone(), t.clone())),
                        Pending::Select(id, _) => {
                            let expected = matches!(measured.state.borrow().active_operation(),Some(MeasurementOperation::LibrarySelectOnly(i)) if id == &format!("20261106-0000-4000-8000-{:012}",*i));
                            if expected
                                && measured
                                    .state
                                    .borrow_mut()
                                    .track_selection_ticket(t.clone())
                                    .is_err()
                            {
                                measured
                                    .state
                                    .borrow_mut()
                                    .fail("Work selection ticket rejected");
                            }
                        }
                        _ => {}
                    }
                }
                self.pending.insert(t.id, purpose);
            }
            Err(e) => self.terminal_failure(purpose, &e.to_string(), false),
        }
    }
    /// A chunk read is only a continuation: its terminal state belongs to the
    /// original operation. A lost mutation receipt must never invite replay.
    fn terminal_failure(&mut self, mut purpose: Pending, detail: &str, mut receipt_lost: bool) {
        let original = loop {
            match purpose {
                Pending::Chunk(transfer) => {
                    purpose = transfer.purpose;
                    receipt_lost = true;
                }
                original => break original,
            }
        };
        if matches!(&original, Pending::Page(ticket) if !self.model.is_current(ticket)) {
            return;
        }
        if let Some(measured) = &self.measurement {
            measured.state.borrow_mut().fail("Work request failed or outcome unknown");
        }
        if let Pending::Page(ticket) = &original {
            self.model.fail(ticket, detail);
        }
        let unknown_mutation = receipt_lost
            && matches!(
                original,
                Pending::Refresh
                    | Pending::Create { .. }
                    | Pending::Duplicate(_)
                    | Pending::TemplateMutation
                    | Pending::Select(_, _)
            );
        self.unresolved_mutation |= unknown_mutation;
        self.status = if unknown_mutation {
            "Outcome unknown: the Work change receipt could not be recovered. Refresh before another action; do not replay."
                .into()
        } else {
            detail.into()
        };
    }
    pub fn refresh(&mut self) {
        if self.closing {
            return;
        }
        self.conversion_report = None;
        let t = self.model.refresh(
            &self.model.query.clone(),
            self.model.kind.clone(),
            self.model.sort.clone(),
        );
        if self.pending.values().any(page_pending) {
            self.deferred_page = Some(t);
        } else {
            self.deferred_page = None;
            self.submit(self.model.request(&t), Pending::Page(t));
        }
    }
    pub fn set_query(&mut self, query: &str) {
        if self.closing || self.model.query == query.chars().take(500).collect::<String>() {
            return;
        }
        if let Some(measured) = &self.measurement {
            let state = measured.state.borrow();
            let wrong = state
                .active_operation()
                .is_some_and(|op| !matches!(op, MeasurementOperation::LibraryQuery(_)))
                && state.expected_query() != query;
            drop(state);
            if wrong {
                measured
                    .state
                    .borrow_mut()
                    .fail("Work query changed during noninput action");
            }
        }
        self.model.query = query.into();
        self.refresh();
    }
    /// Parent calls when leaving Work or closing its native view. Pending picker
    /// replies cannot resurrect an old review when the panel becomes visible again.
    pub fn deactivate(&mut self) {
        if let Some(measured) = &self.measurement {
            measured.state.borrow_mut().deactivate();
            measured.input_visible.set(false);
        }
        if let Some(files) = &mut self.files {
            files.set_visible(false);
        }
        self.office_epoch += 1;
        self.model.review = None;
        self.conversion_report = None;
    }
    pub fn select(&mut self, id: &str) {
        self.conversion_report = None;
        match self.model.select(id) {
            Ok(request) => self.submit(request, Pending::Select(id.into(), self.model.scope())),
            Err(e) => self.status = e.into(),
        }
    }
    pub fn open_selected(&mut self) {
        if let Some(id) = &self.model.selected {
            if let Some(item) = self.model.items.iter().find(|i| &i.id == id) {
                if item.legacy() {
                    self.status="Legacy artifact preserved. Review its conversion report before explicitly converting.".into();
                    return;
                }
                (self.navigation)(WorkNavigation::OpenEditor(id.clone()));
            }
        }
    }
    pub fn create(&mut self, kind: WorkKind) {
        // The native button and later finite fixture admission share this action.
        // A pending or unknown Create must never become an automatic retry.
        if self.closing || self.unresolved_mutation || self.pending.values().any(create_pending) {
            return;
        }
        let request = WorkRequest::ItemCommand(WorkItemCommand::Create {
            kind: kind.clone(),
            title: None,
            team: None,
        });
        match self.service.try_request(request) {
            Ok(ticket) => {
                self.created = None;
                self.pending
                    .insert(ticket.id, Pending::Create { ticket, kind });
            }
            Err(error) => self.status = error.to_string(),
        }
    }
    pub fn duplicate(&mut self) {
        if let Some(id) = self.model.selected.clone() {
            if !self.model.items.iter().any(|item| item.id == id) {
                return;
            }
            self.submit(
                WorkRequest::ItemCommand(WorkItemCommand::Duplicate {
                    item_id: id.clone(),
                    title: None,
                }),
                Pending::Duplicate(id),
            );
        }
    }
    #[cfg(test)]
    pub fn import_office(&mut self, kind: WorkKind) {
        self.model.review = None;
        self.office_epoch += 1;
        self.submit(
            WorkRequest::ItemCommand(WorkItemCommand::ImportOffice {
                kind: Some(kind.clone()),
                item_id: None,
                review_token: None,
                accept: None,
                reference: None,
            }),
            Pending::Office(kind, self.model.scope(), self.office_epoch),
        );
    }
    pub fn review_action(&mut self, accept: bool, reference: bool) {
        match self.model.take_review(accept, reference) {
            Ok(request) => {
                if !accept {
                    self.office_epoch += 1;
                    self.status = "Import review closed.".into();
                }
                self.submit(request, Pending::Refresh);
            }
            Err(e) => self.status = e.into(),
        }
    }
    fn templates(&mut self) {
        self.template_epoch += 1;
        self.submit(
            template_request(WorkTemplateAction::List, None, None),
            Pending::Templates(self.template_epoch),
        );
    }
    // Shared by the actual tab controls and their native input regression test.
    fn switch_tab(&mut self, templates: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.templates_open = templates;
        let query = if templates {
            self.template_query.clone()
        } else {
            self.model.query.clone()
        };
        if let Some(search) = &self.search {
            // set_value does not emit Change, so restoring the visible query
            // cannot overwrite the other tab's independent filter.
            search.update(cx, |input, cx| input.set_value(query, window, cx));
        }
        if templates {
            self.templates();
        }
        cx.notify();
    }
    pub fn load_more(&mut self) {
        if let Some(t) = self.model.next_page() {
            self.submit(self.model.request(&t), Pending::Page(t));
        }
    }
    pub fn snapshot(&self) -> Value {
        json!({"route":"work","query":self.model.query,"kind":self.model.kind,"sort":self.model.sort,"selectedItemId":self.model.selected,"loaded":self.model.items.len(),"retainedSummaryBytes":self.model.retained_bytes(),"loading":self.model.loading,"hasMore":self.model.cursor.is_some(),"templates":self.model.templates.len(),"reviewOpen":self.model.review.is_some(),"pending":self.pending.len(),"thumbnailRuntime":"awaiting-managed-grants","status":self.status,"created":self.created.as_ref().map(CreatedDocument::snapshot)})
    }
    /// Finite registered native coordinator only. The page/wire has no such action API.
    /// Returns actual source metadata; it never supplies a document or selected ID.
    pub(crate) fn golden_create(
        &mut self,
        action_id: u64,
        kind: WorkKind,
    ) -> Result<Option<(Value, Value)>, String> {
        if action_id == 0
            || self.closing
            || self.close_state().unknown
            || self.model.error.is_some()
        {
            return Err("Native Create source unavailable or unknown".into());
        }
        if let Some(admission) = &self.golden_creation {
            if admission.action_id != action_id
                || serde_json::to_value(&admission.kind).map_err(|_| "Create kind serialization")?
                    != serde_json::to_value(&kind).map_err(|_| "Create kind serialization")?
            {
                return Err("Native Create action changed; never replay".into());
            }
            if self.pending.values().any(create_pending) {
                return Ok(None);
            }
            let created = self
                .created
                .as_ref()
                .ok_or("Native Create completed without an actual creation receipt")?;
            if created.ticket != admission.ticket {
                return Err("Native Create receipt belongs to another request".into());
            }
            return Ok(Some((
                created.snapshot(),
                admission.empty_inventory.clone(),
            )));
        }
        if self.close_state().pending != 0 || self.model.loading {
            return Ok(None);
        }
        if !self.model.query.is_empty()
            || self.model.kind.is_some()
            || self.favorites
            || self.templates_open
            || !self.model.items.is_empty()
            || self.model.cursor.is_some()
            || self.model.revision.is_none()
        {
            return Err(
                "Native Create requires the complete source-loaded unfiltered empty Work library"
                    .into(),
            );
        }
        let empty_inventory = json!({"revision":self.model.revision,"items":0,"complete":true});
        self.create(kind.clone()); // Same actual ordinary native button action; no alternate writer.
        let ticket = self
            .pending
            .values()
            .find_map(|p| match p {
                Pending::Create { ticket, .. } => Some(ticket.clone()),
                _ => None,
            })
            .ok_or("Native Create was not admitted")?;
        self.golden_creation = Some(GoldenCreateAdmission {
            action_id,
            ticket,
            kind,
            empty_inventory,
        });
        Ok(None)
    }
    /// Private native golden admission reuses the ordinary select/open callbacks.
    pub(crate) fn golden_open(&mut self, id: &str) -> Result<bool, String> {
        if crate::native_work_golden::planned_item().as_deref() != Some(id)
            || self.closing
            || self.unresolved_mutation
            || self.model.error.is_some()
        {
            return Err("Golden native Work admission rejected".into());
        }
        if !self.pending.is_empty() || self.model.loading {
            return Ok(false);
        }
        if !self.model.items.iter().any(|item| item.id == id) {
            if self.model.cursor.is_some() {
                self.load_more();
                return Ok(false);
            }
            return Err("Prepared golden source item missing".into());
        }
        if self.model.selected.as_deref() != Some(id) {
            self.select(id);
            return Ok(false);
        }
        if self.continuation_opened.as_deref() != Some(id) {
            self.open_selected();
            self.continuation_opened = Some(id.into());
        }
        Ok(self.continuation_opened.as_deref() == Some(id))
    }
    pub(crate) fn continuation_action(
        &mut self,
        action: crate::continuation_workloads::surfaces::Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<crate::continuation_workloads::surfaces::Observation, String> {
        use crate::continuation_workloads::surfaces::{Action, InputView, Observation};
        if self.closing || self.unresolved_mutation || self.model.error.is_some() {
            return Err("native Work library unavailable/unknown".into());
        }
        if !self.pending.is_empty() || self.model.loading {
            return Ok(Observation::Pending);
        }
        match action {
            Action::EditorOpen | Action::EncodingOpen => {
                let id = if action == Action::EncodingOpen {
                    "20261106-0000-4000-8000-000000000004"
                } else {
                    "20261106-0000-4000-8000-000000000000"
                };
                if !self.model.items.iter().any(|item| item.id == id) {
                    if self.model.cursor.is_some() {
                        self.load_more();
                        return Ok(Observation::Pending);
                    }
                    return Err("fixed continuation editor source item missing".into());
                }
                if self.model.selected.as_deref() != Some(id) {
                    self.select(id);
                    return Ok(Observation::Pending);
                }
                if self.continuation_opened.as_deref() != Some(id) {
                    self.open_selected();
                    self.continuation_opened = Some(id.into());
                }
                Ok(Observation::Complete)
            }
            Action::LibraryOpen => {
                if self.model.cursor.is_some() {
                    self.load_more();
                    return Ok(Observation::Pending);
                }
                if self.model.items.len() != 200 {
                    return Err("source Work library does not contain 200 items".into());
                }
                let mut rows = self
                    .model
                    .items
                    .iter()
                    .map(|i| json!({"id":i.id,"title":i.title,"kind":i.kind}))
                    .collect::<Vec<_>>();
                rows.sort_by(|a, b| a["id"].as_str().cmp(&b["id"].as_str()));
                self.continuation_library = Some(rows);
                Ok(Observation::Complete)
            }
            Action::LibraryQuery => {
                let Some(search) = &self.search else {
                    return Ok(Observation::Pending);
                };
                search.update(cx, |input, cx| input.focus(window, cx));
                Ok(Observation::Input(InputView {
                    view_id: "native-work-query".into(),
                    epoch: 1,
                    text: search.read(cx).value().to_string(),
                    focused: window.is_window_active()
                        && search.read(cx).focus_handle(cx).is_focused(window),
                    visible: window.is_visible(),
                    editable: true,
                }))
            }
            Action::LibrarySelect => {
                if self.model.query != "Synthetic library 00" || self.model.items.len() != 100 {
                    return Err("native Work filtered source view differs".into());
                }
                let id = "20261106-0000-4000-8000-000000000000";
                if self.model.selected.as_deref() != Some(id) {
                    self.select(id);
                    return Ok(Observation::Pending);
                }
                if self.continuation_opened.as_deref() != Some(id) {
                    self.open_selected();
                    self.continuation_opened = Some(id.into());
                }
                Ok(Observation::Complete)
            }
            Action::Observe => {
                let rows = self
                    .continuation_library
                    .as_ref()
                    .ok_or("actual source Work inventory was not read")?;
                Ok(Observation::Semantic(
                    json!({"count":rows.len(),"itemsSha256":format!("{:x}",Sha256::digest(serde_json::to_vec(rows).map_err(|e|e.to_string())?)),"query":self.model.query,"filteredCount":self.model.items.len(),"visibleIds":self.continuation_visible,"selectedId":self.model.selected}),
                ))
            }
            _ => Err("unsupported fixed native Work library action".into()),
        }
    }
    pub fn poll(&mut self) -> bool {
        let events = self.service.poll();
        self.process_work_events(events)
    }
    fn process_work_events(&mut self, events: Vec<WorkEvent>) -> bool {
        let changed = !events.is_empty();
        for event in events {
            match event {
                WorkEvent::Invalidated { generation, .. } => {
                    if generation == self.model.generation {
                        self.refresh();
                    }
                }
                WorkEvent::Completed { ticket, result } => {
                    if ticket.generation != self.model.generation {
                        continue;
                    }
                    let Some(purpose) = self.pending.remove(&ticket.id) else {
                        continue;
                    };
                    match result {
                        Ok(value) => {
                            let mut unsupported_selection = false;
                            if let Some(measured) = &mut self.measurement {
                                measured.direct_selection = None;
                                if let Pending::Select(id, _) = &purpose {
                                    // Bind the current adapter's closed direct receipt shape.
                                    // A selectedItemId mixed with a descriptor is not terminal proof.
                                    let direct = value
                                        .as_object()
                                        .is_some_and(|fields| fields.len() == 1)
                                        && value["selectedItemId"].as_str() == Some(id.as_str());
                                    if direct {
                                        measured.direct_selection = Some(ticket.clone());
                                    } else {
                                        unsupported_selection = true;
                                    }
                                }
                            }
                            self.result(purpose, value);
                            if let Some(measured) = &mut self.measurement {
                                measured.direct_selection = None;
                                if unsupported_selection {
                                    measured.state.borrow_mut().fail("Work transferred or unsupported selection receipt is unqualified");
                                }
                            }
                        }
                        Err(e) => self.terminal_failure(
                            purpose,
                            &e.to_string(),
                            matches!(e, WorkServiceError::Unknown | WorkServiceError::Message(_)),
                        ),
                    }
                }
            }
            if !self.closing && !self.pending.values().any(page_pending) {
                if let Some(ticket) = self.deferred_page.take() {
                    self.submit(self.model.request(&ticket), Pending::Page(ticket));
                }
            }
        }
        changed
    }
    fn result(&mut self, purpose: Pending, value: Value) {
        // Check the original mutation purpose before generic descriptor/chunk handling.
        // A cancellation-bearing envelope must never shed uncertainty through a transfer.
        if create_pending(&purpose)
            && (value.get("canceled").is_some() || value.get("cancelled").is_some())
        {
            let bare = matches!(&purpose, Pending::Create { .. })
                && value.as_object().is_some_and(|fields| {
                    fields.iter().all(|(name, result)| {
                        matches!(name.as_str(), "canceled" | "cancelled")
                            && result.as_bool() == Some(true)
                    })
                });
            if !bare {
                self.terminal_failure(purpose, "Contradictory Work creation receipt", true);
            }
            return;
        }
        if !matches!(purpose, Pending::Chunk(_)) {
            if let Some(handle) = value["handle"].as_str() {
                let total = value["totalBytes"].as_u64().and_then(|n| usize::try_from(n).ok()).unwrap_or(0);
                let hash = value["sha256"].as_str().unwrap_or("");
                let reserved: usize = self
                    .pending
                    .values()
                    .filter_map(|pending| match pending {
                        Pending::Chunk(transfer) => Some(transfer.total),
                        _ => None,
                    })
                    .fold(0usize, usize::saturating_add);
                if total == 0
                    || total > 16 * 1024 * 1024 + WORK_INLINE_BYTES
                    || reserved.saturating_add(total) > 32 * 1024 * 1024
                    || hash.len() != 64
                {
                    self.terminal_failure(
                        purpose,
                        "Invalid Work snapshot descriptor or native review bounds exceeded.",
                        true,
                    );
                    return;
                }
                let transfer = Transfer {
                    handle: handle.into(),
                    total,
                    hash: hash.into(),
                    text: String::new(),
                    purpose,
                };
                self.submit(
                    WorkRequest::DocumentReadChunk(WorkReadChunkRequest {
                        handle: handle.into(),
                        cursor: 0,
                    }),
                    Pending::Chunk(Box::new(transfer)),
                );
                return;
            }
        }
        match purpose {
            Pending::Page(t) => {
                if !self.model.is_current(&t) {
                    return;
                }
                let previous = if t.page == 0 {
                    0
                } else {
                    self.model.items.len()
                };
                let result = serde_json::from_value::<WorkLibraryPage>(value)
                    .map_err(|_| "Invalid Work library response")
                    .and_then(|p| self.model.accept_page(&t, p));
                if let Err(e) = result {
                    self.terminal_failure(Pending::Page(t), e, false);
                } else {
                    self.measurement_applied_page(&t, previous);
                }
            }
            Pending::Select(id, scope) => {
                if value["selectedItemId"].as_str() != Some(&id) {
                    self.terminal_failure(
                        Pending::Select(id, scope),
                        "Invalid Work selection receipt",
                        true,
                    );
                } else {
                    if scope == self.model.scope() && self.model.selected.as_deref() == Some(&id) {
                        self.status = format!("Selected {id}");
                    }
                    self.measurement_selection_accepted(&id, scope);
                }
            }
            Pending::Duplicate(source) => match self.model.duplicate_result(&source, &value) {
                Ok(_) => self.refresh(),
                Err(e) => self.terminal_failure(Pending::Duplicate(source), e, true),
            },
            Pending::Create { ticket, kind } => {
                let Some(created) = CreatedDocument::observed(ticket.clone(), kind.clone(), &value)
                else {
                    self.terminal_failure(
                        Pending::Create { ticket, kind },
                        "Invalid Work creation receipt",
                        true,
                    );
                    return;
                };
                self.status = "Work creation acknowledged.".into();
                self.created = Some(created);
                self.refresh();
            }
            Pending::Refresh => {
                if value["canceled"] != true && value["cancelled"] != true {
                    if !document_receipt(&value) {
                        self.terminal_failure(
                            Pending::Refresh,
                            "Invalid Work mutation receipt",
                            true,
                        );
                        return;
                    }
                    self.refresh();
                    self.status = "Work change acknowledged.".into();
                }
            }
            Pending::Templates(epoch) => {
                if epoch == self.template_epoch {
                    if let Err(e) = self.model.accept_templates(&value) {
                        self.status = e.into();
                    }
                }
            }
            Pending::TemplateMutation => {
                if template_receipt(&value) {
                    self.templates();
                } else {
                    self.terminal_failure(
                        Pending::TemplateMutation,
                        "Invalid Work template mutation receipt",
                        true,
                    );
                }
            }
            Pending::Office(kind, scope, epoch) => {
                if epoch == self.office_epoch
                    && scope == self.model.scope()
                    && value["canceled"] != true
                    && value["cancelled"] != true
                {
                    if let Err(e) = self.model.set_review(&value, kind) {
                        self.status = e.into();
                    }
                }
            }
            Pending::Report(id, scope) => {
                if scope == self.model.scope() && self.model.selected.as_deref() == Some(&id) {
                    self.conversion_report = Some(value["report"].to_string());
                }
            }
            Pending::Chunk(mut transfer) => {
                let Ok(chunk) = serde_json::from_value::<WorkReadChunk>(value) else {
                    self.terminal_failure(
                        Pending::Chunk(transfer),
                        "Invalid Work snapshot chunk.",
                        true,
                    );
                    return;
                };
                if chunk.validate().is_err()
                    || chunk.text.is_empty()
                    || transfer.text.len() + chunk.text.len() > transfer.total
                {
                    self.terminal_failure(
                        Pending::Chunk(transfer),
                        "Invalid Work snapshot length.",
                        true,
                    );
                    return;
                }
                transfer.text.push_str(&chunk.text);
                if let Some(next) = chunk.next_cursor {
                    if next != transfer.text.len() {
                        self.terminal_failure(
                            Pending::Chunk(transfer),
                            "Invalid Work snapshot cursor.",
                            true,
                        );
                        return;
                    }
                    self.submit(
                        WorkRequest::DocumentReadChunk(WorkReadChunkRequest {
                            handle: transfer.handle.clone(),
                            cursor: next,
                        }),
                        Pending::Chunk(transfer),
                    );
                } else if transfer.text.len() == transfer.total
                    && format!("{:x}", Sha256::digest(transfer.text.as_bytes())) == transfer.hash
                {
                    match serde_json::from_str(&transfer.text) {
                        Ok(value) => self.result(transfer.purpose, value),
                        Err(_) => self.terminal_failure(
                            transfer.purpose,
                            "Invalid Work snapshot JSON.",
                            true,
                        ),
                    }
                } else {
                    self.terminal_failure(transfer.purpose, "Work snapshot digest mismatch.", true);
                }
            }
        }
    }
    fn initialize(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.search.is_some() {
            return;
        }
        let search =
            cx.new(|cx| InputState::new(window, cx).placeholder("Search Work items or templates"));
        self.subscriptions.push(cx.subscribe_in(
            &search,
            window,
            |this, input, event, window, cx| {
                if matches!(event, InputEvent::Change) {
                    let query = input.read(cx).value().to_string();
                    if query != this.model.query {
                        crate::continuation_workloads::surfaces::native_input_at_frame(
                            "native-work-query",
                            1,
                            &query,
                            window.is_window_active()
                                && input.read(cx).focus_handle(cx).is_focused(window),
                            window,
                        );
                    }
                    if this.templates_open {
                        this.template_query = query;
                    } else {
                        this.set_query(&query);
                        if let Some(measured) = &this.measurement {
                            let state = measured.state.borrow();
                            if state.awaiting_query(&query) && state.input_request().is_some() {
                                let request = state.input_request().unwrap();
                                let observed = WorkInputEvidence {
                                    action_id: request.action_id,
                                    view: state.view().clone(),
                                    source_id: state.source().into(),
                                    revision: state.last_revision(),
                                    query_scope: this.model.scope(),
                                    input_serial: request.input_serial,
                                    text: query,
                                    handler_observed: true,
                                    focused: window.is_window_active()
                                        && input.read(cx).focus_handle(cx).is_focused(window),
                                    visible: window.is_visible() && measured.input_visible.get(),
                                    editable: !this.closing,
                                };
                                drop(state);
                                if measured.state.borrow_mut().observe_input(observed.clone()).is_err() {
                                    measured
                                        .state
                                        .borrow_mut()
                                        .fail("Work actual input handler rejected");
                                } else {
                                    measured.input_paint.set(0);
                                    *measured.input_event.borrow_mut() = Some((observed, measured.input_layout.get()));
                                }
                            }
                        }
                    }
                    cx.notify();
                }
            },
        ));
        self.search = Some(search);
        self.rename = Some(cx.new(|cx| InputState::new(window, cx).placeholder("New item title")));
        self.focus = Some(cx.focus_handle());
        self.refresh();
        cx.spawn_in(window, async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(20))
                .await;
            if this
                .update_in(cx, |this, window, cx| {
                    let changed = this.poll();
                    this.poll_files(window, cx);
                    if changed || this.files.is_some() {
                        cx.notify();
                    }
                })
                .is_err()
            {
                break;
            }
        })
        .detach();
    }
}
impl WorkPanel {
    #[inline(never)]
    fn render_list(&self, cx: &mut Context<Self>) -> AnyElement {
        let weak = cx.entity().downgrade();
        let template_ids: Vec<_> = self
            .model
            .visible_templates(&self.template_query, self.favorites)
            .iter()
            .map(|t| t.id.clone())
            .collect();
        let count = if self.templates_open {
            template_ids.len()
        } else {
            self.model.items.len()
        };
        let showing_templates = self.templates_open;
        let list =
            uniform_list("work.library.rows", count, move |range, _, cx| {
                weak.update(cx, |this, cx| {
                    if crate::continuation_workloads::active() {
                        this.continuation_visible = range
                            .clone()
                            .filter_map(|i| this.model.items.get(i).map(|item| item.id.clone()))
                            .collect();
                    }
                    range
                        .filter_map(|index| {
                            if showing_templates {
                                let template = this
                                    .model
                                    .templates
                                    .iter()
                                    .find(|t| t.id == template_ids[index])?
                                    .clone();
                                let id = template.id.clone();
                                let favorite_id = id.clone();
                                Some(
                                    div()
                                        .h(px(64.))
                                        .flex()
                                        .gap_2()
                                        .items_center()
                                        .child(
                                            Button::new(SharedString::from(format!(
                                                "work.template.{id}"
                                            )))
                                            .label(template.title)
                                            .accessibility_id(format!("work.template.{id}"))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.submit(
                                                    template_request(
                                                        WorkTemplateAction::Create,
                                                        Some(id.clone()),
                                                        None,
                                                    ),
                                                    Pending::Refresh,
                                                );
                                                cx.notify();
                                            })),
                                        )
                                        .child(
                                            Button::new(SharedString::from(format!(
                                                "work.favorite.{favorite_id}"
                                            )))
                                            .label(if template.favorite {
                                                "Unfavorite"
                                            } else {
                                                "Favorite"
                                            })
                                            .accessibility_id(format!(
                                                "work.favorite.{favorite_id}"
                                            ))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if let Ok(request) = this.model.favorite_template(
                                                    &favorite_id,
                                                    !template.favorite,
                                                ) {
                                                    this.submit(request, Pending::TemplateMutation);
                                                }
                                                cx.notify();
                                            })),
                                        )
                                        .into_any_element(),
                                )
                            } else {
                                let item = this.model.items.get(index)?.clone();
                                let id = item.id.clone();
                                let measurement_id = this.measurement.as_ref().map(|_| id.clone());
                                let selected = this.model.selected.as_deref() == Some(&id);
                                let label = format!(
                                    "{}{} · {}{}",
                                    if selected { "Selected: " } else { "" },
                                    item.title,
                                    item.kind,
                                    if item.legacy() {
                                        " · Legacy (preserved)"
                                    } else {
                                        ""
                                    }
                                );
                                let row = div()
                                    .h(px(64.))
                                    .flex()
                                    .items_center()
                                    .child(
                                        Button::new(SharedString::from(format!("work.item.{id}")))
                                            .label(label)
                                            .accessibility_id(format!("work.item.{id}"))
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.select(&id);
                                                if let Some(focus) = &this.focus {
                                                    window.focus(focus, cx);
                                                }
                                                cx.notify();
                                            })),
                                    )
                                    .into_any_element();
                                Some(if let Some(id) = measurement_id {
                                    this.measurement_row(row, id)
                                } else {
                                    row
                                })
                            }
                        })
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default()
            })
            .h_full();
        if let Some(measured) = &self.measurement {
            list.track_scroll(&measured.scroll).into_any_element()
        } else {
            list.into_any_element()
        }
    }
    #[inline(never)]
    fn render_navigation(&self, cx: &mut Context<Self>) -> AnyElement {
        let finance = self.navigation.clone();
        let sites = self.navigation.clone();
        div()
            .flex()
            .gap_2()
            .child(
                Button::new("work.library.tab")
                    .label("Library")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.switch_tab(false, window, cx);
                    })),
            )
            .child(
                Button::new("work.templates.tab")
                    .label("Templates")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.switch_tab(true, window, cx);
                    })),
            )
            .child(
                Button::new("work.finance")
                    .label("Finance")
                    .accessibility_id("work.finance")
                    .on_click(move |_, _, _| finance(WorkNavigation::OpenFinance)),
            )
            .child(
                Button::new("work.sites")
                    .label("Sites")
                    .accessibility_id("work.sites")
                    .on_click(move |_, _, _| sites(WorkNavigation::OpenSites)),
            )
            .into_any_element()
    }
    #[inline(never)]
    fn render_filters(&self, cx: &mut Context<Self>) -> AnyElement {
        let sort_label = match self.model.sort {
            WorkSort::Updated => "Sort: recently updated",
            WorkSort::Title => "Sort: title",
            WorkSort::Created => "Sort: recently created",
        };
        div()
            .flex()
            .flex_wrap()
            .gap_2()
            .children(
                [
                    (None, "All"),
                    (Some(WorkKind::Design), "Design"),
                    (Some(WorkKind::Image), "Image"),
                    (Some(WorkKind::Slides), "Slides"),
                    (Some(WorkKind::Document), "Document"),
                    (Some(WorkKind::Video), "Video"),
                    (Some(WorkKind::Motion), "Motion"),
                ]
                .into_iter()
                .map(|(kind, label)| {
                    Button::new(SharedString::from(format!("work.filter.{label}")))
                        .label(label)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.model.kind = kind.clone();
                            this.refresh();
                            cx.notify();
                        }))
                }),
            )
            .child(
                Button::new("work.sort")
                    .label(sort_label)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.model.sort = match this.model.sort {
                            WorkSort::Updated => WorkSort::Title,
                            WorkSort::Title => WorkSort::Created,
                            WorkSort::Created => WorkSort::Updated,
                        };
                        this.refresh();
                        cx.notify();
                    })),
            )
            .child(
                Button::new("work.favorites")
                    .label(if self.favorites {
                        "All templates"
                    } else {
                        "Favorite templates"
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.favorites = !this.favorites;
                        cx.notify();
                    })),
            )
            .into_any_element()
    }
    #[inline(never)]
    fn render_creation(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .flex()
            .flex_wrap()
            .gap_2()
            .children(
                [
                    (WorkKind::Design, "New design"),
                    (WorkKind::Image, "New image"),
                    (WorkKind::Slides, "New slides"),
                    (WorkKind::Document, "New document"),
                    (WorkKind::Video, "New video"),
                    (WorkKind::Motion, "New motion"),
                ]
                .into_iter()
                .map(|(kind, label)| {
                    Button::new(SharedString::from(format!("work.create.{label}")))
                        .label(label)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.create(kind.clone());
                            cx.notify();
                        }))
                }),
            )
            .child(
                Button::new("work.import.package")
                    .label("Import package…")
                    .disabled(!self.files.as_ref().is_some_and(|files| files.ready()))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.pick_import(None);
                        cx.notify();
                    })),
            )
            .child(
                Button::new("work.import.docx")
                    .label("Import DOCX…")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.pick_import(Some(WorkKind::Document));
                        cx.notify();
                    })),
            )
            .child(
                Button::new("work.import.pptx")
                    .label("Import PPTX…")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.pick_import(Some(WorkKind::Slides));
                        cx.notify();
                    })),
            )
            .into_any_element()
    }
    #[inline(never)]
    fn render_selection(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .flex()
            .gap_2()
            .child(
                Button::new("work.open")
                    .label("Open selected")
                    .disabled(self.model.selected.is_none())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.open_selected();
                        cx.notify();
                    })),
            )
            .child(
                Button::new("work.duplicate")
                    .label("Duplicate")
                    .disabled(self.model.selected.is_none())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.duplicate();
                        cx.notify();
                    })),
            )
            .child(Input::new(self.rename.as_ref().unwrap()).aria_label("Rename selected item"))
            .child(
                Button::new("work.rename")
                    .label("Rename")
                    .disabled(self.model.selected.is_none())
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(item) = this
                            .model
                            .items
                            .iter()
                            .find(|i| Some(&i.id) == this.model.selected.as_ref())
                        {
                            if let Some(revision) = item.document_revision {
                                let title =
                                    this.rename.as_ref().unwrap().read(cx).value().to_string();
                                this.submit(
                                    WorkRequest::ItemCommand(WorkItemCommand::Rename {
                                        item_id: item.id.clone(),
                                        expected_revision: revision,
                                        title,
                                    }),
                                    Pending::Refresh,
                                );
                            }
                        }
                        cx.notify();
                    })),
            )
            .child(
                Button::new("work.report")
                    .label("Conversion report")
                    .disabled(self.model.selected.is_none())
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(id) = this.model.selected.clone() {
                            this.submit(
                                WorkRequest::ItemCommand(WorkItemCommand::ConversionReport {
                                    item_id: id.clone(),
                                }),
                                Pending::Report(id, this.model.scope()),
                            );
                        }
                        cx.notify();
                    })),
            )
            .into_any_element()
    }
    #[inline(never)]
    fn render_conversion_report(
        &self,
        view: Stateful<Div>,
        _cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        view.when_some(self.conversion_report.clone(), |view, report| {
            view.child(
                div()
                    .id("work.conversion-report")
                    .max_h(px(120.))
                    .overflow_y_scroll()
                    .child(report),
            )
        })
    }
    #[inline(never)]
    fn render_import_review(&self, view: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        // Keep the full source report in the model; only clone display fields for a frame.
        let review_view = self.model.review.as_ref().map(|r| {
            (
                r.name.clone(),
                r.format.clone(),
                r.counts,
                r.limitations.clone(),
                r.warnings.clone(),
                r.unsupported,
                r.supports_reference(),
            )
        });
        view.when_some(review_view,|view,(name,format,counts,limitations,warnings,unsupported,reference_available)|view.child(div().id("work.import-review").role(Role::Dialog).aria_label("Review Office import").max_h(px(280.)).overflow_y_scroll().flex().flex_col().gap_2().child(format!("Review {} · {} pages/slides · {} objects · {} source assets",name,counts[0],counts[1],counts[2])).child(if unsupported {"No copy can be created from this presentation. The source file is unchanged."} else {"The original file is retained unchanged. Review conversion limitations before creating an editable copy."}).children(limitations.into_iter().chain(warnings).map(|warning|div().child(warning))).child(Button::new("work.review.accept").label("Import editable content").disabled(unsupported).on_click(cx.listener(|this,_,_,cx|{this.review_action(true,false);cx.notify();}))).child(Button::new("work.review.reference").label("Use visual reference (PowerPoint only; objects may be missing)").disabled(unsupported || !reference_available || format != "pptx").on_click(cx.listener(|this,_,_,cx|{this.review_action(true,true);cx.notify();}))).child(Button::new("work.review.cancel").label("Cancel import").on_click(cx.listener(|this,_,_,cx|{this.review_action(false,false);cx.notify();})))))
    }
}
impl Render for WorkPanel {
    #[inline(never)]
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.closing {
            if let Some(files) = &mut self.files {
                files.set_visible(true);
            }
        }
        self.initialize(window, cx);
        let list = self.render_list(cx);
        let view = div()
            .id("work.library")
            .role(Role::Group)
            .aria_label("Work library")
            .track_focus(self.focus.as_ref().unwrap())
            .size_full()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if !this
                    .focus
                    .as_ref()
                    .is_some_and(|focus| focus.is_focused(window))
                {
                    return;
                }
                match event.keystroke.key.as_str() {
                    "up" | "down" => {
                        if let Some(id) = this
                            .model
                            .move_selection(if event.keystroke.key == "up" { -1 } else { 1 })
                        {
                            this.select(&id);
                        }
                        cx.stop_propagation();
                    }
                    "enter" => this.open_selected(),
                    _ => {}
                }
                cx.notify();
            }))
            .child(self.render_navigation(cx))
            .child(
                self.measurement_search(
                    Input::new(self.search.as_ref().unwrap())
                        .aria_label("Search Work")
                        .into_any_element(), cx,
                ),
            )
            .child(self.render_filters(cx))
            .child(self.render_creation(cx))
            .child(self.render_selection(cx))
            .child(
                self.files
                    .as_ref()
                    .map(|files| files.status.clone())
                    .unwrap_or_default(),
            )
            .child(
                div()
                    .id("work.status")
                    .role(Role::Status)
                    .aria_label(self.model.status())
                    .child(format!("{} {}", self.model.status(), self.status)),
            )
            .child(div().flex_1().min_h_0().overflow_hidden().child(list))
            .child(
                Button::new("work.refresh")
                    .label("Refresh library")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.refresh();
                        cx.notify();
                    })),
            )
            .child(
                Button::new("work.more")
                    .label("Load more")
                    .disabled(self.model.loading || self.model.cursor.is_none())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.load_more();
                        cx.notify();
                    })),
            );
        let view = self.render_conversion_report(view, cx);
        self.render_import_review(view, cx).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::work_service::{channel, WorkServiceEndpoint, WorkServiceError};
    use ::core::prelude::v1::test;

    fn malformed_direct_mutation_close(kind: &str) {
        let (handle, endpoint) = channel("g".into());
        let mut panel = WorkPanel::new(handle, |_| {});
        let page = panel.model.refresh("", None, WorkSort::Title);
        panel.model.accept_page(&page, serde_json::from_value(json!({"revision":"1","items":[{"id":"source","title":"Source","kind":"document"}],"nextCursor":null})).unwrap()).unwrap();
        panel.model.selected = Some("source".into());
        match kind {
            "duplicate" => panel.duplicate(),
            "select" => panel.select("source"),
            "create" => panel.create(WorkKind::Document),
            "favorite" => panel.submit(
                template_request(
                    WorkTemplateAction::Favorite,
                    Some("template".into()),
                    Some(true),
                ),
                Pending::TemplateMutation,
            ),
            _ => unreachable!(),
        }
        let command = endpoint.try_recv().unwrap();
        endpoint.complete(command.ticket, Ok(json!({}))).unwrap();
        panel.poll();
        panel.begin_close();
        assert!(
            panel.close_state().unknown,
            "{kind}: a rejected successful mutation receipt must block close"
        );
        // An unrelated successful read cannot convert receipt loss to persistence.
        while let Some(command) = endpoint.try_recv() {
            endpoint
                .complete(
                    command.ticket,
                    Ok(json!({"revision":"2","items":[],"nextCursor":null,"templates":[]})),
                )
                .unwrap();
        }
        panel.poll();
        assert_eq!(
            panel.close_state(),
            WorkCloseState {
                pending: 0,
                unknown: true,
                dirty: false
            }
        );
    }
    #[::core::prelude::v1::test]
    fn malformed_direct_duplicate_receipt_blocks_close() {
        malformed_direct_mutation_close("duplicate");
    }
    #[::core::prelude::v1::test]
    fn malformed_direct_select_receipt_blocks_close() {
        malformed_direct_mutation_close("select");
    }
    #[::core::prelude::v1::test]
    fn malformed_direct_create_receipt_blocks_close() {
        malformed_direct_mutation_close("create");
    }
    #[::core::prelude::v1::test]
    fn malformed_direct_template_mutation_receipt_blocks_close() {
        malformed_direct_mutation_close("favorite");
    }
    #[::core::prelude::v1::test]
    fn source_success_and_explicit_cancellation_receipts_remain_known_after_close() {
        for (kind, receipt) in [
            (
                "create",
                json!({"itemId":"created","document":{"id":"created","kind":"document","revision":0},"revision":0}),
            ),
            ("create", json!({"canceled":true,"cancelled":true})),
            (
                "duplicate",
                json!({"itemId":"copy","document":{"id":"copy","revision":0},"revision":0}),
            ),
            ("favorite", json!({"id":"template","favorite":true})),
            ("favorite", json!({"removed":true})),
        ] {
            let (handle, endpoint) = channel("g".into());
            let mut panel = WorkPanel::new(handle, |_| {});
            match kind {
                "create" => panel.create(WorkKind::Document),
                "duplicate" => panel.submit(
                    WorkRequest::ItemCommand(WorkItemCommand::Duplicate {
                        item_id: "source".into(),
                        title: None,
                    }),
                    Pending::Duplicate("source".into()),
                ),
                _ => panel.submit(
                    template_request(
                        WorkTemplateAction::Favorite,
                        Some("template".into()),
                        Some(true),
                    ),
                    Pending::TemplateMutation,
                ),
            }
            let command = endpoint.try_recv().unwrap();
            panel.begin_close();
            endpoint.complete(command.ticket, Ok(receipt)).unwrap();
            panel.poll();
            assert_eq!(
                panel.close_state(),
                WorkCloseState {
                    pending: 0,
                    unknown: false,
                    dirty: false
                },
                "{kind}"
            );
            assert!(endpoint.try_recv().is_none());
        }
    }

    #[::core::prelude::v1::test]
    fn close_retains_unknown_direct_mutation_after_successful_refresh() {
        let (handle, endpoint) = channel("g".into());
        let mut panel = WorkPanel::new(handle, |_| {});
        panel.create(WorkKind::Document);
        assert_eq!(panel.close_state().pending, 1);
        let command = endpoint.try_recv().unwrap();
        endpoint
            .complete(command.ticket, Err(WorkServiceError::Unknown))
            .unwrap();
        panel.poll();
        assert!(panel.close_state().unknown);
        panel.refresh();
        let command = endpoint.try_recv().unwrap();
        endpoint
            .complete(
                command.ticket,
                Ok(json!({"revision":"1","items":[],"nextCursor":null})),
            )
            .unwrap();
        panel.poll();
        assert_eq!(
            panel.close_state(),
            WorkCloseState {
                pending: 0,
                unknown: true,
                dirty: false
            }
        );
    }
    #[::core::prelude::v1::test]
    fn close_retains_unknown_chunk_mutation_after_refresh_and_status_change() {
        let (mut panel, endpoint) = transfer_failure_case("create", "malformed");
        panel.status = "A later read completed".into();
        panel.refresh();
        let command = endpoint.try_recv().unwrap();
        endpoint
            .complete(
                command.ticket,
                Ok(json!({"revision":"1","items":[],"nextCursor":null})),
            )
            .unwrap();
        panel.poll();
        assert_eq!(
            panel.close_state(),
            WorkCloseState {
                pending: 0,
                unknown: true,
                dirty: false
            }
        );
    }
    #[::core::prelude::v1::test]
    fn close_counts_pending_read_and_known_successful_mutation_drains() {
        let (handle, endpoint) = channel("g".into());
        let mut panel = WorkPanel::new(handle, |_| {});
        panel.refresh();
        assert_eq!(panel.close_state().pending, 1);
        let command = endpoint.try_recv().unwrap();
        endpoint
            .complete(
                command.ticket,
                Ok(json!({"revision":"1","items":[],"nextCursor":null})),
            )
            .unwrap();
        panel.poll();
        assert_eq!(
            panel.close_state(),
            WorkCloseState {
                pending: 0,
                unknown: false,
                dirty: false
            }
        );
        panel.create(WorkKind::Document);
        assert_eq!(panel.close_state().pending, 1);
        let command = endpoint.try_recv().unwrap();
        endpoint
            .complete(
                command.ticket,
                Ok(json!({"itemId":"created","document":{"id":"created","kind":"document","revision":0},"revision":0})),
            )
            .unwrap();
        panel.poll();
        assert_eq!(
            panel.close_state().pending,
            1,
            "mutation's follow-up read must drain too"
        );
        let command = endpoint.try_recv().unwrap();
        endpoint
            .complete(
                command.ticket,
                Ok(json!({"revision":"2","items":[],"nextCursor":null})),
            )
            .unwrap();
        panel.poll();
        assert_eq!(
            panel.close_state(),
            WorkCloseState {
                pending: 0,
                unknown: false,
                dirty: false
            }
        );
    }
    #[::core::prelude::v1::test]
    fn close_fences_new_work_and_skips_mutation_refresh_after_real_receipt() {
        let (handle, endpoint) = channel("g".into());
        let mut panel = WorkPanel::new(handle, |_| {});
        panel.create(WorkKind::Document);
        let command = endpoint.try_recv().unwrap();
        panel.begin_close();
        panel.create(WorkKind::Image);
        assert_eq!(
            panel.close_state().pending,
            1,
            "new Work request admitted during close"
        );
        endpoint
            .complete(
                command.ticket,
                Ok(json!({"itemId":"created","document":{"id":"created","kind":"document","revision":0},"revision":0})),
            )
            .unwrap();
        panel.poll();
        assert_eq!(
            panel.close_state(),
            WorkCloseState {
                pending: 0,
                unknown: false,
                dirty: false
            }
        );
        assert!(
            endpoint.try_recv().is_none(),
            "close dispatched a replacement read"
        );
    }
    #[::core::prelude::v1::test]
    fn close_still_drains_owned_mutation_chunk_receipt() {
        let (handle, endpoint) = channel("g".into());
        let mut panel = WorkPanel::new(handle, |_| {});
        panel.create(WorkKind::Document);
        let command = endpoint.try_recv().unwrap();
        let text = r#"{"itemId":"created","document":{"id":"created","kind":"document","revision":0},"revision":0}"#;
        endpoint.complete(command.ticket, Ok(json!({"handle":"receipt-handle","totalBytes":text.len(),"sha256":format!("{:x}",Sha256::digest(text.as_bytes()))}))).unwrap();
        panel.begin_close();
        panel.poll();
        assert_eq!(
            panel.close_state().pending,
            1,
            "owned receipt continuation was discarded"
        );
        let chunk = endpoint.try_recv().unwrap();
        endpoint
            .complete(
                chunk.ticket,
                Ok(json!({"text":text,"nextCursor":null,"revision":null})),
            )
            .unwrap();
        panel.poll();
        assert_eq!(
            panel.close_state(),
            WorkCloseState {
                pending: 0,
                unknown: false,
                dirty: false
            }
        );
        assert!(
            endpoint.try_recv().is_none(),
            "close started a new refresh after chunk receipt"
        );
    }

    #[::core::prelude::v1::test]
    fn accepted_report_is_cleared_when_selection_or_query_changes() {
        let (handle, _endpoint) = channel("g".into());
        let mut panel = WorkPanel::new(handle, |_| {});
        let ticket = panel.model.refresh("", None, WorkSort::Title);
        panel.model.accept_page(&ticket,serde_json::from_value(json!({"revision":"1","items":[{"id":"a","title":"A","kind":"document"},{"id":"b","title":"B","kind":"document"}],"nextCursor":null})).unwrap()).unwrap();
        panel.select("a");
        panel.result(
            Pending::Report("a".into(), panel.model.scope()),
            json!({"report":{"loss":"A-only"}}),
        );
        assert!(panel
            .conversion_report
            .as_deref()
            .unwrap()
            .contains("A-only"));
        panel.select("b");
        assert!(
            panel.conversion_report.is_none(),
            "A's accepted report must not remain under B"
        );
        panel.result(
            Pending::Report("b".into(), panel.model.scope()),
            json!({"report":{"loss":"B-only"}}),
        );
        assert!(panel.conversion_report.is_some());
        panel.set_query("different query");
        assert!(
            panel.conversion_report.is_none(),
            "accepted reports must not survive a new query scope"
        );
    }

    #[gpui_kit::test]
    fn tab_switch_restores_both_nonempty_native_search_values(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (handle, _endpoint) = channel("g".into());
        let (root, cx) = cx.add_window_view(|window, cx| {
            let panel = cx.new(|cx| {
                let mut panel = WorkPanel::new(handle, |_| {});
                panel.initialize(window, cx);
                panel
            });
            gpui_kit::component::Root::new(panel, window, cx)
        });
        let panel = root.read_with(cx, |root, _| {
            root.view().clone().downcast::<WorkPanel>().unwrap()
        });
        cx.update(|window, cx| {
            panel.update(cx, |panel, cx| {
                panel.set_query("Library Alpha");
                panel.template_query = "Template Beta".into();
                panel
                    .search
                    .as_ref()
                    .unwrap()
                    .update(cx, |input, cx| input.set_value("Library Alpha", window, cx));
                panel.switch_tab(true, window, cx);
                assert_eq!(
                    panel.search.as_ref().unwrap().read(cx).value().as_str(),
                    "Template Beta"
                );
                assert_eq!(panel.model.query, "Library Alpha");
                panel.switch_tab(false, window, cx);
                assert_eq!(
                    panel.search.as_ref().unwrap().read(cx).value().as_str(),
                    "Library Alpha"
                );
                assert_eq!(panel.template_query, "Template Beta");
            })
        });
    }

    #[::core::prelude::v1::test]
    fn oversized_transfer_descriptor_ends_page_without_requesting_chunks() {
        let (handle, endpoint) = channel("g".into());
        let mut panel = WorkPanel::new(handle, |_| {});
        panel.refresh();
        let command = endpoint.try_recv().unwrap();
        endpoint.complete(command.ticket, Ok(json!({
            "handle": "h", "totalBytes": u64::MAX, "sha256": "a".repeat(64)
        }))).unwrap();
        panel.poll();
        assert!(!panel.model.loading);
        assert!(panel.model.error.is_some());
        assert!(endpoint.try_recv().is_none());
    }

    fn transfer_failure_case(original: &str, failure: &str) -> (WorkPanel, WorkServiceEndpoint) {
        let (handle, endpoint) = channel("g".into());
        let mut panel = WorkPanel::new(handle, |_| {});
        match original {
            "page" => panel.refresh(),
            "create" => panel.create(WorkKind::Document),
            "office" => {
                panel.model.set_review(&json!({"reviewToken":"r","report":{"name":"source.docx","format":"docx","limitations":[],"warnings":[],"imported":{}}}),WorkKind::Document).unwrap();
                panel.review_action(true, false);
            }
            "favorite" => panel.submit(
                template_request(WorkTemplateAction::Favorite, Some("t".into()), Some(true)),
                Pending::TemplateMutation,
            ),
            _ => panic!("unknown original operation"),
        }
        let command = endpoint.try_recv().unwrap();
        let expected = if failure == "json" { "xx" } else { "{}" };
        endpoint.complete(command.ticket,Ok(json!({"handle":"h","totalBytes":if failure=="descriptor"{0}else{2},"sha256":format!("{:x}",Sha256::digest(expected.as_bytes()))}))).unwrap();
        if failure == "first-submit" {
            endpoint.close();
        }
        panel.poll();
        if matches!(failure, "descriptor" | "first-submit") {
            return (panel, endpoint);
        }
        let chunk = endpoint.try_recv().unwrap();
        match failure {
            "completion" => endpoint
                .complete(chunk.ticket, Err(WorkServiceError::Unavailable))
                .unwrap(),
            "continuation" => {
                endpoint
                    .complete(
                        chunk.ticket,
                        Ok(json!({"text":"{","nextCursor":1,"revision":null})),
                    )
                    .unwrap();
                endpoint.close();
            }
            "malformed" => endpoint
                .complete(chunk.ticket, Ok(json!({"text":23})))
                .unwrap(),
            "length" => endpoint
                .complete(
                    chunk.ticket,
                    Ok(json!({"text":"abc","nextCursor":null,"revision":null})),
                )
                .unwrap(),
            "cursor" => endpoint
                .complete(
                    chunk.ticket,
                    Ok(json!({"text":"{","nextCursor":2,"revision":null})),
                )
                .unwrap(),
            "json" => endpoint
                .complete(
                    chunk.ticket,
                    Ok(json!({"text":"xx","nextCursor":null,"revision":null})),
                )
                .unwrap(),
            "digest" => endpoint
                .complete(
                    chunk.ticket,
                    Ok(json!({"text":"[]","nextCursor":null,"revision":null})),
                )
                .unwrap(),
            _ => panic!("unknown failure"),
        }
        panel.poll();
        (panel, endpoint)
    }
    #[::core::prelude::v1::test]
    fn every_chunk_terminal_failure_ends_the_current_page() {
        for failure in [
            "completion",
            "first-submit",
            "continuation",
            "malformed",
            "length",
            "cursor",
            "json",
            "digest",
            "descriptor",
        ] {
            let (panel, endpoint) = transfer_failure_case("page", failure);
            assert!(
                !panel.model.loading,
                "page remained loading after {failure}"
            );
            assert!(
                panel.model.error.is_some(),
                "page error missing after {failure}"
            );
            assert!(panel.pending.is_empty());
            assert!(endpoint.try_recv().is_none());
        }
    }
    #[::core::prelude::v1::test]
    fn every_lost_mutation_receipt_is_unknown_without_replay() {
        for original in ["create", "office", "favorite"] {
            for failure in [
                "completion",
                "first-submit",
                "continuation",
                "malformed",
                "length",
                "cursor",
                "json",
                "digest",
                "descriptor",
            ] {
                let (panel, endpoint) = transfer_failure_case(original, failure);
                assert!(
                    panel.status.to_lowercase().contains("outcome unknown"),
                    "{original}/{failure}: {}",
                    panel.status
                );
                assert!(
                    panel.status.to_lowercase().contains("do not replay"),
                    "{original}/{failure}: {}",
                    panel.status
                );
                assert!(panel.pending.is_empty());
                assert!(endpoint.try_recv().is_none(), "mutation was replayed");
            }
        }
    }
    #[::core::prelude::v1::test]
    fn never_submitted_mutation_remains_a_known_rejection() {
        let (handle, endpoint) = channel("g".into());
        let mut panel = WorkPanel::new(handle, |_| {});
        endpoint.close();
        panel.create(WorkKind::Document);
        assert!(!panel.status.to_lowercase().contains("outcome unknown"));
        assert!(panel.status.contains("Closed"));
        assert!(panel.pending.is_empty());
        assert!(endpoint.try_recv().is_none());
    }
    #[::core::prelude::v1::test]
    fn failed_old_transfer_does_not_terminate_a_new_query() {
        let (handle, endpoint) = channel("g".into());
        let mut panel = WorkPanel::new(handle, |_| {});
        panel.refresh();
        let page = endpoint.try_recv().unwrap();
        endpoint.complete(page.ticket, Ok(json!({"handle":"h","totalBytes":2,"sha256":format!("{:x}",Sha256::digest(b"{}"))}))).unwrap();
        panel.poll();
        let chunk = endpoint.try_recv().unwrap();
        panel.set_query("new query");
        endpoint
            .complete(chunk.ticket, Err(WorkServiceError::Unavailable))
            .unwrap();
        panel.poll();
        assert!(panel.model.loading);
        assert!(panel.model.error.is_none());
        assert_eq!(panel.model.query, "new query");
        assert_eq!(panel.pending.len(), 1);
    }
    #[::core::prelude::v1::test]
    fn superseded_search_drains_then_dispatches_only_latest_or_closes() {
        let (handle, endpoint) = channel("g".into());
        let mut panel = WorkPanel::new(handle, |_| {});
        panel.set_query("a");
        let first = endpoint.try_recv().unwrap();
        panel.set_query("ab");
        panel.set_query("abc");
        panel.set_query("abc");
        assert!(endpoint.try_recv().is_none());
        endpoint.complete(first.ticket, Err(WorkServiceError::Unavailable)).unwrap();
        panel.poll();
        assert!(panel.status.is_empty());
        assert!(panel.model.error.is_none());
        let latest = endpoint.try_recv().unwrap();
        assert!(endpoint.try_recv().is_none());
        assert_eq!(serde_json::to_value(&latest.request).unwrap()["params"]["query"], "abc");
        endpoint.complete(latest.ticket, Ok(json!({"revision":"1","items":[],"nextCursor":null}))).unwrap();
        panel.poll();
        assert_eq!(panel.model.query, "abc");
        assert!(!panel.model.loading);

        panel.set_query("old");
        let old = endpoint.try_recv().unwrap();
        panel.set_query("discarded on close");
        panel.begin_close();
        endpoint.complete(old.ticket, Ok(json!({"revision":"1","items":[],"nextCursor":null}))).unwrap();
        panel.poll();
        assert!(endpoint.try_recv().is_none());
        assert_eq!(panel.close_state().pending, 0);
        assert!(!panel.model.loading);
        assert!(panel.resume_close());
        assert!(endpoint.try_recv().is_none());
    }
    #[::core::prelude::v1::test]
    fn latest_office_picker_wins_and_old_review_cannot_resurrect() {
        let (handle, endpoint) = channel("g".into());
        let mut panel = WorkPanel::new(handle, |_| {});
        panel.import_office(WorkKind::Document);
        let old = endpoint.try_recv().unwrap();
        panel.import_office(WorkKind::Slides);
        let latest = endpoint.try_recv().unwrap();
        let review = |token: &str, name: &str| json!({"reviewToken":token,"report":{"name":name,"format":"docx","limitations":[],"warnings":[],"imported":{}}});
        endpoint
            .complete(latest.ticket, Ok(review("new", "new.pptx")))
            .unwrap();
        panel.poll();
        endpoint
            .complete(old.ticket, Ok(review("old", "old.docx")))
            .unwrap();
        panel.poll();
        assert_eq!(panel.model.review.as_ref().unwrap().name, "new.pptx");
    }
    #[::core::prelude::v1::test]
    fn chunked_template_envelope_is_verified_and_projected() {
        let (handle, endpoint) = channel("g".into());
        let mut panel = WorkPanel::new(handle, |_| {});
        panel.templates();
        let cmd = endpoint.try_recv().unwrap();
        let text=json!({"templates":[{"id":"t","title":"Template","document":{"large":"x".repeat(140000)}}]}).to_string();
        endpoint.complete(cmd.ticket,Ok(json!({"handle":"h","totalBytes":text.len(),"sha256":format!("{:x}",Sha256::digest(text.as_bytes()))}))).unwrap();
        panel.poll();
        let mut cursor = 0;
        while cursor < text.len() {
            let command = endpoint.try_recv().unwrap();
            let end = (cursor + WORK_CHUNK_BYTES).min(text.len());
            endpoint.complete(command.ticket,Ok(json!({"text":&text[cursor..end],"nextCursor":if end<text.len(){Some(end)}else{None},"revision":null}))).unwrap();
            panel.poll();
            cursor = end;
        }
        assert_eq!(panel.model.templates.len(), 1);
        assert_eq!(panel.model.templates[0].id, "t");
        assert!(panel.pending.is_empty());
    }
    #[::core::prelude::v1::test]
    fn service_error_does_not_expose_native_path() {
        let (handle, endpoint) = channel("g".into());
        let mut panel = WorkPanel::new(handle, |_| {});
        panel.create(WorkKind::Document);
        let cmd = endpoint.try_recv().unwrap();
        endpoint
            .complete(
                cmd.ticket,
                Err(crate::work_service::WorkServiceError::Message(
                    "C:/private/profile credential".into(),
                )),
            )
            .unwrap();
        panel.poll();
        assert!(!panel.status.contains("private"));
    }
    #[::core::prelude::v1::test]
    fn cancel_import_does_not_open_a_second_native_picker() {
        let (handle, endpoint) = channel("g".into());
        let mut panel = WorkPanel::new(handle, |_| {});
        panel.model.set_review(&json!({"reviewToken":"r","report":{"name":"source.docx","format":"docx","limitations":[],"warnings":[],"imported":{}}}),WorkKind::Document).unwrap();
        panel.review_action(false, false);
        assert!(panel.model.review.is_none());
        let cancel = endpoint.try_recv().unwrap();
        let params = &serde_json::to_value(&cancel.request).unwrap()["params"];
        assert_eq!(params["reviewToken"], "r");
        assert_eq!(params["accept"], false);
        endpoint.complete(cancel.ticket, Ok(json!({"cancelled":true}))).unwrap();
        panel.poll();
        assert!(endpoint.try_recv().is_none());
    }
    #[::core::prelude::v1::test]
    fn all_hidden_office_review_blocks_acceptance_and_can_be_cancelled() {
        let (handle, endpoint) = channel("g".into());
        let mut panel = WorkPanel::new(handle, |_| {});
        panel.model.set_review(&json!({"reviewToken":"r","unsupported":true,"report":{"name":"hidden.pptx","format":"pptx","limitations":[],"warnings":[{"message":"All slides are hidden."}],"imported":{"surfaces":0}}}),WorkKind::Slides).unwrap();
        let review = panel.model.review.as_ref().unwrap();
        assert!(review.unsupported);
        assert!(!review.supports_reference());
        assert!(panel.model.take_review(true, false).is_err());
        assert!(panel.model.take_review(true, true).is_err());
        assert!(panel.model.review.is_some());
        panel.review_action(false, false);
        assert!(panel.model.review.is_none());
        let cancel = endpoint.try_recv().unwrap();
        let params = &serde_json::to_value(&cancel.request).unwrap()["params"];
        assert_eq!(params["reviewToken"], "r");
        assert_eq!(params["accept"], false);
        endpoint.complete(cancel.ticket, Ok(json!({"cancelled":true}))).unwrap();
        panel.poll();
        assert!(endpoint.try_recv().is_none());
    }
    #[::core::prelude::v1::test]
    fn older_template_list_cannot_replace_acknowledged_favorite() {
        let (handle, endpoint) = channel("g".into());
        let mut panel = WorkPanel::new(handle, |_| {});
        panel.templates();
        let old = endpoint.try_recv().unwrap();
        panel.templates();
        let latest = endpoint.try_recv().unwrap();
        let catalog = |favorite: bool| json!({"templates":[{"id":"t","title":"Template","favorite":favorite}]});
        endpoint.complete(latest.ticket, Ok(catalog(true))).unwrap();
        panel.poll();
        endpoint.complete(old.ticket, Ok(catalog(false))).unwrap();
        panel.poll();
        assert!(panel.model.templates[0].favorite);
    }
    #[::core::prelude::v1::test]
    fn resume_close_preserves_pending_and_unknown_without_replaying_work() {
        let (handle, endpoint) = channel("g".into());
        let mut panel = WorkPanel::new(handle, |_| {});
        panel.refresh();
        let request = endpoint.try_recv().unwrap();
        panel.begin_close();
        assert!(!panel.resume_close());
        assert_eq!(panel.close_state().pending, 1);
        assert!(endpoint.try_recv().is_none());
        endpoint
            .complete(
                request.ticket,
                Err(crate::work_service::WorkServiceError::Busy),
            )
            .unwrap();
        panel.poll();
        assert!(panel.resume_close());
        assert!(!panel.closing);
        assert!(endpoint.try_recv().is_none());
        panel.create(WorkKind::Document);
        let request = endpoint.try_recv().unwrap();
        panel.begin_close();
        endpoint
            .complete(
                request.ticket,
                Err(crate::work_service::WorkServiceError::Unknown),
            )
            .unwrap();
        panel.poll();
        assert!(panel.close_state().unknown);
        assert!(!panel.resume_close());
        assert!(panel.closing);
        assert!(endpoint.try_recv().is_none());
    }
    // Stage1A exercises the existing ordinary Create callback and mailbox.
    // It needs no GPUI window, fabricated native receipt, or provider.
    fn native_create_stage1a_receipt(id: &str, kind: &str) -> Value {
        json!({"itemId":id,"document":{"id":id,"kind":kind,"revision":0},"revision":0})
    }
    #[::core::prelude::v1::test]
    fn native_create_stage1a_keeps_actual_generated_identity_and_original_ticket_for_six_kinds() {
        for kind in [
            WorkKind::Design,
            WorkKind::Image,
            WorkKind::Slides,
            WorkKind::Document,
            WorkKind::Video,
            WorkKind::Motion,
        ] {
            let (handle, endpoint) = channel("create-generation".into());
            let mut panel = WorkPanel::new(handle, |_| {});
            panel.create(kind.clone());
            let command = endpoint.try_recv().unwrap();
            let ticket = command.ticket.clone();
            let value = serde_json::to_value(&kind).unwrap();
            assert!(matches!(
                command.request,
                WorkRequest::ItemCommand(WorkItemCommand::Create {
                    title: None,
                    team: None,
                    ..
                })
            ));
            assert_eq!(panel.snapshot()["created"], Value::Null);
            endpoint
                .complete(
                    ticket.clone(),
                    Ok(native_create_stage1a_receipt(
                        "source-generated-uuid",
                        value.as_str().unwrap(),
                    )),
                )
                .unwrap();
            panel.poll();
            let observed = panel.snapshot()["created"].clone();
            assert_eq!(
                observed,
                json!({"generation":"create-generation","requestId":ticket.id,"itemId":"source-generated-uuid","kind":value,"revision":0})
            );
            assert!(!panel.close_state().unknown);
            assert!(endpoint
                .complete(
                    ticket,
                    Ok(native_create_stage1a_receipt(
                        "replacement",
                        value.as_str().unwrap()
                    ))
                )
                .is_err());
            panel.poll();
            assert_eq!(
                panel.snapshot()["created"],
                observed,
                "duplicate receipt replaced the original identity"
            );
        }
    }
    #[::core::prelude::v1::test]
    fn native_create_stage1a_pending_create_never_replays_or_replaces_the_original_request() {
        let (handle, endpoint) = channel("g".into());
        let mut panel = WorkPanel::new(handle, |_| {});
        panel.create(WorkKind::Document);
        let command = endpoint.try_recv().unwrap();
        panel.create(WorkKind::Image);
        assert!(
            endpoint.try_recv().is_none(),
            "pending Create dispatched another mutation"
        );
        assert_eq!(panel.close_state().pending, 1);
        endpoint
            .complete(command.ticket, Err(WorkServiceError::Unknown))
            .unwrap();
        panel.poll();
        panel.create(WorkKind::Document);
        assert!(
            endpoint.try_recv().is_none(),
            "unknown creation was replayed"
        );
        assert!(panel.close_state().unknown);
        assert_eq!(panel.snapshot()["created"], Value::Null);
    }
    #[::core::prelude::v1::test]
    fn native_create_stage1a_rejects_partial_wrong_kind_revision_and_split_identity_receipts() {
        for receipt in [
            json!({"item":{"id":"partial"},"revision":"2"}),
            native_create_stage1a_receipt("wrong-kind", "image"),
            json!({"itemId":"one","document":{"id":"two","kind":"document","revision":0},"revision":0}),
            json!({"itemId":"same","document":{"id":"same","kind":"document","revision":1},"revision":1}),
            json!({"itemId":"same","document":{"id":"same","kind":"document","revision":0},"revision":1}),
            json!({"itemId":"same","document":{"id":"same","kind":"document","revision":0},"revision":0,"canceled":true}),
        ] {
            let (handle, endpoint) = channel("g".into());
            let mut panel = WorkPanel::new(handle, |_| {});
            panel.create(WorkKind::Document);
            let command = endpoint.try_recv().unwrap();
            endpoint
                .complete(command.ticket, Ok(receipt.clone()))
                .unwrap();
            panel.poll();
            assert!(
                panel.close_state().unknown,
                "unproven successful Create accepted: {receipt}"
            );
            assert_eq!(panel.snapshot()["created"], Value::Null);
            assert!(
                endpoint.try_recv().is_none(),
                "invalid creation scheduled a refresh"
            );
        }
    }
    #[::core::prelude::v1::test]
    fn native_create_stage1a_cancel_and_known_rejection_do_not_invent_an_identity() {
        for outcome in [
            Ok(json!({"canceled":true,"cancelled":true})),
            Err(WorkServiceError::Rejected),
        ] {
            let (handle, endpoint) = channel("g".into());
            let mut panel = WorkPanel::new(handle, |_| {});
            panel.create(WorkKind::Document);
            let command = endpoint.try_recv().unwrap();
            endpoint.complete(command.ticket, outcome).unwrap();
            panel.poll();
            assert!(!panel.close_state().unknown);
            assert_eq!(panel.snapshot()["created"], Value::Null);
            assert!(endpoint.try_recv().is_none());
        }
    }
    #[::core::prelude::v1::test]
    fn native_create_stage1a_matching_receipt_drains_during_close_without_opening_or_refreshing() {
        use std::cell::RefCell;
        let navigated = Rc::new(RefCell::new(Vec::new()));
        let observe = navigated.clone();
        let (handle, endpoint) = channel("g".into());
        let mut panel = WorkPanel::new(handle, move |event| observe.borrow_mut().push(event));
        panel.create(WorkKind::Document);
        let command = endpoint.try_recv().unwrap();
        panel.begin_close();
        panel.create(WorkKind::Image);
        assert!(endpoint.try_recv().is_none());
        endpoint
            .complete(
                command.ticket,
                Ok(native_create_stage1a_receipt(
                    "created-while-closing",
                    "document",
                )),
            )
            .unwrap();
        panel.poll();
        assert_eq!(
            panel.snapshot()["created"]["itemId"],
            "created-while-closing"
        );
        assert!(!panel.close_state().unknown);
        assert_eq!(panel.close_state().pending, 0);
        assert!(endpoint.try_recv().is_none());
        assert!(
            navigated.borrow().is_empty(),
            "receipt resurrected navigation during close"
        );
    }

    #[::core::prelude::v1::test]
    fn native_create_stage1a_contradictory_cancellation_cannot_hide_partial_mutation_evidence() {
        for receipt in [
            json!({"canceled":true,"itemId":17,"document":{"id":"x"}}),
            json!({"canceled":true,"itemId":17,"revision":0}),
            json!({"cancelled":true,"itemId":null,"document":{"id":17}}),
            json!({"canceled":true,"document":null}),
            json!({"canceled":true,"cancelled":false}),
        ] {
            let (handle, endpoint) = channel("g".into());
            let mut panel = WorkPanel::new(handle, |_| {});
            panel.create(WorkKind::Document);
            let command = endpoint.try_recv().unwrap();
            endpoint
                .complete(command.ticket, Ok(receipt.clone()))
                .unwrap();
            panel.poll();
            assert!(
                panel.close_state().unknown,
                "contradictory cancellation became known: {receipt}"
            );
            assert_eq!(panel.snapshot()["created"], Value::Null);
            assert!(endpoint.try_recv().is_none());
        }
    }

    #[::core::prelude::v1::test]
    fn native_create_stage1a_chunk_cancellation_envelope_cannot_erase_mutation_evidence() {
        for flag in [
            json!(true),
            json!(false),
            Value::Null,
            json!("not-a-boolean"),
        ] {
            for outer_cancel in [true, false] {
                let (handle, endpoint) = channel("g".into());
                let mut panel = WorkPanel::new(handle, |_| {});
                panel.create(WorkKind::Document);
                let command = endpoint.try_recv().unwrap();
                let text = if flag == true {
                    "{\"cancelled\":true}".to_owned()
                } else {
                    native_create_stage1a_receipt("created", "document").to_string()
                };
                let mut descriptor = json!({"handle":"create-receipt","totalBytes":text.len(),"sha256":format!("{:x}",Sha256::digest(text.as_bytes()))});
                if outer_cancel {
                    descriptor["canceled"] = flag.clone();
                }
                endpoint.complete(command.ticket, Ok(descriptor)).unwrap();
                panel.poll();
                if outer_cancel {
                    assert!(
                        endpoint.try_recv().is_none(),
                        "cancellation-bearing descriptor dispatched a chunk read: {flag}"
                    );
                } else {
                    let chunk = endpoint.try_recv().unwrap();
                    endpoint.complete(chunk.ticket, Ok(json!({"canceled":flag,"text":text,"nextCursor":null,"revision":null}))).unwrap();
                    panel.poll();
                }
                assert!(
                    panel.close_state().unknown,
                    "cancellation envelope lost original mutation uncertainty"
                );
                assert_eq!(panel.snapshot()["created"], Value::Null);
                assert_eq!(panel.close_state().pending, 0);
                assert!(endpoint.try_recv().is_none());
            }
        }
    }
    #[::core::prelude::v1::test]
    fn native_create_stage1a_chunk_success_retains_original_create_ticket_not_chunk_ticket() {
        let (handle, endpoint) = channel("g".into());
        let mut panel = WorkPanel::new(handle, |_| {});
        panel.create(WorkKind::Document);
        let command = endpoint.try_recv().unwrap();
        let original = command.ticket.clone();
        let text = native_create_stage1a_receipt("created-through-chunk", "document").to_string();
        endpoint.complete(command.ticket, Ok(json!({"handle":"create-receipt","totalBytes":text.len(),"sha256":format!("{:x}",Sha256::digest(text.as_bytes()))}))).unwrap();
        panel.begin_close();
        panel.poll();
        panel.create(WorkKind::Image);
        let chunk = endpoint.try_recv().unwrap();
        assert_ne!(chunk.ticket.id, original.id);
        let chunk_id = chunk.ticket.id;
        endpoint
            .complete(
                chunk.ticket,
                Ok(json!({"text":text,"nextCursor":null,"revision":null})),
            )
            .unwrap();
        panel.poll();
        let receipt = panel.snapshot()["created"].clone();
        assert_eq!(receipt["requestId"], original.id);
        assert_ne!(receipt["requestId"], chunk_id);
        assert_eq!(receipt["generation"], original.generation);
        assert_eq!(receipt["itemId"], "created-through-chunk");
        assert_eq!(panel.close_state().pending, 0);
        assert!(!panel.close_state().unknown);
        assert!(
            endpoint.try_recv().is_none(),
            "close receipt dispatched a follow-up request"
        );
    }
    fn native_create_empty_panel() -> (WorkPanel, WorkServiceEndpoint) {
        let (handle, endpoint) = channel("actual-generation".into());
        let mut panel = WorkPanel::new(handle, |_| {});
        let page = panel.model.refresh("", None, WorkSort::Updated);
        panel
            .model
            .accept_page(
                &page,
                serde_json::from_value(json!({"revision":"0","items":[],"nextCursor":null}))
                    .unwrap(),
            )
            .unwrap();
        (panel, endpoint)
    }
    #[::core::prelude::v1::test]
    fn native_create_finite_admission_calls_real_create_once_and_returns_original_receipt() {
        let (mut panel, endpoint) = native_create_empty_panel();
        assert!(panel.golden_create(1, WorkKind::Design).unwrap().is_none());
        let command = endpoint.try_recv().unwrap();
        let original = command.ticket.clone();
        assert!(matches!(
            command.request,
            WorkRequest::ItemCommand(WorkItemCommand::Create { .. })
        ));
        assert!(panel.golden_create(1, WorkKind::Design).unwrap().is_none());
        assert!(endpoint.try_recv().is_none());
        endpoint
            .complete(
                command.ticket,
                Ok(native_create_stage1a_receipt(
                    "12345678-1234-4234-8234-123456789abc",
                    "design",
                )),
            )
            .unwrap();
        panel.poll();
        let (receipt, empty) = panel.golden_create(1, WorkKind::Design).unwrap().unwrap();
        assert_eq!(receipt["requestId"], original.id);
        assert_eq!(receipt["generation"], original.generation);
        assert_eq!(empty, json!({"revision":"0","items":0,"complete":true}));
        assert!(panel.golden_create(2, WorkKind::Design).is_err());
        assert!(panel.golden_create(1, WorkKind::Image).is_err());
    }
    #[::core::prelude::v1::test]
    fn native_create_finite_admission_rejects_unloaded_filtered_and_nonempty_targets() {
        let (handle, endpoint) = channel("g".into());
        let mut panel = WorkPanel::new(handle, |_| {});
        assert!(panel.golden_create(1, WorkKind::Document).is_err());
        assert!(endpoint.try_recv().is_none());
        for filtered in [true, false] {
            let (mut panel, endpoint) = native_create_empty_panel();
            if filtered {
                panel.model.query = "hidden rows".into();
            } else {
                let page = panel.model.refresh("", None, WorkSort::Updated);
                panel.model.accept_page(&page,serde_json::from_value(json!({"revision":"1","items":[{"id":"existing","title":"Existing","kind":"document","documentVersion":2}],"nextCursor":null})).unwrap()).unwrap();
            }
            assert!(panel.golden_create(1, WorkKind::Document).is_err());
            assert!(endpoint.try_recv().is_none());
        }
    }
    #[::core::prelude::v1::test]
    fn native_create_finite_admission_does_not_reissue_after_unknown_or_known_rejection() {
        for error in [WorkServiceError::Unknown, WorkServiceError::Rejected] {
            let (mut panel, endpoint) = native_create_empty_panel();
            panel.golden_create(1, WorkKind::Document).unwrap();
            let command = endpoint.try_recv().unwrap();
            endpoint.complete(command.ticket, Err(error)).unwrap();
            panel.poll();
            assert!(panel.golden_create(1, WorkKind::Document).is_err());
            assert!(endpoint.try_recv().is_none());
        }
    }
}

// Optional production-capable observer; absent in ordinary/v2/Create flows.
// The root owns plan/preparation admission and must request a normal redraw after dispatch.
impl WorkPanel {
    fn measurement_selection_accepted(&mut self, id: &str, scope: u64) {
        let Some(measured) = &mut self.measurement else {
            return;
        };
        let Some(ticket) = measured.direct_selection.take() else {
            return;
        };
        let state = measured.state.borrow();
        if !matches!(
            state.active_operation(),
            Some(MeasurementOperation::LibrarySelectOnly(_))
        ) {
            return;
        }
        if self.unresolved_mutation || self.model.selected.as_deref() != Some(id) {
            drop(state);
            measured
                .state
                .borrow_mut()
                .fail("Work ordinary current selection differs from receipt");
            return;
        }
        let observed = WorkSelectionEvidence {
            ticket,
            action_id: state.active_id().unwrap_or("").into(),
            view: state.view().clone(),
            source_id: state.source().into(),
            query_scope: scope,
            selected_item_id: id.into(),
        };
        drop(state);
        let result = measured.state.borrow_mut().observe_selection(observed);
        if result.is_err() {
            measured
                .state
                .borrow_mut()
                .fail("Work terminal selection receipt rejected");
        }
        // This is reached only from ordinary terminal Select acceptance. Preserve
        // normal invalidations and require a new read after this exact receipt.
        if result.is_ok() {
            self.refresh();
        }
    }
    /// Uses the runner's pinned v3 preparation and this view's actual mailbox.
    /// The shell must retain the admission and same-profile broker together;
    /// attachment itself does not establish Finance readiness or start a phase.
    pub(crate) fn measurement_attach_prepared(
        &mut self,
        plan: &ValidatedMeasurementPlan,
        preparation: &crate::measurement_work_finance_preparation::WorkFinancePreparation,
        view: ViewIdentity,
    ) -> Result<(), MeasurementError> {
        if self.service.generation() != self.model.generation {
            return Err(MeasurementError("Work service generation differs"));
        }
        let evidence = preparation.work_evidence(plan, &self.service.generation())
            .map_err(|_| MeasurementError("Work v3 preparation unavailable"))?;
        self.measurement_attach(plan, evidence, view)
    }
    pub(crate) fn measurement_attach(
        &mut self,
        plan: &ValidatedMeasurementPlan,
        preparation: WorkPreparationEvidence,
        view: ViewIdentity,
    ) -> Result<(), MeasurementError> {
        if self.measurement.is_some()
            || self.closing
            || self.unresolved_mutation
            || !self.pending.is_empty()
            || self.templates_open
            || !self.model.query.is_empty()
            || self.model.kind.is_some()
            || preparation.source_generation != self.model.generation
        {
            return Err(MeasurementError("Work measurement attachment unavailable"));
        }
        let state = WorkMeasurementState::new(plan, preparation, view)?;
        self.measurement = Some(MeasuredWork {
            state: Rc::new(std::cell::RefCell::new(state)),
            scroll: UniformListScrollHandle::new(),
            layout: Rc::new(std::cell::Cell::new(0)),
            page: None,
            input_visible: Rc::new(std::cell::Cell::new(false)),
            input_layout: Rc::new(std::cell::Cell::new(0)),
            input_paint: Rc::new(std::cell::Cell::new(0)),
            input_event: Rc::new(std::cell::RefCell::new(None)),
            direct_selection: None,
        });
        self.refresh();
        Ok(())
    }
    // Supplied fixtures only: install into the existing shell-owned entity without a new panel.
    #[cfg(test)]
    pub(crate) fn measurement_test_install(&mut self, state: WorkMeasurementState) {
        self.model = WorkLibraryModel::new(self.service.generation());
        let ticket = self.model.refresh("", None, WorkSort::Title);
        self.model
            .accept_page(
                &ticket,
                serde_json::from_value(json!({"revision":"2","items":[],"nextCursor":null}))
                    .unwrap(),
            )
            .unwrap();
        self.measurement = Some(MeasuredWork {
            state: Rc::new(std::cell::RefCell::new(state)),
            scroll: UniformListScrollHandle::new(),
            layout: Rc::new(std::cell::Cell::new(0)),
            page: None,
            input_visible: Rc::new(std::cell::Cell::new(false)),
            input_layout: Rc::new(std::cell::Cell::new(0)),
            input_paint: Rc::new(std::cell::Cell::new(0)),
            input_event: Rc::new(std::cell::RefCell::new(None)),
            direct_selection: None,
        });
    }
    #[cfg(test)]
    pub(crate) fn measurement_test_install_selection(
        &mut self,
        view: ViewIdentity,
    ) -> MeasurementAction {
        let (state, model, action) =
            work_task4_tests::selection_fixture(view, self.service.generation());
        self.model = model;
        self.measurement = Some(MeasuredWork {
            state: Rc::new(std::cell::RefCell::new(state)),
            scroll: UniformListScrollHandle::new(),
            layout: Rc::new(std::cell::Cell::new(2)),
            page: None,
            input_visible: Rc::new(std::cell::Cell::new(false)),
            input_layout: Rc::new(std::cell::Cell::new(0)),
            input_paint: Rc::new(std::cell::Cell::new(0)),
            input_event: Rc::new(std::cell::RefCell::new(None)),
            direct_selection: None,
        });
        action
    }
    #[cfg(test)]
    pub(crate) fn measurement_test_state(&self) -> Rc<std::cell::RefCell<WorkMeasurementState>> {
        self.measurement.as_ref().unwrap().state.clone()
    }
    /// The registered root must separately confirm the real route, retained
    /// entity, active/visible window and existing measurement deadline.
    pub(crate) fn measurement_reveal(
        &mut self,
        view: ViewIdentity,
    ) -> Result<(), MeasurementError> {
        // Drain the same mailbox through its ordinary sole consumer. A busy
        // mailbox is not evidence of an empty queue; do not spin or wait.
        let events = self
            .service
            .try_poll()
            .ok_or(MeasurementError("Work reveal mailbox busy or unknown"))?;
        self.process_work_events(events);
        if self.closing
            || self.templates_open
            || self.close_state().unknown
            || self.close_state().pending != 0
            || self.model.loading
            || self.model.error.is_some()
        {
            return Err(MeasurementError("Work reveal panel not quiescent"));
        }
        let revision = self
            .model
            .revision
            .ok_or(MeasurementError("Work reveal missing source revision"))?
            .0;
        let measured = self
            .measurement
            .as_mut()
            .ok_or(MeasurementError("Work measurement unattached"))?;
        if self.service.generation() != self.model.generation
            || !measured
                .state
                .borrow()
                .matches_generation(&self.model.generation)
            || measured.page.is_some()
            || measured.direct_selection.is_some()
        {
            return Err(MeasurementError(
                "Work reveal source ownership changed or pending",
            ));
        }
        measured.state.borrow_mut().reveal(view, revision)?;
        measured.input_visible.set(false);
        measured.input_layout.set(0);
        measured.input_paint.set(0);
        *measured.input_event.borrow_mut() = None;
        Ok(())
    }
    pub(crate) fn measurement_input_request(&self) -> Option<InputRequest> {
        self.measurement
            .as_ref()
            .and_then(|m| m.state.borrow().input_request())
    }
    pub(crate) fn measurement_can_attach(&self, window:&Window) -> bool {
        let close=self.close_state();
        self.measurement.is_none() && !self.closing && !self.templates_open && !self.unresolved_mutation
            && close.pending==0 && !close.unknown && !close.dirty && !self.model.loading && self.model.error.is_none()
            && self.model.revision.is_some() && self.service.generation()==self.model.generation
            && self.model.query.is_empty() && self.model.kind.is_none() && self.search.is_some()
            && window.is_visible() && window.is_window_active()
    }
    pub(crate) fn measurement_ready_witness(&self, window:&Window, cx:&App)->Option<WorkReadyWitness>{
        if !self.measurement_ready(window,cx){return None;}
        let measured=self.measurement.as_ref()?;
        measured.state.borrow().ready_witness(measured.input_layout.get())
    }
    pub(crate) fn measurement_ready(&self, window: &Window, _cx: &App) -> bool {
        self.measurement.as_ref().is_some_and(|m| {
            let state = m.state.borrow();
            state.inventory_ready() && !state.deactivated() && state.matches_generation(&self.service.generation())
                && !self.closing && !self.templates_open && !self.unresolved_mutation
                && self.pending.is_empty() && !self.model.loading && self.model.error.is_none()
                && window.is_visible() && window.is_window_active() && m.input_visible.get()
                && m.input_layout.get() > 0 && self.search.is_some()
        })
    }
    pub(crate) fn measurement_is_deactivated(&self) -> bool {
        self.measurement.as_ref().is_some_and(|m| m.state.borrow().deactivated())
    }
    // Closed-vocabulary diagnostic only. No text, IDs, rows or evidence is
    // copied, and none of these observations can admit an input or action.
    pub(crate) fn measurement_wait_state(&self,window:&Window,cx:&App)->(&'static str,u64,u64,u64) {
        let Some(measured)=&self.measurement else{return ("unattached",0,0,0);};
        let state=measured.state.borrow();
        let request_layout=state.input_request_layout();
        let reason=if state.deactivated(){"route-deactivated"}
            else if !window.is_visible(){"window-hidden"}
            else if !window.is_window_active(){"window-inactive"}
            else if self.closing || self.templates_open || self.unresolved_mutation {"panel-unavailable"}
            else if !self.pending.is_empty() || self.model.loading {"source-pending"}
            else if self.model.error.is_some() || !state.inventory_ready(){"source-not-ready"}
            else if self.search.is_none(){"search-absent"}
            else if !measured.input_visible.get(){"search-not-visible"}
            else if state.active_id().is_none(){"action-not-armed"}
            else if request_layout.is_some_and(|floor|measured.input_layout.get()<=floor){"search-await-new-layout"}
            else if request_layout.is_some() && !self.search.as_ref().unwrap().read(cx).focus_handle(cx).is_focused(window){"search-await-focus"}
            else if request_layout.is_some() && measured.input_event.borrow().is_none(){"trusted-input-not-observed"}
            else if request_layout.is_some() && measured.input_paint.get()==0 {"input-paint-not-observed"}
            else if let Some(stage)=state.selection_wait_stage(){stage}
            else {"source-or-row-paint-pending"};
        (reason,measured.input_layout.get(),request_layout.unwrap_or(0),measured.input_paint.get())
    }
    pub(crate) fn measurement_focus_query(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(m) = &self.measurement else { return false; };
        let Some(request) = m.state.borrow().input_request() else { return false; };
        if self.closing || m.state.borrow().deactivated() || !window.is_visible() || !window.is_window_active()
            || !m.input_visible.get() || m.input_layout.get() <= request.layout_epoch { return false; }
        let Some(search) = &self.search else { return false; };
        search.update(cx, |search, cx| search.focus(window, cx));
        cx.notify();
        search.read(cx).focus_handle(cx).is_focused(window)
    }
    pub(crate) fn measurement_input_facts(&self, window: &Window, cx: &App) -> Option<WorkInputFacts> {
        let measured = self.measurement.as_ref()?;
        let (event, handler_layout_epoch) = measured.input_event.borrow().clone()?;
        let state = measured.state.borrow();
        let search = self.search.as_ref()?;
        if self.closing || state.deactivated() || state.retained_action_id() != Some(event.action_id.as_str())
            || state.view() != &event.view || self.model.query != event.text || search.read(cx).value().as_str() != event.text
            || !measured.input_visible.get() || !window.is_visible() || !window.is_window_active()
            || !search.read(cx).focus_handle(cx).is_focused(window)
            || handler_layout_epoch == 0 || measured.input_paint.get() <= handler_layout_epoch { return None; }
        Some(WorkInputFacts { event, handler_layout_epoch, layout_epoch: measured.input_paint.get() })
    }
    pub(crate) fn measurement_activity_paint(&self, view: &ViewIdentity, source: &str, window: &Window) -> Option<u64> {
        if self.closing || self.templates_open || self.unresolved_mutation || !window.is_visible() || !window.is_window_active() { return None; }
        self.measurement.as_ref()?.state.borrow().activity_paint(view, source)
    }
    pub(crate) fn measurement_action(
        &mut self,
        action: &MeasurementAction,
    ) -> Result<WorkObservation, MeasurementError> {
        let measured = self
            .measurement
            .as_ref()
            .ok_or(MeasurementError("Work measurement unattached"))?;
        let state = measured.state.borrow();
        let result = state.poll_evidence()?;
        if !state.inventory_ready() {
            return Ok(WorkObservation::Pending);
        }
        if state.current_action(action) {
            return Ok(result);
        }
        if self.model.loading
            || self.model.revision.is_none()
            || self.closing
            || self.templates_open
            || self.unresolved_mutation
        {
            return Ok(WorkObservation::Pending);
        }
        drop(state);
        let layout = measured
            .layout
            .get()
            .max(measured.state.borrow().layout_floor());
        measured.input_paint.set(0);
        *measured.input_event.borrow_mut() = None;
        let directive = measured.state.borrow_mut().begin_action(
            action,
            self.model.revision.unwrap().0,
            self.model.scope(),
            layout,
        )?;
        match directive {
            WorkDirective::SelectCurrentId(id) => self.select(&id),
            WorkDirective::ScrollToCurrentIndex(index) => {
                measured.scroll.scroll_to_item(index, ScrollStrategy::Top)
            }
            WorkDirective::LoadNextPage => self.load_more(),
            WorkDirective::ObserveQueryInput | WorkDirective::AwaitLayout => {}
        }
        self.measurement
            .as_ref()
            .unwrap()
            .state
            .borrow()
            .poll_evidence()
    }
    fn measurement_applied_page(&mut self, library_ticket: &LibraryTicket, previous: usize) {
        let Some(measured) = &mut self.measurement else {
            return;
        };
        let Some((expected, ticket)) = measured.page.as_ref() else {
            return;
        };
        if expected != library_ticket {
            return;
        }
        let ticket = ticket.clone();
        measured.page = None;
        // Hidden normal reads still update the ordinary model. They do not
        // become measurement evidence, and a pending action remains pending.
        if measured.state.borrow().deactivated() {
            return;
        }
        let state = measured.state.borrow();
        let inventory = !state.inventory_ready();
        let interested = inventory || state.accepts_query_page();
        drop(state);
        if !interested {
            return;
        }
        let Some(revision) = self.model.revision else {
            measured
                .state
                .borrow_mut()
                .fail("Work accepted page missing revision");
            return;
        };
        let Some(rows) = self.model.items.get(previous..) else {
            measured.state.borrow_mut().fail("Work accepted page range");
            return;
        };
        let page = WorkPageEvidence {
            ticket,
            query_scope: self.model.scope(),
            revision: revision.0,
            query: self.model.query.clone(),
            items: rows
                .iter()
                .map(|r| WorkSummary {
                    id: r.id.clone(),
                    title: r.title.clone(),
                    kind: r.kind.clone(),
                    document_version: r.document_version.unwrap_or(0),
                    document_revision: r.document_revision.unwrap_or(u64::MAX),
                })
                .collect(),
            next_cursor: self.model.cursor.clone(),
        };
        let result = if inventory {
            measured.state.borrow_mut().observe_inventory_page(page)
        } else {
            measured.state.borrow_mut().observe_applied_page(page)
        };
        if let Err(error) = result {
            measured.state.borrow_mut().fail(error.0);
            return;
        }
        if self.model.cursor.is_some() {
            self.load_more();
        } else {
            // Select acknowledgement and ordinary invalidation both refresh the
            // model. GPUI clamps scrolling while those reads leave the list empty.
            // Restore only this acknowledged target from the accepted current page;
            // stale/partial reads cannot scroll or stand in for its next row paint.
            let index = measured.state.borrow().selection_reveal_index(
                self.model.scope(), revision.0, self.model.selected.as_deref(),
            );
            if let Some(index) = index {
                measured.scroll.scroll_to_item(index, ScrollStrategy::Nearest);
            }
        }
    }
    fn measurement_row(&self, inner: AnyElement, id: String) -> AnyElement {
        let Some(measured) = &self.measurement else {
            return inner;
        };
        let state = measured.state.borrow();
        let Some(action_id) = state.retained_action_id() else {
            return inner;
        };
        let Some(revision) = self.model.revision else {
            return inner;
        };
        let evidence = WorkRowLayoutEvidence {
            action_id: action_id.into(),
            view: state.view().clone(),
            source_id: state.source().into(),
            revision: revision.0,
            query_scope: self.model.scope(),
            item_id: id,
            layout_epoch: 0,
            pass: WorkLayoutPass::RowPrepaint,
            row_bounds: [0.; 4],
            clip_bounds: [0.; 4],
            viewport_bounds: [0.; 4],
            window_active: false,
            window_visible: false,
        };
        MeasuredWorkRow {
            inner,
            observer: WorkRowObserver::Consumer {
                state: measured.state.clone(),
                serial: measured.layout.clone(),
                evidence,
            },
        }
        .into_any_element()
    }
    fn measurement_search(&self, inner: AnyElement, cx: &App) -> AnyElement {
        if let Some(measured) = &self.measurement {
            let view = measured.state.borrow().view().clone();
            MeasuredWorkRow {
                inner,
                observer: WorkRowObserver::Search {
                    visible: measured.input_visible.clone(),
                    serial: measured.layout.clone(),
                    layout: measured.input_layout.clone(),
                    input_paint: measured.input_paint.clone(),
                    input_event: measured.input_event.clone(),
                    text: self.search.as_ref().map(|search| search.read(cx).value().to_string()).unwrap_or_default(),
                    input: self.search.clone(),
                    state: measured.state.clone(),
                    view,
                },
            }
            .into_any_element()
        } else {
            inner
        }
    }
    #[cfg(test)]
    pub(crate) fn measurement_test_row(
        id: String,
        rows: Rc<std::cell::RefCell<Vec<String>>>,
    ) -> AnyElement {
        MeasuredWorkRow {
            inner: div().h(px(64.)).child(id.clone()).into_any_element(),
            observer: WorkRowObserver::Probe { rows, id },
        }
        .into_any_element()
    }
}

#[cfg(test)]
pub(crate) mod work_task4_tests {
    use super::*;
    use crate::continuation_measurement_contract::{MeasurementOwner, TrustedMeasurementBinding};
    // Supplied preparation/page/layout fixtures around the real model and mailbox.
    // These are not actual store preparation, native input or displayed-frame proof.
    fn fixed_id(i: usize) -> String {
        format!("20261106-0000-4000-8000-{i:012}")
    }
    fn summaries(start: usize, end: usize) -> Vec<WorkSummary> {
        (start..end)
            .map(|i| WorkSummary {
                id: fixed_id(i),
                title: format!("Synthetic library {i:04}"),
                kind: ["design", "image", "slides", "document", "video", "motion"][i % 6].into(),
                document_version: 2,
                document_revision: 0,
            })
            .collect()
    }
    fn projection(rows: &[WorkSummary]) -> Vec<Value> {
        rows.iter().map(|r|json!({"id":r.id,"title":r.title,"kind":r.kind,"documentVersion":r.document_version,"documentRevision":r.document_revision})).collect()
    }
    fn page_value() -> Value {
        let mut rows = summaries(0, 100);
        rows.reverse();
        json!({"revision":"3","items":projection(&rows),"nextCursor":null})
    }
    fn row(scope: u64, revision: u64, action_id: String, epoch: u64) -> WorkRowLayoutEvidence {
        WorkRowLayoutEvidence {
            action_id,
            view: ViewIdentity {
                id: "work-test-view".into(),
                epoch: 1,
            },
            source_id: "native-work-library".into(),
            revision,
            query_scope: scope,
            item_id: fixed_id(0),
            layout_epoch: epoch,
            pass: WorkLayoutPass::RowPrepaint,
            row_bounds: [0., 0., 640., 64.],
            clip_bounds: [0., 0., 640., 128.],
            viewport_bounds: [0., 0., 1200., 850.],
            window_active: true,
            window_visible: true,
        }
    }
    fn panel_ready_for_select() -> (
        WorkPanel,
        crate::work_service::WorkServiceEndpoint,
        MeasurementAction,
    ) {
        let (handle, endpoint) = crate::work_service::channel("g".into());
        let (state, model, action) = selection_fixture(
            ViewIdentity {
                id: "work-test-view".into(),
                epoch: 1,
            },
            handle.generation(),
        );
        let mut panel =
            WorkPanel::new(handle, |_| panic!("measurement select must never navigate"));
        panel.model = model;
        panel.measurement = Some(MeasuredWork {
            state: Rc::new(std::cell::RefCell::new(state)),
            scroll: UniformListScrollHandle::new(),
            layout: Rc::new(std::cell::Cell::new(2)),
            page: None,
            input_visible: Rc::new(std::cell::Cell::new(false)),
            input_layout: Rc::new(std::cell::Cell::new(0)),
            input_paint: Rc::new(std::cell::Cell::new(0)),
            input_event: Rc::new(std::cell::RefCell::new(None)),
            direct_selection: None,
        });
        (panel, endpoint, action)
    }
    pub(crate) fn selection_fixture(
        view: ViewIdentity,
        generation: &str,
    ) -> (WorkMeasurementState, WorkLibraryModel, MeasurementAction) {
        let fixture: Value = serde_json::from_str(include_str!(
            "../tests/fixtures/continuation_measurement_contract2.json"
        ))
        .unwrap();
        let bytes = fixture["runs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["id"] == "full120s-work-finance-active120")
            .unwrap()["canonicalPlan"]
            .as_str()
            .unwrap();
        let binding = TrustedMeasurementBinding {
            session_id: "20261109-0000-4000-8000-000000000001".into(),
            target: "native".into(),
            source_sha256: "a".repeat(64),
            artifact_sha256: "b".repeat(64),
            corpus_sha256: "c".repeat(64),
            preparation_sha256: "d".repeat(64),
            plan_sha256: format!("{:x}", Sha256::digest(bytes)),
        };
        let plan = ValidatedMeasurementPlan::parse(bytes.as_bytes(), &binding).unwrap();
        let actions: Vec<_> = plan
            .actions()
            .iter()
            .filter(|a| a.operation.owner() == MeasurementOwner::WorkLibrary)
            .cloned()
            .collect();
        let preparation = WorkPreparationEvidence {
            plan_sha256: plan.plan_sha256().into(),
            preparation_sha256: binding.preparation_sha256,
            source_sha256: binding.source_sha256,
            summary_sha256: format!(
                "{:x}",
                Sha256::digest(serde_json::to_vec(&projection(&summaries(0, 1000))).unwrap())
            ),
            count: 1000,
            reopened_owner_id: "pure-mailbox-fixture-not-runtime-authority".into(),
            source_id: "native-work-library".into(),
            source_generation: "g".into(),
        };
        let mut state = WorkMeasurementState::new(&plan, preparation, view.clone()).unwrap();
        for i in 0..10 {
            state
                .observe_inventory_page(WorkPageEvidence {
                    ticket: WorkTicket {
                        generation: "g".into(),
                        id: i as u64 + 100,
                    },
                    query_scope: 0,
                    revision: 2,
                    query: "".into(),
                    items: summaries(i * 100, (i + 1) * 100),
                    next_cursor: (i < 9).then(|| format!("inventory-{i}")),
                })
                .unwrap();
        }
        state.begin_action(&actions[0], 2, 0, 0).unwrap();
        let request = state.input_request().unwrap();
        let MeasurementOperation::LibraryQuery(query) = &actions[0].operation else {
            unreachable!()
        };
        state
            .observe_input(WorkInputEvidence {
                action_id: actions[0].id.clone(),
                view: view.clone(),
                source_id: "native-work-library".into(),
                revision: 2,
                query_scope: 1,
                input_serial: request.input_serial,
                text: query.clone(),
                handler_observed: true,
                focused: true,
                visible: true,
                editable: true,
            })
            .unwrap();
        let mut filtered = summaries(0, 100);
        filtered.reverse();
        state
            .observe_applied_page(WorkPageEvidence {
                ticket: WorkTicket {
                    generation: "g".into(),
                    id: 200,
                },
                query_scope: 1,
                revision: 2,
                query: query.clone(),
                items: filtered.clone(),
                next_cursor: None,
            })
            .unwrap();
        let mut l = row(1, 2, actions[0].id.clone(), 1);
        l.view = view.clone();
        state.observe_row_prepaint(l).unwrap();
        state.begin_action(&actions[1], 2, 1, 1).unwrap();
        let mut l = row(1, 2, actions[1].id.clone(), 2);
        l.view = view;
        state.observe_row_prepaint(l).unwrap();
        let mut model = WorkLibraryModel::new(generation);
        let ticket = model.refresh(query, None, WorkSort::Title);
        model
            .accept_page(
                &ticket,
                serde_json::from_value(
                    json!({"revision":"2","items":projection(&filtered),"nextCursor":null}),
                )
                .unwrap(),
            )
            .unwrap();
        (state, model, actions[2].clone())
    }
    #[::core::prelude::v1::test]
    fn measurement_selection_waits_for_current_read_in_both_invalidation_orders() {
        for invalidation_first in [false, true] {
            let (mut panel, endpoint, action) = panel_ready_for_select();
            assert_eq!(
                panel.measurement_action(&action).unwrap(),
                WorkObservation::Pending
            );
            let select = endpoint.try_recv().unwrap();
            assert!(matches!(
                select.request,
                WorkRequest::ItemCommand(WorkItemCommand::Select { .. })
            ));
            let mut reads = Vec::new();
            // An empty refresh frame clamps GPUI scrolling to the list origin.
            panel.measurement.as_ref().unwrap().scroll.scroll_to_item(0, ScrollStrategy::Top);
            if invalidation_first {
                endpoint.invalidate("3".into());
                panel.poll();
                reads.push(endpoint.try_recv().unwrap());
            }
            endpoint
                .complete(select.ticket, Ok(json!({"selectedItemId":fixed_id(0)})))
                .unwrap();
            if !invalidation_first {
                endpoint.invalidate("3".into());
            }
            panel.poll();
            while let Some(read) = endpoint.try_recv() {
                reads.push(read);
            }
            assert_eq!(reads.len(), 1, "only one page may be in flight");
            assert!(matches!(reads[0].request, WorkRequest::LibraryRead(_)));
            assert!(panel.deferred_page.is_some(), "current page must be queued");
            endpoint
                .complete(reads[0].ticket.clone(), Ok(page_value()))
                .unwrap();
            panel.poll();
            assert_eq!(
                panel.measurement_action(&action).unwrap(),
                WorkObservation::Pending,
                "prior read cannot replace exact current LibraryTicket"
            );
            assert_eq!(panel.measurement.as_ref().unwrap().scroll.logical_scroll_top_index(), 0, "stale source page cannot restore a selected row");
            let current = endpoint.try_recv().expect("deferred current page");
            assert!(matches!(current.request, WorkRequest::LibraryRead(_)));
            assert!(endpoint.try_recv().is_none());
            endpoint
                .complete(current.ticket, Ok(page_value()))
                .unwrap();
            panel.poll();
            assert_eq!(
                panel.measurement_action(&action).unwrap(),
                WorkObservation::Pending,
                "source receipt/page alone is not target layout"
            );
            let measured = panel.measurement.as_ref().unwrap();
            assert_eq!(measured.scroll.logical_scroll_top_index(), 99, "current reverse-ordered source page must reveal the acknowledged target again");
            measured
                .state
                .borrow_mut()
                .observe_row_prepaint(row(1, 2, action.id.clone(), 3))
                .unwrap();
            assert_eq!(
                measured.state.borrow().poll_evidence().unwrap(),
                WorkObservation::Pending
            );
            measured
                .state
                .borrow_mut()
                .observe_row_prepaint(row(panel.model.scope(), 3, action.id.clone(), 4))
                .unwrap();
            let WorkObservation::Complete(evidence) = panel.measurement_action(&action).unwrap()
            else {
                panic!("current acknowledged source and fresh target layout missing")
            };
            assert_eq!(evidence.revision, 3);
            assert_eq!(evidence.selected_item_id, Some(fixed_id(0)));
            assert!(endpoint.try_recv().is_none());
        }
    }
    #[::core::prelude::v1::test]
    fn measurement_unknown_and_close_never_replay_pending_selection() {
        for closing in [false, true] {
            let (mut panel, endpoint, action) = panel_ready_for_select();
            panel.measurement_action(&action).unwrap();
            let command = endpoint.try_recv().unwrap();
            if closing {
                panel.begin_close();
                endpoint
                    .complete(command.ticket, Ok(json!({"selectedItemId":fixed_id(0)})))
                    .unwrap();
            } else {
                endpoint
                    .complete(command.ticket, Err(WorkServiceError::Unknown))
                    .unwrap();
            }
            panel.poll();
            assert!(panel.measurement_action(&action).is_err());
            assert!(
                endpoint.try_recv().is_none(),
                "unknown/deactivated source action must not replay or refresh as success"
            );
            assert_eq!(panel.close_state().pending, 0);
            assert_eq!(panel.close_state().unknown, !closing);
        }
    }
    #[::core::prelude::v1::test]
    fn reveal_rejects_panel_lifecycle_and_source_obstructions() {
        use crate::continuation_measurement_work_tests::work_task4_tests as fixture;
        for mode in 0..8 {
            let (handle, _endpoint) = crate::work_service::channel("g".into());
            let mut panel = WorkPanel::new(handle, |_| panic!("fixture must not navigate"));
            panel.measurement_test_install(fixture::ready_for_view(fixture::view()));
            panel.deactivate();
            match mode {
                0 => panel.templates_open = true,
                1 => panel.closing = true,
                2 => panel.unresolved_mutation = true,
                3 => panel.model.loading = true,
                4 => panel.model.generation = "replacement-generation".into(),
                5 => {
                    panel.refresh();
                }
                6 => panel
                    .measurement
                    .as_ref()
                    .unwrap()
                    .state
                    .borrow_mut()
                    .fail("unknown outcome"),
                _ => panel.model.revision = None,
            }
            let mut view = fixture::view();
            view.epoch += 1;
            assert!(
                panel.measurement_reveal(view).is_err(),
                "obstruction {mode} must refuse reveal"
            );
        }
    }
    #[::core::prelude::v1::test]
    fn quiescent_retained_panel_reveals_with_same_identity_and_current_revision() {
        use crate::continuation_measurement_work_tests::work_task4_tests as fixture;
        let (handle, _endpoint) = crate::work_service::channel("g".into());
        let mut panel = WorkPanel::new(handle.clone(), |_| panic!("fixture must not navigate"));
        panel.measurement_test_install(fixture::ready_for_view(fixture::view()));
        let state = panel.measurement_test_state();
        panel.deactivate();
        assert!(crate::measurement_work_consumer::work_reveal_pending("finance",panel.measurement_is_deactivated()));
        // Committing the Work route while a window cannot yet reveal must not
        // consume the retry: the same retained owner is still deactivated.
        assert!(crate::measurement_work_consumer::work_reveal_pending("work",panel.measurement_is_deactivated()));
        let mut view = fixture::view();
        view.epoch += 1;
        panel
            .measurement_reveal(view)
            .expect("quiescent same panel should reveal");
        assert!(Rc::ptr_eq(&state, &panel.measurement_test_state()));
        assert!(!crate::measurement_work_consumer::work_reveal_pending("work",panel.measurement_is_deactivated()));
        assert_eq!(
            panel.measurement_action(&fixture::action(0, 0)).unwrap(),
            WorkObservation::Pending
        );
    }
    #[::core::prelude::v1::test]
    fn reveal_refuses_busy_mailbox_without_consuming_or_rebinding() {
        use crate::continuation_measurement_work_tests::work_task4_tests as fixture;
        let (handle, endpoint) = crate::work_service::channel("g".into());
        let mut panel = WorkPanel::new(handle, |_| panic!("fixture must not navigate"));
        panel.measurement_test_install(fixture::ready_for_view(fixture::view()));
        panel.deactivate();
        let state = panel.measurement_test_state();
        let mut next = fixture::view();
        next.epoch += 1;
        let lock = endpoint.mailbox_for_test();
        lock.hold(|| assert!(panel.measurement_reveal(next.clone()).is_err()));
        assert!(state.borrow().deactivated());
        assert_eq!(state.borrow().view(), &fixture::view());
        panel
            .measurement_reveal(next.clone())
            .expect("unlocked and drained panel can reveal");
        assert_eq!(state.borrow().view(), &next);
    }
    #[::core::prelude::v1::test]
    fn reveal_drains_queued_invalidation_and_waits_for_ordinary_read() {
        use crate::continuation_measurement_work_tests::work_task4_tests as fixture;
        let (handle, endpoint) = crate::work_service::channel("g".into());
        let mut panel = WorkPanel::new(handle, |_| panic!("fixture must not navigate"));
        panel.measurement_test_install(fixture::ready_for_view(fixture::view()));
        panel.deactivate();
        let state = panel.measurement_test_state();
        let mut next = fixture::view();
        next.epoch += 1;
        endpoint.invalidate("3".into());
        assert!(
            panel.measurement_reveal(next.clone()).is_err(),
            "queued invalidation must start an ordinary current read"
        );
        let read = endpoint
            .try_recv()
            .expect("the same panel must own the invalidation read");
        assert!(matches!(read.request, WorkRequest::LibraryRead(_)));
        assert_eq!(panel.close_state().pending, 1);
        endpoint
            .complete(
                read.ticket,
                Ok(json!({"revision":"3","items":[],"nextCursor":null})),
            )
            .unwrap();
        panel.poll();
        assert_eq!(panel.close_state().pending, 0);
        assert!(state.borrow().deactivated());
        panel
            .measurement_reveal(next.clone())
            .expect("settled current read permits reveal");
        assert_eq!(state.borrow().last_revision(), 3);
        assert_eq!(state.borrow().view(), &next);
        assert!(state.borrow().inventory_ready());
        assert!(endpoint.try_recv().is_none());
    }
    #[::core::prelude::v1::test]
    fn reveal_refuses_hidden_initial_or_partial_inventory_after_owned_page_drains() {
        use crate::continuation_measurement_work_tests::work_task4_tests as fixture;
        // The first case hides before page one; the second has already accepted
        // four actual mailbox pages and owns the fifth before hiding.
        for hide_after in [0usize, 4] {
            let (handle, endpoint) = crate::work_service::channel("g".into());
            let mut panel =
                WorkPanel::new(handle, |_| panic!("inventory fixture must not navigate"));
            let plan = fixture::plan();
            let view = fixture::view();
            panel
                .measurement_attach(&plan, fixture::preparation(&plan), view.clone())
                .unwrap();
            let state = panel.measurement_test_state();
            for page in 0..=hide_after {
                let read = endpoint
                    .try_recv()
                    .expect("the existing panel must own the next inventory read");
                assert!(matches!(&read.request, WorkRequest::LibraryRead(_)));
                if page == hide_after {
                    panel.deactivate();
                }
                let items = projection(&summaries(page * 100, (page + 1) * 100));
                endpoint.complete(read.ticket,Ok(json!({"revision":"2","items":items,"nextCursor":format!("inventory-{page}")}))).unwrap();
                panel.poll();
            }
            assert_eq!(
                panel.close_state().pending,
                0,
                "the actual hidden page must drain"
            );
            assert!(!panel.model.loading);
            assert!(state.borrow().deactivated());
            assert!(
                endpoint.try_recv().is_none(),
                "hidden page must not replay or start another read"
            );
            let mut next = view.clone();
            next.epoch += 1;
            assert!(
                panel.measurement_reveal(next.clone()).is_err(),
                "incomplete inventory cannot be accepted into a permanently pending run"
            );
            assert!(
                panel.measurement_reveal(next).is_err(),
                "refusal must not silently advance the view"
            );
            assert!(state.borrow().deactivated());
            assert_eq!(state.borrow().view(), &view);
            assert!(
                panel.measurement_action(&fixture::action(0, 0)).is_err(),
                "refusal remains explicit rather than accepted Pending"
            );
            assert!(endpoint.try_recv().is_none());
            assert!(Rc::ptr_eq(&state, &panel.measurement_test_state()));
        }
    }
    #[::core::prelude::v1::test]
    fn hidden_pending_selection_drains_but_cannot_reveal_or_replay() {
        let (mut panel, endpoint, action) = panel_ready_for_select();
        panel.measurement_action(&action).unwrap();
        let command = endpoint.try_recv().unwrap();
        panel.deactivate();
        endpoint
            .complete(command.ticket, Ok(json!({"selectedItemId":fixed_id(0)})))
            .unwrap();
        panel.poll();
        assert_eq!(panel.close_state().pending, 0);
        assert!(panel
            .measurement_reveal(ViewIdentity {
                id: "work-test-view".into(),
                epoch: 2
            })
            .is_err());
        assert!(panel.measurement_action(&action).is_err());
        assert!(
            endpoint.try_recv().is_none(),
            "late receipt cannot replay or refresh"
        );
    }
    #[::core::prelude::v1::test]
    fn measurement_mixed_selection_descriptor_never_acks_and_ordinary_transfer_drains() {
        let (mut panel, endpoint, action) = panel_ready_for_select();
        panel.measurement_action(&action).unwrap();
        let command = endpoint.try_recv().unwrap();
        let text = json!({"selectedItemId":fixed_id(0)}).to_string();
        let hash = format!("{:x}", Sha256::digest(text.as_bytes()));
        endpoint.complete(command.ticket,Ok(json!({"selectedItemId":fixed_id(0),"handle":"selection-transfer","totalBytes":text.len(),"sha256":hash}))).unwrap();
        panel.poll();
        assert!(
            panel.measurement_action(&action).is_err(),
            "a mixed terminal/descriptor envelope cannot qualify as terminal selection"
        );
        let chunk = endpoint
            .try_recv()
            .expect("ordinary transfer must remain owned and drain");
        assert!(matches!(chunk.request, WorkRequest::DocumentReadChunk(_)));
        assert!(
            endpoint.try_recv().is_none(),
            "an unqualified receipt must not start a measurement success refresh"
        );
        assert_eq!(panel.close_state().pending, 1);
        endpoint
            .complete(
                chunk.ticket,
                Ok(json!({"text":text,"nextCursor":null,"revision":null})),
            )
            .unwrap();
        panel.poll();
        assert_eq!(panel.close_state().pending, 0);
        assert!(
            !panel.close_state().unknown,
            "the ordinary valid transfer keeps its known terminal receipt"
        );
        assert!(
            panel.measurement_action(&action).is_err(),
            "later ordinary drain does not silently qualify the unsupported observer path"
        );
        assert!(endpoint.try_recv().is_none());
    }
}
