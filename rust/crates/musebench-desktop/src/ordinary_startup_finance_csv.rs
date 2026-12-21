use super::{finance_text, FinanceBrowse, OrdinaryStartupView};
use crate::ordinary_code_actor::{
    finance_mapping_fields::{MappingFields, LABELS},
    FinanceColumns,
};
use crate::{
    accessibility::DirectButtonActivation,
    ordinary_finance_chosen_csv::{Choice, ChosenFinanceCsv, CsvChooser},
};
use chrono::{NaiveDate, SecondsFormat, Utc};
use gpui_kit::{
    component::{
        button::Button,
        input::{Input, InputEvent, InputState, Textarea, TextareaState},
    },
    *,
};
use musebench_core::finance::ordinary_amount::OrdinaryCurrency;
use musebench_platform::ordinary_profile::FinancePublicationError;
use serde_json::{json, Value};
use std::time::Duration;
#[path = "ordinary_startup_finance_csv_diagnostics.rs"]
mod diagnostics;

pub(super) fn next_csv_format(format: &str) -> &'static str {
    match format {
        "standard" => "comma-decimal",
        "comma-decimal" => "grouped-period",
        "grouped-period" => "grouped-comma",
        _ => "standard",
    }
}

pub(super) fn csv_format_label(format: &str) -> &'static str {
    match format {
        "standard" => "Comma CSV · 12.34 · no grouping",
        "comma-decimal" => "Semicolon CSV · 12,34 · no grouping",
        "grouped-period" => "Comma CSV · 1,234.56 · grouping",
        "grouped-comma" => "Semicolon CSV · 1.234,56 · grouping",
        _ => "Unknown CSV format",
    }
}

#[derive(Clone, PartialEq, Eq)]
struct Binding {
    columns: FinanceColumns,
    edit: u64,
    options_edit: u64,
    revision: i64,
    account: String,
    currency: String,
    income: bool,
    csv_format: &'static str,
}
// Only form defaults survive a successful import. A new draft must acquire its
// own input, revision, edit counter, preview and approval.
struct ImportDefaults {
    account_id: String,
    account: String,
    currency: String,
    income: bool,
    csv_format: &'static str,
    columns: FinanceColumns,
}
impl ImportDefaults {
    fn from_review(binding: &Binding, review: &Value) -> Option<Self> {
        let id = review["preview"]["sample"][0]["accountId"].as_str()?;
        if id.is_empty() {
            return None;
        }
        Some(Self {
            account_id: id.to_owned(),
            account: binding.account.clone(),
            currency: binding.currency.clone(),
            income: binding.income,
            csv_format: binding.csv_format,
            columns: binding.columns.clone(),
        })
    }
    fn applies_to(&self, account: Option<&str>, currency: Option<&str>) -> bool {
        account.is_none_or(|id| id == self.account_id)
            && currency.is_none_or(|code| code == self.currency)
    }
    fn still_present(&self, state: &Value) -> bool {
        state["accounts"].as_array().is_some_and(|accounts| {
            accounts.iter().any(|row| {
                row["id"] == self.account_id && row["name"] == self.account
                    && row["currency"] == self.currency
            })
        })
    }
}

// A closed CSV draft keeps only bounded options in this FinanceBrowse session.
// Matching saved account identities prevent defaults from reaching another
// account or a newly created account with the same name.
struct DraftOptions {
    account: String,
    currency: String,
    account_ids: Vec<String>,
    origin_account: Option<String>,
    origin_currency: Option<String>,
    income: bool,
    csv_format: &'static str,
    columns: FinanceColumns,
    map_expanded: bool,
}
impl DraftOptions {
    fn account_scope(state: &Value, account: &str, currency: &str) -> Option<Vec<String>> {
        let mut ids = Vec::new();
        for row in state["accounts"].as_array()? {
            if row["name"] == account && row["currency"] == currency {
                let id = row["id"].as_str().filter(|id| !id.is_empty() && id.len() <= 250)?;
                ids.push(id.to_owned());
            }
        }
        ids.sort();
        Some(ids)
    }
    fn current(&self, state: &Value, origin_account: Option<&str>, origin_currency: Option<&str>) -> bool {
        self.origin_account.as_deref() == origin_account
            && self.origin_currency.as_deref() == origin_currency
            && Self::account_scope(state, &self.account, &self.currency).as_ref() == Some(&self.account_ids)
    }
}
struct Form {
    mapping: MappingFields,
    map_expanded: bool,
    paste_expanded: bool,
    pasted: Entity<TextareaState>,
    saved_paste: Option<u64>,
    edit: u64,
    options_edit: u64,
    account: Entity<InputState>,
    currency: Entity<InputState>,
    income: bool,
    csv_format: &'static str,
    _changes: Vec<Subscription>,
}
struct ReviewedCsv {
    binding: Binding,
    value: Value,
    pasted: bool,
    rows_page: Option<Value>,
}
#[derive(Clone, Copy, PartialEq, Eq)]
struct RowPageKey {
    filter: &'static str,
    offset: usize,
}
impl RowPageKey {
    fn from_value(page: &Value) -> Option<Self> {
        let filter = match page["filter"].as_str()? {
            "all" => "all",
            "new" => "new",
            "duplicates" => "duplicates",
            "repeated" => "repeated",
            _ => return None,
        };
        Some(Self { filter, offset: usize::try_from(page["offset"].as_u64()?).ok()? })
    }
    fn validates(self, page: &Value, preview: &Value, currency: &str) -> bool {
        let total = match self.filter {
            "all" => &preview["rows"],
            "new" => &preview["added"],
            "duplicates" => &preview["duplicates"],
            "repeated" => &preview["impact"]["repeatedRows"],
            _ => return false,
        };
        let (Some(total), Some(rows), Some(source_rows)) = (total.as_u64(), page["rows"].as_array(), preview["rows"].as_u64()) else { return false; };
        if source_rows > 10000 || total > source_rows { return false; }
        let offset = self.offset as u64;
        if Self::from_value(page) != Some(self) || page["currency"] != currency || page["total"] != total
            || !offset.is_multiple_of(20) || offset > total || (offset != 0 && offset == total)
            || rows.len() as u64 != (total - offset).min(20)
        { return false; }
        let mut previous = 1;
        for row in rows {
            let (Some(record), Some(duplicate), Some(repeated)) = (row["record"].as_u64(), row["duplicate"].as_bool(), row["repeated"].as_bool()) else { return false; };
            if record <= previous || record > source_rows + 1
                || (self.filter == "new" && duplicate) || (self.filter == "duplicates" && !duplicate) || (self.filter == "repeated" && !repeated)
                || ["date", "merchant", "category", "flow", "amount"].iter().any(|key| !row[*key].is_string())
            { return false; }
            previous = record;
        }
        let end = offset + rows.len() as u64;
        page["nextOffset"] == (end < total).then_some(json!(end)).unwrap_or(Value::Null)
            && page["previousOffset"] == (offset > 0).then_some(json!(offset.saturating_sub(20))).unwrap_or(Value::Null)
    }
}
// The last page starts at a 20-row boundary, including for exact multiples.
fn last_row_page(total: u64) -> Option<usize> {
    total.checked_sub(1).and_then(|n| usize::try_from(n / 20 * 20).ok())
}

#[cfg(test)]
mod row_navigation_tests {
    use super::last_row_page;
    #[::core::prelude::v1::test]
    fn last_page_handles_empty_and_page_boundaries() {
        assert_eq!(last_row_page(0), None);
        assert_eq!(last_row_page(1), Some(0));
        assert_eq!(last_row_page(20), Some(0));
        assert_eq!(last_row_page(21), Some(20));
        assert_eq!(last_row_page(10000), Some(9980));
    }
}

enum PreviewFailure {
    Parse(diagnostics::Diagnostic),
    Rejected,
    FileRead,
    FileEmpty,
    FileEncoding,
    FileTooLarge,
    SelectionChanged,
    Stale,
    Unknown,
    Unavailable,
}
impl PreviewFailure {
    fn feedback(&self) -> String {
        match self {
            Self::Parse(diagnostic) => diagnostic.preview_feedback(),
            Self::Rejected => "The CSV review could not be verified. Check the import settings, ledger limits and required columns, then preview again. No transactions were imported.".into(),
            Self::FileTooLarge => "The CSV exceeds the 2 MiB file limit. Split it into smaller CSV files and preview each separately.".into(),
            Self::FileEmpty => "The selected CSV is empty. Choose a CSV with transaction rows.".into(),
            Self::FileEncoding => "The selected CSV is not valid UTF-8. Save it as UTF-8 and choose it again.".into(),
            Self::FileRead => "The selected file could not be read or verified. Choose a nonempty UTF-8 CSV no larger than 2 MiB and keep it unchanged while previewing. If it is larger, split it into smaller CSV files and preview each separately.".into(),
            Self::SelectionChanged => "The import settings or selected file changed. Review the CSV again.".into(),
            Self::Stale => "The saved ledger changed. Close CSV import, choose Reopen Finance, then preview again.".into(),
            Self::Unknown => "Reopen Finance to verify the saved ledger before reviewing another CSV.".into(),
            Self::Unavailable => "CSV review is unavailable for this saved ledger. Close the importer and refresh Finance.".into(),
        }
    }
}
fn preview_result(result: Result<Option<Value>, FinancePublicationError>, text: &str, options: &Value) -> Result<Value, PreviewFailure> {
    match result {
        Ok(Some(value)) => Ok(value),
        Ok(None) => Err(PreviewFailure::Unavailable),
        Err(FinancePublicationError::Rejected) => Err(diagnostics::diagnose(text, options)
            .map(PreviewFailure::Parse).unwrap_or(PreviewFailure::Rejected)),
        Err(FinancePublicationError::Stale) => Err(PreviewFailure::Stale),
        Err(FinancePublicationError::Unknown) => Err(PreviewFailure::Unknown),
    }
}
fn imported_month(review: &Value, current: &str) -> String {
    review["preview"]["sample"]
        .as_array()
        .and_then(|rows| rows.first())
        .and_then(|row| row["date"].as_str())
        .and_then(|date| NaiveDate::parse_from_str(date, "%Y-%m-%d").ok())
        .map(|date| date.format("%Y-%m").to_string())
        .unwrap_or_else(|| current.to_owned())
}
fn confirmed_dashboard(mut snapshot: Value, revision: &Value) -> Option<(Value, Option<Value>)> {
    let revision = revision.as_u64()?;
    if !snapshot["state"].is_object() || snapshot["state"]["revision"].as_u64() != Some(revision) {
        return None;
    }
    let overview = snapshot["overview"].take();
    Some((
        snapshot["state"].take(),
        (!overview.is_null()).then_some(overview),
    ))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn repeat_csv_defaults_require_the_same_saved_account() {
        let binding = Binding {
            columns: FinanceColumns {
                amount: "Signed amount".into(),
                category: String::new(),
                ..Default::default()
            },
            edit: 8,
            options_edit: 0,
            revision: 42,
            account: "Checking".into(),
            currency: "CAD".into(),
            income: true,
            csv_format: "comma-decimal",
        };
        let mut edited = binding.clone();
        edited.options_edit += 2;
        // Returning to the same displayed options does not revive an old review.
        assert!(edited != binding);
        let review = json!({"preview":{"sample":[{"accountId":"csv-first-account"}]}});
        let last = ImportDefaults::from_review(&binding, &review).unwrap();
        assert!(last.income);
        assert_eq!(last.columns, binding.columns);
        let state = json!({"revision":43,"accounts":[{
            "id":"csv-first-account","name":"Checking","currency":"CAD"
        }]});
        assert!(last.still_present(&state));
        assert!(last.applies_to(Some("csv-first-account"), Some("CAD")));
        assert!(last.applies_to(None, None));
        assert!(!last.applies_to(Some("another-account"), Some("CAD")));
        assert!(!last.applies_to(None, Some("USD")));
        let draft = DraftOptions {
            account: "Checking".into(),
            currency: "CAD".into(),
            account_ids: vec!["csv-first-account".into()],
            origin_account: Some("csv-first-account".into()),
            origin_currency: Some("CAD".into()),
            income: true,
            csv_format: "comma-decimal",
            columns: binding.columns.clone(),
            map_expanded: true,
        };
        assert!(draft.current(&state, Some("csv-first-account"), Some("CAD")));
        assert!(!draft.current(&state, Some("another-account"), Some("CAD")));
        assert!(!draft.current(&state, Some("csv-first-account"), Some("USD")));
        for key in ["id", "name", "currency"] {
            let mut changed = state.clone();
            changed["accounts"][0][key] = json!("other");
            assert!(!last.still_present(&changed));
        }
        assert!(!last.still_present(&json!({"accounts":[]})));
        assert!(ImportDefaults::from_review(&binding, &json!({"preview":{"sample":[]}})).is_none());
    }

    #[::core::prelude::v1::test]
    fn import_destination_uses_first_original_sample_even_for_duplicates() {
        let review = json!({"preview":{"added":0,"duplicates":2,"sample":[{"date":"2021-02-28"},{"date":"2025-11-01"}]}});
        assert_eq!(imported_month(&review, "2026-12"), "2021-02");
        assert_eq!(
            imported_month(&json!({"preview":{"sample":[]}}), "2026-12"),
            "2026-12"
        );
        assert_eq!(
            imported_month(
                &json!({"preview":{"sample":[{"date":"2021-02-30"}]}}),
                "2026-12"
            ),
            "2026-12"
        );
        assert!(confirmed_dashboard(
            json!({"state":{"revision":7},"overview":{"month":"2021-02"}}),
            &json!(7)
        )
        .is_some());
        assert!(confirmed_dashboard(json!({"state":{"revision":8}}), &json!(7)).is_none());
        assert!(confirmed_dashboard(json!({"state":null}), &Value::Null).is_none());
    }
}
#[derive(Default)]
pub(super) struct CsvImport {
    last_import: Option<ImportDefaults>,
    draft_options: Option<DraftOptions>,
    return_to_list: bool,
    form: Option<Form>,
    chooser: Option<(Binding, CsvChooser)>,
    review: Option<ReviewedCsv>,
    expiry: Option<Task<()>>,
    message: String,
}
impl CsvImport {
    pub(super) fn overlay(&self)->bool { self.return_to_list && self.form.is_some() }
    pub(super) fn active(&self) -> bool { self.form.is_some() || self.chooser.is_some() || self.review.is_some() }
}
impl FinanceBrowse {
    fn csv_binding_message(&self, cx: &Context<OrdinaryStartupView>) -> &'static str {
        if self.reader_stale { return "The saved ledger changed. Close CSV import and choose Reopen Finance."; }
        let Some(form) = self.csv.form.as_ref() else { return "Open CSV import again."; };
        let account = form.account.read(cx).value().to_string();
        if account.is_empty() || account.trim() != account
            || account.encode_utf16().count() > 80 || account.bytes().any(|c| c.is_ascii_control())
        {
            return "Enter an account name up to 80 characters, without surrounding whitespace or control characters.";
        }
        if OrdinaryCurrency::for_code(&form.currency.read(cx).value()).is_none() {
            return "Choose a supported uppercase three-letter currency such as USD.";
        }
        if !form.mapping.value(cx).valid() {
            return "Open CSV column mapping and enter the Date, Description and Amount headers. Column names may contain at most 200 characters without control characters.";
        }
        "Close CSV import and refresh Finance to review the current saved ledger."
    }
    pub(in crate::ordinary_startup_view) fn modal_active(&self) -> bool {
        self.csv.chooser.is_some() || self.muse.picking() || self.transfer.choosing()
    }
    pub(in crate::ordinary_startup_view) fn pending_csv(&self, cx: &App) -> bool {
        self.csv.review.is_some()
            || self.csv.form.as_ref().is_some_and(|f| {
                f.saved_paste != Some(f.edit) && !f.pasted.read(cx).value().is_empty()
            })
    }
    fn csv_close_pending(&mut self, window: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> bool {
        self.pending_csv(cx) || self.composing_csv(window, cx) || (self.csv.active() && self.busy)
    }
    pub(super) fn discard_csv_for_reopen(&mut self, window: &mut Window, cx: &mut Context<OrdinaryStartupView>) {
        if !self.requires_reopen || self.busy || self.composing_csv(window, cx) { return; }
        self.discard_import_review();
        self.csv = Default::default();
        cx.notify();
    }
    pub(super) fn discard_import_review(&mut self) {
        self.csv.review = None;
        self.csv.expiry = None;
        if let Some(owner) = &mut self.owner {
            owner.discard_csv();
        }
    }
    pub(super) fn show_import(&mut self, w: &mut Window, cx: &mut Context<OrdinaryStartupView>) {
        if self.busy || self.requires_reopen || self.read_only() || self.modal_active() || self.csv.overlay()
            || self.example.is_some() || self.state.is_none() || !self.pause_for_csv(w,cx) {
            return;
        }
        // Keep the existing page, search fields, and report back stack until
        // a commit is confirmed. Cancelling only closes this import.
        self.csv.return_to_list = self.activity.opened() || self.table.is_some();
        if self.csv.form.is_none() {
            self.start_import_form(w, cx);
        }
        cx.notify();
    }
    // A transaction list may have a different currency than the dashboard.
    // Prefer its explicit currency, then the selected account's known currency.
    fn csv_origin_currency(&self, cx: &App) -> Option<String> {
        self.activity.csv_scope_currency(cx).or_else(|| {
            let account = self.activity.csv_scope_account().filter(|id| !id.is_empty())?;
            let rows = self.state.as_ref()?["accounts"].as_array()?;
            let code = rows.iter().find(|row| row["id"] == account)?["currency"].as_str()?;
            OrdinaryCurrency::for_code(code)?;
            Some(code.to_owned())
        }).or_else(|| {
            if self.activity.opened() { None } else { self.currency.clone() }
        })
    }

    pub(super) fn start_import_form(&mut self, window: &mut Window, cx: &mut Context<OrdinaryStartupView>) {
        if self.busy || self.requires_reopen {
            return;
        }
        let account = cx.new(|cx| InputState::new(window, cx).placeholder("Imported account name"));
        let currency = cx.new(|cx| InputState::new(window, cx).placeholder("USD"));
        let mapping = MappingFields::new(window, cx);
        let state = self.state.as_ref();
        self.csv.last_import = self.csv.last_import.take()
            .filter(|last| state.is_some_and(|value| last.still_present(value)));
        let origin = self.activity.csv_scope_account().filter(|id| !id.is_empty());
        let origin_currency = self.csv_origin_currency(cx);
        self.csv.draft_options = self.csv.draft_options.take()
            .filter(|draft| state.is_some_and(|value| draft.current(value, origin, origin_currency.as_deref())));
        let draft = self.csv.draft_options.as_ref();
        // Remember the last successful import, but do not prefill a different
        // viewed account with its name, currency, sign convention or mapping.
        let defaults = self.csv.last_import.as_ref()
            .filter(|last| last.applies_to(origin, origin_currency.as_deref()));
        if let Some(name) = draft.map(|v| &v.account).or(defaults.map(|v| &v.account)) {
            account.update(cx, |v, cx| v.set_value(name.clone(), window, cx));
        }
        if let Some(c) = draft.map(|v| &v.columns).or(defaults.map(|v| &v.columns)) {
            let names = [&c.date, &c.description, &c.amount, &c.category, &c.r#type];
            for (field, name) in mapping.0.iter().zip(names) {
                field.update(cx, |v, cx| v.set_value(name.clone(), window, cx));
            }
        }
        currency.update(cx, |v, cx| {
            v.set_value(
                draft.map(|v| v.currency.as_str()).or(defaults.map(|last| last.currency.as_str()))
                    .or(origin_currency.as_deref()).or(self.currency.as_deref())
                    .unwrap_or("USD").to_owned(),
                window,
                cx,
            )
        });
        let pasted = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(3, 8)
                .placeholder("Date,Description,Amount,Category,Type")
        });
        let form_id = currency.entity_id();
        let mut changes: Vec<Subscription> = [&account, &currency]
            .into_iter()
            .chain(mapping.0.iter())
            .map(|field| {
                cx.subscribe_in(field, window, move |this, _, event, _, cx| {
                    if matches!(event, InputEvent::Change) {
                        let Some(form) = this.finance.csv.form.as_mut()
                            .filter(|form| form.currency.entity_id() == form_id) else { return; };
                        form.options_edit = form.options_edit.wrapping_add(1);
                        this.finance.discard_import_review();
                        this.finance.csv.message.clear();
                        cx.notify();
                    }
                })
            })
            .collect();
        changes.push(cx.subscribe_in(&pasted, window, move |this, _, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                let Some(form) = this.finance.csv.form.as_mut()
                    .filter(|form| form.currency.entity_id() == form_id) else { return; };
                form.edit = form.edit.wrapping_add(1);
                this.finance.discard_import_review();
                this.finance.csv.message.clear();
                cx.notify();
            }
        }));
        self.csv.form = Some(Form {
            pasted,
            paste_expanded: false,
            edit: 0,
            options_edit: 0,
            saved_paste: None,
            mapping,
            map_expanded: draft.map(|v| v.map_expanded)
                .unwrap_or_else(|| defaults.is_some_and(|last| last.columns != FinanceColumns::default())),
            account,
            currency,
            income: draft.map(|v| v.income).unwrap_or_else(|| defaults.is_some_and(|last| last.income)),
            csv_format: draft.map(|v| v.csv_format).unwrap_or_else(|| defaults.map_or("standard", |last| last.csv_format)),
            _changes: changes,
        });
        self.csv.message.clear();
        cx.notify();
    }

    fn capture_csv_options(&self, cx: &App) -> Option<DraftOptions> {
        let form = self.csv.form.as_ref()?;
        let account = form.account.read(cx).value().to_string();
        let currency = form.currency.read(cx).value().to_string();
        if account.encode_utf16().count() > 80 || account.chars().any(char::is_control)
            || currency.len() > 3 || !currency.bytes().all(|c| c.is_ascii_uppercase()) {
            return None;
        }
        let columns = form.mapping.value(cx);
        if [&columns.date, &columns.description, &columns.amount, &columns.category, &columns.r#type]
            .into_iter().any(|v| v.encode_utf16().count() > 200 || v.chars().any(char::is_control)) {
            return None;
        }
        let origin_currency = self.csv_origin_currency(cx);
        let default_currency = origin_currency.as_deref().or(self.currency.as_deref()).unwrap_or("USD");
        if account.is_empty() && currency == default_currency
            && columns == FinanceColumns::default() && !form.income && form.csv_format == "standard" && !form.map_expanded
        {
            return None;
        }
        Some(DraftOptions {
            account_ids: DraftOptions::account_scope(self.state.as_ref()?, &account, &currency)?,
            origin_account: self.activity.csv_scope_account().filter(|id| !id.is_empty()).map(str::to_owned),
            origin_currency,
            account,
            currency,
            income: form.income,
            csv_format: form.csv_format,
            columns,
            map_expanded: form.map_expanded,
        })
    }

    pub(super) fn close_import(&mut self, w: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> bool {
        if self.busy || self.requires_reopen || self.csv.form.is_none() || self.composing_csv(w, cx) {
            return false;
        }
        let resume = self.csv.overlay();
        let draft_options = self.capture_csv_options(cx);
        self.discard_import_review();
        let last_import = self.csv.last_import.take();
        self.csv = CsvImport {
            last_import,
            draft_options,
            ..Default::default()
        };
        if self.reader_stale {
            self.activity.retire_reader(self.state.as_ref());
            self.state = None;
            self.overview = None;
        } else if resume { self.resume_after_csv(w, cx); }
        cx.notify();
        true
    }
    fn csv_binding(&self, cx: &Context<OrdinaryStartupView>) -> Option<Binding> {
        if self.reader_stale { return None; }
        let f = self.csv.form.as_ref()?;
        let account = f.account.read(cx).value().to_string();
        let currency = f.currency.read(cx).value().to_string();
        let columns = f.mapping.value(cx);
        if !columns.valid()
            || account.is_empty()
            || account.trim() != account
            || account.encode_utf16().count() > 80
            || account.bytes().any(|c| c.is_ascii_control())
            || OrdinaryCurrency::for_code(&currency).is_none()
        {
            return None;
        }
        Some(Binding {
            edit: f.edit,
            options_edit: f.options_edit,
            columns,
            revision: self.state.as_ref()?.get("revision")?.as_i64()?,
            account,
            currency,
            income: f.income,
            csv_format: f.csv_format,
        })
    }
    fn composing_csv(
        &mut self,
        window: &mut Window,
        cx: &mut Context<OrdinaryStartupView>,
    ) -> bool {
        self.csv.form.as_ref().is_some_and(|f| {
            f.pasted
                .update(cx, |v, cx| v.marked_text_range(window, cx).is_some())
                || f.mapping.composing(window, cx)
                || [&f.account, &f.currency].into_iter().any(|input| {
                    input.update(cx, |f, cx| f.marked_text_range(window, cx).is_some())
                })
        })
    }
    fn choose_import(&mut self, window: &mut Window, cx: &mut Context<OrdinaryStartupView>) {
        if self.busy || self.requires_reopen || self.composing_csv(window, cx) {
            return;
        }
        let Some(binding) = self.csv_binding(cx) else {
            self.csv.message = self.csv_binding_message(cx).into();
            cx.notify();
            return;
        };
        self.discard_import_review();
        match CsvChooser::open(window, cx) {
            Ok(chooser) => {
                self.csv.chooser = Some((binding, chooser));
                self.busy = true;
                self.csv.message = "Choose a UTF-8 CSV file up to 2 MiB.".into();
            }
            Err(_) => {
                self.csv.message = "The CSV file picker is unavailable.".into();
                cx.notify();
                return;
            }
        }
        cx.spawn_in(window, async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(35))
                .await;
            if !this
                .update_in(cx, |this, window, cx| this.finance.poll_csv(window, cx))
                .unwrap_or(false)
            {
                break;
            }
        })
        .detach();
        cx.notify();
    }
    fn finish_csv_preview(
        &mut self,
        mut owner: musebench_platform::ordinary_profile::OrdinaryFinanceWorkspace,
        result: Result<Value, PreviewFailure>,
        actual: Binding,
        pasted: bool,
        window: &mut Window,
        cx: &mut Context<OrdinaryStartupView>,
    ) {
        let current = self.csv_binding(cx).as_ref() == Some(&actual)
            && !self.requires_reopen && !self.composing_csv(window, cx);
        let result = if current || matches!(&result, Err(PreviewFailure::Unknown)) {
            result
        } else {
            Err(PreviewFailure::SelectionChanged)
        };
        let result = match result {
            Ok(value) if value["revision"].as_i64() != Some(actual.revision) => Err(PreviewFailure::Stale),
            Ok(value) if !value["preview"]["id"].as_str().is_some_and(|id| !id.is_empty()) => Err(PreviewFailure::Rejected),
            result => result,
        };
        match result {
            Ok(value) => {
                let preview_id = value["preview"]["id"].clone();
                self.csv.review = Some(ReviewedCsv {
                    binding: actual,
                    value,
                    pasted,
                    rows_page: None,
                });
                self.csv.message.clear();
                self.csv.expiry = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor()
                        .timer(Duration::from_secs(600))
                        .await;
                    let _ = this.update(cx, |this, cx| {
                        let f = &mut this.finance;
                        if f.csv
                            .review
                            .as_ref()
                            .is_some_and(|r| r.value["preview"]["id"] == preview_id)
                        {
                            f.csv.review = None;
                            if let Some(owner) = &mut f.owner {
                                owner.discard_csv();
                            }
                            f.csv.message = "The CSV review expired. Review the CSV again.".into();
                            cx.notify();
                        }
                    });
                }));
            }
            Err(failure) => {
                owner.discard_csv();
                self.csv.review = None;
                self.csv.expiry = None;
                if matches!(&failure, PreviewFailure::Stale) {
                    self.reader_stale = true;
                }
                if matches!(&failure, PreviewFailure::Unknown) {
                    self.requires_reopen = true;
                    self.state = None;
                    self.overview = None;
                }
                self.csv.message = failure.feedback();
            }
        }
        self.owner = Some(owner);
    }
    fn preview_paste(&mut self, window: &mut Window, cx: &mut Context<OrdinaryStartupView>) {
        if self.busy || self.requires_reopen || self.composing_csv(window, cx) {
            return;
        }
        let Some(binding) = self.csv_binding(cx) else {
            self.csv.message = self.csv_binding_message(cx).into();
            cx.notify();
            return;
        };
        let Some(form) = &self.csv.form else {
            return;
        };
        let text = form.pasted.read(cx).value().to_string();
        if text.is_empty() || text.len() > 65536 {
            self.csv.message = "Paste a CSV up to 64 KiB, or choose a file up to 2 MiB.".into();
            cx.notify();
            return;
        }
        self.discard_import_review();
        let Some(mut owner) = self.owner.take() else {
            return;
        };
        self.busy = true;
        self.csv.message.clear();
        let generation = self.generation;
        let task=cx.background_executor().spawn(async move{
            let request=json!({"operation":"preview","text":text,"accountName":binding.account,"currency":binding.currency,"positive":if binding.income{"income"}else{"expense"},"columns":binding.columns,"format":binding.csv_format});
            let result=owner.csv_action(&request,None,&Utc::now().to_rfc3339_opts(SecondsFormat::Millis,true));
            let result = preview_result(result, request["text"].as_str().unwrap_or(""), &request);
            (owner,result,binding)
        });
        cx.spawn_in(window, async move |this, cx| {
            let (owner, result, binding) = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let f = &mut this.finance;
                if f.generation != generation {
                    return;
                }
                f.busy = false;
                f.finish_csv_preview(owner, result, binding, true, window, cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    fn poll_csv(&mut self, window: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> bool {
        let Some((binding, mut chooser)) = self.csv.chooser.take() else {
            return false;
        };
        let current = self.csv_binding(cx).as_ref() == Some(&binding)
            && !self.requires_reopen
            && !self.composing_csv(window, cx);
        match chooser.poll(current, window, cx) {
            Choice::Pending => (),
            Choice::Cancelled => {
                self.csv.message = if !current {
                    "The import settings changed. Choose the CSV again."
                } else if chooser.failed() {
                    "Could not open the selected file. Choose the CSV again."
                } else {
                    "CSV selection cancelled."
                }.into();
                cx.notify();
            }
            Choice::Closed => {
                self.busy = false;
                cx.notify();
                return false;
            }
            Choice::Selected(mut file, grant) => {
                if let Some(mut owner) = self.owner.take() {
                    let actual = binding.clone();
                    let generation = self.generation;
                    let delivery_grant = grant.clone();
                    self.csv.message = "Preparing CSV preview…".into();
                    let read=cx.background_executor().spawn(async move{
                        let result=(||{
                            let selected = ChosenFinanceCsv::read(&mut file, &grant).map_err(|error| {
                                if !grant.is_current() { PreviewFailure::SelectionChanged }
                                else {
                                    use crate::ordinary_finance_chosen_csv::FinanceCsvReadError as ReadError;
                                    match error {
                                        ReadError::TooLarge => PreviewFailure::FileTooLarge,
                                        ReadError::Empty => PreviewFailure::FileEmpty,
                                        ReadError::InvalidUtf8 => PreviewFailure::FileEncoding,
                                        ReadError::Changed => PreviewFailure::SelectionChanged,
                                        ReadError::Unreadable => PreviewFailure::FileRead,
                                    }
                                }
                            })?;
                            let params=json!({"operation":"filePreview","revision":actual.revision,"name":selected.name,"bytes":selected.len(),"sha256":selected.sha256,"currency":actual.currency,"accountName":actual.account,"positive":if actual.income{"income"}else{"expense"},"columns":actual.columns,"format":actual.csv_format});
                            let text = selected.text().map_err(|_| PreviewFailure::FileRead)?;
                            let result=owner.csv_action(&params,Some(text),&Utc::now().to_rfc3339_opts(SecondsFormat::Millis,true));
                            let result = preview_result(result, text.strip_prefix('\u{feff}').unwrap_or(text), &params);
                            if !grant.is_current() && !matches!(&result, Err(PreviewFailure::Unknown)) {
                                owner.discard_csv();
                                return Err(PreviewFailure::SelectionChanged);
                            }
                            result
                        })();
                        (owner,result,actual)
                    });
                    cx.spawn_in(window, async move |this, cx| {
                        let (owner, result, actual) = read.await;
                        let _ = this.update_in(cx, |this, window, cx| {
                            let f = &mut this.finance;
                            if generation != f.generation {
                                return;
                            }
                            let result = if delivery_grant.is_current() || matches!(&result, Err(PreviewFailure::Unknown)) {
                                result
                            } else {
                                Err(PreviewFailure::SelectionChanged)
                            };
                            f.finish_csv_preview(owner, result, actual, false, window, cx);
                            if let Some((_, chooser)) = &mut f.csv.chooser {
                                chooser.finish();
                            }
                            cx.notify();
                        });
                    })
                    .detach();
                } else {
                    chooser.finish();
                    self.csv.message = "The current Finance owner is unavailable.".into();
                }
                cx.notify();
            }
        }
        self.csv.chooser = Some((binding, chooser));
        true
    }
    fn load_csv_month_page(&mut self, preview_id: &str, from: usize, offset: usize, window: &mut Window, cx: &mut Context<OrdinaryStartupView>) {
        if self.busy || self.requires_reopen || self.composing_csv(window, cx) { return; }
        let Some(review) = self.csv.review.as_ref() else { return; };
        if self.csv_binding(cx).as_ref() != Some(&review.binding)
            || review.value["preview"]["id"] != preview_id
            || review.value["preview"]["impact"]["months"]["offset"].as_u64() != Some(from as u64)
        { return; }
        let binding = review.binding.clone();
        let id = preview_id.to_owned();
        let request_id = id.clone();
        let Some(mut owner) = self.owner.take() else { return; };
        self.busy = true;
        let generation = self.generation;
        let revision = binding.revision;
        let read = cx.background_executor().spawn(async move {
            let result = owner.reviewed_csv_months(&request_id, revision, offset);
            (owner, result)
        });
        cx.spawn_in(window, async move |this, cx| {
            let (mut owner, result) = read.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let f = &mut this.finance;
                if f.generation != generation { return; }
                f.busy = false;
                let current = f.csv_binding(cx).as_ref() == Some(&binding)
                    && f.csv.review.as_ref().is_some_and(|review| {
                        review.binding == binding && review.value["preview"]["id"] == id
                            && review.value["preview"]["impact"]["months"]["offset"].as_u64() == Some(from as u64)
                    });
                let unknown = matches!(&result, Err(FinancePublicationError::Unknown));
                if current && !f.requires_reopen && !f.composing_csv(window, cx) {
                    match result {
                        Ok(page) if page["previewId"] == id && page["revision"] == revision
                            && page["months"]["offset"].as_u64() == Some(offset as u64) => {
                            if let Some(review) = f.csv.review.as_mut() {
                                review.value["preview"]["impact"]["months"] = page["months"].clone();
                            }
                        }
                        _ => {
                            f.csv.review = None;
                            f.csv.expiry = None;
                            owner.discard_csv();
                            f.csv.message = "The CSV month review expired or could not be verified. Review the CSV again.".into();
                        }
                    }
                } else {
                    owner.discard_csv();
                    if f.csv.review.as_ref().is_some_and(|review| review.value["preview"]["id"] == id) {
                        f.csv.review = None;
                        f.csv.expiry = None;
                        f.csv.message = "The CSV review changed. Review the CSV again.".into();
                    }
                }
                if unknown { f.requires_reopen = true; f.state = None; f.overview = None; }
                f.owner = Some(owner);
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn load_csv_row_page(&mut self, id: &str, binding: &Binding, from: Option<RowPageKey>, target: RowPageKey, window: &mut Window, cx: &mut Context<OrdinaryStartupView>) {
        if self.busy || self.requires_reopen || self.composing_csv(window, cx)
            || self.csv_binding(cx).as_ref() != Some(binding) || !self.matches_csv_review(id, binding)
        { return; }
        let Some(review) = self.csv.review.as_ref() else { return; };
        if review.rows_page.as_ref().and_then(RowPageKey::from_value) != from { return; }
        let Some(mut owner) = self.owner.take() else { return; };
        self.busy = true;
        let generation = self.generation;
        let binding = binding.clone();
        let id = id.to_owned();
        let request_id = id.clone();
        let revision = binding.revision;
        let read = cx.background_executor().spawn(async move {
            let result = owner.reviewed_csv_rows(&request_id, revision, target.filter, target.offset);
            (owner, result)
        });
        cx.spawn_in(window, async move |this, cx| {
            let (mut owner, result) = read.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let f = &mut this.finance;
                if f.generation != generation { return; }
                f.busy = false;
                let current = f.csv_binding(cx).as_ref() == Some(&binding)
                    && f.matches_csv_review(&id, &binding)
                    && f.csv.review.as_ref().is_some_and(|review| review.rows_page.as_ref().and_then(RowPageKey::from_value) == from)
                    && !f.requires_reopen && !f.composing_csv(window, cx);
                let unknown = matches!(&result, Err(FinancePublicationError::Unknown));
                let delivered = if current {
                    match (result, f.csv.review.as_mut()) {
                        (Ok(page), Some(review)) if page["previewId"] == id && page["revision"] == revision
                            && target.validates(&page["rows"], &review.value["preview"], &binding.currency) => {
                            review.rows_page = Some(page["rows"].clone());
                            true
                        }
                        _ => false,
                    }
                } else { false };
                if !delivered {
                    owner.discard_csv();
                    if f.matches_csv_review(&id, &binding) {
                        f.csv.review = None;
                        f.csv.expiry = None;
                        f.csv.message = "The CSV row review expired, changed or could not be verified. Review the CSV again.".into();
                    }
                }
                if unknown { f.requires_reopen = true; f.state = None; f.overview = None; }
                f.owner = Some(owner);
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn csv_row_controls(&self, binding: &Binding, preview: &Value, rows_page: Option<&Value>, cx: &mut Context<OrdinaryStartupView>) -> Div {
        let mut panel = div().flex().flex_col().gap_2();
        let Some(id) = preview["id"].as_str() else { return panel; };
        let Some(page) = rows_page else {
            let id = id.to_owned();
            let binding = binding.clone();
            return panel.child(Button::new("startup.finance.csv.rows.open")
                .label("Review all CSV rows")
                .on_activate(self.busy, cx.listener(move |this, _, w, cx| {
                    this.finance.load_csv_row_page(&id, &binding, None, RowPageKey { filter: "all", offset: 0 }, w, cx);
                })));
        };
        let Some(key) = RowPageKey::from_value(page) else { return panel; };
        if !key.validates(page, preview, &binding.currency) { return panel; }
        panel = panel.child(finance_text("startup.finance.csv.rows.heading", Role::Heading, "Reviewed CSV rows"));
        let mut filters = div().flex().flex_wrap().gap_2();
        for (filter, label) in [("all", "All rows"), ("new", "New rows"), ("duplicates", "Matching saved rows"), ("repeated", "Repeated in this file")] {
            let id = id.to_owned();
            let binding = binding.clone();
            filters = filters.child(Button::new(format!("startup.finance.csv.rows.filter.{filter}"))
                .label(label)
                .on_activate(self.busy || key.filter == filter, cx.listener(move |this, _, w, cx| {
                    this.finance.load_csv_row_page(&id, &binding, Some(key), RowPageKey { filter, offset: 0 }, w, cx);
                })));
        }
        let close_id = id.to_owned();
        let close_binding = binding.clone();
        filters = filters.child(Button::new("startup.finance.csv.rows.close").label("Close full row review")
            .on_activate(self.busy, cx.listener(move |this, _, _, cx| {
                let f = &mut this.finance;
                if f.busy || !f.matches_csv_review(&close_id, &close_binding) { return; }
                if let Some(review) = f.csv.review.as_mut().filter(|review| review.rows_page.as_ref().and_then(RowPageKey::from_value) == Some(key)) {
                    review.rows_page = None;
                    cx.notify();
                }
            })));
        panel = panel.child(filters);
        let rows = page["rows"].as_array().unwrap();
        let total = page["total"].as_u64().unwrap();
        let range = if rows.is_empty() { "No matching reviewed rows.".to_owned() }
            else { format!("Showing {}–{} of {total} · {}", key.offset + 1, key.offset + rows.len(), binding.currency) };
        panel = panel.child(finance_text("startup.finance.csv.rows.range", Role::Status, range))
            .child(finance_text("startup.finance.csv.rows.order", Role::Group,
                "Record numbers count nonblank CSV records, including the header as record 1. Amounts show money in with + and money out with −. Matching saved rows are occurrences already in the selected account and currency; repeated rows in this file can be separate new occurrences."));
        for row in rows {
            let record = row["record"].as_u64().unwrap_or_default();
            let status = match (row["duplicate"] == true, row["repeated"] == true) {
                (true,true) => "Matching saved occurrence; repeated in file", (true,false) => "Matching saved occurrence",
                (false,true) => "New occurrence; repeated in file", (false,false) => "New occurrence",
            };
            panel = panel.child(finance_text(format!("startup.finance.csv.rows.record.{record}"), Role::Group,
                format!("Record {record} · {status} · {} · {} · {} · {} · {}",
                    row["date"].as_str().unwrap_or(""), row["merchant"].as_str().unwrap_or(""),
                    row["category"].as_str().unwrap_or(""), row["flow"].as_str().unwrap_or(""),
                    row["amount"].as_str().unwrap_or(""))));
        }
        let mut nav = div().flex().gap_2();
        for (name, label, column) in [("previous", "Previous rows", "previousOffset"), ("next", "Next rows", "nextOffset")] {
            let offset = page[column].as_u64().and_then(|n| usize::try_from(n).ok());
            let id = id.to_owned();
            let binding = binding.clone();
            nav = nav.child(Button::new(format!("startup.finance.csv.rows.{name}")).label(label)
                .on_activate(self.busy || offset.is_none(), cx.listener(move |this, _, w, cx| {
                    if let Some(offset) = offset {
                        this.finance.load_csv_row_page(&id, &binding, Some(key), RowPageKey { filter: key.filter, offset }, w, cx);
                    }
                })));
        }
        for (name, label, offset) in [
            ("first", "First rows", Some(0)),
            ("last", "Last rows", last_row_page(total)),
        ] {
            let id = id.to_owned();
            let binding = binding.clone();
            nav = nav.child(Button::new(format!("startup.finance.csv.rows.{name}")).label(label)
                .on_activate(self.busy || offset.is_none() || offset == Some(key.offset), cx.listener(move |this, _, w, cx| {
                    if let Some(offset) = offset {
                        this.finance.load_csv_row_page(&id, &binding, Some(key), RowPageKey { filter: key.filter, offset }, w, cx);
                    }
                })));
        }
        panel.child(nav)
    }
    fn matches_csv_review(&self, id: &str, binding: &Binding) -> bool {
        self.csv.review.as_ref().is_some_and(|review| {
            review.value["preview"]["id"].as_str() == Some(id) && &review.binding == binding
        })
    }

    fn commit_import(&mut self, id: &str, expected: &Binding, window: &mut Window, cx: &mut Context<OrdinaryStartupView>) {
        if self.busy || self.requires_reopen || self.owner.is_none()
            || !self.matches_csv_review(id, expected) || self.composing_csv(window, cx) {
            return;
        }
        let Some(ReviewedCsv {
            binding,
            value: review,
            pasted,
            ..
        }) = self.csv.review.take()
        else {
            return;
        };
        self.csv.expiry = None;
        if self.csv_binding(cx).as_ref() != Some(&binding) {
            self.discard_import_review();
            self.csv.message = "The import options changed. Review the CSV again.".into();
            cx.notify();
            return;
        }
        let Some(mut owner) = self.owner.take() else {
            return;
        };
        self.busy = true;
        self.writing = true;
        self.sources.reset_reviews();
        let p = json!({"operation":"commit","revision":binding.revision,"previewId":review["preview"]["id"],"columns":binding.columns,"format":binding.csv_format});
        let month = imported_month(&review, &self.month);
        let defaults = ImportDefaults::from_review(&binding, &review);
        let currency = binding.currency.clone();
        let requested_month = month.clone();
        let requested_currency = currency.clone();
        let generation = self.generation;
        let save = cx.background_executor().spawn(async move {
            let result = owner.csv_action(
                &p,
                None,
                &Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true),
            );
            let dashboard = result
                .as_ref()
                .ok()
                .and_then(Option::as_ref)
                .and_then(|saved| {
                    let snapshot = owner
                        .reader()
                        .dashboard(
                            &requested_month,
                            &requested_currency,
                            &Utc::now().date_naive().to_string(),
                        )
                        .ok()??;
                    confirmed_dashboard(snapshot, &saved["revision"])
                });
            (owner, result, dashboard)
        });
        cx.spawn_in(window,async move|this,cx|{
            let (owner,result,dashboard)=save.await;
            let _=this.update_in(cx,|this,window,cx|{
                let f=&mut this.finance;if generation!=f.generation{return;}
                f.owner=Some(owner);f.busy=false;f.writing=false;
                match result{
                    Ok(Some(saved))=>{
                        f.csv.last_import = defaults;
                        f.csv.draft_options = None;
                        if pasted{if let Some(form)=&mut f.csv.form{if form.edit==binding.edit{form.saved_paste=Some(binding.edit);}}}
                        f.csv.message=format!("Imported {} transactions. {} duplicates were skipped.",saved["added"],saved["duplicates"]);
                        f.csv.form=None;
                        f.csv.return_to_list=false;
                        f.month=month;f.currency=Some(currency);
                        if let Some((state,overview))=dashboard {
                            f.cancel_bank_review();f.insights=Default::default();f.muse.invalidate();
                            f.state=Some(state);f.overview=overview;f.error=false;
                            f.open_imported_transactions(window,cx);
                            f.activity.import_receipt=Some(f.csv.message.clone());
                        } else {
                            f.csv.message.push_str(" The import was saved; refresh to view it.");
                            f.request(cx);
                        }
                    }
                    Err(FinancePublicationError::Unknown)=>{f.requires_reopen=true;f.state=None;f.overview=None;}
                    _=>{f.csv.message="The import review expired, changed or was rejected. Review the file again.".into();}
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
    pub(super) fn import_controls(&self, cx: &mut Context<OrdinaryStartupView>) -> Div {
        let mut panel = div().flex().flex_col().gap_2();
        if self.csv.form.is_none() {
            if !self.csv.message.is_empty() {
                panel = panel.child(self.finance_notice(
                    "startup.finance.csv.status",
                    &self.csv.message,
                    !self.busy && !self.requires_reopen,
                    |f| &mut f.csv.message,
                    cx,
                ));
            }
            return panel.child(
                Button::new("startup.finance.csv.open")
                    .label("Import a CSV")
                    .on_activate(
                        self.busy,
                        cx.listener(|this, _, w, cx| this.finance.start_import_form(w, cx)),
                    ),
            );
        }
        let f = self.csv.form.as_ref().unwrap();
        let field_id = f.currency.entity_id();
        let displayed_edit = f.edit;
        let displayed_options_edit = f.options_edit;
        let current = f.currency.read(cx).value();
        let mut currencies = div().flex().flex_wrap().gap_2().items_center()
            .child(finance_text("startup.finance.csv.currency.label", Role::Group,
                "Choose a currency or enter a three-letter code above."));
        for code in ["USD", "CAD", "EUR", "GBP", "JPY"] {
            currencies = currencies.child(
                Button::new(SharedString::from(format!("startup.finance.csv.currency.{code}")))
                    .label(code)
                    .on_activate(self.busy || current.as_ref() == code, cx.listener(move |this, _, w, cx| {
                        let f = &mut this.finance;
                        if f.busy || f.requires_reopen || f.read_only() || f.modal_active()
                            || f.example.is_some() || f.composing_csv(w, cx) {
                            return;
                        }
                        let Some(form) = f.csv.form.as_mut().filter(|form| form.currency.entity_id() == field_id)
                            else { return; };
                        if form.currency.read(cx).value().as_ref() == code { return; }
                        form.options_edit = form.options_edit.wrapping_add(1);
                        form.currency.update(cx, |field, cx| field.set_value(code.to_owned(), w, cx));
                        f.discard_import_review();
                        f.csv.message.clear();
                        cx.notify();
                    })),
            );
        }
        panel = panel.child(finance_text("startup.finance.csv.heading", Role::Heading, "CSV import").text_lg());
        if self.csv.draft_options.is_some() {
            panel = panel.child(finance_text("startup.finance.csv.draft-options", Role::Group,
                "Restored this session’s CSV options. Choose or paste the CSV again and review before importing."));
        } else if self.csv.last_import.as_ref().is_some_and(|last| last.applies_to(
            self.activity.csv_scope_account().filter(|id| !id.is_empty()),
            self.csv_origin_currency(cx).as_deref(),
        )) {
            panel = panel.child(finance_text("startup.finance.csv.defaults", Role::Group,
                "Started with your last import settings. Check the account, currency, signs and columns before previewing the new CSV."));
        }
        panel = panel.child(Button::new("startup.finance.csv.defaults.reset")
                    .label("Reset CSV options")
                    .on_activate(self.busy, cx.listener(move |this, _, w, cx| {
                        let finance = &mut this.finance;
                        if finance.busy || finance.requires_reopen || finance.modal_active()
                            || finance.composing_csv(w, cx) {
                            return;
                        }
                        let code = finance.csv_origin_currency(cx).or_else(|| finance.currency.clone())
                            .unwrap_or_else(|| "USD".into());
                        let Some(form) = finance.csv.form.as_mut()
                            .filter(|form| form.currency.entity_id() == field_id) else { return; };
                        form.account.update(cx, |v, cx| v.set_value(String::new(), w, cx));
                        form.currency.update(cx, |v, cx| v.set_value(code, w, cx));
                        form.mapping.reset(w, cx);
                        form.income = false;
                        form.csv_format = "standard";
                        form.options_edit = form.options_edit.wrapping_add(1);
                        form.map_expanded = false;
                        finance.csv.last_import = None;
                        finance.csv.draft_options = None;
                        finance.discard_import_review();
                        finance.csv.message.clear();
                        cx.notify();
                    })));
        panel = panel
            .child(finance_text(
                "startup.finance.csv.instructions",
                Role::Group,
                "Use a UTF-8 file up to 2 MiB and 10,000 transaction rows. Date, Description and Amount are required; map the headers if yours differ. Dates use YYYY-MM-DD. Choose comma-separated fields with a decimal point or semicolon-separated fields with a decimal comma. Omit thousands separators. Fully blank rows are ignored; invalid transaction rows prevent review. Category is optional (missing or empty cells become Uncategorized). Type is optional (expense, income, transfer or refund); if omitted, category and amount sign determine the type. Reimporting matching transactions into the same named account and currency skips saved duplicates. CSV files do not set balances.",
            ))
            .child(Button::new("startup.finance.csv.close")
                .label(if self.pending_csv(cx) { "Discard CSV content and close" } else { "Close CSV import" })
                .on_activate(self.busy, cx.listener(move |this, _, w, cx| {
                    let f = &mut this.finance;
                    if f.busy || f.composing_csv(w, cx) ||
                        !f.csv.form.as_ref().is_some_and(|form| form.currency.entity_id() == field_id
                            && form.edit == displayed_edit && form.options_edit == displayed_options_edit) {
                        return;
                    }
                    f.close_import(w,cx);
                })))
            .child(
                Input::new(&f.account)
                    .aria_label("Imported account name")
                    .disabled(self.busy),
            )
            .child(
                Input::new(&f.currency)
                    .aria_label("Import currency")
                    .disabled(self.busy),
            )
            .child(currencies)
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        Button::new("startup.finance.csv.format")
                            .label(csv_format_label(f.csv_format))
                            .on_activate(
                                self.busy,
                                cx.listener(move |this, _, w, cx| {
                                    let finance = &mut this.finance;
                                    if finance.busy || finance.requires_reopen || finance.modal_active()
                                        || finance.composing_csv(w, cx) { return; }
                                    let Some(form) = finance.csv.form.as_mut()
                                        .filter(|form| form.currency.entity_id() == field_id) else { return; };
                                    form.csv_format = next_csv_format(form.csv_format);
                                    form.options_edit = form.options_edit.wrapping_add(1);
                                    finance.discard_import_review();
                                    finance.csv.message.clear();
                                    cx.notify();
                                }),
                            ),
                    )
                    .child(
                        Button::new("startup.finance.csv.sign")
                            .label(if f.income {
                                "Positive amounts are income"
                            } else {
                                "Positive amounts are expenses"
                            })
                            .on_activate(
                                self.busy,
                                cx.listener(move |this, _, w, cx| {
                                    let finance = &mut this.finance;
                                    if finance.busy || finance.requires_reopen || finance.modal_active()
                                        || finance.composing_csv(w, cx) { return; }
                                    let Some(form) = finance.csv.form.as_mut()
                                        .filter(|form| form.currency.entity_id() == field_id) else { return; };
                                    form.income = !form.income;
                                    form.options_edit = form.options_edit.wrapping_add(1);
                                    finance.discard_import_review();
                                    finance.csv.message.clear();
                                    cx.notify();
                                }),
                            ),
                    )
                    .child(
                        Button::new("startup.finance.csv.choose")
                            .label("Choose CSV file")
                            .on_activate(
                                self.busy,
                                cx.listener(move |this, _, w, cx| {
                                    if this.finance.csv.form.as_ref().is_some_and(|form| form.currency.entity_id() == field_id) {
                                        this.finance.choose_import(w, cx);
                                    }
                                }),
                            ),
                    ),
            );
        panel = panel.child(
            Button::new("startup.finance.csv.mapping")
                .label(if f.map_expanded {
                    "Hide CSV column mapping"
                } else {
                    "CSV column mapping"
                })
                .on_activate(
                    self.busy,
                    cx.listener(|this, _, _, cx| {
                        if let Some(form) = &mut this.finance.csv.form {
                            form.map_expanded = !form.map_expanded;
                        }
                        cx.notify();
                    }),
                ),
        );
        panel = panel.child(
            Button::new("startup.finance.csv.paste.toggle")
                .label(if f.paste_expanded {
                    "Hide pasted CSV"
                } else {
                    "Paste CSV text"
                })
                .on_activate(
                    self.busy,
                    cx.listener(|this, _, _, cx| {
                        if let Some(form) = &mut this.finance.csv.form {
                            form.paste_expanded = !form.paste_expanded;
                        }
                        cx.notify();
                    }),
                ),
        );
        if f.paste_expanded {
            panel = panel
                .child(
                    Textarea::new(&f.pasted)
                        .aria_label("Transaction CSV")
                        .disabled(self.busy),
                )
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(
                            Button::new("startup.finance.csv.paste.preview")
                                .label("Preview pasted CSV")
                                .on_activate(
                                    self.busy,
                                    cx.listener(move |this, _, w, cx| {
                                        if this.finance.csv.form.as_ref().is_some_and(|form| form.currency.entity_id() == field_id) {
                                            this.finance.preview_paste(w, cx);
                                        }
                                    }),
                                ),
                        )
                        .child(
                            Button::new("startup.finance.csv.paste.clear")
                                .label("Clear pasted CSV")
                                .on_activate(
                                    self.busy,
                                    cx.listener(move |this, _, w, cx| {
                                        let f = &mut this.finance;
                                        if f.busy || f.requires_reopen || f.modal_active() || f.composing_csv(w, cx) {
                                            return;
                                        }
                                        let Some(form) = f.csv.form.as_ref().filter(|form| form.currency.entity_id() == field_id
                                            && form.edit == displayed_edit) else { return; };
                                        form.pasted.update(cx, |v, cx| v.set_value(String::new(), w, cx));
                                        f.discard_import_review();
                                        cx.notify();
                                    }),
                                ),
                        ),
                );
        }
        if f.map_expanded {
            for (i, (field, label)) in f.mapping.0.iter().zip(LABELS).enumerate() {
                panel = panel
                    .child(finance_text(
                        format!("startup.finance.csv.column.{i}"),
                        Role::Group,
                        label,
                    ))
                    .child(Input::new(field).aria_label(label).disabled(self.busy));
            }
        }
        if !self.csv.message.is_empty() {
            panel = panel.child(self.finance_notice(
                "startup.finance.csv.status",
                &self.csv.message,
                !self.busy && !self.requires_reopen && self.csv.chooser.is_none(),
                |f| &mut f.csv.message,
                cx,
            ));
        }
        if let Some(ReviewedCsv {
            binding: b,
            value: v,
            rows_page,
            ..
        }) = &self.csv.review
        {
            let p = &v["preview"];
            panel = panel.child(finance_text(
                "startup.finance.csv.review",
                Role::Group,
                format!(
                    "{} · Account {} ({}) · {} transaction rows · {} to add · {} matching saved entries to skip",
                    p["name"].as_str().unwrap_or(""),
                    b.account,
                    b.currency,
                    p["rows"],
                    p["added"],
                    p["duplicates"]
                ),
            ));
            let impact = &p["impact"];
            if let (Some(repeated), Some(rows)) = (impact["repeatedRows"].as_u64(), p["rows"].as_u64()) {
                if repeated <= rows {
                    panel = panel.child(finance_text("startup.finance.csv.repeated", Role::Status,
                        format!("{repeated} later records repeat an earlier record in this file (same parsed date, description, amount, currency, category and type). They can be separate transactions; review the repeated rows and correct the source or mapping, then preview again. Each occurrence is assessed separately; occurrences matching saved entries are marked to skip if you confirm import.")));
                }
            }
            let totals = &impact["totals"];
            let impact_text = if p["added"].as_u64() == Some(0) {
                "All transaction rows match saved entries. This import adds no transactions.".to_owned()
            } else if totals["currency"] == b.currency && totals["transactionCount"] == p["added"] {
                match (impact["first"].as_str(), impact["last"].as_str()) {
                    (Some(first), Some(last)) => {
                        let dates = if first == last { first.to_owned() } else { format!("{first} to {last}") };
                        format!("Totals for new entries only · {dates} · {}",
                            super::activity::currency_activity_text(totals))
                    }
                    _ => "New transaction totals are unavailable for this review.".to_owned(),
                }
            } else {
                "New transaction totals are unavailable for this review.".to_owned()
            };
            panel = panel.child(finance_text("startup.finance.csv.impact", Role::Group, impact_text));
            panel = panel.child(finance_text(
                "startup.finance.csv.currency.scope", Role::Group,
                format!("All amounts in this import use {}. Check the selected currency against your statement. Import other currencies separately; the review performs no conversion.", b.currency),
            ));
            if let Some(count) = impact["uncategorized"].as_u64().filter(|count| *count > 0) {
                panel = panel.child(finance_text(
                    "startup.finance.csv.uncategorized", Role::Status,
                    format!("{count} new entries are labeled Uncategorized. Check the Category column mapping or add categories after import."),
                ));
            }
            if p["added"].as_u64().is_some_and(|added| added > 0) {
                let distribution = &impact["months"];
                panel = panel.child(finance_text(
                    "startup.finance.csv.months.heading", Role::Heading,
                    "New transactions by month",
                ));
                if let (Some(rows), Some(month_count), Some(omitted_rows), Some(added), Some(offset)) = (
                    distribution["rows"].as_array(), distribution["monthCount"].as_u64(),
                    distribution["omittedRows"].as_u64(), p["added"].as_u64(), distribution["offset"].as_u64(),
                ) {
                    let shown_count = rows.len() as u64;
                    let shown_rows = rows.iter().try_fold(0u64, |count, row| {
                        let totals = &row["totals"];
                        let entries = totals["transactionCount"].as_u64()?;
                        (row["month"].as_str().is_some_and(|month| month.len() == 7)
                            && totals["currency"] == b.currency && entries > 0)
                            .then(|| count.checked_add(entries)).flatten()
                    });
                    if shown_count > 0 && shown_count <= 12 && offset % 12 == 0 && offset < month_count
                        && shown_count == (month_count - offset).min(12)
                        && (month_count > shown_count) == (omitted_rows > 0)
                        && month_count - shown_count <= omitted_rows
                        && shown_rows.and_then(|count| count.checked_add(omitted_rows)) == Some(added)
                    {
                        for (index, row) in rows.iter().enumerate() {
                            panel = panel.child(finance_text(
                                format!("startup.finance.csv.months.{index}"), Role::Group,
                                format!("{} · {}", row["month"].as_str().unwrap_or(""),
                                    super::activity::currency_activity_text(&row["totals"])),
                            ));
                        }
                        if month_count > shown_count {
                            panel = panel.child(finance_text(
                                "startup.finance.csv.months.omitted", Role::Status,
                                format!("Month groups {}–{} of {month_count}, newest page first. {} other months ({omitted_rows} new transactions) are included in the full import totals above.", offset + 1, offset + shown_count, month_count - shown_count),
                            ));
                            if let Some(preview_id) = p["id"].as_str() {
                                let previous = preview_id.to_owned();
                                let next = previous.clone();
                                panel = panel.child(div().flex().flex_wrap().gap_2()
                                    .child(Button::new("startup.finance.csv.months.newer")
                                        .label("Newer months")
                                        .on_activate(self.busy || offset == 0, cx.listener(move |this, _, w, cx| {
                                            this.finance.load_csv_month_page(&previous, offset as usize, offset.saturating_sub(12) as usize, w, cx);
                                        })))
                                    .child(Button::new("startup.finance.csv.months.older")
                                        .label("Earlier months")
                                        .on_activate(self.busy || offset + shown_count >= month_count, cx.listener(move |this, _, w, cx| {
                                            this.finance.load_csv_month_page(&next, offset as usize, (offset + 12) as usize, w, cx);
                                        }))));
                            }
                        }
                    } else {
                        panel = panel.child(finance_text("startup.finance.csv.months.unavailable", Role::Status,
                            "Monthly totals could not be verified for this review."));
                    }
                } else {
                    panel = panel.child(finance_text("startup.finance.csv.months.unavailable", Role::Status,
                        "Monthly totals are unavailable for this review."));
                }
            }
            if rows_page.is_none() {
                if let Some(rows) = p["sample"].as_array() {
                    if !rows.is_empty() {
                        panel = panel.child(finance_text(
                            "startup.finance.csv.sample.heading", Role::Heading,
                            format!("Previewing {} of {} rows · + money in · − money out", rows.len(), p["rows"]),
                        ));
                    }
                    for (index, row) in rows.iter().enumerate() {
                        let status = match impact["sampleDuplicates"][index].as_bool() {
                            Some(true) => "Matching saved entry, skipped · ",
                            Some(false) => "New · ",
                            None => "",
                        };
                        let repeated = if impact["sampleRepeated"][index] == true { "Repeated in file · " } else { "" };
                        let amount = row["amountMinor"].as_i64()
                            .and_then(|n| OrdinaryCurrency::for_code(&b.currency)?.format_transaction(n))
                            .unwrap_or_else(|| "Amount unavailable".to_owned());
                        panel = panel.child(finance_text(
                            format!("startup.finance.csv.sample.{index}"),
                            Role::Group,
                            format!(
                                "{status}{repeated}{} · {} · {} · {} · {amount}",
                                row["date"].as_str().unwrap_or(""),
                                row["merchant"].as_str().unwrap_or(""),
                                row["category"].as_str().unwrap_or(""),
                                row["flow"].as_str().unwrap_or("")
                            ),
                        ));
                    }
                }
            }
            panel = panel.child(self.csv_row_controls(b, p, rows_page.as_ref(), cx));
            let id = p["id"].as_str().unwrap_or("").to_owned();
            let discard_id = id.clone();
            let commit_binding = b.clone();
            let discard_binding = b.clone();
            panel = panel.child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        Button::new("startup.finance.csv.discard")
                            .label("Back to edit CSV")
                            .on_activate(
                                self.busy,
                                cx.listener(move |this, _, _, cx| {
                                    let finance = &mut this.finance;
                                    if !finance.busy && !finance.requires_reopen && finance.matches_csv_review(&discard_id, &discard_binding) {
                                        finance.discard_import_review();
                                        cx.notify();
                                    }
                                }),
                            ),
                    )
                    .child(
                        Button::new("startup.finance.csv.commit")
                            .label("Import reviewed transactions")
                            .on_activate(
                                self.busy,
                                cx.listener(move |this, _, w, cx| this.finance.commit_import(&id, &commit_binding, w, cx)),
                            ),
                    ),
            );
        }
        panel
    }
}

impl OrdinaryStartupView {
    pub(in crate::ordinary_startup_view) fn review_finance_csv_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.finance.csv_close_pending(window, cx) { return false; }
        self.section = super::super::Section::Finance;
        self.status = "Finish the Finance CSV review or explicitly discard the local CSV content before closing.".into();
        cx.notify();
        true
    }
}
