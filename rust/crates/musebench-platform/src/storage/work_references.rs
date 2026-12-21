//! Bounded cross-file observations, not a replacement for the original Work validators.
use super::{digest, Asset, Manifest, Reader};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

pub(super) enum Outcome {
    Checked {
        pointers: usize,
        revisions: usize,
        manifest_items: usize,
        assets: usize,
    },
    Unavailable,
    Inconsistent,
}
impl Outcome {
    pub(super) fn description(&self) -> String {
        match self {
            Self::Checked { pointers, revisions, manifest_items, assets } => format!("Work reference subset: {pointers} revision pointers, {revisions} referenced revisions and {manifest_items} manifest item heads matched recorded paths, hashes and identities. {assets} distinct document assets matched their item catalog and hash-verified original bytes. Full Work schemas, legacy mirrors, unreferenced assets and other Work stores were not checked."),
            Self::Unavailable => "Work reference subset unavailable: unsupported, older, oversized or unreadable data. Work schemas and assets were not checked.".into(),
            Self::Inconsistent => "Work reference subset found an inconsistent manifest, revision pointer or referenced document identity. Work schemas and assets were not checked.".into(),
        }
    }
}
#[derive(Debug)]
enum Issue {
    Unavailable,
    Inconsistent,
}
type Check<T> = std::result::Result<T, Issue>;
fn integer(v: &Value) -> Option<u64> {
    v.as_u64().filter(|n| *n <= 9_007_199_254_740_991)
}
fn read(
    reader: &mut Reader,
    stage: &Path,
    asset: &Asset,
    budget: &mut u64,
    limit: u64,
) -> Check<Value> {
    *budget = budget
        .checked_add(asset.bytes)
        .filter(|n| *n <= 16 * 1024 * 1024)
        .ok_or(Issue::Unavailable)?;
    if asset.bytes > limit {
        return Err(Issue::Unavailable);
    }
    let bytes = reader
        .bytes(&stage.join(&asset.destination), limit)
        .map_err(|_| Issue::Unavailable)?;
    if bytes.len() as u64 != asset.bytes || digest(&bytes) != asset.sha256 {
        return Err(Issue::Inconsistent);
    }
    serde_json::from_slice(&bytes).map_err(|_| Issue::Inconsistent)
}
fn run(reader: &mut Reader, stage: &Path, manifest: &Manifest) -> Check<Outcome> {
    let files: BTreeMap<&str, &Asset> = manifest
        .assets
        .iter()
        .map(|a| (a.path.as_str(), a))
        .collect();
    let pointers: Vec<_> = manifest
        .assets
        .iter()
        .filter(|a| {
            a.store_id == "work-documents"
                && (a.path.ends_with("/revisions.json")
                    || a.path.ends_with("/revisions.previous.json"))
        })
        .collect();
    if pointers.len() > 64 {
        return Err(Issue::Unavailable);
    }
    let mut budget = 0;
    let mut cache = BTreeMap::<String, Value>::new();
    let mut heads = BTreeMap::<String, (String, u64)>::new();
    let mut revisions = 0;
    let mut checked_assets = BTreeSet::new();
    let mut catalogs = BTreeMap::new();
    for asset in &pointers {
        let pointer = read(reader, stage, asset, &mut budget, 2 * 1024 * 1024)?;
        if pointer.get("version").and_then(integer) != Some(1) {
            return Err(Issue::Unavailable);
        }
        let owner = pointer
            .get("itemId")
            .and_then(Value::as_str)
            .filter(|s| {
                !s.trim().is_empty() && s.encode_utf16().count() <= 512 && !s.contains('\0')
            })
            .ok_or(Issue::Inconsistent)?;
        let base = asset.path.rsplit_once('/').ok_or(Issue::Inconsistent)?.0;
        if base.rsplit('/').next() != Some(digest(owner.as_bytes()).as_str()) {
            return Err(Issue::Inconsistent);
        }
        let head = pointer
            .get("head")
            .and_then(integer)
            .ok_or(Issue::Inconsistent)?;
        let history = pointer
            .get("history")
            .and_then(Value::as_array)
            .filter(|v| !v.is_empty() && v.len() <= 10_000)
            .ok_or(Issue::Inconsistent)?;
        if history.len() > 128 || revisions + history.len() > 128 {
            return Err(Issue::Unavailable);
        }
        let mut previous = None;
        for entry in history {
            let rev = entry
                .get("revision")
                .and_then(integer)
                .ok_or(Issue::Inconsistent)?;
            if previous.is_some_and(|v| rev <= v) {
                return Err(Issue::Inconsistent);
            }
            previous = Some(rev);
            let hash = entry
                .get("hash")
                .and_then(Value::as_str)
                .filter(|s| {
                    s.len() == 64
                        && s.bytes()
                            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
                })
                .ok_or(Issue::Inconsistent)?;
            let filename = format!("r{rev}-{hash}.json");
            if entry.get("file").and_then(Value::as_str) != Some(filename.as_str()) {
                return Err(Issue::Inconsistent);
            }
            let bytes = entry
                .get("bytes")
                .and_then(integer)
                .filter(|n| *n > 0 && *n <= 16 * 1024 * 1024)
                .ok_or(Issue::Inconsistent)?;
            let path = format!("{base}/snapshots/{filename}");
            let file = files.get(path.as_str()).ok_or(Issue::Inconsistent)?;
            if file.sha256 != hash || file.bytes != bytes {
                return Err(Issue::Inconsistent);
            }
            if !cache.contains_key(&path) {
                cache.insert(
                    path.clone(),
                    read(reader, stage, file, &mut budget, 16 * 1024 * 1024)?,
                );
            }
            let document = &cache[&path];
            if document.get("version").and_then(integer) != Some(2) {
                return Err(Issue::Unavailable);
            }
            if document.get("id").and_then(Value::as_str) != Some(owner)
                || document.get("revision").and_then(integer) != Some(rev)
            {
                return Err(Issue::Inconsistent);
            }
            check_assets(
                reader,
                stage,
                &files,
                &mut budget,
                &mut catalogs,
                &mut checked_assets,
                owner,
                document,
            )?;
            revisions += 1;
        }
        if previous != Some(head) {
            return Err(Issue::Inconsistent);
        }
        if asset.path.ends_with("/revisions.json") {
            heads.insert(base.into(), (owner.into(), head));
        }
    }
    let mut manifest_items = 0;
    if let Some(asset) = files.get("work/manifest.json") {
        let value = read(reader, stage, asset, &mut budget, 8 * 1024 * 1024)?;
        if value.get("version").and_then(integer) != Some(1) {
            return Err(Issue::Unavailable);
        }
        let items = value
            .get("items")
            .and_then(Value::as_array)
            .filter(|v| v.len() <= super::work_membership::MAX_WORK_ITEMS)
            .ok_or(Issue::Unavailable)?;
        let mut seen = BTreeSet::new();
        for row in items {
            let item = row.get("item").ok_or(Issue::Unavailable)?;
            if item.get("documentVersion").is_none() {
                continue;
            }
            if item.get("documentVersion").and_then(integer) != Some(2) {
                return Err(Issue::Unavailable);
            }
            let owner = item
                .get("id")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .ok_or(Issue::Inconsistent)?;
            if !seen.insert(owner) {
                return Err(Issue::Inconsistent);
            }
            let revision = item
                .get("documentRevision")
                .and_then(integer)
                .ok_or(Issue::Inconsistent)?;
            let base = format!("work/documents/{}", digest(owner.as_bytes()));
            if heads.get(&base) != Some(&(owner.to_string(), revision)) {
                return Err(Issue::Inconsistent);
            }
            manifest_items += 1;
        }
    }
    Ok(Outcome::Checked {
        pointers: pointers.len(),
        revisions,
        manifest_items,
        assets: checked_assets.len(),
    })
}

// Mirrors the original Work store's owner-scoped catalog lookup. The snapshot
// reader has already hashed and retained every original file before this call.
fn safe_id(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}
fn valid_hash(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn check_assets(
    reader: &mut Reader,
    stage: &Path,
    files: &BTreeMap<&str, &Asset>,
    budget: &mut u64,
    catalogs: &mut BTreeMap<String, Value>,
    checked: &mut BTreeSet<(String, String, String)>,
    owner: &str,
    document: &Value,
) -> Check<()> {
    let assets = document
        .get("assets")
        .and_then(Value::as_array)
        .ok_or(Issue::Unavailable)?;
    if assets.len() > 256 {
        return Err(Issue::Unavailable);
    }
    if assets.is_empty() {
        return Ok(());
    }
    if !safe_id(owner) {
        return Err(Issue::Unavailable);
    }
    let directory = format!("work/studio/assets/{owner}/assets");
    let catalog_path = format!("{directory}/catalog.json");
    if !catalogs.contains_key(&catalog_path) {
        let entry = files
            .get(catalog_path.as_str())
            .ok_or(Issue::Inconsistent)?;
        catalogs.insert(
            catalog_path.clone(),
            read(reader, stage, entry, budget, 8 * 1024 * 1024)?,
        );
    }
    let catalog = &catalogs[&catalog_path];
    if catalog.get("version").and_then(integer) != Some(1) {
        return Err(Issue::Unavailable);
    }
    let current = catalog
        .get("assets")
        .and_then(Value::as_array)
        .ok_or(Issue::Inconsistent)?;
    let empty = Vec::new();
    let history = match catalog.get("history") {
        None | Some(Value::Null) => &empty,
        Some(value) => value.as_array().ok_or(Issue::Inconsistent)?,
    };
    if current.len() > 4096 || history.len() > 4096 {
        return Err(Issue::Unavailable);
    }
    for asset in assets {
        let id = asset
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| safe_id(s))
            .ok_or(Issue::Unavailable)?;
        let hash = asset
            .get("hash")
            .and_then(Value::as_str)
            .filter(|s| valid_hash(s))
            .ok_or(Issue::Inconsistent)?;
        let key = (owner.to_owned(), id.to_owned(), hash.to_owned());
        if checked.contains(&key) {
            continue;
        }
        let record = current
            .iter()
            .chain(history)
            .find(|v| {
                v.get("id").and_then(Value::as_str) == Some(id)
                    && v.get("hash").and_then(Value::as_str) == Some(hash)
            })
            .ok_or(Issue::Inconsistent)?;
        let storage = record
            .get("storageRef")
            .and_then(Value::as_str)
            .ok_or(Issue::Inconsistent)?;
        let prefix = format!("originals/{hash}.");
        let ext = storage
            .strip_prefix(&prefix)
            .filter(|v| {
                (2..=5).contains(&v.len())
                    && v.bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
            })
            .ok_or(Issue::Inconsistent)?;
        // Original catalog validates type against its supported set, independently of extension.
        let _ = ext;
        let media = record
            .get("mediaType")
            .and_then(Value::as_str)
            .ok_or(Issue::Inconsistent)?;
        if !matches!(
            media,
            "image/png"
                | "image/jpeg"
                | "image/webp"
                | "video/mp4"
                | "video/quicktime"
                | "video/webm"
                | "video/x-matroska"
                | "audio/mpeg"
                | "audio/wav"
                | "audio/mp4"
                | "audio/ogg"
                | "audio/aac"
                | "application/vnd.openxmlformats-officedocument.presentationml.presentation"
                | "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
                | "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
                | "application/zip"
        ) {
            return Err(Issue::Unavailable);
        }
        let bytes = record
            .get("bytes")
            .and_then(integer)
            .filter(|v| *v > 0 && *v <= 2 * 1024 * 1024 * 1024)
            .ok_or(Issue::Inconsistent)?;
        let path = format!("{directory}/{storage}");
        let original = files.get(path.as_str()).ok_or(Issue::Inconsistent)?;
        if original.store_id != "work-assets" || original.bytes != bytes || original.sha256 != hash
        {
            return Err(Issue::Inconsistent);
        }
        checked.insert(key);
    }
    Ok(())
}

pub(super) fn inspect(reader: &mut Reader, stage: &Path, manifest: &Manifest) -> Outcome {
    match run(reader, stage, manifest) {
        Ok(v) => v,
        Err(Issue::Unavailable) => Outcome::Unavailable,
        Err(Issue::Inconsistent) => Outcome::Inconsistent,
    }
}
