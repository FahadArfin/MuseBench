use super::*;
use std::collections::{BTreeMap, BTreeSet};

use serde_json::json;

pub(in super::super) struct Pinned {
    pub file: File,
    pub bytes: u64,
    _parent: File,
    _ancestors: Vec<DirectoryLease>,
}
pub(in super::super) enum Blob {
    Memory(Vec<u8>),
    File(Pinned),
}
pub(in super::super) struct Payload {
    pub record: Value,
    pub original: Blob,
    pub thumb: Option<Vec<u8>>,
}
pub(in super::super) struct Project {
    pub report:Option<Value>,
    pub versions: Vec<Value>,
    pub media: Vec<Payload>,
}
fn allocate(m: &mut BTreeMap<String, String>, k: &str) -> Result<()> {
    if !m.contains_key(k) {
        m.insert(k.into(), save::random_uuid()?);
    }
    Ok(())
}
fn collect(v: &Value, m: &mut BTreeMap<String, String>, portable: bool) -> Result<()> {
    match v {
        Value::Object(o) => {
            if let Some(id) = v["id"].as_str() {
                allocate(m, id)?;
            }
            for (k, v) in o {
                if (k == "groupId" || portable && k.ends_with("GroupId")) && v.is_string() {
                    allocate(m, v.as_str().unwrap())?;
                }
                collect(v, m, portable)?;
            }
        }
        Value::Array(a) => {
            for x in a {
                collect(x, m, portable)?;
            }
        }
        _ => (),
    }
    Ok(())
}
fn remap(v: &mut Value, key: &str, m: &BTreeMap<String, String>) {
    match v {
        Value::Object(o) => {
            for (k, x) in o {
                remap(x, k, m)
            }
        }
        Value::Array(a) => {
            for x in a {
                remap(x, key, m)
            }
        }
        Value::String(t) if (key == "id" || key.ends_with("Id") || key.ends_with("Ids")) => {
            if let Some(new) = m.get(t) {
                *t = new.clone();
            }
        }
        _ => (),
    }
}
fn remap_copy(v: &mut Value, data: &BTreeMap<String, String>, assets: &BTreeMap<String, String>) {
    match v {
        Value::Array(a) => {
            for child in a {
                remap_copy(child, data, assets)
            }
        }
        Value::Object(obj) => {
            for (k, child) in obj {
                match child {
                    Value::String(id) => {
                        let dest = (k == "assetId" || k.ends_with("AssetId"))
                            .then(|| assets.get(id))
                            .flatten()
                            .or_else(|| {
                                (k != "sourceItemId" && (k == "id" || k.ends_with("Id")))
                                    .then(|| data.get(id))
                                    .flatten()
                            });
                        if let Some(new) = dest {
                            *id = new.clone();
                        }
                    }
                    Value::Array(ids) if k.ends_with("Ids") => {
                        let m = if k.ends_with("AssetIds") {
                            assets
                        } else {
                            data
                        };
                        for id in ids {
                            if let Some(new) = id.as_str().and_then(|s| m.get(s)) {
                                *id = new.clone().into();
                            }
                        }
                    }
                    _ => remap_copy(child, data, assets),
                }
            }
        }
        _ => {}
    }
}
fn record(a: &Value, storage: String, origin: &str) -> Result<Value> {
    let mut v = json!({"id":save::random_uuid()?,"hash":a["hash"],"name":a["name"],"mediaType":a["mediaType"],"bytes":a["bytes"],"storageRef":storage,"origin":origin});
    for k in ["width", "height", "duration"] {
        if let Some(x) = a.get(k) {
            v[k] = x.clone();
        }
    }
    Ok(v)
}
impl OrdinaryWorkLibrary {
    pub(super) fn duplicate_source(
        &self,
        id: &str,
        rev: u64,
        title: &str,
        current: &impl Fn() -> bool,
    ) -> Result<Project> {
        let source = self.current_revision(id, rev)?;
        let base:Value=serde_json::from_slice(&source.snapshot.bytes).map_err(|_|Rejected)?;
        self.copy_reviewed_data(id,base,title,current)
    }
    pub(in super::super) fn copy_reviewed_data(&self,id:&str,mut base:Value,title:&str,current:&impl Fn()->bool)->Result<Project>{
        base["title"]=title.into();
        let valid =
            musebench_core::work::validate_work_document(&base).map_err(|_| Compatibility)?;
        let item = save::random_uuid()?;
        let at = save::utc();
        let (_index, store) = self.asset_index(id)?;
        let mut media: Vec<Payload> = Vec::new();
        let mut dedup: BTreeMap<String, usize> = BTreeMap::new();
        let mut ids = BTreeMap::new();
        collect(&valid["data"], &mut ids, false)?;
        let table_ids = musebench_core::work::slide_layout::rebased_table_ids(&valid, &item);
        let has_layout = !table_ids.is_empty();
        ids.extend(table_ids);
        let word_tables=musebench_core::work::word_layout::rebased_table_ids(&valid, &item);
        let has_word_tables=!word_tables.is_empty();
        ids.extend(word_tables);
        let mut asset_ids = BTreeMap::new();
        let mut thumbs_bytes = 0usize;
        let mut records = Vec::new();
        let mut used = BTreeSet::new();
        for a in valid["assets"].as_array().ok_or(Rejected)? {
            if !current() {
                return Err(Rejected);
            }
            let digest = a["hash"].as_str().ok_or(Rejected)?;
            let key = a["id"].as_str().ok_or(Rejected)?;
            let old = store["assets"]
                .as_array()
                .into_iter()
                .flatten()
                .chain(store["history"].as_array().into_iter().flatten())
                .find(|r| r["id"] == key && r["hash"] == digest)
                .ok_or(Rejected)?;
            if ["mediaType", "bytes", "storageRef"]
                .iter()
                .any(|k| old[*k] != a[*k])
            {
                return Err(Rejected);
            }
            let ix = if let Some(&index) = dedup.get(digest) {
                media[index].record["name"] = old["name"].clone();
                index
            } else {
                let storage = old["storageRef"].as_str().ok_or(Rejected)?;
                let path = format!("work/studio/assets/{id}/assets/{storage}");
                let (parent, ancestors, leaf) =
                    self.roots
                        .migration_parent(MigrationRoot::Data, &path, false)?;
                let file = nt_open_shared(Some(&parent), &leaf, false, true, Some(1))?;
                check_regular(&file, file_identity(&file)?)?;
                let bytes = file.metadata().map_err(|_| Rejected)?.len();
                if Some(bytes) != old["bytes"].as_u64()
                    || hex(&media::digest_file(&file, bytes)?) != digest
                {
                    return Err(Rejected);
                }
                let thumb = if old["mediaType"]
                    .as_str()
                    .is_some_and(|t| t.starts_with("video/") || t.starts_with("image/"))
                {
                    let t = self.file(
                        &format!("work/studio/assets/{id}/assets/thumbnails/{digest}.png"),
                        2 * 1024 * 1024,
                    )?;
                    if image::ImageReader::with_format(
                        std::io::Cursor::new(&t.bytes),
                        image::ImageFormat::Png,
                    )
                    .into_dimensions()
                    .ok()
                    .is_none_or(|(w, h)| w == 0 || h == 0 || w > 640 || h > 640)
                    {
                        return Err(Compatibility);
                    }
                    thumbs_bytes = thumbs_bytes
                        .checked_add(t.bytes.len())
                        .filter(|n| *n <= 32 * 1024 * 1024)
                        .ok_or(Compatibility)?;
                    Some(t.bytes)
                } else {
                    None
                };
                let data = Payload {
                    record: record(old, storage.into(), if a["origin"]=="import"
                        && (has_layout && (a["mediaType"]==musebench_core::work::slide_layout::MIME
                            || (a["mediaType"]=="application/zip" && a["name"]==musebench_core::work::office_conversion_report::NAME))
                            || has_word_tables && old["origin"]=="import" && a["mediaType"]==musebench_core::work::word_layout::MIME)
                    { "import" } else { "converted" })?,
                    original: Blob::File(Pinned {
                        file,
                        bytes,
                        _parent: parent,
                        _ancestors: ancestors,
                    }),
                    thumb,
                };
                let pos = media.len();
                dedup.insert(digest.to_owned(), pos);
                media.push(data);
                pos
            };
            let mut copy = media[ix].record.clone();
            let to = copy["id"].as_str().ok_or(Rejected)?.to_owned();
            asset_ids.insert(key.into(), to.clone());
            if a["origin"].is_object() {
                copy["origin"] = a["origin"].clone();
            }
            if used.insert(to) {
                records.push(copy);
            }
        }
        remap_copy(&mut base["data"], &ids, &asset_ids);
        base["id"] = item.into();
        base["title"] = title.into();
        base["createdAt"] = at.clone().into();
        base["updatedAt"] = at.into();
        base["revision"] = 0.into();
        base["assets"] = records.into();
        let doc = musebench_core::work::validate_work_document(&base).map_err(|_| Compatibility)?;
        Ok(Project {
            report:None,versions: vec![doc],
            media,
        })
    }
}
impl Project {
    pub(super) fn from_package(
        mut bundle: data::Bundle,
        probe: impl Fn(&[u8], &str) -> Result<(Option<(u32, u32)>, f64, Option<Vec<u8>>)>,
        current: &impl Fn() -> bool,
    ) -> Result<Self> {
        let mut input = bundle.history;
        input.push(bundle.head);
        let item = save::random_uuid()?;
        let at = save::utc();
        let mut ids = BTreeMap::new();
        for v in &input {
            collect(v, &mut ids, true)?;
            ids.extend(musebench_core::work::slide_layout::rebased_table_ids(v, &item));
            ids.extend(musebench_core::work::word_layout::rebased_table_ids(v, &item));
        }
        let mut thumbs_bytes = 0usize;
        ids.insert(input[0]["id"].as_str().ok_or(Rejected)?.into(), item);
        let mut media: Vec<Payload> = Vec::new();
        let mut by_hash: BTreeMap<String, usize> = BTreeMap::new();
        let mut copies: BTreeMap<(String, String), Value> = BTreeMap::new();
        for doc in &input {
            for a in doc["assets"].as_array().ok_or(Rejected)? {
                if !current() {
                    return Err(Rejected);
                }
                let key = a["id"].as_str().ok_or(Rejected)?.to_owned();
                let hash = a["hash"].as_str().ok_or(Rejected)?.to_owned();
                if copies.contains_key(&(key.clone(), hash.clone())) {
                    continue;
                }
                let name = a["name"].as_str().ok_or(Rejected)?.to_owned();
                let index = if let Some(&i) = by_hash.get(&hash) {
                    // Original importBytes deduplicates identical imported bytes and applies the chosen display name.
                    if !media[i].record["mediaType"]
                        .as_str()
                        .is_some_and(|m| m.starts_with("application/"))
                    {
                        media[i].record["name"] = name.into();
                    }
                    i
                } else {
                    let bytes = bundle.assets.remove(&hash).ok_or(Rejected)?;
                    let media_type = a["mediaType"].as_str().ok_or(Rejected)?;
                    let package_kind = match media_type {
                        "application/zip" => Some("zip"),
                        "application/vnd.openxmlformats-officedocument.presentationml.presentation" => Some("pptx"),
                        "application/vnd.openxmlformats-officedocument.wordprocessingml.document" => Some("docx"),
                        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet" => Some("xlsx"),
                        _ => None,
                    };
                    let payload = if let Some(ext) = package_kind {
                        if !bytes.starts_with(b"PK\x03\x04") {
                            return Err(Rejected);
                        }
                        let mut r = record(a, format!("originals/{hash}.{ext}"), "import")?;
                        for k in ["width", "height", "duration"] {
                            r.as_object_mut().unwrap().remove(k);
                        }
                        Payload {
                            record: r,
                            original: Blob::Memory(bytes),
                            thumb: None,
                        }
                    } else {
                        let s = media::Source::from_package(name, media_type, bytes, |b, k| {
                            probe(b, k)
                        })?;
                        if s.digest != hash {
                            return Err(Rejected);
                        }
                        let mut r =
                            record(a, format!("originals/{hash}.{}", s.extension), "import")?;
                        for k in ["width", "height", "duration"] {
                            r.as_object_mut().unwrap().remove(k);
                        }
                        if let Some((w, h)) = s.size {
                            r["width"] = w.into();
                            r["height"] = h.into();
                        }
                        if let Some(t) = s.duration {
                            r["duration"] = serde_json::from_str(
                                &musebench_core::work::json::js_stringify(&json!(t))
                                    .map_err(|_| Rejected)?,
                            )
                            .map_err(|_| Rejected)?;
                        }
                        Payload {
                            record: r,
                            original: Blob::Memory(s.bytes),
                            thumb: s.thumbnail,
                        }
                    };
                    if let Some(t) = &payload.thumb {
                        thumbs_bytes = thumbs_bytes
                            .checked_add(t.len())
                            .filter(|n| *n <= 32 * 1024 * 1024)
                            .ok_or(Compatibility)?;
                    }
                    let i = media.len();
                    by_hash.insert(hash.clone(), i);
                    media.push(payload);
                    i
                };
                copies.insert((key, hash), media[index].record.clone());
            }
        }
        if !bundle.assets.is_empty() {
            return Err(Rejected);
        }
        let mut versions = Vec::new();
        for (n, mut doc) in input.into_iter().enumerate() {
            let mut unique: BTreeMap<String, usize> = BTreeMap::new();
            let mut records = Vec::new();
            for a in doc["assets"].as_array().ok_or(Rejected)? {
                let k = a["id"].as_str().ok_or(Rejected)?;
                let r = copies
                    .get(&(k.into(), a["hash"].as_str().ok_or(Rejected)?.into()))
                    .ok_or(Rejected)?;
                let next = r["id"].as_str().ok_or(Rejected)?;
                ids.insert(k.into(), next.into());
                if let Some(&i) = unique.get(next) {
                    records[i] = r.clone();
                } else {
                    unique.insert(next.into(), records.len());
                    records.push(r.clone());
                }
            }
            remap(&mut doc, "", &ids);
            doc["revision"] = (n as u64).into();
            doc["createdAt"] = at.clone().into();
            doc["updatedAt"] = at.clone().into();
            doc["assets"] = records.into();
            versions.push(
                musebench_core::work::validate_work_document(&doc).map_err(|_| Compatibility)?,
            );
        }
        Ok(Self { report:None,versions, media })
    }
}
