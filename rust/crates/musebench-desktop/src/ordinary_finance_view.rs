use super::*;
#[path = "ordinary_finance_clear.rs"]
mod clear;
#[path = "ordinary_finance_file_view.rs"]
mod file;
#[path = "ordinary_finance_example_view.rs"]
mod example;
#[path = "ordinary_finance_mapping.rs"]
mod mapping;
use crate::ordinary_code_actor::FinanceColumns;
#[path = "ordinary_finance_overview.rs"]
mod overview;
pub(crate) use overview::saved_report_details;
#[path = "ordinary_finance_budget.rs"]
mod budget;
#[path = "ordinary_finance_sources.rs"]
mod sources;
use crate::ordinary_code_actor::{FinancePreview, FinancePreviewTicket, FinanceTicket};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Account {
    id: String,
    name: String,
    currency: String,
}
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct State {
    revision: u64,
    accounts: Vec<Account>,
    transaction_count: usize,
}
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Row {
    id: String,
    account_id: String,
    date: String,
    merchant: String,
    amount_minor: i64,
    formatted_amount: String,
    currency: String,
    category: String,
    flow: String,
    pending: bool,
}
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Filter {
    query: String,
    account_id: String,
    currency: String,
    flow: String,
    month: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Page {
    revision: u64,
    rows: Vec<Row>,
    next_cursor: Option<String>,
    total: usize,
    filter: Filter,
}
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Preview {
    id: String,
    name: String,
    rows: usize,
    added: usize,
    duplicates: usize,
    sample: Vec<Value>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PreviewResult {
    revision: u64,
    preview: Preview,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CommitResult {
    revision: u64,
    transaction_count: usize,
    added: usize,
    duplicates: usize,
}
#[derive(Clone)]
struct Binding {
    text: String,
    currency: String,
    account: String,
    positive: bool,
    columns: FinanceColumns,
    revision: u64,
    edit: u64,
}
enum Purpose {
    State,
    Page(u64, bool, Filter, u64),
    Preview(Binding),
    FilePreview(Binding),
    Commit,
    BudgetReview(budget::Binding),
    BudgetSet(budget::Reviewed),
    Sources,
    RemoveSource(u64, sources::Source),
    ClearReview(u64,u64,u64),
    ClearCancel(clear::Review),
    ClearLocal(clear::Review),
}
struct Pending {
    purpose: Purpose,
    ticket: FinanceTicket,
}
pub(super) struct FinanceUi {
    file_picker: file::Picker,
    example: example::ExampleUi,
    pub input: Entity<TextareaState>,
    pub currency: Entity<InputState>,
    pub account: Entity<InputState>,
    pub filter_query: Entity<InputState>,
    pub filter_month: Entity<InputState>,
    pub filter_currency: Entity<InputState>,
    filter_account: String,
    filter_flow: String,
    filter_epoch: u64,
    applied_filter: Option<Filter>,
    filtered_total: Option<usize>,
    pub(super) overview: overview::OverviewUi,
    pub(super) budget: budget::BudgetUi,
    sources: sources::SourceUi,
    clear: clear::ClearUi,
    mapping: mapping::MappingUi,
    positive_income: bool,
    ticket: Option<Pending>,
    portable_ticket: Option<(String, String, bool, FinanceColumns, u64, FinancePreviewTicket)>,
    portable_preview: Option<FinancePreview>,
    edit: u64,
    state: Option<State>,
    rows: Vec<Row>,
    cursor: Option<String>,
    preview: Option<(Binding, Preview)>,
    unknown: bool,
    message: String,
}
impl FinanceUi {
    pub fn new(window: &mut Window, cx: &mut Context<OrdinaryCodeView>) -> Self {
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(3, 6)
                .placeholder("Date,Description,Amount,Category,Type")
        });
        let currency = cx.new(|cx| InputState::new(window, cx).placeholder("USD"));
        currency.update(cx, |field, cx| {
            field.set_value("USD".to_owned(), window, cx)
        });
        let account = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Imported account name")
                .validate(|s, _| s.encode_utf16().count() <= 80 && !s.contains('\0'))
        });
        Self {
            file_picker: file::Picker::default(),
            example: example::ExampleUi::default(),
            filter_query: cx
                .new(|cx| InputState::new(window, cx).placeholder("Merchant or category")),
            filter_month: cx
                .new(|cx| InputState::new(window, cx).placeholder("All months (YYYY-MM)")),
            filter_currency: cx.new(|cx| InputState::new(window, cx).placeholder("All currencies")),
            filter_account: String::new(),
            filter_flow: String::new(),
            filter_epoch: 0,
            applied_filter: None,
            filtered_total: None,
            overview: overview::OverviewUi::new(window, cx),
            budget: budget::BudgetUi::new(window, cx),
            sources: sources::SourceUi::default(),
            clear: clear::ClearUi::default(),
            input,
            currency,
            account,
            mapping: mapping::MappingUi::new(window,cx),
            positive_income: false,
            ticket: None,
            portable_ticket: None,
            portable_preview: None,
            edit: 0,
            state: None,
            rows: vec![],
            cursor: None,
            preview: None,
            unknown: false,
            message: String::new(),
        }
    }
    pub fn filter_changed(&mut self) {
        self.clear = clear::ClearUi::default();
        self.filter_epoch = self.filter_epoch.saturating_add(1);
        self.rows.clear();
        self.cursor = None;
        self.applied_filter = None;
        self.filtered_total = None;
    }
    fn filter(&self, cx: &Context<OrdinaryCodeView>) -> Filter {
        Filter {
            query: self.filter_query.read(cx).value().to_string(),
            month: self.filter_month.read(cx).value().to_string(),
            currency: self.filter_currency.read(cx).value().to_string(),
            account_id: self.filter_account.clone(),
            flow: self.filter_flow.clone(),
        }
    }
    pub fn changed(&mut self) {
        self.clear = clear::ClearUi::default();
        self.edit = self.edit.saturating_add(1);
        self.preview = None;
        self.portable_preview = None;
        self.overview.changed();
    }
    pub fn composing(&self, window: &mut Window, cx: &mut Context<OrdinaryCodeView>) -> bool {
        self.mapping.composing(window,cx) || self.budget.composing(window,cx) || self.input
            .update(cx, |v, cx| v.marked_text_range(window, cx).is_some())
            || self
                .currency
                .update(cx, |v, cx| v.marked_text_range(window, cx).is_some())
            || self
                .account
                .update(cx, |v, cx| v.marked_text_range(window, cx).is_some())
    }
    pub fn has_unsaved(&self, cx: &Context<OrdinaryCodeView>) -> bool {
        self.mapping.value(cx)!=FinanceColumns::default() || !self.input.read(cx).value().is_empty() || !self.account.read(cx).value().is_empty() || self.budget.has_unsaved(cx)
    }
    pub fn busy(&self) -> bool {
        self.file_picker.busy() || self.ticket.is_some() || self.portable_ticket.is_some() || self.overview.busy() || self.example.busy()
    }
    fn matches(&self, b: &Binding, cx: &Context<OrdinaryCodeView>) -> bool {
        self.edit == b.edit
            && self.input.read(cx).value().as_ref() == b.text
            && self.currency.read(cx).value().as_ref() == b.currency
            && self.account.read(cx).value().as_ref() == b.account
            && self.mapping.value(cx) == b.columns
            && self.positive_income == b.positive
            && self
                .state
                .as_ref()
                .is_some_and(|s| s.revision == b.revision)
    }
    fn start(&mut self, actor: &OrdinaryCodeActor, params: Value, purpose: Purpose) {
        if self.ticket.is_some()
            || self.portable_ticket.is_some()
            || self.overview.busy()
            || self.example.busy()
            || self.unknown
        {
            return;
        }
        if matches!(&purpose, Purpose::State | Purpose::Commit | Purpose::BudgetSet(_) | Purpose::Sources) {
            self.sources = sources::SourceUi::default();
        }
        if !matches!(&purpose, Purpose::ClearReview(..) | Purpose::ClearCancel(_) | Purpose::ClearLocal(_)) {
            self.clear = clear::ClearUi::default();
        }
        match actor.finance_request(params) {
            Ok(ticket) => self.ticket = Some(Pending { purpose, ticket }),
            Err(_) => self.message = "Finance is unavailable. Your input is retained.".into(),
        }
    }
    pub fn poll(&mut self, window: &mut Window, cx: &mut Context<OrdinaryCodeView>) -> bool {
        if self.example.poll() { return true; }
        if self.overview.poll(&self.state, &self.currency, window, cx) {
            self.message = std::mem::take(&mut self.overview.notice);
            return true;
        }
        if let Some((text, currency, positive, columns, edit, ticket)) = self.portable_ticket.take() {
            let Some(result) = ticket.poll() else {
                self.portable_ticket = Some((text, currency, positive, columns, edit, ticket));
                return false;
            };
            if self.composing(window, cx)
                || self.edit != edit
                || self.input.read(cx).value().as_ref() != text
                || self.currency.read(cx).value().as_ref() != currency
                || self.mapping.value(cx) != columns
                || self.positive_income != positive
            {
                self.portable_preview = None;
                self.message = "Input changed; preview again.".into();
            } else {
                match result {
                    Ok(Some(value)) => {
                        self.message = value
                            .message
                            .clone()
                            .unwrap_or_else(|| "Preview only; nothing was saved.".into());
                        self.portable_preview = Some(value);
                    }
                    _ => {
                        self.portable_preview = None;
                        self.message =
                            "Preview unavailable. Your pasted text is still here.".into();
                    }
                }
            }
            return true;
        }
        let Some(pending) = self.ticket.take() else {
            return false;
        };
        let Some(result) = pending.ticket.poll() else {
            self.ticket = Some(pending);
            return false;
        };
        match (pending.purpose, result) {
            (Purpose::ClearReview(revision,edit,epoch),result) => self.show_clear_review(revision,edit,epoch,result),
            (Purpose::ClearCancel(review),result) => self.finish_clear_cancel(review,result),
            (Purpose::ClearLocal(review),result) => self.finish_clear(review,result),
            (Purpose::Sources, result) => self.show_imported_sources(result),
            (Purpose::RemoveSource(revision, source), result) => self.finish_source_removal(revision, source, result),
            (Purpose::BudgetReview(binding), result) => { self.budget.review_result(binding,result,&self.state,&self.currency,&self.overview.month,window,cx); },
            (Purpose::BudgetSet(reviewed), result) => { self.budget.set_result(reviewed,result,&mut self.state,&mut self.unknown,&mut self.message); self.overview.changed(); self.filter_changed(); self.preview=None; },
            (Purpose::State, Ok(value)) => match serde_json::from_value::<State>(value) {
                Ok(state)
                    if state.accounts.len() <= 100
                        && state.transaction_count <= 25000
                        && state.accounts.iter().all(|a| {
                            a.id.len() <= 250 && a.name.len() <= 800 && a.currency.len() == 3
                        }) =>
                {
                    self.overview.changed();
                    self.state = Some(state);
                    self.filter_account.clear();
                    self.filter_changed();
                    self.preview = None;
                    self.message = "Finance loaded from this native profile.".into();
                }
                _ => self.message = "Saved Finance data could not be read.".into(),
            },
            (Purpose::Page(revision, append, filter, epoch), Ok(value)) => {
                match serde_json::from_value::<Page>(value) {
                    Ok(page)
                        if page.revision == revision
                            && page.filter == filter
                            && self.filter_epoch == epoch
                            && self.filter(cx) == filter
                            && page.total <= 25000
                            && page.rows.len() <= page.total
                            && self.state.as_ref().is_some_and(|s| s.revision == revision)
                            && page.rows.len() <= 25
                            && page.next_cursor.as_ref().is_none_or(|s| s.len() <= 250)
                            && page.rows.iter().all(|r| {
                                r.id.len() <= 250
                                    && r.account_id.len() <= 250
                                    && r.date.len() <= 32
                                    && r.merchant.len() <= 800
                                    && r.currency.len() == 3
                                    && r.amount_minor.unsigned_abs() <= 100_000_000_000
                                    && !r.formatted_amount.is_empty()
                                    && r.formatted_amount.len() <= 128
                                    && r.category.len() <= 400
                                    && matches!(
                                        r.flow.as_str(),
                                        "expense" | "income" | "transfer" | "refund"
                                    )
                            }) =>
                    {
                        if !append {
                            self.rows.clear();
                        }
                        if self.rows.len() + page.rows.len() <= 25000 {
                            self.rows.extend(page.rows);
                            self.cursor = page.next_cursor;
                            self.filtered_total = Some(page.total);
                            self.applied_filter = Some(filter);
                        }
                        self.message = "Saved transactions loaded.".into();
                    }
                    _ => self.message = "Saved transactions changed; reload Finance.".into(),
                }
            }
            (Purpose::Preview(binding) | Purpose::FilePreview(binding), Ok(value)) => {
                match serde_json::from_value::<PreviewResult>(value) {
                    Ok(v)
                        if v.revision == binding.revision
                            && v.preview.id.len() <= 250
                            && v.preview.name.len() <= 800
                            && v.preview.rows <= 10000
                            && v.preview.added.checked_add(v.preview.duplicates)
                                == Some(v.preview.rows)
                            && v.preview.sample.len() <= 6
                            && v.preview.sample.iter().all(|row| {
                                row.get("formattedAmount")
                                    .and_then(Value::as_str)
                                    .is_some_and(|v| !v.is_empty() && v.len() <= 128)
                                    && row
                                        .get("date")
                                        .and_then(Value::as_str)
                                        .is_some_and(|v| v.len() <= 32)
                                    && row
                                        .get("merchant")
                                        .and_then(Value::as_str)
                                        .is_some_and(|v| v.len() <= 800)
                                    && row.get("flow").and_then(Value::as_str).is_some_and(|v| {
                                        matches!(v, "expense" | "income" | "transfer" | "refund")
                                    })
                            })
                            && !self.composing(window, cx)
                            && self.matches(&binding, cx) =>
                    {
                        self.preview = Some((binding, v.preview));
                        self.message = "Review the counts before importing.".into();
                    }
                    _ => self.message = "Input or saved Finance changed; preview again.".into(),
                }
            }
            (Purpose::Commit, Ok(value)) => match serde_json::from_value::<CommitResult>(value) {
                Ok(v) if v.transaction_count <= 25000 => {
                    self.overview.changed();
                    self.state = None;
                    self.filter_changed();
                    self.preview = None;
                    self.message = format!(
                        "Imported {} transactions; {} duplicates skipped. Reload Finance to see saved transactions (revision {}).",
                        v.added, v.duplicates, v.revision
                    );
                }
                _ => {
                    self.unknown = true;
                    self.message="Import could not be confirmed. Review saved Finance before retrying in a new window.".into();
                }
            },
            (Purpose::FilePreview(_), Err(HostError::Conflict)) => {
                self.preview = None;
                self.message = "The CSV exceeds the 2 MiB file limit. Split it into smaller CSV files and preview each separately.".into();
            }
            (Purpose::Commit, Err(HostError::UnknownOutcome | HostError::Disconnected)) => {
                self.unknown = true;
                self.preview = None;
                self.message="Import could not be confirmed. Review saved Finance before retrying in a new window.".into();
            }
            (_, Err(_)) => {
                self.preview = None;
                self.message =
                    "Finance request was rejected or the saved data changed. Reload and try again."
                        .into();
            }
        }
        true
    }
}
impl OrdinaryCodeView {
    pub(super) fn finance_controls(
        &mut self,
        mut panel: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        if self.finance.example.open {return self.finance_example_controls(panel,cx);}
        let busy = self.closing
            || self.actor_stopped
            || self.finance.file_picker.busy()
            || self.finance.example.busy()
            || self.finance.ticket.is_some()
            || self.finance.portable_ticket.is_some()
            || self.finance.overview.busy();
        panel=panel.child(div().id("ordinary.finance.heading").role(Role::Heading).aria_label("Offline Finance").child("Offline Finance"))
            .child("Import transactions into protected storage for this native profile.")
            .child(Button::new("ordinary.finance.example.open").label("Explore a fictional example").on_activate(busy, cx.listener(|this,_,window,cx|{
                if this.closing||this.actor_stopped||this.finance.busy(){return;}
                if this.finance.composing(window,cx)||this.finance.overview.composing(window,cx){this.finance.message="Finish composing before opening the example.".into();cx.notify();return;}
                this.finance.example.show(&this.actor);cx.notify();
            })))
            .child(Button::new("ordinary.finance.load").label("Load saved Finance").on_activate(busy||self.finance.unknown, cx.listener(|this,_,_,cx|{this.finance.start(&this.actor,json!({"operation":"state"}),Purpose::State);cx.notify();})))
            .child(Textarea::new(&self.finance.input).aria_label("Transaction CSV").disabled(busy))
            .child(Input::new(&self.finance.currency).aria_label("Three-letter currency").disabled(busy))
            .child(Input::new(&self.finance.account).aria_label("Imported account name").disabled(busy))
            .child(Button::new("ordinary.finance.portable.preview").label("Preview CSV without saving").on_activate(busy, cx.listener(|this,_,window,cx|{
                if this.finance.composing(window,cx){this.finance.message="Finish composing before previewing.".into();cx.notify();return;}
                let text=this.finance.input.read(cx).value().to_string();let currency=this.finance.currency.read(cx).value().to_string();let positive=this.finance.positive_income;let columns=this.finance.mapping.value(cx);
                if !columns.valid(){this.finance.message="Choose Date, Description and Amount columns (up to 200 characters each).".into();}
                else if text.len()>65536 {this.finance.message="CSV is too large; paste up to 64 KiB of UTF-8 text.".into();}
                else {match this.actor.finance_preview_columns(text.clone(),currency.clone(),positive,Some(columns.clone())){Ok(ticket)=>{this.finance.portable_ticket=Some((text,currency,positive,columns,this.finance.edit,ticket));this.finance.portable_preview=None;this.finance.preview=None;this.finance.message="Preparing preview...".into();},Err(_)=>this.finance.message="Preview could not start; your text is retained.".into()}}cx.notify();})))
            .child(Button::new("ordinary.finance.sign").label(if self.finance.positive_income{"Positive amounts are income"}else{"Positive amounts are expenses"}).on_activate(busy, cx.listener(|this,_,_,cx|{this.finance.positive_income=!this.finance.positive_income;this.finance.changed();cx.notify();})))
            .child(Button::new("ordinary.finance.file.preview").label("Choose CSV and preview…").on_activate(busy||self.finance.state.is_none()||self.finance.unknown, cx.listener(|this,_,window,cx|{this.choose_finance_csv(window,cx);cx.notify();})))
            .child(Button::new("ordinary.finance.preview").label("Preview import").on_activate(busy||self.finance.state.is_none()||self.finance.unknown, cx.listener(|this,_,window,cx|{
                if this.finance.composing(window,cx){this.finance.message="Finish composing before previewing.".into();cx.notify();return;}
                let Some(revision)=this.finance.state.as_ref().map(|s|s.revision)else{return;};
                let binding=Binding{text:this.finance.input.read(cx).value().to_string(),currency:this.finance.currency.read(cx).value().to_string(),account:this.finance.account.read(cx).value().to_string(),positive:this.finance.positive_income,columns:this.finance.mapping.value(cx),revision,edit:this.finance.edit};
                if !binding.columns.valid(){this.finance.message="Choose Date, Description and Amount columns (up to 200 characters each).".into();}else if binding.text.len()>60000||binding.account.trim().is_empty(){this.finance.message="Name the imported account and paste up to 60 KiB of CSV.".into();}else{let params=json!({"operation":"preview","text":binding.text,"currency":binding.currency,"positive":if binding.positive{"income"}else{"expense"},"accountName":binding.account,"columns":binding.columns});this.finance.preview=None;this.finance.portable_preview=None;this.finance.start(&this.actor,params,Purpose::Preview(binding));}cx.notify();})))
            .child(Button::new("ordinary.finance.clear").label("Clear import fields").on_activate(busy, cx.listener(|this,_,window,cx|{if this.finance.composing(window,cx){this.finance.message="Finish composing before clearing.".into();return;}this.finance.input.update(cx,|v,cx|v.set_value(String::new(),window,cx));this.finance.account.update(cx,|v,cx|v.set_value(String::new(),window,cx));this.finance.currency.update(cx,|v,cx|v.set_value("USD".to_owned(),window,cx));this.finance.positive_income=false;this.finance.mapping.reset(window,cx);this.finance.changed();cx.notify();})));
        panel = self.finance_mapping_controls(panel,busy,cx);
        panel = self.finance_overview_controls(panel, cx);
        panel = self.finance_source_controls(panel, cx);
        panel = self.finance_clear_controls(panel, cx);
        panel = self.finance_budget_controls(panel, cx);
        if let Some(preview) = &self.finance.portable_preview {
            if preview.ok {
                panel = panel.child(format!(
                    "{} transactions · showing {} · preview only",
                    preview.count.unwrap_or(0),
                    preview.rows.len()
                ));
                for (i, row) in preview.rows.iter().enumerate() {
                    let label = format!(
                        "{} · {} · {} · {} · {}",
                        row.date, row.description, row.amount, row.category, row.flow
                    );
                    panel = panel.child(
                        div()
                            .id(SharedString::from(format!(
                                "ordinary.finance.portable.row.{i}"
                            )))
                            .role(Role::Group)
                            .aria_label(label.clone())
                            .child(label),
                    );
                }
            }
        }
        if let Some((binding, preview)) = &self.finance.preview {
            let binding = binding.clone();
            let preview = preview.clone();
            for (i, row) in preview.sample.iter().enumerate() {
                let label = format!(
                    "{} · {} · {} · {}",
                    row["date"].as_str().unwrap_or(""),
                    row["merchant"].as_str().unwrap_or(""),
                    row["formattedAmount"].as_str().unwrap_or(""),
                    row["flow"].as_str().unwrap_or("")
                );
                panel = panel.child(
                    div()
                        .id(SharedString::from(format!(
                            "ordinary.finance.import.sample.{i}"
                        )))
                        .role(Role::Group)
                        .aria_label(label.clone())
                        .child(label),
                );
            }
            let counts=format!("{} rows · {} new · {} duplicates",preview.rows,preview.added,preview.duplicates);
            panel=panel.child(div().id("ordinary.finance.preview.counts").role(Role::Label).aria_label(counts.clone()).aria_value(counts.clone()).child(counts)).child(Button::new("ordinary.finance.commit").label("Import transactions").on_activate(busy||self.finance.unknown||preview.added==0, cx.listener(move|this,_,window,cx|{if this.finance.composing(window,cx)||!this.finance.matches(&binding,cx){this.finance.preview=None;this.finance.message="Input changed; preview again.".into();}else{this.finance.start(&this.actor,json!({"operation":"commit","previewId":preview.id,"revision":binding.revision,"columns":binding.columns}),Purpose::Commit);}cx.notify();})));
        }
        if let Some(state) = &self.finance.state {
            let revision = state.revision;
            let account_label = state
                .accounts
                .iter()
                .find(|a| a.id == self.finance.filter_account)
                .map(|a| a.name.clone())
                .unwrap_or_else(|| "All accounts".into());
            panel=panel.child(format!("{} saved transactions · {} accounts",state.transaction_count,state.accounts.len()))
                .child(Input::new(&self.finance.filter_query).aria_label("Search merchants or categories").disabled(busy))
                .child(Input::new(&self.finance.filter_month).aria_label("Filter month YYYY-MM").disabled(busy))
                .child(Input::new(&self.finance.filter_currency).aria_label("Filter currency").disabled(busy))
                .child(Button::new("ordinary.finance.filter.account").label(format!("Account: {account_label}")).on_activate(busy, cx.listener(|this,_,_,cx|{let Some(state)=this.finance.state.as_ref() else { return; };let accounts=&state.accounts;let next=accounts.iter().position(|a|a.id==this.finance.filter_account).map(|i|i+1).unwrap_or(0);this.finance.filter_account=accounts.get(next).map(|a|a.id.clone()).unwrap_or_default();this.finance.filter_changed();cx.notify();})))
                .child(Button::new("ordinary.finance.filter.flow").label(format!("Flow: {}",if self.finance.filter_flow.is_empty(){"All"}else{&self.finance.filter_flow})).on_activate(busy, cx.listener(|this,_,_,cx|{let next=match this.finance.filter_flow.as_str(){""=>"expense","expense"=>"income","income"=>"transfer","transfer"=>"refund",_=>""};this.finance.filter_flow=next.into();this.finance.filter_changed();cx.notify();})))
                .child(Button::new("ordinary.finance.transactions").label("Show saved transactions").on_activate(busy||self.finance.unknown, cx.listener(move|this,_,window,cx|{
                    if this.finance.filter_query.update(cx,|v,cx|v.marked_text_range(window,cx).is_some())||this.finance.filter_month.update(cx,|v,cx|v.marked_text_range(window,cx).is_some())||this.finance.filter_currency.update(cx,|v,cx|v.marked_text_range(window,cx).is_some()){this.finance.message="Finish composing before searching.".into();return;}
                    let filter=this.finance.filter(cx);let epoch=this.finance.filter_epoch;this.finance.start(&this.actor,json!({"operation":"transactions","revision":revision,"filter":filter}),Purpose::Page(revision,false,filter,epoch));cx.notify();})));
            if let Some(total) = self.finance.filtered_total {
                panel = panel.child(format!(
                    "{} matching transactions · {} shown",
                    total,
                    self.finance.rows.len()
                ));
            }
            for account in &state.accounts {
                panel = panel.child(format!("{} · {}", account.name, account.currency));
            }
        }
        for (i, row) in self.finance.rows.iter().enumerate() {
            let label = format!(
                "{} · {} · {} · {} · {}{}",
                row.date,
                row.merchant,
                row.formatted_amount,
                row.category,
                row.flow,
                if row.pending { " · pending" } else { "" }
            );
            panel = panel.child(
                div()
                    .id(SharedString::from(format!("ordinary.finance.row.{i}")))
                    .role(Role::Group)
                    .aria_label(label.clone())
                    .child(label),
            );
        }
        if let (Some(state), Some(cursor)) = (&self.finance.state, &self.finance.cursor) {
            let revision = state.revision;
            let cursor = cursor.clone();
            let Some(filter) = self.finance.applied_filter.clone() else {
                return panel;
            };
            let epoch = self.finance.filter_epoch;
            panel = panel.child(
                Button::new("ordinary.finance.more")
                    .label("More saved transactions")
                    .on_activate(busy || self.finance.unknown, cx.listener(move |this, _, _, cx| {
                        this.finance.start(
                            &this.actor,
                            json!({"operation":"transactions","revision":revision,"cursor":cursor,"filter":filter}),
                            Purpose::Page(revision, true, filter.clone(), epoch),
                        );
                        cx.notify();
                    })),
            );
        }
        if !self.finance.message.is_empty() {
            panel = panel.child(
                div()
                    .id("ordinary.finance.message")
                    .role(Role::Status)
                    .aria_label(self.finance.message.clone())
                    .child(self.finance.message.clone()),
            );
        }
        panel
    }
}
