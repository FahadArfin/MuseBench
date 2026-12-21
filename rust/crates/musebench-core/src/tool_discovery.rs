//! Pure discovery gateway policy. No source connection or tool dispatch.
use serde_json::{Value, json};

#[path = "tool_discovery_content.rs"]
mod content;
#[path = "tool_discovery_output.rs"]
mod output;
#[path = "tool_discovery_schema.rs"]
mod schema;

pub use output::{bound_discovery_result, discovery_result_wire_bytes};
pub use schema::{supported_schema, validate_discovery_arguments};

fn revision(value: &Value) -> bool {
    value.as_str().is_some_and(|v| {
        v.len() == 64
            && v.bytes()
                .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
    })
}

fn sources(value: &Value) -> Option<Vec<Value>> {
    let rows = value.get("sources")?.as_array()?;
    if !(1..=4).contains(&rows.len()) {
        return None;
    }
    let mut result: Vec<Value> = Vec::with_capacity(rows.len());
    for row in rows {
        let id = row.get("id")?.as_str()?;
        let name = id.strip_prefix("global:")?;
        if !(1..=100).contains(&name.len())
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
            || !revision(row.get("revision")?)
            || row
                .as_object()?
                .keys()
                .any(|k| !matches!(k.as_str(), "id" | "revision" | "authBindingRevision"))
            || result.iter().any(|r| r["id"] == id)
        {
            return None;
        }
        let mut identity = json!({"id":id,"revision":row["revision"]});
        if let Some(auth) = row.get("authBindingRevision") {
            if !revision(auth) {
                return None;
            }
            identity["authBindingRevision"] = auth.clone();
        }
        result.push(identity);
    }
    Some(result)
}

pub fn discovery_identity(value: &Value) -> Option<Value> {
    if value.as_object()?.len() != 1 {
        return None;
    }
    let rows = sources(value)?;
    Some(json!({"sources":rows}))
}

pub fn discovery_selection(value: &Value) -> Option<Value> {
    if value.as_object()?.len() != 2 || value.get("reviewed")? != &Value::Bool(true) {
        return None;
    }
    let rows = sources(value)?;
    Some(json!({"sources":rows,"reviewed":true}))
}

/// Compare reviewed source identities independently of selection order.
/// This is not an authorization check. Require discovery_selection at admission.
pub fn same_discovery(a: &Value, b: &Value) -> bool {
    let (Some(left), Some(right)) = (sources(a), sources(b)) else {
        return false;
    };
    left.len() == right.len() && left.iter().all(|row| right.contains(row))
}
