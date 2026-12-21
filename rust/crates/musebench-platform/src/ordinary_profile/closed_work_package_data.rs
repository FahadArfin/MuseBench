//! Original version-one .musework interchange for already-validated creative documents.
use super::*;
use base64::{engine::general_purpose::STANDARD, Engine as _};
use musebench_core::work::{json::js_stringify, validate_work_document};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

pub(super) const MAX_FILE: usize = 96 * 1024 * 1024;
pub(super) const MAX_ASSET: usize = 32 * 1024 * 1024;
const MAX_CONTENT: usize = 64 * 1024 * 1024;
pub(super) const MAX_HISTORY: usize = 50;
const FIELDS: [&str; 9] = [
    "version",
    "id",
    "kind",
    "title",
    "revision",
    "createdAt",
    "updatedAt",
    "assets",
    "data",
];
const FORMAT: &str = "musebench-work-project";
fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn export_asset_bytes(value: &Value) -> Result<usize> {
    usize::try_from(value.as_u64().ok_or(Compatibility)?)
        .ok()
        .filter(|n| *n <= MAX_ASSET)
        .ok_or(Compatibility)
}
fn compact(v: &Value) -> Result<String> {
    js_stringify(v).map_err(|_| Rejected)
}
fn keys(v: &Value, fields: &[&str]) -> Result<()> {
    v.as_object()
        .filter(|m| m.keys().all(|k| fields.contains(&k.as_str())))
        .map(|_| ())
        .ok_or(Rejected)
}
fn references(v: &Value, acc: &mut BTreeSet<String>) -> Result<()> {
    match v {
        Value::Array(list) => {
            for node in list {
                references(node, acc)?;
            }
        }
        Value::Object(fields) => {
            for (k, v) in fields {
                if (k == "assetId" || k.ends_with("AssetId")) && v.is_string() {
                    acc.insert(v.as_str().unwrap().into());
                } else if k.ends_with("AssetIds") && v.is_array() {
                    for id in v.as_array().unwrap() {
                        acc.insert(id.as_str().ok_or(Rejected)?.into());
                    }
                } else {
                    references(v, acc)?;
                }
            }
        }
        _ => (),
    }
    Ok(())
}
pub(super) fn portable(raw: &Value) -> Result<Value> {
    let mut body = Map::new();
    for k in FIELDS {
        body.insert(k.into(), raw.get(k).ok_or(Rejected)?.clone());
    }
    let mut normalized = validate_work_document(&Value::Object(body)).map_err(|_| Compatibility)?;
    if compact(&normalized)?.len() > 4 * 1024 * 1024 {
        return Err(Compatibility);
    }
    let mut need = BTreeSet::new();
    references(&normalized["data"], &mut need)?;
    let mut retained = Vec::new();
    for a in normalized["assets"].as_array().ok_or(Rejected)? {
        let id = a["id"].as_str().ok_or(Rejected)?;
        if !need.remove(id) {
            continue;
        }
        let name = a["name"].as_str().ok_or(Rejected)?;
        if matches!(name, "." | "..")
            || name
                .chars()
                .any(|c| c <= '\u{1f}' || matches!(c, '/' | '\\' | ':'))
        {
            return Err(Compatibility);
        }
        let mut record = Map::new();
        for k in [
            "id",
            "hash",
            "name",
            "mediaType",
            "bytes",
            "width",
            "height",
            "duration",
        ] {
            if let Some(v) = a.get(k) {
                record.insert(k.into(), v.clone());
            }
        }
        let key = a["hash"].as_str().ok_or(Rejected)?;
        record.insert("storageRef".into(), format!("content/{key}").into());
        record.insert("origin".into(), a["origin"].clone());
        retained.push(Value::Object(record));
    }
    if !need.is_empty() {
        return Err(Rejected);
    }
    normalized["assets"] = Value::Array(retained);
    validate_work_document(&normalized).map_err(|_| Rejected)
}
pub(super) struct Bundle {
    pub head: Value,
    pub history: Vec<Value>,
    pub assets: BTreeMap<String, Vec<u8>>,
}
fn checked_document(raw: &Value, digest: &Value) -> Result<Value> {
    keys(raw, &FIELDS)?;
    let literal = compact(raw)?;
    if digest.as_str() != Some(hash(literal.as_bytes()).as_str()) {
        return Err(Rejected);
    }
    let document = portable(raw)?;
    if compact(&document)? != literal {
        return Err(Rejected);
    }
    Ok(document)
}
impl Bundle {
    pub(super) fn parse(bytes: &[u8]) -> Result<Self> {
        if bytes.len() > MAX_FILE {
            return Err(Compatibility);
        }
        let v: Value = serde_json::from_slice(bytes).map_err(|_| Rejected)?;
        keys(
            &v,
            &[
                "format",
                "version",
                "document",
                "documentHash",
                "history",
                "assets",
            ],
        )?;
        if v["format"] != FORMAT || v["version"] != 1 {
            return Err(Rejected);
        }
        let head = checked_document(&v["document"], &v["documentHash"])?;
        let mut history = Vec::new();
        let mut seen = BTreeSet::new();
        let at = head["revision"].as_u64().ok_or(Rejected)?;
        for row in v["history"]
            .as_array()
            .filter(|v| v.len() <= MAX_HISTORY)
            .ok_or(Rejected)?
        {
            keys(row, &["document", "hash"])?;
            let doc = checked_document(&row["document"], &row["hash"])?;
            let rev = doc["revision"].as_u64().ok_or(Rejected)?;
            if rev >= at
                || !seen.insert(rev)
                || doc["id"] != head["id"]
                || doc["kind"] != head["kind"]
            {
                return Err(Rejected);
            }
            history.push(doc);
        }
        history.sort_by_key(|d| d["revision"].as_u64());
        let mut needed = BTreeMap::new();
        for d in history.iter().chain(std::iter::once(&head)) {
            for a in d["assets"].as_array().ok_or(Rejected)? {
                let n = a["bytes"].as_u64().ok_or(Rejected)?;
                if needed
                    .insert(a["hash"].as_str().ok_or(Rejected)?, n)
                    .is_some_and(|old| old != n)
                {
                    return Err(Rejected);
                }
            }
        }
        let mut assets = BTreeMap::new();
        let mut total = 0usize;
        for a in v["assets"]
            .as_array()
            .filter(|r| r.len() <= 256)
            .ok_or(Rejected)?
        {
            keys(a, &["hash", "bytes", "data"])?;
            let digest = a["hash"].as_str().ok_or(Rejected)?;
            let n = a["bytes"]
                .as_u64()
                .filter(|n| *n <= MAX_ASSET as u64)
                .ok_or(Rejected)?;
            let data = a["data"].as_str().ok_or(Rejected)?;
            total = total
                .checked_add(n as usize)
                .filter(|n| *n <= MAX_CONTENT)
                .ok_or(Compatibility)?;
            if needed.remove(digest) != Some(n) || data.len() != 4 * (n as usize).div_ceil(3) {
                return Err(Rejected);
            }
            let content = STANDARD.decode(data).map_err(|_| Rejected)?;
            if content.len() != n as usize
                || hash(&content) != digest
                || STANDARD.encode(&content) != data
            {
                return Err(Rejected);
            }
            assets.insert(digest.into(), content);
        }
        if !needed.is_empty() {
            return Err(Rejected);
        }
        Ok(Self {
            head,
            history,
            assets,
        })
    }
}
pub(super) fn export(
    current: &Value,
    old: &[Value],
    mut read: impl FnMut(&Value, &Value) -> Result<Vec<u8>>,
) -> Result<Vec<u8>> {
    if old.len() > MAX_HISTORY {
        return Err(Compatibility);
    }
    let head = portable(current)?;
    let head_json = compact(&head)?;
    let mut history = Vec::new();
    let mut payloads = Vec::new();
    let mut encoded_budget = head_json.len() + 256;
    let mut charge = |n: usize| -> Result<()> {
        encoded_budget = encoded_budget
            .checked_add(n)
            .filter(|n| *n <= MAX_FILE)
            .ok_or(Compatibility)?;
        Ok(())
    };
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    let mut revisions = BTreeSet::new();
    let mut total = 0usize;
    for (i, raw) in old.iter().chain(std::iter::once(current)).enumerate() {
        let doc = if i == old.len() {
            head.clone()
        } else {
            portable(raw)?
        };
        if i < old.len() {
            let revision = doc["revision"].as_u64().ok_or(Rejected)?;
            if doc["kind"] != head["kind"]
                || doc["id"] != head["id"]
                || revision >= head["revision"].as_u64().ok_or(Rejected)?
                || !revisions.insert(revision)
            {
                return Err(Rejected);
            }
            let text = compact(&doc)?;
            charge(text.len() + 96)?;
            history.push(format!(
                r#"{{"document":{},"hash":"{}"}}"#,
                text,
                hash(text.as_bytes())
            ));
        }
        let original = raw["assets"].as_array().ok_or(Rejected)?;
        for asset in doc["assets"].as_array().ok_or(Rejected)? {
            let key = asset["hash"].as_str().ok_or(Rejected)?;
            let n = export_asset_bytes(&asset["bytes"])?;
            if let Some(old) = seen.get(key) {
                if *old != n {
                    return Err(Rejected);
                }
                continue;
            }
            total = total
                .checked_add(n)
                .filter(|n| *n <= MAX_CONTENT)
                .ok_or(Compatibility)?;
            if seen.len() >= 256 {
                return Err(Compatibility);
            }
            charge(4 * n.div_ceil(3) + 140)?;
            let source = original
                .iter()
                .find(|a| a["id"] == asset["id"] && a["hash"] == asset["hash"])
                .ok_or(Rejected)?;
            let payload = read(raw, source)?;
            if payload.len() != n || hash(&payload) != key {
                return Err(Rejected);
            }
            seen.insert(key.into(), n);
            payloads.push(format!(
                r#"{{"hash":"{}","bytes":{},"data":"{}"}}"#,
                key,
                n,
                STANDARD.encode(payload)
            ));
        }
    }
    let result=format!(r#"{{"format":"musebench-work-project","version":1,"document":{},"documentHash":"{}","history":[{}],"assets":[{}]}}"#,head_json,hash(head_json.as_bytes()),history.join(","),payloads.join(",")).into_bytes();
    if result.len() > MAX_FILE {
        return Err(Compatibility);
    }
    Ok(result)
}

#[cfg(test)]
mod revision_tests {
    use super::*;
    use musebench_core::work::{create_work_document, WorkContext};

    #[test]
    fn export_asset_byte_counts_are_bounded_before_encoding() {
        assert_eq!(export_asset_bytes(&serde_json::json!(0)), Ok(0));
        assert_eq!(export_asset_bytes(&serde_json::json!(MAX_ASSET)), Ok(MAX_ASSET));
        for value in [serde_json::json!(MAX_ASSET + 1), serde_json::json!(u64::MAX),
            serde_json::json!(-1), serde_json::json!(1.5), Value::Null] {
            assert_eq!(export_asset_bytes(&value), Err(Compatibility));
        }
    }

    #[test]
    fn export_rejects_duplicate_history_revisions() {
        let mut context = WorkContext {
            now: "2026-01-01T00:00:00Z".into(),
            ids: (0..16).map(|i| format!("part-{i}")).collect(),
            next_id: 0,
        };
        let old = create_work_document("document", Some(&serde_json::json!({
            "id": "11111111-1111-1111-1111-111111111111"
        })), &mut context).unwrap();
        let mut current = old.clone();
        current["revision"] = 1.into();
        let read = |_: &Value, _: &Value| -> Result<Vec<u8>> { unreachable!("no assets") };
        let valid = export(&current, &[old.clone()], read).unwrap();
        assert!(Bundle::parse(&valid).is_ok());
        assert!(export(&current, &[old.clone(), old], read).is_err());
    }
}
