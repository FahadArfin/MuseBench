use super::{document, WorkContext, WorkError};
use serde_json::Value;

/// A controller-owned capability for explicitly retained source exports; never implicit fallback.
pub trait WorkCompatibility {
    fn call(&mut self, module: &str, export: &str, args: &[Value]) -> Result<Value, WorkError>;

    /// Adapters with a deterministic JS UUID source may account for IDs consumed by
    /// retained converters. The default preserves the existing fixture adapter API.
    fn call_with_context(
        &mut self,
        module: &str,
        export: &str,
        args: &[Value],
        _context: &mut WorkContext,
    ) -> Result<Value, WorkError> {
        self.call(module, export, args)
    }
}

/// All JSON-representable Work exports are implemented natively.
pub fn is_retained_export(_module: &str, _export: &str) -> bool {
    false
}

pub fn call_retained(
    module: &str,
    export: &str,
    _args: &[Value],
    _context: &mut WorkContext,
    _compatibility: &mut dyn WorkCompatibility,
) -> Result<Value, WorkError> {
    Err(WorkError::unsupported(module, export))
}

/// Opening v1 is a read-only source validation. The document store alone owns
/// revisions and immutable snapshot bytes; this function returns a new value.
pub fn read_work_document_value(
    value: &Value,
    _compatibility: &mut dyn WorkCompatibility,
) -> Result<Value, WorkError> {
    if value.get("version").and_then(Value::as_f64) == Some(1.0) {
        super::legacy_artifact::validate_artifact(value)
    } else {
        document::validate_work_document(value)
    }
}
pub struct NoCompatibility;
impl WorkCompatibility for NoCompatibility {
    fn call(&mut self, _module: &str, _export: &str, _args: &[Value]) -> Result<Value, WorkError> {
        Err(WorkError {
            name: "WorkCompatibilityUnavailable".into(),
            message: "A retained JavaScript adapter was not supplied.".into(),
            code: Some("COMPATIBILITY_UNAVAILABLE".into()),
            path: None,
        })
    }
}
