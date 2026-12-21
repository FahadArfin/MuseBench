//! Bounded Finance action facts; no runtime registration, clock or source authority.
use crate::continuation_measurement_contract::{
    MeasurementAction, MeasurementError, MeasurementOperation, MeasurementOwner,
};
use crate::continuation_measurement_ledger::{
    InputReceipt, InputRequest, ReceiptBinding, ViewIdentity,
};
use crate::finance_service::FinanceTicket;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
#[derive(Clone, Debug)]
pub(crate) struct FinanceTarget {
    pub cycle: u8,
    pub query: String,
    pub logical_index: u16,
    pub target_id: String,
    pub merchant: String,
    pub total: usize,
}
#[derive(Clone, Debug)]
pub(crate) struct FinanceSourceBinding {
    pub source_id: String,
    pub preparation_sha256: String,
    pub recipe_sha256: String,
    pub baseline_revision: u64,
    pub summary: Value,
    pub targets: Vec<FinanceTarget>,
}
#[derive(Clone, Debug)]
pub(crate) struct FinanceScope {
    pub generation: String,
    pub view: ViewIdentity,
    pub source_id: String,
    pub revision: u64,
    pub summary_ticket: FinanceTicket,
    pub month: String,
    pub currency: String,
    pub query: String,
    pub protected_storage: bool,
    pub sample: bool,
    pub unknown: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FinanceRequestKind {
    Summary,
    Rows,
    Budget,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FinancePane {
    Transactions,
    Budgets,
    Overview,
}
#[derive(Clone, Debug)]
pub(crate) struct FinanceLayout {
    pub view: ViewIdentity,
    pub action_id: String,
    pub source_id: String,
    pub revision: u64,
    pub epoch: u64,
    pub pane: FinancePane,
    pub query: String,
    pub source_ticket: FinanceTicket,
    pub target_id: Option<String>,
    pub merchant: Option<String>,
    pub local_index: Option<usize>,
    pub visible: bool,
    pub clipped: bool,
    pub focused: bool,
    pub bounds: [f32; 4],
}
#[derive(Clone, Debug)]
pub(crate) struct FinanceEvidence {
    pub action_id: String,
    pub operation: MeasurementOperation,
    pub owner: MeasurementOwner,
    pub view: ViewIdentity,
    pub source_id: String,
    pub baseline_revision: u64,
    pub revision: u64,
    pub layout_epoch: u64,
    pub evidence_sha256: String,
}
#[derive(Clone, Debug)]
pub(crate) enum FinanceEffect {
    Pending,
    Input(InputRequest),
    Scope { query: String },
    NextPage { cursor: String, revision: u64 },
    Scroll { local_index: usize },
    Budget { revision: u64, amount_minor: i64 },
    AwaitSummary,
    AwaitRows,
    Overview,
    Complete(FinanceEvidence),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    Input,
    Summary,
    Rows,
    Budget,
    Layout,
    Complete,
}
#[derive(Clone)]
struct Active {
    action: MeasurementAction,
    baseline: u64,
    stage: Stage,
    input: Option<InputRequest>,
    layout_baseline: u64,
    source_ticket: Option<FinanceTicket>,
}
pub(crate) struct FinanceMeasurement {
    binding: ReceiptBinding,
    source: FinanceSourceBinding,
    view: ViewIdentity,
    revision: u64,
    budget: Option<i64>,
    mutation_digest: String,
    active: Option<Active>,
    failure: Option<&'static str>,
    input_serial: u64,
    layout_epoch: u64,
    last_action: Option<u16>,
    pending: Option<(FinanceTicket, FinanceRequestKind)>,
    last_ticket: u64,
    query: Option<FinanceTarget>,
    pages: usize,
    seen_rows: usize,
    last_sort: Option<(String, String)>,
    next_cursor: Option<String>,
    returned_cursors: BTreeSet<String>,
    spent_cursors: BTreeSet<String>,
    target: Option<(usize, String, String)>,
    page_ticket: Option<FinanceTicket>,
    page_digest: String,
}
macro_rules! need {
    ($ok:expr,$why:literal) => {
        if !$ok {
            return Err(MeasurementError($why));
        }
    };
}
fn hash(bytes: impl AsRef<[u8]>) -> String {
    format!("{:x}", Sha256::digest(bytes.as_ref()))
}
fn bounded(value: &str) -> bool {
    !value.is_empty() && value.len() <= 200 && !value.chars().any(char::is_control)
}
fn hash_string(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
impl FinanceMeasurement {
    pub(crate) fn new(
        binding: ReceiptBinding,
        source: FinanceSourceBinding,
        view: ViewIdentity,
    ) -> Result<Self, MeasurementError> {
        need!(
            bounded(&source.source_id)
                && bounded(&binding.owner.generation)
                && bounded(&view.id)
                && view.epoch > 0,
            "Finance owner binding invalid"
        );
        need!(
            hash_string(&source.preparation_sha256)
                && hash_string(&source.recipe_sha256)
                && source.targets.len() == 6,
            "Finance prepared bindings invalid"
        );
        need!(
            source.summary["month"] == "2026-11"
                && source.summary["currency"] == "USD"
                && source.summary["transactionCount"] == 25000,
            "Finance prepared summary differs"
        );
        need!(
            serde_json::to_vec(&source.summary)
                .map_err(|_| MeasurementError("Finance summary encoding"))?
                .len()
                <= 24000,
            "Finance summary bound"
        );
        for (i, q) in source.targets.iter().enumerate() {
            let c = (i * 2 + 1) as u8;
            need!(
                q.cycle == c
                    && q.query == format!("Synthetic transaction {c}")
                    && q.logical_index == u16::from(c) * 1000
                    && q.total == (if c == 1 { 11000 } else { 1000 })
                    && bounded(&q.target_id)
                    && q.merchant
                        == format!("Synthetic transaction {c} row {:05}", q.logical_index),
                "Finance target binding differs"
            );
        }
        let revision = source.baseline_revision;
        let this = Self {
            binding,
            source,
            view,
            revision,
            budget: None,
            mutation_digest: String::new(),
            active: None,
            failure: None,
            input_serial: 0,
            layout_epoch: 0,
            last_action: None,
            pending: None,
            last_ticket: 0,
            query: None,
            pages: 0,
            seen_rows: 0,
            last_sort: None,
            next_cursor: None,
            returned_cursors: BTreeSet::new(),
            spent_cursors: BTreeSet::new(),
            target: None,
            page_ticket: None,
            page_digest: String::new(),
        };
        need!(
            this.expected_summary()["categories"]
                .as_array()
                .is_some_and(|rows| rows
                    .iter()
                    .any(|r| r["category"] == "Measurement" && r["budgetMinor"].is_null())),
            "Finance initial budget must be absent"
        );
        Ok(this)
    }
    fn finish<T>(&mut self, result: Result<T, MeasurementError>) -> Result<T, MeasurementError> {
        if let Err(e) = &result {
            self.failure.get_or_insert(e.0);
        }
        result
    }
    fn healthy(&self) -> Result<(), MeasurementError> {
        need!(self.failure.is_none(), "Finance measurement failed");
        Ok(())
    }
    fn time(&self, now: u64) -> Result<(), MeasurementError> {
        self.healthy()?;
        if let Some(a) = &self.active {
            need!(
                now >= a.action.at_ms && now <= a.action.deadline_ms,
                "Finance action deadline expired"
            );
        }
        Ok(())
    }
    fn scope(&self, s: &FinanceScope) -> Result<(), MeasurementError> {
        need!(
            s.generation == self.binding.owner.generation
                && s.view == self.view
                && s.source_id == self.source.source_id
                && s.revision == self.revision
                && s.month == "2026-11"
                && s.currency == "USD"
                && s.protected_storage
                && !s.sample
                && !s.unknown,
            "Finance source scope changed or unavailable"
        );
        Ok(())
    }
    fn expected_summary(&self) -> Value {
        let mut value = self.source.summary.clone();
        if let Some(rows) = value["categories"].as_array_mut() {
            for row in rows {
                if row["category"] == "Measurement" {
                    row["budgetMinor"] = self.budget.map(Value::from).unwrap_or(Value::Null);
                }
            }
        }
        value
    }
    pub(crate) fn validate_snapshot(&self, v: &Value) -> Result<(), MeasurementError> {
        need!(
            v["revision"].as_u64() == Some(self.revision)
                && v["protectedStorage"] == true
                && v["sample"] == false
                && v["error"].is_null(),
            "Finance snapshot identity unavailable"
        );
        let budgets = self
            .budget
            .map(|n| json!({"USD:Measurement":n}))
            .unwrap_or_else(|| json!({}));
        need!(v["budgets"] == budgets, "Finance source budget differs");
        let mut actual = v["summary"].clone();
        let mut expected = self.expected_summary();
        if let Some(omitted) = actual.as_object_mut().and_then(|o| o.remove("omitted")) {
            need!(
                omitted
                    .as_object()
                    .is_some_and(|o| o.values().all(|n| n.as_u64() == Some(0))),
                "Finance summary omissions"
            );
        }
        if let Some(o) = expected.as_object_mut() {
            o.remove("omitted");
        }
        need!(actual == expected, "Finance source summary differs");
        Ok(())
    }
    pub(crate) fn wants_layout(&self) -> bool {
        self.active
            .as_ref()
            .is_some_and(|a| a.stage == Stage::Layout)
    }
    pub(crate) fn admits_row_layout(&self, index: usize, id: &str, merchant: &str) -> bool {
        match self.active.as_ref().map(|a| &a.action.operation) {
            Some(MeasurementOperation::FinanceScroll(_)) => self
                .target
                .as_ref()
                .is_some_and(|t| t.0 == index && t.1 == id && t.2 == merchant),
            Some(MeasurementOperation::FinanceQuery(_)) => true,
            _ => false,
        }
    }
    pub(crate) fn has_pending_action(&self) -> bool {
        self.active
            .as_ref()
            .is_some_and(|a| a.stage != Stage::Complete)
    }
    pub(crate) fn expected_input_text(&self) -> Option<&str> {
        self.active
            .as_ref()
            .and_then(|a| a.action.operation.input_text())
    }
    pub(crate) fn active_id(&self) -> Option<&str> {
        self.active.as_ref().map(|a| a.action.id.as_str())
    }
    pub(crate) fn failed(&self) -> bool {
        self.failure.is_some()
    }
    pub(crate) fn stage_name(&self) -> &'static str {
        if let Some(reason) = self.failure {
            return reason;
        }
        match self.active.as_ref().map(|active| active.stage) {
            None => "await-action",
            Some(Stage::Input) => "await-input",
            Some(Stage::Summary) => "await-summary",
            Some(Stage::Rows) => "await-rows",
            Some(Stage::Budget) => "await-budget",
            Some(Stage::Layout) => "await-layout",
            Some(Stage::Complete) => "complete",
        }
    }
    pub(crate) fn current_view(&self) -> ViewIdentity {
        self.view.clone()
    }
    pub(crate) fn input_ready_layout(&mut self,view:&ViewIdentity,epoch:u64) {
        if self.failure.is_none() && &self.view==view && self.active.as_ref().is_none_or(|a|a.stage==Stage::Complete) {
            self.layout_epoch=self.layout_epoch.max(epoch);
        }
    }
    pub(crate) fn receipt_binding(&self) -> &ReceiptBinding { &self.binding }
    pub(crate) fn source_id(&self) -> &str {
        &self.source.source_id
    }
    pub(crate) fn rebind_view(&mut self, view: ViewIdentity) -> Result<(), MeasurementError> {
        let result = (|| {
            self.healthy()?;
            need!(
                !self.has_pending_action()
                    && view.id == self.view.id
                    && view.epoch > self.view.epoch,
                "Finance view changed during action"
            );
            self.view = view;
            Ok(())
        })();
        self.finish(result)
    }
    pub(crate) fn begin(
        &mut self,
        action: &MeasurementAction,
        scope: FinanceScope,
        now: u64,
    ) -> Result<FinanceEffect, MeasurementError> {
        let result = self.begin_inner(action, scope, now);
        self.finish(result)
    }
    fn begin_inner(
        &mut self,
        action: &MeasurementAction,
        scope: FinanceScope,
        now: u64,
    ) -> Result<FinanceEffect, MeasurementError> {
        self.healthy()?;
        self.scope(&scope)?;
        need!(
            !self.has_pending_action() && self.pending.is_none(),
            "Finance action already pending"
        );
        let c = action.cycle;
        need!((1..=11).contains(&c) && c % 2 == 1, "Finance cycle invalid");
        let offset = match &action.operation {
            MeasurementOperation::FinanceQuery(text) => {
                need!(
                    text == &format!("Synthetic transaction {c}"),
                    "Finance query value differs"
                );
                0
            }
            MeasurementOperation::FinanceScroll(index) => {
                need!(
                    *index == u16::from(c) * 1000,
                    "Finance logical target differs"
                );
                1
            }
            MeasurementOperation::FinanceBudget(amount) => {
                need!(
                    *amount == (if c % 4 == 1 { 250000 } else { 260000 }),
                    "Finance budget value differs"
                );
                2
            }
            MeasurementOperation::FinanceSummary => 3,
            _ => return Err(MeasurementError("Finance action owner invalid")),
        };
        let index = ((u16::from(c) - 1) / 2) * 7 + 3 + offset;
        let at = u64::from(c) * 10000 + [0, 3000, 6000, 8000][usize::from(offset)];
        need!(
            action.index == index
                && action.id == format!("work-finance-active120-{}", index + 1)
                && action.at_ms == at
                && action.deadline_ms == (u64::from(c) + 1) * 10000
                && now >= at
                && now <= action.deadline_ms,
            "Finance canonical action differs or expired"
        );
        need!(
            self.last_action.is_none_or(|old| index > old),
            "Finance action replay"
        );
        self.last_action = Some(index);
        self.active = Some(Active {
            action: action.clone(),
            baseline: self.revision,
            stage: Stage::Layout,
            input: None,
            layout_baseline: self.layout_epoch,
            source_ticket: None,
        });
        match &action.operation {
            MeasurementOperation::FinanceQuery(_) => {
                self.input_serial = self
                    .input_serial
                    .checked_add(1)
                    .ok_or(MeasurementError("Finance input serial exhausted"))?;
                let r = InputRequest {
                    action_id: action.id.clone(),
                    view: self.view.clone(),
                    source_id: self.source.source_id.clone(),
                    baseline_revision: self.revision,
                    input_serial: self.input_serial,
                    layout_epoch: self.layout_epoch,
                };
                let a = self.active.as_mut().unwrap();
                a.stage = Stage::Input;
                a.input = Some(r.clone());
                Ok(FinanceEffect::Input(r))
            }
            MeasurementOperation::FinanceScroll(_) => {
                need!(
                    self.query.as_ref().is_some_and(|q| q.cycle == c)
                        && scope.query == format!("Synthetic transaction {c}")
                        && self.page_ticket.is_some(),
                    "Finance scroll lacks current query page"
                );
                self.scroll_effect()
            }
            MeasurementOperation::FinanceBudget(amount) => {
                self.active.as_mut().unwrap().stage = Stage::Budget;
                self.next_cursor = None;
                Ok(FinanceEffect::Budget {
                    revision: self.revision,
                    amount_minor: *amount,
                })
            }
            MeasurementOperation::FinanceSummary => {
                self.active.as_mut().unwrap().source_ticket = Some(scope.summary_ticket);
                Ok(FinanceEffect::Overview)
            }
            _ => unreachable!(),
        }
    }
    pub(crate) fn input(
        &mut self,
        input: InputReceipt,
        scope: FinanceScope,
        now: u64,
    ) -> Result<FinanceEffect, MeasurementError> {
        let result = (|| {
            self.time(now)?;
            self.scope(&scope)?;
            let a = self
                .active
                .clone()
                .ok_or(MeasurementError("Finance input unarmed"))?;
            let r = a.input.ok_or(MeasurementError("Finance input unarmed"))?;
            need!(a.stage == Stage::Input, "Finance input replay");
            let text = a
                .action
                .operation
                .input_text()
                .ok_or(MeasurementError("Finance input action invalid"))?;
            need!(
                input.observation.binding == self.binding
                    && !input.observation.unknown
                    && input.action_id == r.action_id
                    && input.view == r.view
                    && input.source_id == r.source_id
                    && input.revision == r.baseline_revision
                    && input.input_serial == r.input_serial
                    && input.content_sha256 == hash(text)
                    && input.layout_epoch > r.layout_epoch
                    && input.handler_observed
                    && input.visible
                    && input.focused
                    && input.editable,
                "Finance input binding/focus differs"
            );
            self.layout_epoch = input.layout_epoch;
            let q = self
                .source
                .targets
                .iter()
                .find(|q| q.cycle == a.action.cycle)
                .unwrap()
                .clone();
            self.query = Some(q.clone());
            self.pages = 0;
            self.seen_rows = 0;
            self.last_sort = None;
            self.next_cursor = None;
            self.returned_cursors.clear();
            self.spent_cursors.clear();
            self.target = None;
            self.page_ticket = None;
            let a = self.active.as_mut().unwrap();
            a.stage = Stage::Summary;
            a.layout_baseline = self.layout_epoch;
            Ok(FinanceEffect::Scope { query: q.query })
        })();
        self.finish(result)
    }
    pub(crate) fn issued(
        &mut self,
        ticket: FinanceTicket,
        kind: FinanceRequestKind,
    ) -> Result<(), MeasurementError> {
        let result = (|| {
            self.healthy()?;
            need!(
                self.pending.is_none()
                    && ticket.generation == self.binding.owner.generation
                    && ticket.id > self.last_ticket,
                "Finance request identity or single-flight differs"
            );
            let a = self
                .active
                .as_ref()
                .ok_or(MeasurementError("Finance request unarmed"))?;
            need!(
                matches!(
                    (a.stage, kind),
                    (Stage::Summary, FinanceRequestKind::Summary)
                        | (Stage::Rows, FinanceRequestKind::Rows)
                        | (Stage::Budget, FinanceRequestKind::Budget)
                ),
                "Finance request purpose differs"
            );
            self.last_ticket = ticket.id;
            self.pending = Some((ticket, kind));
            Ok(())
        })();
        self.finish(result)
    }
    fn take(
        &mut self,
        ticket: &FinanceTicket,
        kind: FinanceRequestKind,
    ) -> Result<(), MeasurementError> {
        need!(
            self.pending
                .as_ref()
                .is_some_and(|(t, k)| t == ticket && *k == kind),
            "Finance reply ticket differs"
        );
        self.pending = None;
        Ok(())
    }
    pub(crate) fn summary(
        &mut self,
        ticket: FinanceTicket,
        value: &Value,
        scope: FinanceScope,
        now: u64,
    ) -> Result<FinanceEffect, MeasurementError> {
        let result = (|| {
            self.time(now)?;
            self.scope(&scope)?;
            self.take(&ticket, FinanceRequestKind::Summary)?;
            self.validate_snapshot(value)?;
            let a = self.active.as_mut().unwrap();
            a.source_ticket = Some(ticket);
            if matches!(a.action.operation, MeasurementOperation::FinanceQuery(_)) {
                a.stage = Stage::Rows;
                Ok(FinanceEffect::AwaitRows)
            } else {
                a.stage = Stage::Layout;
                Ok(FinanceEffect::Pending)
            }
        })();
        self.finish(result)
    }
    pub(crate) fn rows(
        &mut self,
        ticket: FinanceTicket,
        value: &Value,
        scope: FinanceScope,
        now: u64,
    ) -> Result<FinanceEffect, MeasurementError> {
        let result = self.rows_inner(ticket, value, scope, now);
        self.finish(result)
    }
    fn rows_inner(
        &mut self,
        ticket: FinanceTicket,
        value: &Value,
        scope: FinanceScope,
        now: u64,
    ) -> Result<FinanceEffect, MeasurementError> {
        self.time(now)?;
        self.scope(&scope)?;
        self.take(&ticket, FinanceRequestKind::Rows)?;
        let q = self
            .query
            .clone()
            .ok_or(MeasurementError("Finance rows unbound"))?;
        need!(
            scope.query == q.query
                && value["revision"].as_u64() == Some(self.revision)
                && value["total"].as_u64() == Some(q.total as u64),
            "Finance page scope/revision/total differs"
        );
        let encoded =
            serde_json::to_vec(value).map_err(|_| MeasurementError("Finance page encoding"))?;
        need!(encoded.len() <= 128 * 1024, "Finance page byte bound");
        let rows = value["rows"]
            .as_array()
            .ok_or(MeasurementError("Finance page rows missing"))?;
        need!(
            !rows.is_empty() && rows.len() <= 100,
            "Finance page row bound"
        );
        self.pages += 1;
        self.seen_rows += rows.len();
        need!(
            self.pages <= (if q.cycle == 1 { 110 } else { 10 })
                && self.pages <= 250
                && self.seen_rows <= q.total,
            "Finance page ceiling"
        );
        self.target = None;
        for (i, row) in rows.iter().enumerate() {
            let id = row["id"]
                .as_str()
                .ok_or(MeasurementError("Finance row identity missing"))?;
            let date = row["date"]
                .as_str()
                .ok_or(MeasurementError("Finance row date missing"))?;
            let merchant = row["merchant"]
                .as_str()
                .ok_or(MeasurementError("Finance row merchant missing"))?;
            need!(
                bounded(id)
                    && date == "2026-11-06"
                    && merchant.len() <= 500
                    && row["currency"] == "USD"
                    && format!("{} {}", merchant, row["category"].as_str().unwrap_or(""))
                        .to_lowercase()
                        .contains(&q.query.to_lowercase()),
                "Finance returned row scope differs"
            );
            if let Some((prior_date, prior_id)) = &self.last_sort {
                need!(
                    date < prior_date.as_str()
                        || date == prior_date.as_str() && id > prior_id.as_str(),
                    "Finance source row ordering/repetition differs"
                );
            }
            self.last_sort = Some((date.to_owned(), id.to_owned()));
            if id == q.target_id {
                need!(merchant == q.merchant, "Finance target merchant differs");
                self.target = Some((i, id.to_owned(), merchant.to_owned()));
            }
        }
        let cursor = match &value["nextCursor"] {
            Value::Null => None,
            Value::String(s) => {
                need!(bounded(s), "Finance cursor bound");
                let digest = hash(s);
                need!(
                    self.returned_cursors.len() < 110 && self.returned_cursors.insert(digest),
                    "Finance repeated cursor"
                );
                Some(s.clone())
            }
            _ => return Err(MeasurementError("Finance cursor invalid")),
        };
        self.next_cursor = cursor;
        self.page_ticket = Some(ticket.clone());
        self.page_digest = hash([self.page_digest.as_bytes(), encoded.as_slice()].concat());
        self.active.as_mut().unwrap().source_ticket = Some(ticket);
        if matches!(
            self.active.as_ref().unwrap().action.operation,
            MeasurementOperation::FinanceQuery(_)
        ) {
            self.active.as_mut().unwrap().stage = Stage::Layout;
            Ok(FinanceEffect::Pending)
        } else {
            self.scroll_effect()
        }
    }
    fn scroll_effect(&mut self) -> Result<FinanceEffect, MeasurementError> {
        if let Some((i, _, _)) = &self.target {
            let a = self.active.as_mut().unwrap();
            a.stage = Stage::Layout;
            a.source_ticket = self.page_ticket.clone();
            return Ok(FinanceEffect::Scroll { local_index: *i });
        }
        let q = self
            .query
            .as_ref()
            .ok_or(MeasurementError("Finance query missing"))?;
        need!(
            self.pages < (if q.cycle == 1 { 110 } else { 10 }),
            "Finance target absent at page ceiling"
        );
        let cursor = self.next_cursor.clone().ok_or(MeasurementError(
            "Finance target absent at cursor exhaustion",
        ))?;
        need!(
            self.spent_cursors.insert(hash(&cursor)),
            "Finance cursor already spent"
        );
        self.active.as_mut().unwrap().stage = Stage::Rows;
        Ok(FinanceEffect::NextPage {
            cursor,
            revision: self.revision,
        })
    }
    pub(crate) fn mutation(
        &mut self,
        ticket: FinanceTicket,
        value: &Value,
        scope: FinanceScope,
        now: u64,
    ) -> Result<FinanceEffect, MeasurementError> {
        let result = (|| {
            self.time(now)?;
            self.scope(&scope)?;
            self.take(&ticket, FinanceRequestKind::Budget)?;
            let a = self.active.as_ref().unwrap();
            let MeasurementOperation::FinanceBudget(amount) = a.action.operation else {
                return Err(MeasurementError("Finance mutation action differs"));
            };
            let revision = value["revision"]
                .as_u64()
                .ok_or(MeasurementError("Finance mutation revision missing"))?;
            need!(
                revision > self.revision
                    && value["protectedStorage"] == true
                    && value["error"].is_null()
                    && value["budgets"] == json!({"USD:Measurement":amount}),
                "Finance actual budget result differs"
            );
            self.mutation_digest=hash(serde_json::to_vec(&json!({"ticket":ticket.id,"generation":ticket.generation,"baseline":self.revision,"result":value})).map_err(|_|MeasurementError("Finance mutation encoding"))?);
            self.revision = revision;
            self.budget = Some(amount);
            self.query = None;
            self.next_cursor = None;
            self.target = None;
            self.page_ticket = None;
            self.active.as_mut().unwrap().stage = Stage::Summary;
            Ok(FinanceEffect::AwaitSummary)
        })();
        self.finish(result)
    }
    pub(crate) fn layout(
        &mut self,
        value: FinanceLayout,
        now: u64,
    ) -> Result<FinanceEffect, MeasurementError> {
        let result = (|| {
            self.time(now)?;
            let a = self
                .active
                .clone()
                .ok_or(MeasurementError("Finance layout unarmed"))?;
            need!(
                value.action_id == a.action.id
                    && value.view == self.view
                    && value.source_id == self.source.source_id
                    && value.revision == self.revision,
                "Finance layout identity differs"
            );
            need!(
                value.visible
                    && !value.clipped
                    && value.focused
                    && value.bounds.iter().all(|v| v.is_finite())
                    && value.bounds[2] > 0.
                    && value.bounds[3] > 0.,
                "Finance layout hidden/clipped/unfocused"
            );
            if a.stage != Stage::Layout
                || value.epoch <= a.layout_baseline
                || value.epoch <= self.layout_epoch
            {
                return Ok(FinanceEffect::Pending);
            }
            need!(
                a.source_ticket.as_ref() == Some(&value.source_ticket),
                "Finance layout source ticket differs"
            );
            let pane = match a.action.operation {
                MeasurementOperation::FinanceBudget(_) => FinancePane::Budgets,
                MeasurementOperation::FinanceSummary => FinancePane::Overview,
                _ => FinancePane::Transactions,
            };
            need!(value.pane == pane, "Finance layout pane differs");
            if pane == FinancePane::Transactions {
                need!(
                    self.query.as_ref().is_some_and(|q| q.query == value.query),
                    "Finance layout query differs"
                );
            }
            if matches!(a.action.operation, MeasurementOperation::FinanceScroll(_)) {
                let target = self
                    .target
                    .as_ref()
                    .ok_or(MeasurementError("Finance layout target missing"))?;
                need!(
                    value.local_index == Some(target.0)
                        && value.target_id.as_ref() == Some(&target.1)
                        && value.merchant.as_ref() == Some(&target.2),
                    "Finance layout target differs"
                );
            }
            self.layout_epoch = value.epoch;
            self.active.as_mut().unwrap().stage = Stage::Complete;
            let evidence_sha256=hash(serde_json::to_vec(&json!({"action":a.action.id,"source":self.source.source_id,"revision":self.revision,"baseline":a.baseline,"layout":value.epoch,"ticket":value.source_ticket.id,"pageDigest":self.page_digest,"bounds":value.bounds,"target":value.target_id,"merchant":value.merchant,"budget":self.budget,"mutationDigest":self.mutation_digest})).map_err(|_|MeasurementError("Finance evidence encoding"))?);
            Ok(FinanceEffect::Complete(FinanceEvidence {
                action_id: a.action.id,
                operation: a.action.operation,
                owner: MeasurementOwner::Finance,
                view: self.view.clone(),
                source_id: self.source.source_id.clone(),
                baseline_revision: a.baseline,
                revision: self.revision,
                layout_epoch: value.epoch,
                evidence_sha256,
            }))
        })();
        self.finish(result)
    }
    // A later paint may support activity only for this already completed source
    // action. It cannot complete another action or advance the source revision.
    pub(crate) fn admits_activity_layout(&self, value: &FinanceLayout) -> bool {
        let Some(a) = &self.active else { return false; };
        let pane = match a.action.operation {
            MeasurementOperation::FinanceBudget(_) => FinancePane::Budgets,
            MeasurementOperation::FinanceSummary => FinancePane::Overview,
            _ => FinancePane::Transactions,
        };
        !self.failed() && a.stage == Stage::Complete
            && value.action_id == a.action.id && value.view == self.view
            && value.source_id == self.source.source_id && value.revision == self.revision
            && value.epoch > self.layout_epoch && value.pane == pane
            && a.source_ticket.as_ref() == Some(&value.source_ticket)
            && value.visible && !value.clipped && value.focused
            && value.bounds.iter().all(|v| v.is_finite()) && value.bounds[2] > 0. && value.bounds[3] > 0.
            && (pane != FinancePane::Transactions || self.query.as_ref().is_some_and(|q|q.query == value.query))
            && (!matches!(a.action.operation, MeasurementOperation::FinanceScroll(_))
                || self.target.as_ref().is_some_and(|t|value.local_index==Some(t.0)
                    && value.target_id.as_ref()==Some(&t.1) && value.merchant.as_ref()==Some(&t.2)))
    }
    pub(crate) fn tick(&mut self, now: u64) -> Result<FinanceEffect, MeasurementError> {
        let result = self.time(now).map(|_| FinanceEffect::Pending);
        self.finish(result)
    }
    pub(crate) fn fail(&mut self, reason: &'static str) {
        self.failure.get_or_insert(reason);
    }
    pub(crate) fn retained_rows(&self) -> usize {
        0
    }
}
