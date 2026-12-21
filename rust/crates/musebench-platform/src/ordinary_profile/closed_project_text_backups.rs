// A protected recovery record can be reviewed even when the original checkout
// is unavailable. Neither the stored label nor a matching pathname grants access
// to a project. The only permitted destination is an explicitly chosen new file.
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct BackupSource {
    directory: [u64; 2],
    project: String,
    path: String,
    branch: Option<String>,
}

fn backup_tag(
    profile: Identity,
    directory: [u64; 2],
    path: &str,
    branch: Option<&str>,
) -> Result<[u8; 32]> {
    // Preserve the original on-disk keys for both private and Git edits.
    let data = serde_json::to_vec(&(
        profile.volume,
        profile.file,
        directory[0],
        directory[1],
        path,
    ))
    .map_err(|_| Unsupported)?;
    let mut digest = Sha256::new();
    if let Some(branch) = branch {
        digest.update(b"checkout-text-v1\0");
        digest.update(data);
        digest.update(branch.as_bytes());
    } else {
        digest.update(data);
    }
    Ok(digest.finalize().into())
}

impl BackupSource {
    fn verify(&self, roots: &OrdinarySourceRoots, tag: &[u8; 32]) -> Result<()> {
        let profile = roots.handles.directories[0].facts.identity;
        if !valid_id(&self.project)
            || self.path.split('/').count() > 32
            || !self.path.split('/').all(eligible_name)
            || !self.path.rsplit('/').next().is_some_and(editable_name)
            || self.branch.as_deref().is_some_and(|branch| {
                branch.is_empty()
                    || branch.len() > 200
                    || !branch
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"/_.-".contains(&b))
            })
            || backup_tag(profile, self.directory, &self.path, self.branch.as_deref())? != *tag
        {
            return Err(Stale);
        }
        Ok(())
    }
}

impl Record {
    fn validate_payload(&self) -> Result<()> {
        for value in [&self.before, &self.after] {
            // Bound the encoded representation before the decoder allocates.
            if value.len() > TEXT_LIMIT.div_ceil(3) * 4 {
                return Err(Unsupported);
            }
            let bytes = Zeroizing::new(STANDARD.decode(value).map_err(|_| Unsupported)?);
            if bytes.len() > TEXT_LIMIT {
                return Err(Unsupported);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn protected_record_payload_rejects_oversize_before_decode() {
    use base64::Engine as _;
    let mut record = Record { identity: [1, 2], committed: true, bom: false, crlf: false,
        before: STANDARD.encode(vec![0; TEXT_LIMIT]), after: String::new(), source: None };
    assert!(record.validate_payload().is_ok());
    record.before = STANDARD.encode(vec![0; TEXT_LIMIT + 1]);
    assert!(record.validate_payload().is_err());
    record.before = "!".repeat(TEXT_LIMIT.div_ceil(3) * 4 + 1);
    assert!(record.validate_payload().is_err());
}

/// A user-reviewed association for a legacy protected record. The selected
/// project is an association chosen now, not proof of its historical owner.
pub struct ProjectTextLegacyLink {
    profile: Arc<OrdinaryProfile>,
    checkout: Option<Arc<exec_turn::EditStamp>>,
    task: String,
    source: BackupSource,
    tag: [u8; 32],
    generation: u64,
    index: usize,
    identity: Identity,
    sealed_digest: String,
    original: Zeroizing<Vec<u8>>,
    replacement: Zeroizing<Vec<u8>>,
}
impl ProjectTextLegacyLink {
    pub fn path(&self) -> &str {
        &self.source.path
    }
    pub fn branch(&self) -> Option<&str> {
        self.source.branch.as_deref()
    }
    pub fn original(&self) -> &[u8] {
        &self.original
    }
    pub fn replacement(&self) -> &[u8] {
        &self.replacement
    }
}

impl OrdinaryProjectDocuments {
    // Hold the selected regular file without write/delete sharing while
    // comparing its exact identity and bytes. Never open a stored label.
    fn legacy_link_file(
        &self,
        generation: u64,
        index: usize,
        deadline: Instant,
    ) -> Result<(String, File, Identity)> {
        let (name, listed) = self.entry(generation, index, false, deadline)?;
        let path = self.edit_path(&name)?;
        let listed_id = file_identity(&listed)?;
        let parent = &self.ancestry.last().ok_or(Stale)?.file;
        let held = nt_open_shared_inner(Some(parent), &name, false, true, Some(1), false)?;
        let identity = file_identity(&held)?;
        check_regular(&held, identity)?;
        if identity != listed_id {
            return Err(Stale);
        }
        Ok((path, held, identity))
    }

    pub fn review_legacy_text_link(
        &self,
        generation: u64,
        index: usize,
        deadline: Instant,
    ) -> Result<ProjectTextLegacyLink> {
        let _slot = exec_turn::offline_slot(&self.roots)?;
        let (path, file, identity) = self.legacy_link_file(generation, index, deadline)?;
        let tag = self.edit_tag(&path)?;
        let store =
            DictationRecoveryStore::open(self.roots.profile.clone()).map_err(recovery_error)?;
        let observed = store.read_project_text(&tag).map_err(recovery_error)?;
        let sealed = observed.text().ok_or(Stale)?;
        let record = open_record(&tag, sealed)?;
        if record.source.is_some()
            || !record.committed
            || record.identity != [identity.volume, identity.file]
        {
            return Err(Stale);
        }
        let (before, after) = record.bytes()?;
        let original = Zeroizing::new(before);
        let replacement = Zeroizing::new(after);
        let (encoding, _) = Encoding::decode(&original)?;
        Encoding::decode(&replacement)?;
        if encoding.bom != record.bom
            || encoding.crlf != record.crlf
            || bounded_bytes(&file, TEXT_LIMIT)? != *replacement
        {
            return Err(Stale);
        }
        let directory = file_identity(&self.ancestry[0].file)?;
        let source = BackupSource {
            directory: [directory.volume, directory.file],
            project: self.project.clone(),
            path,
            branch: self
                .checkout
                .as_ref()
                .map(|stamp| stamp.branch().to_owned()),
        };
        source.verify(&self.roots, &tag)?;
        read_closed_db(&self.roots, deadline, |db| {
            let lease = self.edit_owner(db, deadline)?;
            if let Some(lease) = &lease {
                lease.verify(&self.roots, deadline)?;
            }
            if file_identity(&file)? != identity
                || bounded_bytes(&file, TEXT_LIMIT)? != *replacement
            {
                return Err(Stale);
            }
            Ok(())
        })?;
        self.verify(deadline)?;
        if store
            .read_project_text(&tag)
            .map_err(recovery_error)?
            .text()
            != Some(sealed)
        {
            return Err(Stale);
        }
        Ok(ProjectTextLegacyLink {
            profile: self.roots.profile.clone(),
            checkout: self.checkout.clone(),
            task: self.task.clone(),
            source,
            tag,
            generation,
            index,
            identity,
            sealed_digest: text_digest(sealed.as_bytes()),
            original,
            replacement,
        })
    }

    /// Revalidate the selected owner and exact record, then atomically update
    /// only its protected metadata. The project file is never modified.
    pub fn link_legacy_text(
        &self,
        review: &ProjectTextLegacyLink,
        deadline: Instant,
        current: impl Fn() -> bool,
    ) -> Result<()> {
        if !current()
            || !Arc::ptr_eq(&review.profile, &self.roots.profile)
            || self.task != review.task
            || self.project != review.source.project
            || self.checkout != review.checkout
        {
            return Err(Stale);
        }
        let _slot = exec_turn::offline_slot(&self.roots)?;
        let (path, file, identity) =
            self.legacy_link_file(review.generation, review.index, deadline)?;
        if path != review.source.path
            || identity != review.identity
            || self.edit_tag(&path)? != review.tag
            || bounded_bytes(&file, TEXT_LIMIT)? != *review.replacement
        {
            return Err(Stale);
        }
        review.source.verify(&self.roots, &review.tag)?;
        let mut store =
            DictationRecoveryStore::open(self.roots.profile.clone()).map_err(recovery_error)?;
        let observed = store
            .read_project_text(&review.tag)
            .map_err(recovery_error)?;
        let sealed = observed.text().ok_or(Stale)?;
        if text_digest(sealed.as_bytes()) != review.sealed_digest {
            return Err(Stale);
        }
        let mut record = open_record(&review.tag, sealed)?;
        if record.source.is_some()
            || !record.committed
            || record.identity != [identity.volume, identity.file]
        {
            return Err(Stale);
        }
        let (before, after) = record.bytes()?;
        let before = Zeroizing::new(before);
        let after = Zeroizing::new(after);
        if before.as_slice() != review.original.as_slice()
            || after.as_slice() != review.replacement.as_slice()
        {
            return Err(Stale);
        }
        record.source = Some(BackupSource {
            directory: review.source.directory,
            project: review.source.project.clone(),
            path: review.source.path.clone(),
            branch: review.source.branch.clone(),
        });
        let linked = sealed_record(&review.tag, &record)?;
        let mut committed = false;
        let outcome = read_closed_db(&self.roots, deadline, |db| {
            let lease = self.edit_owner(db, deadline)?;
            if let Some(lease) = &lease {
                lease.verify(&self.roots, deadline)?;
            }
            self.verify(deadline)?;
            if file_identity(&file)? != identity
                || bounded_bytes(&file, TEXT_LIMIT)? != *review.replacement
                || Instant::now() >= deadline
                || !current()
            {
                return Err(Stale);
            }
            store
                .commit_target(&observed, Some(&linked))
                .map_err(recovery_error)?;
            committed = true;
            if let Some(lease) = &lease {
                lease.verify(&self.roots, deadline).map_err(|_| Unknown)?;
            }
            Ok(())
        });
        match outcome {
            Ok(_) => Ok(()),
            Err(_) if committed => Err(Unknown),
            Err(error) => Err(error),
        }
    }

    #[cfg(test)]
    pub(crate) fn fixture_make_text_legacy(
        &self,
        generation: u64,
        index: usize,
        deadline: Instant,
    ) -> Result<()> {
        let _slot = exec_turn::offline_slot(&self.roots)?;
        let (path, file, identity) = self.legacy_link_file(generation, index, deadline)?;
        let tag = self.edit_tag(&path)?;
        let mut store =
            DictationRecoveryStore::open(self.roots.profile.clone()).map_err(recovery_error)?;
        let observed = store.read_project_text(&tag).map_err(recovery_error)?;
        let mut record = open_record(&tag, observed.text().ok_or(Stale)?)?;
        if record.source.is_none()
            || !record.committed
            || record.identity != [identity.volume, identity.file]
            || bounded_bytes(&file, TEXT_LIMIT)? != record.bytes()?.1
        {
            return Err(Stale);
        }
        record.source = None;
        let legacy = sealed_record(&tag, &record)?;
        read_closed_db(&self.roots, deadline, |db| {
            let _lease = self.edit_owner(db, deadline)?;
            store
                .commit_target(&observed, Some(&legacy))
                .map_err(recovery_error)?;
            Ok(())
        })?;
        Ok(())
    }
}

pub struct ProjectTextBackups {
    profile: Arc<OrdinaryProfile>,
    entries: Vec<ProjectTextBackupEntry>,
    legacy: usize,
    unavailable: usize,
}

pub struct ProjectTextBackupEntry {
    source: BackupSource,
    tag: [u8; 32],
    sealed_digest: String,
    id: String,
    committed: bool,
}

impl ProjectTextBackupEntry {
    pub fn path(&self) -> &str {
        &self.source.path
    }
    pub fn project(&self) -> &str {
        &self.source.project
    }
    pub fn branch(&self) -> Option<&str> {
        self.source.branch.as_deref()
    }
    pub fn id(&self) -> &str {
        &self.id
    }
    pub fn committed(&self) -> bool {
        self.committed
    }
}

pub struct ProjectTextBackupReview {
    profile: Arc<OrdinaryProfile>,
    tag: [u8; 32],
    sealed_digest: String,
    original: Zeroizing<Vec<u8>>,
    replacement: Zeroizing<Vec<u8>>,
}

fn backup_current(
    store: &DictationRecoveryStore,
    tag: &[u8; 32],
    digest: &str,
    deadline: Instant,
) -> Result<String> {
    if Instant::now() >= deadline {
        return Err(Stale);
    }
    let record = store.read_project_text(tag).map_err(recovery_error)?;
    let sealed = record.text().ok_or(Stale)?;
    if text_digest(sealed.as_bytes()) != digest || Instant::now() >= deadline {
        return Err(Stale);
    }
    Ok(sealed.to_owned())
}

impl ProjectTextBackups {
    pub fn entries(&self) -> &[ProjectTextBackupEntry] {
        &self.entries
    }
    pub fn legacy(&self) -> usize {
        self.legacy
    }
    pub fn unavailable(&self) -> usize {
        self.unavailable
    }

    pub fn inspect(profile: Arc<OrdinaryProfile>, deadline: Instant) -> Result<Self> {
        let roots = OrdinarySourceRoots::prepare(profile.clone())?;
        let _slot = exec_turn::offline_slot(&roots)?;
        let store = DictationRecoveryStore::open(profile.clone()).map_err(recovery_error)?;
        let mut list = Self {
            profile,
            entries: Vec::new(),
            legacy: 0,
            unavailable: 0,
        };
        for (tag, sealed) in store.project_text_records().map_err(recovery_error)? {
            if Instant::now() >= deadline {
                return Err(Stale);
            }
            let Ok(mut record) = open_record(&tag, &sealed) else {
                list.unavailable += 1;
                continue;
            };
            let Some(source) = record.source.take() else {
                list.legacy += 1;
                continue;
            };
            if source.verify(&roots, &tag).is_err() {
                list.unavailable += 1;
                continue;
            }
            list.entries.push(ProjectTextBackupEntry {
                source,
                tag,
                sealed_digest: text_digest(sealed.as_bytes()),
                id: text_digest(&tag)[..16].to_owned(),
                committed: record.committed,
            });
        }
        roots.revalidate()?;
        list.entries
            .sort_by(|a, b| a.source.path.cmp(&b.source.path).then(a.tag.cmp(&b.tag)));
        Ok(list)
    }

    pub fn review(&self, index: usize, deadline: Instant) -> Result<ProjectTextBackupReview> {
        let entry = self.entries.get(index).ok_or(Stale)?;
        let roots = OrdinarySourceRoots::prepare(self.profile.clone())?;
        let _slot = exec_turn::offline_slot(&roots)?;
        let store = DictationRecoveryStore::open(self.profile.clone()).map_err(recovery_error)?;
        let sealed = backup_current(&store, &entry.tag, &entry.sealed_digest, deadline)?;
        let record = open_record(&entry.tag, &sealed)?;
        record
            .source
            .as_ref()
            .ok_or(Stale)?
            .verify(&roots, &entry.tag)?;
        let (before, after) = record.bytes()?;
        let original = Zeroizing::new(before);
        let replacement = Zeroizing::new(after);
        for bytes in [&original, &replacement] {
            let text = std::str::from_utf8(bytes).map_err(|_| Unsupported)?;
            if text
                .chars()
                .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
            {
                return Err(Unsupported);
            }
        }
        roots.revalidate()?;
        if Instant::now() >= deadline {
            return Err(Stale);
        }
        Ok(ProjectTextBackupReview {
            profile: self.profile.clone(),
            tag: entry.tag,
            sealed_digest: entry.sealed_digest.clone(),
            original,
            replacement,
        })
    }
}

impl ProjectTextBackupReview {
    pub fn original(&self) -> &[u8] {
        &self.original
    }
    pub fn replacement(&self) -> &[u8] {
        &self.replacement
    }

    pub fn export(
        &self,
        replacement: bool,
        mut output: crate::windows_services::ProjectRecoveryDestination,
        deadline: Instant,
        current: impl Fn() -> bool,
    ) -> Result<usize> {
        use std::io::{Read, Seek, Write};
        let active = || {
            if current() && Instant::now() < deadline {
                Ok(())
            } else {
                Err(Stale)
            }
        };
        active()?;
        let roots = OrdinarySourceRoots::prepare(self.profile.clone())?;
        let _slot = exec_turn::offline_slot(&roots)?;
        let store = DictationRecoveryStore::open(self.profile.clone()).map_err(recovery_error)?;
        backup_current(&store, &self.tag, &self.sealed_digest, deadline)?;
        let payload = if replacement {
            self.replacement()
        } else {
            self.original()
        };
        let file = output.file_mut();
        if file.metadata().map_err(|_| Stale)?.len() != 0 {
            return Err(Stale);
        }
        file.rewind().map_err(|_| Stale)?;
        for chunk in payload.chunks(8192) {
            active()?;
            file.write_all(chunk).map_err(|_| Stale)?;
        }
        active()?;
        file.sync_all().map_err(|_| Stale)?;
        active()?;
        file.rewind().map_err(|_| Stale)?;
        let mut check = Zeroizing::new(vec![0u8; payload.len()]);
        for chunk in check.chunks_mut(8192) {
            active()?;
            file.read_exact(chunk).map_err(|_| Stale)?;
        }
        active()?;
        if check.as_slice() != payload
            || file.metadata().map_err(|_| Stale)?.len() != payload.len() as u64
        {
            return Err(Stale);
        }
        backup_current(&store, &self.tag, &self.sealed_digest, deadline)?;
        roots.revalidate()?;
        active()?;
        output.publish().map_err(|_| Unknown)?;
        Ok(payload.len())
    }
}
