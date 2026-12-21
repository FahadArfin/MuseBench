//! Native Finance surface. No store, provider client, or parallel host owner lives here.
#[path = "measurement_finance_consumer.rs"]
pub(crate) mod measurement_consumer;
use crate::continuation_measurement_contract::MeasurementAction;
use crate::continuation_measurement_finance::*;
use crate::continuation_measurement_ledger::{
    InputReceipt, InputRequest, ReceiptBinding, ViewIdentity,
};
use crate::finance_service::{
    FinanceEvent, FinanceServiceError, FinanceServiceHandle, FinanceTicket, FinanceUiIntent,
};
use crate::{
    continuation_shell::{NativeSurface, SurfaceClose},
    host_service::HostHandle,
};
use gpui_kit::{
    component::{
        button::Button,
        input::{Input, InputEvent, InputState},
        Disableable,
    },
    prelude::FluentBuilder,
    *,
};
use musebench_core::finance_protocol::*;
use musebench_platform::background::{CloseGate, OwnerReceipt};
use serde_json::{json, Value};
use std::{collections::BTreeMap, rc::Rc, time::Duration};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FinanceTab {
    Overview,
    Transactions,
    Budgets,
    Accounts,
    Import,
    Questions,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum PreparedRead {
    Summary,
    FirstPage,
}
enum Purpose {
    Summary,
    Rows,
    Mutation,
    Cleanup,
    Preview,
    Answer,
    Consent(QuestionRequest),
}
struct Pending {
    epoch: u64,
    local_epoch: u64,
    purpose: Purpose,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum CleanupState {
    Idle,
    Pending,
    Unconfirmed,
    Unknown,
}
struct Inputs {
    month: Entity<InputState>,
    currency: Entity<InputState>,
    query: Entity<InputState>,
    account: Entity<InputState>,
    category: Entity<InputState>,
    budget: Entity<InputState>,
    question: Entity<InputState>,
    import_name: Entity<InputState>,
    columns: Vec<Entity<InputState>>,
}
struct NativeClose {
    request_id: String,
    delivered: bool,
}

/// Mounts the existing panel on the sole host; no route callback means disabled Back.
#[allow(
    dead_code,
    reason = "Compatibility constructor retained; current registered route uses native_surface_with_hooks"
)]
pub fn native_surface(
    host: &HostHandle,
    generation: &str,
    window: &mut Window,
    cx: &mut App,
) -> Result<NativeSurface, &'static str> {
    build_native_surface(host, generation, window, cx, None, None)
}
#[allow(
    dead_code,
    reason = "Compatibility constructor retained; current registered route uses native_surface_with_hooks"
)]
pub fn native_surface_with_back(
    host: &HostHandle,
    generation: &str,
    window: &mut Window,
    cx: &mut App,
    back: impl Fn() + 'static,
) -> Result<NativeSurface, &'static str> {
    build_native_surface(host, generation, window, cx, Some(Rc::new(back)), None)
}
/// Adds observation of the actual owner without changing source or close behavior.
pub fn native_surface_with_hooks(
    host: &HostHandle,
    generation: &str,
    lifecycle: &crate::continuation_shell::LifecycleBindings,
    window: &mut Window,
    cx: &mut App,
    back: impl Fn() + 'static,
) -> Result<NativeSurface, &'static str> {
    build_native_surface(
        host,
        generation,
        window,
        cx,
        Some(Rc::new(back)),
        Some(lifecycle),
    )
}
fn build_native_surface(
    host: &HostHandle,
    generation: &str,
    window: &mut Window,
    cx: &mut App,
    back: Option<Rc<dyn Fn()>>,
    lifecycle: Option<&crate::continuation_shell::LifecycleBindings>,
) -> Result<NativeSurface, &'static str> {
    let service = host
        .new_finance_channel()
        .map_err(|_| "finance-unavailable")?;
    if service.generation() != generation {
        service.close();
        return Err("wrong-window-generation");
    }
    let generation = generation.to_owned();
    let files = crate::finance_files::FinanceFiles::new(
        host,
        service.namespace().ok_or("finance-namespace-busy")?,
        window,
    )?;
    let panel = cx.new(|_| {
        let mut panel = FinancePanel::new(service, "2026-11", || {});
        panel.back = back;
        panel.files = Some(files);
        panel
    });
    let fixture = panel.downgrade();
    crate::continuation_workloads::surfaces::register(
        "finance",
        Rc::new(move |action, window, cx| {
            fixture
                .update(cx, |panel, cx| {
                    panel.continuation_action(action, window, cx)
                })
                .map_err(|_| "native Finance closed".to_owned())?
        }),
    );
    if let Some(lifecycle) = lifecycle {
        let observed = panel.downgrade();
        let visibility = panel.downgrade();
        lifecycle.borrow_mut().insert("finance".into(), crate::continuation_shell::SurfaceHooks {
            visibility: Some(Rc::new(move |visible, _, cx| visibility.update(cx, |panel, cx| { if visible { panel.measurement_visible = true; if let Some(files) = &mut panel.files { files.set_visible(true); } panel.refresh(); } else { panel.deactivate(); } cx.notify(); Ok(()) }).unwrap_or(Err("finance-owner-unavailable")))),
            snapshot: Some(Rc::new(move |cx| observed.read_with(cx, |panel, _| {
                json!({"ownerId":"finance","epoch":panel.epoch,"revision":panel.revision,"month":panel.month,"currency":panel.currency,"pending":panel.pending.len(),"status":panel.visible_status(),"closing":panel.closing.is_some(),"unknown":matches!(panel.cleanup, CleanupState::Unknown | CleanupState::Unconfirmed)})
            }).unwrap_or_else(|_| json!({"ownerId":"finance","unknown":true})))),
            ..Default::default()
        });
    }
    let close_panel = panel.clone();
    Ok(NativeSurface {
        view: panel.into(),
        owner_id: "finance".into(),
        close: Rc::new(move |operation, _, cx| {
            close_panel.update(cx, |panel, cx| {
                let receipt = panel.close_native(&generation, operation);
                cx.notify();
                receipt
            })
        }),
    })
}
pub struct FinancePanel {
    service: FinanceServiceHandle,
    files: Option<crate::finance_files::FinanceFiles>,
    back: Option<Rc<dyn Fn()>>,
    closing: Option<NativeClose>,
    pending: BTreeMap<u64, Pending>,
    cleanup: CleanupState,
    epoch: u64,
    preview_epoch: u64,
    question_epoch: u64,
    rows_epoch: u64,
    scope_dirty: bool,
    pub tab: FinanceTab,
    pub month: String,
    pub currency: String,
    pub revision: Option<u64>,
    pub rows: Vec<Value>,
    pub total: usize,
    pub next_cursor: Option<String>,
    pub query: String,
    pub account_id: Option<String>,
    pub sample: bool,
    pub status: String,
    pub answer: String,
    snapshot: Value,
    preview: Option<Value>,
    confirmation: Option<QuestionRequest>,
    inputs: Option<Inputs>,
    positive_income: bool,
    subscriptions: Vec<Subscription>,
    continuation_rows: Vec<Value>,
    continuation_last_page: Option<String>,
    continuation_revision: Option<u64>,
    continuation_budget: bool,
    measurement: Option<FinanceMeasurement>,
    measurement_effect: Option<FinanceEffect>,
    measurement_now: u64,
    measurement_internal: bool,
    measurement_visible: bool,
    measurement_summary_ticket: Option<FinanceTicket>,
    measurement_page_ticket: Option<FinanceTicket>,
    measurement_scroll: UniformListScrollHandle,
    measurement_layout_epoch: u64,
    measurement_row_diagnostic_action: Option<String>,
    measurement_input_bounds: Option<[f32; 4]>,
    measurement_input_layout_epoch: u64,
    measurement_first_page_requested: bool,
    measurement_busy_read: Option<(PreparedRead, u64, std::time::Instant)>,
    measurement_read_retries: u8,
    measurement_activity_paint: Option<FinanceLayout>,
    measurement_input_request: Option<InputRequest>,
    measurement_input_fact: Option<FinanceNativeInput>,
    measurement_input_captured: bool,
    measurement_own_invalidation: Option<FinanceOwnInvalidation>,
}
impl FinancePanel {
    pub fn new(
        service: FinanceServiceHandle,
        month: impl Into<String>,
        back: impl Fn() + 'static,
    ) -> Self {
        Self {
            service,
            files: None,
            back: Some(Rc::new(back)),
            closing: None,
            pending: BTreeMap::new(),
            cleanup: CleanupState::Idle,
            epoch: 0,
            preview_epoch: 0,
            question_epoch: 0,
            rows_epoch: 0,
            scope_dirty: false,
            tab: FinanceTab::Overview,
            month: month.into(),
            currency: "USD".into(),
            revision: None,
            rows: vec![],
            total: 0,
            next_cursor: None,
            query: String::new(),
            account_id: None,
            sample: false,
            status: String::new(),
            answer: String::new(),
            snapshot: Value::Null,
            preview: None,
            confirmation: None,
            inputs: None,
            positive_income: false,
            subscriptions: vec![],
            continuation_rows: vec![],
            continuation_last_page: None,
            continuation_revision: None,
            continuation_budget: false,
            measurement: None,
            measurement_effect: None,
            measurement_now: 0,
            measurement_internal: false,
            measurement_visible: true,
            measurement_summary_ticket: None,
            measurement_page_ticket: None,
            measurement_scroll: UniformListScrollHandle::new(),
            measurement_layout_epoch: 0,
            measurement_row_diagnostic_action: None,
            measurement_input_bounds: None,
            measurement_input_layout_epoch: 0,
            measurement_first_page_requested: false,
            measurement_busy_read: None,
            measurement_read_retries: 0,
            measurement_activity_paint: None,
            measurement_input_request: None,
            measurement_input_fact: None,
            measurement_input_captured: false,
            measurement_own_invalidation: None,
        }
    }
    fn submit(&mut self, request: FinanceRequest, purpose: Purpose) {
        if self.closing.is_some() {
            return;
        }
        let cleanup = matches!(&purpose, Purpose::Cleanup);
        let read = match (&purpose, &request) {
            (Purpose::Summary, FinanceRequest::Summary(_)) => Some(PreparedRead::Summary),
            (Purpose::Rows, FinanceRequest::Transactions(page)) if page.cursor.is_none() => Some(PreparedRead::FirstPage),
            _ => None,
        };
        if read.is_some() {
            self.measurement_busy_read = None;
        }
        match self.service.try_request(request) {
            Ok(t) => {
                let local_epoch = self.local_epoch(&purpose);
                self.measurement_issued(t.clone(), &purpose);
                self.pending.insert(
                    t.id,
                    Pending {
                        epoch: self.epoch,
                        local_epoch,
                        purpose,
                    },
                );
                if cleanup {
                    self.cleanup = CleanupState::Pending;
                }
            }
            Err(e) => {
                if e == FinanceServiceError::Busy && self.measurement.is_none() {
                    self.measurement_busy_read = read.map(|read| (read, self.epoch, std::time::Instant::now()));
                }
                if cleanup {
                    self.cleanup_failed(&e);
                } else {
                    self.status = e.to_string();
                }
            }
        }
    }
    fn native(&mut self, intent: FinanceUiIntent, purpose: Purpose) {
        if self.closing.is_some() {
            return;
        }
        match self.service.try_native(intent) {
            Ok(t) => {
                let local_epoch = self.local_epoch(&purpose);
                self.measurement_issued(t.clone(), &purpose);
                self.pending.insert(
                    t.id,
                    Pending {
                        epoch: self.epoch,
                        local_epoch,
                        purpose,
                    },
                );
            }
            Err(e) => self.status = e.to_string(),
        }
    }
    pub fn refresh(&mut self) {
        self.measurement_external_change("Finance scope refreshed during action");
        if !self.measurement_internal {
            self.measurement_own_invalidation = None;
        }
        if self.closing.is_some() {
            return;
        }
        self.epoch += 1;
        self.measurement_busy_read = None;
        self.measurement_read_retries = 0;
        self.measurement_first_page_requested = false;
        self.measurement_page_ticket = None;
        self.measurement_summary_ticket = None;
        self.snapshot = Value::Null;
        self.revision = None;
        self.total = 0;
        self.confirmation = None;
        self.preview = None;
        self.rows.clear();
        self.next_cursor = None;
        self.answer.clear();
        self.status = "Loading Finance…".into();
        self.request_summary();
    }
    fn request_summary(&mut self) {
        self.submit(
            FinanceRequest::Summary(SummaryRequest {
                month: self.month.clone(),
                currency: self.currency.clone(),
                sample: Some(self.sample),
            }),
            Purpose::Summary,
        );
    }
    pub fn set_scope(
        &mut self,
        month: String,
        currency: String,
        query: String,
        account: Option<String>,
    ) {
        if self.closing.is_some() {
            return;
        }
        self.scope_dirty = false;
        self.month = month;
        self.currency = currency;
        self.query = query;
        self.account_id = account;
        self.refresh();
    }
    pub fn deactivate(&mut self) {
        self.measurement_hide();
        if let Some(files) = &mut self.files {
            files.set_visible(false);
        }
        self.epoch += 1;
        // Hiding is not owner destruction. Preserve admitted work and warnings.
        self.snapshot = Value::Null;
        self.revision = None;
        self.rows.clear();
        self.total = 0;
        self.next_cursor = None;
        self.confirmation = None;
        self.preview = None;
    }
    /// Only the parent window's close owner calls this. A receipt is emitted
    /// once, for the first exact generation/request pair, after real settlement.
    pub(crate) fn close_native(
        &mut self,
        generation: &str,
        operation: SurfaceClose,
    ) -> Option<OwnerReceipt> {
        if generation != self.service.generation() {
            return None;
        }
        let (request_id, begin) = match operation {
            SurfaceClose::Begin { request_id } => (request_id, true),
            SurfaceClose::Poll { request_id } => (request_id, false),
        };
        if self.closing.is_none() {
            if !begin {
                return None;
            }
            let mut gate = CloseGate::new(generation, ["finance"]);
            if !gate.begin(generation, &request_id) {
                return None;
            }
            self.measurement_external_change("Finance owner closing during action");
            self.measurement_visible = false;
            self.measurement_clear_held_cache();
            self.measurement_own_invalidation = None;
            self.closing = Some(NativeClose {
                request_id: request_id.clone(),
                delivered: false,
            });
            self.confirmation = None;
            self.preview = None;
            if let Some(files) = &mut self.files {
                files.begin_close();
            }
            self.status =
                "Closing Finance: waiting for actual operations and native owner revocation."
                    .into();
        }
        let close = self.closing.as_mut()?;
        if close.request_id != request_id || close.delivered {
            return None;
        }
        if !self.service.try_begin_close() {
            return None;
        }
        let status = self.service.close_status()?;
        if !status.settled() {
            return None;
        }
        let files_confirmed = match self.files.as_mut().map(|files| files.closed()) {
            Some(Ok(false)) => return None,
            Some(Err(())) => false,
            _ => true,
        };
        close.delivered = true;
        if files_confirmed
            && status.persistence_drained()
            && !matches!(
                self.cleanup,
                CleanupState::Unknown | CleanupState::Unconfirmed
            )
        {
            self.pending.clear();
            self.cleanup = CleanupState::Idle;
            Some(OwnerReceipt::confirmed("finance"))
        } else {
            Some(OwnerReceipt::unknown("finance"))
        }
    }
    pub fn load_rows(&mut self, next: bool) {
        if !self.has_current_scope() {
            return;
        }
        self.rows_epoch += 1;
        if let Some(revision) = self.revision {
            self.submit(
                FinanceRequest::Transactions(TransactionsRequest {
                    revision,
                    month: self.month.clone(),
                    currency: self.currency.clone(),
                    account_id: self.account_id.clone(),
                    query: Some(self.query.clone()),
                    cursor: if next { self.next_cursor.clone() } else { None },
                    page_size: Some(100),
                    sample: Some(self.sample),
                }),
                Purpose::Rows,
            );
        }
    }
    fn continuation_action(
        &mut self,
        action: crate::continuation_workloads::surfaces::Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<crate::continuation_workloads::surfaces::Observation, String> {
        use crate::continuation_workloads::surfaces::{Action, InputView, Observation};
        if self.closing.is_some()
            || matches!(
                self.cleanup,
                CleanupState::Unknown | CleanupState::Unconfirmed
            )
        {
            return Err("native Finance owner unavailable/unknown".into());
        }
        if !self.pending.is_empty() || !self.has_current_scope() {
            return Ok(Observation::Pending);
        }
        if self.sample || self.snapshot["protectedStorage"] != true {
            return Err("actual protected Finance source missing".into());
        }
        match action {
            Action::FinanceOpen => {
                if self.continuation_revision.is_none() {
                    self.continuation_revision = self.revision;
                    self.tab = FinanceTab::Transactions;
                    self.load_rows(false);
                    cx.notify();
                    return Ok(Observation::Pending);
                }
                if self.total != 10000 {
                    return Err("actual Finance source does not contain 10000 rows".into());
                }
                let first = self
                    .rows
                    .first()
                    .and_then(|r| r["id"].as_str())
                    .ok_or("native Finance page empty")?
                    .to_owned();
                if self.continuation_last_page.as_ref() != Some(&first) {
                    self.continuation_last_page = Some(first);
                    for row in &self.rows {
                        let mut value = serde_json::Map::new();
                        for key in [
                            "id",
                            "date",
                            "merchant",
                            "amountMinor",
                            "currency",
                            "category",
                            "flow",
                            "pending",
                        ] {
                            if let Some(v) = row.get(key) {
                                value.insert(key.into(), v.clone());
                            }
                        }
                        self.continuation_rows.push(Value::Object(value));
                    }
                    if self.continuation_rows.len() > 10000 {
                        return Err("native Finance paging exceeded fixed rows".into());
                    }
                }
                if self.next_cursor.is_some() {
                    self.load_rows(true);
                    return Ok(Observation::Pending);
                }
                if self.continuation_rows.len() != 10000 {
                    return Err("native Finance complete source paging missing".into());
                }
                Ok(Observation::Complete)
            }
            Action::FinanceQuery => {
                let Some(input) = self.inputs.as_ref().map(|i| i.query.clone()) else {
                    return Ok(Observation::Pending);
                };
                let text = input.read(cx).value().to_string();
                if text == "Synthetic transaction 99" && self.query != text {
                    self.set_scope(self.month.clone(), self.currency.clone(), text, None);
                    return Ok(Observation::Pending);
                }
                input.update(cx, |input, cx| input.focus(window, cx));
                Ok(Observation::Input(InputView {
                    view_id: "native-finance-query".into(),
                    epoch: 1,
                    text,
                    focused: window.is_window_active()
                        && input.read(cx).focus_handle(cx).is_focused(window),
                    visible: window.is_visible(),
                    editable: true,
                }))
            }
            Action::FinanceBudget => {
                if !self.continuation_budget {
                    self.continuation_budget = true;
                    self.command(FinanceCommand::Budget {
                        currency: "USD".into(),
                        category: "Uncategorized".into(),
                        amount_minor: 250000,
                    });
                    return Ok(Observation::Pending);
                }
                if self.snapshot["budgets"]["USD:Uncategorized"] != 250000 {
                    return Err("native actual budget receipt differs".into());
                }
                Ok(Observation::Complete)
            }
            Action::FinanceSummary => {
                self.tab = FinanceTab::Overview;
                cx.notify();
                Ok(Observation::Complete)
            }
            Action::Observe => {
                use sha2::{Digest, Sha256};
                let mut rows = self.continuation_rows.clone();
                rows.sort_by(|a, b| a["id"].as_str().cmp(&b["id"].as_str()));
                let mut summary = self.snapshot["summary"].clone();
                if let Some(object) = summary.as_object_mut() {
                    let omitted = object.remove("omitted").unwrap_or(Value::Null);
                    if omitted
                        .as_object()
                        .is_some_and(|v| v.values().any(|n| n.as_u64() != Some(0)))
                    {
                        return Err("native Finance summary was truncated".into());
                    }
                }
                Ok(Observation::Semantic(
                    json!({"count":rows.len(),"rowsSha256":format!("{:x}",Sha256::digest(serde_json::to_vec(&rows).map_err(|e|e.to_string())?)),"currency":self.currency,"summary":summary,"budgets":self.snapshot["budgets"],"revision":self.revision,"budgetMinor":self.snapshot["budgets"]["USD:Uncategorized"],"revisionDelta":self.revision.unwrap_or(0).checked_sub(self.continuation_revision.unwrap_or(u64::MAX)).ok_or("native Finance revision regressed")?}),
                ))
            }
            _ => Err("unsupported fixed native Finance action".into()),
        }
    }
    pub fn command(&mut self, command: FinanceCommand) {
        if matches!(&command, FinanceCommand::StopQuestion) {
            if self.cleanup == CleanupState::Pending {
                return;
            }
            self.submit(
                FinanceRequest::Command(CommandRequest {
                    revision: self.revision.unwrap_or(0),
                    command,
                }),
                Purpose::Cleanup,
            );
            return;
        }
        if !self.has_current_scope() {
            return;
        }
        if let Some(revision) = self.revision {
            self.submit(
                FinanceRequest::Command(CommandRequest { revision, command }),
                Purpose::Mutation,
            );
        }
    }
    fn question(&self, text: String, mode: QuestionMode) -> Option<QuestionRequest> {
        if !self.has_current_scope() {
            return None;
        }
        self.revision.map(|revision| QuestionRequest {
            revision,
            month: self.month.clone(),
            currency: self.currency.clone(),
            question: text,
            mode,
            consent_id: None,
        })
    }
    pub fn ask_local(&mut self, text: String) {
        self.edit_question();
        if let Some(q) = self.question(
            text,
            if self.sample {
                QuestionMode::Sample
            } else {
                QuestionMode::Local
            },
        ) {
            self.submit(FinanceRequest::Question(q), Purpose::Answer);
        }
    }
    pub fn review_muse(&mut self, text: String) {
        self.edit_question();
        if self.sample {
            self.status = "Sample questions are local only.".into();
            return;
        }
        if let Some(q) = self.question(text, QuestionMode::Muse) {
            if FinanceRequest::Question(q.clone()).validate().is_ok() {
                self.confirmation = Some(q);
            } else {
                self.status = "Enter a question up to 2,000 characters.".into();
            }
        }
    }
    /// Only the native confirmation button calls this; public transport has no issuance method.
    pub fn confirm_muse(&mut self) {
        if !self.has_current_scope() {
            self.confirmation = None;
            return;
        }
        if let Some(q) = self.confirmation.take() {
            self.native(
                FinanceUiIntent::ConfirmQuestion(q.clone()),
                Purpose::Consent(q),
            );
        }
    }
    #[cfg(test)]
    pub fn import_csv(&mut self, options: CsvOptions) {
        if !self.has_current_scope() {
            return;
        }
        self.edit_import_options();
        if let Some(revision) = self.revision {
            self.preview = None;
            self.native(
                FinanceUiIntent::PickCsv { revision, options },
                Purpose::Preview,
            );
        }
    }
    fn toggle_csv_sign(&mut self) {
        if self.closing.is_some() {
            return;
        }
        self.positive_income = !self.positive_income;
        // Invalidate even while the native picker is still awaiting a response.
        self.edit_import_options();
    }
    fn edit_question(&mut self) {
        if self.closing.is_some() {
            return;
        }
        self.question_epoch += 1;
        self.confirmation = None;
        self.answer.clear();
    }
    fn edit_import_options(&mut self) {
        if self.closing.is_some() {
            return;
        }
        self.preview_epoch += 1;
        if self.preview.take().is_some() {
            self.status = "CSV options changed. Choose the file again to preview.".into();
        }
    }
    fn edit_scope_inputs(&mut self) {
        if self.closing.is_some() {
            return;
        }
        self.scope_dirty = true;
        self.edit_import_options();
        self.edit_question();
        self.status = "Apply filters to load the selected month and currency.".into();
    }
    fn local_epoch(&self, purpose: &Purpose) -> u64 {
        match purpose {
            Purpose::Preview => self.preview_epoch,
            Purpose::Answer | Purpose::Consent(_) => self.question_epoch,
            Purpose::Rows => self.rows_epoch,
            Purpose::Summary | Purpose::Mutation | Purpose::Cleanup => 0,
        }
    }
    fn has_current_scope(&self) -> bool {
        self.closing.is_none()
            && !self.scope_dirty
            && self.revision.is_some()
            && self.snapshot["summary"]["month"].as_str() == Some(self.month.as_str())
            && self.snapshot["summary"]["currency"].as_str() == Some(self.currency.as_str())
            && self.snapshot["sample"].as_bool() == Some(self.sample)
            && self.snapshot["currencyDigits"]
                .as_u64()
                .is_some_and(|n| n <= 6)
    }
    fn visible_status(&self) -> &str {
        match self.cleanup {
            CleanupState::Idle => &self.status,
            CleanupState::Pending => "Finance question cleanup is pending.",
            CleanupState::Unconfirmed => "Finance question cleanup is unconfirmed. Use Stop again.",
            CleanupState::Unknown => "Finance question cleanup outcome is unknown. Use Stop again.",
        }
    }
    fn cleanup_failed(&mut self, error: &FinanceServiceError) {
        self.cleanup = if matches!(error, FinanceServiceError::Unknown) {
            CleanupState::Unknown
        } else {
            CleanupState::Unconfirmed
        };
        self.status = self.visible_status().to_owned();
    }
    pub fn poll(&mut self) -> bool {
        let events = self.service.poll();
        let changed = !events.is_empty();
        for e in events {
            match e {
                FinanceEvent::Invalidated {
                    generation,
                    revision,
                } => {
                    if self.measurement_invalidation_is_external(&generation, &revision) {
                        self.measurement_external_change("Finance source invalidated");
                        self.refresh();
                    }
                }
                FinanceEvent::Completed { ticket, result } => {
                    if let Some(files) = &mut self.files {
                        files.source_settled(
                            ticket.id,
                            matches!(&result, Err(FinanceServiceError::Unknown)),
                        );
                    }
                    if let Some(p) = self.pending.remove(&ticket.id) {
                        if self.closing.is_some() && !matches!(&p.purpose, Purpose::Cleanup) {
                            if let Err(error) = result {
                                self.status = error.to_string();
                            }
                            continue;
                        }
                        // Cleanup belongs to this native activation, not its selected money scope.
                        if (!matches!(&p.purpose, Purpose::Cleanup) && p.epoch != self.epoch)
                            || p.local_epoch != self.local_epoch(&p.purpose)
                        {
                            continue;
                        }
                        match result {
                            Ok(v) => {
                                self.measurement_internal = true;
                                self.accept_with_ticket(p.purpose, v, Some(ticket));
                                self.measurement_internal = false;
                            }
                            Err(e) => {
                                self.measurement_external_change("Finance source operation failed");
                                if matches!(&p.purpose, Purpose::Cleanup) {
                                    self.cleanup_failed(&e);
                                } else {
                                    self.status = e.to_string();
                                }
                                self.confirmation = None;
                            }
                        }
                    }
                }
            }
        }
        self.measurement_flush_failed_invalidation();
        changed
    }
    fn poll_files(&mut self, window: &mut Window, cx: &mut App) {
        let current = if self.has_current_scope() {
            self.revision.map(|revision| (revision, self.preview_epoch))
        } else {
            None
        };
        let ready = self
            .files
            .as_mut()
            .and_then(|files| files.poll(current, window, cx));
        if let Some(ready) = ready {
            let request = FinanceRequest::Command(CommandRequest {
                revision: ready.revision,
                command: FinanceCommand::ImportPreview {
                    grant: ready.grant,
                    options: ready.options,
                },
            });
            match self.service.try_request(request) {
                Ok(ticket) => {
                    self.files.as_mut().unwrap().source_started(ticket.id);
                    self.pending.insert(
                        ticket.id,
                        Pending {
                            epoch: self.epoch,
                            local_epoch: self.preview_epoch,
                            purpose: Purpose::Preview,
                        },
                    );
                }
                Err(error) => {
                    self.files.as_mut().unwrap().abandon();
                    self.status = error.to_string();
                }
            }
        }
    }
    fn accept(&mut self, p: Purpose, v: Value) {
        self.accept_with_ticket(p, v, None);
    }
    // Only this sole-poller path supplies a real ticket. Observation is below
    // each ordinary acceptance guard, before its existing implicit dispatch.
    fn accept_with_ticket(&mut self, p: Purpose, v: Value, ticket: Option<FinanceTicket>) {
        match p {
            Purpose::Summary => {
                if v["summary"]["month"].as_str() != Some(self.month.as_str())
                    || v["summary"]["currency"].as_str() != Some(self.currency.as_str())
                    || v["sample"].as_bool() != Some(self.sample)
                    || v["revision"].as_u64().is_none()
                    || !v["currencyDigits"].as_u64().is_some_and(|n| n <= 6)
                {
                    if let Some(m) = self.measurement.as_mut() {
                        if m.has_pending_action() {
                            m.fail("Finance ordinary Summary rejected reply");
                        }
                    }
                    self.snapshot = Value::Null;
                    self.revision = None;
                    self.status =
                        "Finance summary does not match the selected scope. Refresh Finance."
                            .into();
                    return;
                }
                if let Some(ticket) = ticket {
                    self.measurement_completed(ticket, &Purpose::Summary, &v);
                }
                self.revision = v["revision"].as_u64();
                self.snapshot = v;
                self.status = if self.sample {
                    "Sample data — local demonstration"
                } else {
                    "Finance ready"
                }
                .into();
                if self.tab == FinanceTab::Transactions {
                    self.load_rows(false);
                }
            }
            Purpose::Rows => {
                if v["revision"].as_u64() != self.revision {
                    if let Some(m) = self.measurement.as_mut() {
                        if m.has_pending_action() {
                            m.fail("Finance ordinary Rows rejected reply");
                        }
                    }
                    return;
                }
                if let Some(ticket) = ticket {
                    self.measurement_completed(ticket, &Purpose::Rows, &v);
                }
                self.rows = v["rows"].as_array().cloned().unwrap_or_default();
                self.total = v["total"].as_u64().unwrap_or(0) as usize;
                self.next_cursor = v["nextCursor"].as_str().map(str::to_owned);
                self.status = format!(
                    "{} visible / {} matching transactions",
                    self.rows.len(),
                    self.total
                );
            }
            Purpose::Mutation => {
                if let Some(ticket) = ticket {
                    self.measurement_completed(ticket, &Purpose::Mutation, &v);
                }
                self.refresh();
            }
            Purpose::Cleanup => {
                self.cleanup = if v["stopped"] == true {
                    CleanupState::Idle
                } else {
                    CleanupState::Unconfirmed
                };
                self.status = if v["stopped"] == true {
                    "Finance question stopped."
                } else {
                    "Finance question cleanup is unconfirmed. Use Stop again."
                }
                .into();
            }
            Purpose::Preview => {
                self.preview = v.get("preview").cloned();
                self.status =
                    "Review the CSV mapping, currency, signs and sample before importing.".into();
            }
            Purpose::Answer => {
                self.answer = v["answer"].as_str().unwrap_or("No answer returned.").into();
                self.status = "Question complete".into();
            }
            Purpose::Consent(mut q) => {
                if Some(q.revision) != self.revision
                    || q.month != self.month
                    || q.currency != self.currency
                {
                    return;
                }
                if let Some(id) = v["id"].as_str() {
                    q.consent_id = Some(id.into());
                    self.submit(FinanceRequest::Question(q), Purpose::Answer);
                } else {
                    self.status = "Native confirmation unavailable.".into();
                }
            }
        }
    }
    #[cfg(test)]
    pub fn observation(&self) -> Value {
        json!({"route":"work-finance","month":self.month,"currency":self.currency,"revision":self.revision,"visibleRows":self.rows.len(),"total":self.total,"hasNextPage":self.next_cursor.is_some(),"sample":self.sample,"confirmationVisible":self.confirmation.is_some(),"previewVisible":self.preview.is_some(),"status":self.visible_status(),"closing":self.closing.is_some(),"persistenceDrained":self.service.close_status().is_some_and(|s|s.persistence_drained())})
    }
    fn amount(&self, value: &Value) -> String {
        if !self.has_current_scope() {
            return "Unavailable".into();
        }
        let Some(n) = value.as_i64() else {
            return "Unavailable".into();
        };
        let digits = self.snapshot["currencyDigits"].as_u64().unwrap_or(2).min(6) as u32;
        let factor = 10_i64.pow(digits);
        let n_abs = n.unsigned_abs();
        if digits == 0 {
            format!(
                "{} {}{}",
                self.currency,
                if n < 0 { "−" } else { "" },
                n_abs
            )
        } else {
            format!(
                "{} {}{}.{:0width$}",
                self.currency,
                if n < 0 { "−" } else { "" },
                n_abs / factor as u64,
                n_abs % factor as u64,
                width = digits as usize
            )
        }
    }
    fn select_tab(&mut self, tab: FinanceTab) {
        if self.closing.is_some() { return; }
        self.tab = tab;
        self.confirmation = None;
        if tab == FinanceTab::Transactions { self.load_rows(false); }
    }
    fn initialize(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.inputs.is_some() {
            return;
        }
        let input = |placeholder: &str, window: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| InputState::new(window, cx).placeholder(placeholder.to_owned()))
        };
        let month = input("Month YYYY-MM", window, cx);
        month.update(cx, |s, cx| s.set_value(self.month.clone(), window, cx));
        let currency = input("Currency", window, cx);
        currency.update(cx, |s, cx| s.set_value(self.currency.clone(), window, cx));
        self.inputs = Some(Inputs {
            month,
            currency,
            query: input("Merchant or category", window, cx),
            account: input("Account ID (empty = all)", window, cx),
            category: input("Budget category", window, cx),
            budget: input("Budget amount (decimal)", window, cx),
            question: input("Ask about this month", window, cx),
            import_name: input("Imported account name", window, cx),
            columns: [
                "Date column (Date)",
                "Description column (Description)",
                "Amount column (Amount)",
                "Category column (Category)",
                "Type column (Type)",
            ]
            .iter()
            .map(|s| input(s, window, cx))
            .collect(),
        });
        self.refresh();
        let i = self.inputs.as_ref().unwrap();
        if crate::continuation_workloads::active() {
            self.subscriptions.push(cx.subscribe_in(
                &i.query,
                window,
                |_, input, event, window, cx| {
                    if matches!(event, InputEvent::Change) {
                        crate::continuation_workloads::surfaces::native_input_at_frame(
                            "native-finance-query",
                            1,
                            input.read(cx).value().as_ref(),
                            window.is_window_active()
                                && input.read(cx).focus_handle(cx).is_focused(window),
                            window,
                        );
                    }
                },
            ));
        }
        self.subscriptions.push(cx.subscribe_in(
            &i.query,
            window,
            |this, input, event, window, cx| {
                if matches!(event, InputEvent::Change) && this.measurement.is_some() {
                    let text = input.read(cx).value().to_string();
                    let focused = window.is_window_active()
                        && input.read(cx).focus_handle(cx).is_focused(window);
                    this.measurement_native_change(&text, focused, window.is_visible());
                }
            },
        ));
        let edits: Vec<_> = std::iter::once((i.question.clone(), 0))
            .chain(std::iter::once((i.import_name.clone(), 1)))
            .chain(i.columns.iter().cloned().map(|input| (input, 1)))
            .chain([(i.month.clone(), 2), (i.currency.clone(), 2)])
            .collect();
        for (input, kind) in edits {
            self.subscriptions.push(cx.subscribe_in(
                &input,
                window,
                move |this, _, event, _, cx| {
                    if this.closing.is_some() {
                        return;
                    }
                    if matches!(event, InputEvent::Change) {
                        match kind {
                            0 => this.edit_question(),
                            1 => this.edit_import_options(),
                            _ => this.edit_scope_inputs(),
                        }
                        cx.notify();
                    }
                },
            ));
        }
        cx.spawn_in(window, async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(25))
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
    #[inline(never)]
    fn overview(&self) -> impl IntoElement {
        if !self.has_current_scope() {
            return div()
                .child("Amounts are unavailable until the selected Finance scope is loaded.");
        }
        let s = &self.snapshot["summary"];
        let months = s["months"].as_array().cloned().unwrap_or_default();
        let max = months
            .iter()
            .filter_map(|m| m["spending"].as_i64())
            .max()
            .unwrap_or(1)
            .max(1);
        div().flex().flex_col().gap_3().child(format!("{} · {} · {} posted transactions",self.month,self.currency,s["transactionCount"])).children([("Income","income"),("Spending","spending"),("Cash flow","cashFlow"),("Known net worth","netWorth"),("Pending (excluded)","pending")].into_iter().map(|(label,key)|div().child(format!("{label}: {}",self.amount(&s[key]))))).child(format!("{} balances unavailable. Transfers and pending transactions are excluded from spending. Coverage depends on imported or synced records.",s["unknownBalances"])).child("Six-month spending").children(months.iter().map(|m|div().flex().gap_2().items_center().child(m["month"].as_str().unwrap_or("").to_owned()).child(div().h(px(16.)).w(px((m["spending"].as_i64().unwrap_or(0).max(0) as f64/max as f64*220.)as f32)).bg(rgb(0x568bda))).child(self.amount(&m["spending"]))))
   .child("Categories").children(s["categories"].as_array().into_iter().flatten().take(100).map(|c|div().child(format!("{}: {} · budget {}",c["category"].as_str().unwrap_or(""),self.amount(&c["amountMinor"]),self.amount(&c["budgetMinor"]))))).child("Recurring estimates (not scheduled payments)").children(s["recurring"].as_array().into_iter().flatten().map(|r|div().child(format!("{} · {} · estimated {}",r["merchant"].as_str().unwrap_or(""),self.amount(&r["amountMinor"]),r["nextDate"].as_str().unwrap_or(""))))).child(format!("Additional omitted aggregate details: {}",s["omitted"]))
    }
}
struct SelectedCurrency {
    currency: String,
    digits: u8,
}
impl musebench_core::finance::CurrencyRuntime for SelectedCurrency {
    fn digits(&self, currency: &str) -> Result<u8, musebench_core::finance::FinanceError> {
        if currency == self.currency {
            Ok(self.digits)
        } else {
            Err(musebench_core::finance::FinanceError::new(
                "Refresh currency metadata.",
            ))
        }
    }
    fn format_minor(
        &self,
        _: f64,
        _: &str,
    ) -> Result<String, musebench_core::finance::FinanceError> {
        Err(musebench_core::finance::FinanceError::new(
            "Formatting requires retained locale service.",
        ))
    }
}
impl FinancePanel {
    #[inline(never)]
    fn render_overview(&self, _cx: &mut Context<Self>) -> AnyElement {
        div()
            .id("finance.overview")
            .overflow_y_scroll()
            .child(self.overview())
            .into_any_element()
    }
    #[inline(never)]
    fn render_transactions(&self, cx: &mut Context<Self>) -> AnyElement {
        let busy = !self.pending.is_empty() || !self.has_current_scope();
        {
            let weak = cx.entity().downgrade();
            let list = uniform_list(
                "finance.transactions.rows",
                self.rows.len(),
                move |range, _, cx| {
                    weak.update(cx, |this, _| {
                        range
                            .filter_map(|i| {
                                this.rows.get(i).map(|r| {
                                    let row = div()
                                        .id(SharedString::from(format!(
                                            "finance.row.{}",
                                            r["id"].as_str().unwrap_or("unknown")
                                        )))
                                        .h(px(42.))
                                        .role(Role::ListItem)
                                        .aria_label(format!(
                                            "{} {} {}",
                                            r["date"],
                                            r["merchant"],
                                            this.amount(&r["amountMinor"])
                                        ))
                                        .child(format!(
                                            "{} · {} · {} · {} · {}{}",
                                            r["date"].as_str().unwrap_or(""),
                                            r["merchant"].as_str().unwrap_or(""),
                                            this.amount(&r["amountMinor"]),
                                            r["category"].as_str().unwrap_or(""),
                                            r["flow"].as_str().unwrap_or(""),
                                            if r["pending"] == true {
                                                " · pending"
                                            } else {
                                                ""
                                            }
                                        ))
                                        .into_any_element();
                                    this.measurement_wrap(
                                        row,
                                        weak.clone(),
                                        FinanceMeasureKind::Row {
                                            index: i,
                                            id: r["id"].as_str().unwrap_or("").to_owned(),
                                            merchant: r["merchant"]
                                                .as_str()
                                                .unwrap_or("")
                                                .to_owned(),
                                        },
                                    )
                                })
                            })
                            .collect()
                    })
                    .unwrap_or_default()
                },
            );
            // UniformList uses the viewport to select its visible rows. Its
            // default layout does not derive a height from the row contents.
            let list = list.size_full();
            let list = if self.measurement.is_some() {
                list.track_scroll(&self.measurement_scroll)
            } else {
                list
            };
            div()
                .flex()
                .flex_col()
                .size_full()
                .child(div().flex_1().min_h_0().overflow_hidden().child(list))
                .child(
                    Button::new("finance.transactions.first")
                        .label("First page")
                        .disabled(busy)
                        .on_click(cx.listener(|this, _, _, cx| {
                            if this.closing.is_some() {
                                return;
                            }
                            this.load_rows(false);
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("finance.transactions.next")
                        .label("Next 100 transactions")
                        .disabled(busy || self.next_cursor.is_none())
                        .on_click(cx.listener(|this, _, _, cx| {
                            if this.closing.is_some() {
                                return;
                            }
                            this.load_rows(true);
                            cx.notify();
                        })),
                )
                .into_any_element()
        }
    }
    #[inline(never)]
    fn render_budgets(&self, cx: &mut Context<Self>) -> AnyElement {
        let inputs = self.inputs.as_ref().unwrap();
        let busy = !self.pending.is_empty() || !self.has_current_scope();
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(Input::new(&inputs.category).aria_label("Budget category"))
            .child(Input::new(&inputs.budget).aria_label("Budget amount"))
            .child(
                Button::new("finance.budget.save")
                    .label("Save monthly budget")
                    .disabled(busy || self.sample)
                    .on_click(cx.listener(|this, _, _, cx| {
                        if this.closing.is_some() {
                            return;
                        }
                        let i = this.inputs.as_ref().unwrap();
                        let category = i.category.read(cx).value().to_string();
                        let text = i.budget.read(cx).value().to_string();
                        let runtime = SelectedCurrency {
                            currency: this.currency.clone(),
                            digits: this.snapshot["currencyDigits"].as_u64().unwrap_or(2) as u8,
                        };
                        match parse_budget(&text, &this.currency, &runtime) {
                            Ok(amount_minor) => this.command(FinanceCommand::Budget {
                                currency: this.currency.clone(),
                                category,
                                amount_minor,
                            }),
                            Err(e) => this.status = e.message,
                        }
                        cx.notify();
                    })),
            )
            .children(
                self.snapshot["budgets"]
                    .as_object()
                    .into_iter()
                    .flat_map(|m| m.iter())
                    .filter(|(k, _)| k.starts_with(&format!("{}:", self.currency)))
                    .map(|(k, v)| div().child(format!("{k}: {}", self.amount(v)))),
            )
            .into_any_element()
    }
    #[inline(never)]
    fn render_accounts(&self, cx: &mut Context<Self>) -> AnyElement {
        let busy = !self.pending.is_empty() || !self.has_current_scope();
        {
            let items = self.snapshot["items"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            div().id("finance.accounts").overflow_y_scroll().flex().flex_col().gap_2().child("Connections use protected storage. Real Plaid is unavailable in this synthetic batch.").child(Button::new("finance.setup").label("Secure connection setup (unavailable)").disabled(true).on_click(cx.listener(|this,_,_,cx|{if this.closing.is_some(){return;}
if let Some(revision)=this.revision{this.native(FinanceUiIntent::SecureSetup{revision},Purpose::Mutation);}cx.notify();}))).child(Button::new("finance.link").label("Start bank connection").disabled(busy||self.sample).on_click(cx.listener(|this,_,_,cx|{if this.closing.is_some(){return;}this.command(FinanceCommand::Link{item_id:None});cx.notify();}))).child(Button::new("finance.link.finish").label("Check completed connection").disabled(busy||self.snapshot["link"].is_null()).on_click(cx.listener(|this,_,_,cx|{if this.closing.is_some(){return;}this.command(FinanceCommand::FinishLink);cx.notify();}))).child("Before dismissing a link: close its browser tab and revoke any completed or uncertain connection in the Plaid dashboard.").child(Button::new("finance.link.acknowledge").label("I have checked/revoked it — dismiss link").disabled(busy||self.snapshot["link"].is_null()).on_click(cx.listener(|this,_,_,cx|{if this.closing.is_some(){return;}this.command(FinanceCommand::CancelLink{acknowledge_unknown:Some(true)});cx.notify();}))).children(items.into_iter().map(|item|{let id=item["id"].as_str().unwrap_or("").to_owned();let sync=id.clone();let reconnect=id.clone();let unlink=id.clone();div().flex().gap_2().child(format!("{} · {}",item["institution"].as_str().unwrap_or(""),item["status"].as_str().unwrap_or(""))).child(Button::new(SharedString::from(format!("finance.sync.{id}"))).label("Sync").disabled(busy||item["source"]!="plaid").on_click(cx.listener(move|this,_,_,cx|{if this.closing.is_some(){return;}this.command(FinanceCommand::Sync{item_id:Some(sync.clone())});cx.notify();}))).child(Button::new(SharedString::from(format!("finance.reconnect.{id}"))).label("Reconnect").disabled(busy||item["source"]!="plaid").on_click(cx.listener(move|this,_,_,cx|{if this.closing.is_some(){return;}this.command(FinanceCommand::Link{item_id:Some(reconnect.clone())});cx.notify();}))).child(Button::new(SharedString::from(format!("finance.unlink.{id}"))).label("Disconnect and remove local records").disabled(busy||self.sample).on_click(cx.listener(move|this,_,_,cx|{if this.closing.is_some(){return;}this.command(FinanceCommand::Unlink{item_id:unlink.clone()});cx.notify();})))})).children(self.snapshot["accounts"].as_array().into_iter().flatten().map(|a|div().child(format!("{} · {} · balance {} · {}",a["name"].as_str().unwrap_or(""),a["currency"].as_str().unwrap_or(""),if a["currency"]==self.currency{self.amount(&a["balanceMinor"])}else{"Select currency to view amount".into()},a["id"].as_str().unwrap_or(""))))).into_any_element()
        }
    }
    #[inline(never)]
    fn render_import(&self, cx: &mut Context<Self>) -> AnyElement {
        let inputs = self.inputs.as_ref().unwrap();
        let busy = !self.pending.is_empty() || !self.has_current_scope();
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                self.files
                    .as_ref()
                    .map(|files| files.status.clone())
                    .unwrap_or_default(),
            )
            .child(Input::new(&inputs.import_name).aria_label("Imported account name"))
            .children(
                inputs.columns.iter().enumerate().map(|(i, input)| {
                    Input::new(input).aria_label(format!("CSV column {}", i + 1))
                }),
            )
            .child(
                Button::new("finance.csv.sign")
                    .label(if self.positive_income {
                        "Positive values are income"
                    } else {
                        "Positive values are expenses"
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        if this.closing.is_some() {
                            return;
                        }
                        this.toggle_csv_sign();
                        cx.notify();
                    })),
            )
            .child(
                Button::new("finance.csv.choose")
                    .label("Choose CSV")
                    .disabled(
                        !self.has_current_scope()
                            || !self.files.as_ref().is_some_and(|files| files.ready()),
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        if this.closing.is_some() {
                            return;
                        }
                        let i = this.inputs.as_ref().unwrap();
                        let mut cols = vec![];
                        for (index, fallback) in
                            ["Date", "Description", "Amount", "Category", "Type"]
                                .iter()
                                .enumerate()
                        {
                            let v = i.columns[index].read(cx).value().to_string();
                            cols.push(if v.trim().is_empty() {
                                fallback.to_string()
                            } else {
                                v
                            });
                        }
                        let options = CsvOptions {
                            currency: this.currency.clone(),
                            account_name: i.import_name.read(cx).value().to_string(),
                            positive: Some(
                                if this.positive_income {
                                    "income"
                                } else {
                                    "expense"
                                }
                                .into(),
                            ),
                            columns: Some(CsvColumns {
                                date: cols[0].clone(),
                                description: cols[1].clone(),
                                amount: cols[2].clone(),
                                category: Some(cols[3].clone()),
                                flow: Some(cols[4].clone()),
                            }),
                        };
                        this.edit_import_options();
                        if let (Some(revision), Some(files)) = (this.revision, &mut this.files) {
                            files.set_visible(true);
                            files.choose(revision, this.preview_epoch, options, window, cx);
                        }
                        cx.notify();
                    })),
            )
            .when_some(self.preview.clone(), |d, p| {
                d.child(format!(
                    "{} · {} rows · {} new · {} duplicates",
                    p["name"], p["rows"], p["added"], p["duplicates"]
                ))
                .children(p["sample"].as_array().into_iter().flatten().map(|r| {
                    div().child(format!(
                        "{} · {} · {}",
                        r["date"],
                        r["merchant"],
                        self.amount(&r["amountMinor"])
                    ))
                }))
                .child(
                    Button::new("finance.csv.commit")
                        .label("Import reviewed transactions")
                        .disabled(busy)
                        .on_click(cx.listener(|this, _, _, cx| {
                            if this.closing.is_some() {
                                return;
                            }
                            if let Some(id) = this
                                .preview
                                .take()
                                .and_then(|v| v["id"].as_str().map(str::to_owned))
                            {
                                this.command(FinanceCommand::ImportCommit { id });
                            }
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("finance.csv.cancel")
                        .label("Cancel CSV import")
                        .on_click(cx.listener(|this, _, _, cx| {
                            if this.closing.is_some() {
                                return;
                            }
                            if let Some(id) = this
                                .preview
                                .take()
                                .and_then(|v| v["id"].as_str().map(str::to_owned))
                            {
                                this.command(FinanceCommand::ImportCancel { id });
                            }
                            cx.notify();
                        })),
                )
            })
            .into_any_element()
    }
    #[inline(never)]
    fn render_questions(&self, cx: &mut Context<Self>) -> AnyElement {
        let inputs = self.inputs.as_ref().unwrap();
        let busy = !self.pending.is_empty() || !self.has_current_scope();
        div().flex().flex_col().gap_2().child(Input::new(&inputs.question).aria_label("Finance question")).child(Button::new("finance.question.local").label("Answer locally").disabled(busy).on_click(cx.listener(|this,_,_,cx|{if this.closing.is_some(){return;}let text=this.inputs.as_ref().unwrap().question.read(cx).value().to_string();this.ask_local(text);cx.notify();}))).child(Button::new("finance.question.review").label("Review sending summary to Muse…").disabled(busy||self.sample).on_click(cx.listener(|this,_,_,cx|{if this.closing.is_some(){return;}let text=this.inputs.as_ref().unwrap().question.read(cx).value().to_string();this.review_muse(text);cx.notify();}))).when_some(self.confirmation.clone(),|d,q|d.child(div().id("finance.question.consent").role(Role::Dialog).aria_label("Confirm sending Finance summary").child(format!("Send this exact question and bounded {} {} summary to Muse? Credentials and full transaction rows are excluded. This permission is used once.\n{}",q.month,q.currency,q.question)).child(Button::new("finance.question.confirm").label("Send this question and summary once").on_click(cx.listener(|this,_,_,cx|{if this.closing.is_some(){return;}this.confirm_muse();cx.notify();}))).child(Button::new("finance.question.cancel").label("Cancel").on_click(cx.listener(|this,_,_,cx|{if this.closing.is_some(){return;}this.confirmation=None;cx.notify();}))))).child(Button::new("finance.question.stop").label("Stop question / retry cleanup").on_click(cx.listener(|this,_,_,cx|{if this.closing.is_some(){return;}this.command(FinanceCommand::StopQuestion);cx.notify();}))).child(div().id("finance.answer").overflow_y_scroll().child(self.answer.clone())).into_any_element()
    }
    #[inline(never)]
    fn render_header(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let inputs = self.inputs.as_ref().unwrap();
        let back = self.back.clone();
        div()
            .id("finance.native")
            .role(Role::Group)
            .aria_label("Work Finance")
            .size_full()
            .p_3()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                Button::new("finance.back")
                    .label("Back to Work")
                    .disabled(back.is_none())
                    .on_click(cx.listener(move |this, _, _, _| {
                        if this.closing.is_some() {
                            return;
                        }
                        if let Some(back) = &back {
                            back();
                        }
                    })),
            )
            .child(
                div().flex().flex_wrap().gap_2().children(
                    [
                        (FinanceTab::Overview, "Overview"),
                        (FinanceTab::Transactions, "Transactions"),
                        (FinanceTab::Budgets, "Budgets"),
                        (FinanceTab::Accounts, "Accounts"),
                        (FinanceTab::Import, "CSV import"),
                        (FinanceTab::Questions, "Questions"),
                    ]
                    .into_iter()
                    .map(|(tab, label)| {
                        Button::new(SharedString::from(format!("finance.tab.{label}")))
                            .label(label)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if this.closing.is_some() {
                                    return;
                                }
                                this.select_tab(tab);
                                cx.notify();
                            }))
                    }),
                ),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(Input::new(&inputs.month).aria_label("Finance month"))
                    .child(Input::new(&inputs.currency).aria_label("Finance currency"))
                    .child(
                        self.measurement_wrap(
                            Input::new(&inputs.query)
                                .aria_label("Transaction search")
                                .into_any_element(),
                            cx.entity().downgrade(),
                            FinanceMeasureKind::Input,
                        ),
                    )
                    .child(Input::new(&inputs.account).aria_label("Account filter"))
                    .child(
                        Button::new("finance.filters.apply")
                            .label("Apply filters")
                            .on_click(cx.listener(|this, _, _, cx| {
                                if this.closing.is_some() {
                                    return;
                                }
                                let i = this.inputs.as_ref().unwrap();
                                let account = i.account.read(cx).value().to_string();
                                this.set_scope(
                                    i.month.read(cx).value().to_string(),
                                    i.currency.read(cx).value().to_string(),
                                    i.query.read(cx).value().to_string(),
                                    if account.is_empty() {
                                        None
                                    } else {
                                        Some(account)
                                    },
                                );
                                cx.notify();
                            })),
                    ),
            )
            .child(
                Button::new("finance.sample")
                    .label(if self.sample {
                        "Show saved Finance"
                    } else {
                        "Explore sample overview"
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        if this.closing.is_some() {
                            return;
                        }
                        this.sample = !this.sample;
                        this.tab = FinanceTab::Overview;
                        this.refresh();
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .id("finance.status")
                    .role(Role::Status)
                    .child(self.visible_status().to_owned()),
            )
    }
}
impl Render for FinancePanel {
    #[inline(never)]
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.closing.is_some() {
            return div()
                .id("finance.closing")
                .role(Role::Status)
                .child(self.visible_status().to_owned())
                .into_any_element();
        }
        self.initialize(window, cx);
        let content = match self.tab {
            FinanceTab::Overview => self.render_overview(cx),
            FinanceTab::Transactions => self.render_transactions(cx),
            FinanceTab::Budgets => self.render_budgets(cx),
            FinanceTab::Accounts => self.render_accounts(cx),
            FinanceTab::Import => self.render_import(cx),
            FinanceTab::Questions => self.render_questions(cx),
        };
        let content = if matches!(self.tab, FinanceTab::Overview | FinanceTab::Budgets) {
            self.measurement_wrap(
                content,
                cx.entity().downgrade(),
                FinanceMeasureKind::Summary,
            )
        } else {
            content
        };
        self.render_header(cx)
            .child(div().flex_1().min_h_0().child(content))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::finance_service::{channel, FinanceOperation};

    #[::core::prelude::v1::test]
    fn native_close_fences_retained_edit_callbacks() {
        let (service, _endpoint) = channel("g".into());
        let mut panel = FinancePanel::new(service, "2026-11", || {});
        panel.close_native(
            "g",
            SurfaceClose::Begin {
                request_id: "close-1".into(),
            },
        );
        panel.toggle_csv_sign();
        assert!(
            !panel.positive_income,
            "retained native edit callbacks cannot alter the closing owner"
        );
        panel.set_scope("2026-12".into(), "JPY".into(), "changed".into(), None);
        assert_eq!(panel.month, "2026-11");
        assert_eq!(panel.currency, "USD");
    }

    fn summary(currency: &str, sample: bool) -> Value {
        json!({"revision":1,"currencyDigits":if currency=="JPY"{0}else{2},"sample":sample,"summary":{"month":"2026-11","currency":currency,"spending":12345},"accounts":[],"items":[],"budgets":{}})
    }
    fn delayed_cleanup_across_scope(change: &str, summary_first: bool) {
        let (h, e) = channel("g".into());
        let mut p = FinancePanel::new(h, "2026-11", || {});
        p.accept(Purpose::Summary, summary("USD", false));
        p.command(FinanceCommand::StopQuestion);
        let stop = e.try_recv().unwrap();
        match change {
            "currency" => p.set_scope("2026-11".into(), "JPY".into(), String::new(), None),
            "sample" => {
                p.sample = true;
                p.refresh();
            }
            _ => p.refresh(),
        }
        let read = e.try_recv().unwrap();
        let reply = summary(&p.currency, p.sample);
        if summary_first {
            e.complete(read.ticket, Ok(reply)).unwrap();
            p.poll();
            assert!(
                p.observation()["status"]
                    .as_str()
                    .unwrap()
                    .contains("cleanup"),
                "pending cleanup must remain visible after summary"
            );
            e.complete(stop.ticket, Ok(json!({"stopped":false})))
                .unwrap();
        } else {
            e.complete(stop.ticket, Ok(json!({"stopped":false})))
                .unwrap();
            p.poll();
            assert!(
                p.observation()["status"]
                    .as_str()
                    .unwrap()
                    .contains("unconfirmed"),
                "scope changes must not drop Stop receipts"
            );
            e.complete(read.ticket, Ok(reply)).unwrap();
        }
        p.poll();
        assert!(
            p.observation()["status"]
                .as_str()
                .unwrap()
                .contains("unconfirmed"),
            "summary cannot hide unresolved cleanup"
        );
    }
    #[::core::prelude::v1::test]
    fn cleanup_refresh_summary_first() {
        delayed_cleanup_across_scope("refresh", true);
    }
    #[::core::prelude::v1::test]
    fn cleanup_refresh_stop_first() {
        delayed_cleanup_across_scope("refresh", false);
    }
    #[::core::prelude::v1::test]
    fn cleanup_currency_summary_first() {
        delayed_cleanup_across_scope("currency", true);
    }
    #[::core::prelude::v1::test]
    fn cleanup_currency_stop_first() {
        delayed_cleanup_across_scope("currency", false);
    }
    #[::core::prelude::v1::test]
    fn cleanup_sample_summary_first() {
        delayed_cleanup_across_scope("sample", true);
    }
    #[::core::prelude::v1::test]
    fn cleanup_sample_stop_first() {
        delayed_cleanup_across_scope("sample", false);
    }
    #[::core::prelude::v1::test]
    fn cleanup_warning_survives_other_success_until_confirmed_retry() {
        let (h, e) = channel("g".into());
        let mut p = FinancePanel::new(h, "2026-11", || {});
        p.command(FinanceCommand::StopQuestion);
        let stop = e.try_recv().unwrap();
        e.complete(stop.ticket, Ok(json!({"stopped":false})))
            .unwrap();
        p.poll();
        p.refresh();
        let read = e.try_recv().unwrap();
        e.complete(read.ticket, Ok(summary("USD", false))).unwrap();
        p.poll();
        p.accept(Purpose::Rows, json!({"revision":1,"rows":[],"total":0}));
        p.accept(Purpose::Preview, json!({"preview":{"id":"p"}}));
        assert!(p.observation()["status"]
            .as_str()
            .unwrap()
            .contains("unconfirmed"));
        p.command(FinanceCommand::StopQuestion);
        let retry = e.try_recv().unwrap();
        e.complete(retry.ticket, Ok(json!({"stopped":true})))
            .unwrap();
        p.poll();
        assert!(p.observation()["status"]
            .as_str()
            .unwrap()
            .contains("stopped"));
        p.accept(Purpose::Summary, summary("USD", false));
        assert_eq!(p.observation()["status"], "Finance ready");
    }
    #[::core::prelude::v1::test]
    fn cleanup_unknown_survives_summary() {
        let (h, e) = channel("g".into());
        let mut p = FinancePanel::new(h, "2026-11", || {});
        p.command(FinanceCommand::StopQuestion);
        let stop = e.try_recv().unwrap();
        e.complete(
            stop.ticket,
            Err(crate::finance_service::FinanceServiceError::Unknown),
        )
        .unwrap();
        p.poll();
        p.accept(Purpose::Summary, summary("USD", false));
        assert!(p.observation()["status"]
            .as_str()
            .unwrap()
            .contains("unknown"));
    }
    #[::core::prelude::v1::test]
    fn cleanup_pending_stop_is_not_duplicated() {
        let (h, e) = channel("g".into());
        let mut p = FinancePanel::new(h, "2026-11", || {});
        p.command(FinanceCommand::StopQuestion);
        let stop = e.try_recv().unwrap();
        p.command(FinanceCommand::StopQuestion);
        assert!(
            e.try_recv().is_none(),
            "only one cleanup receipt may be outstanding"
        );
        e.complete(stop.ticket, Ok(json!({"stopped":false})))
            .unwrap();
        p.poll();
        p.command(FinanceCommand::StopQuestion);
        assert!(
            e.try_recv().is_some(),
            "explicit retry is available after unconfirmed cleanup"
        );
    }
    #[::core::prelude::v1::test]
    fn cleanup_deactivation_preserves_pending_and_unknown_owner_warning() {
        let (h, e) = channel("g".into());
        let mut p = FinancePanel::new(h, "2026-11", || {});
        p.command(FinanceCommand::StopQuestion);
        let stop = e.try_recv().unwrap();
        p.deactivate();
        assert_eq!(
            p.pending.len(),
            1,
            "hiding a native panel cannot cancel its admitted cleanup"
        );
        e.complete(stop.ticket, Ok(json!({"stopped":false})))
            .unwrap();
        p.poll();
        assert!(p.visible_status().contains("unconfirmed"));
        p.deactivate();
        p.accept(Purpose::Summary, summary("USD", false));
        assert!(p.visible_status().contains("unconfirmed"));
    }
    #[::core::prelude::v1::test]
    fn delayed_csv_preview_is_rejected_after_sign_change() {
        let (h, e) = channel("g".into());
        let mut p = FinancePanel::new(h, "2026-11", || {});
        p.accept(Purpose::Summary, summary("USD", false));
        p.import_csv(CsvOptions {
            currency: "USD".into(),
            account_name: "Synthetic".into(),
            positive: Some("expense".into()),
            columns: None,
        });
        let pending = e.try_recv().unwrap();
        p.toggle_csv_sign();
        assert!(p.positive_income);
        e.complete(
            pending.ticket,
            Ok(json!({"preview":{"id":"old-expense","sample":[{"amountMinor":123}]}})),
        )
        .unwrap();
        p.poll();
        assert!(
            p.preview.is_none(),
            "old expense preview cannot be actionable under visible income option"
        );
    }
    #[::core::prelude::v1::test]
    fn scope_refresh_and_failure_never_relabel_old_amounts() {
        let (h, e) = channel("g".into());
        let mut p = FinancePanel::new(h, "2026-11", || {});
        p.accept(Purpose::Summary, summary("USD", false));
        p.set_scope("2026-12".into(), "JPY".into(), String::new(), None);
        assert!(p.snapshot.is_null());
        assert_eq!(p.revision, None);
        assert_eq!(p.amount(&json!(12345)), "Unavailable");
        let pending = e.try_recv().unwrap();
        e.complete(
            pending.ticket,
            Err(crate::finance_service::FinanceServiceError::Unavailable),
        )
        .unwrap();
        p.poll();
        assert!(p.snapshot.is_null());
        assert_eq!(p.revision, None);
        assert!(p
            .question("Spending?".into(), QuestionMode::Local)
            .is_none());
        p.command(FinanceCommand::Budget {
            currency: "JPY".into(),
            category: "Food".into(),
            amount_minor: 123,
        });
        assert!(e.try_recv().is_none());
    }
    #[::core::prelude::v1::test]
    fn sample_refresh_hides_saved_totals_until_sample_reply() {
        let (h, _e) = channel("g".into());
        let mut p = FinancePanel::new(h, "2026-11", || {});
        p.accept(Purpose::Summary, summary("USD", false));
        p.sample = true;
        p.refresh();
        assert!(p.snapshot.is_null());
        assert_eq!(p.revision, None);
    }
    #[::core::prelude::v1::test]
    fn unrelated_input_edits_do_not_discard_initial_summary() {
        let (h, e) = channel("g".into());
        let mut p = FinancePanel::new(h, "2026-11", || {});
        p.refresh();
        let pending = e.try_recv().unwrap();
        p.edit_question();
        p.edit_import_options();
        e.complete(pending.ticket, Ok(summary("USD", false)))
            .unwrap();
        p.poll();
        assert_eq!(p.revision, Some(1));
        assert_eq!(p.snapshot["summary"]["spending"], 12345);
    }
    #[::core::prelude::v1::test]
    fn preview_and_question_edits_have_independent_lifetimes() {
        let (h, e) = channel("g".into());
        let mut p = FinancePanel::new(h, "2026-11", || {});
        p.accept(Purpose::Summary, summary("USD", false));
        p.import_csv(CsvOptions {
            currency: "USD".into(),
            account_name: "Synthetic".into(),
            positive: Some("expense".into()),
            columns: None,
        });
        let preview = e.try_recv().unwrap();
        p.edit_question();
        e.complete(
            preview.ticket,
            Ok(json!({"preview":{"id":"valid-preview"}})),
        )
        .unwrap();
        p.poll();
        assert!(p.preview.is_some());
        p.ask_local("Spending?".into());
        let answer = e.try_recv().unwrap();
        p.edit_import_options();
        e.complete(answer.ticket, Ok(json!({"answer":"Current answer"})))
            .unwrap();
        p.poll();
        assert_eq!(p.answer, "Current answer");
    }
    #[::core::prelude::v1::test]
    fn edited_question_rejects_pending_consent_without_submitting() {
        let (h, e) = channel("g".into());
        let mut p = FinancePanel::new(h, "2026-11", || {});
        p.accept(Purpose::Summary, summary("USD", false));
        p.review_muse("Original?".into());
        p.confirm_muse();
        let consent = e.try_recv().unwrap();
        p.edit_question();
        e.complete(consent.ticket, Ok(json!({"id":"old-question-consent"})))
            .unwrap();
        p.poll();
        assert!(e.try_recv().is_none());
        assert!(p.has_current_scope());
    }
    #[::core::prelude::v1::test]
    fn stale_summary_is_dropped_and_draft_scope_disables_money_actions() {
        let (h, e) = channel("g".into());
        let mut p = FinancePanel::new(h, "2026-11", || {});
        p.refresh();
        let old = e.try_recv().unwrap();
        p.set_scope("2026-11".into(), "JPY".into(), String::new(), None);
        let current = e.try_recv().unwrap();
        e.complete(old.ticket, Ok(summary("USD", false))).unwrap();
        p.poll();
        assert!(p.snapshot.is_null());
        e.complete(current.ticket, Ok(summary("JPY", false)))
            .unwrap();
        p.poll();
        assert_eq!(p.amount(&json!(12345)), "JPY 12345");
        p.edit_scope_inputs();
        assert_eq!(p.amount(&json!(12345)), "Unavailable");
        assert!(p
            .question("Spending?".into(), QuestionMode::Local)
            .is_none());
    }
    #[::core::prelude::v1::test]
    fn stop_cleanup_does_not_require_loaded_currency() {
        let (h, e) = channel("g".into());
        let mut p = FinancePanel::new(h, "2026-11", || {});
        p.command(FinanceCommand::StopQuestion);
        let stop = e.try_recv().unwrap();
        assert!(matches!(
            stop.operation,
            FinanceOperation::Request(FinanceRequest::Command(CommandRequest {
                command: FinanceCommand::StopQuestion,
                ..
            }))
        ));
        e.complete(stop.ticket, Ok(json!({"stopped":false})))
            .unwrap();
        p.poll();
        assert!(p.status.contains("unconfirmed"));
        assert_eq!(p.revision, None);
    }
    #[::core::prelude::v1::test]
    fn native_confirm_is_explicit_and_stale_answers_are_dropped() {
        let (h, e) = channel("g".into());
        let mut p = FinancePanel::new(h, "2026-11", || {});
        p.accept(Purpose::Summary, summary("USD", false));
        p.review_muse("Spending?".into());
        assert!(e.try_recv().is_none());
        p.confirm_muse();
        let c = e.try_recv().unwrap();
        assert!(matches!(
            c.operation,
            FinanceOperation::Native(FinanceUiIntent::ConfirmQuestion(_))
        ));
        p.deactivate();
        e.complete(c.ticket, Ok(json!({"id":"one-use"}))).unwrap();
        p.poll();
        assert!(e.try_recv().is_none());
    }
    #[::core::prelude::v1::test]
    fn sample_has_no_provider_confirmation() {
        let (h, e) = channel("g".into());
        let mut p = FinancePanel::new(h, "2026-11", || {});
        p.sample = true;
        p.accept(Purpose::Summary, summary("USD", true));
        p.review_muse("Spending?".into());
        p.confirm_muse();
        assert!(e.try_recv().is_none());
        p.ask_local("Spending?".into());
        assert!(matches!(
            e.try_recv().unwrap().operation,
            FinanceOperation::Request(FinanceRequest::Question(QuestionRequest {
                mode: QuestionMode::Sample,
                ..
            }))
        ));
    }
}

/// Actual native handler facts. Root's common sequencer alone creates Observation.
#[derive(Clone, Debug)]
pub(crate) struct FinanceNativeInput {
    pub request: InputRequest,
    pub content_sha256: String,
    pub revision: u64,
    pub layout_epoch: u64,
    pub handler_observed: bool,
    pub update_painted: bool,
    pub visible: bool,
    pub focused: bool,
    pub editable: bool,
}
#[derive(Clone)]
enum FinanceMeasureKind {
    Input,
    Row {
        index: usize,
        id: String,
        merchant: String,
    },
    Summary,
}
// One bounded causal record. Invalidation alone never proves a mutation.
struct FinanceOwnInvalidation {
    ticket: FinanceTicket,
    baseline: u64,
    result: Option<u64>,
    held: Option<u64>,
    acknowledged: bool,
}
struct FinanceMeasuredElement {
    inner: AnyElement,
    owner: WeakEntity<FinancePanel>,
    kind: FinanceMeasureKind,
    view: ViewIdentity,
    action_id: Option<String>,
    revision: u64,
    query: String,
    ticket: Option<FinanceTicket>,
}
impl IntoElement for FinanceMeasuredElement {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}
impl Element for FinanceMeasuredElement {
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
        let mask = window.content_mask().bounds;
        let viewport = window.viewport_size();
        let raw = [
            f32::from(bounds.origin.x),
            f32::from(bounds.origin.y),
            f32::from(bounds.size.width),
            f32::from(bounds.size.height),
        ];
        let x = raw[0].max(f32::from(mask.origin.x)).max(0.);
        let y = raw[1].max(f32::from(mask.origin.y)).max(0.);
        let right = (raw[0] + raw[2])
            .min(f32::from(mask.origin.x + mask.size.width))
            .min(f32::from(viewport.width));
        let bottom = (raw[1] + raw[3])
            .min(f32::from(mask.origin.y + mask.size.height))
            .min(f32::from(viewport.height));
        let measured = [x, y, right - x, bottom - y];
        let visible = window.is_visible()
            && window.is_window_active()
            && measured.iter().all(|v| v.is_finite())
            && measured[2] > 0.
            && measured[3] > 0.;
        let wholly_visible = (x - raw[0]).abs() < 0.5
            && (y - raw[1]).abs() < 0.5
            && (measured[2] - raw[2]).abs() < 0.5
            && (measured[3] - raw[3]).abs() < 0.5;
        let _ = self.owner.update(cx, |panel, cx| {
            panel.measurement_painted(
                self.kind.clone(),
                self.view.clone(),
                self.action_id.clone(),
                self.revision,
                self.query.clone(),
                self.ticket.clone(),
                measured,
                visible,
                wholly_visible,
            );
            if matches!(self.kind,FinanceMeasureKind::Input) {
                // The inner native Input was painted above. Read that same
                // engine, and reject a changed route/action/focus or old frame.
                let observed=panel.inputs.as_ref().map(|inputs|(
                    inputs.query.read(cx).value().to_string(),
                    inputs.query.read(cx).focus_handle(cx).is_focused(window)
                ));
                if let (Some((text,focused)),Some(fact))=(observed,panel.measurement_input_fact.as_mut()) {
                    fact.observe_painted_update(&self.view,self.action_id.as_deref(),self.revision,
                        panel.measurement_layout_epoch,&text,visible&&wholly_visible&&panel.measurement_visible,focused);
                }
            }
        });
    }
}
impl FinancePanel {
    fn measurement_external_change(&mut self, reason: &'static str) {
        if !self.measurement_internal {
            if let Some(m) = self.measurement.as_mut() {
                if m.has_pending_action() {
                    m.fail(reason);
                }
            }
        }
    }
    fn measurement_hide(&mut self) {
        self.measurement_external_change("Finance hidden during pending action");
        self.measurement_visible = false;
        self.measurement_activity_paint = None;
        self.measurement_input_layout_epoch = 0;
        self.measurement_input_bounds = None;
        self.measurement_input_fact = None;
        self.measurement_own_invalidation = None;
        if let Some(m) = self.measurement.as_mut() {
            if !m.has_pending_action() && !m.failed() {
                let old = m.current_view();
                if let Some(epoch) = old.epoch.checked_add(1) {
                    let _ = m.rebind_view(ViewIdentity { id: old.id, epoch });
                } else {
                    m.fail("Finance view epoch exhausted");
                }
            }
        }
    }
    fn measurement_scope(&self) -> Result<FinanceScope, String> {
        let m = self
            .measurement
            .as_ref()
            .ok_or("Finance measurement not attached")?;
        Ok(FinanceScope {
            generation: self.service.generation().into(),
            view: m.current_view(),
            source_id: m.source_id().into(),
            revision: self.revision.ok_or("Finance scope not loaded")?,
            summary_ticket: self
                .measurement_summary_ticket
                .clone()
                .unwrap_or(FinanceTicket {
                    generation: self.service.generation().into(),
                    id: 0,
                }),
            month: self.month.clone(),
            currency: self.currency.clone(),
            query: self.query.clone(),
            protected_storage: self.snapshot["protectedStorage"] == true,
            sample: self.sample,
            unknown: self.closing.is_some()
                || matches!(
                    self.cleanup,
                    CleanupState::Unknown | CleanupState::Unconfirmed
                ),
        })
    }
    fn measurement_issued(&mut self, ticket: FinanceTicket, purpose: &Purpose) {
        let kind = match purpose {
            Purpose::Summary => Some(FinanceRequestKind::Summary),
            Purpose::Rows => Some(FinanceRequestKind::Rows),
            Purpose::Mutation => Some(FinanceRequestKind::Budget),
            _ => None,
        };
        if let (Some(kind), Some(m)) = (kind, self.measurement.as_mut()) {
            if m.has_pending_action() && !m.failed() {
                let accepted = m.issued(ticket.clone(), kind).is_ok();
                if accepted && kind == FinanceRequestKind::Budget {
                    self.measurement_own_invalidation = Some(FinanceOwnInvalidation {
                        ticket,
                        baseline: self.revision.unwrap_or(u64::MAX),
                        result: None,
                        held: None,
                        acknowledged: false,
                    });
                }
            }
        }
    }
    // True means preserve the ordinary external invalidation+refresh path.
    fn measurement_invalidation_is_external(&mut self, generation: &str, revision: &str) -> bool {
        let handled = (|| {
            if !self.measurement.as_ref().is_some_and(|m| !m.failed()) {
                return false;
            }
            let Some(record) = self.measurement_own_invalidation.as_mut() else {
                return false;
            };
            let Ok(revision_value) = revision.parse::<u64>() else {
                return false;
            };
            if generation != record.ticket.generation
                || revision_value.to_string() != revision
                || revision_value <= record.baseline
            {
                return false;
            }
            if record.held.is_some() || record.acknowledged {
                return false;
            }
            if let Some(result) = record.result {
                if revision_value != result {
                    return false;
                }
                record.acknowledged = true;
                return true;
            }
            // Across polls, an invalidation may precede its completion. Retain only one
            // while that exact current-epoch Budget ticket is actually still pending.
            let Some(pending) = self.pending.get(&record.ticket.id) else {
                return false;
            };
            if !matches!(pending.purpose, Purpose::Mutation)
                || pending.epoch != self.epoch
                || pending.local_epoch != 0
            {
                return false;
            }
            record.held = Some(revision_value);
            true
        })();
        if !handled {
            self.measurement_own_invalidation = None;
        }
        !handled
    }
    fn measurement_resolve_invalidation(&mut self, ticket: &FinanceTicket, revision: u64) {
        let valid = if let Some(record) = self.measurement_own_invalidation.as_mut() {
            if record.ticket != *ticket || revision <= record.baseline || record.result.is_some() {
                false
            } else {
                record.result = Some(revision);
                match record.held.take() {
                    Some(held) if held == revision => {
                        record.acknowledged = true;
                        true
                    }
                    Some(_) => false,
                    None => true,
                }
            }
        } else {
            false
        };
        if !valid {
            self.measurement_own_invalidation = None;
            if let Some(m) = self.measurement.as_mut() {
                m.fail("Finance invalidation differs from actual owned Budget result");
            }
        }
        // Caller is inside the ordinary accepted Mutation branch; its one refresh
        // always follows, including a mismatched held revision or rejected result.
    }
    fn measurement_clear_held_cache(&mut self) {
        if self
            .measurement_own_invalidation
            .as_ref()
            .is_some_and(|r| r.held.is_some())
        {
            self.snapshot = Value::Null;
            self.revision = None;
            self.rows.clear();
            self.total = 0;
            self.next_cursor = None;
        }
    }
    fn measurement_flush_failed_invalidation(&mut self) {
        if self.measurement.as_ref().is_some_and(|m| m.failed())
            && self
                .measurement_own_invalidation
                .as_ref()
                .is_some_and(|r| r.held.is_some())
        {
            self.measurement_clear_held_cache();
            self.measurement_own_invalidation = None;
            // Restore the existing invalidation refresh after unknown/error/deadline.
            // A closing/hidden owner instead retains its ordinary invalidated cache and
            // existing close/drain rules; no new source work is admitted there.
            if self.closing.is_none() && self.measurement_visible {
                self.refresh();
            }
        }
    }

    fn measurement_completed(&mut self, ticket: FinanceTicket, purpose: &Purpose, value: &Value) {
        if matches!(purpose, Purpose::Summary)
            && value["summary"]["month"].as_str() == Some(self.month.as_str())
            && value["summary"]["currency"].as_str() == Some(self.currency.as_str())
            && value["sample"].as_bool() == Some(self.sample)
        {
            self.measurement_summary_ticket = Some(ticket.clone());
        }
        if matches!(purpose, Purpose::Rows) && value["revision"].as_u64() == self.revision {
            self.measurement_page_ticket = Some(ticket.clone());
        }
        if !self
            .measurement
            .as_ref()
            .is_some_and(|m| m.has_pending_action() && !m.failed())
        {
            return;
        }
        // Summary arrives after ordinary refresh has cleared the old snapshot. Its
        // actual response supplies revision/protection, under the pending epoch guard.
        let scope = if matches!(purpose, Purpose::Summary) {
            let m = self.measurement.as_ref().unwrap();
            Ok(FinanceScope {
                generation: self.service.generation().into(),
                view: m.current_view(),
                source_id: m.source_id().into(),
                revision: value["revision"].as_u64().unwrap_or(u64::MAX),
                summary_ticket: ticket.clone(),
                month: self.month.clone(),
                currency: self.currency.clone(),
                query: self.query.clone(),
                protected_storage: value["protectedStorage"] == true,
                sample: self.sample,
                unknown: self.closing.is_some()
                    || matches!(
                        self.cleanup,
                        CleanupState::Unknown | CleanupState::Unconfirmed
                    ),
            })
        } else {
            self.measurement_scope()
        };
        let Ok(scope) = scope else {
            if let Some(m) = self.measurement.as_mut() {
                m.fail("Finance reply scope unavailable");
            }
            return;
        };
        let m = self.measurement.as_mut().unwrap();
        let result = match purpose {
            Purpose::Summary => m.summary(ticket.clone(), value, scope, self.measurement_now),
            Purpose::Rows => m.rows(ticket.clone(), value, scope, self.measurement_now),
            Purpose::Mutation => m.mutation(ticket.clone(), value, scope, self.measurement_now),
            _ => return,
        };
        if let Ok(effect) = result {
            if matches!(purpose, Purpose::Mutation) {
                self.measurement_resolve_invalidation(
                    &ticket,
                    value["revision"].as_u64().unwrap_or(u64::MAX),
                );
            }
            self.measurement_effect = Some(effect);
        } else if matches!(purpose, Purpose::Mutation) {
            self.measurement_own_invalidation = None;
        }
    }
    pub(crate) fn measurement_v3_attach_prepared(
        panel: &Entity<Self>,
        preparation: &crate::measurement_work_finance_preparation::WorkFinancePreparation,
        plan: &crate::continuation_measurement_contract::ValidatedMeasurementPlan,
        binding: ReceiptBinding,
        cx: &mut App,
    ) -> Result<(), String> {
        if plan.profile_id() != "work-finance-active120"
            || binding.target != "native"
            || binding.session_id != plan.binding.session_id
            || binding.plan_sha256 != plan.plan_sha256()
            || preparation.plan_sha256() != plan.plan_sha256()
        {
            return Err("Finance preparation belongs to another workload".into());
        }
        let view_id = format!("finance-{}", panel.entity_id());
        panel.update(cx, |panel, _| {
            let generation = panel.service.generation();
            let summary = panel.measurement_summary_ticket.as_ref();
            let rows = panel.measurement_page_ticket.as_ref();
            if generation != binding.owner.generation
                || ![summary, rows].into_iter().all(|ticket| {
                    ticket.is_some_and(|ticket| ticket.id > 0 && ticket.generation == generation)
                })
                || !panel.query.is_empty()
                || panel.account_id.is_some()
                || panel.month != "2026-11"
                || panel.currency != "USD"
                || panel.total != 25000
                || panel.rows.is_empty()
            {
                return Err("Finance needs current summary and transaction receipts".into());
            }
            let namespace = panel.service.namespace().ok_or("Finance service is busy")?;
            let source = preparation.finance_binding(format!("finance-{generation}-{namespace}"));
            if source.preparation_sha256 != plan.preparation_sha256()
                || Some(source.baseline_revision) != panel.revision
            {
                return Err("Prepared Finance revision differs from the open store".into());
            }
            let view = ViewIdentity { id: view_id, epoch: panel.epoch };
            panel.measurement_v3_attach(binding, source, view)
        })
    }
    pub(crate) fn measurement_v3_attach(
        &mut self,
        binding: ReceiptBinding,
        source: FinanceSourceBinding,
        view: ViewIdentity,
    ) -> Result<(), String> {
        if self.measurement.is_some()
            || !self.pending.is_empty()
            || !self.has_current_scope()
            || self.sample
            || self.snapshot["protectedStorage"] != true
        {
            return Err("Finance source owner not ready for attachment".into());
        }
        let m = FinanceMeasurement::new(binding, source, view).map_err(|e| e.to_string())?;
        m.validate_snapshot(&self.snapshot)
            .map_err(|e| e.to_string())?;
        self.measurement = Some(m);
        Ok(())
    }
    fn measurement_apply(&mut self, effect: &FinanceEffect) -> Result<(), String> {
        self.measurement_internal = true;
        let result = (|| {
            match effect {
                FinanceEffect::Scope { query } => {
                    self.tab = FinanceTab::Transactions;
                    self.set_scope("2026-11".into(), "USD".into(), query.clone(), None);
                }
                FinanceEffect::NextPage { cursor, revision } => {
                    if self.next_cursor.as_ref() != Some(cursor) || self.revision != Some(*revision)
                    {
                        if let Some(m) = self.measurement.as_mut() {
                            m.fail("Finance cursor replaced before dispatch");
                        }
                        return Err("Finance current cursor changed".into());
                    }
                    self.load_rows(true);
                }
                FinanceEffect::Budget {
                    revision,
                    amount_minor,
                } => {
                    if self.revision != Some(*revision) {
                        return Err("Finance budget baseline changed".into());
                    }
                    self.tab = FinanceTab::Budgets;
                    self.command(FinanceCommand::Budget {
                        currency: "USD".into(),
                        category: "Measurement".into(),
                        amount_minor: *amount_minor,
                    });
                }
                FinanceEffect::Overview => self.tab = FinanceTab::Overview,
                FinanceEffect::Scroll { local_index } => self
                    .measurement_scroll
                    .scroll_to_item(*local_index, ScrollStrategy::Center),
                _ => {}
            }
            Ok(())
        })();
        self.measurement_internal = false;
        result
    }
    pub(crate) fn measurement_v3_start(
        &mut self,
        action: &MeasurementAction,
        now_ms: u64,
    ) -> Result<FinanceEffect, String> {
        self.measurement_now = now_ms;
        let scope = self.measurement_scope()?;
        if matches!(
            action.operation,
            crate::continuation_measurement_contract::MeasurementOperation::FinanceSummary
        ) {
            if scope.summary_ticket.id == 0 {
                return Err("Finance actual summary ticket missing".into());
            }
            self.measurement
                .as_ref()
                .unwrap()
                .validate_snapshot(&self.snapshot)
                .map_err(|e| e.to_string())?;
        }
        let effect = self
            .measurement
            .as_mut()
            .ok_or("Finance measurement not attached")?
            .begin(action, scope, now_ms)
            .map_err(|e| e.to_string())?;
        if let FinanceEffect::Input(request) = &effect {
            self.measurement_input_request = Some(request.clone());
            self.measurement_input_fact = None;
            self.measurement_input_captured = false;
            self.measurement_input_bounds = None;
        }
        self.measurement_apply(&effect)?;
        Ok(effect)
    }
    pub(crate) fn measurement_v3_input(
        &mut self,
        value: InputReceipt,
        now_ms: u64,
    ) -> Result<FinanceEffect, String> {
        self.measurement_now = now_ms;
        let scope = self.measurement_scope()?;
        let effect = self
            .measurement
            .as_mut()
            .ok_or("Finance measurement not attached")?
            .input(value, scope, now_ms)
            .map_err(|e| e.to_string())?;
        self.measurement_input_request = None;
        self.measurement_apply(&effect)?;
        Ok(effect)
    }
    pub(crate) fn measurement_v3_advance(&mut self, now_ms: u64) -> Result<FinanceEffect, String> {
        self.measurement_now = now_ms;
        self.poll();
        let tick = self
            .measurement
            .as_mut()
            .ok_or("Finance measurement not attached")?
            .tick(now_ms);
        if let Err(error) = tick {
            self.measurement_flush_failed_invalidation();
            return Err(error.to_string());
        }
        let effect = self
            .measurement_effect
            .take()
            .unwrap_or(FinanceEffect::Pending);
        self.measurement_apply(&effect)?;
        Ok(effect)
    }
    /// Called by the private prepared consumer with the current fixed ledger action.
    pub(crate) fn measurement_v3_action(
        &mut self,
        action: &MeasurementAction,
        now_ms: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<FinanceEffect, String> {
        let same = self
            .measurement
            .as_ref()
            .is_some_and(|m| m.active_id() == Some(action.id.as_str()));
        let effect = if same {
            self.measurement_v3_advance(now_ms)?
        } else {
            if !self.pending.is_empty() || !self.has_current_scope() {
                return Ok(FinanceEffect::Pending);
            }
            self.measurement_v3_start(action, now_ms)?
        };
        if matches!(effect, FinanceEffect::Input(_)) {
            let input = self
                .inputs
                .as_ref()
                .ok_or("Finance query input not initialized")?
                .query
                .clone();
            input.update(cx, |input, cx| input.focus(window, cx));
        }
        cx.notify();
        Ok(effect)
    }
    pub(crate) fn measurement_v3_take_input(&mut self) -> Option<FinanceNativeInput> {
        if self.measurement_input_fact.as_ref().is_some_and(|fact|fact.update_painted) {
            self.measurement_input_fact.take()
        } else { None }
    }
    fn measurement_native_change(&mut self, text: &str, focused: bool, window_visible: bool) {
        let (Some(request), Some(m)) = (
            self.measurement_input_request.clone(),
            self.measurement.as_mut(),
        ) else {
            return;
        };
        if m.failed() || !m.has_pending_action() {
            return;
        }
        let expected = m.expected_input_text() == Some(text);
        if self.measurement_input_captured {
            if !expected {
                m.fail("Finance text changed after admitted handler");
            }
            return;
        }
        if !expected {
            return;
        }
        let visible =
            self.measurement_visible && window_visible && self.measurement_input_bounds.is_some();
        let editable = self.closing.is_none() && !self.scope_dirty;
        if !visible || !focused || !editable {
            m.fail("Finance input hidden or unfocused");
            return;
        }
        self.measurement_input_captured = true;
        self.measurement_input_fact = Some(FinanceNativeInput {
            request,
            content_sha256: {
                use sha2::{Digest, Sha256};
                format!("{:x}", Sha256::digest(text.as_bytes()))
            },
            revision: self.revision.unwrap_or(u64::MAX),
            layout_epoch: self.measurement_layout_epoch,
            handler_observed: true,
            update_painted: false,
            visible,
            focused,
            editable,
        });
    }
    fn measurement_wrap(
        &self,
        inner: AnyElement,
        owner: WeakEntity<Self>,
        kind: FinanceMeasureKind,
    ) -> AnyElement {
        let Some(m) = &self.measurement else {
            return inner;
        };
        let ticket = if matches!(kind, FinanceMeasureKind::Row { .. }) {
            self.measurement_page_ticket.clone()
        } else {
            self.measurement_summary_ticket.clone()
        };
        FinanceMeasuredElement {
            inner,
            owner,
            kind,
            view: m.current_view(),
            action_id: m.active_id().map(str::to_owned),
            revision: self.revision.unwrap_or(u64::MAX),
            query: self.query.clone(),
            ticket,
        }
        .into_any_element()
    }
    #[allow(clippy::too_many_arguments)]
    fn measurement_painted(
        &mut self,
        kind: FinanceMeasureKind,
        view: ViewIdentity,
        action_id: Option<String>,
        revision: u64,
        query: String,
        ticket: Option<FinanceTicket>,
        bounds: [f32; 4],
        visible: bool,
        wholly_visible: bool,
    ) {
        let Some(m) = self.measurement.as_ref() else {
            return;
        };
        if m.failed() || m.current_view() != view {
            return;
        }
        let Some(epoch) = self.measurement_layout_epoch.checked_add(1) else {
            self.measurement
                .as_mut()
                .unwrap()
                .fail("Finance layout epoch exhausted");
            return;
        };
        self.measurement_layout_epoch = epoch;
        if matches!(kind, FinanceMeasureKind::Input) {
            self.measurement_input_bounds = if visible && wholly_visible && self.measurement_visible {
                Some(bounds)
            } else {
                None
            };
            self.measurement_input_layout_epoch = if self.measurement_input_bounds.is_some() { epoch } else { 0 };
            if self.measurement_input_bounds.is_some() {
                self.measurement.as_mut().unwrap().input_ready_layout(&view,epoch);
            }
            return;
        }
        if m.active_id() != action_id.as_deref() {
            return;
        }
        if let FinanceMeasureKind::Row {
            index,
            id,
            merchant,
        } = &kind
        {
            let admitted = m.admits_row_layout(*index, id, merchant);
            if m.wants_layout() && self.measurement_row_diagnostic_action != action_id {
                self.measurement_row_diagnostic_action.clone_from(&action_id);
                eprintln!("measurement-finance: first row paint index={index} bounds={bounds:?} visible={visible} whole={wholly_visible} admitted={admitted} has_ticket={}", ticket.is_some());
            }
            if !admitted || !wholly_visible {
                return;
            }
        }
        if !visible || !self.measurement_visible {
            return;
        }
        let (Some(action_id), Some(source_ticket)) = (action_id, ticket) else {
            return;
        };
        let pane = match self.tab {
            FinanceTab::Transactions => FinancePane::Transactions,
            FinanceTab::Budgets => FinancePane::Budgets,
            FinanceTab::Overview => FinancePane::Overview,
            _ => return,
        };
        let (target_id, merchant, local_index) = match kind {
            FinanceMeasureKind::Row {
                index,
                id,
                merchant,
            } => (Some(id), Some(merchant), Some(index)),
            _ => (None, None, None),
        };
        let value = FinanceLayout {
            view,
            action_id,
            source_id: m.source_id().into(),
            revision,
            epoch,
            pane,
            query,
            source_ticket,
            target_id,
            merchant,
            local_index,
            visible: visible && self.measurement_visible,
            clipped: !visible,
            focused: visible,
            bounds,
        };
        if self.measurement.as_ref().unwrap().admits_activity_layout(&value) {
            self.measurement_activity_paint = Some(value);
            return;
        }
        if !self.measurement.as_ref().unwrap().wants_layout() { return; }
        if let Ok(effect) = self
            .measurement
            .as_mut()
            .unwrap()
            .layout(value, self.measurement_now)
        {
            if matches!(effect, FinanceEffect::Complete(_)) {
                self.measurement_effect = Some(effect);
            }
        }
    }
}
#[cfg(test)]
#[path = "continuation_measurement_finance_tests.rs"]
mod measurement_tests;
