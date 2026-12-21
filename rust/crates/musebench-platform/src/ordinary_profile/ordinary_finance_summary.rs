use super::ProfileError;
use musebench_core::finance::{
    summary::finance_summary, CurrencyRuntime, FinanceContext, FinanceError,
};
use serde_json::{json, Value};

const DENIED: ProfileError = ProfileError::IdentityChanged;

pub(super) struct Currency<'a> {
    pub(super) code: &'a str,
    pub(super) digits: u8,
}
impl CurrencyRuntime for Currency<'_> {
    fn digits(&self, code: &str) -> Result<u8, FinanceError> {
        if code == self.code {
            Ok(self.digits)
        } else {
            Err(FinanceError::unavailable_format())
        }
    }
    fn format_minor(&self, _: f64, _: &str) -> Result<String, FinanceError> {
        Err(FinanceError::unavailable_format())
    }
}

pub(super) fn project(
    ledger: &Value,
    params: &Value,
    today: &str,
    digits: u8,
) -> Result<Value, ProfileError> {
    project_impl(ledger, params, today, digits, SummaryView::Bounded)
}

#[derive(PartialEq, Eq)]
enum SummaryView {
    Bounded,
    Dashboard,
    BudgetCategories,
    ReportRecurring,
    ReportDuplicates,
    PublicBounded,
    PublicDashboard,
    PublicBudgetCategories,
}

fn project_impl(
    ledger: &Value,
    params: &Value,
    today: &str,
    digits: u8,
    view: SummaryView,
) -> Result<Value, ProfileError> {
    let currency = params["currency"].as_str().ok_or(DENIED)?;
    let month = params["month"].as_str().ok_or(DENIED)?;
    let private = matches!(
        view,
        SummaryView::BudgetCategories
            | SummaryView::ReportRecurring
            | SummaryView::ReportDuplicates
            | SummaryView::PublicBudgetCategories
    );
    let public = matches!(
        view,
        SummaryView::PublicBounded
            | SummaryView::PublicDashboard
            | SummaryView::PublicBudgetCategories
    );
    let operation = if private {
        "budgetInventory"
    } else {
        let operation = params["operation"].as_str().ok_or(DENIED)?;
        if !matches!(operation, "overview" | "question" | "budgetReview") {
            return Err(DENIED);
        }
        operation
    };
    if digits > 20 {
        return Err(DENIED);
    }
    if ledger.is_null() {
        return Ok(Value::Null);
    }
    let items = ledger["items"].as_array().ok_or(DENIED)?;
    let accounts = ledger["accounts"].as_array().ok_or(DENIED)?;
    let rows = ledger["transactions"].as_array().ok_or(DENIED)?;
    if ledger["version"] != 1
        || (operation != "budgetInventory" && ledger["revision"].as_u64().is_none())
        || (operation == "budgetInventory"
            && !ledger["revision"]
                .as_f64()
                .is_some_and(|n| n.fract() == 0.0 && n.abs() <= 9_007_199_254_740_991.0))
        || (operation != "budgetInventory" && ledger["revision"] != params["revision"])
        || (operation == "budgetInventory"
            && ledger["revision"].as_f64() != params["revision"].as_f64())
        || (!public && ledger.get("config") != Some(&Value::Null))
        || (!public && ledger.get("link") != Some(&Value::Null))
        || items.len() > 16
        || accounts.len() > 100
        || rows.len() > 25000
        || (!public && items.iter().any(|item| item["source"] != "csv"))
        || (!public && accounts.iter().any(|a| a["type"] != "imported"))
    {
        return Err(DENIED);
    }
    let runtime = Currency {
        code: currency,
        digits,
    };
    let options = json!({"month":month,"currency":currency,"today":today});
    let calculate = if view == SummaryView::ReportDuplicates {
        musebench_core::finance::summary::ordinary_duplicate_report
    } else {
        finance_summary
    };
    let mut summary = match calculate(
        ledger,
        Some(&options),
        &FinanceContext {
            today,
            currency: &runtime,
        },
    ) {
        Ok(value) => value,
        Err(error)
            if matches!(
                error.code.as_deref(),
                Some("UNSUPPORTED_FINANCE_DATA" | "UNSUPPORTED_FINANCE_TOTAL")
            ) =>
        {
            return Ok(Value::Null);
        }
        Err(_) => return Err(DENIED),
    };
    // Preserve the source view's whole-list validation even beyond the display cap.
    if operation == "overview"
        && summary["recurring"]
            .as_array()
            .ok_or(DENIED)?
            .iter()
            .any(|r| {
                [
                    ("merchant", 400),
                    ("accountId", if public { 501 } else { 250 }),
                ]
                .iter()
                .any(|(field, limit)| {
                    r[*field].as_str().is_none_or(|s| {
                        s.is_empty()
                            || s.encode_utf16().count() > *limit
                            || s.chars().any(|c| c <= '\u{001f}' || c == '\u{007f}')
                    })
                }) || musebench_core::finance::date::finance_date(&r["nextDate"]).is_err()
            })
    {
        return Ok(Value::Null);
    }
    if matches!(view, SummaryView::Dashboard | SummaryView::PublicDashboard) {
        if let Some(cards) = musebench_core::finance::ordinary_spending::dashboard(ledger, &summary, month, today) {
            summary["spendingCards"] = cards;
        }
    }
    // Only displayable rows are ever sent across the private channel. Carry
    // the full response counts so the view can accurately report omissions.
    let object = summary.as_object_mut().ok_or(DENIED)?;
    if !matches!(view, SummaryView::Dashboard | SummaryView::PublicDashboard) {
        object.remove("currencies");
    }
    for (name, count, cap) in [
        ("categories", "categoryCount", 10),
        ("recurring", "recurringCount", 30),
        ("possibleDuplicates", "duplicateCount", 30),
    ] {
        let values = object
            .get_mut(name)
            .and_then(Value::as_array_mut)
            .ok_or(DENIED)?;
        let total = values.len();
        if private {
            let keep = match view {
                SummaryView::BudgetCategories | SummaryView::PublicBudgetCategories => {
                    name == "categories"
                }
                SummaryView::ReportRecurring => name == "recurring",
                SummaryView::ReportDuplicates => name == "possibleDuplicates",
                _ => false,
            };
            if !keep {
                values.clear();
            }
        } else if operation == "budgetReview" {
            values.retain(|r| name == "categories" && r["category"] == params["category"]);
        } else if (name == "possibleDuplicates" && params["topic"] != "duplicates")
            || (name == "recurring" && operation == "question" && params["topic"] != "recurring")
        {
            values.clear();
        } else {
            values.truncate(cap);
        }
        object.insert(count.into(), json!(total));
    }
    // Legacy malformed text can exceed the frame cap even after row limits.
    if operation != "budgetInventory"
        && serde_json::to_vec(&summary).map_err(|_| DENIED)?.len() > 512 * 1024
    {
        return Ok(Value::Null);
    }
    Ok(summary)
}

pub(super) fn project_plain(
    plain: Option<&[u8]>,
    params: &Value,
    today: &str,
    digits: u8,
) -> Result<Value, ProfileError> {
    project(&report_ledger(plain), params, today, digits)
}

// An omitted balance cannot establish an asset or debt. Only supply null
// on the transient desktop calculation, leaving the authenticated document,
// compatibility worker, budget review and model admission untouched.
fn desktop_balances(mut ledger: Value) -> Value {
    if let Some(accounts) = ledger.get_mut("accounts").and_then(Value::as_array_mut) {
        for account in accounts {
            if let Some(fields) = account.as_object_mut() {
                fields.entry("balanceMinor").or_insert(Value::Null);
            }
        }
    }
    ledger
}

pub(super) fn desktop_report(
    plain: Option<&[u8]>, params: &Value, today: &str, digits: u8,
) -> Result<Value, ProfileError> {
    if !matches!(params["operation"].as_str(), Some("question" | "overview")) {
        return Err(DENIED);
    }
    project(&desktop_balances(report_ledger(plain)), params, today, digits)
}

pub(super) fn dashboard_summary(
    plain: Option<&[u8]>,
    params: &Value,
    today: &str,
    digits: u8,
) -> Result<(Value, Value), ProfileError> {
    let ledger = desktop_balances(report_ledger(plain));
    let mut summary = project_impl(
        &ledger,
        params,
        today,
        digits,
        SummaryView::Dashboard,
    )?;
    let codes = dashboard_codes(&ledger, &mut summary);
    Ok((summary, codes))
}

// A failed calculation (for example, a total outside JS safe integers)
// should not remove access to other currencies in the authenticated ledger.
pub(super) fn dashboard_codes(ledger: &Value, summary: &mut Value) -> Value {
    let valid = |code: &str| code.len() == 3 && code.bytes().all(|b| b.is_ascii_uppercase());
    if let Some(values) = summary.get_mut("currencies") {
        if let Some(list) = values.as_array_mut() {
            list.retain(|v| v.as_str().is_some_and(valid));
            return values.take();
        }
    }
    let mut codes = std::collections::BTreeSet::new();
    for section in ["accounts", "transactions"] {
        for row in ledger[section].as_array().into_iter().flatten() {
            if let Some(code) = row["currency"].as_str().filter(|code| valid(code)) {
                codes.insert(code);
            }
        }
    }
    json!(codes)
}

// Matches the native Finance owner's 40 MiB ciphertext ceiling. Reject at
// this boundary as well for direct callers before allocating JSON values.
const MAX_LEDGER_PLAINTEXT: usize = 40 * 1024 * 1024;
fn report_ledger(plain: Option<&[u8]>) -> Value {
    if plain.is_some_and(|p| p.len() > MAX_LEDGER_PLAINTEXT) { return Value::Null; }
    match plain {
        Some(plain) => serde_json::from_slice(plain)
            .unwrap_or_else(|_| legacy_projection(plain, false).unwrap_or(Value::Null)),
        None => {
            json!({"version":1,"revision":0,"config":null,"link":null,"items":[],"accounts":[],"transactions":[],"budgets":{}})
        }
    }
}

// This typed entry point is reachable only from the protected budget reader;
// request parameters cannot opt other summary callers into the uncapped mode.
pub(super) fn budget_categories(
    plain: &[u8],
    params: &Value,
    today: &str,
    digits: u8,
) -> Result<Value, ProfileError> {
    let ledger = desktop_balances(legacy_projection(plain, true).unwrap_or(Value::Null));
    project_impl(
        &ledger,
        params,
        today,
        digits,
        SummaryView::BudgetCategories,
    )
}

// Only for a ledger already authenticated and sanitized by the provider reader.
pub(super) fn saved_public_report(
    ledger: &Value,
    params: &Value,
    today: &str,
    digits: u8,
    include_currencies: bool,
) -> Result<Value, ProfileError> {
    let view = if include_currencies {
        SummaryView::PublicDashboard
    } else {
        SummaryView::PublicBounded
    };
    project_impl(ledger, params, today, digits, view)
}
pub(super) fn public_budget_categories(
    ledger: &Value,
    params: &Value,
    today: &str,
    digits: u8,
) -> Result<Value, ProfileError> {
    project_impl(
        ledger,
        params,
        today,
        digits,
        SummaryView::PublicBudgetCategories,
    )
}

// Both values stay in-process until report_page projects a bounded page.
// A calendar needs the exact dates behind its matching recurring report.
pub(super) fn report_basis(
    plain: Option<&[u8]>,
    revision: i64,
    month: &str,
    code: &str,
    today: &str,
    digits: u8,
    recurring: bool,
) -> Result<(Value, Value), ProfileError> {
    let ledger = match plain {
        Some(plain) => legacy_projection(plain, true).unwrap_or(Value::Null),
        None => {
            json!({"version":1,"revision":0,"config":null,"link":null,"items":[],"accounts":[],"transactions":[],"budgets":{}})
        }
    };
    let ledger = desktop_balances(ledger);
    let params = json!({"revision":revision,"month":month,"currency":code});
    let view = if recurring {
        SummaryView::ReportRecurring
    } else {
        SummaryView::ReportDuplicates
    };
    let summary = project_impl(&ledger, &params, today, digits, view)?;
    Ok((ledger, summary))
}

// Earlier JS writers allowed lone UTF-16 surrogates in opaque metadata. Keep
// every field used by the calculation exact, and leave unrelated data on disk.
pub(super) fn legacy_projection(plain: &[u8], omit_budgets: bool) -> Option<Value> {
    if plain.len() > MAX_LEDGER_PLAINTEXT { return None; }
    use super::budget::{field, Members};
    let top: Members = serde_json::from_slice(plain).ok()?;
    let mut ledger = serde_json::Map::new();
    for key in ["version", "revision", "config", "link", "budgets"] {
        if key == "budgets" && omit_budgets {
            ledger.insert(key.into(), json!({}));
            continue;
        }
        let raw = field(&top, key).ok()?;
        ledger.insert(key.into(), serde_json::from_str(raw.get()).ok()?);
    }
    for (section, keys) in [
        ("items", &["source"][..]),
        ("accounts", &["type", "currency", "balanceMinor"][..]),
        (
            "transactions",
            &[
                "accountId",
                "date",
                "merchant",
                "amountMinor",
                "currency",
                "category",
                "flow",
                "pending",
            ][..],
        ),
    ] {
        let raw_rows = field(&top, section).ok()?.get();
        let rows = match section {
            "items" => bounded_rows::<16>(raw_rows)?,
            "accounts" => bounded_rows::<100>(raw_rows)?,
            _ => bounded_rows::<25000>(raw_rows)?,
        };
        let mut selected = Vec::with_capacity(rows.len());
        for raw in rows {
            let row: Members = serde_json::from_str(raw.get()).ok()?;
            let mut picked = serde_json::Map::new();
            for &key in keys {
                if let Ok(value) = field(&row, key) {
                    picked.insert(key.into(), serde_json::from_str(value.get()).ok()?);
                }
            }
            selected.push(Value::Object(picked));
        }
        ledger.insert(section.into(), Value::Array(selected));
    }
    Some(Value::Object(ledger))
}

// Borrow raw rows and stop at the first excess entry, before allocating
// selected objects or parsing their fields.
fn bounded_rows<const N: usize>(text: &str) -> Option<Vec<&serde_json::value::RawValue>> {
    use serde::de::{Deserializer, SeqAccess, Visitor};
    use serde_json::value::RawValue;
    struct Rows<const N: usize>;
    impl<'de, const N: usize> Visitor<'de> for Rows<N> {
        type Value = Vec<&'de RawValue>;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("a bounded ledger row array")
        }
        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<Self::Value, A::Error> {
            let mut rows = Vec::new();
            while let Some(row) = seq.next_element::<&'de RawValue>()? {
                if rows.len() == N { return Err(serde::de::Error::custom("too many ledger rows")); }
                rows.push(row);
            }
            Ok(rows)
        }
    }
    let mut de = serde_json::Deserializer::from_str(text);
    let rows = de.deserialize_seq(Rows::<N>).ok()?;
    de.end().ok()?;
    Some(rows)
}

#[cfg(test)]
#[test]
fn finance_projection_bounds_raw_rows_before_selecting_fields() {
    assert!(bounded_rows::<2>("[{},{}]").is_some());
    assert!(bounded_rows::<2>("[{},{},{}]").is_none());
    assert!(bounded_rows::<2>("[{},]").is_none());
    let oversized = vec![b' '; MAX_LEDGER_PLAINTEXT + 1];
    assert!(report_ledger(Some(&oversized)).is_null());
    assert!(legacy_projection(&oversized, false).is_none());
}

#[cfg(test)]
mod private_mode_tests {
    use super::*;
    #[test]
    fn ordinary_summary_requests_cannot_select_the_private_uncapped_mode() {
        let params =
            json!({"operation":"budgetInventory","currency":"USD","month":"2026-11","revision":0});
        let ledger = json!({"version":1,"revision":0,"config":null,"link":null,"items":[],"accounts":[],"transactions":[],"budgets":{}});
        assert!(project(&ledger, &params, "2026-11-30", 2).is_err());
        assert!(project_plain(None, &params, "2026-11-30", 2).is_err());
    }
}
