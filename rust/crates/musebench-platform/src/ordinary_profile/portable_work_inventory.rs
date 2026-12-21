// Read-only, bounded inventory of an owned native Work library.
use super::*;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, io::Read, sync::Arc};

struct Held { file: File, id: Identity, dirs: Vec<DirectoryLease> }
pub(super) struct Capture {
    roots: OrdinarySourceRoots,
    held: Vec<Held>,
    files: BTreeMap<String, (String, Vec<u8>)>,
    total: usize,
    pub(super) omitted_inputs: usize,
    pub(super) included_inputs: usize,
    input_guards: Vec<super::closed_work_library::LegacyCaptureGuard>,
}
impl Capture {
    pub(super) fn read(&mut self, relative: &str, store: &str, max: u64) -> Result<Vec<u8>, ProfileError> {
        let full = format!("work/{relative}");
        if !matches!(store,"work-documents"|"work-assets") { return Err(ProfileError::InvalidRequest); }
        if let Some((prior, bytes)) = self.files.get(&full) {
            if prior != store || bytes.len() as u64 > max { return Err(ProfileError::InvalidRequest); }
            return Ok(bytes.clone());
        }
        self.roots.revalidate()?;
        let (parent, dirs, name) = self.roots.migration_parent(MigrationRoot::Data, &full, false)?;
        let mut file = nt_open_shared(Some(&parent), &name, false, true, Some(1))?;
        let id = file_identity(&file)?; check_regular(&file,id)?;
        let size = file.metadata().map_err(|_| ProfileError::IdentityChanged)?.len();
        if size == 0 || size > max || self.held.len().saturating_add(self.included_inputs) >= 10000 { return Err(ProfileError::InvalidRequest); }
        self.total = self.total.checked_add(size as usize).filter(|n| *n <= 48*1024*1024).ok_or(ProfileError::InvalidRequest)?;
        let mut bytes = Vec::with_capacity(size as usize);
        (&mut file).take(max+1).read_to_end(&mut bytes).map_err(|_| ProfileError::IdentityChanged)?;
        if bytes.len() as u64 != size { return Err(ProfileError::IdentityChanged); }
        check_regular(&file,id)?;
        self.held.push(Held {file,id,dirs});
        self.files.insert(full,(store.to_owned(),bytes.clone()));
        Ok(bytes)
    }
    pub(super) fn read_optional(&mut self, relative: &str, store: &str, max: u64) -> Result<Option<Vec<u8>>, ProfileError> {
        match self.read(relative,store,max) { Ok(v)=>Ok(Some(v)), Err(ProfileError::MissingEntry)=>Ok(None), Err(e)=>Err(e) }
    }
    pub(super) fn verify(&self) -> Result<(),ProfileError> {
        self.roots.revalidate()?;
        for guard in &self.input_guards {guard.revalidate().map_err(|_|ProfileError::IdentityChanged)?;}
        for held in &self.held { for dir in &held.dirs { dir.revalidate()?; } check_regular(&held.file,held.id)?; }
        Ok(())
    }
}
fn digest(bytes:&[u8])->String { format!("{:x}",Sha256::digest(bytes)) }
fn parse(bytes:&[u8])->Result<Value,ProfileError> { serde_json::from_slice(bytes).map_err(|_|ProfileError::InvalidRequest) }
fn text<'a>(v:&'a Value)->Result<&'a str,ProfileError> { v.as_str().ok_or(ProfileError::InvalidRequest) }
fn version_matches_entry(doc: &Value, entry: &Value, id: &str, kind: &str) -> bool {
    doc["id"] == id && doc["kind"] == kind
        && doc["revision"] == entry["revision"] && doc["title"] == entry["title"]
}
fn retain_version(versions: &mut BTreeMap<u64, (String, Value)>, revision: u64, hash: &str, doc: Value) -> Result<(), ProfileError> {
    if let Some((old_hash, _)) = versions.get(&revision) {
        if old_hash != hash { return Err(ProfileError::InvalidRequest); }
    } else {
        versions.insert(revision, (hash.to_owned(), doc));
    }
    if versions.len() > 128 { return Err(ProfileError::InvalidRequest); }
    Ok(())
}

#[cfg(test)]
#[test]
fn work_versions_require_pointer_titles_and_identical_overlap_hashes() {
    let doc = json!({"id":"item", "kind":"document", "revision":2, "title":"Saved"});
    let entry = json!({"revision":2, "title":"Saved"});
    assert!(version_matches_entry(&doc, &entry, "item", "document"));
    assert!(!version_matches_entry(&doc, &json!({"revision":2, "title":"Other"}), "item", "document"));
    let mut versions = BTreeMap::new();
    assert!(retain_version(&mut versions, 2, "first", doc.clone()).is_ok());
    assert!(retain_version(&mut versions, 2, "first", doc.clone()).is_ok());
    assert!(retain_version(&mut versions, 2, "second", doc).is_err());
}

fn parse_export_manifest(bytes:&[u8])->Result<Value,ProfileError> {
    musebench_core::work::source_transfer::parse_unique_json(bytes).ok_or(ProfileError::InvalidRequest)
}

#[cfg(test)]
#[test]
fn work_export_manifest_parser_rejects_ambiguous_input_metadata() {
    assert!(parse_export_manifest(br#"{"version":1,"items":[{"item":{"sources":[],"sources":[]}}]}"#).is_err());
    assert!(parse_export_manifest(br#"{"version":1,"items":[{"item":{"sources":[]}}]}"#).is_ok());
}

/// Capture managed Work documents and assets, with separately authorized inputs only when selected.
pub(super) fn capture_with_inputs(profile: Arc<OrdinaryProfile>, include_inputs: bool, include_images: bool) -> Result<(BTreeMap<String,(String,Vec<u8>)>,[u8;32],Capture),ProfileError> {
    capture_inputs(profile,include_inputs,include_images,false)
}

/// Explicit v4 capture, including static WebP owned inputs.
pub(super) fn capture_with_webp(profile: Arc<OrdinaryProfile>) -> Result<(BTreeMap<String,(String,Vec<u8>)>,[u8;32],Capture),ProfileError> {
    capture_inputs(profile,true,true,true)
}

fn capture_inputs(profile: Arc<OrdinaryProfile>, include_inputs: bool, include_images: bool, include_webp: bool) -> Result<(BTreeMap<String,(String,Vec<u8>)>,[u8;32],Capture),ProfileError> {
    if include_images && !include_inputs {return Err(ProfileError::InvalidRequest);}
    if include_webp && !include_images {return Err(ProfileError::InvalidRequest);}
    let roots=OrdinarySourceRoots::prepare(profile.clone())?;
    let mut capture=Capture {roots,held:Vec::new(),files:BTreeMap::new(),total:0,omitted_inputs:0,included_inputs:0,input_guards:Vec::new()};
    let raw=capture.read("manifest.json","work-documents",1024*1024)?;
    let source_manifest_hash: [u8;32] = Sha256::digest(&raw).into();
    let manifest=musebench_core::work::saved_library::manifest(&raw).ok_or(ProfileError::InvalidRequest)?;
    if manifest.items.is_empty() || manifest.items.len()>100 { return Err(ProfileError::InvalidRequest); }
    // Both archive modes sanitize this manifest. Reject ambiguous source keys
    // before selecting or dropping input ownership metadata.
    let mut value=parse_export_manifest(&raw)?;
    if !value["activeId"].is_null() && !value["activeId"].as_str().is_some_and(|id|manifest.items.iter().any(|item|item.id==id)) {return Err(ProfileError::InvalidRequest);}
    let rows=value["items"].as_array_mut().ok_or(ProfileError::InvalidRequest)?;
    let mut selected_inputs=Vec::new();
    let mut input_budget=0usize;
    let mut input_count=0usize;
    for row in rows.iter_mut() {
        if !row["artifactUpdatedAt"].is_null() && !row["artifactUpdatedAt"].as_str().is_some_and(musebench_core::work::document::utc_timestamp) {return Err(ProfileError::InvalidRequest);}
        let item=row.get_mut("item").and_then(Value::as_object_mut).ok_or(ProfileError::InvalidRequest)?;
        let sources=item.get("sources").and_then(Value::as_array).ok_or(ProfileError::InvalidRequest)?;
        if include_inputs && !sources.is_empty() {
            let id=item.get("id").and_then(Value::as_str).ok_or(ProfileError::InvalidRequest)?.to_owned();
            if sources.len()>8 || selected_inputs.len()>=100 {return Err(ProfileError::InvalidRequest);}
            for source in sources {
                let bytes=source["bytes"].as_u64().filter(|n|*n<=2*1024*1024).ok_or(ProfileError::InvalidRequest)? as usize;
                input_budget=input_budget.checked_add(bytes).filter(|n|*n<=16*1024*1024).ok_or(ProfileError::InvalidRequest)?;
                input_count=input_count.checked_add(1).filter(|n|*n<=800).ok_or(ProfileError::InvalidRequest)?;
            }
            selected_inputs.push((id,sources.clone()));
        } else {
            capture.omitted_inputs=capture.omitted_inputs.checked_add(sources.len()).ok_or(ProfileError::InvalidRequest)?;
        }
        let original_sources=Value::Array(sources.clone());
        item.retain(|key,_| matches!(key.as_str(),"id"|"projectId"|"taskId"|"team"|"kind"|"title"|"createdAt"|"updatedAt"|"demo"|"documentVersion"|"documentRevision"));
        item.insert("sources".into(),if include_inputs {original_sources} else {json!([])});
        let obj=row.as_object_mut().ok_or(ProfileError::InvalidRequest)?;
        obj.retain(|key,_| matches!(key.as_str(),"item"|"artifactUpdatedAt"));
    }
    let obj=value.as_object_mut().ok_or(ProfileError::InvalidRequest)?;
    obj.retain(|key,_| matches!(key.as_str(),"version"|"items"|"activeId"));
    if !selected_inputs.is_empty() {
        // Guards retain the original bytes while the export owns a second copy.
        // Charge both before any workspace guard allocates its input buffers.
        capture.total=capture.total.checked_add(input_budget.checked_mul(2).ok_or(ProfileError::InvalidRequest)?)
            .filter(|n|*n<=48*1024*1024).ok_or(ProfileError::InvalidRequest)?;
        if capture.held.len().checked_add(input_count).filter(|n|*n<=10000).is_none() {return Err(ProfileError::InvalidRequest);}
        let mut library=super::closed_work_library::OrdinaryWorkLibrary::open(profile.clone())?;
        let mut cursor=None;
        loop {
            let page=library.list("",None,cursor.as_deref())?;
            cursor=page.next_cursor;
            if cursor.is_none() {break;}
        }
        let library=Arc::new(library);
        for (item_id,rows) in &selected_inputs {
            let guard=if include_webp {library.hold_webp_input_capture(item_id)} else if include_images {library.hold_owned_input_capture(item_id,true)} else {library.hold_legacy_capture(item_id)}.map_err(|_|ProfileError::InvalidRequest)?;
            if guard.manifest_hash()!=source_manifest_hash {return Err(ProfileError::IdentityChanged);}
            let mut source_files=BTreeMap::new();
            for row in rows {
                let id=text(&row["id"])?;
                if !work_item_uuid(id) {return Err(ProfileError::InvalidRequest);}
                let relative=text(&row["path"])?;
                let mut matching=guard.sources().filter(|(name,_)|*name==relative);
                let bytes=matching.next().ok_or(ProfileError::InvalidRequest)?.1;
                if matching.next().is_some() {return Err(ProfileError::InvalidRequest);}
                let ext=if include_images {match relative.rsplit_once('.').map(|(_,ext)|ext) {Some("png")=>"png",Some("jpg"|"jpeg")=>"jpg",Some("webp") if include_webp=>"webp",_=>"txt"}} else {"txt"};
                let target=format!("work-inputs/{item_id}/{id}.{ext}");
                if source_files.insert(target,bytes.to_vec()).is_some() {return Err(ProfileError::InvalidRequest);}
            }
            if include_webp {
                musebench_core::work::source_transfer::validate_owned_sources_v4(item_id,&Value::Array(rows.clone()),&source_files,crate::image_media::valid_owned_work_input_image).ok_or(ProfileError::InvalidRequest)?;
            } else if include_images {
                musebench_core::work::source_transfer::validate_owned_sources_v3(item_id,&Value::Array(rows.clone()),&source_files,crate::image_media::valid_owned_work_input_image).ok_or(ProfileError::InvalidRequest)?;
            } else {
                musebench_core::work::source_transfer::validate_owned_sources(item_id,&Value::Array(rows.clone()),&source_files).ok_or(ProfileError::InvalidRequest)?;
            }
            capture.included_inputs=capture.included_inputs.checked_add(rows.len()).ok_or(ProfileError::InvalidRequest)?;
            for (path,bytes) in source_files {if capture.files.insert(path,("work-inputs".into(),bytes)).is_some() {return Err(ProfileError::InvalidRequest);}}
            capture.input_guards.push(guard);
        }
    }
    let mut all_versions=BTreeMap::<String,BTreeMap<u64,Value>>::new();
    for item in &manifest.items {
        if let Some(head)=item.document_revision {
            let base=format!("documents/{}",digest(item.id.as_bytes()));
            let mut pointers=vec![capture.read(&format!("{base}/revisions.json"),"work-documents",2*1024*1024)?];
            if let Some(previous)=capture.read_optional(&format!("{base}/revisions.previous.json"),"work-documents",2*1024*1024)? {pointers.push(previous);}
            let mut versions=BTreeMap::<u64,(String,Value)>::new();
            for (index,bytes) in pointers.iter().enumerate() {
                let parsed=musebench_core::work::saved_library::head(bytes,&item.id).ok_or(ProfileError::InvalidRequest)?;
                if index==0 && parsed.revision!=head {return Err(ProfileError::InvalidRequest);}
                let pointer=parse(bytes)?;
                for entry in pointer["history"].as_array().ok_or(ProfileError::InvalidRequest)? {
                    let revision=entry["revision"].as_u64().ok_or(ProfileError::InvalidRequest)?;
                    let hash=text(&entry["hash"])?;
                    if hash.len()!=64 || !hash.bytes().all(|b|b.is_ascii_digit()||(b'a'..=b'f').contains(&b)) {return Err(ProfileError::InvalidRequest);}
                    let name=format!("r{revision}-{hash}.json");
                    if text(&entry["file"])?!=name {return Err(ProfileError::InvalidRequest);}
                    let bytes=capture.read(&format!("{base}/snapshots/{name}"),"work-documents",512*1024)?;
                    if digest(&bytes)!=hash || entry["bytes"].as_u64()!=Some(bytes.len() as u64) {return Err(ProfileError::InvalidRequest);}
                    let doc=musebench_core::work::validate_work_document(&parse(&bytes)?).map_err(|_|ProfileError::InvalidRequest)?;
                    if !version_matches_entry(&doc, entry, &item.id, &item.kind)
                        || revision == head && doc["title"] != item.title {return Err(ProfileError::InvalidRequest);}
                    retain_version(&mut versions, revision, hash, doc)?;
                }
            }
            let versions=versions.into_iter().map(|(revision,(_,doc))|(revision,doc)).collect::<BTreeMap<_,_>>();
            let list=versions.values().cloned().collect::<Vec<_>>();
            super::portable_work_media::capture_media(&profile,&item.id,&list,&mut capture)?;
            all_versions.insert(item.id.clone(),versions);
        } else {
            let bytes=capture.read(&format!("artifacts/{}.json",item.id),"work-documents",512*1024)?;
            let artifact=musebench_core::work::legacy_artifact::Artifact::from_bytes(&bytes).map_err(|_|ProfileError::InvalidRequest)?;
            if artifact.value()["kind"]!=item.kind {return Err(ProfileError::InvalidRequest);}
        }
    }
    // The native importer remaps generated origins across selected items. Reject
    // unresolved dependencies while the entire captured library is still held.
    for (path,(_,bytes)) in &capture.files {
        if !path.starts_with("work/studio/assets/") || !path.ends_with("/assets/catalog.json") {continue;}
        let catalog=parse(bytes)?;
        for field in ["assets","history"] {
            for asset in catalog.get(field).and_then(Value::as_array).into_iter().flatten() {
                let Some(origin)=asset.get("origin").filter(|v|v.is_object()) else {continue};
                let source=text(&origin["sourceItemId"])?;
                let revision=origin["sourceRevision"].as_u64().ok_or(ProfileError::InvalidRequest)?;
                let version=all_versions.get(source).and_then(|v|v.get(&revision)).ok_or(ProfileError::InvalidRequest)?;
                let assets=version["assets"].as_array().ok_or(ProfileError::InvalidRequest)?;
                let refs=origin["referenceAssetIds"].as_array().ok_or(ProfileError::InvalidRequest)?;
                if refs.iter().any(|id| !assets.iter().any(|a|a["id"]==*id)) {return Err(ProfileError::InvalidRequest);}
            }
        }
    }
    let sanitized=serde_json::to_vec(&value).map_err(|_|ProfileError::InvalidRequest)?;
    if musebench_core::work::saved_library::manifest(&sanitized).is_none() {return Err(ProfileError::InvalidRequest);}
    capture.files.insert("work/manifest.json".into(),("work-documents".into(),sanitized));
    capture.verify()?;
    let files=std::mem::take(&mut capture.files);
    Ok((files,source_manifest_hash,capture))
}
