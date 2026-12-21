use super::super::local_migration_work::history::WorkHistory;
use super::*;

pub(super) struct IdMap {
    pub item: String,
    pub project: String,
    pub task: String,
    pub assets: BTreeMap<String, String>,
}
fn new_id(used: &mut BTreeSet<String>) -> Result<String> {
    let id = fresh()?;
    if !used.insert(id.clone()) {
        return Err(StorageError("CONFLICT"));
    }
    Ok(id)
}
pub(super) fn allocate(
    batch: &WorkRehomeBatch,
    histories: &BTreeMap<String, WorkHistory>,
    package_origin: Option<&Value>,
) -> Result<BTreeMap<String, IdMap>> {
    let mut used: BTreeSet<String> = batch
        .items
        .iter()
        .map(|r| r.source_item_id.clone())
        .collect();
    if let Some(package) = package_origin {
        used.insert(string(package, "itemId")?.to_owned());
        for asset in package["assets"].as_array().ok_or(INVALID)? {
            used.insert(string(asset, "assetId")?.to_owned());
        }
    }
    for history in histories.values() {
        used.extend(history.assets.keys().map(|(id, _)| id.clone()));
    }
    let mut map = BTreeMap::new();
    for row in &batch.items {
        let mut assets = BTreeMap::new();
        if let Some(history) = histories.get(&row.source_item_id) {
            for (id, _) in history.assets.keys() {
                if !assets.contains_key(id) {
                    assets.insert(id.clone(), new_id(&mut used)?);
                }
            }
        }
        map.insert(
            row.source_item_id.clone(),
            IdMap {
                item: new_id(&mut used)?,
                project: new_id(&mut used)?,
                task: new_id(&mut used)?,
                assets,
            },
        );
    }
    Ok(map)
}
fn remap_refs(value: &mut Value, ids: &BTreeMap<String, String>, depth: usize) -> Result<()> {
    if depth > 64 {
        return Err(LIMITED);
    }
    match value {
        Value::Object(obj) => {
            for (key, child) in obj {
                if key == "assetId" || key.ends_with("AssetId") {
                    let id = child.as_str().and_then(|s| ids.get(s)).ok_or(LIMITED)?;
                    *child = json!(id);
                } else if key.ends_with("AssetIds") {
                    for id in child.as_array_mut().ok_or(INVALID)? {
                        *id = json!(id.as_str().and_then(|id| ids.get(id)).ok_or(LIMITED)?);
                    }
                } else {
                    remap_refs(child, ids, depth + 1)?;
                }
            }
        }
        Value::Array(rows) => {
            for row in rows {
                remap_refs(row, ids, depth + 1)?;
            }
        }
        _ => {}
    }
    Ok(())
}
fn mapped_asset(
    mut asset: Value,
    ids: &IdMap,
    all: &BTreeMap<String, IdMap>,
    histories: &BTreeMap<String, WorkHistory>,
) -> Result<Value> {
    let id = ids.assets.get(string(&asset, "id")?).ok_or(INVALID)?;
    asset["id"] = json!(id);
    if asset["origin"].is_object() {
        let origin = &mut asset["origin"];
        let source = string(origin, "sourceItemId")?.to_owned();
        let revision = origin["sourceRevision"].as_u64().ok_or(INVALID)?;
        let history = histories.get(&source).ok_or(LIMITED)?;
        let version = history.versions.get(&revision).ok_or(LIMITED)?;
        let source_ids = all.get(&source).ok_or(LIMITED)?;
        let available = version.document["assets"].as_array().ok_or(INVALID)?;
        if !origin["referenceAssetIds"].as_array().is_some_and(|ids| {
            ids.iter()
                .all(|id| available.iter().any(|a| a["id"] == *id))
        }) {
            return Err(LIMITED);
        }
        origin["sourceItemId"] = json!(source_ids.item);
        remap_refs(origin, &source_ids.assets, 0)?;
    }
    Ok(asset)
}
// Rebind only paragraph identities proven to belong to this revision's
// unique retained Word original. The original digest and split UUID stay fixed.
fn rebind_word_layout(doc:&mut Value, destination:&str) {
    use musebench_core::work::word_layout;
    let Some(source_id)=doc["id"].as_str().map(str::to_owned) else {return;};
    let Some(assets)=doc["assets"].as_array() else {return;};
    let mut originals=assets.iter().filter(|a|a["mediaType"]==word_layout::MIME && a["origin"]=="import");
    let Some(original)=originals.next() else {return;};
    let Some(digest)=original["hash"].as_str().map(str::to_owned) else {return;};
    if originals.next().is_some() {return;}
    let Some(blocks)=doc["data"]["blocks"].as_array_mut() else {return;};
    for block in blocks {
        let Some(old)=block["id"].as_str() else {continue;};
        if block["type"] == "table" {
            if let Some(ordinal)=word_layout::bound_table(old,&source_id,&digest) {
                block["id"]=json!(word_layout::table_id(destination,&digest,ordinal));
            }
            continue;
        }
        if !matches!(block["type"].as_str(),Some("paragraph"|"heading")) {continue;}
        let Some(binding)=word_layout::binding(old,&source_id,&digest) else {continue;};
        let base=word_layout::block_id(destination,&digest,binding.ordinal);
        let next=if binding.continuation {
            let prefix=format!("docx-split-{}-",binding.ordinal);
            old.strip_prefix(&prefix).and_then(|s|s.get(..36))
                .and_then(|fresh|word_layout::continuation_id(&base,destination,&digest,fresh))
        } else {Some(base)};
        if let Some(next)=next {block["id"]=json!(next);}
    }
}

#[cfg(test)]
#[test]
fn word_history_rebinds_only_verified_original_and_split_ids() {
    use musebench_core::work::word_layout;
    let hash="a".repeat(64);
    let base=word_layout::block_id("old",&hash,3);
    let split=word_layout::continuation_id(&base,"old",&hash,"11111111-1111-4111-8111-111111111111").unwrap();
    let mut doc=json!({"id":"old","assets":[{"mediaType":word_layout::MIME,"origin":"import","hash":hash}],
        "data":{"blocks":[{"type":"paragraph","id":base},{"type":"paragraph","id":split},
            {"type":"heading","id":"unbound"},{"type":"table","id":word_layout::table_id("old",&hash,4)}]}});
    let original=doc.clone();
    rebind_word_layout(&mut doc,"new");
    let blocks=doc["data"]["blocks"].as_array().unwrap();
    assert_eq!(word_layout::binding(blocks[0]["id"].as_str().unwrap(),"new",&hash).unwrap().ordinal,3);
    assert!(word_layout::binding(blocks[1]["id"].as_str().unwrap(),"new",&hash).unwrap().continuation);
    assert_eq!(blocks[2]["id"],"unbound");
    assert_eq!(word_layout::bound_table(blocks[3]["id"].as_str().unwrap(),"new",&hash),Some(4));
    assert!(word_layout::binding(blocks[0]["id"].as_str().unwrap(),"old",&hash).is_none());
    let mut ambiguous=original.clone();ambiguous["assets"].as_array_mut().unwrap().push(original["assets"][0].clone());
    let before=ambiguous.clone();rebind_word_layout(&mut ambiguous,"new");assert_eq!(ambiguous,before);
}

pub(super) fn publish(
    row: &WorkRehomeItem,
    all: &BTreeMap<String, IdMap>,
    histories: &BTreeMap<String, WorkHistory>,
    files: &mut OutputFiles,
    before: &mut Value,
    after: &mut Value,
) -> Result<(String, String)> {
    let id = all.get(&row.source_item_id).ok_or(INVALID)?;
    let history = histories.get(&row.source_item_id).ok_or(INVALID)?;
    let rev = row.revision.ok_or(INVALID)?;
    let head = history.versions.get(&rev).ok_or(INVALID)?;
    before["documentSha256"] = json!(digest(&encoded(&head.document)?));
    before["revision"] = json!(rev);
    let base = format!("work/studio/assets/{}/assets", id.item);
    let mut catalog = json!({"version":1,"assets":[],"history":[],"library":{}});
    let mut proofs = Vec::new();
    let mut catalog_rows = Vec::new();
    for (key, asset) in &history.assets {
        catalog_rows.push((
            asset.current,
            asset.catalog_index,
            &asset.record,
            Some((key, asset)),
        ));
        if let Some((index, previous)) = &asset.relinked_history {
            // The live row already accounts for the original and thumbnail.
            catalog_rows.push((false, *index, previous, None));
        }
    }
    catalog_rows.sort_by_key(|(current, index, _, _)| (!*current, *index));
    for (current, _, original, file) in catalog_rows {
        let record = mapped_asset(original.clone(), id, all, histories)?;
        if let Some(((source, hash), a)) = file {
            let new = string(&record, "id")?;
            if let Some(meta) = history.library.get(source) {
                catalog["library"][new] = meta.clone();
            }
            let storage = string(&record, "storageRef")?;
            files.put("data", format!("{base}/{storage}"), a.payload.clone())?;
            if let Some(thumbnail) = &a.thumbnail {
                files.put(
                    "data",
                    format!("{base}/thumbnails/{hash}.png"),
                    thumbnail.clone(),
                )?;
            }
            proofs.push(json!({"sourceAssetId":source,"assetId":new,"sha256":hash,"bytes":a.payload.len(),
                 "extension":storage.rsplit('.').next().ok_or(INVALID)?,"thumbnail":a.thumbnail.is_some()}));
        }
        catalog[if current { "assets" } else { "history" }]
            .as_array_mut()
            .ok_or(INVALID)?
            .push(record);
    }
    if !proofs.is_empty() {
        let bytes = encoded(&catalog)?;
        if bytes.len() > 8 * 1024 * 1024 {
            return Err(LIMITED);
        }
        files.put("data", format!("{base}/catalog.json"), bytes)?;
    }
    let dir = format!("work/documents/{}", digest(id.item.as_bytes()));
    let mut entries = BTreeMap::new();
    let mut proved = Vec::new();
    let mut primary = history.current.clone();
    let mut previous = history.previous.clone();
    for (revision, version) in &history.versions {
        let mut doc = version.document.clone();
        let table_ids = musebench_core::work::slide_layout::rebased_table_ids(&doc, &id.item);
        if !table_ids.is_empty() {
            for slide in doc["data"]["slides"].as_array_mut().ok_or(INVALID)? {
                for node in slide["nodes"].as_array_mut().ok_or(INVALID)? {
                    if node["type"] == "table" {
                        if let Some(next) = node["id"].as_str().and_then(|key| table_ids.get(key)) {
                            node["id"] = json!(next);
                        }
                    }
                }
            }
        }
        rebind_word_layout(&mut doc,&id.item);
        doc["id"] = json!(id.item);
        for asset in doc["assets"].as_array_mut().ok_or(INVALID)? {
            *asset = mapped_asset(asset.clone(), id, all, histories)?;
        }
        remap_refs(&mut doc["data"], &id.assets, 0)?;
        let doc = validate_work_document(&doc).map_err(|_| INVALID)?;
        let raw = encoded(&doc)?;
        if raw.len() > 512 * 1024 {
            return Err(LIMITED);
        }
        let hash = digest(&raw);
        let leaf = format!("r{revision}-{hash}.json");
        let contained = |pointer: &Value| {
            pointer["history"]
                .as_array()
                .is_some_and(|v| v.iter().any(|e| e["revision"] == *revision))
        };
        proved.push(json!({"revision":revision,"sourceSha256":version.source_hash,"documentSha256":hash,"current":contained(&primary),
            "previous":previous.as_ref().is_some_and(contained)}));
        entries.insert(*revision, (leaf.clone(), hash.clone(), raw.len()));
        if *revision == rev {
            after["documentSha256"] = json!(hash);
            files.put("data", format!("{dir}/work-document.json"), raw.clone())?;
        }
        files.put("data", format!("{dir}/snapshots/{leaf}"), raw)?;
    }
    for (pointer, name) in [(&mut primary, "revisions.json")]
        .into_iter()
        .chain(previous.as_mut().map(|p| (p, "revisions.previous.json")))
    {
        pointer["itemId"] = json!(id.item);
        for e in pointer["history"].as_array_mut().ok_or(INVALID)? {
            let (leaf, hash, bytes) = entries
                .get(&e["revision"].as_u64().ok_or(INVALID)?)
                .ok_or(INVALID)?;
            e["file"] = json!(leaf);
            e["hash"] = json!(hash);
            e["bytes"] = json!(bytes);
        }
        files.put("data", format!("{dir}/{name}"), encoded(pointer)?)?;
    }
    after["assets"] = json!(proofs);
    after["revision"] = json!(rev);
    after["history"] = json!(proved);
    Ok((
        string(&head.document, "title")?.into(),
        string(&head.document, "updatedAt")?.into(),
    ))
}
