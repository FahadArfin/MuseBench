//! Source-compatible answer composition with host-injected Intl formatting.
use super::{currency, CurrencyRuntime, FinanceError};
use serde_json::Value;

pub(crate) fn boundary() -> FinanceError {
    FinanceError {
        name: "UnsupportedFinanceQuestion".into(),
        message: "Question coercions and malformed summary fields require retained JavaScript."
            .into(),
        code: Some("UNSUPPORTED_FINANCE_QUESTION".into()),
    }
}

pub fn format_money(
    value: f64,
    currency: &str,
    runtime: &dyn CurrencyRuntime,
) -> Result<String, FinanceError> {
    // Validation preserves the source currency error before delegation. The
    // host owns all locale symbols, spacing, rounding and negative-zero signs.
    currency::currency_digits(currency, runtime)?;
    runtime.format_minor(value, currency)
}

fn text<'a>(value: &'a Value, key: &str) -> Result<&'a str, FinanceError> {
    value.get(key).and_then(Value::as_str).ok_or_else(boundary)
}

fn number(value: &Value, key: &str) -> Result<f64, FinanceError> {
    value.get(key).and_then(Value::as_f64).ok_or_else(boundary)
}

fn count(value: &Value, key: &str) -> Result<u64, FinanceError> {
    value
        .get(key)
        .and_then(Value::as_f64)
        .filter(|n| n.fract() == 0.0 && (0.0..=9_007_199_254_740_991.0).contains(n))
        .map(|n| n as u64)
        .ok_or_else(boundary)
}

fn rows<'a>(value: &'a Value, key: &str) -> Result<&'a [Value], FinanceError> {
    value
        .get(key)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .ok_or_else(boundary)
}

/// The original offline question topics, in matching order. Only the
/// selected topic needs to leave the desktop input for a local calculation.
pub fn question_topic(question: &str) -> &'static str {
    let question = question.to_ascii_lowercase();
    for (topic, terms) in [
        ("recurring", &["subscri", "recurr", "bill"][..]),
        ("duplicates", &["duplicate", "unusual"][..]),
        ("balances", &["balance", "net worth"][..]),
    ] {
        if terms.iter().any(|s| question.contains(*s)) {
            return topic;
        }
    }
    "spending"
}

pub fn finance_question(
    question: &str,
    summary: &Value,
    runtime: &dyn CurrencyRuntime,
) -> Result<String, FinanceError> {
    let money = |n: f64| format_money(n, text(summary, "currency")?, runtime);
    // These are the exact alternatives and order of the source's non-u /i
    // regular expressions. ASCII folding leaves non-ASCII codepoints alone.
    let topic = question_topic(question);
    if topic == "recurring" {
        let recurring = rows(summary, "recurring")?;
        if recurring.is_empty() {
            return Ok("Not enough history to identify recurring charges. Estimates require at least three comparable posted charges.".into());
        }
        recurring
            .iter()
            .map(|r| {
                Ok(format!(
                    "{}: {}, {}, estimated next {} ({} observed charges).",
                    text(r, "merchant")?,
                    money(number(r, "amountMinor")?)?,
                    text(r, "cadence")?.to_lowercase(),
                    text(r, "nextDate")?,
                    count(r, "occurrences")?
                ))
            })
            .collect::<Result<Vec<_>, FinanceError>>()
            .map(|lines| lines.join("\n"))
    } else if topic == "duplicates" {
        let duplicates = rows(summary, "possibleDuplicates")?;
        if duplicates.is_empty() {
            return Ok("No matching same-day charges were found in the selected month. This does not rule out other unusual activity.".into());
        }
        duplicates.iter().map(|r| Ok(format!("{} matching {} charges of {} on {}. These may be legitimate; compare with your statement.",
            count(r,"count")?, text(r,"merchant")?, money(number(r,"amountMinor")?)?, text(r,"date")?
        ))).collect::<Result<Vec<_>, FinanceError>>().map(|lines|lines.join("\n"))
    } else if topic == "balances" {
        match summary.get("netWorth") {
            Some(Value::Null) => Ok("Balances are unavailable. CSV transaction imports do not establish account balances.".into()),
            Some(_) => Ok(format!("Known balances total {} in assets and {} in debt; their difference is {}. {} account balances are unavailable. Linked balances may be delayed.",
                money(number(summary,"assets")?)?,money(number(summary,"debt")?)?,money(number(summary,"netWorth")?)?,count(summary,"unknownBalances")?)),
            None => Err(boundary()),
        }
    } else {
        // Source formats the opening totals before mapping the first five rows.
        let opening = format!(
            "For {}, posted spending was {}, income {}, and net cash flow {}. Transfers and pending transactions are excluded.",
            text(summary, "month")?,
            money(number(summary, "spending")?)?,
            money(number(summary, "income")?)?,
            money(number(summary, "cashFlow")?)?
        );
        let categories = rows(summary, "categories")?
            .iter()
            .take(5)
            .map(|c| {
                Ok(format!(
                    "{}: {}",
                    text(c, "category")?,
                    money(number(c, "amountMinor")?)?
                ))
            })
            .collect::<Result<Vec<_>, FinanceError>>()?
            .join("\n");
        Ok(format!(
            "{opening}\n{categories}\nPrevious-month spending: {}. Coverage depends on imported or synced records.",
            money(number(summary, "previousSpending")?)?
        ))
    }
}
