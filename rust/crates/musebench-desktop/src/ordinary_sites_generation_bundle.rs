use super::*;
use sha2::{Digest, Sha256};

impl<S: OrdinarySitesStorage> NativeSites<'_, S> {
    // Bind both ends of generation to the actor's reviewed, in-memory selection.
    // The persisted activeId may still identify the previously opened site.
    fn generation_snapshot(
        &self,
        selection: &(String, String, String),
        deadline: Instant,
    ) -> Result<(Vec<u8>, Vec<u8>, Value), HostError> {
        if Instant::now() >= deadline
            || !self.sites_read.owns_local_writes()
            || !self.storage.sites_available()
            || !self.storage.sites_cold_selection_available().map_err(|_| HostError::Rejected)?
        {
            return Err(HostError::Rejected);
        }
        let (id, revision, draft_hash) = selection;
        let library = self.storage.sites_library()
            .map_err(|_| HostError::Rejected)?.ok_or(HostError::Stale)?;
        if !self.sites_read.matches_revision(Some(&library))
            || format!("{:x}", Sha256::digest(&library)) != *revision
        {
            return Err(HostError::Stale);
        }
        let review = self.sites_read.pending_review().ok_or(HostError::Stale)?;
        if review["revision"] != revision.as_str()
            || review["selection"]["id"] != id.as_str()
            || review["selection"]["draftHash"] != draft_hash.as_str()
        {
            return Err(HostError::Stale);
        }
        let item = self.sites_read.draft_item(
            &json!({"id": id, "draftHash": draft_hash}), Some(&library),
        ).ok_or(HostError::Stale)?;
        let original = self.storage.sites_bundle(id, draft_hash)
            .map_err(|_| HostError::Rejected)?.ok_or(HostError::Stale)?;
        if review["selection"]["bundleRevision"] != format!("{:x}", Sha256::digest(&original)) {
            return Err(HostError::Stale);
        }
        Ok((library, original, item))
    }

    pub(super) fn generation_input(
        &self,
        selection: &(String, String, String),
        deadline: Instant,
    ) -> Result<(String, Vec<(String, Vec<u8>)>, [u8; 32]), HostError> {
        let (library, original, item) = self.generation_snapshot(selection, deadline)?;
        let title = item["title"].as_str().ok_or(HostError::Rejected)?.to_owned();
        let mut files = Vec::new();
        sites_bundle::scan_editor(&original, &selection.2, None, |path, data, _| {
            if Instant::now() >= deadline {
                return None;
            }
            files.push((path.to_owned(), data.to_vec()));
            Some(())
        }).ok_or(HostError::Rejected)?;
        if Instant::now() >= deadline {
            return Err(HostError::Rejected);
        }
        if self.storage.sites_library().map_err(|_| HostError::Rejected)?.as_deref() != Some(library.as_slice()) {
            return Err(HostError::Stale);
        }
        Ok((title, files, Sha256::digest(&original).into()))
    }

    /// Generation cannot dispatch unless its selected draft has a recovery
    /// version or can add one without eviction. Recheck again at publication.
    pub(super) fn check_generation_recovery(
        &self, selection: &(String, String, String), original_digest: [u8; 32],
        deadline: Instant,
    ) -> Result<(), HostError> {
        let (library, original, _) = self.generation_snapshot(selection, deadline)?;
        if <[u8; 32]>::from(Sha256::digest(&original)) != original_digest {
            return Err(HostError::Stale);
        }
        let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        self.replacement_checkpoint(
            &library, &selection.0, &selection.2, &original, "Before Muse build", &now,
        )?;
        if Instant::now() >= deadline { return Err(HostError::Rejected); }
        Ok(())
    }

    pub(super) fn commit_generation(
        &mut self,
        selection: &(String, String, String),
        original_digest: [u8; 32],
        files: Vec<(String, Vec<u8>)>,
        current: impl Fn() -> bool,
        deadline: Instant,
    ) -> Result<Value, HostError> {
        let valid = || Instant::now() < deadline && current();
        if !valid() || files.is_empty() || files.len() > 200
            || files.iter().any(|(_, data)| data.len() > 5 * 1024 * 1024)
        {
            return Err(HostError::Rejected);
        }
        let (library, original, _) = self.generation_snapshot(selection, deadline)?;
        let digest: [u8; 32] = Sha256::digest(&original).into();
        if digest != original_digest {
            return Err(HostError::Stale);
        }
        let (id, _, old) = selection;
        let (mut bundle, text, file_sha1) = sites_edit::folder_bundle(files).ok_or(HostError::Rejected)?;
        if bundle.hash != *old {
            self.reuse_local_bundle(id, &mut bundle)?;
        }
        let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let checkpoint = if bundle.hash != *old {
            self.replacement_checkpoint(&library, id, old, &original, "Before Muse build", &now)?
        } else {
            None
        };
        let (next, item) = sites_edit::update_draft(checkpoint.as_deref().unwrap_or(&library), id, old, &bundle.hash, &now, Some("muse"))
            .ok_or(HostError::Rejected)?;
        if !valid() {
            return Err(HostError::Rejected);
        }
        let raw_hash = self.storage.sites_save_edit(
            id, old, original_digest, Sha256::digest(&library).into(),
            &bundle.hash, &bundle.bytes, &next,
        ).map_err(|e| self.sites_write_error(e))?;
        let receipt = json!({"revision":format!("{:x}",Sha256::digest(&next)),"item":item,"file":"index.html","fileSha1":file_sha1,"text":text,"hasStyles":bundle.has_styles});
        self.sites_read.selected_natively(
            &json!({"operation":"open"}), &receipt,
            &raw_hash.iter().map(|b| format!("{b:02x}")).collect::<String>(),
        );
        Ok(sites_library::with_local_slug(receipt, &next))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::tests::{fixture_directory, open_test_profile};
    use std::{path::Path, time::Duration};

    #[::core::prelude::v1::test]
    fn sites_generation_publication_preserves_reviewed_draft_and_saved_history() {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let directory = fixture_directory(&repo);
        let profile = open_test_profile(&directory, "--new-native-data-dir");
        let mut storage = OrdinaryLocalSites::open(profile).unwrap();
        let mut binding = SitesReadBinding::default();
        let mut actor = NativeSites { storage: &mut storage, sites_read: &mut binding };
        let deadline = Instant::now() + Duration::from_secs(45);
        actor.try_request_sized(&json!({"operation":"list"}), deadline, true).unwrap().unwrap();
        let created = actor.try_request_sized(&json!({
            "operation":"create", "revision":null, "title":"Original site", "template":"blank"
        }), deadline, true).unwrap().unwrap();
        let id = created["item"]["id"].as_str().unwrap().to_owned();
        let hash = created["item"]["draftHash"].as_str().unwrap().to_owned();
        let version = actor.try_request_sized(&json!({
            "operation":"saveVersion", "revision":created["revision"], "id":id,
            "draftHash":hash, "label":"Before Muse", "expectedLatest":null
        }), deadline, true).unwrap().unwrap();
        let selection = (id.clone(), version["revision"].as_str().unwrap().to_owned(), hash.clone());
        let before = actor.storage.sites_library().unwrap().unwrap();
        let original = actor.storage.sites_bundle(&id, &hash).unwrap().unwrap();
        let (title, files, digest) = actor.generation_input(&selection, deadline).unwrap();
        assert_eq!(title, "Original site");
        assert_eq!(digest, <[u8;32]>::from(Sha256::digest(&original)));
        assert!(files.iter().any(|(path, data)| path == "index.html" && !data.is_empty()));
        let generated = || vec![("index.html".to_owned(), b"<!doctype html><title>Generated</title>".to_vec())];
        let stale = (id.clone(), selection.1.clone(), "0".repeat(64));
        assert!(actor.generation_input(&stale, deadline).is_err());
        assert!(actor.commit_generation(&stale, digest, generated(), || true, deadline).is_err());
        assert!(actor.commit_generation(&selection, [0;32], generated(), || true, deadline).is_err());
        assert!(actor.commit_generation(&selection, digest, generated(), || false, deadline).is_err());
        assert!(actor.commit_generation(&selection, digest, vec![("../index.html".to_owned(), b"invalid".to_vec())], || true, deadline).is_err());
        assert_eq!(actor.storage.sites_library().unwrap().unwrap(), before);
        assert_eq!(actor.storage.sites_bundle(&id, &hash).unwrap().unwrap(), original);
        let committed = actor.commit_generation(&selection, digest, generated(), || true, deadline).unwrap();
        assert_eq!(committed["item"]["id"], id);
        assert_eq!(committed["text"], "<!doctype html><title>Generated</title>");
        assert_ne!(committed["item"]["draftHash"], hash);
        assert!(actor.commit_generation(&selection, digest, generated(), || true, deadline).is_err());
        let old_library: Value = serde_json::from_slice(&before).unwrap();
        let new_library: Value = serde_json::from_slice(&actor.storage.sites_library().unwrap().unwrap()).unwrap();
        assert_eq!(new_library["sites"][0]["item"]["source"], "muse");
        assert_eq!(new_library["sites"][0]["versions"], old_library["sites"][0]["versions"]);
        assert_eq!(actor.storage.sites_bundle(&id, &hash).unwrap().unwrap(), original);
        let reopened = (id, committed["revision"].as_str().unwrap().to_owned(), committed["item"]["draftHash"].as_str().unwrap().to_owned());
        assert_eq!(actor.generation_input(&reopened, deadline).unwrap().1, generated());
    }
}
