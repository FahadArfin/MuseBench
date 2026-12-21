//! Only the bounded, visible element metadata approved by the browser owner
//! can cross this boundary. Selectors are returned as untrusted text only.
use super::{Input, Value, exact, unsafe_character, valid_page};
use std::collections::HashSet;

fn tag(value: &str) -> bool {
    let mut bytes = value.bytes();
    bytes.next().is_some_and(|b| b.is_ascii_lowercase())
        && bytes.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

// The preview selector grammar permits a path from html through at most
// fifteen tags, each optionally qualified by a positive nth-of-type index.
fn selector(value: &str) -> bool {
    if value.len() > 1024 { return false; }
    let mut parts = value.split(" > ");
    if parts.next() != Some("html") { return false; }
    let mut depth = 0;
    for part in parts {
        depth += 1;
        if depth > 15 { return false; }
        let name = if let Some((name, index)) = part.split_once(":nth-of-type(") {
            let Some(index) = index.strip_suffix(')') else { return false };
            if index.is_empty() || index.len() > 6 || index.starts_with('0')
                || !index.bytes().all(|b| b.is_ascii_digit())
            {
                return false;
            }
            name
        } else {
            part
        };
        if !tag(name) { return false; }
    }
    depth != 0
}

fn rect(value: &Value) -> Option<()> {
    if !exact(value, &["x", "y", "width", "height"]) { return None; }
    let number = |field: &str| value[field].as_f64().filter(|n| (0.0..=1.0).contains(n));
    let (x, y) = (number("x")?, number("y")?);
    let (width, height) = (number("width")?, number("height")?);
    (width > 0.0 && height > 0.0 && x + width <= 1.001 && y + height <= 1.001).then_some(())
}

fn clean(value: &mut Value, limit: usize) -> Option<()> {
    let raw = value.as_str()?;
    if raw.encode_utf16().count() > limit { return None; }
    let mut out = String::with_capacity(raw.len());
    let mut space = false;
    for c in raw.chars() {
        if c.is_whitespace() || c == '\u{feff}' || unsafe_character(c) {
            space = !out.is_empty();
        } else {
            if space { out.push(' '); }
            space = false;
            out.push(c);
        }
    }
    *value = Value::String(out);
    Some(())
}

fn target(value: &mut Value) -> Option<()> {
    if !exact(value, &["selector", "tag", "title", "text", "rect"])
        || !selector(value["selector"].as_str()?)
        || !value["tag"].as_str().is_some_and(|name| name.len() <= 32 && tag(name))
    {
        return None;
    }
    rect(&value["rect"])?;
    clean(value.get_mut("title")?, 160)?;
    clean(value.get_mut("text")?, 600)
}

pub(super) fn normalize(name: &str, value: &mut Value) -> Option<()> {
    if !Input::OpaqueId.accepts(&value["documentId"]) || !valid_page(&value["page"]) {
        return None;
    }
    match name {
        "browser_inspect" if exact(value, &["documentId", "page", "ref", "target"])
            && Input::OpaqueId.accepts(&value["ref"]) => target(value.get_mut("target")?),
        "browser_dom" if exact(value, &["documentId", "page", "elements"]) => {
            let elements = value.get_mut("elements")?.as_array_mut()?;
            if elements.len() > 40 { return None; }
            let mut seen = HashSet::new();
            for element in elements {
                if !exact(element, &["ref", "target"]) || !Input::OpaqueId.accepts(&element["ref"])
                    || !seen.insert(element["ref"].as_str()?.to_owned())
                {
                    return None;
                }
                target(element.get_mut("target")?)?;
            }
            Some(())
        }
        _ => None,
    }
}
