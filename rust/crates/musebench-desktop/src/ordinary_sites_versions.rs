//! Local version inspection and selective or whole-draft recovery. Saved versions
//! remain immutable. A draft that isn't already in history is saved in the
//! same library replacement that selects the requested bundle.
use super::*;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
#[path="ordinary_sites_diff.rs"] mod diff;

pub(super) fn is_retirement(p: &Value) -> bool {
    matches!(p["operation"].as_str(), Some("reviewRetireVersion" | "retireVersion"))
}
pub(super) fn is_request(p: &Value) -> bool {
    is_retirement(p) || matches!(p["operation"].as_str(), Some("compareVersion" | "versionFile" | "versionDiff" | "restoreFile" | "restoreFiles" | "restoreDraft"))
}

struct File {
    size: usize,
    sha256: String,
    content: Option<Vec<u8>>,
}

fn inspect(bytes: &[u8], hash: &str, file: Option<&str>, retain: bool, deadline: Instant)
    -> Result<(sites_bundle::DraftBundle, BTreeMap<String, File>), HostError>
{
    let mut rows = BTreeMap::new();
    let bundle = sites_bundle::scan_editor(bytes, hash, file, |path, data, sha| {
        if Instant::now() >= deadline { return None; }
        rows.insert(path.to_owned(), File {
            size: data.len(),
            sha256: sha.to_owned(),
            content: retain.then(||data.to_vec()),
        });
        Some(())
    }).ok_or(HostError::Stale)?;
    Ok((bundle, rows))
}

// A selection uses positions in the complete comparison, independent of any
// filters or page offsets. Rebuild that same order from both pinned bundles.
fn ordered_paths(current: &BTreeMap<String, File>, target: &BTreeMap<String, File>) -> Vec<String> {
    let mut paths = current.keys().chain(target.keys()).cloned().collect::<Vec<_>>();
    paths.sort_unstable_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
    paths.dedup();
    paths
}

fn merge_selection(
    mut current: BTreeMap<String, File>, mut target: BTreeMap<String, File>,
    indices: &[usize], removals: &[usize],
) -> Result<Vec<(String, Vec<u8>)>, HostError> {
    let paths = ordered_paths(&current, &target);
    if indices.last().is_none_or(|i| *i >= paths.len()) || indices.windows(2).any(|pair|pair[0] >= pair[1]) {
        return Err(HostError::Rejected);
    }
    // A missing row on the version side cannot silently turn a restore into
    // a deletion. Require the independently reviewed list of removals.
    if !indices.iter().copied().filter(|&i| !target.contains_key(&paths[i])).eq(removals.iter().copied()) {
        return Err(HostError::Rejected);
    }
    let mut files = Vec::new();
    let mut bytes = 0;
    for (i,path) in paths.into_iter().enumerate() {
        let before = current.remove(&path);
        let after = target.remove(&path);
        let result = if indices.binary_search(&i).is_ok() {
            if before.as_ref().zip(after.as_ref()).is_some_and(|(a,b)|a.sha256 == b.sha256)
                || path == "index.html" && after.is_none() {
                return Err(HostError::Rejected);
            }
            after
        } else {
            before
        };
        if let Some(file) = result {
            bytes += file.size;
            if files.len() >= 200 || bytes > 25 * 1024 * 1024 { return Err(HostError::Rejected); }
            files.push((path,file.content.ok_or(HostError::Rejected)?));
        }
    }
    Ok(files)
}

impl<S: OrdinarySitesStorage> NativeSites<'_, S> {
    pub(super) fn retire_local_version(
        &mut self, profile: Arc<OrdinaryProfile>, p: &Value, deadline: Instant,
    ) -> Result<Value, HostError> {
        let reviewing = p["operation"] == "reviewRetireVersion";
        let mut keys = vec!["operation", "revision", "id", "draftHash", "versionId", "versionHash"];
        if reviewing {
            self.sites_read.clear_retirement_review();
        } else if p["operation"] == "retireVersion" {
            keys.push("digest");
        } else { return Err(HostError::Rejected); }
        if !exact(p, &keys) || Instant::now() >= deadline || !self.storage.sites_available()
            || !self.sites_read.owns_local_writes()
            || !self.storage.sites_cold_selection_available().map_err(|_| HostError::Rejected)?
        { return Err(HostError::Rejected); }

        let id = p["id"].as_str().ok_or(HostError::Rejected)?;
        let draft = p["draftHash"].as_str().ok_or(HostError::Rejected)?;
        let target = p["versionHash"].as_str().ok_or(HostError::Rejected)?;
        let version_id = p["versionId"].as_str().ok_or(HostError::Rejected)?;
        let request = json!({"operation":"versions","revision":p["revision"],"id":id,"draftHash":draft});
        let library = self.storage.sites_library().map_err(|_| HostError::Rejected)?.ok_or(HostError::Stale)?;
        if !self.sites_read.admits(&request) || !self.sites_read.has_saved_version(p, Some(&library)) {
            return Err(HostError::Stale);
        }
        let history = self.sites_read.project(&request, Some(&library)).ok_or(HostError::Stale)?;
        let mut matching = history["versions"].as_array().ok_or(HostError::Stale)?
            .iter().filter(|row| row["id"] == version_id);
        let version = matching.next().ok_or(HostError::Stale)?;
        if matching.next().is_some() || version["hash"] != target { return Err(HostError::Stale); }

        // A separately saved launch selection may still need this version.
        let setup = musebench_platform::ordinary_profile::SavedSiteSetup::read(profile, id)
            .map_err(|_| HostError::Rejected)?;
        if setup.warning || setup.value.version_id == version_id {
            return Err(HostError::Conflict);
        }
        let selected = self.sites_read.pending_review().ok_or(HostError::Stale)?;
        let current = self.storage.sites_bundle(id, draft).map_err(|_| HostError::Rejected)?.ok_or(HostError::Stale)?;
        let current_sha = Sha256::digest(&current);
        if selected["revision"] != p["revision"] || selected["selection"]["id"] != id
            || selected["selection"]["draftHash"] != draft
            || selected["selection"]["bundleRevision"] != format!("{current_sha:x}")
        { return Err(HostError::Stale); }

        let archived = self.storage.sites_bundle(id, target).map_err(|_| HostError::Rejected)?.ok_or(HostError::Stale)?;
        sites_bundle::read_editor_draft(&current, draft, None, true).ok_or(HostError::Stale)?;
        let retained = sites_bundle::read_editor_draft(&archived, target, None, true).ok_or(HostError::Stale)?;
        if version["bytes"].as_u64() != Some(retained.total as u64)
            || version["fileCount"].as_u64() != Some(retained.count as u64)
        { return Err(HostError::Stale); }
        let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let (next, result) = sites_edit::retire_version(&library, p, &now).ok_or(HostError::Conflict)?;
        let mut digest = Sha256::new();
        digest.update(b"MuseBench Sites retirement v1");
        digest.update(Sha256::digest(&library));
        digest.update(&current_sha);
        digest.update(Sha256::digest(&archived));
        digest.update(id.as_bytes());
        digest.update(version_id.as_bytes());
        let review = format!("{:x}", digest.finalize());
        if Instant::now() >= deadline { return Err(HostError::Stale); }
        if reviewing {
            self.sites_read.set_retirement_review(review.clone());
            return Ok(json!({"revision":p["revision"],"item":history["item"],"version":version,"digest":review}));
        }
        if p["digest"] != review || !self.sites_read.take_retirement_review(&review) {
            return Err(HostError::Stale);
        }

        // Preserve the exact bundle bytes and selected draft identity. Only the
        // reviewed library index changes, through the usual owned CAS.
        self.storage.sites_save_edit(id,draft,current_sha.into(),Sha256::digest(&library).into(),
            draft,&[],&next).map_err(|e|self.sites_write_error(e))?;
        self.sites_read.version_saved(p,&result);
        Ok(result)
    }

    pub(super) fn local_version(&mut self, p: &Value, deadline: Instant) -> Result<Value, HostError> {
        let mut keys = vec!["operation", "revision", "id", "draftHash", "versionId", "versionHash"];
        match p["operation"].as_str() {
            Some("versionFile" | "versionDiff") => keys.extend(["review", "file"]),
            Some("restoreFile") => keys.extend(["review", "file", "resultHash"]),
            Some("restoreFiles" | "restoreDraft") => keys.extend(["review", "indices", "removals", "resultHash"]),
            Some("compareVersion") => (),
            _ => return Err(HostError::Rejected),
        }
        if !exact(p, &keys) || Instant::now() >= deadline || !self.storage.sites_available()
            || !self.sites_read.owns_local_writes()
            || !self.storage.sites_cold_selection_available().map_err(|_| HostError::Rejected)? {
            return Err(HostError::Rejected);
        }
        let id = p["id"].as_str().ok_or(HostError::Rejected)?;
        let draft = p["draftHash"].as_str().ok_or(HostError::Rejected)?;
        let version = p["versionHash"].as_str().ok_or(HostError::Rejected)?;
        let versions_request = json!({"operation":"versions", "revision":p["revision"], "id":id, "draftHash":draft});
        let library = self.storage.sites_library().map_err(|_|HostError::Rejected)?.ok_or(HostError::Stale)?;
        if !self.sites_read.admits(&versions_request)
            || !self.sites_read.has_saved_version(p, Some(&library)) {
            return Err(HostError::Stale);
        }
        let history = self.sites_read.project(&versions_request, Some(&library)).ok_or(HostError::Stale)?;
        let entries = history["versions"].as_array().ok_or(HostError::Rejected)?;
        let mut matching = entries.iter().filter(|row|row["id"] == p["versionId"]);
        let saved = matching.next().ok_or(HostError::Stale)?;
        if matching.next().is_some() || saved["hash"] != version { return Err(HostError::Stale); }
        let selected = self.sites_read.pending_review().ok_or(HostError::Stale)?;
        let current = self.storage.sites_bundle(id, draft).map_err(|_| HostError::Rejected)?.ok_or(HostError::Stale)?;
        let current_sha = Sha256::digest(&current);
        if selected["revision"] != p["revision"] || selected["selection"]["id"] != id
            || selected["selection"]["draftHash"] != draft
            || selected["selection"]["bundleRevision"] != format!("{current_sha:x}") {
            return Err(HostError::Stale);
        }
        let chosen = self.storage.sites_bundle(id, version).map_err(|_| HostError::Rejected)?.ok_or(HostError::Stale)?;
        let mut digest = Sha256::new();
        digest.update(Sha256::digest(&library));
        digest.update(&current_sha);
        digest.update(Sha256::digest(&chosen));
        digest.update(id.as_bytes());
        digest.update(p["versionId"].as_str().ok_or(HostError::Rejected)?.as_bytes());
        let review = format!("{:x}", digest.finalize());
        if p["operation"] != "compareVersion" && p["review"] != review {
            return Err(HostError::Stale);
        }
        if p["operation"] == "restoreFile" {
            let file = p["file"].as_str().ok_or(HostError::Rejected)?;
            let mut replacement = None;
            sites_bundle::scan_editor(&chosen,version,None,|path,data,_| {
                if Instant::now() >= deadline { return None; }
                if path == file { replacement = Some(data.to_vec()); }
                Some(())
            }).ok_or(HostError::Stale)?;
            let replacement = replacement.ok_or(HostError::Rejected)?;
            let mut files = Vec::new();
            let original = sites_bundle::scan_editor(&current,draft,None,|path,data,_| {
                if Instant::now() >= deadline { return None; }
                if path != file {
                    files.push((path.to_owned(),data.to_vec()));
                } else if data == replacement.as_slice() {
                    return None;
                }
                Some(())
            }).ok_or(HostError::Stale)?;
            files.push((file.to_owned(),replacement));
            let open = if sites_bundle::editable_path(file) { file } else { "index.html" };
            let label = format!("Before restoring a file from version {}",saved["number"]);
            let mut receipt = self.save_changed_files(p,&library,entries,current_sha.into(),original,
                files,open,Some(&label),deadline)?;
            receipt["restored"] = json!({"path":file,"review":review,"versionHash":version,
                "resultHash":p["resultHash"],"open":open});
            return Ok(receipt);
        }
        if p["operation"] == "versionDiff" {
            let result = diff::compare(p, &current, &chosen, deadline)?;
            let after = self.storage.sites_library().map_err(|_|HostError::Rejected)?;
            if Instant::now() >= deadline || !self.sites_read.matches_revision(after.as_deref()) {
                return Err(HostError::Stale);
            }
            return Ok(result);
        }
        let file = if p["operation"] == "versionFile" {
            p["file"].as_str().ok_or(HostError::Rejected)?
        } else { "index.html" };
        let batch = p["operation"] == "restoreFiles";
        let (target, target_files) = inspect(&chosen, version, (!batch).then_some(file), batch, deadline)?;
        if saved["fileCount"].as_u64().is_some_and(|n| n != target.count as u64)
            || saved["bytes"].as_u64().is_some_and(|n| n != target.total as u64)
        {
            return Err(HostError::Stale);
        }
        if p["operation"] == "versionFile" {
            let sites_bundle::BundleFile::Text(text) = target.file else { return Err(HostError::Rejected); };
            let after = self.storage.sites_library().map_err(|_|HostError::Rejected)?;
            if Instant::now() >= deadline || !self.sites_read.matches_revision(after.as_deref()) {
                return Err(HostError::Stale);
            }
            return Ok(json!({"revision":p["revision"],"itemId":id,"draftHash":draft,
                "versionId":p["versionId"],"versionHash":version,"file":file,"present":true,"text":text}));
        }
        let (original, current_files) = inspect(&current, draft, None, batch, deadline)?;
        let backup = !entries.iter().any(|v| v["hash"] == draft);
        if p["operation"] == "compareVersion" {
            let paths = ordered_paths(&current_files, &target_files);
            let files = paths.iter().map(|path| {
                let before = current_files.get(path);
                let after = target_files.get(path);
                let same = before.zip(after).is_some_and(|(a,b)| a.sha256 == b.sha256);
                let readable = target.editable.iter().any(|(name,_)| name == path);
                json!({"path":path,"draftBytes":before.map(|f|f.size),"versionBytes":after.map(|f|f.size),
                    "draftSha256":before.map(|f|&f.sha256),"versionSha256":after.map(|f|&f.sha256),
                    "same":same,"readable":readable,"comparable":!same && sites_bundle::editable_path(path)})
            }).collect::<Vec<_>>();
            let after = self.storage.sites_library().map_err(|_|HostError::Rejected)?;
            if Instant::now() >= deadline || !self.sites_read.matches_revision(after.as_deref()) {
                return Err(HostError::Stale);
            }
            return Ok(json!({"owner":{"id":id,"revision":p["revision"],"draftHash":draft},
                "versionId":p["versionId"],"versionHash":version,"files":files,"review":review,
                "backup":backup,"number":saved["number"]}));
        }
        if draft == version || (backup && entries.len() >= 30) {
            return Err(HostError::Rejected);
        }
        let indices: Vec<usize> = serde_json::from_value(p["indices"].clone()).map_err(|_|HostError::Rejected)?;
        let removals: Vec<usize> = serde_json::from_value(p["removals"].clone()).map_err(|_|HostError::Rejected)?;
        if batch {
            let files = merge_selection(current_files, target_files, &indices, &removals)?;
            drop((current,chosen));
            let label = format!("Before applying selected changes from version {}",saved["number"]);
            let mut receipt = self.save_changed_files(p,&library,entries,current_sha.into(),original,
                files,"index.html",Some(&label),deadline)?;
            receipt["restored"] = json!({"indices":indices,"removals":removals,"review":review,
                "resultHash":p["resultHash"],"versionHash":version,"open":"index.html"});
            return Ok(receipt);
        }
        // The full restore swaps the draft pointer to an immutable bundle.
        // Rebuild the reviewed path list here too, so a stale or partial
        // selection cannot silently replace the entire draft.
        let paths = ordered_paths(&current_files, &target_files);
        let mut changed = Vec::new();
        let mut removed = Vec::new();
        for (i, path) in paths.iter().enumerate() {
            let before = current_files.get(path);
            let after = target_files.get(path);
            if !before.zip(after).is_some_and(|(a, b)| a.sha256 == b.sha256) {
                changed.push(i);
            }
            if after.is_none() {
                removed.push(i);
            }
        }
        if indices != changed || removals != removed || p["resultHash"] != version {
            return Err(HostError::Stale);
        }
        let sites_bundle::BundleFile::Text(text) = target.file else { return Err(HostError::Rejected); };
        let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let backed_up = if backup {
            let next_id = sites_edit::native_id().ok_or(HostError::Rejected)?;
            let input = json!({"id":id,"draftHash":draft,
                "label":format!("Draft before restoring version {}", saved["number"]),
                "expectedLatest":entries.first().map(|v|&v["id"])});
            Some(sites_edit::add_version(&library, &input, &next_id, &now, original.count, original.total)
                .ok_or(HostError::Rejected)?.0)
        } else { None };
        let (next, item) = sites_edit::edit_library(backed_up.as_deref().unwrap_or(&library),
            id, draft, version, &now).ok_or(HostError::Rejected)?;
        if Instant::now() >= deadline { return Err(HostError::Rejected); }
        let raw = self.storage.sites_save_edit(id, draft, current_sha.into(), Sha256::digest(&library).into(),
            version, &chosen, &next).map_err(|e| self.sites_write_error(e))?;
        let result = json!({"revision":format!("{:x}",Sha256::digest(&next)), "item":item,
            "file":"index.html", "text":text,"fileSha1":target.file_sha1,
            "hasStyles":target.editable.iter().any(|(name,_)|name=="styles.css")});
        let pinned = raw.iter().map(|v| format!("{v:02x}")).collect::<String>();
        self.sites_read.selected_natively(&json!({"operation":"open"}), &result, &pinned);
        Ok(sites_library::with_local_slug(result, &next))
    }
}
