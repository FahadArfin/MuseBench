use super::*;
use super::ordinary_pins_transfer::{PersonalPinsPublication, retain_created_file, write_pending};
use crate::storage::{FixtureCapability, LeaseMode, ProfileLease};
use crate::windows_services::WorkExportFolder;
use serde_json::{json,Value};
use sha2::{Digest,Sha256};
use std::collections::{BTreeMap,BTreeSet};

type Files = BTreeMap<String,(String,Vec<u8>)>;

fn cleanup_result(original: ProfileError, cleanup_ok: bool) -> ProfileError {
    if cleanup_ok { original } else { ProfileError::CleanupUnknownAfterCreationFailed }
}

#[cfg(test)]
#[test]
fn cleanup_uncertainty_is_not_reported_as_a_confirmed_failure() {
    assert_eq!(cleanup_result(ProfileError::IdentityChanged, true), ProfileError::IdentityChanged);
    assert_eq!(cleanup_result(ProfileError::IdentityChanged, false), ProfileError::CleanupUnknownAfterCreationFailed);
}

pub struct WorkLibraryTransfer;

/// The review, recapture and published manifest must agree on the exact
/// input contract, even if the selected library contains no optional files.
#[derive(Clone, Copy, PartialEq, Eq)]
enum LibraryScope {
    Standard,
    Text,
    Images,
    Webp,
}

impl LibraryScope {
    fn name(self) -> &'static str {
        match self {
            Self::Standard => "portable-work-library-v1",
            Self::Text => "portable-work-library-v2",
            Self::Images => "portable-work-library-v3",
            Self::Webp => "portable-work-library-v4",
        }
    }

    fn capture(self, profile: Arc<OrdinaryProfile>)
        -> Result<(Files, [u8; 32], portable_work_inventory::Capture), ProfileError>
    {
        use portable_work_inventory::{capture_with_inputs, capture_with_webp};
        match self {
            Self::Standard => capture_with_inputs(profile, false, false),
            Self::Text => capture_with_inputs(profile, true, false),
            Self::Images => capture_with_inputs(profile, true, true),
            Self::Webp => capture_with_webp(profile),
        }
    }
}

#[derive(Clone)]
pub struct WorkLibraryReview {
    pub items: usize,
    pub omitted_inputs: usize,
    pub included_inputs: usize,
    pub input_bytes: u64,
    scope: LibraryScope,
    pub revisions: usize,
    pub files: usize,
    pub bytes: u64,
    profile: Arc<OrdinaryProfile>,
    basis: [u8;32],
    ids: BTreeSet<String>,
}

fn describe(profile: Arc<OrdinaryProfile>, files:&Files, source:[u8;32], held: &portable_work_inventory::Capture, scope: LibraryScope) -> Result<WorkLibraryReview,ProfileError> {
    let (_,manifest) = files.get("work/manifest.json").ok_or(ProfileError::InvalidRequest)?;
    let lib=musebench_core::work::saved_library::manifest(manifest).ok_or(ProfileError::InvalidRequest)?;
    let ids:BTreeSet<String>=lib.items.iter().map(|item|format!("work:{}",item.id)).collect();
    if ids.len()!=lib.items.len() || ids.is_empty(){return Err(ProfileError::InvalidRequest);}
    let mut hash=Sha256::new();
    let (included_inputs, omitted_inputs) = (held.included_inputs, held.omitted_inputs);
    let include_inputs = scope != LibraryScope::Standard;
    if (include_inputs && omitted_inputs != 0) || (!include_inputs && included_inputs != 0)
        || files.keys().filter(|path| path.starts_with("work-inputs/")).count() != included_inputs {
        return Err(ProfileError::InvalidRequest);
    }
    hash.update(scope.name().as_bytes());
    hash.update(source);
    let mut head_bytes=0usize;
    for item in &lib.items {
        if let Some(rev)=item.document_revision {
            let prefix=format!("work/documents/{}/snapshots/r{rev}-",hex(&Sha256::digest(item.id.as_bytes())));
            let (_,(_,head))=files.range(prefix.clone()..).next()
                .filter(|(path,_)|path.starts_with(&prefix)).ok_or(ProfileError::InvalidRequest)?;
            head_bytes+=head.len();
        } else {
            head_bytes+=files.get(&format!("work/artifacts/{}.json",item.id)).ok_or(ProfileError::InvalidRequest)?.1.len();
        }
        if head_bytes>8*1024*1024 { return Err(ProfileError::InvalidRequest); }
    }
    let mut bytes=0u64;
    let mut input_bytes=0usize;
    let mut revisions=0;
    let mut pointer_count=0;
    let mut entries=0;
    let mut json_bytes=0usize;
    for (path,(store,data)) in files {
        for field in [path.as_bytes(),store.as_bytes(),data.as_slice()] {
            hash.update((field.len() as u64).to_le_bytes());
            hash.update(field);
        }
        bytes+=data.len() as u64;
        if store == "work-inputs" {
            input_bytes=input_bytes.checked_add(data.len()).filter(|n| *n <= 16*1024*1024)
                .ok_or(ProfileError::InvalidRequest)?;
        }
        if path.contains("/snapshots/") {revisions+=1;}
        if path.ends_with("/revisions.json") || path.ends_with("/revisions.previous.json") {
            pointer_count+=1;
            let pointer:Value=serde_json::from_slice(data).map_err(|_|ProfileError::InvalidRequest)?;
            entries+=pointer["history"].as_array().ok_or(ProfileError::InvalidRequest)?.len();
        }
        // The cross-file reader charges the manifest, pointers, referenced
        // snapshots and catalogs. Legacy artifacts are validated separately
        // and must not consume that reader's 16 MiB JSON budget.
        if path == "work/manifest.json" || path.contains("/snapshots/")
            || path.ends_with("/revisions.json") || path.ends_with("/revisions.previous.json")
            || path.ends_with("/assets/catalog.json") {
            json_bytes=json_bytes.checked_add(data.len()).ok_or(ProfileError::InvalidRequest)?;
        }
        if pointer_count>64 || entries>128 || json_bytes>16*1024*1024 {
            return Err(ProfileError::InvalidRequest);
        }
    }
    Ok(WorkLibraryReview {scope,included_inputs,omitted_inputs,input_bytes:input_bytes as u64,items:ids.len(),revisions,files:files.len(),bytes,profile,basis:hash.finalize().into(),ids})
}

impl WorkLibraryTransfer {
    pub fn prepare(profile:Arc<OrdinaryProfile>) -> Result<WorkLibraryReview, ProfileError> {
        Self::review(profile, LibraryScope::Standard)
    }

    pub fn prepare_with_inputs(profile:Arc<OrdinaryProfile>) -> Result<WorkLibraryReview, ProfileError> {
        Self::review(profile, LibraryScope::Text)
    }

    pub fn prepare_with_image_inputs(profile:Arc<OrdinaryProfile>) -> Result<WorkLibraryReview, ProfileError> {
        Self::review(profile, LibraryScope::Images)
    }

    pub fn prepare_with_webp_inputs(profile: Arc<OrdinaryProfile>) -> Result<WorkLibraryReview, ProfileError> {
        Self::review(profile, LibraryScope::Webp)
    }

    fn review(profile: Arc<OrdinaryProfile>, scope: LibraryScope) -> Result<WorkLibraryReview, ProfileError> {
        let (files, source, held) = scope.capture(profile.clone())?;
        let review = describe(profile, &files, source, &held, scope)?;
        held.verify()?;
        Ok(review)
    }

    pub fn export(profile:Arc<OrdinaryProfile>,review:&WorkLibraryReview,folder:&WorkExportFolder,
        gate:&PersonalPinsPublication,current:impl Fn()->bool) -> Result<String, ProfileError> {
        let check=|| {
            if !current() || !gate.is_active(){return Err(ProfileError::IdentityChanged);}
            folder.checked_parent().map_err(|_|ProfileError::IdentityChanged)?;
            Ok(())
        };
        check()?;
        if !Arc::ptr_eq(&profile,&review.profile){return Err(ProfileError::IdentityChanged);}
        let (files,source,held)=review.scope.capture(profile.clone())?;
        let fresh=describe(profile.clone(),&files,source,&held,review.scope)?;
        if fresh.input_bytes != review.input_bytes || fresh.included_inputs != review.included_inputs || fresh.omitted_inputs != review.omitted_inputs {
            return Err(ProfileError::IdentityChanged);
        }
        if fresh.basis!=review.basis || fresh.ids!=review.ids {return Err(ProfileError::IdentityChanged);}
        let (parent,path)=folder.checked_parent().map_err(|_|ProfileError::IdentityChanged)?;
        let pinned=pin_existing(path)?;
        if pinned.directories.iter().any(|p|profile.chain.last().facts.identity==p.facts.identity) {
            return Err(ProfileError::InvalidRequest);
        }
        let mut nonce=[0u8;16];
        getrandom::fill(&mut nonce).map_err(|_|ProfileError::EntropyUnavailable)?;
        let id=hex(&nonce);
        let name=format!("MuseBench-Work-{id}");
        let root_path=path.join(&name);
        let stage_path=root_path.join("stages").join(&id);
        let assets:Vec<Value>=files.iter().map(|(relative,(store,bytes))|json!({
            "path":relative,"destination":format!("data/{relative}"),"storeId":store,"kind":"files",
            "disposition":"snapshot","bytes":bytes.len(),"sha256":hex(&Sha256::digest(bytes))
        })).collect();
        let scope = review.scope.name();
        let metadata=json!({"schemaVersion":1,"scope":scope,
            "transactionId":id,"sourceGeneration":id,"stageDirectory":stage_path.to_str().ok_or(ProfileError::InvalidRequest)?,
            "registryFingerprint":crate::storage::sites_launch_settings::registry_fingerprint(false),
            "dbs":[],"issues":[],"references":{"externalRoots":[]},"assets":assets});
        let manifest=serde_json::to_vec(&metadata).map_err(|_|ProfileError::InvalidRequest)?;
        if manifest.len()>1024*1024 {return Err(ProfileError::InvalidRequest);}
        check()?;
        let root=open_render_directory(parent,&name,true)?;
        let stages=open_render_directory(&root,"stages",true)?;
        let stage=open_render_directory(&stages,&id,true)?;
        let mut dirs=BTreeMap::new();
        dirs.insert(String::new(),open_render_directory(&stage,"data",true)?);
        let mut pending=Vec::with_capacity(files.len()+1);
        let mut written=Vec::with_capacity(files.len());
        for (relative,(_,bytes)) in &files {
            check()?;
            let mut key=String::new();
            let mut parts=relative.split('/').peekable();
            while let Some(part)=parts.next(){
                if part.is_empty() || part.contains(['\\',':','\0']) || matches!(part,"."|"..") {return Err(ProfileError::InvalidRequest);}
                let directory=dirs.get(&key).ok_or(ProfileError::CreationFailed)?;
                if parts.peek().is_none(){
                    let file=write_pending(directory,part,bytes)?;
                    written.push((key.clone(),part,file_identity(&file)?));
                    pending.push(file);
                } else {
                    key.push('/');
                    key.push_str(part);
                    if !dirs.contains_key(&key){
                        let child=open_render_directory(directory,part,true)?;
                        dirs.insert(key.clone(),child);
                    }
                }
            }
        }
        let metadata_file=write_pending(&stage,"snapshot-manifest.json",&manifest)?;
        let metadata_id=file_identity(&metadata_file)?;
        pending.push(metadata_file);
        held.verify()?;
        check()?;
        if !gate.begin_publication(){return Err(ProfileError::IdentityChanged);}
        portable_sites_export::write_new(&root,"migration-fixture.json",br#"{"schemaVersion":1,"purpose":"MuseBench disposable storage migration fixture"}"#)?;
        let capability=FixtureCapability::open(&root_path).map_err(|_|ProfileError::CreationFailed)?;
        let owner=Arc::new(ProfileLease::acquire(capability,LeaseMode::Snapshot).map_err(|_|ProfileError::CreationFailed)?);
        // Keep the manifest delete-pending until every data file is durable.
        // A failed release must never look like a completed snapshot.
        for file in &pending {
            if let Err(err)=retain_created_file(file){
                let mut cleanup_ok = true;
                for f in &pending { if mark_delete_on_close(f).is_err() { cleanup_ok = false; } }
                return Err(cleanup_result(err, cleanup_ok));
            }
        }
        drop(pending);
        if crate::storage::verify_work_export(owner.clone(),&stage_path,&review.ids).is_err() {
            // Revoke the snapshot first. Never remove a path replacement or a
            // file outside the pinned directories created by this operation.
            let discard=|dir:&File, leaf:&str, expected:Identity| -> Result<(), ProfileError> {
                let f = open_relative_for_delete(dir,leaf,true)?;
                check_regular(&f,expected)?;
                mark_delete_on_close(&f)
            };
            let mut cleanup_ok = discard(&stage,"snapshot-manifest.json",metadata_id).is_ok();
            for (key,leaf,identity) in written {
                if !dirs.get(&key).is_some_and(|dir| discard(dir,leaf,identity).is_ok()) {
                    cleanup_ok = false;
                }
            }
            return Err(cleanup_result(ProfileError::IdentityChanged, cleanup_ok));
        }
        Ok(name)
    }
}
