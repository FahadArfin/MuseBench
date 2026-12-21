use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkError {
    pub name: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

/// Return None when JS slice would leave a lone surrogate: never silently repair it.
pub fn utf16_prefix(text: &str, limit: usize) -> Option<String> {
    let mut units = 0;
    for (offset, ch) in text.char_indices() {
        if units == limit {
            return Some(text[..offset].into());
        }
        units += ch.len_utf16();
        if units > limit {
            return None;
        }
    }
    Some(text.into())
}

impl WorkError {
    pub fn document(path: &str, message: &str, code: Option<&str>) -> Self {
        let (Some(path), Some(message)) = (utf16_prefix(path, 512), utf16_prefix(message, 1000))
        else {
            return Self::utf16_boundary();
        };
        Self {
            name: "WorkDocumentValidationError".into(),
            message: format!("{path}: {message}"),
            code: Some(code.unwrap_or("INVALID_DOCUMENT").into()),
            path: Some(path),
        }
    }
    pub fn plain(name: &str, message: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            message: message.into(),
            code: None,
            path: None,
        }
    }
    pub fn utf16_boundary() -> Self {
        Self {
            name: "WorkRepresentationError".into(),
            message: "Output requires a lone UTF-16 surrogate; retain the JavaScript route.".into(),
            code: Some("UNSUPPORTED_UTF16".into()),
            path: None,
        }
    }
    pub fn unsupported(module: &str, export: &str) -> Self {
        Self {
            name: "UnsupportedExport".into(),
            message: format!("Unsupported Work export: {module}.{export}"),
            code: Some("UNSUPPORTED_EXPORT".into()),
            path: None,
        }
    }
}
impl fmt::Display for WorkError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.name, self.message)
    }
}
impl std::error::Error for WorkError {}
