// Bounded, on-demand pages from an authenticated Finance summary.
// The caller owns ledger admission and revision checks before calling here.
use musebench_core::finance::{
    ordinary_amount::OrdinaryCurrency, ordinary_forecast, question::finance_question, summary::finance_summary,
    CurrencyRuntime, FinanceContext, FinanceError,
};
use serde_json::{json, Value};

const PAGE: usize = 4;
const ANSWER_BYTES: usize = 8 * 1024;
const RESPONSE_BYTES: usize = 64 * 1024;
const SAFE_INTEGER: i64 = 9_007_199_254_740_991;

#[derive(Clone, Copy)]
pub(super) enum ReportMode {
    Recurring,
    Duplicates,
}
impl ReportMode {
    fn field(self) -> &'static str {
        match self {
            Self::Recurring => "recurring",
            Self::Duplicates => "possibleDuplicates",
        }
    }
    fn topic(self) -> &'static str {
        match self {
            Self::Recurring => "recurring",
            Self::Duplicates => "duplicates",
        }
    }
}

struct Format<'a> {
    code: &'a str,
    currency: OrdinaryCurrency,
}
impl CurrencyRuntime for Format<'_> {
    fn digits(&self, code: &str) -> Result<u8, FinanceError> {
        if code == self.code {
            Ok(self.currency.digits)
        } else {
            Err(FinanceError::unavailable_format())
        }
    }
    fn format_minor(&self, value: f64, code: &str) -> Result<String, FinanceError> {
        self.digits(code)?;
        if !value.is_finite() || value.fract() != 0.0 || value.abs() > SAFE_INTEGER as f64 {
            return Err(FinanceError::unavailable_format());
        }
        self.currency
            .format(value as i64, value == 0.0 && value.is_sign_negative(), true)
            .ok_or_else(FinanceError::unavailable_format)
    }
}
fn text(value: &Value, key: &str, max: usize) -> Option<()> {
    let value = value[key].as_str()?;
    (!value.is_empty() && value.len() <= max && !value.chars().any(char::is_control)).then_some(())
}
fn integer(value: &Value, key: &str) -> Option<i64> {
    value[key]
        .as_i64()
        .filter(|n| n.unsigned_abs() <= SAFE_INTEGER as u64)
}
fn validated_row(row: &Value, mode: ReportMode, code: &str, format: &Format<'_>) -> Option<Value> {
    text(row, "merchant", 1600)?;
    let amount = integer(row, "amountMinor")?;
    let mut result = match mode {
        ReportMode::Recurring => {
            json!({"merchant":row["merchant"],"accountId":row["accountId"],"amountMinor":row["amountMinor"],"currency":row["currency"],"cadence":row["cadence"],"nextDate":row["nextDate"],"estimated":row["estimated"],"occurrences":row["occurrences"],"change":row["change"]})
        }
        ReportMode::Duplicates => {
            json!({"merchant":row["merchant"],"date":row["date"],"amountMinor":row["amountMinor"],"count":row["count"]})
        }
    };
    match mode {
        ReportMode::Recurring => {
            text(row, "accountId", 501 * 3)?;
            let change = integer(row, "change")?;
            if amount <= 0
                || row["currency"] != code
                || row["estimated"] != true
                || !matches!(row["cadence"].as_str(), Some("Weekly" | "Monthly"))
                || !row["occurrences"]
                    .as_u64()
                    .is_some_and(|n| (3..=25000).contains(&n))
                || musebench_core::finance::date::finance_date(&row["nextDate"]).is_err()
            {
                return None;
            }
            result["formattedChange"] = json!(format.currency.format(change, false, true)?);
        }
        ReportMode::Duplicates => {
            if row.get("accountId").is_some() {
                text(row, "accountId", 501 * 3)?;
                result["accountId"] = row["accountId"].clone();
            }
            if !row["count"]
                .as_u64()
                .is_some_and(|n| (2..=25000).contains(&n))
                || musebench_core::finance::date::finance_date(&row["date"]).is_err()
            {
                return None;
            }
        }
    }
    result["formattedAmount"] = json!(format.currency.format(amount, false, true)?);
    Some(result)
}

/// The caller supplies a full, admitted summary from the existing calculation.
/// Only this page, not the full summary, may cross the private channel.
pub(super) fn project(
    summary: &Value,
    revision: i64,
    month: &str,
    code: &str,
    mode: ReportMode,
    offset: usize,
) -> Option<Value> {
    if revision.unsigned_abs() > SAFE_INTEGER as u64
        || summary["month"] != month
        || summary["currency"] != code
        || musebench_core::finance::date::finance_date(&json!(format!("{month}-01"))).is_err()
    {
        return None;
    }
    let format = Format {
        code,
        currency: OrdinaryCurrency::for_code(code)?,
    };
    let source = summary[mode.field()].as_array()?;
    if source.len() > 25000 {
        return None;
    }
    let total = source.len();
    if offset % PAGE != 0 || (offset >= total && offset != 0) {
        return None;
    }
    let mut rows = Vec::new();
    let end = offset.saturating_add(PAGE).min(total);
    if offset < total {
        for row in &source[offset..end] {
            rows.push(validated_row(row, mode, code, &format)?);
        }
    }
    let page_summary = json!({"currency":code, (mode.field()):rows});
    let answer = finance_question(mode.topic(), &page_summary, &format).ok()?;
    let end = offset.checked_add(rows.len())?;
    let result = json!({"revision":revision,"month":month,"currency":code,"topic":mode.topic(),"offset":offset,"total":total,
        "nextOffset":if end < total {Some(end)} else {None},"previousOffset":offset.checked_sub(PAGE),"rows":rows,"answer":answer});
    (answer.len() <= ANSWER_BYTES && serde_json::to_vec(&result).ok()?.len() <= RESPONSE_BYTES)
        .then_some(result)
}

fn parse_topic(topic: &str) -> Option<ReportMode> {
    match topic {
        "recurring" => Some(ReportMode::Recurring),
        topic if ordinary_forecast::horizon(topic).is_some() => Some(ReportMode::Recurring),
        "duplicates" => Some(ReportMode::Duplicates),
        _ => None,
    }
}

fn forecast_page(
    data: &Value,
    summary: &Value,
    revision: i64,
    month: &str,
    code: &str,
    today: &str,
    topic: &str,
    offset: usize,
) -> Option<Value> {
    if !(0..=SAFE_INTEGER).contains(&revision)
        || summary["month"] != month || summary["currency"] != code
        || data["revision"].as_f64()? != revision as f64
    {
        return None;
    }
    let mut page = ordinary_forecast::page(data, summary, today, topic, offset)?;
    page["revision"] = json!(revision);
    page["month"] = json!(month);
    (serde_json::to_vec(&page).ok()?.len() <= RESPONSE_BYTES).then_some(page)
}

pub(super) fn from_plain(
    plain: Option<&[u8]>,
    revision: i64,
    month: &str,
    code: &str,
    today: &str,
    topic: &str,
    offset: usize,
) -> Option<Value> {
    let mode = parse_topic(topic)?;
    let currency = OrdinaryCurrency::for_code(code)?;
    let (data, summary) = super::summary::report_basis(
        plain,
        revision,
        month,
        code,
        today,
        currency.digits,
        matches!(mode, ReportMode::Recurring),
    )
    .ok()?;
    if ordinary_forecast::horizon(topic).is_some() {
        return forecast_page(&data, &summary, revision, month, code, today, topic, offset);
    }
    project(&summary, revision, month, code, mode, offset)
}

pub(super) fn from_normalized(
    data: &Value,
    revision: i64,
    month: &str,
    code: &str,
    today: &str,
    topic: &str,
    offset: usize,
) -> Option<Value> {
    let mode = parse_topic(topic)?;
    if data["transactions"].as_array()?.len() > 25000 || data["accounts"].as_array()?.len() > 100 {
        return None;
    }
    let currency = OrdinaryCurrency::for_code(code)?;
    let runtime = Format { code, currency };
    let options = json!({"month":month,"currency":code,"today":today});
    let calculate = match mode {
        ReportMode::Duplicates => musebench_core::finance::summary::ordinary_duplicate_report,
        ReportMode::Recurring => finance_summary,
    };
    let summary = calculate(
        data,
        Some(&options),
        &FinanceContext {
            today,
            currency: &runtime,
        },
    )
    .ok()?;
    if ordinary_forecast::horizon(topic).is_some() {
        return forecast_page(data, &summary, revision, month, code, today, topic, offset);
    }
    project(&summary, revision, month, code, mode, offset)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn csv_review_months_cover_new_entries_and_report_earlier_omissions() {
        let mut impact = super::super::csv_preview::ImportImpact::default();
        let row = |date: &str, flow: &str, amount: i64| json!({
            "date":date,"flow":flow,"amountMinor":amount,"category":"Uncategorized","merchant":"Demo"
        });
        impact.record(&row("2024-12-01", "expense", 9999), true).unwrap();
        impact.record(&row("2025-01-01", "expense", 100), false).unwrap();
        impact.record(&row("2025-01-01", "expense", 100), true).unwrap();
        for month in 2..=12 {
            impact.record(&row(&format!("2025-{month:02}-01"), "expense", 100), false).unwrap();
        }
        impact.record(&row("2026-01-01", "expense", 100), false).unwrap();
        impact.record(&row("2026-01-02", "refund", -25), false).unwrap();
        impact.record(&row("2026-01-03", "income", -200), false).unwrap();
        impact.record(&row("2026-01-04", "transfer", 300), false).unwrap();
        impact.record(&row("2026-01-01", "expense", 100), true).unwrap();
        let review = impact.display("USD").unwrap();
        assert_eq!(review["sampleDuplicates"], json!([true, false, true, false, false, false]));
        assert_eq!(review["first"], "2025-01-01");
        assert_eq!(review["last"], "2026-01-04");
        assert_eq!(review["uncategorized"], 16);
        assert_eq!(review["totals"]["transactionCount"], 16);
        assert_eq!(review["totals"]["spending"], "$12.75");
        let months = &review["months"];
        assert_eq!(months["monthCount"], 13);
        assert_eq!(months["omittedRows"], 1);
        let rows = months["rows"].as_array().unwrap();
        assert_eq!(rows.len(), 12);
        assert_eq!(rows[0]["month"], "2025-02");
        assert_eq!(rows[0]["totals"]["transactionCount"], 1);
        assert_eq!(rows[11]["month"], "2026-01");
        assert_eq!(rows[11]["totals"]["transactionCount"], 4);
        assert_eq!(rows[11]["totals"]["currency"], "USD");
        assert_eq!(rows[11]["totals"]["income"], "$2.00");
        assert_eq!(rows[11]["totals"]["spending"], "$0.75");
        assert_eq!(rows[11]["totals"]["sent"], "$3.00");
        assert_eq!(months["offset"], 0);
        let earlier = impact.month_page("USD", 12).unwrap();
        assert_eq!(earlier["offset"], 12);
        assert_eq!(earlier["monthCount"], 13);
        assert_eq!(earlier["omittedRows"], 15);
        assert_eq!(earlier["rows"].as_array().unwrap().len(), 1);
        assert_eq!(earlier["rows"][0]["month"], "2025-01");
        assert_eq!(earlier["rows"][0]["totals"]["spending"], "$1.00");
        assert!(impact.month_page("USD", 1).is_none());
        assert!(impact.month_page("USD", 24).is_none());
    }
    #[test]
    fn csv_review_row_pages_preserve_nonblank_record_order_and_duplicate_filters() {
        let mut impact = super::super::csv_preview::ImportImpact::default();
        for index in 0..45 {
            impact.record(&json!({"date":"2026-01-01","merchant":format!("Demo {index}"),
                "category":"Food","flow":"expense","amountMinor":125}), index % 2 == 0).unwrap();
        }
        assert!(impact.matches_counts(&json!({"rows":45,"added":22,"duplicates":23})));
        assert!(!impact.matches_counts(&json!({"rows":45,"added":23,"duplicates":22})));
        let first = impact.row_page("USD", "all", 0).unwrap();
        assert_eq!(first["rows"].as_array().unwrap().len(), 20);
        assert_eq!(first["rows"][0]["record"], 2);
        assert_eq!(first["rows"][0]["duplicate"], true);
        assert_eq!(first["rows"][1]["amount"], "−$1.25");
        assert_eq!(first["nextOffset"], 20);
        let last = impact.row_page("USD", "all", 40).unwrap();
        assert_eq!(last["rows"].as_array().unwrap().len(), 5);
        assert_eq!(last["rows"][4]["record"], 46);
        assert!(last["nextOffset"].is_null());
        assert_eq!(last["previousOffset"], 20);
        let fresh = impact.row_page("USD", "new", 20).unwrap();
        assert_eq!(fresh["total"], 22);
        assert_eq!(fresh["rows"][0]["record"], 43);
        assert_eq!(fresh["rows"][0]["duplicate"], false);
        let duplicates = impact.row_page("USD", "duplicates", 20).unwrap();
        assert_eq!(duplicates["total"], 23);
        assert_eq!(duplicates["rows"][0]["record"], 42);
        assert_eq!(duplicates["rows"][0]["duplicate"], true);
        assert!(impact.row_page("USD", "new", 40).is_none());
        assert!(impact.row_page("USD", "unknown", 0).is_none());
    }
    #[test]
    fn csv_review_projection_rejects_overlong_fields_and_caps_rows_and_pages() {
        let mut impact = super::super::csv_preview::ImportImpact::default();
        let row = json!({"date":"2026-01-01","merchant":"Demo","category":"Food","flow":"expense","amountMinor":100});
        let mut oversized = row.clone();
        oversized["merchant"] = json!("x".repeat(181));
        assert!(impact.record(&oversized, false).is_none());
        for index in 0..10000 { impact.record(&row, index % 2 == 0).unwrap(); }
        assert!(impact.record(&row, true).is_none());
        assert!(impact.matches_counts(&json!({"rows":10000,"added":5000,"duplicates":5000})));
        let all = impact.row_page("USD", "all", 9980).unwrap();
        assert_eq!(all["rows"].as_array().unwrap().len(), 20);
        assert_eq!(all["rows"][19]["record"], 10001);
        assert!(all["nextOffset"].is_null());
        let duplicates = impact.row_page("USD", "duplicates", 4980).unwrap();
        assert_eq!(duplicates["total"], 5000);
        assert_eq!(duplicates["rows"].as_array().unwrap().len(), 20);
        assert!(duplicates["nextOffset"].is_null());
    }
    #[test]
    fn page_keeps_order_formats_original_answers_and_covers_all_rows() {
        let rows: Vec<_> = (0..47).map(|n| json!({"merchant":format!("Store {n}"),"accountId":"cash","amountMinor":1234,"currency":"USD","cadence":"Monthly","nextDate":"2026-12-01","estimated":true,"occurrences":3,"change":100})).collect();
        let summary = json!({"month":"2026-11","currency":"USD","recurring":rows});
        let first = project(&summary, 4, "2026-11", "USD", ReportMode::Recurring, 0).unwrap();
        assert_eq!(first["total"], 47);
        assert_eq!(first["nextOffset"], 4);
        assert_eq!(first["rows"][0]["formattedAmount"], "$12.34");
        assert!(first["answer"].as_str().unwrap().starts_with(
            "Store 0: $12.34, monthly, estimated next 2026-12-01 (3 observed charges)."
        ));
        let last = project(&summary, 4, "2026-11", "USD", ReportMode::Recurring, 44).unwrap();
        assert_eq!(last["rows"].as_array().unwrap().len(), 3);
        assert!(last["nextOffset"].is_null());
        assert!(project(&summary, 4, "2026-10", "USD", ReportMode::Recurring, 0).is_none());
    }
    #[test]
    fn duplicate_answer_and_empty_state_are_source_strings() {
        let summary = json!({"month":"2026-11","currency":"USD","possibleDuplicates":[{"merchant":"Cafe","date":"2026-11-02","amountMinor":500,"count":2}]});
        let page = project(&summary, 1, "2026-11", "USD", ReportMode::Duplicates, 0).unwrap();
        assert_eq!(
            page["answer"],
            "2 matching Cafe charges of $5.00 on 2026-11-02. These may be legitimate; compare with your statement."
        );
        let empty = json!({"month":"2026-11","currency":"USD","possibleDuplicates":[]});
        assert!(
            project(&empty, 1, "2026-11", "USD", ReportMode::Duplicates, 0).unwrap()["answer"]
                .as_str()
                .unwrap()
                .starts_with("No matching same-day charges")
        );
    }
    #[test]
    fn normalized_provider_paginates_more_than_thirty_original_duplicate_answers() {
        let script = r#"
            import {financeSummary,financeQuestion} from './src/shared/finance-model.mjs';
            const transactions=[];
            for(let i=0;i<35;i++) for(let j=0;j<2;j++) transactions.push({accountId:'a',date:'2026-11-02',merchant:'Store '+i,amountMinor:100+i,currency:'USD',category:'Food',flow:'expense',pending:false});
            const data={accounts:[{type:'depository',currency:'USD',balanceMinor:100}],transactions,budgets:{}};
            const summary=financeSummary(data,{month:'2026-11',currency:'USD',today:'2026-11-30'});
            console.log(JSON.stringify({data,answer:financeQuestion('duplicate charges',summary)}));
        "#;
        let output = std::process::Command::new("node")
            .current_dir(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
            .args(["--input-type=module", "-e", script])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let expected: Value = serde_json::from_slice(&output.stdout).unwrap();
        let mut offset = 0;
        let mut answers = Vec::new();
        loop {
            let page = from_normalized(
                &expected["data"],
                8,
                "2026-11",
                "USD",
                "2026-11-30",
                "duplicates",
                offset,
            )
            .unwrap();
            assert_eq!(page["total"], 35);
            answers.push(page["answer"].as_str().unwrap().to_owned());
            match page["nextOffset"].as_u64() {
                Some(next) => offset = next as usize,
                None => break,
            }
        }
        assert_eq!(answers.join("\n"), expected["answer"].as_str().unwrap());
    }
}
