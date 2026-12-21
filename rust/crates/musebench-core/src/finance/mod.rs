//! Portable Finance contracts. No storage, provider, process or filesystem access.
pub mod csv;
pub mod currency;
pub mod date;
pub mod error;
pub mod money;
pub mod ordinary_amount;
pub mod ordinary_spending;
pub mod ordinary_example;
pub mod ordinary_forecast;
pub mod ordinary_question;
pub mod ordinary_insights;
pub mod question;
pub mod sample;
pub mod summary;

pub use error::FinanceError;
use serde_json::{json, Value};

pub trait CurrencyRuntime {
    fn digits(&self, currency: &str) -> Result<u8, FinanceError>;
    fn format_minor(&self, value: f64, currency: &str) -> Result<String, FinanceError>;
}

pub struct FinanceContext<'a> {
    pub today: &'a str,
    pub currency: &'a dyn CurrencyRuntime,
}

pub fn call(
    export: &str,
    args: &[Value],
    context: &FinanceContext<'_>,
) -> Result<Value, FinanceError> {
    match export {
        "formatMoney" => {
            let currency = match args.get(1) {
                None => "USD",
                Some(value) => value.as_str().ok_or_else(currency::invalid_currency)?,
            };
            let value = args
                .first()
                .and_then(Value::as_f64)
                .ok_or_else(|| FinanceError {
                    name: "UnsupportedFinanceFormat".into(),
                    message: "Non-numeric formatter coercions require retained JavaScript.".into(),
                    code: Some("UNSUPPORTED_FINANCE_FORMAT".into()),
                })?;
            question::format_money(value, currency, context.currency).map(Value::String)
        }
        "financeQuestion" => {
            let question = args
                .first()
                .and_then(Value::as_str)
                .ok_or_else(question::boundary)?;
            question::finance_question(
                question,
                args.get(1).unwrap_or(&Value::Null),
                context.currency,
            )
            .map(Value::String)
        }
        "financeSummary" => {
            summary::finance_summary(args.first().unwrap_or(&Value::Null), args.get(1), context)
        }
        "financeSample" => {
            let today = match args.first() {
                None => context.today,
                Some(v) => v.as_str().ok_or_else(date::invalid_date)?,
            };
            sample::finance_sample(today)
        }
        "parseFinanceCsv" => csv::parse_finance_csv(
            args.first().unwrap_or(&Value::Null),
            args.get(1),
            context.currency,
        ),
        "moneyMinor" => {
            let currency = match args.get(1) {
                None => "USD",
                Some(value) => value.as_str().ok_or_else(currency::invalid_currency)?,
            };
            // Missing is not JSON null: String(undefined) is "undefined" in JS.
            let missing = Value::String("undefined".into());
            money::money_minor(args.first().unwrap_or(&missing), currency, context.currency)
                .map(|value| json!(value))
        }
        "financeDate" => {
            date::finance_date(args.first().unwrap_or(&Value::Null)).map(Value::String)
        }
        "currencyDigits" => {
            let currency = args
                .first()
                .and_then(Value::as_str)
                .ok_or_else(currency::invalid_currency)?;
            currency::currency_digits(currency, context.currency).map(|digits| json!(digits))
        }
        _ => Err(FinanceError::unsupported_export(export)),
    }
}

pub fn envelope(result: Result<Value, FinanceError>) -> Value {
    match result {
        Ok(value) => json!({"ok": true, "value": value}),
        Err(error) => json!({"ok": false, "error": error}),
    }
}
