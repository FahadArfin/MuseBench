//! Source-compatible CSV state machine. Limits count ECMAScript UTF-16 units.
use super::{
    CurrencyRuntime, FinanceError, currency,
    date::finance_date,
    money::{js_string, js_whitespace, money_minor},
};
use serde_json::{Value, json};
use std::collections::HashSet;

fn records(text: &str, delimiter: char) -> Result<Vec<Vec<String>>, FinanceError> {
    let mut input = text
        .strip_prefix('\u{feff}')
        .unwrap_or(text)
        .chars()
        .peekable();
    let (mut result, mut row, mut field) = (Vec::new(), Vec::new(), String::new());
    let (mut quoted, mut after_quote, mut units) = (false, false, 0);
    loop {
        let c = input.next();
        if quoted {
            match c {
                None => return Err(FinanceError::new("CSV has an unfinished quoted field.")),
                Some('"') if input.peek() == Some(&'"') => {
                    input.next();
                    field.push('"');
                    units += 1;
                }
                Some('"') => {
                    quoted = false;
                    after_quote = true;
                }
                Some(c) => {
                    field.push(c);
                    units += c.len_utf16();
                }
            }
            // The source deliberately skips the 20,000-unit guard in quoted fields.
            continue;
        }
        match c {
            Some('"') => {
                if !field.is_empty() || after_quote {
                    return Err(FinanceError::new("CSV has a misplaced quote."));
                }
                quoted = true;
            }
            Some(c) if c == delimiter || c == '\n' || c == '\r' => {
                row.push(std::mem::take(&mut field));
                units = 0;
                after_quote = false;
                if c != delimiter {
                    if row.iter().any(|v| !v.trim_matches(js_whitespace).is_empty()) {
                        result.push(std::mem::take(&mut row));
                    }
                    row.clear();
                    if c == '\r' && input.peek() == Some(&'\n') { input.next(); }
                }
                if result.len() > 10001 { return Err(FinanceError::new("Import at most 10,000 transaction rows.")); }
            }
            None => {
                row.push(std::mem::take(&mut field));
                if row.iter().any(|v| !v.trim_matches(js_whitespace).is_empty()) {
                    result.push(std::mem::take(&mut row));
                }
                if result.len() > 10001 {
                    return Err(FinanceError::new("Import at most 10,000 transaction rows."));
                }
            }
            Some(c) => {
                if after_quote {
                    return Err(FinanceError::new(
                        "CSV has characters after a closing quote.",
                    ));
                }
                field.push(c);
                units += c.len_utf16();
                if units > 20000 {
                    return Err(FinanceError::new("CSV field is too long."));
                }
            }
        }
        if c.is_none() {
            break;
        }
    }
    Ok(result)
}

fn property<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    value.as_object().and_then(|v| v.get(key))
}
fn nullish(value: Option<&Value>) -> Option<&Value> {
    value.filter(|v| !v.is_null())
}
fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(v) => *v,
        Value::Number(v) => v.as_f64() != Some(0.0),
        Value::String(v) => !v.is_empty(),
        _ => true,
    }
}

// Keep source error precedence if a later row fails. An unpaired-surrogate
// intermediate can never escape: successful parses with this flag are retained JS.
fn short(text: &str, max: usize, tail: &mut Option<u16>) -> String {
    let cleaned: String = text
        .chars()
        .map(|c| {
            if c <= '\u{1f}' || c == '\u{7f}' {
                ' '
            } else {
                c
            }
        })
        .collect();
    let mut units = 0;
    let mut result = String::new();
    for c in cleaned.trim_matches(js_whitespace).chars() {
        if units == max {
            break;
        }
        units += c.len_utf16();
        if units > max {
            *tail = Some(c.encode_utf16(&mut [0; 2])[0]);
            result.push('\u{fffd}');
            break;
        }
        result.push(c);
    }
    result
}

fn transfer_category(category: &str) -> bool {
    let lower = category.to_ascii_lowercase();
    if lower.contains("transfer") {
        return true;
    }
    // The source regex has no `u` flag: each dot consumes one UTF-16 unit.
    let units: Vec<u16> = lower.encode_utf16().collect();
    units.windows(19).any(|w| {
        w[..6].iter().copied().eq("credit".encode_utf16())
            && !matches!(w[6], 0x0a | 0x0d | 0x2028 | 0x2029)
            && w[7..11].iter().copied().eq("card".encode_utf16())
            && !matches!(w[11], 0x0a | 0x0d | 0x2028 | 0x2029)
            && w[12..].iter().copied().eq("payment".encode_utf16())
    })
}

pub fn parse_finance_csv(
    text: &Value,
    options: Option<&Value>,
    runtime: &dyn CurrencyRuntime,
) -> Result<Value, FinanceError> {
    parse_finance_csv_with_mapping(text, options, runtime, false)
}

/// A temporary native preview treats empty optional mappings as disabled.
/// Compatibility and persisted imports retain their historical interpretation.
pub fn parse_temporary_finance_csv(
    text: &Value,
    options: Option<&Value>,
    runtime: &dyn CurrencyRuntime,
) -> Result<Value, FinanceError> {
    parse_finance_csv_with_mapping(text, options, runtime, true)
}

fn parse_finance_csv_with_mapping(
    text: &Value,
    options: Option<&Value>,
    runtime: &dyn CurrencyRuntime,
    ignore_empty_optional: bool,
) -> Result<Value, FinanceError> {
    let text = text
        .as_str()
        .ok_or_else(|| FinanceError::new("CSV must be UTF-8 text up to 2 MiB."))?;
    let (headers, rows) = parse_csv_impl(text, options, runtime, ignore_empty_optional)?;
    if rows
        .iter()
        .any(|r| r.merchant_tail.is_some() || r.category_tail.is_some())
    {
        return Err(FinanceError { name: "UnsupportedCapability".into(), message: "CSV truncation produces an unpaired UTF-16 surrogate; retain this input in JavaScript.".into(), code: Some("UTF16_SURROGATE_BOUNDARY".into()) });
    }
    Ok(json!({"headers":headers,"rows":rows.into_iter().map(|r|r.value).collect::<Vec<_>>()}))
}

pub struct OrdinaryCsvRow {
    pub value: Value,
    pub merchant_tail: Option<u16>,
    pub category_tail: Option<u16>,
    pub negative_zero: bool,
}

pub fn parse_ordinary_csv(
    text: &str,
    options: Option<&Value>,
    runtime: &dyn CurrencyRuntime,
) -> Result<(Vec<String>, Vec<OrdinaryCsvRow>), FinanceError> {
    parse_csv_impl(text, options, runtime, false)
}

fn parse_csv_impl(
    text: &str,
    options: Option<&Value>,
    runtime: &dyn CurrencyRuntime,
    ignore_empty_optional: bool,
) -> Result<(Vec<String>, Vec<OrdinaryCsvRow>), FinanceError> {
    if text.encode_utf16().count() > 2 * 1024 * 1024 {
        return Err(FinanceError::new("CSV must be UTF-8 text up to 2 MiB."));
    }
    if options == Some(&Value::Null) {
        return Err(FinanceError {
            name: "TypeError".into(),
            message: "Cannot read properties of null (reading 'currency')".into(),
            code: None,
        });
    }
    let empty = json!({});
    let options = options.unwrap_or(&empty);
    let currency = nullish(property(options, "currency")).map_or(Ok("USD"), |v| {
        v.as_str().ok_or_else(currency::invalid_currency)
    })?;
    currency::currency_digits(currency, runtime)?;
    let positive = nullish(property(options, "positive"));
    if positive.is_some_and(|v| v != "expense" && v != "income") {
        return Err(FinanceError::new("Choose the amount sign convention."));
    }
    let format = match nullish(property(options, "format")) {
        None => "standard",
        Some(value) => value.as_str().ok_or_else(|| FinanceError::new("Choose a CSV format."))?,
    };
    if !matches!(format, "standard" | "comma-decimal" | "grouped-period" | "grouped-comma") { return Err(FinanceError::new("Choose a CSV format.")); }
    let comma_decimal = matches!(format, "comma-decimal" | "grouped-comma");
    let mut records = records(text, if comma_decimal { ';' } else { ',' })?;
    if records.len() < 2 {
        return Err(FinanceError::new(
            "CSV needs a header and at least one transaction.",
        ));
    }
    let headers: Vec<String> = records
        .remove(0)
        .into_iter()
        .map(|v| v.trim_matches(js_whitespace).to_owned())
        .collect();
    let lower: Vec<String> = headers
        .iter()
        .map(|v| crate::history_find::js_lowercase(v))
        .collect();
    if lower.iter().collect::<HashSet<_>>().len() != headers.len() {
        return Err(FinanceError::new("CSV headers must be unique."));
    }
    let defaults = json!({"date":"Date","description":"Description","amount":"Amount","category":"Category","type":"Type"});
    let columns = nullish(property(options, "columns")).unwrap_or(&defaults);
    let index = |key: &str| -> Result<Option<usize>, FinanceError> {
        let name = nullish(property(columns, key))
            .map(js_string)
            .transpose()?
            .unwrap_or_default();
        let name = crate::history_find::js_lowercase(&name);
        if ignore_empty_optional && matches!(key, "category" | "type") && name.is_empty() {
            return Ok(None);
        }
        Ok(lower.iter().position(|v| v == &name))
    };
    let required = |key: &str| -> Result<usize, FinanceError> {
        if let Some(position) = index(key)? {
            Ok(position)
        } else {
            let name = property(columns, key)
                .filter(|v| truthy(v))
                .map(js_string)
                .transpose()?
                .unwrap_or_else(|| key.to_owned());
            Err(FinanceError::new(format!(
                "CSV is missing the {name} column. Choose matching column names."
            )))
        }
    };
    let date_column = required("date")?;
    let description_column = required("description")?;
    let amount_column = required("amount")?;
    // Optional mappings are read after validating the amount. Cache their
    // lookups, but propagate conversion errors in row order with row context.
    let category_column = index("category");
    let type_column = index("type");
    let mut rows = Vec::with_capacity(records.len());
    for (i, values) in records.iter().enumerate() {
        let result = (|| -> Result<OrdinaryCsvRow, FinanceError> {
            if values.len() != headers.len() {
                return Err(FinanceError::new("Column count does not match the header."));
            }
            let optional = |position: Option<usize>| -> &str {
                position
                    .and_then(|n| values.get(n))
                    .map(String::as_str)
                    .unwrap_or("")
            };
            let date = finance_date(&json!(values[date_column].trim_matches(js_whitespace)))?;
            let mut merchant_tail = None;
            let merchant = short(&values[description_column], 180, &mut merchant_tail);
            if merchant.is_empty() {
                return Err(FinanceError::new("Description is empty."));
            }
            let decimal = values[amount_column].as_str();
            let income_sign = positive == Some(&json!("income"));
            let normalized;
            let decimal_value = if matches!(format, "grouped-period" | "grouped-comma") {
                normalized = normalize_grouped_amount(decimal, comma_decimal)?;
                normalized.as_str()
            } else if comma_decimal {
                let trimmed = decimal.trim_matches(js_whitespace);
                if trimmed.contains('.') || trimmed.matches(',').count() > 1 {
                    return Err(FinanceError::new("Enter a plain comma decimal amount without thousands separators."));
                }
                normalized = trimmed.replace(',', ".");
                normalized.as_str()
            } else { decimal };
            let amount = money_minor(&json!(decimal_value), currency, runtime)? * if income_sign { -1 } else { 1 };
            let category = optional(category_column.clone()?);
            let mut category_tail = None;
            let category = short(
                if category.is_empty() {
                    "Uncategorized"
                } else {
                    category
                },
                80,
                &mut category_tail,
            );
            let explicit = crate::history_find::js_lowercase(
                optional(type_column.clone()?).trim_matches(js_whitespace),
            );
            if !explicit.is_empty()
                && !["income", "expense", "refund", "transfer"].contains(&explicit.as_str())
            {
                return Err(FinanceError::new(
                    "Type must be income, expense, refund or transfer.",
                ));
            }
            let flow = if !explicit.is_empty() {
                explicit.as_str()
            } else if transfer_category(&category) {
                "transfer"
            } else if category.to_ascii_lowercase().contains("refund") {
                "refund"
            } else if amount < 0 {
                "income"
            } else {
                "expense"
            };
            if ((flow == "income" || flow == "refund") && amount > 0)
                || (flow == "expense" && amount < 0)
            {
                return Err(FinanceError::new("Amount sign conflicts with Type."));
            }
            Ok(OrdinaryCsvRow {
                value: json!({"date":date,"merchant":merchant,"amountMinor":amount,"currency":currency,"category":category,"flow":flow,"pending":false}),
                merchant_tail,
                category_tail,
                negative_zero: amount == 0
                    && (decimal.trim_matches(js_whitespace).starts_with('-') ^ income_sign),
            })
        })();
        rows.push(
            result
                .map_err(|error| FinanceError::new(format!("Row {}: {}", i + 2, error.message)))?,
        );
    }
    Ok((headers, rows))
}


/// Interpret separators only under the explicitly selected format. Grouping
/// requires complete three-digit groups and never accepts mixed conventions.
fn normalize_grouped_amount(text: &str, comma_decimal: bool) -> Result<String, FinanceError> {
    let error = || FinanceError::new("Enter an amount matching the selected decimal and thousands separators.");
    let text = text.trim_matches(js_whitespace);
    let (sign, unsigned) = match text.strip_prefix('-') {
        Some(rest) => ("-", rest),
        None => ("", text),
    };
    let (decimal, group) = if comma_decimal { (',', '.') } else { ('.', ',') };
    let mut parts = unsigned.split(decimal);
    let whole = parts.next().ok_or_else(error)?;
    let fraction = parts.next();
    if parts.next().is_some() || fraction.is_some_and(|f| f.is_empty() || !f.bytes().all(|b| b.is_ascii_digit())) {
        return Err(error());
    }
    let groups: Vec<_> = whole.split(group).collect();
    if groups.iter().any(|g| g.is_empty() || !g.bytes().all(|b| b.is_ascii_digit()))
        || (groups.len() > 1 && (groups[0].len() > 3 || groups.iter().skip(1).any(|g| g.len() != 3))) {
        return Err(error());
    }
    let mut result = format!("{sign}{}", groups.concat());
    if let Some(fraction) = fraction {
        result.push('.');
        result.push_str(fraction);
    }
    Ok(result)
}

#[cfg(test)]
mod decimal_format_interaction_tests {
    use super::*;

    struct Currency;
    impl CurrencyRuntime for Currency {
        fn digits(&self, code: &str) -> Result<u8, FinanceError> {
            match code {
                "USD" => Ok(2),
                "JPY" => Ok(0),
                _ => Err(FinanceError::new("Unsupported test currency.")),
            }
        }
        fn format_minor(&self, _: f64, _: &str) -> Result<String, FinanceError> {
            Err(FinanceError::unavailable_format())
        }
    }

    #[test]
    fn csv_explicit_decimal_format_agrees_between_preview_and_import() {
        let options = json!({"currency":"USD","format":"comma-decimal","positive":"expense"});
        let text = "Date;Description;Amount\n2026-01-01;Market;12,34\n2026-01-02;Refund;-0,05";
        let preview = parse_temporary_finance_csv(&json!(text), Some(&options), &Currency).unwrap();
        let (_, imported) = parse_ordinary_csv(text, Some(&options), &Currency).unwrap();
        assert_eq!(preview["rows"], json!(imported.iter().map(|row| &row.value).collect::<Vec<_>>()));
        assert_eq!(imported[0].value["amountMinor"], 1234);
        assert_eq!(imported[1].value["amountMinor"], -5);

        for amount in ["1.234,56", "1,234.56", "1,2,3", "12,345", "1 234,56"] {
            let text = format!("Date;Description;Amount\n2026-01-01;Market;{amount}");
            let preview = parse_temporary_finance_csv(&json!(text), Some(&options), &Currency).unwrap_err();
            let imported = parse_ordinary_csv(&text, Some(&options), &Currency).err().unwrap();
            assert_eq!(preview.message, imported.message, "{amount}");
            assert!(preview.message.starts_with("Row 2:"), "{amount}");
        }
        let standard = json!({"currency":"USD","format":"standard"});
        let standard_text = "Date,Description,Amount\n2026-01-01,Market,12.34";
        assert_eq!(parse_temporary_finance_csv(&json!(standard_text), Some(&standard), &Currency).unwrap()["rows"][0]["amountMinor"], 1234);
        let yen = json!({"currency":"JPY","format":"comma-decimal"});
        assert!(parse_ordinary_csv(text, Some(&yen), &Currency).is_err());
    }
    #[test]
    fn grouped_formats_require_explicit_choice_and_keep_preview_import_equal() {
        for (format, text, expected) in [
            ("grouped-period", "Date,Description,Amount\n2026-01-01,Market,\"1,234.56\"", 123456),
            ("grouped-comma", "Date;Description;Amount\n2026-01-01;Market;1.234,56", 123456),
            ("grouped-period", "Date,Description,Amount\n2026-01-01,Market,\"1,234\"", 123400),
            ("comma-decimal", "Date;Description;Amount\n2026-01-01;Market;1,23", 123),
        ] {
            let options = json!({"currency":"USD","format":format});
            let preview = parse_temporary_finance_csv(&json!(text), Some(&options), &Currency).unwrap();
            let (_, imported) = parse_ordinary_csv(text, Some(&options), &Currency).unwrap();
            assert_eq!(preview["rows"][0], imported[0].value);
            assert_eq!(imported[0].value["amountMinor"], expected);
        }
        for (format, amount) in [
            ("grouped-period", "12,34.56"), ("grouped-period", "1.234,56"),
            ("grouped-comma", "12.34,56"), ("grouped-comma", "1,234.56"),
            ("grouped-comma", "1..234,56"), ("grouped-comma", "1.234,567"),
            ("comma-decimal", "1.234,56"),
        ] {
            let text = if format == "grouped-period" {
                format!("Date,Description,Amount\n2026-01-01,Market,\"{amount}\"")
            } else {
                format!("Date;Description;Amount\n2026-01-01;Market;{amount}")
            };
            let options = json!({"currency":"USD","format":format});
            assert!(parse_temporary_finance_csv(&json!(text), Some(&options), &Currency).is_err(), "{amount}");
            assert!(parse_ordinary_csv(&text, Some(&options), &Currency).is_err(), "{amount}");
        }
    }

}
