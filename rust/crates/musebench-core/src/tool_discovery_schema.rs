//! Bounded, non-coercing JSON Schema subset for tool input and output.
use crate::work::json::js_json_utf8_len;
use serde_json::Value;
use std::collections::BTreeSet;

fn forbidden(key: &str) -> bool {
    matches!(key, "__proto__" | "constructor" | "prototype")
}

fn type_name(value: &Value) -> bool {
    matches!(
        value.as_str(),
        Some("object" | "array" | "string" | "number" | "integer" | "boolean" | "null")
    )
}

fn consume_tree(value: &Value, depth: usize, limit: usize, left: &mut usize) -> bool {
    if depth > limit || *left == 0 {
        return false;
    }
    *left -= 1;
    match value {
        Value::Object(m) => m.values().all(|v| consume_tree(v, depth + 1, limit, left)),
        Value::Array(a) => a.iter().all(|v| consume_tree(v, depth + 1, limit, left)),
        _ => true,
    }
}

fn walk(schema: &Value, left: &mut usize) -> bool {
    let Some(fields) = schema.as_object() else {
        return false;
    };
    if *left == 0 {
        return false;
    }
    *left -= 1;
    fields.iter().all(|(key, v)| match key.as_str() {
        "$schema" => matches!(
            v.as_str(),
            Some(
                "https://json-schema.org/draft/2020-12/schema"
                    | "http://json-schema.org/draft-07/schema#"
            )
        ),
        "type" => {
            type_name(v)
                || v.as_array()
                    .is_some_and(|a| (1..=7).contains(&a.len()) && a.iter().all(type_name))
        }
        "title" | "description" => v.is_string(),
        "minItems" | "maxItems" | "minLength" | "maxLength" => v
            .as_f64()
            .is_some_and(|n| n.fract() == 0. && (0.0..=9_007_199_254_740_991.0).contains(&n)),
        "minimum" | "maximum" | "exclusiveMinimum" | "exclusiveMaximum" => {
            v.as_f64().is_some_and(f64::is_finite)
        }
        "enum" => v.as_array().is_some_and(|a| (1..=200).contains(&a.len())),
        "properties" => v
            .as_object()
            .is_some_and(|m| m.iter().all(|(k, item)| !forbidden(k) && walk(item, left))),
        "required" => v.as_array().is_some_and(|a| {
            let mut names = BTreeSet::new();
            a.iter()
                .all(|item| item.as_str().is_some_and(|s| names.insert(s)))
        }),
        "additionalProperties" => v.is_boolean() || walk(v, left),
        "items" => walk(v, left),
        "allOf" | "anyOf" | "oneOf" => v
            .as_array()
            .is_some_and(|a| (1..=16).contains(&a.len()) && a.iter().all(|item| walk(item, left))),
        "const" => true,
        _ => false,
    })
}

pub fn supported_schema(schema: &Value) -> bool {
    consume_tree(schema, 0, 16, &mut 4096)
        && js_json_utf8_len(schema).is_ok_and(|n| n <= 32_768)
        && walk(schema, &mut 2048)
}

fn same_value(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Object(left), Value::Object(right)) => {
            left.len() == right.len()
                && left
                    .iter()
                    .all(|(k, v)| right.get(k).is_some_and(|other| same_value(v, other)))
        }
        (Value::Array(left), Value::Array(right)) => {
            left.len() == right.len() && left.iter().zip(right).all(|(v, w)| same_value(v, w))
        }
        (Value::Number(left), Value::Number(right)) => left.as_f64() == right.as_f64(),
        _ => a == b,
    }
}

fn equal(a: &Value, b: &Value, left: &mut usize) -> Option<bool> {
    // Stable comparisons consume both subtrees even when their roots differ.
    if !consume_tree(a, 0, 32, left) || !consume_tree(b, 0, 128, left) {
        return None;
    }
    Some(same_value(a, b))
}

fn has_type(expected: &Value, v: &Value) -> bool {
    match expected.as_str() {
        Some("number") => v.is_number(),
        Some("integer") => v.as_f64().is_some_and(|n| n.fract() == 0.),
        Some("object") => v.is_object(),
        Some("array") => v.is_array(),
        Some("string") => v.is_string(),
        Some("null") => v.is_null(),
        Some("boolean") => v.is_boolean(),
        _ => false,
    }
}

fn within(s: &Value, min: &str, max: &str, n: f64) -> bool {
    s[min].as_f64().is_none_or(|limit| n >= limit) && s[max].as_f64().is_none_or(|limit| n <= limit)
}

// None denotes exhaustion. It must propagate through alternatives rather than
// being counted as a non-match in oneOf or allowing a later anyOf to pass.
fn check(s: &Value, v: &Value, depth: usize, left: &mut usize) -> Option<bool> {
    if *left == 0 || depth > 32 {
        return None;
    }
    *left -= 1;
    if let Some(t) = s.get("type") {
        if !has_type(t, v)
            && !t
                .as_array()
                .is_some_and(|a| a.iter().any(|t| has_type(t, v)))
        {
            return Some(false);
        }
    }
    if let Some(options) = s["enum"].as_array() {
        let mut matched = false;
        for entry in options {
            if equal(entry, v, left)? {
                matched = true;
                break;
            }
        }
        if !matched {
            return Some(false);
        }
    }
    if let Some(literal) = s.get("const") {
        if !equal(literal, v, left)? {
            return Some(false);
        }
    }
    for kind in ["allOf", "anyOf", "oneOf"] {
        if let Some(branches) = s[kind].as_array() {
            let mut matches = 0;
            for branch in branches {
                if check(branch, v, depth + 1, left)? {
                    matches += 1;
                    if kind == "anyOf" {
                        break;
                    }
                } else if kind == "allOf" {
                    return Some(false);
                }
            }
            if matches == 0 || kind == "oneOf" && matches != 1 {
                return Some(false);
            }
        }
    }
    if let Some(fields) = v.as_object() {
        if let Some(required) = s["required"].as_array() {
            for name in required {
                if !fields.contains_key(name.as_str()?) {
                    return Some(false);
                }
            }
        }
        for (key, value) in fields {
            if forbidden(key) {
                return Some(false);
            }
            if let Some(child) = s["properties"].get(key.as_str()) {
                if !check(child, value, depth + 1, left)? {
                    return Some(false);
                }
            } else if s["additionalProperties"] == false {
                return Some(false);
            } else if s["additionalProperties"].is_object()
                && !check(&s["additionalProperties"], value, depth + 1, left)?
            {
                return Some(false);
            }
        }
    }
    if let Some(rows) = v.as_array() {
        if !within(s, "minItems", "maxItems", rows.len() as f64) {
            return Some(false);
        }
        if let Some(child) = s.get("items") {
            for row in rows {
                if !check(child, row, depth + 1, left)? {
                    return Some(false);
                }
            }
        }
    }
    if let Some(text) = v.as_str() {
        if !within(s, "minLength", "maxLength", text.chars().count() as f64) {
            return Some(false);
        }
    }
    if let Some(n) = v.as_f64() {
        if !n.is_finite()
            || !within(s, "minimum", "maximum", n)
            || s["exclusiveMinimum"]
                .as_f64()
                .is_some_and(|limit| n <= limit)
            || s["exclusiveMaximum"]
                .as_f64()
                .is_some_and(|limit| n >= limit)
        {
            return Some(false);
        }
    }
    Some(true)
}

pub fn validate_discovery_arguments(schema: &Value, value: &Value) -> bool {
    supported_schema(schema) && check(schema, value, 0, &mut 100_000) == Some(true)
}
