use super::*;
use sha2::{Digest, Sha256};

impl<S: OrdinarySitesStorage> NativeSites<'_, S> {
    /// The caller retains the one-use OS directory grant until the publication returns.
    pub(super) fn save_folder(
        &mut self,
        revision: Option<String>,
        replace: Option<(String, String)>,
        name: &str,
        files: Vec<(String, Vec<u8>)>,
        current: impl Fn() -> bool,
        deadline: Instant,
    ) -> Result<Value, HostError> {
        self.save_import(
            revision, replace, name, "folder", "", files, current, deadline,
        )
    }

    pub(super) fn save_import(
        &mut self,
        revision: Option<String>,
        replace: Option<(String, String)>,
        name: &str,
        source: &str,
        description: &str,
        files: Vec<(String, Vec<u8>)>,
        mut current: impl FnMut() -> bool,
        deadline: Instant,
    ) -> Result<Value, HostError> {
        let mut valid = || Instant::now() < deadline && current();
        if !valid()
            || !self.sites_read.owns_local_writes()
            || !self.storage.sites_available()
            || !self
                .storage
                .sites_cold_selection_available()
                .map_err(|_| HostError::Rejected)?
        {
            return Err(HostError::Rejected);
        }
        let saved = self
            .storage
            .sites_library()
            .map_err(|_| HostError::Rejected)?;
        let digest = saved.as_deref().map(Sha256::digest);
        if !self.sites_read.matches_revision(saved.as_deref())
            || digest.as_ref().map(|d| format!("{d:x}")) != revision
        {
            return Err(HostError::Stale);
        }
        let (mut bundle, text, file_sha1) = sites_edit::folder_bundle(files).ok_or(HostError::Rejected)?;
        let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let (library, item, operation, raw_hash) = if let Some((id, old)) = replace {
            let review = self.sites_read.pending_review().ok_or(HostError::Stale)?;
            let selection = &review["selection"];
            if review["revision"] != json!(revision)
                || selection["id"] != id
                || selection["draftHash"] != old
            {
                return Err(HostError::Stale);
            }
            let original = self
                .storage
                .sites_bundle(&id, &old)
                .map_err(|_| HostError::Rejected)?
                .ok_or(HostError::Stale)?;
            let old_bytes = Sha256::digest(&original);
            if selection["bundleRevision"] != format!("{old_bytes:x}") {
                return Err(HostError::Stale);
            }
            let library = saved.as_deref().ok_or(HostError::Stale)?;
            let checkpoint = if bundle.hash != old {
                self.reuse_local_bundle(&id, &mut bundle)?;
                self.replacement_checkpoint(
                    library, &id, &old, &original, "Before replacing imported files", &now,
                )?
            } else {
                None
            };
            let (next, item) = sites_edit::update_draft(
                checkpoint.as_deref().unwrap_or(library),
                &id,
                &old,
                &bundle.hash,
                &now,
                Some("folder"),
            )
            .ok_or(HostError::Rejected)?;
            if !valid() {
                return Err(HostError::Rejected);
            }
            let raw_hash = self
                .storage
                .sites_save_edit(
                    &id,
                    &old,
                    old_bytes.into(),
                    digest.ok_or(HostError::Stale)?.into(),
                    &bundle.hash,
                    &bundle.bytes,
                    &next,
                )
                .map_err(|e| self.sites_write_error(e))?;
            (next, item, "open", raw_hash)
        } else {
            let id = sites_edit::native_id().ok_or(HostError::Rejected)?;
            if self.sites_read.needs_cold_open_check() {
                if let Some((active, hash)) = self.sites_read.other_active(saved.as_deref(), &id) {
                    let previous = self
                        .storage
                        .sites_bundle(&active, &hash)
                        .map_err(|_| HostError::Rejected)?
                        .ok_or(HostError::Stale)?;
                    sites_bundle::read_draft(&previous, &hash, None).ok_or(HostError::Stale)?;
                }
            }
            if name.encode_utf16().count() > 160 {
                return Err(HostError::Rejected);
            }
            let (next, item) = sites_edit::add_local_site(
                saved.as_deref(),
                sites_edit::trim_label(name),
                &id,
                &now,
                source,
                description,
                &bundle.hash,
            )
            .ok_or(HostError::Rejected)?;
            if !valid() {
                return Err(HostError::Rejected);
            }
            self.storage
                .sites_create_site(
                    &id,
                    &bundle.hash,
                    digest.map(Into::into),
                    &bundle.bytes,
                    &next,
                )
                .map_err(|e| self.sites_write_error(e))?;
            (next, item, "create", Sha256::digest(&bundle.bytes).into())
        };
        let receipt = json!({"revision":format!("{:x}",Sha256::digest(&library)),"item":item,"file":"index.html","fileSha1":file_sha1,"text":text,"hasStyles":bundle.has_styles});
        self.sites_read.selected_natively(
            &json!({"operation":operation}),
            &receipt,
            &raw_hash
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>(),
        );
        Ok(sites_library::with_local_slug(receipt, &library))
    }
}
