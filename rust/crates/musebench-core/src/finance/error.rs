use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FinanceError {
    pub name: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub code: Option<String>,
}

impl FinanceError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            name: "Error".into(),
            message: message.into(),
            code: None,
        }
    }

    pub fn unsupported_export(export: &str) -> Self {
        Self {
            name: "UnsupportedExport".into(),
            message: format!("Unsupported Finance export: {export}"),
            code: Some("UNSUPPORTED_EXPORT".into()),
        }
    }

    pub fn unsupported_runtime(message: impl Into<String>) -> Self {
        Self {
            name: "UnsupportedCurrencyRuntime".into(),
            message: message.into(),
            code: Some("UNSUPPORTED_CURRENCY_RUNTIME".into()),
        }
    }

    pub fn unavailable_format() -> Self {
        Self {
            name: "UnsupportedCapability".into(),
            message: "Currency formatting requires a supplied Intl compatibility lookup.".into(),
            code: Some("CURRENCY_FORMAT_UNAVAILABLE".into()),
        }
    }
}

impl std::fmt::Display for FinanceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.name, self.message)
    }
}

impl std::error::Error for FinanceError {}
