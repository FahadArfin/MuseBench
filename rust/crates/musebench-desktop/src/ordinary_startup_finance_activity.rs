use super::{finance_text, FinanceBrowse, OrdinaryStartupView};
use crate::accessibility::DirectButtonActivation;
use gpui_kit::{
    component::{
        button::Button,
        input::{Input, InputEvent, InputState},
    },
    *,
};
use musebench_platform::ordinary_profile::FinancePublicationError;
use serde_json::{json, Value};
use std::sync::Arc;
#[path = "ordinary_startup_finance_detail.rs"]
mod detail;
#[path = "ordinary_startup_finance_recurring.rs"]
mod recurring;
#[path = "ordinary_startup_finance_presets.rs"]
mod presets;
pub(super) use presets::FilterPreset;

// Shared by filtered activity and disconnected statements. Balances and
// pending activity have different scopes from posted income and spending.
pub(super) fn currency_activity_text(row: &Value) -> String {
    let count = row["transactionCount"].as_u64().unwrap_or_default();
    let pending = row["pendingCount"].as_u64().unwrap_or_default();
    let transfers = row["transferCount"].as_u64().unwrap_or_default();
    let mut parts = vec![format!(
        "{} · {count} transaction{}",
        row["currency"].as_str().unwrap_or(""),
        if count == 1 { "" } else { "s" }
    )];
    let amount = |key: &str| row[key].as_str().unwrap_or("Unavailable");
    if count > pending + transfers {
        parts.push(format!(
            "Posted income {} · Spending {} · Cash flow {}",
            amount("income"),
            amount("spending"),
            amount("cashFlow")
        ));
    }
    if transfers > 0 {
        parts.push(format!(
            "Transfers sent {} · Received {}",
            amount("sent"),
            amount("received")
        ));
    }
    if pending > 0 {
        parts.push(format!(
            "{pending} pending · Net outflow {}",
            amount("pending")
        ));
    }
    parts.join(" · ")
}

struct Filters {
    query: Entity<InputState>,
    minimum: Entity<InputState>,
    maximum: Entity<InputState>,
    currency: Entity<InputState>,
    month: Entity<InputState>,
    start: Entity<InputState>,
    end: Entity<InputState>,
    account: String,
    flow: &'static str,
    status: &'static str,
    sort: &'static str,
    focus: Option<Value>,
    matching: Option<&'static str>,
    _changes: Vec<Subscription>,
}
#[derive(Default)]
pub(super) struct Activity {
    form: Option<Filters>,
    page: Option<Value>,
    detail: Option<Value>,
    offset: usize,
    currency_offset: usize,
    message: String,
    message_dismissible: bool,
    pub(super) import_receipt: Option<String>,
    monthly: bool,
    archive: bool,
    archive_stale: bool,
    archive_previous_account: Option<Value>,
    reading: bool,
    pending_query: bool,
    retired_account: Option<Value>,
    debounce: Option<Task<()>>,
    debounce_owner: Option<Arc<()>>,
}

#[derive(Clone, Copy, PartialEq)]
enum Page {
    First,
    Current,
    Previous,
    Next,
    Last,
}

impl Page {
    // The same offsets drive both the visible controls and the requested page.
    // Navigation must never reuse offsets from a different filter or ledger.
    fn offset_key(self) -> Option<&'static str> {
        match self {
            Self::First | Self::Previous => Some("previousOffset"),
            Self::Next | Self::Last => Some("nextOffset"),
            Self::Current => None,
        }
    }

    fn requested_offset(
        self,
        current: usize,
        page: Option<&Value>,
        filter: &Value,
        source: ActivitySource,
    ) -> Option<usize> {
        match self {
            Self::First => Some(0),
            Self::Current => Some(current),
            Self::Previous | Self::Next | Self::Last => {
                let page = page.filter(|p| p["filter"] == *filter && source.matches(p))?;
                let key = match self {
                    Self::Previous => "previousOffset",
                    Self::Next => "nextOffset",
                    Self::Last => "lastOffset",
                    _ => unreachable!(),
                };
                usize::try_from(page[key].as_u64()?).ok()
            }
        }
    }

    fn available(self, page: &Value) -> bool {
        self.offset_key().is_some_and(|key| page[key].is_u64())
    }
}

// A completion belongs to the exact ledger and filter that requested it.
fn activity_completion_matches(
    current_source: Option<ActivitySource>, current_filter: Option<&Value>,
    requested_source: ActivitySource, requested_filter: &Value,
) -> bool {
    current_source == Some(requested_source) && current_filter == Some(requested_filter)
}

enum InitialScope {
    Imported(String),
    List(Option<Value>),
    Transfers,
    Archive(Option<Value>),
}

#[derive(Clone, Copy, PartialEq)]
enum ActivitySource {
    Ledger(i64),
    Archive,
}

// The account and date controls are displayed against a specific editor and
// ledger scope. An activation queued from an older frame must not change the
// current form or use a newly selected account as its destination.
#[derive(Clone)]
struct ActivityScope {
    generation: u64,
    source: ActivitySource,
    editor: EntityId,
    monthly: bool,
    account: String,
    currency: String,
    focus: Option<Value>,
}

impl ActivityScope {
    fn current(&self, view: &FinanceBrowse, cx: &App) -> bool {
        view.generation == self.generation
            && view.activity_source() == Some(self.source)
            && view.activity.monthly == self.monthly
            && view.activity.form.as_ref().is_some_and(|form| {
                form.query.entity_id() == self.editor && form.focus == self.focus
                    && form.account == self.account
                    && form.currency.read(cx).value().trim().to_ascii_uppercase() == self.currency
            })
    }
}

fn archive_account_unchanged(previous:Option<&Value>, id:&str, rows:&Value) -> bool {
    id.is_empty() || previous.is_some_and(|old| rows.as_array().is_some_and(|rows| {
        rows.iter().filter(|row|row["id"]==id).count()==1 && rows.iter().any(|row|row==old && row["id"]==id)
    }))
}

impl ActivitySource {
    fn matches(self, page: &Value) -> bool {
        match self {
            Self::Ledger(revision) => page["archived"] == false && page["revision"] == revision,
            Self::Archive => page["archived"] == true && page["revision"].is_null(),
        }
    }
}

impl Activity {
    pub(super) fn retire_reader(&mut self, state: Option<&Value>) {
        // Keep ordinary search fields for an explicit new read. Report and
        // archive views have independent revision-bound authority.
        if self.archive || self.form.as_ref().is_some_and(|form| form.focus.is_some()) {
            *self = Self::default();
            return;
        }
        self.page = None;
        self.detail = None;
        self.offset = 0;
        self.currency_offset = 0;
        self.import_receipt = None;
        self.debounce = None;
        self.pending_query = false;
        self.reading = false;
        if let Some(form) = self.form.as_ref() {
            if let Some(state) = state {
                self.retired_account = state["accounts"].as_array().and_then(|rows| rows.iter().find(|row| row["id"] == form.account)).cloned();
            }
            self.message = "Review the filters and load transactions again.".into();
            self.message_dismissible = false;
        }
    }
    pub(super) fn restore_reader_scope(&mut self, state: &Value) {
        let expected = self.retired_account.take();
        if let Some(form) = self.form.as_mut() {
            if !form.account.is_empty() && !expected.is_some_and(|expected| {
                state["accounts"].as_array().is_some_and(|rows| rows.iter().any(|row| row == &expected))
            }) {
                form.account.clear();
                self.message = "The previous account changed. Select an account and load transactions again.".into();
            }
        }
    }
    pub(super) fn csv_scope_account(&self) -> Option<&str> {
        self.form.as_ref().map(|form| form.account.as_str())
    }
    pub(super) fn csv_scope_currency(&self, cx: &App) -> Option<String> {
        let form = self.form.as_ref()?;
        let code = form.currency.read(cx).value().trim().to_ascii_uppercase();
        musebench_core::finance::ordinary_amount::OrdinaryCurrency::for_code(&code)?;
        Some(code)
    }
    pub(super) fn reading(&self) -> bool {
        self.reading && self.opened()
    }
    pub(super) fn opened(&self) -> bool {
        self.form.is_some()
    }
    pub(super) fn archived(&self) -> bool {
        self.archive && self.opened()
    }
}
impl FinanceBrowse {
    pub(super) fn activity_questions_ready(&self, cx: &Context<OrdinaryStartupView>) -> bool {
        // A pending search must be able to acquire the reader after its debounce.
        self.activity.opened() && !self.activity.archive && self.activity.detail.is_none()
            && !self.activity.pending_query && !self.activity.reading()
            && self.activity.page.as_ref().is_some_and(|page| {
                self.activity_filter(cx).as_ref() == Some(&page["filter"])
            })
    }
    pub(super) fn monthly_list(&self) -> bool {
        self.activity.monthly && !self.activity.archive && self.activity.detail.is_none()
            && self.activity.form.as_ref().is_some_and(|form| form.focus.is_none())
            && self.table.is_none()
    }

    // Keep a regular transaction search when moving between dashboard periods.
    // Report drill-downs and disconnected statements have their own fixed scope.
    pub(super) fn change_period(
        &mut self,
        month: Option<String>,
        currency: Option<String>,
        w: &mut Window,
        cx: &mut Context<OrdinaryStartupView>,
    ) {
        if self.busy || self.requires_reopen || self.reader_stale || self.muse.picking() || self.csv.active()
            || self.example.is_some() || self.correction.active()
        {
            return;
        }
        let activity = if self.activity.opened() {
            if !self.monthly_list() {
                return;
            }
            let Some(ActivitySource::Ledger(revision)) = self.activity_source() else { return; };
            let Some(form) = self.activity.form.as_ref() else { return; };
            if [&form.query, &form.minimum, &form.maximum].into_iter()
                .any(|input| input.update(cx, |field, cx| field.marked_text_range(w, cx).is_some()))
            {
                return;
            }
            if let Some(value) = month.as_ref() {
                form.month.update(cx, |field, cx| field.set_value(value.clone(), w, cx));
            }
            if let Some(value) = currency.as_ref() {
                form.currency.update(cx, |field, cx| field.set_value(value.clone(), w, cx));
            }
            self.activity.debounce = None;
            self.activity.pending_query = false;
            self.activity.page = None;
            self.activity.offset = 0;
            self.activity.currency_offset = 0;
            self.activity.message.clear();
            self.activity.import_receipt = None;
            let Some(filter) = self.activity_filter(cx) else { return; };
            Some((revision, filter))
        } else {
            None
        };
        if let Some(month) = month {
            self.month = month;
        }
        if let Some(currency) = currency {
            self.currency = Some(currency);
            self.insights = Default::default();
        }
        self.period = Default::default();
        self.request_dashboard(activity, cx);
    }

    pub(super) fn finish_period_activity(
        &mut self,
        revision: i64,
        filter: Value,
        result: std::result::Result<Option<Value>, FinancePublicationError>,
        cx: &Context<OrdinaryStartupView>,
    ) {
        let source = ActivitySource::Ledger(revision);
        if !self.monthly_list() {
            return;
        }
        if self.activity_source() != Some(source) {
            let accounts = self.state.as_ref().and_then(|state| state["accounts"].as_array());
            if let Some(form) = self.activity.form.as_mut() {
                if !accounts.is_some_and(|rows| rows.iter().any(|a| a["id"] == form.account)) {
                    form.account.clear();
                }
            }
            self.activity.message = "The ledger changed. Check the filters and load transactions again.".into();
            self.activity.message_dismissible = false;
            return;
        }
        if self.activity_filter(cx).as_ref() != Some(&filter) {
            self.activity.message = "The filters changed while loading the selected period. Load transactions again to apply them.".into();
            self.activity.message_dismissible = false;
            return;
        }
        self.accept_activity_page(source, filter, 0, result);
    }

    fn activity_source(&self) -> Option<ActivitySource> {
        if self.activity.archive {
            return self
                .table
                .as_ref()?
                .archived()
                .then_some(ActivitySource::Archive);
        }
        Some(ActivitySource::Ledger(
            self.state.as_ref()?["revision"].as_i64()?,
        ))
    }

    pub(super) fn open_statement_activity(
        &mut self,
        code: String,
        account: String,
        w: &mut Window,
        cx: &mut Context<OrdinaryStartupView>,
    ) {
        if self.table.as_ref().is_some_and(|table| table.archived()) {
            self.begin_activity(false, code, account, InitialScope::Archive(None), w, cx);
        }
    }

    pub(super) fn open_statement_entry(
        &mut self,
        row: &Value,
        w: &mut Window,
        cx: &mut Context<OrdinaryStartupView>,
    ) {
        if !self.table.as_ref().is_some_and(|table| table.archived()) {
            return;
        }
        let (Some(id), Some(code), Some(account)) = (
            row["id"].as_str(),
            row["currency"].as_str(),
            row["accountId"].as_str(),
        ) else {
            return;
        };
        let kind = match (row["flow"].as_str(), row["pending"].as_bool()) {
            (Some("transfer"), Some(false)) if row["amountMinor"] != 0 => "transfers",
            (Some("refund"), Some(false)) => "refunds",
            _ => "history",
        };
        let detail = json!({"slot":0,"id":id,"kind":kind,"offset":0,"direct":true});
        self.begin_activity(
            false,
            code.to_owned(),
            account.to_owned(),
            InitialScope::Archive(Some(detail)),
            w,
            cx,
        );
    }

    // An import opened over a list must not let a scheduled search borrow the
    // ledger while the file chooser or preview holds it.
    pub(super) fn pause_for_csv(&mut self, w:&mut Window, cx:&mut Context<OrdinaryStartupView>)->bool {
        if self.activity.archive || self.activity.detail.is_some() || self.activity.reading {
            return false;
        }
        if let Some(f)=&self.activity.form {
            if [&f.query, &f.minimum, &f.maximum, &f.month, &f.currency, &f.start, &f.end].into_iter()
                .any(|field| field.update(cx,|input,cx|input.marked_text_range(w,cx).is_some())) {
                return false;
            }
        }
        self.activity.debounce=None;
        self.activity.pending_query=false;
        true
    }

    pub(super) fn resume_after_csv(&mut self,w:&mut Window,cx:&mut Context<OrdinaryStartupView>) {
        if !self.activity.opened() {return;}
        // An edit just before opening the importer may not have run yet.
        let page=if self.current_activity_page(cx).is_some() {Page::Current} else {Page::First};
        self.load_activity(page,w,cx);
    }

    pub(super) fn open_imported_transactions(&mut self,w:&mut Window,cx:&mut Context<OrdinaryStartupView>) {
        let filters=self.activity.form.as_ref().filter(|_|self.monthly_list())
            .map(|form|(form.query.read(cx).value().to_string(),form.account.clone()));
        let code = self.currency.clone().unwrap_or_default();
        let (query, account) = import_filters(filters, self.state.as_ref(), &code);
        self.activity=Default::default();
        self.table=None;
        self.begin_activity(true,code,account,
            InitialScope::Imported(query),w,cx);
    }

    pub(super) fn open_activity(
        &mut self,
        monthly: bool,
        w: &mut Window,
        cx: &mut Context<OrdinaryStartupView>,
    ) {
        let currency = if monthly { self.currency.clone() } else { None };
        self.open_scoped_activity(
            monthly,
            currency.unwrap_or_default(),
            String::new(),
            None,
            w,
            cx,
        );
    }

    pub(super) fn open_scoped_activity(
        &mut self,
        monthly: bool,
        code: String,
        account: String,
        focus: Option<Value>,
        w: &mut Window,
        cx: &mut Context<OrdinaryStartupView>,
    ) {
        self.begin_activity(monthly, code, account, InitialScope::List(focus), w, cx);
    }

    pub(super) fn compare_transfers(
        &mut self,
        w: &mut Window,
        cx: &mut Context<OrdinaryStartupView>,
    ) {
        self.begin_activity(
            false,
            String::new(),
            String::new(),
            InitialScope::Transfers,
            w,
            cx,
        );
    }

    fn begin_activity(
        &mut self,
        monthly: bool,
        code: String,
        account: String,
        initial: InitialScope,
        w: &mut Window,
        cx: &mut Context<OrdinaryStartupView>,
    ) {
        let archive = matches!(initial, InitialScope::Archive(_));
        if self.busy || self.requires_reopen || self.csv.active() || !archive && self.state.is_none() {
            return;
        }
        let mut detail = None;
        let mut initial_query = String::new();
        let (flow, status, focus) = match initial {
            InitialScope::Imported(value) => {
                initial_query=value;
                ("", "all", None)
            }
            InitialScope::Transfers => ("transfer", "posted", None),
            InitialScope::Archive(entry) => {
                detail = entry;
                ("", "all", None)
            }
            InitialScope::List(None) => ("", "all", None),
            InitialScope::List(Some(view)) => {
                let flow = if matches!(view["kind"].as_str(), Some("category" | "monthlyIncome"
                    | "monthlySpending" | "monthlyCashFlow" | "monthlyPending")) {
                    ""
                } else {
                    "expense"
                };
                let status = if matches!(view["kind"].as_str(), Some("pendingEstimate" | "monthlyPending")) {
                    "pending"
                } else {
                    "posted"
                };
                (flow, status, Some(view))
            }
        };
        let mut field = |hint| cx.new(|cx| InputState::new(w, cx).placeholder(hint));
        let query = field("Merchant or category");
        let minimum = field("Minimum amount");
        let maximum = field("Maximum amount");
        let currency = field("Currency (USD)");
        let month = field("Month (YYYY-MM)");
        let start = field("From YYYY-MM-DD");
        let end = field("Through YYYY-MM-DD");
        if !initial_query.is_empty() {
            query.update(cx, |field,cx| field.set_value(initial_query,w,cx));
        }
        currency.update(cx, |field, cx| field.set_value(code, w, cx));
        if monthly {
            month.update(cx, |field, cx| field.set_value(self.month.clone(), w, cx));
        }
        let changes = activity_subscriptions(
            [&query, &minimum, &maximum, &currency, &month, &start, &end], monthly, w, cx,
        );
        self.activity = Activity {
            monthly,
            archive,
            detail,
            form: Some(Filters {
                query,
                minimum,
                maximum,
                currency,
                month,
                start,
                end,
                account,
                flow,
                status,
                sort: "newest",
                focus,
                matching: None,
                _changes: changes,
            }),
            ..Default::default()
        };
        self.load_activity(Page::First, w, cx);
    }

    fn activity_scope(&self, form: &Filters, cx: &App) -> Option<ActivityScope> {
        Some(ActivityScope {
            generation: self.generation,
            source: self.activity_source()?,
            editor: form.query.entity_id(),
            monthly: self.activity.monthly,
            account: form.account.clone(),
            currency: form.currency.read(cx).value().trim().to_ascii_uppercase(),
            focus: form.focus.clone(),
        })
    }

    fn select_activity_account(
        &mut self, scope: &ActivityScope, target: Option<(&str, &str, &str)>,
        w: &mut Window, cx: &mut Context<OrdinaryStartupView>,
    ) {
        if (self.busy && !self.activity.reading) || self.requires_reopen || self.csv.active()
            || self.modal_active() || self.example.is_some() || self.activity.detail.is_some()
            || scope.focus.is_some() || !scope.current(self, cx)
        {
            return;
        }
        let account = match target {
            Some((id, name, currency)) => {
                if !self.activity_accounts().is_some_and(|rows| rows.iter().any(|row|
                    row["id"] == id && row["name"] == name && row["currency"] == currency))
                {
                    return;
                }
                id
            }
            None => "",
        };
        if let Some(form) = self.activity.form.as_mut() {
            form.account = account.to_owned();
        }
        self.search_activity(w, cx);
    }

    // A selected month needs one currency for its dashboard controls. Preserve
    // an explicit activity currency; otherwise use the selected account's
    // currency or the dashboard currency and show that choice on the button.
    fn date_switch_currency(&self, form: &Filters, cx: &App) -> Option<String> {
        let code = form.currency.read(cx).value().trim().to_ascii_uppercase();
        if !code.is_empty() {
            musebench_core::finance::ordinary_amount::OrdinaryCurrency::for_code(&code)?;
            return Some(code);
        }
        let code = if form.account.is_empty() {
            self.currency.as_deref().unwrap_or("USD")
        } else {
            self.activity_accounts()?.iter()
                .find(|row| row["id"] == form.account)?["currency"].as_str()?
        };
        musebench_core::finance::ordinary_amount::OrdinaryCurrency::for_code(code)?;
        Some(code.to_owned())
    }

    fn switch_activity_dates(
        &mut self, scope: &ActivityScope, month_currency: Option<&str>, w: &mut Window,
        cx: &mut Context<OrdinaryStartupView>,
    ) {
        if self.busy || self.requires_reopen || self.csv.active() || self.example.is_some()
            || self.modal_active() || self.correction.active() || self.owner.is_none()
            || self.activity.archive || self.activity.detail.is_some()
            || scope.focus.is_some() || !scope.current(self, cx)
        {
            return;
        }
        let Some(form) = self.activity.form.as_ref() else { return };
        if [&form.query, &form.minimum, &form.maximum, &form.currency, &form.month, &form.start, &form.end]
            .into_iter().any(|field| field.update(cx, |input, cx| input.marked_text_range(w, cx).is_some()))
        {
            return;
        }
        if !form.account.is_empty() && !self.activity_accounts().is_some_and(|rows|
            rows.iter().any(|row| row["id"] == form.account))
        {
            self.activity.message = "The selected account changed. Refresh or reset filters before switching dates.".into();
            self.activity.message_dismissible = false;
            cx.notify();
            return;
        }
        let monthly = !scope.monthly;
        let code = if monthly {
            let Some(code) = self.date_switch_currency(form, cx) else {
                self.activity.message = "Choose a supported three-letter currency before switching to the selected month.".into();
                self.activity.message_dismissible = true;
                cx.notify();
                return;
            };
            if Some(code.as_str()) != month_currency {
                self.activity.message = "The destination currency changed. Review the selected month again.".into();
                self.activity.message_dismissible = true;
                cx.notify();
                return;
            }
            code
        } else {
            scope.currency.clone()
        };
        let month = if monthly { self.month.clone() } else { String::new() };
        let form = self.activity.form.as_mut().unwrap();
        // Keep the existing fields and their current values. Resubscribe only
        // after clearing date fields so the transition queues one fresh read.
        form._changes.clear();
        self.activity.debounce = None;
        form.month.update(cx, |field, cx| field.set_value(month, w, cx));
        form.start.update(cx, |field, cx| field.set_value(String::new(), w, cx));
        form.end.update(cx, |field, cx| field.set_value(String::new(), w, cx));
        form.currency.update(cx, |field, cx| field.set_value(code.clone(), w, cx));
        form._changes = activity_subscriptions(
            [&form.query, &form.minimum, &form.maximum, &form.currency, &form.month, &form.start, &form.end],
            monthly, w, cx,
        );
        self.activity.monthly = monthly;
        self.activity.page = None;
        self.activity.offset = 0;
        self.activity.currency_offset = 0;
        self.activity.pending_query = false;
        self.activity.import_receipt = None;
        self.activity.message.clear();
        self.activity.message_dismissible = false;
        if monthly && self.table.is_none() && self.currency.as_deref() != Some(code.as_str()) {
            self.change_period(None, Some(code), w, cx);
        } else {
            self.load_activity(Page::First, w, cx);
        }
        cx.notify();
    }

    fn search_activity(&mut self, w: &mut Window, cx: &mut Context<OrdinaryStartupView>) {
        if self.csv.active() || !self.activity.opened() || self.activity.detail.is_some() {
            return;
        }
        self.activity.message.clear();
        self.activity.currency_offset = 0;
        if let Some(focus) = self
            .activity
            .form
            .as_mut()
            .and_then(|form| form.focus.as_mut())
            .and_then(Value::as_object_mut)
        {
            focus.remove("periodOffset");
        }
        self.activity.pending_query = false;
        let Some(editor) = self.activity.form.as_ref().map(|form| form.query.entity_id()) else { return; };
        let generation = self.generation;
        let operation = Arc::new(());
        self.activity.debounce_owner = Some(operation.clone());
        self.activity.debounce = Some(cx.spawn_in(w, async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(180))
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                let f = &mut this.finance;
                if f.generation != generation || f.csv.active() || f.activity.detail.is_some()
                    || f.activity.debounce.is_none()
                    || !f.activity.debounce_owner.as_ref().is_some_and(|owner| Arc::ptr_eq(owner, &operation))
                    || f.activity.form.as_ref().is_none_or(|form| form.query.entity_id() != editor) {
                    return;
                }
                f.activity.debounce_owner = None;
                if f.activity.reading() {
                    f.activity.pending_query = true;
                } else {
                    f.load_activity(Page::First, window, cx);
                }
            });
        }));
        cx.notify();
    }

    fn activity_filter(&self, cx: &Context<OrdinaryStartupView>) -> Option<Value> {
        let f = self.activity.form.as_ref()?;
        let currency = f.currency.read(cx).value().trim().to_ascii_uppercase();
        Some(json!({
            "scope":{
                "query":f.query.read(cx).value().to_string(),
                "currency":currency,
                "month":f.month.read(cx).value().trim(),
                "accountId":f.account, "flow":f.flow
            },
            "start":f.start.read(cx).value().trim(),
            "end":f.end.read(cx).value().trim(),
            "minimum":f.minimum.read(cx).value().trim(),
            "maximum":f.maximum.read(cx).value().trim(),
            "status":f.status, "sort":f.sort, "focus":f.focus,
            "matching":f.matching, "detail":self.activity.detail,
            "currencyOffset":self.activity.currency_offset
        }))
    }

    fn load_activity(
        &mut self,
        direction: Page,
        w: &mut Window,
        cx: &mut Context<OrdinaryStartupView>,
    ) {
        if self.busy || self.requires_reopen || self.reader_stale || self.activity.archive_stale || self.example.is_some() || self.csv.active() {
            return;
        }
        let Some(f) = &mut self.activity.form else {
            return;
        };
        if direction != Page::Current
            && [&f.query, &f.minimum, &f.maximum, &f.currency, &f.month, &f.start, &f.end]
                .into_iter()
                .any(|i| i.update(cx, |field, cx| field.marked_text_range(w, cx).is_some()))
        {
            return;
        }
        if f.currency.read(cx).value().trim().is_empty() && f.sort == "largest" {
            f.sort = "newest";
        }
        let (Some(filter), Some(source)) = (self.activity_filter(cx), self.activity_source())
        else {
            return;
        };
        let Some(start) = direction.requested_offset(
            self.activity.offset,
            self.activity.page.as_ref(),
            &filter,
            source,
        ) else {
            return;
        };
        let Some(mut owner) = self.owner.take() else {
            return;
        };
        self.busy = true;
        self.activity.reading = true;
        self.activity.message.clear();
        let generation = self.generation;
        let task = cx.background_executor().spawn(async move {
            let result = match source {
                ActivitySource::Ledger(revision) => {
                    owner.reader().review_transactions(revision, &filter, start)
                }
                ActivitySource::Archive => {
                    owner.reader().review_archived_transactions(&filter, start)
                }
            };
            (owner, result, filter)
        });
        cx.spawn_in(w, async move |this, cx| {
            let (owner, result, filter) = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let f = &mut this.finance;
                if f.generation != generation { return; }
                f.owner = Some(owner);
                f.busy = false;
                f.activity.reading = false;
                // A search or scope edit may race the encrypted read. Do not
                // present stale matches or a stale validation error.
                if activity_completion_matches(f.activity_source(), f.activity_filter(cx).as_ref(), source, &filter) {
                    f.accept_activity_page(source, filter, start, result);
                }
                if std::mem::take(&mut f.activity.pending_query) {
                    f.load_activity(Page::First, window, cx);
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
    fn accept_activity_page(
        &mut self,
        source: ActivitySource,
        filter: Value,
        start: usize,
        result: std::result::Result<Option<Value>, FinancePublicationError>,
    ) {
        let archive_stale = source == ActivitySource::Archive && matches!(&result, Err(FinancePublicationError::Stale));
        if archive_stale {
            let account=self.activity.form.as_ref().map(|f|f.account.as_str()).unwrap_or("");
            self.activity.archive_previous_account=self.activity.page.as_ref()
                .and_then(|page|page["archiveAccounts"].as_array())
                .and_then(|rows|rows.iter().find(|row|row["id"]==account)).cloned();
            self.activity.archive_stale=true;
            self.activity.detail=None;
            self.activity.debounce=None;
            self.activity.pending_query=false;
        }
        self.activity.page = None;
        self.activity.message_dismissible = false;
        self.activity.message = match result {
            Ok(Some(page)) if source.matches(&page) && page["filter"] == filter => {
                self.activity.page = Some(page);
                self.activity.offset = start;
                String::new()
            }
            Err(FinancePublicationError::Stale) if source == ActivitySource::Archive =>
                "Archived statements changed. Start a new archive review to reload this search.".into(),
            Ok(_) => "Transaction activity is unavailable for this saved ledger.".into(),
            Err(FinancePublicationError::Stale) => {
                self.reader_stale = true;
                self.activity.retire_reader(self.state.as_ref());
                self.state = None;
                self.overview = None;
                "The saved ledger changed. Choose Reopen Finance before reviewing transactions.".into()
            },
            Err(_) if filter["detail"].is_object() =>
                "Transaction details could not be verified. Return to the list and refresh Finance.".into(),
            Err(_) => {
                let invalid_range = musebench_core::finance::money::transaction_range(
                filter["scope"]["currency"].as_str().unwrap_or_default(),
                filter["minimum"].as_str().unwrap_or_default(),
                filter["maximum"].as_str().unwrap_or_default(),
                ).err();
                // Only a specifically rejected filter is dismissible; a
                // failed ledger read still needs the visible recovery prompt.
                self.activity.message_dismissible = invalid_range.is_some();
                invalid_range.map(|error| error.message).unwrap_or_else(||
                    "Transaction activity could not be loaded. Check the currency and dates, or reopen Finance and try again.".into())
            },
        };
    }

    fn restart_archive_search(&mut self, w:&mut Window, cx:&mut Context<OrdinaryStartupView>) {
        if self.busy || self.requires_reopen || self.reader_stale || !self.activity.archive_stale
            || !w.is_visible() || !w.is_window_active() || super::super::shortcuts::native_composition()
            || self.activity_source()!=Some(ActivitySource::Archive) {return;}
        let Some(form)=self.activity.form.as_ref() else{return;};
        if [&form.query,&form.minimum,&form.maximum,&form.currency,&form.month,&form.start,&form.end]
            .into_iter().any(|field|field.update(cx,|input,cx|input.marked_text_range(w,cx).is_some())) {return;}
        let Some(original_filter)=self.activity_filter(cx) else{return;};
        let mut filter=original_filter.clone();
        filter["currencyOffset"]=json!(0);
        let original_account=form.account.clone();
        let previous=self.activity.archive_previous_account.clone();
        let editor=form.query.entity_id(); let generation=self.generation;
        let Some(mut owner)=self.owner.take() else{return;};
        self.busy=true; self.activity.reading=true; self.activity.debounce=None;
        self.activity.pending_query=false;
        let task=cx.background_executor().spawn(async move {
            let result=(|| -> Result<(Value,Value,bool),FinancePublicationError> {
                let reader=owner.reader();
                reader.restart_archived_review();
                let sources=reader.archived_statement_sources(0)?.ok_or(FinancePublicationError::Stale)?;
                let mut broad=filter.clone();
                broad["scope"]["accountId"]=json!("");
                broad["detail"]=Value::Null;
                let baseline=reader.review_archived_transactions(&broad,0)?.ok_or(FinancePublicationError::Stale)?;
                if !ActivitySource::Archive.matches(&baseline) || baseline["filter"]!=broad {return Err(FinancePublicationError::Stale);}
                let account_ok=archive_account_unchanged(previous.as_ref(),&original_account,&baseline["archiveAccounts"]);
                let page=if account_ok && !original_account.is_empty() {
                    reader.review_archived_transactions(&filter,0)?.ok_or(FinancePublicationError::Stale)?
                } else {baseline};
                let expected=if account_ok {&filter} else {&broad};
                if !ActivitySource::Archive.matches(&page) || page["filter"]!=*expected {return Err(FinancePublicationError::Stale);}
                Ok((sources,page,account_ok))
            })();
            (owner,result,original_filter)
        });
        cx.spawn_in(w,async move|this,cx| {
            let (owner,result,filter)=task.await;
            let _=this.update_in(cx,|this,_,cx| {
                let finance=&mut this.finance;
                if finance.generation!=generation {return;}
                finance.owner=Some(owner); finance.busy=false; finance.activity.reading=false;
                if finance.activity_source()!=Some(ActivitySource::Archive) || !finance.activity.archive_stale
                    || !finance.activity.form.as_ref().is_some_and(|f|f.query.entity_id()==editor)
                    || finance.activity_filter(cx).as_ref()!=Some(&filter) {cx.notify(); return;}
                match result {
                    Ok((sources,page,account_ok))=> {
                        if !account_ok { if let Some(form)=finance.activity.form.as_mut() {form.account.clear();} }
                        finance.install_refreshed_archive_sources(sources);
                        finance.activity.page=Some(page); finance.activity.offset=0;
                        finance.activity.currency_offset=0; finance.activity.detail=None;
                        finance.activity.archive_stale=false; finance.activity.archive_previous_account=None;
                        finance.activity.message=if account_ok {"Archived statements reloaded. Review the refreshed results.".into()}
                            else {"The previous account changed. Search now covers all archived accounts; select an account again.".into()};
                    }
                    Err(_)=>finance.activity.message="The archive could not be verified. Review the saved statements again.".into(),
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    pub(super) fn activity_controls(&self, cx: &mut Context<OrdinaryStartupView>) -> Div {
        if self.activity.detail.is_some() {
            return self.transaction_controls(cx);
        }
        let mut panel = div().flex().flex_col().gap_2();
        let Some(f) = &self.activity.form else {
            return panel;
        };
        if self.activity.archive_stale {
            panel=panel.child(finance_text("startup.finance.activity.archive.stale", Role::Status, &self.activity.message))
                .child(Button::new("startup.finance.activity.archive.restart")
                    .label("Start a new archive search review")
                    .on_activate(self.busy || self.requires_reopen, cx.listener(|this,_,w,cx| {
                        this.finance.restart_archive_search(w,cx);
                    })));
        }
        let broad = !self.activity.monthly;
        let filters_locked = self.busy && !self.activity.reading;
        let focused = f.focus.is_some();
        let recurring = f
            .focus
            .as_ref()
            .is_some_and(|focus| focus["kind"] == "recurring");
        let archive = self.activity.archived();
        let title = if archive {
            "Archived transaction search"
        } else if broad {
            "Transaction activity"
        } else {
            "Transactions"
        };
        let editor = f.query.entity_id();
        let displayed_scope = self.activity_scope(f, cx);
        let mut nav = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(finance_text("startup.finance.activity.heading", Role::Heading, title).text_lg())
            .child(
                Button::new("startup.finance.activity.back")
                    .label(if archive {
                        "Back to archived statements"
                    } else if self.table.is_some() {
                        "Back to report"
                    } else {
                        "Back to overview"
                    })
                    .on_activate(
                        self.busy,
                        cx.listener(move |this, _, _, cx| {
                            let finance = &mut this.finance;
                            if finance.busy || finance.csv.active()
                                || !finance.activity.form.as_ref().is_some_and(|form| form.query.entity_id() == editor)
                            {
                                return;
                            }
                            finance.activity = Default::default();
                            cx.notify();
                        }),
                    ),
            );
        let reset_scope = displayed_scope.clone();
        nav = nav.child(Button::new("startup.finance.activity.reset")
            .label(if recurring { "Leave charge history" } else { "Reset filters" })
            .on_activate(self.busy || reset_scope.is_none(), cx.listener(move |this, _, w, cx| {
                let finance = &mut this.finance;
                if finance.busy || finance.requires_reopen || finance.csv.active() || finance.activity.detail.is_some()
                    || finance.activity.monthly == broad || finance.activity.archived() != archive
                    || !reset_scope.as_ref().is_some_and(|scope| scope.current(finance, cx))
                {
                    return;
                }
                let Some(form) = finance.activity.form.as_ref() else { return; };
                if [&form.query, &form.minimum, &form.maximum, &form.currency, &form.month, &form.start, &form.end]
                    .into_iter().any(|field| field.update(cx, |input, cx| input.marked_text_range(w, cx).is_some()))
                {
                    return;
                }
                if archive {
                    finance.open_statement_activity(String::new(), String::new(), w, cx);
                } else {
                    finance.open_activity(!broad, w, cx);
                }
            })));
        if !archive && !focused {
            let month_currency = broad.then(|| self.date_switch_currency(f, cx)).flatten();
            let label = if broad && f.currency.read(cx).value().trim().is_empty() {
                month_currency.as_ref().map_or_else(
                    || "Selected month".to_owned(), |code| format!("Selected month ({code})"),
                )
            } else if broad {
                "Selected month".to_owned()
            } else {
                "Search all dates".to_owned()
            };
            let scope = displayed_scope.clone();
            nav = nav.child(Button::new("startup.finance.activity.switch").label(label)
                .on_activate(self.busy || scope.is_none(), cx.listener(move |this, _, w, cx| {
                    if let Some(scope) = &scope {
                        this.finance.switch_activity_dates(scope, month_currency.as_deref(), w, cx);
                    }
                })));
        }
        if archive {
            nav = nav.child(finance_text("startup.finance.activity.archived", Role::Group,
                "Read-only statements · Searches and comparisons use only the disconnected archive."));
        } else {
            let scope = displayed_scope.clone();
            nav = nav.child(
                Button::new("startup.finance.activity.import")
                    .label("Import CSV")
                    .on_activate(
                        self.busy || self.read_only() || scope.is_none(),
                        cx.listener(move |this, _, w, cx| {
                            let finance = &mut this.finance;
                            if !finance.csv.active() && scope.as_ref().is_some_and(|scope| scope.current(finance, cx)) {
                                finance.show_import(w, cx);
                            }
                        }),
                    ),
            );
        }
        panel = panel.child(nav);
        if self.monthly_list() {
            panel = panel.child(self.period_controls(cx));
        }
        if let Some(receipt) = &self.activity.import_receipt {
            let mut text = receipt.clone();
            if !f.account.is_empty() || !f.query.read(cx).value().is_empty() {
                text.push_str(" Search or account filters are active. Reset filters to see the whole month.");
            }
            panel = panel.child(finance_text("startup.finance.csv.status", Role::Status, text));
        }
        panel = panel.child(Input::new(&f.query).aria_label("Filter by merchant or category").disabled(filters_locked));
        let code = f.currency.read(cx).value().trim().to_ascii_uppercase();
        if let Some(focus) = &f.focus {
            let account = super::forecast::account_name(
                self.activity_accounts().unwrap_or_default(),
                &f.account,
            );
            let merchant = focus["merchant"].as_str().unwrap_or("");
            let description = match focus["kind"].as_str() {
                Some("monthlyIncome") => format!("{} · {code} · Posted income", self.month),
                Some("monthlySpending") => format!("{} · {code} · Posted expenses less refunds", self.month),
                Some("monthlyCashFlow") => format!("{} · {code} · Posted income, expenses and refunds. Transfers excluded.", self.month),
                Some("monthlyPending") => format!("{} · {code} · All pending entries, including transfers", self.month),
                Some("category") => format!("{} · {} · {code} · Posted expenses and refunds",
                    focus["category"].as_str().unwrap_or(""), self.month),
                Some("recurring") => format!("{merchant} · {account} · {code} · Matching posted charges"),
                Some("pendingEstimate") => format!("{merchant} · {account} · {code} · Pending expenses within three days of the {} estimate",
                    focus["date"].as_str().unwrap_or("")),
                _ => {
                    let amount = musebench_core::finance::ordinary_amount::OrdinaryCurrency::for_code(&code)
                        .and_then(|c| c.format(focus["amountMinor"].as_i64()?, false, false))
                        .unwrap_or_default();
                    format!("{merchant} · {account} · {} · {amount} · Matching posted charges",
                        focus["date"].as_str().unwrap_or(""))
                }
            };
            panel = panel.child(finance_text(
                "startup.finance.activity.focus",
                Role::Group,
                description,
            ));
            if recurring {
                panel = panel.child(self.recurring_range(f, cx));
            }
        } else {
            if broad {
                panel = panel.child(finance_text("startup.finance.activity.hint", Role::Group,
                    "Leave fields blank to search all dates and currencies. Date ranges include both endpoints."))
                    .child(div().flex().flex_wrap().gap_2()
                        .child(Input::new(&f.currency).aria_label("Activity currency").disabled(filters_locked))
                        .child(Input::new(&f.month).aria_label("Activity month").disabled(filters_locked)))
                    .child(div().flex().flex_wrap().gap_2()
                        .child(Input::new(&f.start).aria_label("Activity start date").disabled(filters_locked))
                        .child(Input::new(&f.end).aria_label("Activity end date").disabled(filters_locked)));
            } else {
                panel = panel.child(finance_text(
                    "startup.finance.activity.scope",
                    Role::Group,
                    format!("{} · {code}", self.month),
                ));
            }
            panel = panel.child(finance_text(
                "startup.finance.activity.amount.hint",
                Role::Group,
                "Amounts include both limits in the selected currency. Use negative values for money out and positive values for money in.",
            )).child(div().flex().flex_wrap().gap_2()
                .child(Input::new(&f.minimum).aria_label("Minimum signed transaction amount").disabled(filters_locked))
                .child(Input::new(&f.maximum).aria_label("Maximum signed transaction amount").disabled(filters_locked)));
            let all_scope = displayed_scope.clone();
            let mut accounts = div().flex().flex_wrap().gap_2().child(
                Button::new("startup.finance.activity.account.all")
                    .label("All accounts")
                    .on_activate(
                        filters_locked || f.account.is_empty() || all_scope.is_none(),
                        cx.listener(move |this, _, w, cx| {
                            if let Some(scope) = &all_scope {
                                this.finance.select_activity_account(scope, None, w, cx);
                            }
                        }),
                    ),
            );
            if let Some(rows) = self.activity_accounts() {
                for (index, row) in rows.iter().enumerate() {
                    let (Some(id), Some(name), Some(currency)) = (
                        row["id"].as_str(), row["name"].as_str(), row["currency"].as_str(),
                    ) else { continue };
                    let target = (id.to_owned(), name.to_owned(), currency.to_owned());
                    let scope = displayed_scope.clone();
                    let mut label = super::forecast::account_name(rows, id);
                    if let Some(mask) = row["mask"].as_str().filter(|s| !s.is_empty()) {
                        label.push_str(&format!(" ··{mask}"));
                    }
                    if let Some(kind) = row["type"].as_str().filter(|s| !s.is_empty()) {
                        label.push_str(&format!(" · {kind}"));
                    }
                    accounts = accounts.child(
                        Button::new(SharedString::from(format!("startup.finance.activity.account.{index}")))
                            .label(format!("{label} ({currency})"))
                            .on_activate(filters_locked || id == f.account || scope.is_none(), cx.listener(move |this, _, w, cx| {
                                if let Some(scope) = &scope {
                                    this.finance.select_activity_account(
                                        scope, Some((target.0.as_str(), target.1.as_str(), target.2.as_str())), w, cx,
                                    );
                                }
                            })),
                    );
                }
            }
            panel = panel.child(accounts);
        }
        let mut options = div().flex().flex_wrap().items_center().gap_2();
        for (group, entries, current) in [
            (
                "flow",
                &[
                    ("", "All flows"),
                    ("income", "Income"),
                    ("expense", "Expenses"),
                    ("transfer", "Transfers"),
                    ("refund", "Refunds"),
                ][..],
                f.flow,
            ),
            (
                "status",
                &[
                    ("all", "All statuses"),
                    ("posted", "Posted"),
                    ("pending", "Pending"),
                ][..],
                f.status,
            ),
            (
                "sort",
                &[
                    ("newest", "Newest first"),
                    ("oldest", "Oldest first"),
                    ("largest", "Largest amount"),
                ][..],
                f.sort,
            ),
        ] {
            if focused && group != "sort" {
                continue;
            }
            for (index, &(key, label)) in entries.iter().enumerate() {
                let scope = displayed_scope.clone();
                options = options.child(
                    Button::new(SharedString::from(format!(
                        "startup.finance.activity.{group}.{index}"
                    )))
                    .label(label)
                    .on_activate(
                        filters_locked || key == current || (key == "largest" && code.len() != 3) || scope.is_none(),
                        cx.listener(move |this, _, w, cx| {
                            let finance = &mut this.finance;
                            if (finance.busy && !finance.activity.reading) || finance.csv.active()
                                || !scope.as_ref().is_some_and(|scope| scope.current(finance, cx)) {
                                return;
                            }
                            if let Some(form) = &mut finance.activity.form {
                                match group {
                                    "flow" => form.flow = key,
                                    "status" => form.status = key,
                                    _ => form.sort = key,
                                }
                                if form.flow != "transfer" || form.status == "pending" {
                                    form.matching = None;
                                }
                            }
                            finance.search_activity(w, cx);
                        }),
                    ),
                );
            }
        }
        if broad && !focused {
            options = options.child(
                Button::new("startup.finance.activity.apply")
                    .label("Apply activity filters")
                    .on_activate(
                        self.busy,
                        cx.listener(|this, _, w, cx| {
                            if this.finance.csv.active() { return; }
                            this.finance.activity.debounce = None;
                            this.finance.activity.currency_offset = 0;
                            this.finance.load_activity(Page::First, w, cx)
                        }),
                    ),
            );
        }
        panel = panel.child(options);
        if !archive && !focused {
            panel = panel.child(self.preset_controls(cx));
        }
        if f.flow == "transfer" && f.status != "pending" {
            panel = panel.child(self.match_controls(f, cx));
        }
        if self.activity.reading {
            panel = panel.child(finance_text(
                "startup.finance.activity.reading",
                Role::Status,
                "Reading transactions…",
            ));
        }
        if !self.activity.message.is_empty() {
            panel = panel.child(self.finance_notice(
                "startup.finance.activity.status",
                &self.activity.message, self.activity.message_dismissible, |f| &mut f.activity.message, cx,
            ));
        }
        if self.activity.page.is_none() {
            if !self.activity.message.is_empty() && !self.busy && self.monthly_list() {
                let scope = displayed_scope.clone();
                panel = panel.child(Button::new("startup.finance.activity.reload")
                    .label("Load transactions again")
                    .on_activate(scope.is_none(), cx.listener(move |this, _, w, cx| {
                        let finance = &mut this.finance;
                        if scope.as_ref().is_some_and(|scope| scope.current(finance, cx)) {
                            finance.load_activity(Page::First, w, cx);
                        }
                    })));
            }
            return panel;
        }
        let Some(page) = self.current_activity_page(cx) else {
            return panel.child(finance_text(
                "startup.finance.activity.status.changed",
                Role::Status,
                "Finding matching transactions…",
            ));
        };
        let Some(rows) = page["rows"].as_array() else {
            return panel;
        };
        let total = page["total"].as_u64().unwrap_or(0);
        let range = if rows.is_empty() {
            "No matching transactions.".to_owned()
        } else {
            format!(
                "Transactions {}–{} of {total} · {} pending",
                self.activity.offset + 1,
                self.activity.offset + rows.len(),
                page["pendingCount"]
            )
        };
        panel = panel.child(finance_text(
            "startup.finance.activity.range",
            Role::Status,
            range,
        ));
        if rows.is_empty() {
            return panel;
        }
        let totals = &page["totals"];
        let transfer_totals = &page["transferTotals"];
        let history = &page["recurringHistory"];
        let summary = if recurring && history.is_object() {
            format!(
                "{code} · Total charged {} · Average per charge {} · Latest {} on {}",
                history["total"].as_str().unwrap_or("Unavailable"),
                history["average"].as_str().unwrap_or("Unavailable"),
                history["lastAmount"].as_str().unwrap_or("Unavailable"),
                history["lastDate"].as_str().unwrap_or("Unavailable")
            )
        } else if transfer_totals.is_object() {
            format!("{code} · Matching posted transfers · Sent {} · Received {} · Received minus sent {} · Excluded from cash flow",
                transfer_totals["sent"].as_str().unwrap_or("Unavailable"),
                transfer_totals["received"].as_str().unwrap_or("Unavailable"),
                transfer_totals["difference"].as_str().unwrap_or("Unavailable"))
        } else if totals.is_object() && f.status == "pending" {
            format!(
                "{code} · Pending net outflow {} · Excluded from posted spending and cash flow",
                totals["pending"].as_str().unwrap_or("Unavailable")
            )
        } else if totals.is_object() {
            format!("{code} · All matching posted transactions · Income {} · Spending {} · Cash flow {} · Transfers excluded",
                totals["income"].as_str().unwrap_or("Unavailable"),
                totals["spending"].as_str().unwrap_or("Unavailable"),
                totals["cashFlow"].as_str().unwrap_or("Unavailable"))
        } else {
            "Totals cover all matches in each currency. Cash flow excludes pending transactions and transfers.".to_owned()
        };
        panel = panel.child(finance_text(
            "startup.finance.activity.totals",
            Role::Group,
            summary,
        ));
        if recurring && history.is_object() {
            panel = panel.child(self.recurring_months(page, cx));
        }
        if totals.is_object()
            && f.status == "all"
            && totals["pendingCount"].as_u64().unwrap_or(0) > 0
        {
            panel = panel.child(finance_text(
                "startup.finance.activity.pendingTotal",
                Role::Group,
                format!(
                    "Pending net outflow {} · Excluded from posted totals",
                    totals["pending"].as_str().unwrap_or("Unavailable")
                ),
            ));
        }
        if totals.is_object()
            && !transfer_totals.is_object()
            && totals["transferCount"].as_u64().unwrap_or(0) > 0
        {
            panel = panel.child(finance_text(
                "startup.finance.activity.transferTotal",
                Role::Group,
                format!(
                    "Posted transfers · Sent {} · Received {}",
                    totals["sent"].as_str().unwrap_or("Unavailable"),
                    totals["received"].as_str().unwrap_or("Unavailable")
                ),
            ));
        }
        let groups = page["currencyTotals"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        for (i, group) in groups.iter().enumerate() {
            let Some(code) = group["currency"].as_str().map(str::to_owned) else {
                continue;
            };
            let mut line = div().flex().flex_wrap().items_center().gap_2().child(
                finance_text(
                    format!("startup.finance.activity.currency.{i}"),
                    Role::Group,
                    currency_activity_text(group),
                )
                .flex_1()
                .min_w_0(),
            );
            if broad && !focused {
                line = line.child(
                    Button::new(SharedString::from(format!(
                        "startup.finance.activity.only.{i}"
                    )))
                    .label(format!("Only {code}"))
                    .on_activate(
                        self.busy,
                        cx.listener(move |this, _, w, cx| {
                            if this.finance.csv.active() || !this
                                .finance
                                .current_activity_page(cx)
                                .is_some_and(|page| page["currencyTotals"][i]["currency"] == code)
                            {
                                return;
                            }
                            if let Some(form) = &this.finance.activity.form {
                                form.currency
                                    .update(cx, |field, cx| field.set_value(code.clone(), w, cx));
                                this.finance.search_activity(w, cx);
                            }
                        }),
                    ),
                );
            }
            panel = panel.child(line);
        }
        if page["omittedCurrencies"].as_u64().unwrap_or(0) > 0 {
            let start = self.activity.currency_offset;
            let mut controls = div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(finance_text(
                    "startup.finance.activity.currencies.range",
                    Role::Status,
                    format!(
                        "Currencies {}–{} of {}",
                        start + 1,
                        start + groups.len(),
                        page["currencyCount"]
                    ),
                ));
            for (id, label, key) in [
                ("prev", "Previous currencies", "previousCurrencyOffset"),
                ("next", "Next currencies", "nextCurrencyOffset"),
            ] {
                let Some(next) = page[key].as_u64().and_then(|n| usize::try_from(n).ok()) else {
                    continue;
                };
                let filter = page["filter"].clone();
                let revision = page["revision"].clone();
                controls = controls.child(
                    Button::new(SharedString::from(format!(
                        "startup.finance.activity.currencies.{id}"
                    )))
                    .label(label)
                    .on_activate(
                        self.busy,
                        cx.listener(move |this, _, w, cx| {
                            let finance = &mut this.finance;
                            if finance.busy
                                || finance.requires_reopen
                                || !finance.current_activity_page(cx).is_some_and(|p| {
                                    p["revision"] == revision
                                        && p["filter"] == filter
                                        && p[key] == next
                                })
                            {
                                return;
                            }
                            finance.activity.currency_offset = next;
                            finance.load_activity(Page::Current, w, cx);
                        }),
                    ),
                );
            }
            panel = panel.child(controls);
        }
        let mut pages = div().flex().flex_wrap().items_center().gap_2();
        for (id, label, direction) in [
            ("first", "First transactions", Page::First),
            ("prev", "Previous transactions", Page::Previous),
            ("next", "Next transactions", Page::Next),
            ("last", "Last transactions", Page::Last),
        ] {
            pages = pages.child(
                Button::new(SharedString::from(format!("startup.finance.activity.{id}")))
                    .label(label)
                    .on_activate(
                        self.busy || !direction.available(page),
                        cx.listener(move |this, _, w, cx| {
                            this.finance.load_activity(direction, w, cx)
                        }),
                    ),
            );
        }
        panel = panel.child(pages);
        for (i, row) in rows.iter().enumerate() {
            let amount = row["formattedAmount"].as_str().unwrap_or("");
            let merchant = row["merchant"].as_str().unwrap_or("");
            let date = row["date"].as_str().unwrap_or("");
            let category = row["category"].as_str().unwrap_or("");
            let flow = row["flow"].as_str().unwrap_or("");
            let account = self.activity_account_name(row["accountId"].as_str().unwrap_or(""));
            let currency = row["currency"].as_str().unwrap_or("");
            let pending = if row["pending"] == true {
                " · Pending"
            } else {
                ""
            };
            let status = detail::match_label(row);
            let label = format!("{date} · {merchant} · {account} · {amount} {currency} · {category} · {flow}{pending}{status}");
            let number = self.activity.offset + i + 1;
            let id = row["id"].as_str().unwrap_or("").to_owned();
            panel = panel.child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        finance_text(
                            format!("startup.finance.activity.row.{i}"),
                            Role::Group,
                            label,
                        )
                        .flex_1()
                        .min_w_0(),
                    )
                    .child(
                        Button::new(SharedString::from(format!(
                            "startup.finance.activity.review.{i}"
                        )))
                        .label(format!("Review {number}"))
                        .on_activate(
                            self.busy || id.is_empty(),
                            cx.listener(move |this, _, w, cx| {
                                this.finance.open_transaction(i, &id, w, cx)
                            }),
                        ),
                    ),
            );
        }
        panel
    }

    fn activity_accounts(&self) -> Option<&[Value]> {
        let accounts = if self.activity.archive {
            &self.activity.page.as_ref()?["archiveAccounts"]
        } else {
            &self.state.as_ref()?["accounts"]
        };
        accounts.as_array().map(Vec::as_slice)
    }

    fn activity_account_name(&self, id: &str) -> String {
        super::forecast::account_name(self.activity_accounts().unwrap_or_default(), id)
    }
}

fn activity_subscriptions(
    fields: [&Entity<InputState>; 7],
    monthly: bool,
    w: &mut Window,
    cx: &mut Context<OrdinaryStartupView>,
) -> Vec<Subscription> {
    fields.into_iter()
        // Monthly scope fields change through the period controls, which
        // refresh the overview and transactions in a single request.
        .take(if monthly { 3 } else { 7 })
        .map(|field| cx.subscribe_in(field, w, |this, _, event, window, cx| {
            if matches!(event, InputEvent::Change) {
                this.finance.search_activity(window, cx);
            }
        }))
        .collect()
}

// The first page after a commit always uses the new ledger and imported
// period. Keep the prior account only if it is available in the imported currency.
fn import_filters(
    filters: Option<(String, String)>,
    state: Option<&Value>,
    currency: &str,
) -> (String, String) {
    let (query,mut account)=filters.unwrap_or_default();
    if !state.and_then(|s|s["accounts"].as_array())
        .is_some_and(|rows| rows.iter().any(|row| {
            row["id"] == account && row["currency"] == currency
        })) {
        account.clear();
    }
    (query,account)
}

#[cfg(test)]
mod import_filter_tests {
    use super::import_filters;
    use serde_json::json;

    #[test]
    fn monthly_import_keeps_search_and_only_a_current_account() {
        let filters=||Some(("  Cafe ".to_owned(),"csv-1".to_owned()));
        let state=json!({"accounts":[{"id":"csv-1","name":"Joint","currency":"USD"}]});
        assert_eq!(import_filters(filters(),Some(&state),"USD"),filters().unwrap());
        let changed=json!({"accounts":[{"id":"csv-2","name":"Joint","currency":"USD"}]});
        assert_eq!(import_filters(filters(),Some(&changed),"USD"),("  Cafe ".to_owned(),String::new()));
        assert_eq!(import_filters(filters(),Some(&state),"CAD"),("  Cafe ".to_owned(),String::new()));
        assert_eq!(import_filters(None,Some(&state),"USD"),(String::new(),String::new()));
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn archive_restart_retains_only_the_same_unique_account() {
    let old=json!({"id":"a","name":"Bank · Checking ··1234","currency":"USD"});
    assert!(archive_account_unchanged(None,"",&json!([])));
    assert!(archive_account_unchanged(Some(&old),"a",&json!([old.clone()])));
    assert!(!archive_account_unchanged(None,"a",&json!([old.clone()])));
    assert!(!archive_account_unchanged(Some(&old),"a",&json!([{"id":"a","name":"Other","currency":"USD"}])));
    assert!(!archive_account_unchanged(Some(&old),"a",&json!([old.clone(),old.clone()])));
}


#[cfg(test)]
mod activity_navigation_tests {
    use super::{activity_completion_matches, ActivitySource, Page};
    use serde_json::json;

    #[::core::prelude::v1::test]
    fn activity_completion_rejects_replaced_owner_and_changed_filter() {
        let filter = json!({"status":"posted"});
        let source = ActivitySource::Ledger(7);
        assert!(activity_completion_matches(Some(source), Some(&filter), source, &filter));
        assert!(!activity_completion_matches(Some(ActivitySource::Ledger(8)), Some(&filter), source, &filter));
        assert!(!activity_completion_matches(Some(ActivitySource::Archive), Some(&filter), source, &filter));
        assert!(!activity_completion_matches(Some(source), Some(&json!({"status":"pending"})), source, &filter));
        assert!(!activity_completion_matches(None, None, source, &filter));
    }

    #[::core::prelude::v1::test]
    fn activity_navigation_reaches_every_matching_page_and_rejects_stale_offsets() {
        let filter = json!({"scope": {"currency": "USD"}, "status": "posted"});
        let source = ActivitySource::Ledger(7);
        let page = |offset: usize| {
            let total = 101usize;
            let size = 50usize;
            json!({
                "filter": filter, "archived": false, "revision": 7,
                "previousOffset": if offset > 0 { Some(offset.saturating_sub(size)) } else { None },
                "nextOffset": if offset + size < total { Some(offset + size) } else { None },
                "lastOffset": (total - 1) / size * size,
                "rows": (offset..(offset + size).min(total)).collect::<Vec<_>>()
            })
        };
        let mut offset = 0;
        let mut seen = Vec::new();
        loop {
            let current = page(offset);
            seen.extend(current["rows"].as_array().unwrap().iter().map(|v| v.as_u64().unwrap()));
            if !Page::Next.available(&current) { break; }
            offset = Page::Next.requested_offset(offset, Some(&current), &filter, source).unwrap();
        }
        assert_eq!(seen, (0..101).collect::<Vec<u64>>());
        let first = page(0);
        assert_eq!(Page::Last.requested_offset(0, Some(&first), &filter, source), Some(100));
        let last = page(100);
        assert_eq!(Page::Previous.requested_offset(100, Some(&last), &filter, source), Some(50));
        assert_eq!(Page::First.requested_offset(100, Some(&last), &filter, source), Some(0));
        assert_eq!(Page::Next.requested_offset(0, Some(&first), &filter, ActivitySource::Ledger(8)), None);
        assert_eq!(Page::Next.requested_offset(0, Some(&first), &json!({"status":"pending"}), source), None);
        assert!(!Page::Next.available(&last));
        assert!(!Page::Previous.available(&first));
    }
}
