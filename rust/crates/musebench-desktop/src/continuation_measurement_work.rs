//! Finite source-local Work evidence. This module grants no source or runtime authority.
use crate::continuation_measurement_contract::{
    MeasurementAction, MeasurementError, ValidatedMeasurementPlan,
};
use crate::continuation_measurement_ledger::ViewIdentity;
use crate::work_service::WorkTicket;

#[derive(Clone, Debug)]
pub struct WorkPreparationEvidence {
    pub plan_sha256: String,
    pub preparation_sha256: String,
    pub source_sha256: String,
    pub summary_sha256: String,
    pub count: usize,
    pub reopened_owner_id: String,
    pub source_id: String,
    pub source_generation: String,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkSummary {
    pub id: String,
    pub title: String,
    pub kind: String,
    pub document_version: u64,
    pub document_revision: u64,
}
/// Capture from the actual attached panel before its first scheduled action.
/// Fields have no public constructor; the shell still owns phase admission.
#[derive(Clone, Debug)]
pub(crate) struct WorkReadyWitness {
    view: ViewIdentity,
    source_id: String,
    source_generation: String,
    revision: u64,
    layout_epoch: u64,
    retained_count: usize,
    summary_sha256: String,
}
impl WorkReadyWitness {
    pub(crate) fn view(&self) -> &ViewIdentity { &self.view }
    pub(crate) fn source_id(&self) -> &str { &self.source_id }
    pub(crate) fn source_generation(&self) -> &str { &self.source_generation }
    pub(crate) fn revision(&self) -> u64 { self.revision }
    pub(crate) fn layout_epoch(&self) -> u64 { self.layout_epoch }
    pub(crate) fn retained_count(&self) -> usize { self.retained_count }
    pub(crate) fn summary_sha256(&self) -> &str { &self.summary_sha256 }
}
#[derive(Clone, Debug)]
pub struct WorkPageEvidence {
    pub ticket: WorkTicket,
    pub query_scope: u64,
    pub revision: u64,
    pub query: String,
    pub items: Vec<WorkSummary>,
    pub next_cursor: Option<String>,
}
#[derive(Clone, Debug)]
pub struct WorkInputEvidence {
    pub action_id: String,
    pub view: ViewIdentity,
    pub source_id: String,
    pub revision: u64,
    pub query_scope: u64,
    pub input_serial: u64,
    pub text: String,
    pub handler_observed: bool,
    pub focused: bool,
    pub visible: bool,
    pub editable: bool,
}
/// Actual handler capture plus a later matching Search prepaint from the retained panel.
#[derive(Clone, Debug)]
pub(crate) struct WorkInputFacts {
    pub event: WorkInputEvidence,
    pub handler_layout_epoch: u64,
    pub layout_epoch: u64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkLayoutPass {
    MeasureOnly,
    RowPrepaint,
}
#[derive(Clone, Debug)]
pub struct WorkRowLayoutEvidence {
    pub action_id: String,
    pub view: ViewIdentity,
    pub source_id: String,
    pub revision: u64,
    pub query_scope: u64,
    pub item_id: String,
    pub layout_epoch: u64,
    pub pass: WorkLayoutPass,
    pub row_bounds: [f32; 4],
    pub clip_bounds: [f32; 4],
    pub viewport_bounds: [f32; 4],
    pub window_active: bool,
    pub window_visible: bool,
}
#[derive(Clone, Debug)]
pub struct WorkSelectionEvidence {
    pub ticket: WorkTicket,
    pub action_id: String,
    pub view: ViewIdentity,
    pub source_id: String,
    pub query_scope: u64,
    pub selected_item_id: String,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WorkDirective {
    ObserveQueryInput,
    LoadNextPage,
    ScrollToCurrentIndex(usize),
    SelectCurrentId(String),
    AwaitLayout,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkActionEvidence {
    pub action_id: String,
    pub view: ViewIdentity,
    pub source_id: String,
    pub baseline_revision: u64,
    pub revision: u64,
    pub query_scope: u64,
    pub target_id: Option<String>,
    pub selected_item_id: Option<String>,
    pub layout_epoch: u64,
    pub input_serial: Option<u64>,
    pub content_sha256: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WorkObservation {
    Pending,
    Complete(WorkActionEvidence),
}
use crate::continuation_measurement_contract::{MeasurementOperation, MeasurementOwner};
use crate::continuation_measurement_ledger::InputRequest;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

type Result<T> = std::result::Result<T, MeasurementError>;
fn need(ok: bool, why: &'static str) -> Result<()> {
    if ok {
        Ok(())
    } else {
        Err(MeasurementError(why))
    }
}
fn digest(bytes: impl AsRef<[u8]>) -> String {
    format!("{:x}", Sha256::digest(bytes.as_ref()))
}
fn fixed_id(i: usize) -> String {
    format!("20261106-0000-4000-8000-{i:012}")
}
fn fixed_index(id: &str) -> Result<usize> {
    let i = id
        .strip_prefix("20261106-0000-4000-8000-")
        .and_then(|s| s.parse::<usize>().ok())
        .ok_or(MeasurementError("Work recipe identity"))?;
    need(i < 1000 && id == fixed_id(i), "Work recipe identity")?;
    Ok(i)
}
fn check_summary(row: &WorkSummary) -> Result<usize> {
    let i = fixed_index(&row.id)?;
    need(
        row.title == format!("Synthetic library {i:04}")
            && row.kind == ["design", "image", "slides", "document", "video", "motion"][i % 6]
            && row.document_version == 2
            && row.document_revision == 0,
        "Work actual summary differs from prepared recipe",
    )?;
    Ok(i)
}
pub(crate) fn recipe_summary_sha() -> String {
    // Stream the fixed canonical projection; retain no second library cache.
    let mut hash = Sha256::new();
    hash.update(b"[");
    for i in 0..1000 {
        if i != 0 {
            hash.update(b",");
        }
        let row = json!({"id":fixed_id(i),"title":format!("Synthetic library {i:04}"),"kind":(["design","image","slides","document","video","motion"][i%6]),"documentVersion":2,"documentRevision":0});
        hash.update(serde_json::to_vec(&row).expect("fixed JSON summary"));
    }
    hash.update(b"]");
    format!("{:x}", hash.finalize())
}
fn visible_intersection(parts: &[[f32; 4]]) -> bool {
    let mut left = f32::NEG_INFINITY;
    let mut top = f32::NEG_INFINITY;
    let mut right = f32::INFINITY;
    let mut bottom = f32::INFINITY;
    for [x, y, w, h] in parts {
        if ![x, y, w, h].iter().all(|v| v.is_finite()) || *w <= 0. || *h <= 0. {
            return false;
        }
        left = left.max(*x);
        top = top.max(*y);
        right = right.min(x + w);
        bottom = bottom.min(y + h);
    }
    left.is_finite()
        && top.is_finite()
        && right.is_finite()
        && bottom.is_finite()
        && right > left
        && bottom > top
}
struct Active {
    action: MeasurementAction,
    baseline_revision: u64,
    scope: u64,
    layout: u64,
    input: Option<InputRequest>,
    input_seen: bool,
    content_sha: Option<String>,
    selection_ticket: Option<WorkTicket>,
    selection_ack: bool,
    selection_page: bool,
    complete: Option<WorkActionEvidence>,
}
pub struct WorkMeasurementState {
    actions: Vec<MeasurementAction>,
    next: usize,
    view: ViewIdentity,
    source: String,
    generation: String,
    ready: bool,
    deactivated: bool,
    error: Option<MeasurementError>,
    inventory_ids: [bool; 1000],
    inventory_count: usize,
    inventory_pages: usize,
    inventory_scope: Option<u64>,
    inventory_revision: Option<u64>,
    inventory_cursors: BTreeSet<String>,
    last_revision: u64,
    input_serial: u64,
    layout_floor: u64,
    query: String,
    query_scope: u64,
    page_ids: Vec<String>,
    page_cursors: BTreeSet<String>,
    page_count: usize,
    page_complete: bool,
    active: Option<Active>,
    visible_paint: Option<WorkRowLayoutEvidence>,
}
impl WorkMeasurementState {
    pub fn new(
        plan: &ValidatedMeasurementPlan,
        preparation: WorkPreparationEvidence,
        view: ViewIdentity,
    ) -> Result<Self> {
        need(
            plan.profile_id() == "work-finance-active120" && plan.binding.target == "native",
            "Work fixed profile",
        )?;
        need(
            preparation.plan_sha256 == plan.plan_sha256()
                && preparation.preparation_sha256 == plan.binding.preparation_sha256
                && preparation.source_sha256 == plan.binding.source_sha256
                && preparation.count == 1000
                && preparation.summary_sha256 == recipe_summary_sha(),
            "Work preparation binding",
        )?;
        need(
            !preparation.reopened_owner_id.is_empty()
                && preparation.reopened_owner_id.len() <= 128
                && preparation.source_id == "native-work-library"
                && !preparation.source_generation.is_empty()
                && preparation.source_generation.len() <= 128
                && !view.id.is_empty()
                && view.id.len() <= 128
                && view.epoch > 0,
            "Work source/view binding",
        )?;
        Ok(Self {
            actions: plan
                .actions()
                .iter()
                .filter(|a| a.operation.owner() == MeasurementOwner::WorkLibrary)
                .cloned()
                .collect(),
            next: 0,
            view,
            source: preparation.source_id,
            generation: preparation.source_generation,
            ready: false,
            deactivated: false,
            error: None,
            inventory_ids: [false; 1000],
            inventory_count: 0,
            inventory_pages: 0,
            inventory_scope: None,
            inventory_revision: None,
            inventory_cursors: BTreeSet::new(),
            last_revision: 0,
            input_serial: 0,
            layout_floor: 0,
            query: String::new(),
            query_scope: 0,
            page_ids: Vec::new(),
            page_cursors: BTreeSet::new(),
            page_count: 0,
            page_complete: false,
            active: None,
            visible_paint: None,
        })
    }
    fn live(&self) -> Result<()> {
        if let Some(error) = &self.error {
            return Err(error.clone());
        }
        need(!self.deactivated, "Work view deactivated")
    }
    pub(crate) fn fail(&mut self, why: &'static str) {
        if self.error.is_none() {
            self.error = Some(MeasurementError(why));
        }
    }
    pub fn observe_inventory_page(&mut self, page: WorkPageEvidence) -> Result<()> {
        self.live()?;
        need(
            !self.ready
                && self.inventory_pages < 100
                && page.ticket.generation == self.generation
                && page.query.is_empty()
                && page.items.len() <= 100,
            "Work bounded inventory page",
        )?;
        need(
            self.inventory_scope.is_none_or(|s| s == page.query_scope)
                && self.inventory_revision.is_none_or(|r| r == page.revision),
            "Work inventory changed source",
        )?;
        need(
            page.next_cursor
                .as_ref()
                .is_none_or(|c| !c.is_empty() && c.len() <= 128 * 1024)
                && (!page.items.is_empty() || page.next_cursor.is_none()),
            "Work inventory cursor progress",
        )?;
        if let Some(cursor) = &page.next_cursor {
            need(
                self.inventory_cursors.insert(digest(cursor)),
                "Work repeated inventory cursor",
            )?;
        }
        self.inventory_scope = Some(page.query_scope);
        self.inventory_revision = Some(page.revision);
        self.inventory_pages += 1;
        for row in page.items {
            let i = check_summary(&row)?;
            need(!self.inventory_ids[i], "Work duplicate inventory identity")?;
            self.inventory_ids[i] = true;
            self.inventory_count += 1;
        }
        self.last_revision = page.revision;
        self.ready = page.next_cursor.is_none() && self.inventory_count == 1000;
        Ok(())
    }
    pub fn inventory_ready(&self) -> bool {
        self.ready && self.live().is_ok()
    }
    pub(crate) fn ready_witness(&self, layout_epoch:u64) -> Option<WorkReadyWitness> {
        if !self.inventory_ready() || self.next != 0 || self.active.is_some() || layout_epoch == 0 { return None; }
        Some(WorkReadyWitness {view:self.view.clone(),source_id:self.source.clone(),source_generation:self.generation.clone(),
            revision:self.last_revision,layout_epoch,retained_count:self.inventory_count,summary_sha256:recipe_summary_sha()})
    }
    pub fn input_request(&self) -> Option<InputRequest> {
        self.active
            .as_ref()
            .filter(|a| a.complete.is_none())
            .and_then(|a| a.input.clone())
    }
    pub(crate) fn input_request_layout(&self) -> Option<u64> {
        self.active.as_ref().filter(|a|a.complete.is_none()).and_then(|a|a.input.as_ref()).map(|request|request.layout_epoch)
    }
    pub(crate) fn current_action(&self, action: &MeasurementAction) -> bool {
        self.active.as_ref().is_some_and(|a| &a.action == action)
    }
    pub(crate) fn active_id(&self) -> Option<&str> {
        self.active
            .as_ref()
            .filter(|a| a.complete.is_none())
            .map(|a| a.action.id.as_str())
    }
    pub(crate) fn retained_action_id(&self) -> Option<&str> {
        self.active.as_ref().map(|a| a.action.id.as_str())
    }
    pub(crate) fn activity_paint(&self, view: &ViewIdentity, source: &str) -> Option<u64> {
        let row = self.visible_paint.as_ref()?;
        let complete = self.active.as_ref()?.complete.as_ref()?;
        (self.live().is_ok() && &self.view == view && self.source == source
            && &row.view == view && row.source_id == source && row.item_id == *complete.target_id.as_ref()?
            && row.layout_epoch > complete.layout_epoch).then_some(row.layout_epoch)
    }
    pub(crate) fn active_operation(&self) -> Option<&MeasurementOperation> {
        self.active
            .as_ref()
            .filter(|a| a.complete.is_none())
            .map(|a| &a.action.operation)
    }
    pub(crate) fn view(&self) -> &ViewIdentity {
        &self.view
    }
    pub(crate) fn source(&self) -> &str {
        &self.source
    }
    pub(crate) fn expected_query(&self) -> &str {
        &self.query
    }
    pub(crate) fn last_revision(&self) -> u64 {
        self.last_revision
    }
    pub(crate) fn layout_floor(&self) -> u64 {
        self.layout_floor
    }
    pub(crate) fn deactivated(&self) -> bool {
        self.deactivated
    }
    pub(crate) fn matches_generation(&self, generation: &str) -> bool {
        self.generation == generation
    }
    pub(crate) fn awaiting_query(&self, query: &str) -> bool {
        self.active.as_ref().is_some_and(|a| {
            a.complete.is_none()
                && matches!(&a.action.operation,MeasurementOperation::LibraryQuery(q) if q == query)
        })
    }
    pub(crate) fn accepts_query_page(&self) -> bool {
        self.active
            .as_ref()
            .is_some_and(|a| a.complete.is_none() && (a.input_seen || a.selection_ack))
    }
    /// A refresh may paint an empty list and clamp its scroll offset. Resolve the
    /// acknowledged selection against the newly accepted order, never a saved index.
    /// This requests visibility only; admission still needs a fresh real row prepaint.
    pub(crate) fn selection_reveal_index(
        &self,
        scope: u64,
        revision: u64,
        selected_id: Option<&str>,
    ) -> Option<usize> {
        self.live().ok()?;
        let active = self.active.as_ref()?;
        let MeasurementOperation::LibrarySelectOnly(i) = active.action.operation else {
            return None;
        };
        let id = fixed_id(i as usize);
        if active.complete.is_some() || !active.selection_ack || !active.selection_page
            || !self.page_complete || scope != self.query_scope || scope <= active.scope
            || revision != self.last_revision || selected_id != Some(id.as_str()) {
            return None;
        }
        self.page_ids.iter().position(|row| row == &id)
    }
    pub(crate) fn selection_wait_stage(&self) -> Option<&'static str> {
        let active = self.active.as_ref()?;
        if active.complete.is_some() || !matches!(active.action.operation, MeasurementOperation::LibrarySelectOnly(_)) {
            return None;
        }
        Some(if !active.selection_ack { "selection-await-ack" }
            else if !active.selection_page { "selection-await-current-page" }
            else { "selection-await-visible-row" })
    }
    pub fn begin_action(
        &mut self,
        action: &MeasurementAction,
        revision: u64,
        scope: u64,
        layout: u64,
    ) -> Result<WorkDirective> {
        self.live()?;
        need(
            self.ready
                && self.actions.get(self.next) == Some(action)
                && self.active.as_ref().is_none_or(|a| a.complete.is_some())
                && revision >= self.last_revision
                && layout >= self.layout_floor,
            "Work canonical action/fresh source",
        )?;
        let mut active = Active {
            action: action.clone(),
            baseline_revision: revision,
            scope,
            layout,
            input: None,
            input_seen: false,
            content_sha: None,
            selection_ticket: None,
            selection_ack: false,
            selection_page: false,
            complete: None,
        };
        let directive = match &action.operation {
            MeasurementOperation::LibraryQuery(_) => {
                self.input_serial = self
                    .input_serial
                    .checked_add(1)
                    .ok_or(MeasurementError("Work input serial overflow"))?;
                active.input = Some(InputRequest {
                    action_id: action.id.clone(),
                    view: self.view.clone(),
                    source_id: self.source.clone(),
                    baseline_revision: revision,
                    input_serial: self.input_serial,
                    layout_epoch: layout,
                });
                WorkDirective::ObserveQueryInput
            }
            MeasurementOperation::LibraryScroll(i) => {
                need(
                    self.page_complete && scope == self.query_scope,
                    "Work current query not ready",
                )?;
                let id = fixed_id(*i as usize);
                WorkDirective::ScrollToCurrentIndex(
                    self.page_ids
                        .iter()
                        .position(|v| v == &id)
                        .ok_or(MeasurementError("Work target absent from actual query"))?,
                )
            }
            MeasurementOperation::LibrarySelectOnly(i) => {
                need(
                    self.page_complete
                        && scope == self.query_scope
                        && self.page_ids.contains(&fixed_id(*i as usize)),
                    "Work selection query not ready",
                )?;
                WorkDirective::SelectCurrentId(fixed_id(*i as usize))
            }
            _ => return Err(MeasurementError("Work unsupported operation")),
        };
        self.last_revision = revision;
        self.visible_paint = None;
        self.active = Some(active);
        Ok(directive)
    }
    pub fn observe_input(&mut self, event: WorkInputEvidence) -> Result<()> {
        self.live()?;
        let active = self
            .active
            .as_mut()
            .ok_or(MeasurementError("Work no armed input"))?;
        let request = active
            .input
            .as_ref()
            .ok_or(MeasurementError("Work no armed input"))?;
        need(
            !active.input_seen
                && event.action_id == active.action.id
                && event.view == self.view
                && event.source_id == self.source
                && event.revision >= request.baseline_revision
                && event.input_serial == request.input_serial
                && event.query_scope > active.scope
                && event.handler_observed
                && event.focused
                && event.visible
                && event.editable
                && matches!(&active.action.operation,MeasurementOperation::LibraryQuery(q) if q == &event.text),
            "Work input binding/handler/focus",
        )?;
        active.input_seen = true;
        active.content_sha = Some(digest(&event.text));
        self.query = event.text;
        self.query_scope = event.query_scope;
        self.page_ids.clear();
        self.page_cursors.clear();
        self.page_count = 0;
        self.page_complete = false;
        self.last_revision = event.revision;
        Ok(())
    }
    pub fn observe_applied_page(&mut self, page: WorkPageEvidence) -> Result<()> {
        self.live()?;
        let active = self
            .active
            .as_mut()
            .ok_or(MeasurementError("Work page without action"))?;
        let selection = matches!(
            active.action.operation,
            MeasurementOperation::LibrarySelectOnly(_)
        );
        need(
            page.ticket.generation == self.generation
                && page.revision >= self.last_revision
                && page.revision >= active.baseline_revision
                && page.query == self.query
                && page.items.len() <= 100,
            "Work applied page source/query",
        )?;
        if selection {
            need(
                page.query_scope > active.scope,
                "Work selection requires refreshed query",
            )?;
            if !active.selection_ack {
                return Ok(());
            }
        } else {
            need(
                active.input_seen && page.query_scope == self.query_scope,
                "Work page before matching handler/current scope",
            )?;
        }
        if selection && page.query_scope != self.query_scope {
            self.page_ids.clear();
            self.page_cursors.clear();
            self.page_count = 0;
            self.page_complete = false;
            self.query_scope = page.query_scope;
        }
        need(
            !self.page_complete && self.page_count < 100,
            "Work duplicate or excessive query page",
        )?;
        self.page_count += 1;
        need(
            page.next_cursor
                .as_ref()
                .is_none_or(|c| !c.is_empty() && c.len() <= 128 * 1024)
                && (!page.items.is_empty() || page.next_cursor.is_none()),
            "Work query cursor progress",
        )?;
        if let Some(cursor) = &page.next_cursor {
            need(
                self.page_cursors.len() < 100 && self.page_cursors.insert(digest(cursor)),
                "Work repeated query cursor",
            )?;
        }
        for row in page.items {
            check_summary(&row)?;
            need(
                row.title.contains(&self.query)
                    && !self.page_ids.contains(&row.id)
                    && self.page_ids.len() < 100,
                "Work query summary set",
            )?;
            self.page_ids.push(row.id);
        }
        if page.next_cursor.is_none() {
            need(self.page_ids.len() == 100, "Work query cardinality")?;
            self.page_complete = true;
        }
        self.last_revision = page.revision;
        if selection {
            active.selection_page = self.page_complete;
        }
        Ok(())
    }
    pub fn track_selection_ticket(&mut self, ticket: WorkTicket) -> Result<()> {
        self.live()?;
        let active = self
            .active
            .as_mut()
            .ok_or(MeasurementError("Work no pending selection"))?;
        need(
            matches!(
                active.action.operation,
                MeasurementOperation::LibrarySelectOnly(_)
            ) && active.complete.is_none()
                && active.selection_ticket.is_none()
                && ticket.generation == self.generation,
            "Work actual selection ticket",
        )?;
        active.selection_ticket = Some(ticket);
        Ok(())
    }
    pub fn observe_selection(&mut self, event: WorkSelectionEvidence) -> Result<()> {
        self.live()?;
        let active = self
            .active
            .as_mut()
            .ok_or(MeasurementError("Work no pending selection"))?;
        let MeasurementOperation::LibrarySelectOnly(i) = active.action.operation else {
            return Err(MeasurementError("Work no pending selection"));
        };
        need(
            !active.selection_ack
                && active.selection_ticket.as_ref() == Some(&event.ticket)
                && event.action_id == active.action.id
                && event.view == self.view
                && event.source_id == self.source
                && event.query_scope == active.scope
                && event.selected_item_id == fixed_id(i as usize),
            "Work selection receipt identity",
        )?;
        active.selection_ack = true;
        active.selection_page = false;
        Ok(())
    }
    pub fn observe_row_prepaint(&mut self, row: WorkRowLayoutEvidence) -> Result<()> {
        self.live()?;
        let Some(active) = self.active.as_mut() else {
            return Ok(());
        };
        if row.pass != WorkLayoutPass::RowPrepaint
            || row.action_id != active.action.id
            || row.view != self.view
            || row.source_id != self.source
            || row.revision != self.last_revision
            || row.query_scope != self.query_scope
            || row.layout_epoch <= active.layout
            || !row.window_active
            || !row.window_visible
            || !visible_intersection(&[row.row_bounds, row.clip_bounds, row.viewport_bounds])
            || !self.page_complete
            || !self.page_ids.contains(&row.item_id)
        {
            return Ok(());
        }
        if let Some(complete) = &active.complete {
            if complete.target_id.as_ref() == Some(&row.item_id) && row.layout_epoch > complete.layout_epoch {
                self.visible_paint = Some(row);
            }
            return Ok(());
        }
        let selected = match active.action.operation {
            MeasurementOperation::LibraryQuery(_) => {
                if !active.input_seen {
                    return Ok(());
                }
                None
            }
            MeasurementOperation::LibraryScroll(i) => {
                if row.item_id != fixed_id(i as usize) {
                    return Ok(());
                }
                None
            }
            MeasurementOperation::LibrarySelectOnly(i) => {
                if !active.selection_ack
                    || !active.selection_page
                    || row.item_id != fixed_id(i as usize)
                {
                    return Ok(());
                }
                Some(row.item_id.clone())
            }
            _ => return Err(MeasurementError("Work unsupported row operation")),
        };
        self.layout_floor = row.layout_epoch;
        active.complete = Some(WorkActionEvidence {
            action_id: active.action.id.clone(),
            view: self.view.clone(),
            source_id: self.source.clone(),
            baseline_revision: active.baseline_revision,
            revision: row.revision,
            query_scope: row.query_scope,
            target_id: Some(row.item_id),
            selected_item_id: selected,
            layout_epoch: row.layout_epoch,
            input_serial: active.input.as_ref().map(|r| r.input_serial),
            content_sha256: active.content_sha.clone(),
        });
        self.next += 1;
        Ok(())
    }
    pub fn poll_evidence(&self) -> Result<WorkObservation> {
        self.live()?;
        Ok(self
            .active
            .as_ref()
            .and_then(|a| a.complete.clone())
            .map(WorkObservation::Complete)
            .unwrap_or(WorkObservation::Pending))
    }
    pub fn deactivate(&mut self) {
        self.visible_paint = None;
        self.deactivated = true;
    }
    /// Rebind the same quiescent consumer to a later real view epoch. Runtime
    /// authority and route/window/deadline checks remain with the calling root.
    pub(crate) fn reveal(&mut self, view: ViewIdentity, observed_revision: u64) -> Result<()> {
        need(
            self.error.is_none() && self.deactivated,
            "Work reveal requires a healthy deactivated view",
        )?;
        // A hidden inventory page is settled by the ordinary model but is not
        // measurement evidence. Without a complete inventory there is no
        // current owned continuation: refuse instead of accepting a stuck run.
        need(self.ready, "Work reveal incomplete inventory")?;
        need(
            view.id == self.view.id
                && !view.id.is_empty()
                && view.id.len() <= 128
                && self
                    .view
                    .epoch
                    .checked_add(1)
                    .is_some_and(|minimum| view.epoch >= minimum),
            "Work reveal view identity/epoch",
        )?;
        need(
            observed_revision >= self.last_revision,
            "Work reveal stale source revision",
        )?;
        need(
            self.active
                .as_ref()
                .is_none_or(|active| active.complete.is_some()),
            "Work reveal pending action",
        )?;
        need(
            self.actions.get(self.next).is_none_or(|action| {
                matches!(&action.operation, MeasurementOperation::LibraryQuery(_))
            }),
            "Work reveal requires next canonical query",
        )?;
        self.view = view;
        self.visible_paint = None;
        self.last_revision = observed_revision;
        self.deactivated = false;
        self.active = None;
        self.query.clear();
        self.query_scope = 0;
        self.page_ids.clear();
        self.page_cursors.clear();
        self.page_count = 0;
        self.page_complete = false;
        Ok(())
    }
}
