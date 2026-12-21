//! Checked integer amounts with the source model's JSON coercion and error order.
use super::{currency::currency_digits, CurrencyRuntime, FinanceError};
use serde_json::Value;

const MAX_MONEY: i64 = 100_000_000_000;

fn plain_decimal_error() -> FinanceError {
    FinanceError::new("Enter a plain decimal amount without thousands separators.")
}

fn range_error() -> FinanceError {
    FinanceError::new("Amount is outside the supported range.")
}

/// ECMAScript WhiteSpace and LineTerminator, deliberately excluding Rust's U+0085.
pub(crate) fn js_whitespace(c: char) -> bool {
    matches!(c, '\u{0009}'..='\u{000d}' | '\u{0020}' | '\u{00a0}' | '\u{1680}'
        | '\u{2000}'..='\u{200a}' | '\u{2028}' | '\u{2029}' | '\u{202f}' | '\u{205f}'
        | '\u{3000}' | '\u{feff}')
}

// JSON objects cannot have callable conversion hooks. An own noncallable toString
// shadows Object.prototype.toString and leaves no primitive conversion result.
pub(crate) fn js_string(value: &Value) -> Result<String, FinanceError> {
    Ok(match value {
        Value::Null => "null".into(),
        Value::Bool(value) => value.to_string(),
        Value::String(value) => value.clone(),
        Value::Number(value) => {
            let number = value.as_f64().ok_or_else(range_error)?;
            if number == 0.0 {
                "0".into()
            } else {
                ryu_js::Buffer::new().format(number).to_owned()
            }
        }
        Value::Array(values) => values
            .iter()
            .map(|value| {
                if value.is_null() {
                    Ok(String::new())
                } else {
                    js_string(value)
                }
            })
            .collect::<Result<Vec<_>, _>>()?
            .join(","),
        Value::Object(value) => {
            if value.contains_key("toString") {
                return Err(FinanceError {
                    name: "TypeError".into(),
                    message: "Cannot convert object to primitive value".into(),
                    code: None,
                });
            }
            "[object Object]".into()
        }
    })
}

pub fn money_minor(
    value: &Value,
    currency: &str,
    runtime: &dyn CurrencyRuntime,
) -> Result<i64, FinanceError> {
    // Currency errors precede both coercion and decimal syntax errors in JS.
    let digits = usize::from(currency_digits(currency, runtime)?);
    let coerced = js_string(value)?;
    let text = coerced.trim_matches(js_whitespace);
    decimal_minor(text, digits, MAX_MONEY)
}

/// Inclusive transaction list bounds in display order (outgoing is negative).
/// Archived rows can exceed the input cap for new ledger entries.
pub fn transaction_range(
    code: &str,
    minimum: &str,
    maximum: &str,
) -> Result<std::ops::RangeInclusive<i64>, FinanceError> {
    const LIMIT: i64 = 9_007_199_254_740_991;
    if minimum.is_empty() && maximum.is_empty() {
        return Ok(-LIMIT..=LIMIT);
    }
    let currency = super::ordinary_amount::OrdinaryCurrency::for_code(code)
        .ok_or_else(|| FinanceError::new("Choose one currency to filter by amount."))?;
    let parse = |text: &str, fallback| {
        if text.is_empty() {
            return Ok(fallback);
        }
        if text.len() > 80 {
            return Err(plain_decimal_error());
        }
        let normalized = text.replace('\u{2212}', "-");
        let value = normalized.strip_prefix('+').unwrap_or(&normalized);
        if normalized.starts_with("+-") {
            return Err(plain_decimal_error());
        }
        decimal_minor(value, usize::from(currency.digits), LIMIT)
    };
    let low = parse(minimum, -LIMIT)?;
    let high = parse(maximum, LIMIT)?;
    if low > high {
        return Err(FinanceError::new("The minimum amount must be at most the maximum."));
    }
    Ok(low..=high)
}

fn decimal_minor(text: &str, digits: usize, limit: i64) -> Result<i64, FinanceError> {
    let unsigned = text.strip_prefix('-').unwrap_or(text);
    let (whole, fraction) = unsigned.split_once('.').unwrap_or((unsigned, ""));
    if whole.is_empty()
        || !whole.bytes().all(|b| b.is_ascii_digit())
        || (unsigned.contains('.') && fraction.is_empty())
        || !fraction.bytes().all(|b| b.is_ascii_digit())
    {
        return Err(plain_decimal_error());
    }
    if fraction.bytes().skip(digits).any(|b| b != b'0') {
        return Err(FinanceError::new(
            "Amount has too many decimal places for its currency.",
        ));
    }
    // Fold digits instead of multiplying a floating point amount.
    let mut result = 0_i64;
    for byte in whole
        .bytes()
        .chain(fraction.bytes().take(digits))
        .chain(std::iter::repeat_n(
            b'0',
            digits.saturating_sub(fraction.len()),
        ))
    {
        result = result
            .checked_mul(10)
            .and_then(|v| v.checked_add(i64::from(byte - b'0')))
            .filter(|v| *v <= limit)
            .ok_or_else(range_error)?;
    }
    Ok(if text.starts_with('-') {
        -result
    } else {
        result
    })
}

#[cfg(test)]
#[test]
fn signed_activity_amounts_use_currency_precision_and_archive_limits() {
    assert_eq!(transaction_range("USD", "\u{2212}1.25", "+2").unwrap(), -125..=200);
    assert!(transaction_range("JPY", "", "0.1").is_err());
    assert!(transaction_range("KWD", "0.001", "").unwrap().contains(&1));
    assert!(transaction_range("CLF", "", "-0.0001").unwrap().contains(&-1));
    assert!(transaction_range("USD", "90071992547409.91", "").is_ok());
    assert!(transaction_range("USD", "90071992547409.92", "").is_err());
    for (code, low, high) in [
        ("", "1", ""), ("USD", "-1", "-2"), ("USD", "+-1", ""),
        ("USD", "1e2", ""), ("USD", "", "0.001"),
    ] {
        assert!(transaction_range(code, low, high).is_err());
    }
}

#[cfg(test)]
#[test]
fn csv_amount_decimal_syntax_rejects_ambiguous_grouping() {
    assert_eq!(decimal_minor("1234.56", 2, MAX_MONEY).unwrap(), 123456);
    assert_eq!(decimal_minor("-0.05", 2, MAX_MONEY).unwrap(), -5);
    assert_eq!(decimal_minor("1.2300", 2, MAX_MONEY).unwrap(), 123);
    for text in ["1,234", "1.234,56", "1,234.56", "1 234.56", "1\u{202f}234,56"] {
        assert!(decimal_minor(text, 2, MAX_MONEY).is_err(), "{text}");
    }
    assert!(decimal_minor("1.234", 2, MAX_MONEY).is_err());
}
