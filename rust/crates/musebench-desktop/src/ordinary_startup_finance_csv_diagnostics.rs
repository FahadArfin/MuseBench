//! Read-only, bounded descriptions of the same parser's validation failures.
use musebench_core::finance::{
    csv::parse_ordinary_csv, ordinary_amount::OrdinaryCurrency, CurrencyRuntime, FinanceError,
};
use serde_json::Value;

struct Currency<'a> {
    code: &'a str,
    digits: u8,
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

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Diagnostic {
    row: Option<usize>,
    message: &'static str,
}
impl Diagnostic {
    pub(super) fn display(&self) -> String {
        match self.row {
            Some(row) => format!("Row {row}: {}", self.message),
            None => self.message.to_owned(),
        }
    }
    pub(super) fn preview_feedback(&self) -> String {
        let location = if self.row.is_some() {
            " Row numbers count nonblank CSV records, starting with the header as row 1. Quoted fields can span multiple lines."
        } else {
            ""
        };
        format!("{}{location} Correct the CSV or mapping and preview again. No transactions were imported.", self.display())
    }
}

fn classify(message: &str, options: &Value) -> Option<Diagnostic> {
    let (row, message) = if let Some(rest) = message.strip_prefix("Row ") {
        let (number, message) = rest.split_once(": ")?;
        let row = number.parse::<usize>().ok()?;
        if !(2..=10001).contains(&row) || row.to_string() != number {
            return None;
        }
        (Some(row), message)
    } else {
        (None, message)
    };
    let safe = match message {
        "CSV must be UTF-8 text up to 2 MiB." => "CSV must be UTF-8 text up to 2 MiB.",
        "CSV has an unfinished quoted field." => "CSV has an unfinished quoted field.",
        "CSV has a misplaced quote." => "CSV has a misplaced quote.",
        "CSV has characters after a closing quote." => "CSV has characters after a closing quote.",
        "Import at most 10,000 transaction rows." => "Import at most 10,000 transaction rows.",
        "CSV field is too long." => "CSV field is too long.",
        "CSV needs a header and at least one transaction." => {
            "CSV needs a header and at least one transaction."
        }
        "CSV headers must be unique." => "CSV headers must be unique.",
        "Column count does not match the header." => "Column count does not match the header.",
        "Dates must be valid YYYY-MM-DD dates." => "Dates must be valid YYYY-MM-DD dates.",
        "Description is empty." => "Description is empty.",
        "Enter a plain decimal amount without thousands separators." => {
            "Enter a plain decimal amount without thousands separators."
        }
        "Enter a plain comma decimal amount without thousands separators." =>
            "Use a decimal comma without thousands separators, or change the CSV format.",
        "Amount has too many decimal places for its currency." => {
            "Amount has too many decimal places for its currency."
        }
        "Amount is outside the supported range." => "Amount is outside the supported range.",
        "Type must be income, expense, refund or transfer." => {
            "Type must be income, expense, refund or transfer."
        }
        "Amount sign conflicts with Type." => "Amount sign conflicts with Type.",
        "Use a three-letter currency such as USD." => "Use a three-letter currency such as USD.",
        "Choose the amount sign convention." => "Choose the amount sign convention.",
        _ if row.is_none()
            && message.starts_with("CSV is missing the ")
            && message.ends_with(" column. Choose matching column names.") =>
        {
            // Compare the parser's dynamic message internally to the submitted
            // mapping, but display only the fixed field name, never the header.
            [
                ("date", "The required Date mapping was not found. Open CSV column mapping and choose the matching header."),
                ("description", "The required Description mapping was not found. Open CSV column mapping and choose the matching header."),
                ("amount", "The required Amount mapping was not found. Open CSV column mapping and choose the matching header."),
            ].into_iter().find_map(|(key, safe)| {
                let name = options["columns"][key].as_str()?;
                (message == format!("CSV is missing the {name} column. Choose matching column names.")).then_some(safe)
            }).unwrap_or("CSV is missing a required column. Open CSV column mapping and choose matching headers.")
        }
        _ => return None,
    };
    Some(Diagnostic { row, message: safe })
}

pub(super) fn diagnose(text: &str, options: &Value) -> Option<Diagnostic> {
    let code = options["currency"].as_str()?;
    let currency = OrdinaryCurrency::for_code(code)?;
    let error = parse_ordinary_csv(
        text,
        Some(options),
        &Currency {
            code,
            digits: currency.digits,
        },
    )
    .err()?;
    classify(&error.message, options)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[::core::prelude::v1::test]
    fn diagnostics_identify_rows_without_leaking_cells_or_mapping_names() {
        let opts = json!({"currency":"USD","positive":"expense","columns":{"date":"Date","description":"Description","amount":"Amount"}});
        let d = diagnose(
            "Date,Description,Amount\n2026-02-30,private merchant,2.00",
            &opts,
        )
        .unwrap();
        assert_eq!(d.display(), "Row 2: Dates must be valid YYYY-MM-DD dates.");
        assert!(d.preview_feedback().contains("nonblank CSV records"));
        assert!(d.preview_feedback().contains("No transactions were imported"));
        assert!(!d.preview_feedback().contains("private merchant"));
        assert_eq!(
            diagnose(
                "Date,Description,Amount\n2026-01-01,private merchant,not-a-number",
                &opts
            )
            .unwrap()
            .display(),
            "Row 2: Enter a plain decimal amount without thousands separators."
        );
        assert_eq!(
            diagnose("Date,Date,Amount\n2026-01-01,secret,2.00", &opts)
                .unwrap()
                .display(),
            "CSV headers must be unique."
        );
        let mut opts = opts;
        opts["columns"]["date"] = json!("private header");
        assert_eq!(
            diagnose(
                "Date,Description,Amount\n2026-01-01,private merchant,2.00",
                &opts
            )
            .unwrap()
            .display(),
            "The required Date mapping was not found. Open CSV column mapping and choose the matching header."
        );
        opts["columns"]["date"] = json!("Date");
        opts["columns"]["amount"] = json!("private amount header");
        let d = diagnose("Date,Description,Amount\n2026-01-01,private merchant,2.00", &opts).unwrap();
        assert!(d.preview_feedback().contains("required Amount mapping"));
        assert!(!d.preview_feedback().contains("private amount header"));
        assert!(classify("Row 2: private merchant", &opts).is_none());
        assert!(classify("Row 999999999: Description is empty.", &opts).is_none());
    }
}
