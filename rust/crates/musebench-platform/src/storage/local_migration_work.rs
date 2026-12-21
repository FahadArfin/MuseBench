//! Build an original-owner worker request only from the authenticated held snapshot.
//! The JS worker validates the original Work schemas and canonical hashes separately.
use super::{
    digest, hash, migration_asset_bytes, valid_work_uuid, work_source_items, MigrationReview,
    Result, StorageError,
};
use crate::process::{WorkRehomeBatch, WorkRehomeItem};
use serde_json::Value;
#[path = "local_migration_work_history.rs"]
pub(super) mod history;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

pub(super) type WorkInputs = BTreeMap<String, Vec<(musebench_core::work::source_transfer::OwnedTextSource, Vec<u8>)>>;

pub(super) fn source_path(selected: &Path) -> PathBuf {
    if let Some(id) = selected.file_name().and_then(|s| s.to_str())
        .and_then(|s| s.strip_prefix("MuseBench-Work-"))
        .filter(|s| s.len() == 32 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))) {
        selected.join("stages").join(id)
    } else { selected.to_owned() }
}

/// This scope carries only public library metadata. Reject unknown fields so
/// a producer cannot smuggle a workspace path or unrelated profile data.
pub(super) fn sanitized_manifest(value: &Value) -> bool { sanitized_manifest_inner(value, false) }
pub(super) fn sanitized_manifest_v2(value: &Value) -> bool { sanitized_manifest_inner(value, true) }
fn sanitized_manifest_inner(value: &Value, allow_sources: bool) -> bool {
    fn keys(value: &Value, allowed: &[&str], required: &[&str]) -> bool {
        value.as_object().is_some_and(|o|
            o.keys().all(|k| allowed.contains(&k.as_str())) && required.iter().all(|k| o.contains_key(*k)))
    }
    if !keys(value, &["version", "items", "activeId"], &["version", "items"])
        || value["version"] != 1 { return false; }
    let Some(rows) = value["items"].as_array().filter(|r| !r.is_empty() && r.len() <= 100) else { return false; };
    let mut ids = BTreeSet::new();
    for row in rows {
        if !keys(row, &["item", "artifactUpdatedAt"], &["item"])
            || row.get("artifactUpdatedAt").is_some_and(|v| !v.is_null()
                && !v.as_str().is_some_and(musebench_core::work::document::utc_timestamp)) { return false; }
        let item = &row["item"];
        if !keys(item, &["id", "projectId", "taskId", "team", "kind", "title", "createdAt", "updatedAt", "demo", "documentVersion", "documentRevision", "sources"],
            &["id", "projectId", "taskId", "team", "kind", "title", "createdAt", "updatedAt", "demo", "sources"])
            || item["sources"].as_array().is_none_or(|s| !allow_sources && !s.is_empty()) { return false; }
        let Some(id) = item["id"].as_str() else { return false; };
        if !ids.insert(id) { return false; }
    }
    if value.get("activeId").is_some_and(|v| !v.is_null() && !v.as_str().is_some_and(|s| ids.contains(s))) { return false; }
    serde_json::to_vec(value).ok().is_some_and(|bytes| musebench_core::work::saved_library::manifest(&bytes).is_some())
}

#[cfg(test)]
#[test]
fn work_library_wrapper_requires_canonical_id() {
    let root = Path::new("MuseBench-Work-0123456789abcdef0123456789abcdef");
    assert_eq!(source_path(root), root.join("stages/0123456789abcdef0123456789abcdef"));
    let invalid = Path::new("MuseBench-Work-0123456789ABCDEF0123456789abcdef");
    assert_eq!(source_path(invalid), invalid);
}

#[cfg(test)]
#[test]
fn library_manifest_rejects_hidden_fields_and_sources() {
    let id = "11111111-1111-4111-8111-111111111111";
    let mut value = serde_json::json!({"version":1,"activeId":id,"items":[{"item":{
        "id":id,"projectId":"22222222-2222-4222-8222-222222222222",
        "taskId":"33333333-3333-4333-8333-333333333333","team":"marketing",
        "kind":"design","title":"Example","createdAt":"2026-11-01T14:00:00.000Z",
        "updatedAt":"2026-11-01T14:00:00.000Z","demo":false,"sources":[],
        "documentVersion":2,"documentRevision":0}}]});
    assert!(sanitized_manifest(&value));
    value["items"][0]["item"]["root"] = serde_json::json!("C:/private");
    assert!(!sanitized_manifest(&value));
    value["items"][0]["item"].as_object_mut().unwrap().remove("root");
    value["items"][0]["item"]["sources"] = serde_json::json!([{}]);
    assert!(!sanitized_manifest(&value));
}

const MAX_HEAD: u64 = 512 * 1024;
const MAX_POINTER: u64 = 2 * 1024 * 1024;
const MAX_TOTAL: usize = 8 * 1024 * 1024;
const MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;

fn text<'a>(value: &'a Value, key: &str) -> Result<&'a str> {
    value
        .get(key)
        .and_then(Value::as_str)
        .ok_or(StorageError("CORRUPT"))
}
fn json(bytes: &[u8]) -> Result<Value> {
    serde_json::from_slice(bytes).map_err(|_| StorageError("CORRUPT"))
}
fn held(review: &mut MigrationReview, path: &str, store: &str, limit: u64) -> Result<Vec<u8>> {
    let asset = review
        .manifest
        .assets
        .iter()
        .find(|a| a.path == path)
        .ok_or(StorageError("UNSUPPORTED"))?;
    if asset.store_id != store
        || asset.kind != "files"
        || asset.disposition != "snapshot"
        || asset.destination != format!("data/{path}")
    {
        return Err(StorageError("CORRUPT"));
    }
    migration_asset_bytes(review, path, limit)
}
fn selected_head(
    review: &mut MigrationReview,
    item_id: &str,
    kind: &str,
    title: &str,
    revision: u64,
) -> Result<Vec<u8>> {
    let directory = format!("work/documents/{}", digest(item_id.as_bytes()));
    let pointer = json(&held(
        review,
        &format!("{directory}/revisions.json"),
        "work-documents",
        MAX_POINTER,
    )?)?;
    if pointer.get("version").and_then(Value::as_u64) != Some(1)
        || pointer.get("itemId").and_then(Value::as_str) != Some(item_id)
        || pointer.get("head").and_then(Value::as_u64) != Some(revision)
    {
        return Err(StorageError("CORRUPT"));
    }
    let history = pointer
        .get("history")
        .and_then(Value::as_array)
        .filter(|a| !a.is_empty() && a.len() <= 10_000)
        .ok_or(StorageError("CORRUPT"))?;
    let mut previous = None;
    for row in history {
        let current = row
            .get("revision")
            .and_then(Value::as_u64)
            .filter(|v| *v <= MAX_SAFE_INTEGER)
            .ok_or(StorageError("CORRUPT"))?;
        if previous.is_some_and(|p| current <= p) {
            return Err(StorageError("CORRUPT"));
        }
        previous = Some(current);
    }
    if previous != Some(revision) {
        return Err(StorageError("CORRUPT"));
    }
    let entry = history.last().ok_or(StorageError("CORRUPT"))?;
    let entry_hash = text(entry, "hash")?;
    if !hash(entry_hash) || text(entry, "file")? != format!("r{revision}-{entry_hash}.json") {
        return Err(StorageError("CORRUPT"));
    }
    let size = entry
        .get("bytes")
        .and_then(Value::as_u64)
        .filter(|v| *v > 0 && *v <= MAX_HEAD)
        .ok_or(StorageError("UNSUPPORTED"))?;
    let bytes = held(
        review,
        &format!("{directory}/snapshots/r{revision}-{entry_hash}.json"),
        "work-documents",
        MAX_HEAD,
    )?;
    if bytes.len() as u64 != size || digest(&bytes) != entry_hash {
        return Err(StorageError("CORRUPT"));
    }
    let document = json(&bytes)?;
    if document.get("version").and_then(Value::as_u64) != Some(2)
        || document.get("id").and_then(Value::as_str) != Some(item_id)
        || document.get("kind").and_then(Value::as_str) != Some(kind)
        || document.get("title").and_then(Value::as_str) != Some(title)
        || document.get("revision").and_then(Value::as_u64) != Some(revision)
    {
        return Err(StorageError("CORRUPT"));
    }
    Ok(bytes)
}
pub(super) fn build_work_rehome_batch(
    review: &mut MigrationReview,
    selected_ids: &[String],
) -> Result<WorkRehomeBatch> {
    if !matches!(review.manifest.scope.as_str(), "portable-work-fixture-v1" | "portable-work-library-v1" | "portable-work-library-v2" | "portable-work-library-v3" | "portable-work-library-v4")
        || !review.manifest.issues.is_empty()
        || !review.work_references_checked
        || !hash(&review.source_hash)
        || selected_ids.is_empty()
        || selected_ids.len() > 100
    {
        return Err(StorageError("UNSUPPORTED"));
    }
    let items = work_source_items(review)?;
    let mut by_id = BTreeMap::new();
    for item in items {
        let id = text(&item, "id")?.to_owned();
        if by_id.insert(id, item).is_some() {
            return Err(StorageError("CORRUPT"));
        }
    }
    let mut seen = BTreeSet::new();
    let mut result = Vec::with_capacity(selected_ids.len());
    let mut total = 0usize;
    for selected in selected_ids {
        let item_id = selected
            .strip_prefix("work:")
            .filter(|id| valid_work_uuid(id))
            .ok_or(StorageError("INVALID"))?;
        if !seen.insert(item_id.to_owned()) {
            return Err(StorageError("INVALID"));
        }
        let item = by_id.get(item_id).ok_or(StorageError("UNSUPPORTED"))?;
        let kind = text(item, "kind")?;
        let title = text(item, "title")?;
        let team = text(item, "team")?;
        let mode = text(item, "mode")?;
        let (revision, bytes) = match mode {
            "creative" => {
                let revision = item
                    .get("revision")
                    .and_then(Value::as_u64)
                    .filter(|v| *v <= MAX_SAFE_INTEGER)
                    .ok_or(StorageError("CORRUPT"))?;
                let bytes = selected_head(review, item_id, kind, title, revision)?;
                (Some(revision), bytes)
            }
            "legacy" => {
                let bytes = held(
                    review,
                    &format!("work/artifacts/{item_id}.json"),
                    "work-documents",
                    MAX_HEAD,
                )?;
                if json(&bytes)?.get("kind").and_then(Value::as_str) != Some(kind) {
                    return Err(StorageError("CORRUPT"));
                }
                (None, bytes)
            }
            _ => return Err(StorageError("UNSUPPORTED")),
        };
        total = total
            .checked_add(bytes.len())
            .filter(|n| *n <= MAX_TOTAL)
            .ok_or(StorageError("UNSUPPORTED"))?;
        result.push(WorkRehomeItem {
            source_item_id: item_id.to_owned(),
            mode: mode.to_owned(),
            kind: kind.to_owned(),
            team: team.to_owned(),
            revision,
            source_sha256: digest(&bytes),
            bytes,
            assets: Vec::new(),
        });
    }
    review._reader.owner.verify()?;
    review._source.verify(&review._reader.owner)?;
    Ok(WorkRehomeBatch {
        source_manifest_sha256: review.source_hash.clone(),
        items: result,
    })
}

// Read only envelope-listed files, then bind every byte to an exact source row.
pub(super) fn validated_inputs(review: &mut MigrationReview, manifest: &Value) -> Result<std::sync::Arc<WorkInputs>> {
    if !sanitized_manifest_v2(manifest) { return Err(StorageError("CORRUPT")); }
    // The source owner and read-only file handles remain held for this entire
    // review. Reuse the validated payloads instead of charging the complete
    // input set again for every individual Work choice.
    review._reader.owner.verify()?;
    review._source.verify(&review._reader.owner)?;
    let binding=digest(&serde_json::to_vec(manifest).map_err(|_|StorageError("CORRUPT"))?);
    if let Some((previous,cached))=&review.validated_work_inputs {
        if previous!=&binding {return Err(StorageError("CORRUPT"));}
        return Ok(std::sync::Arc::clone(cached));
    }
    let mut paths = BTreeMap::new();
    let mut total = 0usize;
    let assets: Vec<_> = review.manifest.assets.iter().filter(|a| a.store_id == "work-inputs").cloned().collect();
    for asset in assets {
        if !asset.path.starts_with("work-inputs/") || asset.kind != "files" || asset.disposition != "snapshot"
            || asset.destination != format!("data/{}", asset.path) { return Err(StorageError("CORRUPT")); }
        let asset_bytes = usize::try_from(asset.bytes).map_err(|_| StorageError("UNSUPPORTED"))?;
        total = total.checked_add(asset_bytes).filter(|n| *n <= 16 * 1024 * 1024).ok_or(StorageError("UNSUPPORTED"))?;
        let bytes = migration_asset_bytes(review, &asset.path, 2 * 1024 * 1024)?;
        if paths.insert(asset.path, bytes).is_some() { return Err(StorageError("CORRUPT")); }
    }
    let version = match review.manifest.scope.as_str() {
        "portable-work-library-v4" => 4,
        "portable-work-library-v3" => 3,
        _ => 2,
    };
    let inputs=bind_inputs_for_scope(manifest, paths, version)?;
    review._reader.owner.verify()?;
    review._source.verify(&review._reader.owner)?;
    let inputs = std::sync::Arc::new(inputs);
    review.validated_work_inputs = Some((binding, std::sync::Arc::clone(&inputs)));
    Ok(inputs)
}

#[cfg(test)]
fn bind_inputs(manifest: &Value, mut paths: BTreeMap<String, Vec<u8>>) -> Result<BTreeMap<String, Vec<(musebench_core::work::source_transfer::OwnedTextSource, Vec<u8>)>>> {
    bind_inputs_for_scope(manifest,std::mem::take(&mut paths),2)
}
fn bind_inputs_for_scope(manifest: &Value, mut paths: BTreeMap<String, Vec<u8>>, version:u8) -> Result<BTreeMap<String, Vec<(musebench_core::work::source_transfer::OwnedTextSource, Vec<u8>)>>> {
    if !sanitized_manifest_v2(manifest) { return Err(StorageError("CORRUPT")); }
    let mut result = BTreeMap::new();
    for row in manifest["items"].as_array().ok_or(StorageError("CORRUPT"))? {
        let item = &row["item"];
        let id = text(item, "id")?;
        let prefix = format!("work-inputs/{id}/");
        let files: BTreeMap<String, Vec<u8>> = paths.range(prefix.clone()..).take_while(|(k,_)| k.starts_with(&prefix))
            .map(|(k,v)|(k.clone(),v.clone())).collect();
        let sources = match version {
            4 => musebench_core::work::source_transfer::validate_owned_sources_v4(id, &item["sources"], &files,crate::image_media::valid_owned_work_input_image),
            3 => musebench_core::work::source_transfer::validate_owned_sources_v3(id, &item["sources"], &files,crate::image_media::valid_owned_work_input_image),
            2 => musebench_core::work::source_transfer::validate_owned_sources(id, &item["sources"], &files),
            _ => None,
        }.ok_or(StorageError("CORRUPT"))?;
        let mut bound = Vec::new();
        for source in sources {
            let bytes = paths.remove(&source.export_path).ok_or(StorageError("CORRUPT"))?;
            bound.push((source, bytes));
        }
        result.insert(id.to_owned(), bound);
    }
    if !paths.is_empty() { return Err(StorageError("CORRUPT")); }
    Ok(result)
}

#[cfg(test)]
#[test]
fn v4_work_inputs_accept_static_webp_only_after_versioned_validation() {
    use std::io::Cursor;
    let id="11111111-1111-4111-8111-111111111111";
    let sid="44444444-4444-4444-8444-444444444444";
    let mut output=Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(2,2).write_to(&mut output,image::ImageFormat::WebP).unwrap();
    let bytes=output.into_inner();
    let manifest=serde_json::json!({"version":1,"items":[{"item":{
        "id":id,"projectId":"22222222-2222-4222-8222-222222222222",
        "taskId":"33333333-3333-4333-8333-333333333333","team":"analytics","kind":"document",
        "title":"Test","createdAt":"2026-11-01T14:00:00.000Z","updatedAt":"2026-11-01T14:00:00.000Z",
        "demo":false,"sources":[{"id":sid,"name":"image.webp","path":"inputs/image.webp","bytes":bytes.len(),"addedAt":"2026-11-01T14:00:00.000Z"}]}}]});
    let key=format!("work-inputs/{id}/{sid}.webp");
    let files=BTreeMap::from([(key.clone(),bytes.clone())]);
    assert!(bind_inputs_for_scope(&manifest,files.clone(),2).is_err());
    assert!(bind_inputs_for_scope(&manifest,files.clone(),3).is_err());
    assert_eq!(bind_inputs_for_scope(&manifest,files,4).unwrap()[id][0].1,bytes);
    let mut corrupt=bytes; corrupt[12..].fill(0);
    assert!(bind_inputs_for_scope(&manifest,BTreeMap::from([(key,corrupt)]),4).is_err());
}

#[cfg(test)]
#[test]
fn v3_inputs_require_matching_decodable_raster_and_keep_v2_text_only() {
    use std::io::Cursor;
    let id="11111111-1111-4111-8111-111111111111";
    let sid="44444444-4444-4444-8444-444444444444";
    let mut png=Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(2,2).write_to(&mut png,image::ImageFormat::Png).unwrap();
    let bytes=png.into_inner();
    let manifest=serde_json::json!({"version":1,"items":[{"item":{
        "id":id,"projectId":"22222222-2222-4222-8222-222222222222",
        "taskId":"33333333-3333-4333-8333-333333333333","team":"analytics","kind":"document",
        "title":"Test","createdAt":"2026-11-01T14:00:00.000Z","updatedAt":"2026-11-01T14:00:00.000Z",
        "demo":false,"sources":[{"id":sid,"name":"image.png","path":"inputs/image.png","bytes":bytes.len(),"addedAt":"2026-11-01T14:00:00.000Z"}]}}]});
    let key=format!("work-inputs/{id}/{sid}.png");
    let mut files=BTreeMap::new();files.insert(key.clone(),bytes.clone());
    assert!(bind_inputs_for_scope(&manifest,files.clone(),2).is_err());
    let bound=bind_inputs_for_scope(&manifest,files.clone(),3).unwrap();
    assert_eq!(bound[id][0].1,bytes);
    let mut corrupt=bytes.clone();corrupt[8..].fill(0);
    files.insert(key,corrupt);
    assert!(bind_inputs_for_scope(&manifest,files,3).is_err());
}

#[cfg(test)]
#[test]
fn v2_source_binding_rejects_missing_extra_and_wrong_bytes() {
    let id = "11111111-1111-4111-8111-111111111111";
    let sid = "44444444-4444-4444-8444-444444444444";
    let manifest = serde_json::json!({"version":1,"items":[{"item":{
        "id":id,"projectId":"22222222-2222-4222-8222-222222222222",
        "taskId":"33333333-3333-4333-8333-333333333333","team":"marketing",
        "kind":"design","title":"Example","createdAt":"2026-11-01T14:00:00.000Z",
        "updatedAt":"2026-11-01T14:00:00.000Z","demo":false,"documentVersion":2,"documentRevision":0,
        "sources":[{"id":sid,"name":"notes.txt","path":"inputs/notes.txt","bytes":3,"addedAt":"2026-11-01T14:00:00.000Z"}]}}]});
    let key = format!("work-inputs/{id}/{sid}.txt");
    let files = BTreeMap::from([(key.clone(), b"abc".to_vec())]);
    assert!(bind_inputs(&manifest, files.clone()).is_ok());
    assert!(bind_inputs(&manifest, BTreeMap::new()).is_err());
    let mut extra = files.clone(); extra.insert(format!("work-inputs/{id}/extra.txt"), vec![]);
    assert!(bind_inputs(&manifest, extra).is_err());
    let mut wrong = files.clone(); wrong.insert(key.clone(), b"ab".to_vec());
    assert!(bind_inputs(&manifest, wrong).is_err());
    let mut hidden = manifest.clone(); hidden["items"][0]["item"]["sources"][0]["extra"] = serde_json::json!(true);
    assert!(bind_inputs(&hidden, files).is_err());
    let mut empty = manifest.clone(); empty["items"][0]["item"]["sources"][0]["bytes"] = serde_json::json!(0);
    assert!(bind_inputs(&empty, BTreeMap::from([(key, Vec::new())])).is_ok());
}
