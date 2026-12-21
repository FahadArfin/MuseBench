use super::OrdinaryStartupView;
use crate::accessibility::DirectButtonActivation;
use chrono::{Months, NaiveDate, Utc};
use gpui_kit::{component::{button::{Button, ButtonVariants as _}, ActiveTheme as _, Selectable as _}, *};
use musebench_platform::ordinary_profile::{FinancePublicationError, OrdinaryFinanceWorkspace, OrdinaryProfile};
#[path = "ordinary_startup_finance_design.rs"]
mod design;
#[path = "ordinary_startup_finance_spending.rs"]
mod spending;
#[path = "ordinary_startup_finance_ephemeral_csv.rs"]
mod ephemeral_csv;
#[path = "ordinary_startup_finance_period.rs"]
mod period;
#[path = "ordinary_startup_finance_activity.rs"]
mod activity;
#[path = "ordinary_startup_finance_classification.rs"]
mod classification;
#[path = "ordinary_startup_finance_csv.rs"]
mod csv;
#[path = "ordinary_startup_finance_example.rs"]
mod example;
#[path = "ordinary_startup_finance_forecast.rs"]
mod forecast;
#[path = "ordinary_startup_finance_insights.rs"]
mod insights;
#[path = "ordinary_startup_finance_muse.rs"]
mod muse;
#[path = "ordinary_startup_finance_banks.rs"]
mod banks;
#[path = "ordinary_startup_finance_settings.rs"]
mod settings;
#[path = "ordinary_startup_finance_sources.rs"]
mod sources;
#[path = "ordinary_startup_finance_tables.rs"]
mod tables;
#[path = "ordinary_startup_finance_transfer.rs"]
mod transfer;
use serde_json::Value;
use std::sync::Arc;

fn finance_text(
    id: impl Into<SharedString>,
    role: Role,
    text: impl Into<SharedString>,
) -> Stateful<Div> {
    let id: SharedString = id.into();
    let text: SharedString = text.into();
    div()
        .id(id.clone())
        .accessibility_id(id.to_string())
        .role(role)
        .aria_label(text.clone())
        .child(text)
}

fn finance_heading(id: &'static str, title: &'static str, cx: &App) -> Stateful<Div> {
    finance_text(id, Role::Heading, title).text_size(px(17.))
        .font_weight(FontWeight::SEMIBOLD).text_color(cx.theme().foreground)
}

// The original formatter can emit a negative sign for an empty income sum.
// Normalize the displayed zero only, leaving every nonzero amount untouched.
fn finance_display_money(value: &str) -> &str {
    let Some(unsigned) = value.strip_prefix('-').or_else(|| value.strip_prefix('−')) else { return value; };
    let mut digits = unsigned.chars().filter(char::is_ascii_digit).peekable();
    if digits.peek().is_some() && digits.all(|digit| digit == '0') { unsigned } else { value }
}

fn finance_metric(id: impl Into<SharedString>, label: &str, value: &str, cx: &App) -> Stateful<Div> {
    let id = id.into();
    let value = finance_display_money(value);
    let size = match value.chars().count() { 19.. => 16., 13.. => 19., _ => 22. };
    let color = match label {
        "Income" | "Cash flow" | "Net cash flow" if value.starts_with(['-', '−']) => design::red(cx),
        "Income" | "Cash flow" | "Net cash flow" if value.chars().any(|c| matches!(c,'1'..='9')) => design::green(cx),
        "Spending" | "Posted spending" => design::red(cx),
        _=>cx.theme().foreground.into(),
    };
    div().id(id.clone()).accessibility_id(id.to_string()).role(Role::Group)
        .aria_label(format!("{label}  {value}"))
        .flex().flex_col().gap_1()
        .child(div().text_size(px(12.)).text_color(cx.theme().muted_foreground).child(label.to_owned()))
        .child(div().text_size(px(size)).font_weight(FontWeight::SEMIBOLD)
            .text_color(color).child(value.to_owned()))
}

fn finance_metric_card(cx: &App) -> Div {
    div().flex_1().min_w(px(145.)).flex().flex_col().gap_2().p_3().rounded(px(14.))
        .border_1().border_color(cx.theme().border).bg(design::surface(cx))
}

fn finance_tab_button(button: Button, selected: bool, cx: &App) -> Button {
    let button = button.ghost().compact().selected(selected).toggled(selected).rounded(px(7.));
    if selected {
        button.bg(cx.theme().muted).text_color(cx.theme().foreground)
    } else {
        button.text_color(cx.theme().muted_foreground)
    }
}

pub(super) struct FinanceBrowse {
    profile: Arc<OrdinaryProfile>,
    example: Option<example::ExampleView>,
    owner: Option<OrdinaryFinanceWorkspace>,
    sources: sources::Sources,
    settings: settings::Settings,
    banks: banks::BankPane,
    csv: csv::CsvImport,
    ephemeral_csv: Option<ephemeral_csv::Preview>,
    activity: activity::Activity,
    filter_presets: Vec<activity::FilterPreset>,
    correction: classification::Correction,
    insights: insights::Insights,
    muse: muse::MuseQuestion,
    transfer: transfer::Transfer,
    details: bool,
    onboarding_tools: bool,
    sample_report: Option<(String,Value)>,
    spending: spending::Selection,
    csv_guide: bool,
    table: Option<tables::TablePage>,
    writing: bool,
    requires_reopen: bool,
    reader_stale: bool,
    muse_uncertain: bool,
    started: bool,
    busy: bool,
    generation: u64,
    state: Option<Value>,
    overview: Option<Value>,
    currency: Option<String>,
    currency_offset: usize,
    month: String,
    period: period::MonthEntry,
    error: bool,
    dashboard_issue: Option<&'static str>,
}
impl FinanceBrowse {
    #[cfg(all(test, feature = "standalone", debug_assertions))]
    pub(super) fn show_sample_fixture(&mut self, window: &mut Window, cx: &mut Context<OrdinaryStartupView>) {
        self.explore_example(window, cx);
        assert!(self.example.is_some());
    }

    // Transient feedback belongs to the current pane and is unrelated to
    // the saved ledger, review authority, or an unresolved operation.
    fn finance_notice(
        &self,
        id: &'static str,
        message: &str,
        dismissible: bool,
        select: fn(&mut Self) -> &mut String,
        cx: &mut Context<OrdinaryStartupView>,
    ) -> Div {
        let mut panel = div().flex().flex_wrap().items_center().gap_2()
            .child(finance_text(id, Role::Status, message.to_owned()));
        if dismissible && !self.busy && !self.requires_reopen && !self.modal_active() {
            let generation = self.generation;
            let expected = message.to_owned();
            panel = panel.child(Button::new(format!("{id}.dismiss"))
                .label("Dismiss finance notice")
                .on_activate(false, cx.listener(move |this, _, _, cx| {
                    let f = &mut this.finance;
                    if this.section != super::Section::Finance || f.generation != generation
                        || f.busy || f.requires_reopen || f.modal_active() {
                        return;
                    }
                    let current = select(f);
                    if *current == expected {
                        current.clear();
                        cx.notify();
                    }
                })));
        }
        panel
    }
    pub(super) fn new(profile: Arc<OrdinaryProfile>) -> Self {
        Self {
            profile,
            example: None,
            owner: None,
            sources: Default::default(),
            settings: Default::default(),
            banks: Default::default(),
            csv: Default::default(),
            ephemeral_csv: None,
            activity: Default::default(),
            filter_presets: Vec::new(),
            correction: Default::default(),
            insights: Default::default(),
            muse: Default::default(),
            transfer: Default::default(),
            details: false,
            onboarding_tools: false,
            sample_report: None,
            spending: Default::default(),
            csv_guide: false,
            table: None,
            writing: false,
            requires_reopen: false,
            reader_stale: false,
            muse_uncertain: false,
            started: false,
            busy: false,
            generation: 0,
            state: None,
            overview: None,
            currency: None,
            currency_offset: 0,
            month: chrono::Local::now().format("%Y-%m").to_string(),
            period: Default::default(),
            error: false,
            dashboard_issue: None,
        }
    }
    fn saved_provider(&self) -> bool {
        self.state
            .as_ref()
            .is_some_and(|state| state["savedProvider"] == true)
    }
    fn read_only(&self) -> bool {
        self.state.as_ref().is_some_and(|state| state["readOnly"] == true)
    }
    pub(super) fn is_writing(&self) -> bool {
        self.writing
    }
    pub(super) fn requires_reopen(&self) -> bool {
        self.requires_reopen
    }
    pub(super) fn private_review_visible(&self) -> bool {
        self.ephemeral_csv.is_some() || self.csv.active() || self.settings.active() || self.muse.active()
            || self.correction.active() || self.transfer.has_review() || self.transfer.choosing()
    }
    pub(super) fn is_busy(&self) -> bool {
        self.busy
    }
    pub(super) fn clear(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.owner = None;
        self.filter_presets.clear();
        self.spending = Default::default();
        self.example = None;
        self.period = Default::default();
        self.sources = Default::default();
        self.settings = Default::default();
        self.banks = Default::default();
        self.csv = Default::default();
        self.ephemeral_csv = None;
        self.activity = Default::default();
        self.correction = Default::default();
        self.insights = Default::default();
        self.muse = Default::default();
        self.transfer = Default::default();
        self.details = false;
        self.onboarding_tools = false;
        self.csv_guide = false;
        self.table = None;
        self.state = None;
        self.overview = None;
        self.currency = None;
        self.currency_offset = 0;
        self.started = false;
        self.busy = false;
        self.error = false;
        self.dashboard_issue = None;
        self.reader_stale = false;
    }
    fn request(&mut self, cx: &mut Context<OrdinaryStartupView>) {
        self.request_dashboard(None, cx);
    }
    fn request_dashboard(
        &mut self,
        transactions: Option<(i64, Value)>,
        cx: &mut Context<OrdinaryStartupView>,
    ) {
        self.read_dashboard(transactions, false, cx);
    }

    fn stale_reader_ready(&self, cx: &App) -> bool {
        self.reader_stale && !self.busy && !self.writing && !self.requires_reopen && !self.modal_active()
            && !self.csv.active() && !self.pending_csv(cx) && !self.correction.active()
            && !self.settings.active() && !self.period.editing() && self.example.is_none()
    }

    fn reopen_stale_reader(&mut self, cx: &mut Context<OrdinaryStartupView>) {
        if !self.stale_reader_ready(cx) { return; }
        // Never reuse old reviews, snapshots, filter presets or callback
        // generation with a newly admitted owner, even at the same revision.
        self.generation = self.generation.wrapping_add(1);
        self.owner = None;
        self.filter_presets.clear();
        self.activity.retire_reader(self.state.as_ref());
        self.correction = Default::default();
        self.settings = Default::default();
        self.transfer = Default::default();
        self.banks = Default::default();
        self.sources.reset_reviews();
        self.reader_stale = false;
        self.state = None;
        self.overview = None;
        self.read_dashboard(None, true, cx);
    }

    fn read_dashboard(
        &mut self,
        transactions: Option<(i64, Value)>,
        reopening: bool,
        cx: &mut Context<OrdinaryStartupView>,
    ) {
        if self.busy || self.requires_reopen || self.reader_stale || self.muse.picking() || self.csv.active() {
            return;
        }
        self.started = true;
        self.cancel_bank_review();
        self.table = None;
        let return_to_overview = transactions.is_none() && !reopening;
        self.insights.invalidate_reader();
        self.muse.invalidate();
        self.discard_import_review();
        self.sources.reset_reviews();
        self.busy = true;
        self.error = false;
        self.dashboard_issue = None;
        let generation = self.generation;
        let profile = self.profile.clone();
        let mut owner = self.owner.take();
        if owner.is_none() { self.filter_presets.clear(); }
        let selected = self.currency.clone();
        let month = self.month.clone();
        let task = cx.background_executor().spawn(async move {
            let mut dashboard_issue = None;
            let result = (|| {
                if owner.is_none() {
                    owner = Some(OrdinaryFinanceWorkspace::open(profile).map_err(|_| {
                        dashboard_issue = Some("Finance storage is unavailable. Check profile access and try again.");
                        FinancePublicationError::Rejected
                    })?);
                }
                let reader = owner.as_mut().ok_or(FinancePublicationError::Rejected)?.reader();
                let currency = selected.unwrap_or_else(|| "USD".into());
                let mut snapshot = reader
                    .dashboard(&month, &currency, &Utc::now().date_naive().to_string())?
                    .ok_or_else(|| {
                        dashboard_issue = Some("The saved Finance ledger cannot provide a dashboard in this workspace.");
                        FinancePublicationError::Rejected
                    })?;
                let mut overview = snapshot["overview"].take();
                if overview.is_object() {
                    overview["spendingCards"] = snapshot["spendingCards"].take();
                }
                let overview = (!overview.is_null()).then_some(overview);
                let state = snapshot["state"].take();
                let activity = transactions.map(|(revision, filter)| {
                    let page = if state["revision"] == revision {
                        reader.review_transactions(revision, &filter, 0)
                    } else {
                        Err(FinancePublicationError::Stale)
                    };
                    (revision, filter, page)
                });
                Ok::<_, FinancePublicationError>((state, currency, overview, activity))
            })();
            (owner, result, dashboard_issue)
        });
        cx.spawn(async move |this, cx| {
            let (owner, result, dashboard_issue) = task.await;
            let _ = this.update(cx, |this, cx| {
                let finance = &mut this.finance;
                if finance.generation != generation {
                    return;
                }
                finance.owner = owner;
                finance.dashboard_issue = dashboard_issue;
                finance.busy = false;
                match result {
                    Ok((state, currency, overview, activity)) => {
                        finance.reader_stale = false;
                        if return_to_overview { finance.activity = Default::default(); }
                        if !reopening { finance.insights.reset(); }
                        if reopening { finance.activity.restore_reader_scope(&state); }
                        finance.state = Some(state);
                        finance.currency = Some(currency);
                        finance.spending = Default::default();
                        finance.overview = overview;
                        if let Some((revision, filter, page)) = activity {
                            finance.finish_period_activity(revision, filter, page, cx);
                        }
                    }
                    Err(FinancePublicationError::Stale) => {
                        finance.reader_stale = true;
                        finance.activity.retire_reader(finance.state.as_ref());
                        finance.state = None;
                        finance.overview = None;
                        finance.error = true;
                    }
                    Err(FinancePublicationError::Unknown) => {
                        finance.requires_reopen = true;
                        finance.state = None;
                        finance.overview = None;
                    }
                    Err(_) => {
                        finance.activity.retire_reader(finance.state.as_ref());
                        finance.state = None;
                        finance.overview = None;
                        finance.error = true;
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    fn period_controls(&self, cx: &mut Context<OrdinaryStartupView>) -> Div {
        let Some(state) = self.state.as_ref() else { return div(); };
        let Some(accounts) = state["accounts"].as_array() else { return div(); };
        let mut controls = div().flex().flex_wrap().items_center().gap_1().child(
            finance_text("startup.finance.month", Role::Heading, self.month.clone())
                .text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).pr_2(),
        );
        if let Ok(date) = NaiveDate::parse_from_str(&format!("{}-01", self.month), "%Y-%m-%d") {
            for (key, label, next) in [
                (
                    "prev",
                    "Previous month",
                    date.checked_sub_months(Months::new(1)),
                ),
                (
                    "next",
                    "Next month",
                    date.checked_add_months(Months::new(1)),
                ),
            ] {
                let Some(month) = next
                    .map(|date| date.format("%Y-%m").to_string())
                    .filter(|s| s.len() == 7)
                else {
                    continue;
                };
                controls = controls.child(
                    Button::new(SharedString::from(format!("startup.finance.{key}")))
                        .ghost().compact()
                        .label(label)
                        .on_activate(
                            self.busy,
                            cx.listener(move |this, _, w, cx| {
                                this.finance.change_period(Some(month.clone()), None, w, cx);
                            }),
                        ),
                );
            }
        }
        let controls = controls.child(self.period.render(&self.month, period::Destination::Personal, self.busy, cx));
        let statement_codes = state["currencies"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str);
        let mut seen = std::collections::BTreeSet::new();
        let currencies: Vec<_> = ["USD"]
            .into_iter()
            .chain(statement_codes)
            .chain(accounts.iter().filter_map(|a| a["currency"].as_str()))
            .chain(state["budgetCurrencies"].as_array().into_iter().flatten().filter_map(Value::as_str))
            .chain(self.currency.as_deref())
            .filter(|code| code.len() == 3 && code.bytes().all(|b| b.is_ascii_uppercase()) && seen.insert(*code))
            .collect();
        const CODES_PER_PAGE: usize = 20;
        let last = currencies.len().saturating_sub(1) / CODES_PER_PAGE * CODES_PER_PAGE;
        let offset = self.currency_offset.min(last);
        let end = (offset + CODES_PER_PAGE).min(currencies.len());
        let mut picker = div().flex().flex_wrap().items_center().gap_1();
        if currencies.len() > CODES_PER_PAGE {
            picker = picker
                .child(Button::new("startup.finance.currency.previous")
                    .ghost().compact()
                    .label("Previous currencies")
                    .on_activate(self.busy || offset == 0, cx.listener(move |this, _, _, cx| {
                        this.finance.currency_offset = offset.saturating_sub(CODES_PER_PAGE);
                        cx.notify();
                    })))
                .child(finance_text("startup.finance.currency.range", Role::Group, format!(
                    "Selected {} · Currencies {}–{end} of {}",
                    self.currency.as_deref().unwrap_or("USD"), offset + 1, currencies.len())))
                .child(Button::new("startup.finance.currency.next")
                    .ghost().compact()
                    .label("Next currencies")
                    .on_activate(self.busy || offset == last, cx.listener(move |this, _, _, cx| {
                        this.finance.currency_offset = end;
                        cx.notify();
                    })));
        }
        for (i, code) in currencies.into_iter().enumerate().skip(offset).take(CODES_PER_PAGE) {
            let code = code.to_owned();
            let selected = self.currency.as_deref() == Some(code.as_str());
            picker = picker.child(
                finance_tab_button(Button::new(SharedString::from(format!("startup.finance.currency.{i}"))), selected, cx)
                    .label(code.clone())
                    .on_activate(
                        selected || self.busy,
                        cx.listener(move |this, _, w, cx| {
                            this.finance.change_period(None, Some(code.clone()), w, cx);
                        }),
                    ),
            );
        }
        div().w_full().flex().flex_col().gap_2().py_2()
            .child(controls).child(div().flex().flex_wrap().items_center().gap_2()
                .child(div().text_size(px(12.)).text_color(cx.theme().muted_foreground).child("Currency"))
                .child(picker))
    }
    pub(super) fn render(
        &mut self,
        cx: &mut Context<OrdinaryStartupView>,
        compatibility: bool,
    ) -> Div {
        if let Some(preview) = &self.ephemeral_csv {
            return preview.render(self.generation, cx);
        }
        if let Some(example) = &self.example {
            return example.render(&self.period, &self.spending, cx);
        }
        if self.requires_reopen {
            let message=if self.muse_uncertain {"Muse could not confirm the question process stopped. Close and reopen MuseBench before asking again."} else {"The Finance change could not be confirmed. Close and reopen MuseBench to check the saved data."};
            let mut panel = div().child(finance_text("startup.finance.notice",Role::Group,message));
            if self.pending_csv(cx) {
                panel = panel.child(Button::new("startup.finance.csv.discard_for_reopen")
                    .label("Discard local CSV draft")
                    .on_activate(self.busy, cx.listener(|this, _, w, cx| {
                        this.finance.discard_csv_for_reopen(w, cx);
                    })));
            }
            return panel.child(ephemeral_csv::open_button(self, cx));
        }
        if !self.started {
            self.request(cx);
        }
        if self.correction.active() {
            return self.correction_controls(cx);
        }
        // The importer owns the visible pane until it closes. This also keeps
        // a dashboard draft from being left hidden behind a different account.
        if self.csv.active() {
            if self.busy && !self.modal_active() {
                let status = if self.writing { "Saving the reviewed CSV..." } else { "Preparing CSV preview..." };
                return div().child(finance_text("startup.finance.csv.progress", Role::Status, status));
            }
            return self.import_controls(cx);
        }
        if self.reader_stale {
            let ready = self.stale_reader_ready(cx);
            let generation = self.generation;
            let mut panel = div().flex().flex_col().gap_3()
                .child(finance_text("startup.finance.heading", Role::Heading, "Finance"))
                .child(finance_text("startup.finance.reader.stale", Role::Status,
                    "The saved Finance ledger changed. Reopen Finance to read the current saved data. Old reviews and remembered filters expire; your current month, currency and local draft inputs remain."))
                .child(Button::new("startup.finance.reader.reopen")
                    .label("Reopen Finance")
                    .on_activate(!ready, cx.listener(move |this, _, _, cx| {
                        if this.section == super::Section::Finance
                            && this.finance.generation == generation
                            && Arc::ptr_eq(&this.finance.profile, &this.saved.profile)
                        {
                            this.finance.reopen_stale_reader(cx);
                        }
                    })));
            if !ready {
                panel = panel.child(finance_text("startup.finance.reader.reopen.blocked", Role::Status,
                    "Finish the active operation or explicitly close the credential, month or transaction edit before reopening Finance."));
            }
            if self.settings.active() { panel = panel.child(self.settings_controls(cx)); }
            if self.period.editing() {
                panel = panel.child(self.period.render(&self.month, period::Destination::Personal, self.busy, cx));
            }
            return panel.child(ephemeral_csv::open_button(self, cx));
        }
        if self.show_onboarding() {
            let today = Utc::now().date_naive().to_string();
            if self.sample_report.as_ref().is_none_or(|(day,_)|day != &today) {
                self.sample_report = musebench_core::finance::ordinary_example::FinanceExampleWorkspace::new(&today)
                    .ok().map(|sample| {
                        let mut report = sample.overview().clone();
                        report["spendingCards"] = sample.spending_cards().unwrap_or_default();
                        (today, report)
                    });
            }
            return self.onboarding(compatibility, cx);
        }
        let mut body = div().w_full().min_w_0().flex().flex_col().gap_3();
        let mut controls = div()
            .flex()
            .flex_wrap()
            .justify_between().items_center().gap_3().pb_3()
            .border_b_1().border_color(cx.theme().border)
            .child(div().flex_1().min_w(px(180.)).flex().flex_col().gap_1()
                .child(finance_text("startup.finance.heading", Role::Heading, "Finance")
                    .text_size(px(32.)).font_weight(FontWeight::SEMIBOLD))
                .child(div().text_size(px(13.)).text_color(cx.theme().muted_foreground)
                    .child("Personal finances")));
        let mut actions = div().flex().flex_wrap().items_center().gap_1()
            .child(
                Button::new("startup.finance.refresh")
                    .ghost().compact().label("Refresh")
                    .on_activate(
                        self.busy,
                        cx.listener(|this, _, w, cx| {
                            if this.finance.monthly_list() && !this.finance.correction.active() {
                                this.finance.change_period(None, None, w, cx);
                            } else {
                                this.finance.request(cx);
                            }
                        }),
                    ),
            );
        actions = actions.child(
            Button::new("startup.finance.example.open")
                .ghost().compact().label("Explore an example")
                .on_activate(
                    self.busy,
                    cx.listener(|this, _, window, cx| this.finance.explore_example(window, cx)),
                ),
        );
        if compatibility {
            actions = actions.child(
                Button::new("startup.finance.full")
                    .ghost().compact().label("More Finance tools")
                    .on_activate(
                        self.busy,
                        cx.listener(|this, _, window, cx| this.begin_compatibility(window, cx)),
                    ),
            );
        }
        actions = actions.child(ephemeral_csv::open_button(self, cx));
        controls = controls.child(actions);
        body = body.child(controls);
        if self.transfer.has_review() { return body.child(self.transfer_review_controls(cx)); }
        if self.busy && self.muse.running() { return body.child(self.muse_controls(cx)); }
        if self.busy && !self.modal_active() && !self.activity.reading() {
            let note = if self.writing {
                "Saving the reviewed Finance change…"
            } else {
                "Reading Finance…"
            };
            return body.child(finance_text("startup.finance.notice", Role::Group, note));
        }
        if let Some(page) = self.table.as_ref().filter(|table| table.archived()) {
            if self.activity.archived() {
                return body.child(self.activity_controls(cx));
            }
            return body.child(page.render(None, cx));
        }
        if self.error {
            body = body.child(finance_text(
                "startup.finance.notice",
                Role::Group,
                if let Some(issue) = self.dashboard_issue {
                    issue
                } else if compatibility {
                    "The active Finance ledger needs the full workspace."
                } else {
                    "This build could not open the active Finance ledger."
                },
            ));
            if self.owner.is_some() {
                body = body.child(self.table_controls(cx));
            }
            return body;
        }
        let read_only = self.read_only();
        if read_only {
            body = body.child(finance_text(
                "startup.finance.read.only", Role::Status,
                transfer::read_only_guidance(self.state.as_ref().unwrap_or(&Value::Null)),
            ));
        }
        if self.activity.opened() {
            body = body.child(self.activity_controls(cx));
            if self.activity_questions_ready(cx) && !read_only {
                body = body.child(self.quick_answers(cx));
            }
            return body;
        }
        if let Some(feedback) = self.correction_feedback(cx) {
            body = body.child(feedback);
        }
        if !read_only && (self.table.is_some() || self.settings.active() || self.banks.active()) {
            body = body.child(self.settings_controls(cx));
            if self.saved_provider() { body=body.child(self.bank_controls(cx)); }
        }
        let Some(state) = &self.state else {
            return body;
        };
        if let Some(table) = &self.table {
            if table.budgets() {
                body = body.child(self.budget_controls(cx));
            }
            if table.accounts() && !read_only {
                // Preserve the page behind the bank review. Cancel returns to
                // the same accounts without offering a second source action.
                if self.banks.active() {
                    return body;
                }
                if let Some(review) = self.account_review(cx) {
                    return body.child(review);
                }
                if self.sources.active_review() {
                    return body.child(self.source_controls(cx));
                }
                body = body.child(self.account_source_controls(cx));
            }
            body = body.child(table.render(Some(state), cx));
            if !read_only {
                body = body.child(self.quick_answers(cx));
            }
            return body;
        }
        body = body.child(self.primary_navigation(cx));
        body = body.child(self.period_controls(cx));
        body = self.render_overview(body, state, compatibility, cx);
        body = body.child(self.additional_table_controls(cx));
        if self.saved_provider() {
            let message = if state["linkPending"]==true {
                let link=&state["link"];
                let action=if link["reconnect"]==true {"Bank reconnection"} else {"Bank connection"};
                let mut text=if state["linkUncertain"]==true {
                    format!("{action} needs review. Check the exchange outcome in your Plaid dashboard before dismissing it.")
                } else {
                    format!("{action} is unfinished. Complete Hosted Link in your browser, then choose Check connection.")
                };
                if let Some(at)=link["expiresAt"].as_str(){text.push_str(&format!(" Link expires at {at}."));}
                if let Some(n)=link["completedExchanges"].as_u64().filter(|n|*n>0){
                    text.push_str(&format!(" {n} completed exchange{} saved.",if n==1{""}else{"s"}));
                }
                text
            } else if state["preparingCount"].as_u64().unwrap_or(0) > 0 {
                "Saved account snapshots · transaction history was still being prepared at the last sync.".into()
            } else {
                "Saved account snapshots · balances and transactions are shown as of the last sync.".into()
            };
            body = body.child(finance_text(
                "startup.finance.saved.provider",
                Role::Status,
                message,
            ));
        }
        let review = div().flex().flex_wrap().items_center().gap_1().child(
            Button::new("startup.finance.activity.open")
                .ghost().compact()
                .label("All transactions")
                .on_activate(
                    self.busy,
                    cx.listener(|this, _, w, cx| this.finance.open_activity(false, w, cx)),
                ),
        );
        let review = review.child(
            Button::new("startup.finance.review.transfers")
                .ghost().compact()
                .label("Compare transfers")
                .on_activate(
                    self.busy,
                    cx.listener(|this, _, w, cx| this.finance.compare_transfers(w, cx)),
                ),
        );
        body = body.child(review);
        let Some(accounts) = state["accounts"].as_array() else {
            return body;
        };
        body = body.child(
            finance_text(
                "startup.finance.accounts.heading",
                Role::Heading,
                "Accounts",
            )
            .text_lg(),
        );
        if accounts.is_empty() {
            body = body.child(finance_text(
                "startup.finance.accounts.empty",
                Role::Group,
                "No imported accounts.",
            ));
        }
        for (index, account) in accounts.iter().enumerate() {
            body = body.child(finance_text(
                format!("startup.finance.account.{index}"),
                Role::Group,
                format!(
                    "{} · {}",
                    account["name"].as_str().unwrap_or(""),
                    account["currency"].as_str().unwrap_or("")
                ),
            ));
        }
        body = body.child(finance_text(
            "startup.finance.accounts.transactions",
            Role::Group,
            format!("{} saved transactions", state["transactionCount"]),
        ));
        if !read_only {
            if !self.settings.active() && !self.banks.active() {
                body = body.child(finance_heading("startup.finance.connection.heading", "Sources and connections", cx))
                    .child(self.settings_controls(cx));
                if self.saved_provider() { body = body.child(self.bank_controls(cx)); }
            }
            body = body.child(self.source_controls(cx)).child(self.import_controls(cx));
        }
        body = body.child(self.transfer_controls(cx));
        body = body.child(finance_heading("startup.finance.questions.heading.group", "Questions", cx))
            .child(self.insights_controls(cx));
        if !read_only {
            body = body.child(self.muse_controls(cx));
        }
        body
    }

    fn render_overview(
        &self,
        mut body: Div,
        state: &Value,
        compatibility: bool,
        cx: &mut Context<OrdinaryStartupView>,
    ) -> Div {
        let Some(report) = &self.overview else {
            return body.child(finance_text(
                "startup.finance.overview.notice",
                Role::Group,
                if compatibility {
                    "Open the full workspace to view this currency or ledger format."
                } else {
                    "An overview is unavailable for this currency or ledger format."
                },
            ));
        };
        let formatted = &report["formatted"];
        body = body.child(finance_text(
            "startup.finance.overview.scope",
            Role::Heading,
            format!("{} · {} · {} posted transactions", self.month, self.currency.as_deref().unwrap_or(""), report["transactionCount"]),
        ).text_size(px(16.)).font_weight(FontWeight::SEMIBOLD)
            .text_color(cx.theme().foreground));
        let mut metrics = div().w_full().flex().flex_wrap().gap_2();
        for (label, key, focus) in [
            ("Net worth", "netWorth", None),
            ("Income", "income", Some("monthlyIncome")),
            ("Spending", "spending", Some("monthlySpending")),
            ("Cash flow", "cashFlow", Some("monthlyCashFlow")),
            ("Pending", "pending", Some("monthlyPending")),
        ] {
            let mut line = finance_metric_card(cx).child(finance_metric(
                format!("startup.finance.overview.{key}"), label,
                formatted[key].as_str().unwrap_or("Unavailable"), cx,
            ));
            if key == "netWorth" {
                line = line.bg(if cx.theme().is_dark() { rgb(0x263b56) } else { rgb(0xe7f1ff) });
            }
            if let Some(kind) = focus.filter(|_| formatted[key].is_string()) {
                let month = self.month.clone();
                let code = self.currency.clone().unwrap_or_default();
                let generation = self.generation;
                let revision = state["revision"].as_i64();
                line = line.child(Button::new(SharedString::from(format!("startup.finance.overview.entries.{key}")))
                    .ghost().compact().label("View entries")
                    .accessibility_label(format!("View {} entries", label.to_ascii_lowercase()))
                    .on_activate(self.busy || self.requires_reopen || self.period.editing() || code.is_empty() || revision.is_none(),
                        cx.listener(move |this, _, window, cx| {
                            let f = &mut this.finance;
                            if f.generation != generation || f.month != month || f.period.editing()
                                || f.currency.as_deref() != Some(code.as_str()) || f.example.is_some()
                                || f.state.as_ref().and_then(|s| s["revision"].as_i64()) != revision
                            { return; }
                            f.open_scoped_activity(true, code.clone(), String::new(),
                                Some(serde_json::json!({"kind":kind})), window, cx);
                        })));
            }
            metrics = metrics.child(line);
        }
        body = body.child(metrics);
        if let Some(comparison) = design::spending_comparison(report, cx) {
            body = body.child(comparison);
        }
        body = body.child(self.spending.render(&report["spendingCards"], false, cx));
        body = body.child(crate::ordinary_code_view::saved_report_details(report, Some(&mut |index, month| {
            if self.month == month { return div(); }
            let target = month.to_owned();
            let generation = self.generation;
            div().child(Button::new(("startup.finance.history.open", index))
                .ghost().compact().label("View").accessibility_label(format!("View {month}"))
                .on_activate(self.busy || self.requires_reopen || self.period.editing(),
                    cx.listener(move |this, _, window, cx| {
                        let f = &mut this.finance;
                        if f.generation == generation && !f.period.editing() {
                            f.change_period(Some(target.clone()), None, window, cx);
                        }
                    })))
        })));
        if let (Some(recurring), Some(duplicates)) =
            (state["recurringCount"].as_u64(), state["duplicateCount"].as_u64())
        {
            body = body.child(finance_text(
                "startup.finance.overview.patterns",
                Role::Group,
                format!("{recurring} possible recurring charges · {duplicates} possible duplicates"),
            ));
        }
        if let Some(count) = report["unknownBalances"].as_u64().filter(|count| *count > 0) {
            body = body.child(finance_text("startup.finance.overview.unknown", Role::Group,
                format!("Net worth includes only known balances. {count} account balances are unavailable.")));
        }
        if let Some(categories) = report["categories"]
            .as_array()
            .filter(|rows| !rows.is_empty())
        {
            body = body.child(
                finance_heading("startup.finance.categories.heading", "Spending by category", cx),
            );
            for (index, row) in categories.iter().enumerate() {
                let code = self.currency.clone().unwrap_or_default();
                let focus = serde_json::json!({"kind":"category","category":row["category"]});
                body = body.child(div().flex().flex_wrap().items_center().gap_2()
                    .child(period::category_row("startup.finance.category",index,row,report))
                    .child(Button::new(SharedString::from(format!("startup.finance.category.review.{index}")))
                        .ghost().compact().label("View transactions")
                        .on_activate(self.busy, cx.listener(move |this, _, w, cx| {
                            this.finance.open_scoped_activity(true, code.clone(), String::new(), Some(focus.clone()), w, cx);
                        }))));
            }
        } else {
            body = body.child(finance_text("startup.finance.categories.empty", Role::Group,
                "No posted category spending in this month and currency."));
        }
        body = body.child(
            Button::new("startup.finance.details")
                .ghost().compact().toggled(self.details)
                .label(if self.details {
                    "Hide detailed report"
                } else {
                    "Show detailed report"
                })
                .on_activate(
                    self.busy,
                    cx.listener(|this, _, _, cx| {
                        this.finance.details = !this.finance.details;
                        cx.notify();
                    }),
                ),
        );
        if self.details {
            body=body.child(finance_text("startup.finance.details.previous",Role::Group,format!("Previous month spending {} · {} posted transactions · {} of {} account balances unavailable",report["formatted"]["previousSpending"].as_str().unwrap_or("Unavailable"),report["transactionCount"],report["unknownBalances"],report["accountCount"])))
                .child(crate::ordinary_code_view::saved_report_details(report, None))
                .child(Button::new("startup.finance.recurring.transactions")
                    .label("Review transactions across months")
                    .on_activate(self.busy || self.requires_reopen, cx.listener(|this, _, w, cx| {
                        let code = this.finance.currency.clone().unwrap_or_default();
                        this.finance.open_scoped_activity(false, code, String::new(), None, w, cx);
                    })));
            if let Some(n) = report["omittedCategories"].as_u64().filter(|&n| n > 0) {
                body = body.child(finance_text(
                    "startup.finance.details.categories.omitted",
                    Role::Group,
                    format!("{n} more categories not shown."),
                ));
            }
        }
        body
    }
}
