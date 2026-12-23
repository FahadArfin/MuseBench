use serde_json::Value;

pub(super) const MAX_BYTES: usize = 256 * 1024;
const MAX_DEPTH: usize = 32;
const MAX_NODES: usize = 20_000;

// This deliberately implements a small, explicitly identified subset. Unknown
// keywords fail closed so a schema cannot appear to pass with constraints ignored.
pub(super) fn validate(schema: &str, response: &str) -> String {
    let result = (|| -> Result<(), String> {
        if schema.len() > MAX_BYTES || response.len() > MAX_BYTES {
            return Err("Schema and response must each be at most 256 KiB.".into());
        }
        let schema: Value =
            serde_json::from_str(schema).map_err(|_| "Clipboard is not valid JSON schema text.")?;
        let value: Value = serde_json::from_str(response).map_err(|_| {
            "Response is not valid JSON (use a complete JSON value, without a Markdown fence)."
        })?;
        let mut budget = MAX_NODES;
        check_tree(&schema, 0, &mut budget)?;
        budget = MAX_NODES;
        check_tree(&value, 0, &mut budget)?;
        budget = MAX_NODES;
        check_schema(&schema, 0, &mut budget)?;
        budget = MAX_NODES;
        check_value(&schema, &value, "$", 0, &mut budget)
    })();
    match result {
        Ok(()) => "JSON matches the supported schema subset (type, properties, required, items, additionalProperties, enum, const).".into(),
        Err(e) => format!("JSON validation: {e}"),
    }
}

fn tick(depth: usize, budget: &mut usize) -> Result<(), String> {
    if depth > MAX_DEPTH || *budget == 0 {
        return Err("Validation exceeds the depth or complexity limit.".into());
    }
    *budget -= 1;
    Ok(())
}
fn check_tree(v: &Value, depth: usize, budget: &mut usize) -> Result<(), String> {
    tick(depth, budget)?;
    match v {
        Value::Array(a) => {
            for child in a {
                check_tree(child, depth + 1, budget)?;
            }
        }
        Value::Object(o) => {
            for child in o.values() {
                check_tree(child, depth + 1, budget)?;
            }
        }
        _ => {}
    }
    Ok(())
}
fn check_schema(s: &Value, depth: usize, budget: &mut usize) -> Result<(), String> {
    tick(depth, budget)?;
    if s.is_boolean() {
        return Ok(());
    }
    let o = s
        .as_object()
        .ok_or("Schema must be an object or boolean.")?;
    for (key, v) in o {
        match key.as_str() {
            "type" => { if !v.as_str().is_some_and(|t| matches!(t, "null"|"boolean"|"object"|"array"|"number"|"integer"|"string")) { return Err("Unsupported or invalid schema type.".into()); } }
            "properties" => for child in v.as_object().ok_or("Schema properties must be an object.")?.values() { check_schema(child, depth + 1, budget)?; },
            "items" | "additionalProperties" => check_schema(v, depth + 1, budget)?,
            "required" => { let a = v.as_array().ok_or("Schema required must be an array of unique strings.")?; let mut seen = std::collections::HashSet::new(); for item in a { let name = item.as_str().ok_or("Schema required must be an array of unique strings.")?; if !seen.insert(name) { return Err("Schema required contains duplicates.".into()); } } }
            "enum" => { let a = v.as_array().ok_or("Schema enum must be a nonempty array.")?; if a.is_empty() || a.len() > 256 || a.iter().enumerate().any(|(i,x)| a[..i].contains(x)) { return Err("Schema enum must contain at most 256 unique values.".into()); } }
            "const" => {},
            _ => return Err(format!("Unsupported schema keyword: {key}. Supported: type, properties, required, items, additionalProperties, enum, const.")),
        }
    }
    Ok(())
}
fn check_value(
    s: &Value,
    v: &Value,
    path: &str,
    depth: usize,
    budget: &mut usize,
) -> Result<(), String> {
    tick(depth, budget)?;
    if let Some(b) = s.as_bool() {
        return if b {
            Ok(())
        } else {
            Err(format!("{path}: schema rejects this value."))
        };
    }
    let o = s.as_object().ok_or("Invalid schema.")?;
    if let Some(t) = o.get("type").and_then(Value::as_str) {
        let matches = match t {
            "null" => v.is_null(),
            "boolean" => v.is_boolean(),
            "object" => v.is_object(),
            "array" => v.is_array(),
            "number" => v.is_number(),
            "integer" => {
                v.as_i64().is_some()
                    || v.as_u64().is_some()
                    || v.as_f64().is_some_and(|n| n.fract() == 0.0)
            }
            "string" => v.is_string(),
            _ => false,
        };
        if !matches {
            return Err(format!("{path}: expected {t}."));
        }
    }
    if o.get("const").is_some_and(|c| c != v)
        || o.get("enum")
            .and_then(Value::as_array)
            .is_some_and(|a| !a.contains(v))
    {
        return Err(format!("{path}: value is not allowed by const or enum."));
    }
    if let Some(obj) = v.as_object() {
        if let Some(required) = o.get("required").and_then(Value::as_array) {
            for name in required {
                let name = name.as_str().unwrap();
                if !obj.contains_key(name) {
                    let field: String = name.chars().take(80).collect();
                    return Err(format!("{path}: missing required property {field:?}."));
                }
            }
        }
        let properties = o.get("properties").and_then(Value::as_object);
        for (name, value) in obj {
            if let Some(child) = properties
                .and_then(|p| p.get(name))
                .or_else(|| o.get("additionalProperties"))
            {
                let part: String = name.chars().take(80).collect();
                check_value(
                    child,
                    value,
                    &format!("{path}/{}", part.replace('~', "~0").replace('/', "~1")),
                    depth + 1,
                    budget,
                )?;
            }
        }
    }
    if let (Some(array), Some(items)) = (v.as_array(), o.get("items")) {
        for (i, item) in array.iter().enumerate() {
            check_value(items, item, &format!("{path}/{i}"), depth + 1, budget)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn validates_and_rejects() {
        let s = r#"{"type":"object","required":["x"],"properties":{"x":{"type":"array","items":{"type":"integer"}}},"additionalProperties":false}"#;
        assert!(validate(s, r#"{"x":[1,2]}"#).starts_with("JSON matches"));
        assert!(validate(s, r#"{"x":[1,"a"]}"#).contains("$/x/1"));
        assert!(validate(s, "{}").contains("missing required"));
        assert!(validate(s, r#"{"x":[],"y":1}"#).contains("rejects"));
        assert!(validate(r#"{"pattern":"x"}"#, "\"x\"").contains("Unsupported"));
        assert!(validate("{}", "```json\n{}\n```").contains("not valid JSON"));
        assert!(validate("{}", &" ".repeat(MAX_BYTES + 1)).contains("256 KiB"));
        let nested = format!(
            "{}true{}",
            "{\"items\":".repeat(MAX_DEPTH + 1),
            "}".repeat(MAX_DEPTH + 1)
        );
        assert!(validate(&nested, "[]").contains("depth"));
    }
}
