//! Metadata for a native paragraph revision in the original Work journal.
use super::{json::js_stringify, saved_library};
use serde_json::{json, Value};
use std::collections::BTreeSet;

pub struct JournalPlan {
    pub backup: Vec<u8>,
    pub pointer: Vec<u8>,
    pub manifest: Vec<u8>,
    pub kept_files: BTreeSet<String>,
}

fn encode(value: &Value, limit: usize) -> Option<Vec<u8>> {
    let bytes = js_stringify(value).ok()?.into_bytes();
    if bytes.len() > limit {
        return None;
    }
    // Keep unknown records intact, including values outside JS number precision.
    (serde_json::from_slice::<Value>(&bytes).ok()? == *value).then_some(bytes)
}
pub fn snapshot_revision(name: &str) -> Option<u64> {
    let (n, hash) = name
        .strip_prefix('r')?
        .strip_suffix(".json")?
        .split_once('-')?;
    if n.is_empty()
        || n.len() > 1 && n.starts_with('0')
        || !n.bytes().all(|b| b.is_ascii_digit())
        || hash.len() != 64
        || !hash
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return None;
    }
    n.parse::<u64>()
        .ok()
        .filter(|n| *n <= 9_007_199_254_740_991)
}
#[derive(Clone, Copy)]
pub enum EditOrigin { User, Import, Restore }
pub fn plan(
    manifest: &[u8],
    pointer: &[u8],
    item: &str,
    previous: u64,
    revision: u64,
    updated_at: &str,
    kind: &str,
    previous_title: &str,
    title: &str,
    sha256: &str,
    bytes: u64,
    origin: EditOrigin,
) -> Option<JournalPlan> {
    let head = saved_library::head(pointer, item)?;
    if head.revision != previous
        || head.title != previous_title
        || revision <= previous
        || revision > 9_007_199_254_740_991
        || !(1..=16 * 1024 * 1024).contains(&bytes)
    {
        return None;
    }
    let leaf = format!("r{revision}-{sha256}.json");
    if snapshot_revision(&leaf) != Some(revision) {
        return None;
    }
    let mut current: Value = serde_json::from_slice(pointer).ok()?;
    let old = current["history"].as_array()?;
    let mut kept_files = old
        .iter()
        .map(|e| e["file"].as_str().map(str::to_owned))
        .collect::<Option<BTreeSet<_>>>()?;
    let backup = encode(&current, 2 * 1024 * 1024)?;
    current["head"] = revision.into();
    let entries = current["history"].as_array_mut()?;
    entries.push(json!({"revision":revision,"file":leaf,"hash":sha256,"bytes":bytes,"title":title,"createdAt":updated_at,"origin":match origin {EditOrigin::User=>"user", EditOrigin::Import=>"import",EditOrigin::Restore=>"restore"}}));
    // The original keeps every named revision and up to 100 unnamed revisions
    // inside 64 MiB, newest first. A large earlier entry can be skipped while
    // smaller, still earlier entries fit. The new head is always retained.
    let mut keep = BTreeSet::new();
    let (mut count, mut size) = (0, 0u64);
    for entry in entries.iter().rev() {
        let n = entry["revision"].as_u64()?;
        let len = entry["bytes"].as_u64()?;
        if entry.get("name").is_some() {
            keep.insert(n);
        } else if count == 0 || count < 100 && size + len <= 64 * 1024 * 1024 {
            keep.insert(n);
            count += 1;
            size += len;
        }
    }
    entries.retain(|e| e["revision"].as_u64().is_some_and(|n| keep.contains(&n)));
    for entry in entries {
        kept_files.insert(entry["file"].as_str()?.into());
    }
    let pointer = encode(&current, 2 * 1024 * 1024)?;
    saved_library::head(&pointer, item)?;
    let mut library: Value = serde_json::from_slice(manifest).ok()?;
    let row = library["items"]
        .as_array_mut()?
        .iter_mut()
        .find(|entry| entry["item"]["id"] == item)?;
    let selected = &mut row["item"];
    if selected["documentVersion"] != 2
        || selected["documentRevision"] != previous
        || selected["kind"] != kind
        || selected["title"] != previous_title
        || selected["updatedAt"] != head.updated_at
    {
        return None;
    }
    selected["documentRevision"] = revision.into();
    selected["title"] = title.into();
    selected["updatedAt"] = updated_at.into();
    let manifest = encode(&library, 8 * 1024 * 1024)?;
    Some(JournalPlan {
        backup,
        pointer,
        manifest,
        kept_files,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn closed_work_history_keeps_named_entries_and_older_entries_that_fit() {
        let (item, title, date, hash) = (
            "document",
            "Test",
            "2026-12-01T11:00:00.000Z",
            "a".repeat(64),
        );
        let mut history = Vec::new();
        for revision in 0..106 {
            let mut e = json!({"revision":revision,"file":format!("r{revision}-{hash}.json"),"hash":hash,"bytes":if revision==1{2}else{16*1024*1024},"title":title,"createdAt":date,"origin":"user"});
            if revision == 0 {
                e["name"] = "Named".into();
            }
            history.push(e);
        }
        let pointer =
            json!({"version":1,"itemId":item,"head":105,"history":history,"futureField":true});
        let manifest = json!({"version":1,"items":[{"item":{"id":item,"kind":"document","documentVersion":2,"documentRevision":105,"title":title,"updatedAt":date},"futureRow":"preserved"}]});
        let planned = plan(
            &serde_json::to_vec(&manifest).unwrap(),
            &serde_json::to_vec(&pointer).unwrap(),
            item,
            105,
            109,
            date,
            "document",
            title,
            title,
            &hash,
            100,
            EditOrigin::User,
        )
        .unwrap();
        let after: Value = serde_json::from_slice(&planned.pointer).unwrap();
        let ids = after["history"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["revision"].as_u64().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(ids, [0, 1, 103, 104, 105, 109]);
        assert_eq!(after["futureField"], true);
        assert!(planned.kept_files.contains(&format!("r2-{hash}.json"))); // the previous pointer still references it
        assert_eq!(
            serde_json::from_slice::<Value>(&planned.backup).unwrap(),
            pointer
        );
    }
}
