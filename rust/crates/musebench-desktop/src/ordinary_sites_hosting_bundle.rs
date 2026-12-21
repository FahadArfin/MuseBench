//! Capture the exact saved native site as bounded, immutable static files.
//! This operation has no hosting credentials or network authority.
use super::{sites_bundle, sites_edit, HostError, SitesReadBinding};
use musebench_platform::{
    ordinary_profile::OrdinarySitesStorage,
    process::{OrdinarySitesPreviewResources, ProcessError},
};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, time::Instant};

pub(super) fn valid_selection(item: &str, revision: &str, draft_hash: &str) -> bool {
    let digest = |value: &str| value.len() == 64
        && value.bytes().all(|c|c.is_ascii_digit() || (b'a'..=b'f').contains(&c));
    item.len() == 36 && item.bytes().enumerate().all(|(index,c)| {
        if [8,13,18,23].contains(&index) { c == b'-' }
        else { c.is_ascii_digit() || (b'a'..=b'f').contains(&c) }
    }) && digest(revision) && digest(draft_hash)
}

pub(super) fn prepare(
    storage: &impl OrdinarySitesStorage,
    binding: &SitesReadBinding,
    item: &str,
    revision: &str,
    draft_hash: &str,
    version: Option<&(String,String)>,
    resources: impl FnOnce(&str, &str) -> Result<OrdinarySitesPreviewResources, ProcessError>,
    deadline: Instant,
) -> Result<(BTreeMap<String,Vec<u8>>, OrdinarySitesPreviewResources),HostError> {
    if Instant::now() >= deadline || !valid_selection(item,revision,draft_hash)
        || !storage.sites_available() || !storage.sites_cold_selection_available()
            .map_err(|_|HostError::Rejected)? {
        return Err(HostError::Rejected);
    }
    let review=binding.pending_review().ok_or(HostError::Stale)?;
    let selected=&review["selection"];
    if !binding.owns_local_writes() || selected["id"]!=item
        || selected["draftHash"]!=draft_hash || review["revision"]!=revision {
        return Err(HostError::Stale);
    }
    let source_hash=version.map_or(draft_hash,|(_,hash)|hash.as_str());
    if version.is_some_and(|(id,hash)|!valid_selection(id,hash,hash)) {return Err(HostError::Rejected);}
    let owner=resources(item,source_hash).map_err(|_|HostError::Rejected)?;
    owner.revalidate().map_err(|_|HostError::Stale)?;
    // Selected resources pin both library.json and this exact immutable bundle
    // against writes/deletion. All reads and digest checks occur while held.
    let check_library=|| {
        let library=storage.sites_library().map_err(|_|HostError::Rejected)?;
        if !binding.matches_revision(library.as_deref()) {
            return Err(HostError::Stale);
        }
        Ok(library)
    };
    let library=check_library()?.ok_or(HostError::Stale)?;
    let current=storage.sites_bundle(item,draft_hash).map_err(|_|HostError::Rejected)?
        .ok_or(HostError::Stale)?;
    if selected["bundleRevision"]!=format!("{:x}",Sha256::digest(&current)) {
        return Err(HostError::Stale);
    }
    let saved_version=if let Some((id,hash))=version {
        let request=serde_json::json!({"operation":"versions","revision":revision,"id":item,"draftHash":draft_hash});
        if !binding.admits(&request) {return Err(HostError::Stale);}
        let history=binding.project(&request,Some(&library)).ok_or(HostError::Stale)?;
        let entries=history["versions"].as_array().ok_or(HostError::Stale)?;
        let mut matches=entries.iter().filter(|row|row["id"]==*id);
        let row=matches.next().ok_or(HostError::Stale)?;
        if matches.next().is_some() || row["hash"]!=*hash {return Err(HostError::Stale);}
        Some(row.clone())
    } else {None};
    let bytes=if source_hash==draft_hash {current} else {
        storage.sites_bundle(item,source_hash).map_err(|_|HostError::Rejected)?.ok_or(HostError::Stale)?
    };
    let mut files=BTreeMap::new();
    // Same native public-path, UTF-8, size, path-collision and canonical
    // manifest rules as the saved editor. Stored MIME/digests are advisory.
    let manifest=sites_bundle::scan_editor(&bytes,source_hash,None,|path,data,_|{
        if Instant::now()>=deadline || sites_edit::mime(path).is_none() {return None;}
        if files.insert(path.to_owned(),data.to_vec()).is_some(){return None;}
        Some(())
    }).ok_or(HostError::Rejected)?;
    if files.len()!=manifest.count || !files.contains_key("index.html")
        || files.values().map(Vec::len).sum::<usize>()!=manifest.total
        || saved_version.as_ref().is_some_and(|row|
            row["fileCount"].as_u64().is_some_and(|n|n!=manifest.count as u64)
            || row["bytes"].as_u64().is_some_and(|n|n!=manifest.total as u64)) {
        return Err(HostError::Rejected);
    }
    check_library()?;
    owner.revalidate().map_err(|_|HostError::Stale)?;
    if Instant::now()>=deadline {return Err(HostError::Rejected);}
    Ok((files,owner))
}
