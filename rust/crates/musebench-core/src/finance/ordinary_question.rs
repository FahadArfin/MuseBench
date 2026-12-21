use super::{question::finance_question, CurrencyRuntime, FinanceError};
use serde_json::{json, Value};

struct DisplayAmounts<'a> {
    currency: &'a str,
    digits: u8,
    amounts: &'a serde_json::Map<String, Value>,
}
impl CurrencyRuntime for DisplayAmounts<'_> {
    fn digits(&self, currency: &str) -> Result<u8, FinanceError> {
        if currency == self.currency {
            Ok(self.digits)
        } else {
            Err(FinanceError::unavailable_format())
        }
    }
    fn format_minor(&self, value: f64, currency: &str) -> Result<String, FinanceError> {
        self.digits(currency)?;
        // The map keys represent exact JavaScript-safe integer minor units.
        // A cast alone would silently truncate or saturate a different amount.
        if !value.is_finite() || value.fract() != 0.0 || value.abs() > 9_007_199_254_740_991.0 {
            return Err(FinanceError::unavailable_format());
        }
        let key = if value == 0.0 && value.is_sign_negative() {
            "-0".to_owned()
        } else {
            (value as i64).to_string()
        };
        self.amounts
            .get(&key)
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(FinanceError::unavailable_format)
    }
}

pub fn compose(mut summary: Value, topic: &str, digits: u8, formatted: &Value) -> Option<Value> {
    let amounts = formatted.as_object()?;
    if amounts.len() > 32
        || amounts.iter().any(|(key, value)| {
            key.len() > 17
                || key.parse::<i64>().is_err()
                || value.as_str().is_none_or(|s| {
                    s.is_empty() || s.len() > 128 || s.chars().any(char::is_control)
                })
        })
    {
        return None;
    }
    let currency = summary["currency"].as_str()?.to_owned();
    let runtime = DisplayAmounts {
        currency: &currency,
        digits,
        amounts,
    };
    // The source negates the sum of income, including an empty month's +0.
    // Preserve its sign for Intl's currency formatting without serializing it.
    if summary["income"].as_i64()? == 0 {
        summary["income"] = json!(-0.0);
        if summary["spending"].as_i64()? == 0 {
            summary["cashFlow"] = json!(-0.0);
        }
    }
    let (phrase, group) = match topic {
        "spending" => ("spending", None),
        "balances" => ("balances", None),
        "recurring" => ("recurring bills", Some(("recurring", "recurringCount"))),
        "duplicates" => (
            "duplicate charges",
            Some(("possibleDuplicates", "duplicateCount")),
        ),
        _ => return None,
    };
    let mut omitted = if let Some((rows, count)) = group {
        summary[count]
            .as_u64()?
            .checked_sub(summary[rows].as_array()?.len() as u64)?
    } else {
        0
    };
    loop {
        let answer = finance_question(phrase, &summary, &runtime).ok()?;
        if answer.len() <= 8192 {
            return Some(json!({"answer":answer,"omitted":omitted}));
        }
        summary[group?.0].as_array_mut()?.pop()?;
        omitted += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compose_rejects_fractional_and_unsafe_minor_units() {
        let mut summary = json!({"currency":"USD", "spending":1, "income":0,
            "possibleDuplicates":[{"merchant":"Sample", "count":2,
                "date":"2026-11-01", "amountMinor":1}], "duplicateCount":1});
        let formatted = json!({"1":"$0.01", "-1":"-$0.01", "9007199254740991":"maximum"});
        assert!(compose(summary.clone(), "duplicates", 2, &formatted).unwrap()["answer"]
            .as_str().unwrap().contains("$0.01"));
        for invalid in [json!(1.5), json!(-1.5), json!(9007199254740992_u64)] {
            summary["possibleDuplicates"][0]["amountMinor"] = invalid;
            assert!(compose(summary.clone(), "duplicates", 2, &formatted).is_none());
        }
        summary["possibleDuplicates"][0]["amountMinor"] = json!(9007199254740991_u64);
        assert!(compose(summary, "duplicates", 2, &formatted).unwrap()["answer"]
            .as_str().unwrap().contains("maximum"));
    }

    #[test]
    fn display_amounts_rejects_nonfinite_and_preserves_zero_and_safe_boundaries() {
        let formatted = json!({"0":"positive zero", "-0":"negative zero",
            "9007199254740991":"positive boundary", "-9007199254740991":"negative boundary"});
        let runtime = DisplayAmounts { currency: "USD", digits: 2, amounts: formatted.as_object().unwrap() };
        assert_eq!(runtime.format_minor(0.0, "USD").unwrap(), "positive zero");
        assert_eq!(runtime.format_minor(-0.0, "USD").unwrap(), "negative zero");
        assert_eq!(runtime.format_minor(9_007_199_254_740_991.0, "USD").unwrap(), "positive boundary");
        assert_eq!(runtime.format_minor(-9_007_199_254_740_991.0, "USD").unwrap(), "negative boundary");
        for amount in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -9_007_199_254_740_992.0] {
            assert!(runtime.format_minor(amount, "USD").is_err());
        }
    }

    #[test]
    fn ordinary_question_keeps_both_zero_signs_and_counts_byte_limited_rows() {
        let summary = json!({"month":"2026-11","currency":"USD","spending":0,"income":0,"cashFlow":0,
            "previousSpending":0,"categories":[]});
        let answer = compose(summary, "spending", 2, &json!({"0":"$0.00","-0":"-$0.00"})).unwrap();
        assert!(answer["answer"]
            .as_str()
            .unwrap()
            .contains("spending was $0.00, income -$0.00, and net cash flow -$0.00"));
        let charges = vec![
            json!({"merchant":"食".repeat(200),"count":2,"date":"2026-11-01","amountMinor":25});
            30
        ];
        let summary = json!({"currency":"USD","spending":750,"income":0,"possibleDuplicates":charges,"duplicateCount":34});
        let answer = compose(summary, "duplicates", 2, &json!({"25":"$0.25"})).unwrap();
        let text = answer["answer"].as_str().unwrap();
        assert!(text.len() <= 8192 && text.len() > 7000);
        assert_eq!(
            answer["omitted"].as_u64().unwrap(),
            34 - text.lines().count() as u64
        );
    }
}
