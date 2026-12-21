//! Local Sites settings are a library-only mutation. The original writer preserves
//! the persisted active site even when a different site's settings are edited.
use super::super::{SitesReadBinding, exact, sites_bundle, sites_library};
use super::editable_library;
use musebench_bridge::HostError;
use musebench_platform::ordinary_profile::{OrdinarySitesStorage, SitesPublicationError};
use serde_json::{Value, json, value::RawValue};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, time::Instant};

fn valid_label(value: &str, limit: usize, required: bool) -> bool {
    let space = |c| matches!(c,'\t'..='\r'|' '|'\u{a0}'|'\u{1680}'|'\u{2000}'..='\u{200a}'|'\u{2028}'|'\u{2029}'|'\u{202f}'|'\u{205f}'|'\u{3000}'|'\u{feff}');
    (!required || !value.is_empty())
        && value.encode_utf16().count() <= limit
        && !value.contains('\0')
        && value.trim_matches(space) == value
}

pub(crate) fn valid_metadata(title: &str, description: &str, slug: Option<&str>) -> bool {
    valid_label(title, 160, true) && valid_label(description, 2000, false) && slug.is_none_or(sites_library::valid_slug)
}

fn updated_library(
    original: &[u8],
    id: &str,
    draft: &str,
    title: &str,
    description: &str,
    slug: Option<&str>,
    timestamp: &str,
) -> Option<(Vec<u8>, Value)> {
    let mut library = editable_library(Some(original))?;
    let mut found_active = library.active_id.is_null();
    let mut selected = None;
    for raw in &mut library.sites {
        let mut record: BTreeMap<String, Box<RawValue>> = serde_json::from_str(raw.get()).ok()?;
        let mut item: BTreeMap<String, Box<RawValue>> =
            serde_json::from_str(record.get("item")?.get()).ok()?;
        let item_id: String = serde_json::from_str(item.get("id")?.get()).ok()?;
        if library.active_id.as_str() == Some(item_id.as_str()) {
            found_active = true;
        }
        if item_id != id {
            continue;
        }
        if serde_json::from_str::<String>(item.get("draftHash")?.get()).ok()? != draft {
            return None;
        }
        if let Some(slug) = slug {
            let previous: Value = serde_json::from_str(raw.get()).ok()?;
            sites_library::unpublished_slug(&previous)?;
            item.insert("slug".into(), serde_json::value::to_raw_value(slug).ok()?);
        }
        for (field, value) in [
            ("title", title),
            ("description", description),
            ("updatedAt", timestamp),
        ] {
            item.insert(field.into(), serde_json::value::to_raw_value(value).ok()?);
        }
        let updated = serde_json::value::to_raw_value(&item).ok()?;
        selected = sites_library::item(&serde_json::from_str(updated.get()).ok()?);
        record.insert("item".into(), updated);
        *raw = serde_json::value::to_raw_value(&record).ok()?;
    }
    if !found_active {
        return None;
    }
    let bytes = serde_json::to_vec(&library).ok()?;
    if bytes.len() > 4 * 1024 * 1024 {
        return None;
    }
    Some((bytes, selected?))
}

pub(crate) fn save(
    storage: &mut impl OrdinarySitesStorage,
    binding: &mut SitesReadBinding,
    params: &Value,
    deadline: Instant,
    local:bool,
) -> Result<Option<Value>, HostError> {
    if !binding.owns_local_writes() {
        return Ok(None);
    }
    let slug = if let Some(raw) = params.get("slug") {
        if !exact(params,&["operation","revision","id","draftHash","title","description","slug"]) {return Err(HostError::Rejected);}
        Some(raw.as_str().ok_or(HostError::Rejected)?)
    } else {
        if !exact(params,&["operation","revision","id","draftHash","title","description"]) {return Err(HostError::Rejected);}
        None
    };
    let title = params["title"].as_str().ok_or(HostError::Rejected)?;
    let description = params["description"].as_str().ok_or(HostError::Rejected)?;
    if !valid_metadata(title, description, slug) {
        return Err(HostError::Rejected);
    }
    let Some(review) = binding.pending_review() else {
        return Ok(None);
    };
    let selection = &review["selection"];
    if selection.is_null() {
        return Ok(None);
    }
    if review["revision"] != params["revision"]
        || selection["id"] != params["id"]
        || selection["draftHash"] != params["draftHash"]
    {
        return Err(HostError::Stale);
    }
    if !storage
        .sites_cold_selection_available()
        .map_err(|_| HostError::Rejected)?
    {
        return Ok(None);
    }
    let id = params["id"].as_str().ok_or(HostError::Rejected)?;
    let hash = params["draftHash"].as_str().ok_or(HostError::Rejected)?;
    let library = storage
        .sites_library()
        .map_err(|_| HostError::Rejected)?
        .ok_or(HostError::Stale)?;
    if !binding.matches_revision(Some(&library)) {
        return Err(HostError::Stale);
    }
    let bytes = storage
        .sites_bundle(id, hash)
        .map_err(|_| HostError::Rejected)?
        .ok_or(HostError::Stale)?;
    let digest = Sha256::digest(&bytes);
    let revision = format!("{digest:x}");
    if selection["bundleRevision"].as_str() != Some(&revision) {
        return Err(HostError::Stale);
    }
    let file = selection["file"].as_str();
    let bundle = sites_bundle::read_editor_draft(&bytes, hash, file,local).ok_or(HostError::Stale)?;
    let text = match (file, bundle.file) {
        (None, _) => None,
        (Some(_), sites_bundle::BundleFile::Text(text)) => Some(text),
        _ => return Ok(None),
    };
    let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let Some((next, item)) = updated_library(&library, id, hash, title, description, slug, &now) else {
        return Ok(None);
    };
    let mut receipt = json!({"revision":format!("{:x}",Sha256::digest(&next)),"item":item,"text":text,"file":file,
        "hasStyles":bundle.editable.iter().any(|(path,_)|path=="styles.css")});
    if local {receipt["fileSha1"]=json!(bundle.file_sha1);}
    if Instant::now() >= deadline {
        return Err(HostError::Rejected);
    }
    match storage.sites_save_edit(
        id,
        hash,
        digest.into(),
        Sha256::digest(&library).into(),
        hash,
        &[],
        &next,
    ) {
        Ok(_) => (),
        Err(SitesPublicationError::Rejected) => return Err(HostError::Stale),
        Err(SitesPublicationError::Unknown) => {
            storage.sites_fence_unknown();
            return Err(HostError::UnknownOutcome);
        }
    }
    binding.selected_natively(params, &receipt, &revision);
    Ok(Some(sites_library::with_local_slug(receipt,&next)))
}
