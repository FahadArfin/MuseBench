// Provider commands may edit only link state, saved institutions, accounts and
// transactions. Unknown data is retained from the authenticated prior bytes.
use super::budget::{field, span, Members};
use super::plaid_runtime::PlaidError;
use serde_json::{json, value::RawValue, Value};
use std::{collections::HashMap, ops::Range};
use zeroize::Zeroizing;

const ITEM: &[&str] = &[
    "id",
    "source",
    "institution",
    "accessToken",
    "cursor",
    "status",
    "lastSync",
    "error",
];
const ACCOUNT: &[&str] = &[
    "id",
    "itemId",
    "name",
    "mask",
    "type",
    "currency",
    "balanceMinor",
    "balanceAt",
];
const TX: &[&str] = &[
    "id",
    "itemId",
    "accountId",
    "date",
    "merchant",
    "amountMinor",
    "currency",
    "category",
    "flow",
    "pending",
];
const LINK: &[&str] = &["token", "url", "expiresAt", "itemId", "done", "exchanging"];
fn row(raw: &RawValue, fields: &[&str]) -> Result<Value, PlaidError> {
    let src: Members = serde_json::from_str(raw.get()).map_err(|_| PlaidError::invalid())?;
    let mut result = json!({});
    for key in fields {
        if let Ok(v) = field(&src, key) {
            result[*key] = serde_json::from_str(v.get()).map_err(|_| PlaidError::invalid())?;
        }
    }
    Ok(result)
}
fn raw_field<'a>(src: &Members<'a>, key: &str) -> Result<&'a RawValue, PlaidError> {
    field(src, key).map_err(|_| PlaidError::invalid())
}
fn array<'a>(src: &Members<'a>, key: &str) -> Result<Vec<&'a RawValue>, PlaidError> {
    serde_json::from_str(raw_field(src, key)?.get()).map_err(|_| PlaidError::invalid())
}
pub(super) fn snapshot(plain: &[u8]) -> Result<Value, PlaidError> {
    let src: Members = serde_json::from_slice(plain).map_err(|_| PlaidError::invalid())?;
    let mut result = json!({});
    for key in ["version", "revision", "clientUserId", "budgets"] {
        result[key] =
            serde_json::from_str(raw_field(&src, key)?.get()).map_err(|_| PlaidError::invalid())?;
    }
    result["config"] = row(
        raw_field(&src, "config")?,
        &["environment", "clientId", "secret"],
    )?;
    let link = raw_field(&src, "link")?;
    result["link"] = if link.get() == "null" {
        Value::Null
    } else {
        row(link, LINK)?
    };
    for (key, fields) in [("items", ITEM), ("accounts", ACCOUNT), ("transactions", TX)] {
        result[key] = Value::Array(
            array(&src, key)?
                .into_iter()
                .map(|v| row(v, fields))
                .collect::<Result<_, _>>()?,
        );
    }
    Ok(result)
}

type Edit = (Range<usize>, Zeroizing<Vec<u8>>);
fn bytes(v: &Value) -> Result<Zeroizing<Vec<u8>>, PlaidError> {
    serde_json::to_vec(v)
        .map(Zeroizing::new)
        .map_err(|_| PlaidError::invalid())
}
fn apply(input: &[u8], mut edits: Vec<Edit>) -> Result<Zeroizing<Vec<u8>>, PlaidError> {
    edits.sort_by_key(|edit| edit.0.start);
    // Validate all spans and the final size before allocating the postimage.
    let mut prior = 0;
    let mut size = 0_usize;
    for (range, data) in &edits {
        if range.start < prior || range.end < range.start || range.end > input.len() {
            return Err(PlaidError::invalid());
        }
        size = size.checked_add(range.start - prior)
            .and_then(|n| n.checked_add(data.len()))
            .ok_or_else(PlaidError::invalid)?;
        if size > super::LIMIT as usize { return Err(PlaidError::invalid()); }
        prior = range.end;
    }
    size = size.checked_add(input.len() - prior).ok_or_else(PlaidError::invalid)?;
    if size > super::LIMIT as usize { return Err(PlaidError::invalid()); }
    let mut out = Zeroizing::new(Vec::with_capacity(size));
    let mut prior = 0;
    for (range, data) in edits {
        out.extend_from_slice(&input[prior..range.start]);
        out.extend_from_slice(&data);
        prior = range.end;
    }
    out.extend_from_slice(&input[prior..]);
    Ok(out)
}
fn changed_record(
    raw: &RawValue,
    prior: &Value,
    next: &Value,
) -> Result<Zeroizing<Vec<u8>>, PlaidError> {
    let original = raw.get().as_bytes();
    if prior == next {
        return Ok(Zeroizing::new(original.to_vec()));
    }
    let fields: Members = serde_json::from_slice(original).map_err(|_| PlaidError::invalid())?;
    let mut edits = Vec::new();
    let mut appended = Zeroizing::new(Vec::new());
    let prev = prior.as_object().ok_or_else(PlaidError::invalid)?;
    let new = next.as_object().ok_or_else(PlaidError::invalid)?;
    if prev.keys().any(|k| !new.contains_key(k)) {
        return Err(PlaidError::invalid());
    }
    for (key, value) in new {
        if prev.get(key) == Some(value) {
            continue;
        }
        if let Ok(v) = field(&fields, key) {
            edits.push((span(original, v), bytes(value)?));
        } else {
            if !fields.is_empty() || !appended.is_empty() {
                appended.push(b',');
            }
            serde_json::to_writer(&mut *appended, key).map_err(|_| PlaidError::invalid())?;
            appended.push(b':');
            appended.extend_from_slice(&bytes(value)?);
        }
    }
    if !appended.is_empty() {
        let i = original.len() - 1;
        edits.push((i..i, appended));
    }
    apply(original, edits)
}
fn changed_rows(
    src: &Members<'_>,
    key: &str,
    before: &Value,
    next: &Value,
) -> Result<Zeroizing<Vec<u8>>, PlaidError> {
    let old = before.as_array().ok_or_else(PlaidError::invalid)?;
    let retained = array(src, key)?;
    if old.len() != retained.len() {
        return Err(PlaidError::invalid());
    }
    let mut index = HashMap::with_capacity(old.len());
    for (v, raw) in old.iter().zip(retained) {
        let id = v["id"].as_str().ok_or_else(PlaidError::invalid)?;
        if index.insert(id, (v, raw)).is_some() {
            return Err(PlaidError::invalid());
        }
    }
    let mut out = Zeroizing::new(vec![b'[']);
    for (n, new) in next
        .as_array()
        .ok_or_else(PlaidError::invalid)?
        .iter()
        .enumerate()
    {
        if n > 0 {
            out.push(b',');
        }
        let id = new["id"].as_str().ok_or_else(PlaidError::invalid)?;
        if let Some((prior, raw)) = index.get(id) {
            out.extend_from_slice(&changed_record(raw, prior, new)?);
        } else {
            out.extend_from_slice(&bytes(new)?);
        }
    }
    out.push(b']');
    Ok(out)
}
/// Acknowledging a pending Hosted Link is a local record edit. Replace its two
/// fields directly so credential values and all unrelated bytes remain opaque.
pub(super) fn dismiss_link(plain:&[u8], expected:i64) -> Result<(Zeroizing<Vec<u8>>,i64),PlaidError> {
    let top:Members=serde_json::from_slice(plain).map_err(|_|PlaidError::invalid())?;
    let revision=raw_field(&top,"revision")?;
    if super::saved_provider::integer(revision)!=Some(expected) || !(0..9_007_199_254_740_991).contains(&expected) {
        return Err(PlaidError::stale());
    }
    let link=raw_field(&top,"link")?;
    if !link.get().starts_with('{'){return Err(PlaidError::stale())}
    let next=expected+1;
    Ok((apply(plain,vec![(span(plain,revision),bytes(&json!(next))?),(span(plain,link),bytes(&Value::Null)?)])?,next))
}
pub(super) fn postimage(
    plain: &[u8],
    mut next: Value,
) -> Result<(Zeroizing<Vec<u8>>, i64), PlaidError> {
    let src: Members = serde_json::from_slice(plain).map_err(|_| PlaidError::invalid())?;
    let before = snapshot(plain)?;
    for key in ["version", "revision", "clientUserId", "budgets", "config"] {
        if before[key] != next[key] {
            return Err(PlaidError::stale());
        }
    }
    let revision = before["revision"]
        .as_i64()
        .filter(|v| (0..9_007_199_254_740_991).contains(v))
        .ok_or_else(PlaidError::invalid)?
        + 1;
    let mut edits = vec![(
        span(plain, raw_field(&src, "revision")?),
        bytes(&json!(revision))?,
    )];
    for key in ["items", "accounts", "transactions", "link"] {
        if before[key] == next[key] {
            continue;
        }
        let raw = raw_field(&src, key)?;
        let v = if key != "link" {
            changed_rows(&src, key, &before[key], &next[key])?
        } else if before[key].is_object() && next[key].is_object() {
            changed_record(raw, &before[key], &next[key])?
        } else {
            bytes(&next[key])?
        };
        edits.push((span(plain, raw), v));
    }
    let out = apply(plain, edits)?;
    next["revision"] = json!(revision);
    if snapshot(&out)? != next {
        return Err(PlaidError::invalid());
    }
    Ok((out, revision))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn apply_rejects_invalid_spans_and_oversized_postimages() {
        assert!(apply(b"abc", vec![(2..1, Zeroizing::new(vec![]))]).is_err());
        assert!(apply(b"abc", vec![(0..2, Zeroizing::new(vec![])), (1..3, Zeroizing::new(vec![]))]).is_err());
        let large = Zeroizing::new(vec![0; super::super::LIMIT as usize + 1]);
        assert!(apply(b"", vec![(0..0, large)]).is_err());
        assert_eq!(apply(b"abc", vec![(1..2, Zeroizing::new(b"XY".to_vec()))]).unwrap().as_slice(), b"aXYc");
    }
    #[test]
    fn dismiss_preserves_original_opaque_credentials_and_unrelated_values_without_decoding_them() {
        let plain=br#"{"revision":8.0,"config":{"clientId":"\ud800","secret":"\udfff"},"link":{"token":"\ud800","done":["private"]},"future":1.20}"#;
        let expected=br#"{"revision":9,"config":{"clientId":"\ud800","secret":"\udfff"},"link":null,"future":1.20}"#;
        assert!(dismiss_link(plain,7).is_err());
        let (next,revision)=dismiss_link(plain,8).unwrap();
        assert_eq!(revision,9);
        assert!(next.as_slice()==expected);
        assert!(dismiss_link(&next,9).is_err());
    }
    #[test]
    fn saving_a_bank_cursor_retains_unrecognized_bytes_at_each_level() {
        let source=br#"{"version":1,"revision":8,"config":{"environment":"sandbox","clientId":"fixture","secret":"fixture","future":"\ud800"},"clientUserId":"fixture","link":null,"budgets":{},"items":[{"id":"bank","source":"plaid","status":"connected","cursor":"one","future":{"number":1.2000,"\udfff":"\ud800"}}],"accounts":[],"transactions":[],"future":"\ud800"}"#;
        let mut next = snapshot(source).unwrap();
        next["items"][0]["cursor"] = json!("two");
        let (after, revision) = postimage(source, next).unwrap();
        let expected = std::str::from_utf8(source)
            .unwrap()
            .replace("\"revision\":8", "\"revision\":9")
            .replace("\"cursor\":\"one\"", "\"cursor\":\"two\"");
        assert!(after.as_slice() == expected.as_bytes());
        assert_eq!(revision, 9);
    }
}
