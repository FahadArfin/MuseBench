//! Prepare an originally formatted detached Work library wholly in memory.
//! Only snapshot-owned bytes can reach this adapter. Publication and recovery
//! use the same per-file identity, digest and no-clobber intents as Code and Sites.
#[path = "local_migration_work_history_publish.rs"]
mod versions;
use super::local_migration_work::history::WorkSelection;
use super::{digest, MigrationDestination, MigrationOutputFile, Result, StorageError};
use crate::{
    ordinary_profile::{
        migration_work_id, migration_work_time, MigrationWorkController, OrdinaryWorkLibrary,
    },
    process::{WorkRehomeBatch, WorkRehomeItem},
};
use musebench_core::work::{json::js_stringify, legacy_artifact::Artifact, validate_work_document};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::{Duration, Instant},
};

pub(super) struct NativeWorkOutputs {
    pub files: Vec<MigrationOutputFile>,
    pub items: Vec<Value>,
}

const INVALID: StorageError = StorageError("CORRUPT");
const LIMITED: StorageError = StorageError("UNSUPPORTED");

fn fresh() -> Result<String> {
    migration_work_id().map_err(|_| StorageError("IO"))
}

fn encoded(value: &Value) -> Result<Vec<u8>> {
    js_stringify(value)
        .map(String::into_bytes)
        .map_err(|_| INVALID)
}

fn string<'a>(value: &'a Value, field: &str) -> Result<&'a str> {
    value[field].as_str().ok_or(INVALID)
}

struct OutputFiles {
    rows: BTreeMap<(&'static str, String), Vec<u8>>,
    total: usize,
}
impl OutputFiles {
    fn put(&mut self, root: &'static str, path: String, bytes: Vec<u8>) -> Result<()> {
        use std::collections::btree_map::Entry;
        if bytes.len() > 16 * 1024 * 1024 {
            return Err(LIMITED);
        }
        match self.rows.entry((root, path)) {
            Entry::Occupied(row) => {
                if row.get() != &bytes {
                    return Err(INVALID);
                }
            }
            Entry::Vacant(row) => {
                self.total = self
                    .total
                    .checked_add(bytes.len())
                    .filter(|n| *n <= 64 * 1024 * 1024)
                    .ok_or(LIMITED)?;
                row.insert(bytes);
            }
        }
        if self.rows.len() > 2048 {
            return Err(LIMITED);
        }
        Ok(())
    }
}

fn library_record(
    selection: &WorkSelection,
    row: &WorkRehomeItem,
    ids: &versions::IdMap,
    head: Option<(String, String)>,
) -> Result<Value> {
    let original = selection
        .manifest
        .items
        .iter()
        .find(|item| item.id == row.source_item_id)
        .ok_or(INVALID)?;
    if original.kind != row.kind
        || original.team != row.team
        || original.document_revision != row.revision
        || head.is_some() != row.revision.is_some()
    {
        return Err(INVALID);
    }
    // A legacy artifact's internal heading can differ from the user's library
    // title. Only creative items take their title and time from the saved head.
    let (title, updated) =
        head.unwrap_or_else(|| (original.title.clone(), original.updated_at.clone()));
    let mut entry = json!({"id":ids.item,"title":title,"team":row.team,"kind":row.kind,
        "projectId":ids.project,"taskId":ids.task,"createdAt":original.created_at,
        "updatedAt":updated,"sources":[],"demo":original.demo});
    if let Some(sources) = selection.sources.get(&row.source_item_id) {
        entry["sources"] = Value::Array(sources.iter().map(|(source, _)| json!({
            "id":source.id,"name":source.name,"path":source.path,"bytes":source.bytes,"addedAt":source.added_at
        })).collect());
    }
    let artifact_date = if let Some(revision) = row.revision {
        entry["documentVersion"] = json!(2);
        entry["documentRevision"] = json!(revision);
        Value::Null
    } else {
        json!(selection.artifact_dates.get(&row.source_item_id))
    };
    Ok(json!({"item":entry,"prompts":{},"artifactUpdatedAt":artifact_date}))
}

pub(super) fn prepare(
    destination: &MigrationDestination,
    batch: &WorkRehomeBatch,
    selection: &WorkSelection,
    package_origin: Option<&Value>,
) -> Result<NativeWorkOutputs> {
    let (_, projects) = destination
        .work_rehome_paths()
        .map_err(|_| StorageError("PATH_UNSAFE"))?;
    let base = format!(r"{projects}\musebench-native-workspaces");
    let db = MigrationWorkController::new(base).map_err(|_| INVALID)?;
    let mut files = OutputFiles {
        rows: BTreeMap::new(),
        total: 0,
    };
    let mut items = Vec::new();
    let mut manifest = json!({"version":1,"items":[]});
    let histories = &selection.histories;
    let selected: BTreeSet<_> = batch.items.iter().map(|item| item.source_item_id.as_str()).collect();
    if selected.len() != batch.items.len() || selection.sources.keys().any(|id| !selected.contains(id.as_str())) {
        return Err(INVALID);
    }
    let mapped = versions::allocate(batch, histories, package_origin)?;
    let active = selection
        .manifest
        .active
        .as_ref()
        .and_then(|(id, _)| mapped.get(id))
        .or_else(|| {
            batch
                .items
                .last()
                .and_then(|row| mapped.get(&row.source_item_id))
        })
        .ok_or(INVALID)?;
    manifest["activeId"] = json!(active.item);
    let mut registrations = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(60);
    for row in &batch.items {
        if Instant::now() > deadline {
            return Err(StorageError("BUSY"));
        }
        if digest(&row.bytes) != row.source_sha256 {
            return Err(INVALID);
        }
        let ids = mapped.get(&row.source_item_id).ok_or(INVALID)?;
        let (item, project, task, at) = (&ids.item, &ids.project, &ids.task, migration_work_time());
        let mut before =
            json!({"type":row.mode,"itemId":row.source_item_id,"kind":row.kind,"team":row.team});
        if let Some(origin) = package_origin {
            if origin["snapshotItemId"] != row.source_item_id {
                return Err(INVALID);
            }
            before["package"] = origin.clone();
        }
        let mut after = json!({"sourceItemId":row.source_item_id,"itemId":item,"projectId":project,"taskId":task});
        let workspace = format!("musebench-native-workspaces/work-{item}");
        let package =
            encoded(&json!({"name":format!("musebench-work-{item}"),"private":true,"scripts":{}}))?;
        if let Some(sources) = selection.sources.get(&row.source_item_id) {
            let descriptors = Value::Array(sources.iter().map(|(source, _)| json!({
                "id":source.id,"name":source.name,"path":source.path,"bytes":source.bytes,"addedAt":source.added_at
            })).collect());
            let payloads: BTreeMap<String, Vec<u8>> = sources.iter().map(|(source, bytes)|
                (source.export_path.clone(), bytes.clone())).collect();
            let validated = match selection.input_version {
                4 => musebench_core::work::source_transfer::validate_owned_sources_v4(&row.source_item_id, &descriptors, &payloads, crate::image_media::valid_owned_work_input_image),
                3 => musebench_core::work::source_transfer::validate_owned_sources_v3(&row.source_item_id, &descriptors, &payloads, crate::image_media::valid_owned_work_input_image),
                2 => musebench_core::work::source_transfer::validate_owned_sources(&row.source_item_id, &descriptors, &payloads),
                _ => None,
            }.ok_or(INVALID)?;
            if validated.len() != sources.len() { return Err(INVALID); }
            // Windows names are case-insensitive. Even equal payloads must not
            // alias another source descriptor in the new workspace.
            let mut paths = BTreeSet::new();
            for source in validated {
                if !paths.insert(source.path.to_ascii_lowercase()) { return Err(INVALID); }
                let bytes = payloads.get(&source.export_path).ok_or(INVALID)?;
                files.put("new-projects", format!("{workspace}/{}", source.path), bytes.clone())?;
            }
        }
        let legacy = row.mode == "legacy";
        let head = if legacy {
            if !row.assets.is_empty() || row.revision.is_some() {
                return Err(INVALID);
            }
            let artifact = Artifact::from_bytes(&row.bytes).map_err(|_| INVALID)?;
            let normalized = artifact.value();
            if normalized["kind"] != row.kind {
                return Err(INVALID);
            }
            let content = encoded(&normalized)?;
            if content.len() > 512 * 1024 {
                return Err(LIMITED);
            }
            let hash = digest(&content);
            before["artifactSha256"] = json!(hash);
            after["artifactSha256"] = json!(hash);
            files.put(
                "data",
                format!("work/artifacts/{item}.json"),
                content.clone(),
            )?;
            files.put(
                "new-projects",
                format!("{workspace}/work-artifact.json"),
                content,
            )?;
            None
        } else {
            Some(versions::publish(
                row, &mapped, histories, &mut files, &mut before, &mut after,
            )?)
        };
        manifest["items"]
            .as_array_mut()
            .ok_or(INVALID)?
            .push(library_record(selection, row, ids, head)?);
        registrations.push((ids, package.clone(), at, legacy));
        files.put(
            "data",
            format!("work/controller/source-objects/{}", digest(&package)),
            package.clone(),
        )?;
        files.put("new-projects", format!("{workspace}/package.json"), package)?;
        let mut receipt = json!({"source":before,"output":after,"sourceSha256":row.source_sha256});
        if let Some(sources) = selection.sources.get(&row.source_item_id).filter(|rows| !rows.is_empty()) {
            receipt["inputs"] = Value::Array(sources.iter().map(|(source, _)| json!({
                "id":source.id,"path":source.path,"sha256":source.sha256,"bytes":source.bytes
            })).collect());
        }
        items.push(receipt);
    }
    // Each controller insert selects its own task. Insert the active owner last
    // without changing the receipt order bound to the user's selection.
    registrations.sort_by_key(|(ids, _, _, _)| ids.item == active.item);
    for (ids, package, at, legacy) in registrations {
        if Instant::now() > deadline {
            return Err(StorageError("BUSY"));
        }
        db.insert(&ids.item, &ids.project, &ids.task, &package, &at, legacy)
            .map_err(|_| INVALID)?;
    }
    files.put(
        "data",
        "work/controller/musebench.sqlite".into(),
        db.finish().map_err(|_| INVALID)?,
    )?;
    let bytes = encoded(&manifest)?;
    let validated = musebench_core::work::saved_library::manifest(&bytes).ok_or(INVALID)?;
    if validated.active != Some((active.item.clone(), active.project.clone())) {
        return Err(INVALID);
    }
    files.put("data", "work/manifest.json".into(), bytes)?;
    let files = files
        .rows
        .into_iter()
        .map(|((root, destination), bytes)| MigrationOutputFile {
            root,
            destination,
            sha256: digest(&bytes),
            bytes,
        })
        .collect();
    Ok(NativeWorkOutputs { files, items })
}

pub(super) fn reopen(destination: &MigrationDestination, items: &[Value]) -> Result<()> {
    let mut library = OrdinaryWorkLibrary::from_roots(destination.clone());
    let mut page = library.list("", None, None).map_err(|_| INVALID)?;
    let mut confirmed = BTreeSet::new();
    loop {
        for row in page.items {
            let record = items
                .iter()
                .find(|entry| entry["output"]["itemId"] == row.id)
                .ok_or(INVALID)?;
            if !confirmed.insert(row.id.clone())
                || record["output"]["projectId"] != row.project_id
                || row.kind != record["source"]["kind"]
                || row.team != record["source"]["team"]
            {
                return Err(INVALID);
            }
            let output = &record["output"];
            if record["source"]["type"] == "legacy" {
                let saved = library.legacy_artifact(&row.id).map_err(|_| INVALID)?;
                if digest(&encoded(saved.value())?) != output["artifactSha256"] {
                    return Err(INVALID);
                }
            } else {
                if row.document_revision != output["revision"].as_u64() {
                    return Err(INVALID);
                }
                library
                    .verify_migrated_history(&row.id, output)
                    .map_err(|_| INVALID)?;
            }
        }
        if let Some(cursor) = page.next_cursor {
            page = library.list("", None, Some(&cursor)).map_err(|_| INVALID)?;
        } else {
            break;
        }
    }
    if confirmed.len() != items.len() {
        return Err(INVALID);
    }
    Ok(())
}
