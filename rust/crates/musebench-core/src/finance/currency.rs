use super::{CurrencyRuntime, FinanceError};
use serde_json::Value;
use std::collections::BTreeMap;

pub(crate) fn invalid_currency() -> FinanceError {
    FinanceError::new("Use a three-letter currency such as USD.")
}

fn valid_code(currency: &str) -> bool {
    currency.len() == 3 && currency.bytes().all(|byte| byte.is_ascii_uppercase())
}

pub fn currency_digits(currency: &str, runtime: &dyn CurrencyRuntime) -> Result<u8, FinanceError> {
    if !valid_code(currency) {
        return Err(invalid_currency());
    }
    runtime.digits(currency)
}

/// Test-only metadata adapter. It cannot synthesize locale-sensitive strings.
pub struct MetadataCurrencyRuntime {
    currencies: BTreeMap<String, Result<u8, FinanceError>>,
}

impl MetadataCurrencyRuntime {
    pub fn from_value(metadata: &Value) -> Result<Self, FinanceError> {
        validate_fingerprint(metadata)?;
        let unsupported = || {
            FinanceError::unsupported_runtime(
                "Currency metadata must cover all 17,576 uppercase ASCII codes.",
            )
        };
        let entries = metadata["currencies"].as_object().ok_or_else(unsupported)?;
        if metadata["coverage"].as_u64() != Some(17_576) || entries.len() != 17_576 {
            return Err(unsupported());
        }
        let mut currencies = BTreeMap::new();
        for (code, envelope) in entries {
            if !valid_code(code) {
                return Err(unsupported());
            }
            let result =
                match envelope["ok"].as_bool() {
                    Some(true) => {
                        let digits = envelope["value"].as_f64().ok_or_else(unsupported)?;
                        if digits.fract() != 0.0 || !(0.0..=20.0).contains(&digits) {
                            return Err(unsupported());
                        }
                        Ok(digits as u8)
                    }
                    Some(false) => Err(serde_json::from_value(envelope["error"].clone())
                        .map_err(|_| unsupported())?),
                    None => return Err(unsupported()),
                };
            currencies.insert(code.clone(), result);
        }
        Ok(Self { currencies })
    }
}

/// An explicitly validated Intl snapshot, not a promise for arbitrary Node/ICU versions.
pub fn validate_fingerprint(document: &Value) -> Result<(), FinanceError> {
    if document["schemaVersion"].as_u64() != Some(1)
        || document["sourceSha256"].as_str()
            != Some("2989ee2691dcb343dbbf33affda9924fcc872a1e8fea8a5c9e55810aeb7e9084")
        || document["runtime"]["node"].as_str() != Some("v22.14.0")
        || document["runtime"]["icu"].as_str() != Some("76.1")
    {
        return Err(FinanceError::unsupported_runtime(
            "Unsupported Finance source or Node/ICU metadata fingerprint.",
        ));
    }
    Ok(())
}

impl CurrencyRuntime for MetadataCurrencyRuntime {
    fn digits(&self, currency: &str) -> Result<u8, FinanceError> {
        self.currencies.get(currency).cloned().unwrap_or_else(|| {
            Err(FinanceError::unsupported_runtime(
                "Currency metadata is unavailable for this runtime.",
            ))
        })
    }

    fn format_minor(&self, _value: f64, _currency: &str) -> Result<String, FinanceError> {
        Err(FinanceError::unavailable_format())
    }
}
