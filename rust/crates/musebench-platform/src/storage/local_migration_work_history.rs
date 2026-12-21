use super::*;
use musebench_core::work::{document::utc_timestamp, saved_library, validate_work_document};
use std::collections::{BTreeMap, BTreeSet};

pub(in super::super) struct Version {
    pub document: Value,
    pub source_hash: String,
}
pub(in super::super) struct ManagedAsset {
    pub record: Value,
    pub payload: Vec<u8>,
    pub thumbnail: Option<Vec<u8>>,
    pub current: bool,
    pub catalog_index: usize,
    pub relinked_history: Option<(usize, Value)>,
}
impl ManagedAsset {
    pub(in super::super) fn records(&self) -> impl Iterator<Item = &Value> {
        std::iter::once(&self.record).chain(self.relinked_history.iter().map(|(_, row)| row))
    }
}
pub(in super::super) struct WorkHistory {
    pub current: Value,
    pub previous: Option<Value>,
    pub versions: BTreeMap<u64, Version>,
    pub assets: BTreeMap<(String, String), ManagedAsset>,
    pub library: Value,
}
pub(in super::super) struct WorkSelection {
    pub input_version: u8,
    pub manifest: saved_library::WorkManifest,
    pub sources: BTreeMap<String, Vec<(musebench_core::work::source_transfer::OwnedTextSource, Vec<u8>)>>,
    pub artifact_dates: BTreeMap<String, String>,
    pub histories: BTreeMap<String, WorkHistory>,
}
impl WorkSelection {
    pub(in super::super) fn get(&self, id: &str) -> Option<&WorkHistory> {
        self.histories.get(id)
    }
}
const LIMIT: StorageError = StorageError("UNSUPPORTED");
const INVALID: StorageError = StorageError("CORRUPT");
const TOTAL: usize = 48 * 1024 * 1024;
fn charge(total: &mut usize, n: usize) -> Result<()> {
    *total = total.checked_add(n).filter(|n| *n <= TOTAL).ok_or(LIMIT)?;
    Ok(())
}
pub(in super::super) fn load(
    review: &mut MigrationReview,
    batch: &WorkRehomeBatch,
) -> Result<WorkSelection> {
    let mut out = BTreeMap::new();
    let mut total = 0;
    let source = held(review, "work/manifest.json", "work-documents", 1024 * 1024)?;
    let manifest = saved_library::manifest(&source).ok_or(INVALID)?;
    let sources = if matches!(review.manifest.scope.as_str(), "portable-work-library-v2" | "portable-work-library-v3" | "portable-work-library-v4") {
        let strict = musebench_core::work::source_transfer::parse_unique_json(&source).ok_or(INVALID)?;
        let all = super::validated_inputs(review, &strict)?;
        batch.items.iter().filter_map(|item| {
            let id = &item.source_item_id;
            all.get(id).map(|inputs| (id.clone(), inputs.clone()))
        }).collect()
    } else { BTreeMap::new() };
    // The library row and its cached artifact have distinct clocks. Retain only
    // valid display dates here, never source paths, prompts or controller state.
    let mut artifact_dates = BTreeMap::new();
    if batch.items.iter().any(|item| item.mode == "legacy") {
        let raw = json(&source)?;
        for row in raw["items"].as_array().ok_or(INVALID)? {
            if let Some(date) = row["artifactUpdatedAt"]
                .as_str()
                .filter(|date| utc_timestamp(date))
            {
                artifact_dates.insert(text(&row["item"], "id")?.to_owned(), date.to_owned());
            }
        }
    }
    for item in batch.items.iter().filter(|i| i.mode == "creative") {
        let dir = format!("work/documents/{}", digest(item.source_item_id.as_bytes()));
        let load_pointer = |review: &mut MigrationReview, leaf: &str| -> Result<Value> {
            let bytes = held(
                review,
                &format!("{dir}/{leaf}"),
                "work-documents",
                MAX_POINTER,
            )?;
            saved_library::head(&bytes, &item.source_item_id).ok_or(INVALID)?;
            json(&bytes)
        };
        let current = load_pointer(review, "revisions.json")?;
        if current["head"].as_u64() != item.revision {
            return Err(INVALID);
        }
        let previous = if review
            .manifest
            .assets
            .iter()
            .any(|a| a.path == format!("{dir}/revisions.previous.json"))
        {
            Some(load_pointer(review, "revisions.previous.json")?)
        } else {
            None
        };
        let mut versions: BTreeMap<u64, Version> = BTreeMap::new();
        let mut wanted = BTreeSet::new();
        for pointer in [&current].into_iter().chain(previous.as_ref()) {
            for entry in pointer["history"].as_array().ok_or(INVALID)? {
                let revision = entry["revision"].as_u64().ok_or(INVALID)?;
                let source_hash = text(entry, "hash")?;
                if let Some(v) = versions.get(&revision) {
                    if v.source_hash != source_hash {
                        return Err(INVALID);
                    }
                    continue;
                }
                if versions.len() >= 128 {
                    return Err(LIMIT);
                }
                let bytes = held(
                    review,
                    &format!("{dir}/snapshots/{}", text(entry, "file")?),
                    "work-documents",
                    MAX_HEAD,
                )?;
                charge(&mut total, bytes.len())?;
                if digest(&bytes) != source_hash || entry["bytes"] != bytes.len() as u64 {
                    return Err(INVALID);
                }
                let doc = validate_work_document(&json(&bytes)?).map_err(|_| INVALID)?;
                if doc["id"] != item.source_item_id
                    || doc["kind"] != item.kind
                    || doc["revision"] != revision
                    || doc["title"] != entry["title"]
                    || revision == item.revision.ok_or(INVALID)?
                        && item.source_sha256 != source_hash
                {
                    return Err(INVALID);
                }
                for asset in doc["assets"].as_array().ok_or(INVALID)? {
                    wanted.insert((
                        text(asset, "id")?.to_owned(),
                        text(asset, "hash")?.to_owned(),
                    ));
                }
                versions.insert(
                    revision,
                    Version {
                        document: doc,
                        source_hash: source_hash.into(),
                    },
                );
            }
        }
        let base = format!("work/studio/assets/{}/assets", item.source_item_id);
        let mut assets: BTreeMap<_, ManagedAsset> = BTreeMap::new();
        let mut live_ids = BTreeSet::new();
        let mut record_count = 0;
        let mut library = serde_json::json!({});
        if !wanted.is_empty()
            || review
                .manifest
                .assets
                .iter()
                .any(|a| a.path == format!("{base}/catalog.json"))
        {
            let c = json(&held(
                review,
                &format!("{base}/catalog.json"),
                "work-assets",
                8 * 1024 * 1024,
            )?)?;
            if c["version"] != 1
                || c.as_object().is_none_or(|fields| {
                    fields.keys().any(|key| {
                        !matches!(key.as_str(), "version" | "assets" | "history" | "library")
                    })
                })
            {
                return Err(INVALID);
            }
            library = c
                .get("library")
                .filter(|value| !value.is_null())
                .cloned()
                .unwrap_or_else(|| serde_json::json!({}));
            if !library.is_object() {
                return Err(INVALID);
            }
            for (kind, live) in [("assets", true), ("history", false)] {
                let entries = match c.get(kind) {
                    None | Some(Value::Null) if !live => continue,
                    Some(v) => v.as_array().ok_or(INVALID)?,
                    _ => return Err(INVALID),
                };
                for (catalog_index, asset) in entries.iter().enumerate() {
                    let key = (
                        text(asset, "id")?.to_string(),
                        text(asset, "hash")?.to_string(),
                    );
                    if key.0.is_empty()
                        || key.0.len() > 128
                        || !key
                            .0
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
                    {
                        return Err(INVALID);
                    }
                    record_count += 1;
                    if record_count > 256 {
                        return Err(LIMIT);
                    }
                    if !hash(&key.1) || live && !live_ids.insert(key.0.clone()) {
                        return Err(INVALID);
                    }
                    // Relinking A -> B -> A keeps the first A in history. Its
                    // display name and provenance may differ from the live A,
                    // but both must point to the same verified managed file.
                    if let Some(existing) = assets.get_mut(&key) {
                        if live
                            || !existing.current
                            || existing.relinked_history.is_some()
                            || ["storageRef", "mediaType", "bytes"]
                                .iter()
                                .any(|field| asset.get(*field) != existing.record.get(*field))
                        {
                            return Err(INVALID);
                        }
                        existing.relinked_history = Some((catalog_index, asset.clone()));
                        continue;
                    }
                    let storage = text(asset, "storageRef")?;
                    let ext = storage
                        .strip_prefix(&format!("originals/{}.", key.1))
                        .ok_or(INVALID)?;
                    if !valid_media(text(asset, "mediaType")?, ext) {
                        return Err(LIMIT);
                    }
                    let payload = held(
                        review,
                        &format!("{base}/{storage}"),
                        "work-assets",
                        8 * 1024 * 1024,
                    )?;
                    charge(&mut total, payload.len())?;
                    if payload.is_empty()
                        || digest(&payload) != key.1
                        || asset["bytes"] != payload.len() as u64
                    {
                        return Err(INVALID);
                    }
                    let name = format!("{base}/thumbnails/{}.png", key.1);
                    let thumbnail = if review.manifest.assets.iter().any(|a| a.path == name) {
                        let b = held(review, &name, "work-assets", 2 * 1024 * 1024)?;
                        charge(&mut total, b.len())?;
                        if !b.starts_with(b"\x89PNG\r\n\x1a\n") {
                            return Err(INVALID);
                        }
                        Some(b)
                    } else {
                        None
                    };
                    assets.insert(
                        key,
                        ManagedAsset {
                            record: asset.clone(),
                            payload,
                            thumbnail,
                            current: live,
                            catalog_index,
                            relinked_history: None,
                        },
                    );
                }
            }
            if wanted.iter().any(|key| !assets.contains_key(key))
                || library
                    .as_object()
                    .ok_or(INVALID)?
                    .keys()
                    .any(|id| !assets.keys().any(|(asset, _)| asset == id))
            {
                return Err(INVALID);
            }
            for v in versions.values() {
                for asset in v.document["assets"].as_array().ok_or(INVALID)? {
                    let managed = assets
                        .get(&(text(asset, "id")?.into(), text(asset, "hash")?.into()))
                        .ok_or(INVALID)?;
                    let fields = [
                        "id",
                        "hash",
                        "mediaType",
                        "bytes",
                        "storageRef",
                        "origin",
                        "width",
                        "height",
                        "duration",
                    ];
                    if !managed.records().any(|record| {
                        fields.iter().all(|key| asset.get(*key) == record.get(*key))
                    }) {
                        return Err(INVALID);
                    }
                }
            }
        }
        out.insert(
            item.source_item_id.clone(),
            WorkHistory {
                current,
                previous,
                versions,
                assets,
                library,
            },
        );
    }
    Ok(WorkSelection {
        input_version: match review.manifest.scope.as_str() {
            "portable-work-library-v4" => 4,
            "portable-work-library-v3" => 3,
            _ => 2,
        },
        sources,
        manifest,
        artifact_dates,
        histories: out,
    })
}
pub(in super::super) fn valid_media(media: &str, ext: &str) -> bool {
    matches!(
        (media, ext),
        ("image/png", "png")
            | ("image/jpeg", "jpg" | "jpeg")
            | ("image/webp", "webp")
            | ("video/mp4", "mp4")
            | ("video/quicktime", "mov")
            | ("video/webm", "webm")
            | ("video/x-matroska", "mkv")
            | ("audio/mpeg", "mp3")
            | ("audio/wav", "wav")
            | ("audio/mp4", "m4a")
            | ("audio/ogg", "ogg")
            | ("audio/aac", "aac")
            | (
                "application/vnd.openxmlformats-officedocument.presentationml.presentation",
                "pptx"
            )
            | (
                "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
                "docx"
            )
            | (
                "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
                "xlsx"
            )
            | ("application/zip", "zip")
    )
}
