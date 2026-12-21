//! One destination journal for separately reviewed portable exports.
use super::*;

fn category(ids: &[String]) -> Result<&'static str> {
    match ids {
        [id] if id == "sites-local" => Ok("sites"),
        [id] if id == "code-detached" => Ok("code"),
        ids if local_migration_code_store::selects_templates(ids) => Ok("code"),
        [id] if id == local_migration_finance::SELECT => Ok("finance"),
        [id] if id == local_migration_pins::SELECT => Ok("personal-pins"),
        [id] if id == local_migration_preferences::SELECT => Ok("preferences"),
        ids if !ids.is_empty()
            && ids
                .iter()
                .all(|id| id.strip_prefix("work:").is_some_and(valid_work_uuid)) =>
        {
            Ok("work")
        }
        _ => Err(StorageError("UNSUPPORTED")),
    }
}

fn owns(category: &str, root: &str, path: &str, directory: bool) -> bool {
    let top = path.split('/').next().unwrap_or("");
    match (category, root) {
        ("sites", "data") => top == "sites",
        ("sites", "projects") => {
            let mut parts = path.split('/');
            if parts.next() != Some("sites") { return false; }
            let Some(project) = parts.next() else { return directory };
            if !project.strip_prefix("site-").is_some_and(valid_work_uuid) { return false; }
            if directory { parts.next().is_none() } else { parts.eq(["package.json"]) }
        }
        ("work", "data") => top == "work",
        ("work", "new-projects") | ("code", "projects") => top == "musebench-native-workspaces",
        ("finance", "data") => top == "finance" || path == ".ordinary-finance-owner.json",
        ("personal-pins", "data") => !directory && path == "meta-chat-pins.json",
        ("preferences", "data") => path == "settings-local-storage.json",
        ("code", "data") => {
            path == "musebench.sqlite" || matches!(top, "code-images" | "source-objects")
        }
        _ => false,
    }
}

#[test]
fn sites_migration_batch_project_ownership_is_narrow() {
    let project = "sites/site-01234567-1234-1234-1234-123456789abc";
    let package = format!("{project}/package.json");
    let owned = |path: &str, dir| owns("sites", "projects", path, dir);
    assert!(owned("sites", true) && owned(project, true) && owned(&package, false));
    assert!(!owned("sites", false) && !owned(project, false) && !owned(&package, true));
    for invalid in ["sites/site-..", "sites/package.json", "sites/site-123/package.json",
                    &format!("{project}/../package.json"), &format!("{project}/index.js")] {
        assert!(!owned(invalid, false) && !owned(invalid, true));
    }
}

/// Only v1 receipts from the original domain owners can be members. The
/// flattened view is derived in both directions so recovery checks every file
/// before removing the first one, even when a later member was interrupted.
pub(super) fn combine(mut parts: Vec<LocalMigrationReceipt>) -> Result<LocalMigrationReceipt> {
    if parts.len() == 1 {
        return parts.pop().ok_or(StorageError("INVALID"));
    }
    if !(2..=6).contains(&parts.len()) {
        return Err(StorageError("UNSUPPORTED"));
    }
    let first = &parts[0];
    let mut receipt = LocalMigrationReceipt {
        schema_version: 2,
        parts: Vec::new(),
        status: first.status.clone(),
        destination_identity: first.destination_identity.clone(),
        source_snapshot: first.source_snapshot.clone(),
        source_generation: String::new(),
        source_manifest_sha256: String::new(),
        selected_ids: Vec::new(),
        files: Vec::new(),
        directories: Vec::new(),
        planned_directories: Vec::new(),
        code_receipt: None,
        work_receipt: None,
    };
    let mut categories = BTreeSet::new();
    let mut paths = BTreeSet::new();
    let mut originals = BTreeSet::new();
    let mut names = BTreeSet::new();
    let mut bytes = 0u64;
    let mut binding = Vec::new();
    for part in &parts {
        let kind = category(&part.selected_ids)?;
        if part.schema_version != 1
            || !part.parts.is_empty()
            || part.status != receipt.status
            || part.destination_identity != receipt.destination_identity
            || !hash(&part.source_manifest_sha256)
            || !part.source_snapshot.is_absolute()
            || !generation(&part.source_generation)
            || !categories.insert(kind)
            || !originals.insert(&part.source_manifest_sha256)
            || !paths.insert(spelling(&part.source_snapshot))
            || (kind == "work") != part.work_receipt.is_some()
            || (kind == "code") != part.code_receipt.is_some()
        {
            return Err(StorageError("CORRUPT"));
        }
        for file in &part.files {
            if !owns(kind, &file.root, &file.destination, false)
                || !names.insert((file.root.clone(), file.destination.to_ascii_lowercase()))
            {
                return Err(StorageError("CONFLICT"));
            }
            bytes = bytes
                .checked_add(file.bytes)
                .filter(|n| *n <= MAX_BYTES)
                .ok_or(StorageError("UNSUPPORTED"))?;
        }
        for (root, path) in &part.planned_directories {
            if !owns(kind, root, path, true) || !names.insert((root.clone(), path.to_ascii_lowercase())) {
                return Err(StorageError("CONFLICT"));
            }
        }
        for dir in &part.directories {
            if !owns(kind, &dir.root, &dir.destination, true) {
                return Err(StorageError("CORRUPT"));
            }
        }
        binding.push((
            &part.source_snapshot,
            &part.source_generation,
            &part.source_manifest_sha256,
            &part.selected_ids,
        ));
        receipt.selected_ids.extend(part.selected_ids.clone());
        receipt.files.extend(part.files.clone());
        receipt
            .planned_directories
            .extend(part.planned_directories.clone());
        receipt.directories.extend(part.directories.clone());
    }
    receipt.source_manifest_sha256 =
        digest(&serde_json::to_vec(&binding).map_err(|_| StorageError("INVALID"))?);
    receipt.source_generation = receipt.source_manifest_sha256.clone();
    receipt.parts = parts;
    Ok(receipt)
}

pub(super) fn verify_plan(plan: &LocalMigrationReceipt, identity: &str) -> Result<()> {
    if !(2..=6).contains(&plan.parts.len()) || plan.schema_version != 2 {
        return Err(StorageError("CORRUPT"));
    }
    for part in &plan.parts {
        if !part.parts.is_empty() || part.schema_version != 1 {
            return Err(StorageError("CORRUPT"));
        }
        verify_migration_plan(part, identity)?;
    }
    if combine(plan.parts.clone())? != *plan {
        return Err(StorageError("CORRUPT"));
    }
    Ok(())
}

pub(super) fn verify_commit(
    plan: &LocalMigrationReceipt,
    commit: &LocalMigrationReceipt,
    identity: &str,
) -> Result<()> {
    verify_plan(plan, identity)?;
    if plan.parts.len() != commit.parts.len() || commit.schema_version != 2 {
        return Err(StorageError("CORRUPT"));
    }
    for (before, after) in plan.parts.iter().zip(&commit.parts) {
        if !after.parts.is_empty() || after.schema_version != 1 {
            return Err(StorageError("CORRUPT"));
        }
        verify_migration_plan_commit(before, after, identity)?;
    }
    if combine(commit.parts.clone())? != *commit {
        return Err(StorageError("CORRUPT"));
    }
    Ok(())
}

#[cfg(windows)]
pub(super) fn recover_markers(
    receipt: &mut LocalMigrationReceipt,
    destination: &MigrationDestination,
) -> Result<()> {
    if receipt.parts.is_empty() {
        return local_migration_finance::recover_marker(receipt, destination);
    }
    for part in &mut receipt.parts {
        local_migration_finance::recover_marker(part, destination)?;
    }
    *receipt = combine(std::mem::take(&mut receipt.parts))?;
    Ok(())
}

// Pending outputs disappear when their exclusive delete-pending handle closes.
// A short file visible during cold recovery is therefore not proof of an
// owned in-progress write, even when its inode and intent still match.
fn interrupted_partial_output(intent_matches: bool, expected: u64, observed: u64) -> bool {
    intent_matches && observed < expected
}

// A matching length alone never proves ownership or content. A changed
// identity, missing intent, oversized output or changed digest stays in place.
fn interrupted_output_check(intent_matches: bool, expected: u64, observed: u64, content_matches: bool) -> Result<()> {
    if interrupted_partial_output(intent_matches, expected, observed) {
        Err(StorageError("PARTIAL_OUTPUT"))
    } else if !intent_matches || observed != expected || !content_matches {
        Err(StorageError("CONFLICT"))
    } else { Ok(()) }
}

#[test]
fn interrupted_inventory_rejects_replaced_and_modified_outputs() {
    assert!(interrupted_output_check(true, 0, 0, true).is_ok());
    assert!(interrupted_output_check(true, 8, 8, true).is_ok());
    assert_eq!(interrupted_output_check(true, 8, 0, false).unwrap_err().0, "PARTIAL_OUTPUT");
    assert_eq!(interrupted_output_check(true, 8, 3, false).unwrap_err().0, "PARTIAL_OUTPUT");
    assert_eq!(interrupted_output_check(false, 8, 3, false).unwrap_err().0, "CONFLICT");
    assert_eq!(interrupted_output_check(false, 8, 8, true).unwrap_err().0, "CONFLICT");
    assert_eq!(interrupted_output_check(true, 8, 8, false).unwrap_err().0, "CONFLICT");
    assert_eq!(interrupted_output_check(true, 8, 9, true).unwrap_err().0, "CONFLICT");
}

#[test]
fn interrupted_partial_outputs_are_quarantined_at_every_length() {
    assert!(interrupted_partial_output(true, 8, 0));
    assert!(interrupted_partial_output(true, 8, 3));
    assert!(!interrupted_partial_output(true, 8, 8));
    assert!(!interrupted_partial_output(true, 0, 0));
    assert!(!interrupted_partial_output(false, 8, 3));
}

#[cfg(all(test, windows))]
#[test]
fn batch_commit_requires_each_original_part_in_order() {
    let part = |selection: &str, path: &str, source: &str, hash_char: char| LocalMigrationReceipt {
        schema_version: 1, parts: vec![], status: "prepared".into(),
        source_snapshot: PathBuf::from(format!("C:/fixture/{source}")),
        source_generation: "abc".into(), source_manifest_sha256: hash_char.to_string().repeat(64),
        destination_identity: "1:2".into(), selected_ids: vec![selection.into()],
        files: vec![LocalMigrationFileReceipt { root: "data".into(), destination: path.into(),
            sha256: "c".repeat(64), bytes: 8, identity: None }],
        directories: vec![], planned_directories: vec![], code_receipt: None, work_receipt: None,
    };
    let plan = combine(vec![part(local_migration_pins::SELECT, "meta-chat-pins.json", "pins", 'a'),
        part(local_migration_preferences::SELECT, "settings-local-storage.json", "preferences", 'b')]).unwrap();
    assert!(verify_plan(&plan, "1:2").is_ok());
    let mut parts = plan.parts.clone();
    for (i, part) in parts.iter_mut().enumerate() {
        part.status = "committed".into();
        part.files[0].identity = Some(format!("1:{}", i + 3));
    }
    let commit = combine(parts.clone()).unwrap();
    assert!(verify_commit(&plan, &commit, "1:2").is_ok());
    parts.swap(0, 1);
    assert!(verify_commit(&plan, &combine(parts.clone()).unwrap(), "1:2").is_err());
    assert!(verify_commit(&plan, &parts[0], "1:2").is_err());
    assert!(combine(vec![parts[0].clone(), parts[0].clone()]).is_err());
    parts.swap(0, 1);
    parts[1].files[0].sha256 = "d".repeat(64);
    assert!(verify_commit(&plan, &combine(parts).unwrap(), "1:2").is_err());
}

#[cfg(windows)]
pub(super) fn verify_interrupted_inventory(
    plan: &LocalMigrationReceipt,
    destination: &MigrationDestination,
) -> Result<RollbackInventory> {
    let mut held = plan.clone();
    let mut remaining = RollbackInventory::default();
    held.directories.clear();
    for (index, (root, path)) in plan.planned_directories.iter().enumerate() {
        let intent = migration_directory_intent(destination, root, path)?;
        let area = migration_root(root)?;
        let published = destination.migration_directory_identity_at(area, path)
            .map_err(|_| StorageError("PATH_UNSAFE"))?;
        if let Some((record, staging)) = intent.as_ref()
            .and_then(|record| record.staging.as_ref().map(|leaf| (record, leaf)))
        {
            if let Some(identity) = destination.migration_directory_identity_at(area, staging)
                .map_err(|_| StorageError("PATH_UNSAFE"))?
            {
                if published.is_some() || identity != record.identity {
                    return Err(StorageError("CONFLICT"));
                }
                remaining.staged.push((index, staging.clone(), identity.clone()));
                // Staging leaves have no planned children. The same inventory walk
                // as published directories must prove each one is still empty.
                held.directories.push(LocalMigrationDirectoryReceipt {
                    root: root.clone(),
                    destination: staging.clone(),
                    identity,
                });
            }
        }
        if let Some(identity) = published {
            let intent = intent.ok_or(StorageError("CONFLICT"))?;
            if intent.identity != identity {
                return Err(StorageError("CONFLICT"));
            }
            remaining.directories.push((index, identity.clone()));
            held.directories.push(LocalMigrationDirectoryReceipt {
                root: root.clone(),
                destination: path.clone(),
                identity,
            });
        }
    }
    for (index, file) in held.files.iter_mut().enumerate() {
        let root = migration_root(&file.root)?;
        if let Some((identity, size)) = destination
            .migration_file_facts_at(root, &file.destination)
            .map_err(|_| StorageError("PATH_UNSAFE"))?
        {
            let intent = migration_output_intent(destination, &file.root, &file.destination)?
                .ok_or(StorageError("CONFLICT"))?;
            // Legacy or externally changed short files remain quarantined;
            // a newly interrupted pending output is removed on handle close.
            let intent_matches = intent.identity == identity && intent.bytes == file.bytes
                && intent.sha256 == file.sha256;
            // Avoid reading a partial or unowned file to classify it.
            let content_matches = if intent_matches && size == file.bytes {
                destination.migration_file_matches_at(root, &file.destination, &file.sha256, file.bytes)
                    .map_err(|_| StorageError("PATH_UNSAFE"))? == Some(true)
            } else { false };
            interrupted_output_check(intent_matches, file.bytes, size, content_matches)?;
            remaining.files.push((index, identity.clone(), size));
            file.identity = Some(identity);
        }
    }
    verify_receipt_owned_directory_inventory(&held, destination, true)?;
    Ok(remaining)
}

#[cfg(windows)]
pub struct LocalMigrationBatch {
    parts: Vec<LocalMigrationPreparation>,
    choices: Vec<LocalMigrationChoice>,
    summary: String,
}
#[cfg(windows)]
impl LocalMigrationBatch {
    pub fn choices(&self) -> &[LocalMigrationChoice] {
        &self.choices
    }
    pub fn summary(&self) -> &str {
        &self.summary
    }
    pub fn commit(self, ids: &[String]) -> Result<LocalMigrationCommit> {
        self.commit_with_progress(ids, |_, _| true)
    }
    /// Returning false leaves the durable intent available for a reviewed cold rollback.
    pub fn commit_with_progress(
        self,
        ids: &[String],
        progress: impl FnMut(usize, usize) -> bool,
    ) -> Result<LocalMigrationCommit> {
        local_migration_apply::commit_many(self.parts, ids, None, progress)
    }
}

#[cfg(windows)]
pub fn prepare_local_migration_batch(
    sources: Vec<LocalMigrationSourceReview>,
    destination: &Path,
) -> Result<LocalMigrationBatch> {
    if !(2..=6).contains(&sources.len()) {
        return Err(StorageError("UNSUPPORTED"));
    }
    let owner = crate::ordinary_profile::open_migration_destination(destination)
        .map_err(|_| StorageError("PATH_UNSAFE"))?;
    let mut parts = Vec::new();
    let mut choices = Vec::new();
    let mut summary=format!("Destination {}\n\nThese exports leave browser sign-ins, paired devices, provider credentials, external workspaces and scheduled jobs at the source. You can review each included store below.\n",destination.display());
    let mut categories = BTreeSet::new();
    for source in sources {
        let fixture = source
            .source_snapshot()
            .parent()
            .and_then(Path::parent)
            .ok_or(StorageError("PATH_UNSAFE"))?;
        owner
            .check_migration_source_separation(fixture)
            .map_err(|_| StorageError("PATH_UNSAFE"))?;
        let ids: Vec<_> = source
            .choices
            .iter()
            .map(|choice| choice.id.clone())
            .collect();
        if !categories.insert(category(&ids)?) || choices.len() + ids.len() > 128 {
            return Err(StorageError("CONFLICT"));
        }
        summary.push_str(&format!("\n{}\n", source.summary));
        choices.extend(source.choices.clone());
        parts.push(LocalMigrationPreparation {
            summary: source.summary,
            choices: source.choices,
            review: source.review,
            destination: owner.clone(),
            destination_path: destination.to_owned(),
        });
    }
    Ok(LocalMigrationBatch {
        parts,
        choices,
        summary,
    })
}
