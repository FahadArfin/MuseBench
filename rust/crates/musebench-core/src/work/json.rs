//! ECMAScript JSON serialization for the lossless serde_json representation subset.
use super::{
    limits::{MAX_DEPTH, MAX_DOCUMENT_BYTES, MAX_VALUES},
    WorkError,
};
use serde_json::{Map, Value};

pub fn utf16_len(value: &str) -> usize {
    value.encode_utf16().count()
}

fn array_index(key: &str) -> Option<u32> {
    let number = key.parse::<u32>().ok()?;
    (number != u32::MAX && number.to_string() == key).then_some(number)
}
/// ECMAScript enumerable property order: index keys sorted, other keys insertion-ordered.
pub fn js_object_keys(map: &Map<String, Value>) -> Vec<&str> {
    let mut indices = Vec::new();
    let mut other = Vec::new();
    for key in map.keys() {
        if let Some(index) = array_index(key) {
            indices.push((index, key.as_str()));
        } else {
            other.push(key.as_str());
        }
    }
    indices.sort_unstable_by_key(|(index, _)| *index);
    indices
        .into_iter()
        .map(|(_, key)| key)
        .chain(other)
        .collect()
}

fn quoted(text: &str, emit: &mut impl FnMut(&str)) {
    emit("\"");
    let mut start = 0;
    for (offset, ch) in text.char_indices() {
        let escape = match ch {
            '"' => Some("\\\""),
            '\\' => Some("\\\\"),
            '\u{8}' => Some("\\b"),
            '\u{c}' => Some("\\f"),
            '\n' => Some("\\n"),
            '\r' => Some("\\r"),
            '\t' => Some("\\t"),
            _ => None,
        };
        if let Some(escape) = escape {
            emit(&text[start..offset]);
            emit(escape);
            start = offset + ch.len_utf8();
        } else if ch <= '\u{1f}' {
            emit(&text[start..offset]);
            let escaped = format!("\\u{:04x}", ch as u32);
            emit(&escaped);
            start = offset + ch.len_utf8();
        }
    }
    emit(&text[start..]);
    emit("\"");
}

// An explicit stack avoids host stack exhaustion for caller-constructed Values.
enum Part<'a> {
    Value(&'a Value),
    Text(&'static str),
    Key(&'a str),
}
fn write_json(value: &Value, emit: &mut impl FnMut(&str)) -> Result<(), WorkError> {
    let mut stack = vec![Part::Value(value)];
    let mut number_buffer = ryu_js::Buffer::new();
    while let Some(part) = stack.pop() {
        match part {
            Part::Text(text) => emit(text),
            Part::Key(key) => quoted(key, emit),
            Part::Value(value) => match value {
                Value::Null => emit("null"),
                Value::Bool(true) => emit("true"),
                Value::Bool(false) => emit("false"),
                Value::String(text) => quoted(text, emit),
                Value::Number(number) => {
                    // JavaScript JSON numbers are IEEE-754 even when serde stores an integer.
                    let number = number.as_f64().filter(|n| n.is_finite()).ok_or_else(|| {
                        WorkError::plain("WorkRepresentationError", "Unsupported JSON number.")
                    })?;
                    emit(number_buffer.format_finite(number));
                }
                Value::Array(values) => {
                    emit("[");
                    stack.push(Part::Text("]"));
                    for (index, value) in values.iter().enumerate().rev() {
                        stack.push(Part::Value(value));
                        if index > 0 {
                            stack.push(Part::Text(","));
                        }
                    }
                }
                Value::Object(map) => {
                    emit("{");
                    stack.push(Part::Text("}"));
                    for (index, key) in js_object_keys(map).into_iter().enumerate().rev() {
                        stack.push(Part::Value(&map[key]));
                        stack.push(Part::Text(":"));
                        stack.push(Part::Key(key));
                        if index > 0 {
                            stack.push(Part::Text(","));
                        }
                    }
                }
            },
        }
    }
    Ok(())
}
pub fn js_stringify(value: &Value) -> Result<String, WorkError> {
    let mut output = String::new();
    write_json(value, &mut |part| output.push_str(part))?;
    Ok(output)
}
pub fn js_json_utf8_len(value: &Value) -> Result<usize, WorkError> {
    let mut len = 0;
    write_json(value, &mut |part| len += part.len())?;
    Ok(len)
}
pub fn js_json_utf16_len(value: &Value) -> Result<usize, WorkError> {
    let mut len = 0;
    write_json(value, &mut |part| len += utf16_len(part))?;
    Ok(len)
}

fn add_text(text: &str, path: &str, bytes: &mut usize) -> Result<(), WorkError> {
    *bytes += text.len();
    if utf16_len(text) > MAX_DOCUMENT_BYTES || *bytes > MAX_DOCUMENT_BYTES {
        return Err(WorkError::document(
            path,
            "document byte limit exceeded",
            None,
        ));
    }
    Ok(())
}
fn walk(
    value: &Value,
    depth: usize,
    path: &str,
    count: &mut usize,
    bytes: &mut usize,
    source_non_json_path: Option<&str>,
) -> Result<(), WorkError> {
    *count += 1;
    if *count > MAX_VALUES || depth > MAX_DEPTH {
        return Err(WorkError::document(
            path,
            "document structural limit exceeded",
            None,
        ));
    }
    if source_non_json_path == Some(path) {
        return Err(WorkError::document(
            path,
            "expected serializable JSON",
            None,
        ));
    }
    match value {
        Value::String(text) => add_text(text, path, bytes)?,
        Value::Array(values) => {
            for (index, child) in values.iter().enumerate() {
                let key = index.to_string();
                add_text(&key, path, bytes)?;
                walk(
                    child,
                    depth + 1,
                    &format!("{path}.{key}"),
                    count,
                    bytes,
                    source_non_json_path,
                )?;
            }
        }
        Value::Object(map) => {
            for key in js_object_keys(map) {
                if ["__proto__", "constructor", "prototype"].contains(&key) {
                    return Err(WorkError::document(path, "unsafe field", None));
                }
                add_text(key, path, bytes)?;
                walk(
                    &map[key],
                    depth + 1,
                    &format!("{path}.{key}"),
                    count,
                    bytes,
                    source_non_json_path,
                )?;
            }
        }
        _ => {}
    }
    Ok(())
}
pub fn check_json_budget(value: &Value) -> Result<(), WorkError> {
    walk(value, 0, "document", &mut 0, &mut 0, None)?;
    if js_json_utf8_len(value)? > MAX_DOCUMENT_BYTES {
        return Err(WorkError::document(
            "document",
            "document byte limit exceeded",
            None,
        ));
    }
    Ok(())
}

/// Source factories can produce an undefined/function leaf internally, despite
/// JSON-only public arguments. Traverse the exact prefix using a null placeholder
/// and reject at that known leaf, before final serialization or schema admission.
/// This is private to the factory; no caller-supplied wire marker is accepted.
pub(crate) fn check_source_non_json_budget(value: &Value, path: &str) -> Result<(), WorkError> {
    walk(value, 0, "document", &mut 0, &mut 0, Some(path))
}

/// JS Math.round ties toward +infinity, including negative zero near zero.
pub fn js_round(value: f64) -> f64 {
    if !value.is_finite() || value == 0.0 {
        return value;
    }
    let floor = value.floor();
    let rounded = if value - floor < 0.5 {
        floor
    } else {
        floor + 1.0
    };
    if rounded == 0.0 && value < 0.0 {
        -0.0
    } else {
        rounded
    }
}
