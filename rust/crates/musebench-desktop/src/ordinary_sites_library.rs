use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashSet;

fn uuid(value: &Value) -> bool {
    value.as_str().is_some_and(|id| {
        id.len() == 36
            && id.bytes().enumerate().all(|(i, ch)| {
                if matches!(i, 8 | 13 | 18 | 23) {
                    ch == b'-'
                } else {
                    ch.is_ascii_digit() || (b'a'..=b'f').contains(&ch)
                }
            })
    })
}

fn valid_hash(value: &Value) -> bool {
    value.as_str().is_some_and(|v| {
        v.len() == 64
            && v.bytes()
                .all(|ch| ch.is_ascii_digit() || (b'a'..=b'f').contains(&ch))
    })
}

fn label(value: &Value, limit: usize, optional: bool) -> bool {
    value.as_str().is_some_and(|s| {
        s.encode_utf16().count() <= limit
            && !s.contains('\0')
            && (optional || s.chars().any(|c| {
                !matches!(c, '\t'..='\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'..='\u{200a}' |
            '\u{2028}' | '\u{2029}' | '\u{202f}' | '\u{205f}' | '\u{3000}' | '\u{feff}')
            }))
    })
}

pub(super) fn valid_slug(s: &str) -> bool {
    (3..=63).contains(&s.len()) && !s.starts_with('-') && !s.ends_with('-')
        && s.bytes().all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == b'-')
}

pub(super) fn unpublished_slug(record: &Value) -> Option<&str> {
    let item = &record["item"];
    let slug = item["slug"].as_str()?;
    (valid_slug(slug) && record.get("remote")==Some(&Value::Null)
        && record.get("pending")==Some(&Value::Null) && item.get("url")==Some(&Value::Null)
        && item.get("remoteId")==Some(&Value::Null) && item.get("liveVersionId")==Some(&Value::Null))
        .then_some(slug)
}
pub(super) fn with_local_slug(mut receipt: Value, bytes: &[u8]) -> Value {
    if receipt.get("hasStyles").is_some() {
        if let Ok(root) = serde_json::from_slice::<Value>(bytes) {
            if let Some(slug) = root["sites"].as_array()
                .and_then(|rows| rows.iter().find(|row| row["item"]["id"] == receipt["item"]["id"] && row["item"]["draftHash"] == receipt["item"]["draftHash"]))
                .and_then(unpublished_slug) {
                receipt["localSlug"] = json!(slug);
            }
        }
    }
    receipt
}

pub(super) fn item(item: &Value) -> Option<Value> {
    Some(
        json!({"id":item["id"].as_str()?,"title":item["title"].as_str()?,
        "description":item["description"].as_str()?,"draftHash":item["draftHash"].as_str()?}),
    )
}

/// The local shelf needs recency and a coarse saved status. No addresses,
/// provider IDs, or deployment records are returned to the editor.
pub(super) fn local_shelf(mut list: Value, bytes: Option<&[u8]>) -> Option<Value> {
    let Some(bytes) = bytes else { return Some(list); };
    let saved: Value = serde_json::from_slice(bytes).ok()?;
    let rows = saved["sites"].as_array()?;
    let items = list.get_mut("items")?.as_array_mut()?;
    if rows.len() != items.len() { return None; }
    let mut order = std::collections::HashMap::new();
    for (row, item) in rows.iter().zip(items.iter_mut()) {
        let original = &row["item"];
        if original["id"] != item["id"] || original["draftHash"] != item["draftHash"] {
            return None;
        }
        let updated = original["updatedAt"].as_str()
            .filter(|s|s.len() <= 64)
            .and_then(|s|chrono::DateTime::parse_from_rfc3339(s).ok())
            .map(|time|time.timestamp_millis());
        order.insert(item["id"].as_str()?.to_owned(), updated);
        item["savedStatus"] = json!(match original["status"].as_str() {
            Some("live") => "live",
            Some("unpublished") => "unpublished",
            Some("draft") => "draft",
            _ => "unknown",
        });
    }
    items.sort_by_key(|item| std::cmp::Reverse(order.get(item["id"].as_str().unwrap_or("")).copied().flatten()));
    Some(list)
}

/// Matches readSavedSites on persisted v1 items. Unusual historical shapes go
/// to the original reader. Hosting fields never cross the native list boundary.
pub(crate) fn initial_list(bytes: Option<&[u8]>) -> Option<Value> {
    let Some(bytes) = bytes else {
        return Some(json!({"revision":null,"items":[],"activeId":null}));
    };
    let saved: Value = serde_json::from_slice(bytes).ok()?;
    let records = saved["sites"].as_array()?;
    if saved["version"].as_f64() != Some(1.)
        || records.len() > 50
        || (!saved["activeId"].is_null() && !uuid(&saved["activeId"]))
    {
        return None;
    }
    let mut ids = HashSet::new();
    let mut items = Vec::with_capacity(records.len());
    for row in records {
        let original = &row["item"];
        let versions = row["versions"].as_array()?;
        if !uuid(&original["id"])
            || !ids.insert(original["id"].as_str()?)
            || !label(&original["title"], 160, false)
            || !label(&original["description"], 2000, true)
            || !original["slug"].as_str().is_some_and(valid_slug)
            || !valid_hash(&original["draftHash"])
            || versions.len() > 30
            || !versions.iter().all(|v| {
                uuid(&v["id"])
                    && valid_hash(&v["hash"])
                    && v["number"]
                        .as_f64()
                        .is_some_and(|n| n.fract() == 0. && n >= 1.)
            })
        {
            return None;
        }
        items.push(item(original)?);
    }
    Some(
        json!({"revision":format!("{:x}",Sha256::digest(bytes)), "items":items,"activeId":saved["activeId"]}),
    )
}
