//! Read-only, bounded head-byte observations. Never a Work graph merge validator.
use super::{digest, hash, work_membership::Entries, work_membership::Metadata, Manifest, Reader};
use serde_json::Value;
use std::{collections::BTreeMap, path::Path};

const MAX_ITEMS: usize = 32;
const MAX_HEAD: u64 = 1024 * 1024;
const MAX_POINTER: u64 = 256 * 1024;
const MAX_SCAN: u64 = 16 * 1024 * 1024;

#[derive(Debug)]
enum Issue {
    Absent,
    Unsupported,
    Unavailable,
    Inconsistent,
}
impl Issue {
    fn label(&self) -> &'static str {
        match self {
            Self::Absent => "absent from catalog (not a deletion instruction)",
            Self::Unsupported => "unsupported metadata or legacy document",
            Self::Unavailable => {
                "unavailable: missing, unsafe, unreadable or review budget exceeded"
            }
            Self::Inconsistent => "inconsistent catalog, pointer or head bytes",
        }
    }
}
struct Head {
    revision: u64,
    sha256: String,
    assets: BTreeMap<String, String>,
}
struct Entry {
    revision: u64,
    sha256: String,
    file: String,
    bytes: u64,
}
fn integer(value: &Value) -> Option<u64> {
    value.as_u64().filter(|v| *v <= 9_007_199_254_740_991)
}
fn head_entry(pointer: &Value, id: &str, revision: u64) -> Result<Entry, Issue> {
    if pointer.get("version").and_then(integer) != Some(1) {
        return Err(Issue::Unsupported);
    }
    if pointer.get("itemId").and_then(Value::as_str) != Some(id)
        || pointer.get("head").and_then(integer) != Some(revision)
    {
        return Err(Issue::Inconsistent);
    }
    let history = pointer
        .get("history")
        .and_then(Value::as_array)
        .filter(|v| !v.is_empty() && v.len() <= 10_000)
        .ok_or(Issue::Inconsistent)?;
    let mut previous = None;
    for row in history {
        let revision = row
            .get("revision")
            .and_then(integer)
            .ok_or(Issue::Inconsistent)?;
        if previous.is_some_and(|p| revision <= p) {
            return Err(Issue::Inconsistent);
        }
        previous = Some(revision);
    }
    if previous != Some(revision) {
        return Err(Issue::Inconsistent);
    }
    let row = history.last().ok_or(Issue::Inconsistent)?;
    let sha256 = row
        .get("hash")
        .and_then(Value::as_str)
        .filter(|s| hash(s))
        .ok_or(Issue::Inconsistent)?
        .to_owned();
    let file = format!("r{revision}-{sha256}.json");
    if row.get("file").and_then(Value::as_str) != Some(file.as_str()) {
        return Err(Issue::Inconsistent);
    }
    let bytes = row
        .get("bytes")
        .and_then(integer)
        .filter(|n| *n > 0 && *n <= 16 * 1024 * 1024)
        .ok_or(Issue::Inconsistent)?;
    if bytes > MAX_HEAD {
        return Err(Issue::Unavailable);
    }
    Ok(Entry {
        revision,
        sha256,
        file,
        bytes,
    })
}
fn document_head(
    bytes: &[u8],
    id: &str,
    metadata: &Metadata,
    entry: &Entry,
) -> Result<Head, Issue> {
    if bytes.len() as u64 != entry.bytes || digest(bytes) != entry.sha256 {
        return Err(Issue::Inconsistent);
    }
    let document: Value = serde_json::from_slice(bytes).map_err(|_| Issue::Inconsistent)?;
    if document.get("version").and_then(integer) != Some(2) {
        return Err(Issue::Unsupported);
    }
    if document.get("id").and_then(Value::as_str) != Some(id)
        || document.get("revision").and_then(integer) != Some(entry.revision)
        || document.get("kind").and_then(Value::as_str) != Some(metadata.kind.as_str())
    {
        return Err(Issue::Inconsistent);
    }
    let refs = document
        .get("assets")
        .and_then(Value::as_array)
        .filter(|v| v.len() <= 256)
        .ok_or(Issue::Unsupported)?;
    let mut assets = BTreeMap::new();
    for row in refs {
        let id = row
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty() && s.len() <= 512 && !s.contains('\0'))
            .ok_or(Issue::Unsupported)?;
        let hash = row
            .get("hash")
            .and_then(Value::as_str)
            .filter(|s| hash(s))
            .ok_or(Issue::Inconsistent)?;
        if assets.insert(id.into(), hash.into()).is_some() {
            return Err(Issue::Inconsistent);
        }
    }
    Ok(Head {
        revision: entry.revision,
        sha256: entry.sha256.clone(),
        assets,
    })
}
// The sealed side must additionally belong to the authenticated snapshot's
// exact path/bytes/hash table. Live-side reads retain the original Reader's
// no-link, identity-checked, read-only handles; no path comes from file data.
fn read_bytes(
    reader: &mut Reader,
    root: &Path,
    relative: &str,
    sealed: Option<&Manifest>,
    budget: &mut u64,
    limit: u64,
) -> Result<Vec<u8>, Issue> {
    let allowance = limit.min(MAX_SCAN.saturating_sub(*budget));
    if allowance == 0 {
        return Err(Issue::Unavailable);
    }
    let asset = if let Some(manifest) = sealed {
        Some(
            manifest
                .assets
                .iter()
                .find(|a| {
                    a.path == relative
                        && a.store_id == "work-documents"
                        && a.destination == format!("data/{relative}")
                })
                .ok_or(Issue::Inconsistent)?,
        )
    } else {
        None
    };
    let bytes = reader
        .bytes(&root.join(relative), allowance)
        .map_err(|_| Issue::Unavailable)?;
    *budget += bytes.len() as u64;
    if asset.is_some_and(|a| a.bytes != bytes.len() as u64 || a.sha256 != digest(&bytes)) {
        return Err(Issue::Inconsistent);
    }
    Ok(bytes)
}
fn head(
    reader: &mut Reader,
    root: &Path,
    sealed: Option<&Manifest>,
    id: &str,
    metadata: Option<&Option<Metadata>>,
    budget: &mut u64,
) -> Result<Head, Issue> {
    let metadata = metadata
        .ok_or(Issue::Absent)?
        .as_ref()
        .ok_or(Issue::Unsupported)?;
    let revision = metadata.document_revision.ok_or(Issue::Unsupported)?;
    let directory = format!("work/documents/{}", digest(id.as_bytes()));
    let bytes = read_bytes(
        reader,
        root,
        &format!("{directory}/revisions.json"),
        sealed,
        budget,
        MAX_POINTER,
    )?;
    let pointer: Value = serde_json::from_slice(&bytes).map_err(|_| Issue::Inconsistent)?;
    let entry = head_entry(&pointer, id, revision)?;
    let bytes = read_bytes(
        reader,
        root,
        &format!("{directory}/snapshots/{}", entry.file),
        sealed,
        budget,
        MAX_HEAD,
    )?;
    document_head(&bytes, id, metadata, &entry)
}
fn relation<T: PartialEq>(base: &T, left: &T, right: &T) -> &'static str {
    match (left == base, right == base) {
        (true, true) => "unchanged on both sides",
        (false, true) => "original only changed",
        (true, false) => "candidate only changed",
        (false, false) if left == right => "identical changes on both sides",
        _ => "different edits on both sides",
    }
}
fn describe(
    index: usize,
    base: Option<&Option<Metadata>>,
    left: Option<&Option<Metadata>>,
    right: Option<&Option<Metadata>>,
    heads: [Result<Head, Issue>; 3],
) -> String {
    let mut text = format!("\nItem {index}: ");
    if let (Some(Some(b)), Some(Some(l)), Some(Some(r))) = (base, left, right) {
        text.push_str(&format!(
            "title/kind/revision metadata {}. ",
            relation(b, l, r)
        ));
    } else {
        text.push_str("three-way metadata comparison unavailable. ");
    }
    match heads {
        [Ok(b), Ok(l), Ok(r)] => {
            text.push_str(&format!("Revision numbers: sealed {}, original {}, candidate {}. Head document bytes: {}. Asset ID/hash references: {}; counts {}/{}/{} (sealed/original/candidate).",b.revision,l.revision,r.revision,relation(&b.sha256,&l.sha256,&r.sha256),relation(&b.assets,&l.assets,&r.assets),b.assets.len(),l.assets.len(),r.assets.len()));
        }
        values => {
            for (side, value) in ["sealed", "original", "candidate"].into_iter().zip(values) {
                match value {
                    Ok(head) => text.push_str(&format!(
                        "{side}: revision {} head bytes verified; ",
                        head.revision
                    )),
                    Err(issue) => text.push_str(&format!("{side}: {}; ", issue.label())),
                }
            }
        }
    }
    text
}
pub(super) fn inspect(
    reader: &mut Reader,
    sealed_stage: &Path,
    candidate_stage: &Path,
    manifest: &Manifest,
    base: &Entries,
    left: &Entries,
    right: &Entries,
) -> String {
    let ids: std::collections::BTreeSet<_> =
        base.keys().chain(left.keys()).chain(right.keys()).collect();
    let mut text=format!("\nPer-item saved-head inspection (first {} of {} catalog identities, stable identity order; numbers are review-local, not item IDs):",MAX_ITEMS.min(ids.len()),ids.len());
    let mut budget = 0;
    let original = reader.root.clone();
    for (index, id) in ids.iter().take(MAX_ITEMS).enumerate() {
        let b = base.get(*id);
        let l = left.get(*id);
        let r = right.get(*id);
        let heads = [
            head(
                reader,
                &sealed_stage.join("data"),
                Some(manifest),
                id,
                b,
                &mut budget,
            ),
            head(reader, &original, None, id, l, &mut budget),
            head(
                reader,
                &candidate_stage.join("data"),
                None,
                id,
                r,
                &mut budget,
            ),
        ];
        text.push_str(&describe(index + 1, b, l, r, heads));
    }
    if ids.len() > MAX_ITEMS {
        text.push_str(&format!(
            "\n{} further catalog identities were not inspected.",
            ids.len() - MAX_ITEMS
        ));
    }
    text.push_str("\nHead-byte integrity and ID/hash reference comparisons only. Equal revision numbers do not imply equal documents. Asset blobs, complete revision history/recovery mirrors, document schemas, project/task associations and workspace files are not validated here. Missing or unsupported rows remain unknown, never deletion instructions. A detached Work merge is unavailable: these complete source graphs must be preserved and validated together. No item, profile, pointer or stage was changed.");
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn equal_revision_numbers_do_not_hide_divergent_saved_heads() {
        let id = "00000000-0000-0000-0000-000000000001";
        let make = |text: &str| {
            let bytes = serde_json::to_vec(&json!({"version":2,"id":id,"kind":"document","revision":1,"assets":[],"data":{"text":text}})).unwrap();
            let hash = digest(&bytes);
            let pointer = json!({"version":1,"itemId":id,"head":1,"history":[{"revision":1,"hash":hash,"bytes":bytes.len(),"file":format!("r1-{hash}.json")} ]});
            (pointer, bytes)
        };
        let metadata = Metadata {
            title: "Saved".into(),
            kind: "document".into(),
            document_revision: Some(1),
        };
        let (base_pointer, base_bytes) = make("base");
        let (left_pointer, left_bytes) = make("left");
        let (right_pointer, right_bytes) = make("right");
        let parse = |pointer: &Value, bytes: &[u8]| {
            let entry = head_entry(pointer, id, 1).unwrap();
            document_head(bytes, id, &metadata, &entry).unwrap()
        };
        let base = parse(&base_pointer, &base_bytes);
        let left = parse(&left_pointer, &left_bytes);
        let right = parse(&right_pointer, &right_bytes);
        assert_eq!(
            relation(&base.sha256, &left.sha256, &right.sha256),
            "different edits on both sides"
        );
        assert_eq!(
            relation(&base.sha256, &left.sha256, &base.sha256),
            "original only changed"
        );
        assert_eq!(
            relation(&base.sha256, &left.sha256, &left.sha256),
            "identical changes on both sides"
        );
        let row = describe(
            1,
            Some(&Some(metadata)),
            Some(&Some(Metadata {
                title: "Saved".into(),
                kind: "document".into(),
                document_revision: Some(1),
            })),
            Some(&Some(Metadata {
                title: "Saved".into(),
                kind: "document".into(),
                document_revision: Some(1),
            })),
            [Ok(base), Ok(left), Ok(right)],
        );
        assert!(row.contains("Head document bytes: different edits on both sides"));
        assert!(row.contains("Revision numbers: sealed 1, original 1, candidate 1"));
        assert!(!row.contains(id));
        assert!(!row.contains("Saved"));
        assert!(document_head(
            &right_bytes,
            id,
            &Metadata {
                title: "Saved".into(),
                kind: "document".into(),
                document_revision: Some(1)
            },
            &head_entry(&left_pointer, id, 1).unwrap()
        )
        .is_err());
        let mut changed = right_pointer.clone();
        changed["history"][0]["file"] = json!("../outside.json");
        assert!(head_entry(&changed, id, 1).is_err());
        assert!(head_entry(&right_pointer, id, 2).is_err());
        let absent = describe(
            2,
            None,
            None,
            None,
            [Err(Issue::Absent), Err(Issue::Absent), Err(Issue::Absent)],
        );
        assert!(absent.contains("absent from catalog"));
        assert!(!absent.contains("deleted"));
        // Exercise the actual retained read-only file/lease path, including the
        // sealed manifest binding. The fixture is private and never a profile.
        use std::{
            fs,
            sync::Arc,
            time::{Duration, Instant},
        };
        let mut suffix = [0u8; 16];
        getrandom::fill(&mut suffix).unwrap();
        let root = std::env::temp_dir().join(format!("mb-work-head-review-{}", digest(&suffix)));
        fs::create_dir(&root).unwrap();
        fs::write(
            root.join("migration-fixture.json"),
            br#"{"schemaVersion":1,"purpose":"MuseBench disposable storage migration fixture"}"#,
        )
        .unwrap();
        let relative = format!(
            "work/documents/{}/snapshots/{}",
            digest(id.as_bytes()),
            head_entry(&right_pointer, id, 1).unwrap().file
        );
        let target = root.join("sealed/data").join(&relative);
        fs::create_dir_all(target.parent().unwrap()).unwrap();
        fs::write(&target, &right_bytes).unwrap();
        let owner = Arc::new(
            super::super::ProfileLease::acquire(
                super::super::FixtureCapability::open(&root).unwrap(),
                super::super::super::LeaseMode::Snapshot,
            )
            .unwrap(),
        );
        let mut reader = Reader {
            decision_evidence: None,
            owner: owner.clone(),
            root: root.clone(),
            deadline: Instant::now() + Duration::from_secs(10),
            bytes: 0,
            files: vec![],
            directories: BTreeMap::new(),
            stages: vec![],
            sealed_history: None,
            sealed_code_drafts: None,
            sealed_membership: BTreeMap::new(),
            draft_reconciliation: Default::default(),
        };
        let mut manifest = Manifest {
            schema_version: 1,
            transaction_id: "head-review".into(),
            scope: "whole-profile-fixture".into(),
            registry_fingerprint: String::new(),
            source_generation: String::new(),
            stage_directory: String::new(),
            dbs: vec![],
            assets: vec![super::super::Asset {
                path: relative.clone(),
                destination: format!("data/{relative}"),
                sha256: digest(&right_bytes),
                bytes: right_bytes.len() as u64,
                store_id: "work-documents".into(),
                kind: "directory".into(),
                disposition: "snapshot".into(),
            }],
            issues: vec![],
            references: json!({}),
            work_package: None,
        };
        let mut budget = 0;
        assert_eq!(
            read_bytes(
                &mut reader,
                &root.join("sealed/data"),
                &relative,
                Some(&manifest),
                &mut budget,
                MAX_HEAD
            )
            .unwrap(),
            right_bytes
        );
        manifest.assets[0].sha256 = digest(b"different");
        assert!(matches!(
            read_bytes(
                &mut reader,
                &root.join("sealed/data"),
                &relative,
                Some(&manifest),
                &mut budget,
                MAX_HEAD
            ),
            Err(Issue::Inconsistent)
        ));
        assert_eq!(fs::read(&target).unwrap(), right_bytes);
        budget = MAX_SCAN;
        assert!(matches!(
            read_bytes(
                &mut reader,
                &root.join("sealed/data"),
                &relative,
                None,
                &mut budget,
                MAX_HEAD
            ),
            Err(Issue::Unavailable)
        ));
        assert!(reader.files.len() >= 2);
        drop(reader);
        drop(owner);
        fs::remove_dir_all(&root).unwrap();
    }
}
