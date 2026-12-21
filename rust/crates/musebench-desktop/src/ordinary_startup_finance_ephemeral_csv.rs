//! Local, temporary CSV inspection. This lane never opens a Finance owner or writes a ledger.
use super::*;
use crate::ordinary_code_actor::{finance_mapping_fields::{MappingFields, LABELS}, FinanceColumns};
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use musebench_core::finance::ordinary_amount::OrdinaryCurrency;
use musebench_core::finance::{csv::parse_temporary_finance_csv, CurrencyRuntime, FinanceError};
use serde_json::json;
use zeroize::Zeroizing;

const LIMIT: usize = 64 * 1024;
const SAMPLE: usize = 8;

struct PreviewCurrency<'a>(&'a str, OrdinaryCurrency);
impl CurrencyRuntime for PreviewCurrency<'_> {
    fn digits(&self, code: &str) -> Result<u8, FinanceError> {
        if code == self.0 {
            Ok(self.1.digits)
        } else {
            Err(FinanceError::unavailable_format())
        }
    }
    fn format_minor(&self, _: f64, _: &str) -> Result<String, FinanceError> {
        Err(FinanceError::unavailable_format())
    }
}

struct Summary {
    count: usize,
    rows: Vec<String>,
}
#[cfg(test)]
fn inspect(text: &str, income: bool, code: &str, columns: &FinanceColumns) -> Result<Summary, ()> {
    inspect_format(text, income, code, columns, "standard").map_err(|_| ())
}
// Only display fixed guidance. Parser messages can contain pasted column names.
fn csv_preview_error(error: &FinanceError) -> &'static str {
    let message = if error.message.starts_with("Row ") {
        error.message.split_once(": ").map_or(error.message.as_str(), |(_, message)| message)
    } else { error.message.as_str() };
    if message.starts_with("CSV is missing the ") {
        return "Match the Date, Description and Amount column names to the CSV header.";
    }
    match message {
        "CSV needs a header and at least one transaction." => "Include a header and at least one transaction.",
        "CSV headers must be unique." => "Give each CSV column a unique header.",
        "Column count does not match the header." => "Check that each row has the same number of fields as the header.",
        "CSV has an unfinished quoted field." | "CSV has a misplaced quote." => "Check quoted fields and closing quotes.",
        "Description is empty." => "Fill in the description for each transaction.",
        "Type must be income, expense, refund or transfer." | "Amount sign conflicts with Type." =>
            "Check transaction types and the selected amount sign convention.",
        "Enter a plain comma decimal amount without thousands separators." |
        "Enter an amount matching the selected decimal and thousands separators." =>
            "Choose the matching decimal format and currency precision.",
        _ => "Check dates, amounts, currency and the selected CSV format.",
    }
}
fn inspect_format(text: &str, income: bool, code: &str, columns: &FinanceColumns, csv_format: &'static str) -> Result<Summary, &'static str> {
    if text.len() > LIMIT || text.is_empty() || !columns.valid() {
        return Err("Check the sample size and column mapping.");
    }
    let currency = OrdinaryCurrency::for_code(code).ok_or("Check the currency and CSV fields.")?;
    let options = json!({"currency":code, "positive": if income { "income" } else { "expense" }, "columns": columns, "format": csv_format});
    let value = parse_temporary_finance_csv(
        &json!(text),
        Some(&options),
        &PreviewCurrency(code, currency),
    )
    .map_err(|error| csv_preview_error(&error))?;
    let rows = value["rows"].as_array().ok_or("Check the currency and CSV fields.")?;
    let mut sample = Vec::new();
    for row in rows.iter().take(SAMPLE) {
        let clean = |key: &str| -> Result<String, &'static str> {
            Ok(row[key].as_str().ok_or("Check the currency and CSV fields.")?.chars().map(|c| {
                if c.is_control() || matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}') {
                    ' '
                } else { c }
            }).collect())
        };
        let amount = row["amountMinor"].as_i64().ok_or("Check the currency and CSV fields.")?;
        let formatted = currency.format(amount, false, false).ok_or("Check the currency and CSV fields.")?;
        sample.push(format!(
            "{} · {} · {} · {} · {}",
            clean("date")?,
            clean("merchant")?,
            formatted,
            clean("flow")?,
            clean("category")?
        ));
    }
    Ok(Summary {
        count: rows.len(),
        rows: sample,
    })
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn csv_format_preview_requires_explicit_format_and_rejects_mixed_separators() {
    let columns = FinanceColumns::default();
    let csv = "Date;Description;Amount\n2026-01-01;Market;12,34";
    assert!(inspect_format(csv, false, "USD", &columns, "standard").is_err());
    let summary = inspect_format(csv, false, "USD", &columns, "comma-decimal").unwrap();
    assert_eq!(summary.count, 1);
    assert!(summary.rows[0].contains("12.34"));
    assert_eq!(inspect_format("Date;Amount\n2026-01-01;12,34", false, "USD", &columns, "comma-decimal").err(),
        Some("Match the Date, Description and Amount column names to the CSV header."));
    assert_eq!(inspect_format("Date;Description;Amount\n2026-01-01;Market;12.34", false, "USD", &columns, "comma-decimal").err(),
        Some("Choose the matching decimal format and currency precision."));
    for amount in ["12.34", "1.234,56", "1,2,3", "12,345"] {
        let csv = format!("Date;Description;Amount\n2026-01-01;Market;{amount}");
        assert!(inspect_format(&csv, false, "USD", &columns, "comma-decimal").is_err());
    }
}

struct BoundPreview {
    text: Zeroizing<String>,
    income: bool,
    code: String,
    columns: FinanceColumns,
    csv_format: &'static str,
    result: Result<Summary, &'static str>,
}

pub(super) struct Preview {
    text: Entity<TextareaState>,
    currency: Entity<InputState>,
    mapping: MappingFields,
    mapping_expanded: bool,
    _changes: Vec<Subscription>,
    return_to_code: bool,
    income: bool,
    csv_format: &'static str,
    pending: bool,
    result: Option<BoundPreview>,
}

pub(super) fn open_button(
    finance: &FinanceBrowse,
    cx: &mut Context<OrdinaryStartupView>,
) -> Button {
    let generation = finance.generation;
    let blocked = !finance.can_preview_csv();
    Button::new("startup.finance.ephemeral.open")
        .label("Preview CSV without a ledger")
        .on_activate(
            blocked,
            cx.listener(move |this, _, w, cx| {
                let f = &mut this.finance;
                if this.section != super::super::Section::Finance
                    || f.generation != generation
                    || !f.can_preview_csv()
                {
                    return;
                }
                f.ephemeral_csv = Some(Preview::new(false, w, cx));
                cx.notify();
            }),
        )
}

impl FinanceBrowse {
    pub(in crate::ordinary_startup_view) fn dismiss_csv_preview(&mut self) {
        self.ephemeral_csv = None;
    }

    pub(in crate::ordinary_startup_view) fn can_preview_csv(&self) -> bool {
        !self.banks.active()
            && !self.busy
            && !self.writing
            && !self.modal_active()
            && !self.private_review_visible()
            && self.example.is_none()
            && !self.period.editing()
    }
}

#[cfg(feature = "standalone")]
impl OrdinaryStartupView {
    pub(in crate::ordinary_startup_view) fn preview_csv_from_code(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use super::super::Section;
        if self.section == Section::Code
            && self.finance.can_preview_csv()
            && self.navigate_local_section(Section::Finance, w, cx)
        {
            // Install before Finance renders so no dashboard read starts.
            self.finance.ephemeral_csv = Some(Preview::new(true, w, cx));
            cx.notify();
        }
    }
}

impl Preview {
    fn new(return_to_code: bool, w: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> Self {
        let text = cx.new(|cx| {
            TextareaState::new(w, cx)
                .auto_grow(4, 10)
                .placeholder("Paste CSV text")
        });
        let changes = cx.subscribe_in(&text, w, |view, field, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                if let Some(preview) = view
                    .finance
                    .ephemeral_csv
                    .as_mut()
                    .filter(|p| &p.text == field)
                {
                    preview.result = None;
                    cx.notify();
                }
            }
        });
        let currency = cx.new(|cx| {
            InputState::new(w, cx)
                .validate(|s, _| s.len() <= 3 && s.bytes().all(|c| c.is_ascii_alphabetic()))
        });
        currency.update(cx, |v, cx| v.set_value("USD", w, cx));
        let currency_changes = cx.subscribe_in(&currency, w, |view, field, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                if let Some(preview) = view
                    .finance
                    .ephemeral_csv
                    .as_mut()
                    .filter(|p| &p.currency == field)
                {
                    preview.result = None;
                    cx.notify();
                }
            }
        });
        let mapping = MappingFields::new(w, cx);
        let mut subscriptions = vec![changes, currency_changes];
        for field in &mapping.0 {
            subscriptions.push(cx.subscribe_in(field, w, |view, field, event, _, cx| {
                if matches!(event, InputEvent::Change) {
                    if let Some(preview) = view.finance.ephemeral_csv.as_mut()
                        .filter(|p| p.mapping.0.iter().any(|item| item == field)) {
                        preview.result = None;
                        cx.notify();
                    }
                }
            }));
        }
        Self {
            currency,
            mapping,
            mapping_expanded: false,
            return_to_code,
            text,
            _changes: subscriptions,
            income: false,
            csv_format: "standard",
            pending: false,
            result: None,
        }
    }

    pub(super) fn render(&self, generation: u64, cx: &mut Context<OrdinaryStartupView>) -> Div {
        let field = self.text.clone();
        let text = field.read(cx).value();
        let owner = field.entity_id();
        let currency = self.currency.clone();
        let code = currency.read(cx).value().to_ascii_uppercase();
        let income = self.income;
        let csv_format = self.csv_format;
        let columns = self.mapping.value(cx);
        let pending = self.pending;
        let mut panel = div().flex().flex_col().gap_2()
            .child(finance_text("startup.finance.ephemeral.heading", Role::Heading, "Temporary CSV preview"))
            .child("No ledger is opened or changed by this preview. Paste up to 64 KiB of UTF-8 CSV with Date, Description and Amount headers, or choose matching column names below. Category and Type are optional. Enter a three-letter currency code. This preview does not convert currencies. Closing this preview or leaving Finance discards the pasted text.")
            .child(div().flex().gap_2().items_center().child("Currency")
                .child(div().w(px(100.)).child(Input::new(&currency).aria_label("CSV currency code").disabled(pending))))
            .child(Textarea::new(&field).aria_label("CSV text for temporary preview").disabled(pending));
        panel = panel.child(Button::new("startup.finance.ephemeral.mapping")
            .label(if self.mapping_expanded { "Hide CSV column mapping" } else { "CSV column mapping" })
            .on_activate(pending, cx.listener(move |this, _, _, cx| {
                if this.finance.generation != generation { return; }
                if let Some(preview) = this.finance.ephemeral_csv.as_mut().filter(|p| p.text.entity_id() == owner) {
                    if !preview.pending { preview.mapping_expanded = !preview.mapping_expanded; cx.notify(); }
                }
            })));
        if self.mapping_expanded {
            panel = panel.child("Enter matching CSV header names. Leave Category or Type blank to ignore it.");
            for (mapping, label) in self.mapping.0.iter().zip(LABELS) {
                panel = panel.child(label).child(Input::new(mapping).aria_label(label).disabled(pending));
            }
        }
        panel = panel.child(
            Button::new("startup.finance.ephemeral.format")
                .label(super::csv::csv_format_label(csv_format))
                .on_activate(pending, cx.listener(move |this, _, _, cx| {
                    if this.finance.generation != generation { return; }
                    if let Some(p) = &mut this.finance.ephemeral_csv {
                        if !p.pending && p.text.entity_id() == owner {
                            p.csv_format = super::csv::next_csv_format(p.csv_format);
                            p.result = None;
                            cx.notify();
                        }
                    }
                })),
        );
        panel = panel.child(
            Button::new("startup.finance.ephemeral.sign")
                .label(if income {
                    "Positive amounts are income"
                } else {
                    "Positive amounts are expenses"
                })
                .on_activate(
                    pending,
                    cx.listener(move |this, _, _, cx| {
                        if this.finance.generation != generation {
                            return;
                        }
                        if let Some(p) = &mut this.finance.ephemeral_csv {
                            if !p.pending && p.text.entity_id() == owner {
                                p.income = !p.income;
                                p.result = None;
                                cx.notify();
                            }
                        }
                    }),
                ),
        );
        let active = field.clone();
        panel = panel.child(
            Button::new("startup.finance.ephemeral.review")
                .label("Review CSV")
                .on_activate(
                    pending || text.is_empty() || text.len() > LIMIT || code.len() != 3 || !columns.valid(),
                    cx.listener(move |this, _, w, cx| {
                        if this
                            .finance
                            .ephemeral_csv
                            .as_ref()
                            .is_none_or(|p| p.text.entity_id() != owner)
                        {
                            return;
                        }
                        if active.update(cx, |v, cx| v.marked_text_range(w, cx).is_some()) {
                            return;
                        }
                        if currency.update(cx, |v, cx| v.marked_text_range(w, cx).is_some()) {
                            return;
                        }
                        let code = currency.read(cx).value().to_ascii_uppercase();
                        if code.len() != 3 {
                            return;
                        }
                        let raw = active.read(cx).value();
                        if raw.len() > LIMIT || raw.is_empty() {
                            return;
                        }
                        let value = Zeroizing::new(raw.to_string());
                        let Some(preview) = &mut this.finance.ephemeral_csv else {
                            return;
                        };
                        if this.finance.generation != generation
                            || preview.pending
                            || preview.text.entity_id() != active.entity_id()
                            || value.is_empty()
                            || value.len() > LIMIT
                        {
                            return;
                        }
                        if preview.mapping.composing(w, cx) { return; }
                        let columns = preview.mapping.value(cx);
                        if !columns.valid() { return; }
                        let income = preview.income;
                        let csv_format = preview.csv_format;
                        preview.result = None;
                        preview.pending = true;
                        let task = cx.background_executor().spawn(async move {
                            let result = inspect_format(&value, income, &code, &columns, csv_format);
                            BoundPreview {
                                text: value,
                                income,
                                code,
                                columns,
                                csv_format,
                                result,
                            }
                        });
                        let expected = active.clone();
                        cx.spawn(async move |this, cx| {
                            let bound = task.await;
                            let _ = this.update(cx, |this, cx| {
                                if this.finance.generation != generation
                                    || this.section != super::super::Section::Finance
                                {
                                    return;
                                }
                                let Some(preview) = &mut this.finance.ephemeral_csv else {
                                    return;
                                };
                                if preview.text.entity_id() != expected.entity_id() {
                                    return;
                                }
                                preview.pending = false;
                                if preview.income == bound.income
                                    && preview.csv_format == bound.csv_format
                                    && preview.mapping.value(cx) == bound.columns
                                    && preview
                                        .currency
                                        .read(cx)
                                        .value()
                                        .eq_ignore_ascii_case(&bound.code)
                                    && preview.text.read(cx).value().as_ref() == bound.text.as_str()
                                {
                                    preview.result = Some(bound);
                                }
                                cx.notify();
                            });
                        })
                        .detach();
                        cx.notify();
                    }),
                ),
        );
        if !columns.valid() {
            panel = panel.child("Enter valid Date, Description and Amount column names before reviewing.");
        }
        if text.len() > LIMIT {
            panel = panel.child(
                "Preview accepts up to 64 KiB of pasted CSV. Shorten the sample to continue.",
            );
        }
        if pending {
            panel = panel.child("Reading CSV locally…");
        }
        if let Some(bound) = &self.result {
            if bound.text.as_str() == text.as_ref() && bound.income == income && bound.code == code
                && bound.columns == columns && bound.csv_format == csv_format
            {
                match &bound.result {
                    Ok(summary) => {
                        panel = panel.child(format!(
                            "{} rows parsed · showing first {}. No transactions were saved.",
                            summary.count,
                            summary.rows.len()
                        ));
                        for row in &summary.rows {
                            panel = panel.child(row.clone());
                        }
                    }
                    Err(message) => {
                        panel = panel.child(format!("Could not preview this CSV. {message}"));
                    }
                }
            } else {
                panel = panel.child("Input changed. Review again.");
            }
        }
        panel.child(
            Button::new("startup.finance.ephemeral.close")
                .label("Close and discard preview")
                .on_activate(
                    false,
                    cx.listener(move |this, _, w, cx| {
                        if this.finance.generation != generation {
                            return;
                        }
                        let Some(preview) = &this.finance.ephemeral_csv else {
                            return;
                        };
                        if preview.text.entity_id() != owner {
                            return;
                        }
                        if preview
                            .currency
                            .update(cx, |v, cx| v.marked_text_range(w, cx).is_some())
                        {
                            return;
                        }
                        if preview.mapping.composing(w, cx) { return; }
                        let field = preview.text.clone();
                        if field.update(cx, |v, cx| v.marked_text_range(w, cx).is_some()) {
                            return;
                        }
                        if preview.return_to_code
                            && !this.navigate_local_section(super::super::Section::Code, w, cx)
                        {
                            return;
                        }
                        field.update(cx, |v, cx| v.set_value(String::new(), w, cx));
                        this.finance.ephemeral_csv = None;
                        cx.notify();
                    }),
                ),
        )
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn temporary_preview_is_bounded_and_requires_headers() {
    let summary = inspect(
        "Date,Description,Amount\n2026-01-01,Coffee,2.50\n",
        false,
        "USD",
        &FinanceColumns::default(),
    )
    .unwrap();
    assert!(inspect(
        "Date,Description,Amount\n2026-01-01,Coffee,2.50\n",
        false,
        "JPY",
        &FinanceColumns::default()
    )
    .is_err());
    assert!(inspect(
        "Date,Description,Amount\n2026-01-01,Coffee,2.505\n",
        false,
        "KWD",
        &FinanceColumns::default()
    )
    .is_ok());
    assert_eq!(summary.count, 1);
    assert_eq!(summary.rows.len(), 1);
    assert!(
        summary.rows[0].contains("Coffee")
            && summary.rows[0].contains("$2.50")
            && summary.rows[0].contains("expense")
    );
    let credit = inspect(
        "Date,Description,Amount\n2026-01-01,Coffee,2.50\n",
        true,
        "USD",
        &FinanceColumns::default(),
    )
    .unwrap();
    assert!(credit.rows[0].contains("income"));
    assert!(inspect("Date,Amount\n2026-01-01,2.50\n", false, "USD", &FinanceColumns::default()).is_err());
    assert!(inspect(&"x".repeat(LIMIT + 1), false, "USD", &FinanceColumns::default()).is_err());
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn temporary_preview_uses_custom_columns_and_optional_omissions() {
    let csv = "When,Payee,Value\n2026-01-01,Coffee,2.50\n";
    let columns = FinanceColumns { date:"When".into(), description:"Payee".into(),
        amount:"Value".into(), category:String::new(), r#type:String::new() };
    assert_eq!(inspect(csv, false, "USD", &columns).unwrap().count, 1);
    assert!(inspect(csv, false, "USD", &FinanceColumns::default()).is_err());
    let mut changed = columns;
    changed.amount = "Missing".into();
    assert!(inspect(csv, false, "USD", &changed).is_err());
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn temporary_optional_blank_mapping_does_not_select_blank_header() {
    let columns = FinanceColumns { date:"When".into(), description:"Payee".into(),
        amount:"Value".into(), category:String::new(), r#type:String::new() };
    let compat_options = json!({"currency":"USD", "positive":"expense", "columns":&columns});
    assert!(musebench_core::finance::csv::parse_finance_csv(
        &json!("When,Payee,Value,\n2026-01-01,Coffee,2.50,Food\n"),
        Some(&compat_options), &PreviewCurrency("USD", OrdinaryCurrency::for_code("USD").unwrap()),
    ).is_err());
    for last in ["Food", "transfer", "income"] {
        let csv = format!("When,Payee,Value,\n2026-01-01,Coffee,2.50,{last}\n");
        let summary = inspect(&csv, false, "USD", &columns).unwrap();
        assert_eq!(summary.count, 1);
        assert!(summary.rows[0].contains("expense"));
        assert!(summary.rows[0].contains("Uncategorized"));
    }
}
