//! Read-only observations of the existing disposable snapshot/pointer formats.
//! These observations cannot construct migration, rollback, or ordinary-profile authority.
use super::lease::{identity, io, open, reject_links, Result};
use super::snapshot::{schema, DatabaseReceipt, PROFILE_DATABASES};
use super::{FixtureCapability, JournalStage, OwnedStagePath, ProfileLease, StorageError};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};
#[path = "work_membership.rs"]
mod work_membership;
#[path = "work_item_review.rs"]
mod work_item_review;
#[path = "work_references.rs"]
mod work_references;
#[path = "controller_membership_review.rs"]
mod controller_membership_review;
#[path = "chat_history_review.rs"]
mod chat_history_review;
#[path = "code_draft_review.rs"]
mod code_draft_review;
#[path = "code_draft_reconcile.rs"]
mod code_draft_reconcile;
pub use code_draft_reconcile::{reconcile_migration_drafts, DraftReconciliation, prepare_draft_conflicts, DraftConflictReview, DraftConflict, DraftResolution};

const REGISTRY: &str = include_str!("review_registry.json");
const MAX_FILES: usize = 12000;
const MAX_BYTES: u64 = 256 * 1024 * 1024;
fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn id(value: &str) -> bool {
    value.len() == 32
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn generation(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b) || b == b'-')
}
fn hash(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
// Compare path spellings without replacing invalid OS units with U+FFFD.
// This is a spelling comparison only. Handle identity and link checks remain
// mandatory at the callers that grant access to a path.
fn spelling(path: &Path) -> String {
    use std::fmt::Write as _;
    let mut encoded = String::new();
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        let units: Vec<u16> = path.as_os_str().encode_wide().collect();
        let extended = [92, 92, 63, 92];
        let units = if units.starts_with(&extended) {
            let tail = &units[4..];
            if tail.starts_with(&[85, 78, 67, 92]) {
                let mut unc = vec![92, 92];
                unc.extend_from_slice(&tail[4..]);
                unc
            } else {
                tail.to_vec()
            }
        } else {
            units
        };
        for unit in char::decode_utf16(units) {
            match unit {
                Ok('/') | Ok('\\') => { let _ = write!(encoded, "005c"); }
                Ok(c) => {
                    for lower in c.to_lowercase() {
                        let mut buf = [0u16; 2];
                        for u in lower.encode_utf16(&mut buf) {
                            let _ = write!(encoded, "{u:04x}");
                        }
                    }
                }
                Err(e) => { let _ = write!(encoded, "{:04x}", e.unpaired_surrogate()); }
            }
        }
    }
    #[cfg(not(windows))]
    {
        for byte in path.as_os_str().as_encoded_bytes() {
            let _ = write!(encoded, "{byte:02x}");
        }
    }
    encoded
}
fn relative(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 1024
        && value.split('/').count() <= 32
        && value
            .split('/')
            .all(|p| !p.is_empty() && p != "." && p != ".." && !p.contains(['\\', ':', '\0']))
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RegistryRow {
    store_id: String,
    kind: String,
    relative_paths: Vec<String>,
    disposition: String,
}
#[derive(Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Asset {
    path: String,
    destination: String,
    sha256: String,
    bytes: u64,
    store_id: String,
    kind: String,
    disposition: String,
}
#[derive(Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Manifest {
    schema_version: u32,
    transaction_id: String,
    scope: String,
    registry_fingerprint: String,
    source_generation: String,
    stage_directory: String,
    dbs: Vec<DatabaseReceipt>,
    assets: Vec<Asset>,
    issues: Vec<String>,
    references: Value,
    #[serde(default)]
    work_package: Option<Value>,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Pointer {
    schema_version: u32,
    generation: String,
    profile_directory: String,
    previous_hash: Option<String>,
    transaction_id: Option<String>,
    source_generation: String,
    source_manifest_sha256: String,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Journal {
    schema_version: u32,
    transaction_id: String,
    source_generation: String,
    source_manifest_sha256: String,
    source_stage_id: String,
    predecessor_hash: Option<String>,
    sequence: usize,
    state: String,
}
#[derive(Default, PartialEq, Eq)]
struct DecisionEvidence {
    files: BTreeMap<PathBuf, ((u64, u64), String, u64)>,
    directories: BTreeMap<PathBuf, (u64, u64)>,
    memberships: BTreeMap<PathBuf, Vec<String>>,
}
struct Reader {
    decision_evidence: Option<DecisionEvidence>,
    owner: Arc<ProfileLease>,
    root: PathBuf,
    deadline: Instant,
    bytes: u64,
    files: Vec<File>,
    directories: BTreeMap<PathBuf, File>,
    stages: Vec<JournalStage>,
    sealed_history: Option<chat_history_review::Rows>,
    sealed_code_drafts: Option<code_draft_review::Rows>,
    sealed_membership: BTreeMap<String, controller_membership_review::Rows>,
    draft_reconciliation: code_draft_reconcile::Inputs,
}
impl Reader {
    fn bound(&self) -> Result<()> {
        if Instant::now() >= self.deadline
            || self.files.len() >= MAX_FILES
            || self.bytes > MAX_BYTES
        {
            Err(StorageError("UNSUPPORTED"))
        } else {
            Ok(())
        }
    }
    fn pin(&mut self, directory: &Path) -> Result<()> {
        self.bound()?;
        if !directory.starts_with(&self.root) {
            return Err(StorageError("PATH_UNSAFE"));
        }
        let mut path = self.root.clone();
        for part in directory
            .strip_prefix(&self.root)
            .map_err(|_| StorageError("PATH_UNSAFE"))?
            .components()
        {
            if !matches!(part, std::path::Component::Normal(_)) {
                return Err(StorageError("PATH_UNSAFE"));
            }
            path.push(part);
            if !self.directories.contains_key(&path) {
                reject_links(&path)?;
                let held = open(&path, true, false)?;
                if let Some(evidence) = &mut self.decision_evidence {
                    evidence.directories.insert(path.clone(), identity(&held)?);
                }
                self.directories.insert(path.clone(), held);
            }
        }
        Ok(())
    }
    fn file(&mut self, path: &Path) -> Result<File> {
        self.pin(path.parent().ok_or(StorageError("PATH_UNSAFE"))?)?;
        reject_links(path)?;
        let checked = open(path, false, false)?;
        let mut options = OpenOptions::new();
        options.read(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            options.share_mode(1).custom_flags(0x00200000);
        }
        let file = io(options.open(path))?;
        if identity(&file)? != identity(&checked)? {
            return Err(StorageError("STALE_OWNER"));
        }
        Ok(file)
    }
    fn decision_file(&mut self, path: &Path, file: &File, hash: String, bytes: u64) -> Result<()> {
        if let Some(evidence) = &mut self.decision_evidence {
            let record = (identity(file)?, hash, bytes);
            if evidence.files.get(path).is_some_and(|old| old != &record) {
                return Err(StorageError("STALE_OWNER"));
            }
            evidence.files.insert(path.to_path_buf(), record);
        }
        Ok(())
    }
    fn bytes(&mut self, path: &Path, limit: u64) -> Result<Vec<u8>> {
        self.bound()?;
        let mut file = self.file(path)?;
        let before = io(file.metadata())?;
        if before.len() > limit {
            return Err(StorageError("UNSUPPORTED"));
        }
        let mut bytes = Vec::new();
        io((&mut file).take(limit + 1).read_to_end(&mut bytes))?;
        if bytes.len() as u64 != before.len() || io(file.metadata())?.len() != before.len() {
            return Err(StorageError("CONFLICT"));
        }
        if self.decision_evidence.is_some() { self.decision_file(path, &file, digest(&bytes), bytes.len() as u64)?; }
        self.bytes += bytes.len() as u64;
        self.files.push(file);
        self.bound()?;
        Ok(bytes)
    }
    fn json<T: serde::de::DeserializeOwned>(&mut self, path: &Path) -> Result<(T, String)> {
        let bytes = self.bytes(path, 1024 * 1024)?;
        let value = serde_json::from_slice(&bytes).map_err(|_| StorageError("CORRUPT"))?;
        Ok((value, digest(&bytes)))
    }
    fn canonical<T: serde::de::DeserializeOwned + Serialize>(
        &mut self,
        path: &Path,
    ) -> Result<(T, String)> {
        let bytes = self.bytes(path, 65536)?;
        let value: T = serde_json::from_slice(&bytes).map_err(|_| StorageError("CORRUPT"))?;
        if serde_json::to_vec(&value).map_err(|_| StorageError("CORRUPT"))? != bytes {
            return Err(StorageError("CORRUPT"));
        }
        Ok((value, digest(&bytes)))
    }
    fn payload(&mut self, path: &Path, asset: &Asset) -> Result<()> {
        self.bound()?;
        if asset.bytes > MAX_BYTES - self.bytes {
            return Err(StorageError("UNSUPPORTED"));
        }
        let mut file = self.file(path)?;
        if io(file.metadata())?.len() != asset.bytes {
            return Err(StorageError("CORRUPT"));
        }
        let mut sha = Sha256::new();
        let mut buffer = [0u8; 65536];
        let mut count = 0;
        loop {
            self.bound()?;
            let n = io(file.read(&mut buffer))?;
            if n == 0 {
                break;
            }
            count += n as u64;
            if count > asset.bytes {
                return Err(StorageError("CONFLICT"));
            }
            sha.update(&buffer[..n]);
        }
        if count != asset.bytes
            || format!("{:x}", sha.finalize()) != asset.sha256
            || io(file.metadata())?.len() != count
        {
            return Err(StorageError("CORRUPT"));
        }
        if self.decision_evidence.is_some() { self.decision_file(path, &file, asset.sha256.clone(), count)?; }
        self.bytes += count;
        self.files.push(file);
        Ok(())
    }
    fn names(&mut self, directory: &Path, max: usize) -> Result<Vec<String>> {
        self.pin(directory)?;
        let mut names = Vec::new();
        for entry in io(fs::read_dir(directory))? {
            self.bound()?;
            let entry = io(entry)?;
            names.push(
                entry
                    .file_name()
                    .into_string()
                    .map_err(|_| StorageError("PATH_UNSAFE"))?,
            );
            if names.len() > max {
                return Err(StorageError("UNSUPPORTED"));
            }
        }
        names.sort();
        if let Some(evidence) = &mut self.decision_evidence {
            if evidence.memberships.get(directory).is_some_and(|old| old != &names) {
                return Err(StorageError("STALE_OWNER"));
            }
            evidence.memberships.insert(directory.to_path_buf(), names.clone());
        }
        Ok(names)
    }
    fn membership(&mut self, stage: &Path, expected: &BTreeSet<String>) -> Result<()> {
        let mut pending = vec![String::new()];
        let mut files = BTreeSet::new();
        let mut entries = 0;
        while let Some(rel) = pending.pop() {
            let directory = stage.join(&rel);
            for name in self.names(&directory, 10000)? {
                entries += 1;
                if entries > 12000 {
                    return Err(StorageError("UNSUPPORTED"));
                }
                let next = if rel.is_empty() {
                    name
                } else {
                    format!("{rel}/{name}")
                };
                if !relative(&next) {
                    return Err(StorageError("PATH_UNSAFE"));
                }
                let path = stage.join(&next);
                reject_links(&path)?;
                let meta = io(fs::symlink_metadata(&path))?;
                if meta.is_dir() {
                    if next != "data"
                        && next != "opaque"
                        && !expected
                            .iter()
                            .any(|file| file.starts_with(&(next.clone() + "/")))
                    {
                        return Err(StorageError("CORRUPT"));
                    }
                    pending.push(next);
                } else if meta.is_file() && expected.contains(&next) {
                    files.insert(next);
                } else {
                    return Err(StorageError("CORRUPT"));
                }
            }
        }
        if &files != expected {
            return Err(StorageError("CORRUPT"));
        }
        Ok(())
    }
    fn journal(
        &mut self,
        stage_id: &str,
        source_id: &str,
        manifest: &Manifest,
        source_hash: &str,
    ) -> Result<String> {
        let stage = JournalStage::reopen(self.owner.clone(), stage_id)?;
        let directory = stage.path().to_path_buf();
        self.stages.push(stage);
        let expected = [
            "inventoried",
            "leased",
            "quiesced",
            "snapshotted",
            "validated",
            "migrated",
            "ready",
        ];
        let names = self.names(&directory.join("journal"), 32)?;
        let wanted: Vec<_> = expected
            .iter()
            .enumerate()
            .map(|(i, state)| format!("{i:04}-{state}.json"))
            .collect();
        if names != wanted {
            return Err(StorageError("CORRUPT"));
        }
        let mut predecessor = None;
        let mut transaction = None;
        for (i, name) in names.iter().enumerate() {
            let (record, sha): (Journal, _) =
                self.canonical(&directory.join("journal").join(name))?;
            if record.schema_version != 1
                || record.sequence != i
                || record.state != expected[i]
                || record.source_stage_id != source_id
                || record.source_generation != manifest.source_generation
                || record.source_manifest_sha256 != source_hash
                || record.predecessor_hash != predecessor
                || record.transaction_id.is_empty()
                || record.transaction_id.len() > 128
                || transaction
                    .as_ref()
                    .is_some_and(|id| id != &record.transaction_id)
            {
                return Err(StorageError("CORRUPT"));
            }
            predecessor = Some(sha);
            transaction = Some(record.transaction_id);
        }
        let (mut candidate, _): (Manifest, _) =
            self.json(&directory.join("snapshot-manifest.json"))?;
        if spelling(Path::new(&candidate.stage_directory)) != spelling(&directory) {
            return Err(StorageError("CORRUPT"));
        }
        candidate.stage_directory = manifest.stage_directory.clone();
        if &candidate != manifest {
            return Err(StorageError("CORRUPT"));
        }
        transaction.ok_or(StorageError("CORRUPT"))
    }
    fn pointer(
        &mut self,
        stage_id: &str,
        source_id: &str,
        manifest: &Manifest,
        source_hash: &str,
        verified_table_counts: &BTreeSet<String>,
    ) -> Result<Option<String>> {
        let mut stage = JournalStage::reopen(self.owner.clone(), stage_id)?;
        let directory = stage.path().to_path_buf();
        let (current, current_hash): (Pointer, _) =
            self.canonical(&directory.join("profile-pointer.json"))?;
        if current.source_manifest_sha256 != source_hash {
            return Ok(None);
        }
        stage.pin_source(source_id)?;
        self.stages.push(stage);
        let names = self.names(&directory.join("pointer-history"), 1024)?;
        let root_names = self.names(&directory, 1024)?;
        let mut incomplete = root_names.iter().filter(|name| partial(name)).count();
        let mut records = BTreeMap::new();
        let mut candidates = BTreeMap::new();
        for name in &names {
            if partial(name) {
                incomplete += 1;
                continue;
            }
            let gen = name
                .strip_suffix(".json")
                .filter(|gen| generation(gen))
                .ok_or(StorageError("CORRUPT"))?;
            let (record, sha): (Pointer, _) =
                self.canonical(&directory.join("pointer-history").join(name))?;
            if record.schema_version != 1
                || record.generation != gen
                || record.source_generation != manifest.source_generation
                || record.source_manifest_sha256 != source_hash
                || record.previous_hash.as_ref().is_some_and(|h| !hash(h))
            {
                return Err(StorageError("CORRUPT"));
            }
            if record.previous_hash.is_none() {
                if spelling(Path::new(&record.profile_directory)) != spelling(&self.root)
                    || record.generation != manifest.source_generation
                    || record.transaction_id.is_some()
                {
                    return Err(StorageError("CORRUPT"));
                }
            } else if record
                .transaction_id
                .as_ref()
                .is_none_or(|id| id.is_empty() || id.len() > 128)
            {
                return Err(StorageError("CORRUPT"));
            }
            if spelling(Path::new(&record.profile_directory)) != spelling(&self.root) {
                let target = Path::new(&record.profile_directory);
                let candidate_id = target
                    .parent()
                    .and_then(Path::file_name)
                    .and_then(|v| v.to_str())
                    .filter(|v| id(v))
                    .ok_or(StorageError("PATH_UNSAFE"))?;
                if spelling(target)
                    != spelling(&self.root.join("stages").join(candidate_id).join("data"))
                {
                    return Err(StorageError("PATH_UNSAFE"));
                }
                if !candidates.contains_key(candidate_id) {
                    let transaction =
                        self.journal(candidate_id, source_id, manifest, source_hash)?;
                    candidates.insert(candidate_id.to_string(), transaction);
                }
                if record.transaction_id.as_ref() != candidates.get(candidate_id) {
                    return Err(StorageError("CORRUPT"));
                }
            }
            if records.insert(sha, record).is_some() {
                return Err(StorageError("CORRUPT"));
            }
        }
        if !records.contains_key(&current_hash) {
            return Err(StorageError("CORRUPT"));
        }
        let mut committed = BTreeSet::new();
        for (head, first) in &records {
            let mut node = first;
            let mut seen = BTreeSet::new();
            let mut node_hash = head.clone();
            loop {
                self.bound()?;
                if !seen.insert(node_hash.clone()) {
                    return Err(StorageError("CORRUPT"));
                }
                if head == &current_hash {
                    committed.insert(node_hash.clone());
                }
                let Some(previous) = &node.previous_hash else {
                    break;
                };
                let before = records.get(previous).ok_or(StorageError("CORRUPT"))?;
                let original = spelling(Path::new(&node.profile_directory)) == spelling(&self.root);
                let before_original =
                    spelling(Path::new(&before.profile_directory)) == spelling(&self.root);
                if original == before_original
                    || (original && node.transaction_id != before.transaction_id)
                {
                    return Err(StorageError("CORRUPT"));
                }
                node = before;
                node_hash = previous.clone();
            }
        }
        if self.names(&directory.join("pointer-history"), 1024)? != names
            || self.names(&directory, 1024)? != root_names
        {
            return Err(StorageError("CONFLICT"));
        }
        let (_, reread): (Pointer, _) = self.canonical(&directory.join("profile-pointer.json"))?;
        if reread != current_hash {
            return Err(StorageError("CONFLICT"));
        }
        if incomplete > 0 || records.len() != committed.len() {
            self.draft_reconciliation.blocked = true;
        }
        let original = spelling(Path::new(&current.profile_directory)) == spelling(&self.root);
        let status = if original {
            if current.previous_hash.is_none() {
                "Original profile recorded"
            } else {
                "Return to original recorded (merge not verified)"
            }
        } else {
            "Candidate profile recorded (restore eligibility unverified)"
        };
        let mut observation = format!(
            "{status}; {} committed, {} orphan, {incomplete} incomplete records.",
            committed.len(),
            records.len() - committed.len()
        );
        // A return points back to the last committed candidate. An orphan or
        // an unrelated sibling is never evidence about that candidate's files.
        let candidate = if original {
            current
                .previous_hash
                .as_ref()
                .and_then(|hash| records.get(hash))
        } else {
            Some(&current)
        };
        if let Some(record) = candidate {
            let candidate_id = Path::new(&record.profile_directory)
                .parent()
                .and_then(Path::file_name)
                .and_then(|name| name.to_str())
                .filter(|name| candidates.contains_key(*name))
                .ok_or(StorageError("PATH_UNSAFE"))?;
            let stage = self.root.join("stages").join(candidate_id);
            observation.push_str(&self.compare_candidate_work(&stage, manifest));
            if let Some(asset) = manifest
                .assets
                .iter()
                .find(|a| a.path == "work/manifest.json")
            {
                let sealed_stage = self.root.join("stages").join(source_id);
                let membership = work_membership::compare(self, &sealed_stage, &stage, asset, manifest)
                    .unwrap_or_else(|| "Work catalog membership unavailable. All three supported catalogs with unique item IDs are required.".into());
                observation.push('\n');
                observation.push_str(&membership);
            }
            observation.push_str(&self.compare_candidate_databases(
                &stage,
                manifest,
                verified_table_counts,
            ));
        }
        Ok(Some(observation))
    }

    fn compare_candidate_work(&mut self, stage: &Path, manifest: &Manifest) -> String {
        // Read both live branches under the disposable owner's existing lease.
        // Keep file handles pinned through the review, including when lengths differ.
        let mut budget = 4 * 1024 * 1024u64;
        let mut fingerprint = |reader: &mut Self, path: &Path| {
            let bytes = reader.bytes(path, budget.min(2 * 1024 * 1024)).ok()?;
            budget -= bytes.len() as u64;
            Some(digest(&bytes))
        };
        let (mut same, mut different, mut unavailable) = (0, 0, 0);
        let (mut unchanged, mut original_only, mut candidate_only) = (0, 0, 0);
        let (mut identical_edits, mut conflicts, mut unobserved) = (0, 0, 0);
        for asset in manifest.assets.iter().filter(|asset| {
            asset.store_id == "work-documents"
                && (asset.path == "work/manifest.json" || asset.path.ends_with("/revisions.json"))
        }) {
            if same + different + unavailable >= 32 {
                unavailable += 1;
                unobserved += 1;
                continue;
            }
            let candidate = fingerprint(self, &stage.join(&asset.destination));
            match candidate.as_ref() {
                Some(hash) if hash == &asset.sha256 => same += 1,
                Some(_) => different += 1,
                None => unavailable += 1,
            }
            let original_path = self.root.join(&asset.path);
            let original = fingerprint(self, &original_path);
            match (original, candidate) {
                (Some(left), Some(right)) => match (left == asset.sha256, right == asset.sha256) {
                    (true, true) => unchanged += 1,
                    (false, true) => original_only += 1,
                    (true, false) => candidate_only += 1,
                    (false, false) if left == right => identical_edits += 1,
                    (false, false) => conflicts += 1,
                },
                _ => unobserved += 1,
            }
        }
        format!(
            "\nCandidate Work library and revision pointers compared with the source snapshot: {same} matched, {different} differed, {unavailable} unavailable.\nAgainst the same snapshot, {unchanged} pointers stayed unchanged on both sides, {original_only} changed only in the original, {candidate_only} changed only in the candidate, {identical_edits} changed identically, and {conflicts} changed differently on both sides. Both sides could not be read for {unobserved}."
        )
    }
    fn compare_candidate_databases(
        &mut self,
        stage: &Path,
        manifest: &Manifest,
        verified_table_counts: &BTreeSet<String>,
    ) -> String {
        // Only the four registry-owned paths already represented by the sealed
        // snapshot can participate. Do not discover or open arbitrary files.
        let mut rows = Vec::new();
        for (store, relative) in PROFILE_DATABASES {
            let Some(asset) = manifest
                .assets
                .iter()
                .find(|a| a.kind == "sqlite" && a.path == *relative)
            else {
                continue;
            };
            let Some(receipt) = manifest.dbs.iter().find(|r| {
                r.store_id == *store && r.sha256 == asset.sha256 && r.bytes == asset.bytes
            }) else {
                rows.push(format!("{}: unavailable", label(&asset.store_id)));
                continue;
            };
            let original =
                sqlite_live_fingerprint(self, &self.root.clone().join(&asset.path), *store);
            let candidate = sqlite_live_fingerprint(self, &stage.join(&asset.destination), *store);
            rows.push(format!(
                "{}: {}",
                label(&asset.store_id),
                classify_sqlite_bytes(
                    original.as_ref().map(|v| v.hash.as_str()),
                    &asset.sha256,
                    candidate.as_ref().map(|v| v.hash.as_str())
                )
            ));
            if let (Some(original), Some(candidate)) = (&original, &candidate) {
                if !verified_table_counts.contains(&asset.store_id) {
                    rows.push("Table totals unavailable because the sealed snapshot's tables could not be independently read.".into());
                } else if let Some(counts) = compare_table_counts(receipt, original, candidate) {
                    rows.push(counts);
                } else {
                    rows.push("Table totals unavailable for these schema versions.".into());
                }
            }
            if *store != musebench_core::storage::StoreId::SpacesHub {
                rows.push(controller_membership_review::compare(
                    self.sealed_membership.get(&asset.store_id),
                    original.as_ref().and_then(|side| side.membership.as_ref()),
                    candidate.as_ref().and_then(|side| side.membership.as_ref()),
                ));
            }
            if *store == musebench_core::storage::StoreId::Controller {
                rows.push(chat_history_review::compare(
                    self.sealed_history.as_ref(),
                    original.as_ref().and_then(|side| side.history.as_ref()),
                    candidate.as_ref().and_then(|side| side.history.as_ref()),
                ));
                rows.push(code_draft_review::compare(
                    self.sealed_code_drafts.as_ref(),
                    original.as_ref().and_then(|side| side.code_drafts.as_ref()),
                    candidate.as_ref().and_then(|side| side.code_drafts.as_ref()),
                ));
                if self.draft_reconciliation.collect {
                 if let (Some(left), Some(right)) = (&original, &candidate) {
                    if let (Some(left_rows), Some(right_rows)) = (&left.code_drafts, &right.code_drafts) {
                        self.draft_reconciliation.candidates.push(code_draft_reconcile::Branches {
                            original: left_rows.clone(), candidate: right_rows.clone(),
                            original_hash: left.hash.clone(), candidate_hash: right.hash.clone(),
                            sealed_hash: asset.sha256.clone(),
                        });
                    }
                }
                }
            }
        }
        if rows.is_empty() {
            return "\nNo sealed SQLite stores were available for this comparison.".into();
        }
        format!("\nSQLite physical-byte comparison against the sealed snapshot (known paths only):\n{}\nSQLite backup layouts can differ without logical changes. Byte differences do not establish changed rows or a conflict requiring a merge. A sidecar-free WAL-format mainfile is inspected as it exists now; missing historical WAL files or an abrupt shutdown could have lost later committed data. Sidecars, unstable or unsupported files are unavailable; no database was opened in place or modified.",rows.join("\n"))
    }
}
fn classify_sqlite_bytes(
    original: Option<&str>,
    sealed: &str,
    candidate: Option<&str>,
) -> &'static str {
    match (original, candidate) {
        (Some(a), Some(b)) => match (a == sealed, b == sealed) {
            (true, true) => "both equal sealed bytes",
            (false, true) => "original differs; candidate equals sealed bytes",
            (true, false) => "candidate differs; original equals sealed bytes",
            (false, false) if a == b => "both differ from sealed bytes but match each other",
            (false, false) => "byte conflict: both differ from sealed bytes and each other",
        },
        _ => "unavailable on one or both sides",
    }
}
struct DatabaseObservation {
    hash: String,
    schema: String,
    counts: Vec<(String, i64)>,
    history: Option<chat_history_review::Rows>,
    code_drafts: Option<code_draft_review::Rows>,
    membership: Option<controller_membership_review::Rows>,
}

fn compare_table_counts(
    receipt: &DatabaseReceipt,
    original: &DatabaseObservation,
    candidate: &DatabaseObservation,
) -> Option<String> {
    if [original, candidate].iter().any(|side| {
        side.schema != receipt.ddl_fingerprint || side.counts.len() != receipt.table_counts.len()
    }) {
        return None;
    }
    let mut changed = Vec::new();
    for ((sealed, (left_name, left)), (right_name, right)) in receipt
        .table_counts
        .iter()
        .zip(&original.counts)
        .zip(&candidate.counts)
    {
        if left_name != &sealed.name || right_name != &sealed.name {
            return None;
        }
        let base = sealed.row_count.parse::<i64>().ok()?;
        if *left != base || *right != base {
            changed.push(format!(
                "{} (snapshot {base}, original {left}, candidate {right})",
                sealed.name
            ));
        }
    }
    if changed.is_empty() {
        Some(format!(
            "All {} table totals match. Rows with equal totals can still contain different data.",
            receipt.table_counts.len()
        ))
    } else {
        Some(format!(
            "Row totals changed in {} of {} tables: {}.",
            changed.len(),
            receipt.table_counts.len(),
            changed.join(", ")
        ))
    }
}

fn sqlite_live_fingerprint(
    reader: &mut Reader,
    path: &Path,
    store: musebench_core::storage::StoreId,
) -> Option<DatabaseObservation> {
    const LIMIT: u64 = 8 * 1024 * 1024;
    if reader.bytes > MAX_BYTES.saturating_sub(2 * LIMIT)
        || reader.files.len() >= MAX_FILES.saturating_sub(3)
    {
        return None;
    }
    fn no_sidecars(path: &Path) -> bool {
        let Some(name) = path.file_name().and_then(|v| v.to_str()) else {
            return false;
        };
        let Some(parent) = path.parent() else {
            return false;
        };
        ["-wal","-shm","-journal"].iter().all(|suffix|matches!(fs::symlink_metadata(parent.join(format!("{name}{suffix}"))),Err(ref e) if e.kind()==std::io::ErrorKind::NotFound))
    }
    reader.pin(path.parent()?).ok()?;
    if !no_sidecars(path) {
        return None;
    }
    let first = reader.bytes(path, LIMIT).ok()?;
    if first.get(..16) != Some(b"SQLite format 3\0")
        || (first.get(18..20) != Some(&[1, 1]) && first.get(18..20) != Some(&[2, 2]))
    {
        return None;
    }
    let first_index = reader.files.len().checked_sub(1)?;
    let original_id = identity(&reader.files[first_index]).ok()?;
    let modified = reader.files[first_index].metadata().ok()?.modified().ok()?;
    let second = reader.bytes(path, LIMIT).ok()?;
    let second_file = reader.files.last()?;
    if first != second
        || identity(second_file).ok()? != original_id
        || second_file.metadata().ok()?.modified().ok()? != modified
        || !no_sidecars(path)
    {
        return None;
    }
    // SQLite documents normalizing these two format bytes in the input buffer
    // before deserialization. Only this private copy changes; byte comparisons
    // and receipts continue to use the original held mainfile bytes.
    // https://www.sqlite.org/c3ref/deserialize.html
    let mut image = first.clone();
    if image[18..20] == [2, 2] {
        image[18] = 1;
        image[19] = 1;
    }
    let mut db = rusqlite::Connection::open_in_memory().ok()?;
    db.deserialize_read_exact("main", image.as_slice(), image.len(), true)
        .ok()?;
    db.execute_batch("PRAGMA query_only=ON; PRAGMA trusted_schema=OFF; PRAGMA temp_store=MEMORY")
        .ok()?;
    if !super::inventory::qualify_snapshot(&db, store).ok()? {
        return None;
    }
    let integrity: String = db
        .query_row("PRAGMA integrity_check(1)", [], |r| r.get(0))
        .ok()?;
    if integrity != "ok" || !no_sidecars(path) || reader.bound().is_err() {
        return None;
    }
    let (schema, counts) = schema(&db).ok()?;
    let membership = if store != musebench_core::storage::StoreId::SpacesHub {
        controller_membership_review::read(&db, reader.deadline)
    } else {
        None
    };
    let history = (store == musebench_core::storage::StoreId::Controller)
        .then(|| chat_history_review::read(&db, reader.deadline)).flatten();
    let code_drafts = if store == musebench_core::storage::StoreId::Controller {
        code_draft_review::read(&db, reader.deadline)
    } else {
        None
    };
    if !no_sidecars(path) || reader.bound().is_err() {
        return None;
    }
    let named = reader.file(path).ok()?;
    if identity(&named).ok()? != original_id || named.metadata().ok()?.modified().ok()? != modified
    {
        return None;
    }
    reader.files.push(named);
    Some(DatabaseObservation {
        hash: digest(&first),
        schema,
        counts,
        code_drafts,
        history,
        membership,
    })
}
#[cfg(test)]
mod sqlite_review_tests {
    use super::*;
    use musebench_core::storage::StoreId;
    #[test]
    fn clean_wal_close_is_inspected_without_changing_mainfile() {
        let mut random = [0u8; 16];
        getrandom::fill(&mut random).unwrap();
        let suffix: String = random.iter().map(|b| format!("{b:02x}")).collect();
        let root = std::env::temp_dir().join(format!("musebench-wal-review-{suffix}"));
        fs::create_dir(&root).unwrap();
        fs::write(
            root.join("migration-fixture.json"),
            br#"{"schemaVersion":1,"purpose":"MuseBench disposable storage migration fixture"}"#,
        )
        .unwrap();
        let file = root.join("musebench.sqlite");
        let db = rusqlite::Connection::open(&file).unwrap();
        db.execute_batch("PRAGMA journal_mode=WAL; CREATE TABLE app(id INTEGER PRIMARY KEY CHECK(id=1),json TEXT NOT NULL); CREATE TABLE projects(id TEXT PRIMARY KEY,json TEXT NOT NULL); CREATE TABLE tasks(id TEXT PRIMARY KEY,json TEXT NOT NULL); CREATE TABLE baselines(task_id TEXT PRIMARY KEY,revision TEXT NOT NULL,json TEXT NOT NULL); CREATE TABLE checkpoints(id TEXT PRIMARY KEY,task_id TEXT NOT NULL,revision TEXT NOT NULL,json TEXT NOT NULL); INSERT INTO app VALUES(1,'fixture');").unwrap();
        let owner = Arc::new(
            ProfileLease::acquire(
                FixtureCapability::open(&root).unwrap(),
                super::super::LeaseMode::Snapshot,
            )
            .unwrap(),
        );
        let make_reader = || Reader {
            decision_evidence: None,
            owner: owner.clone(),
            root: root.clone(),
            deadline: Instant::now() + Duration::from_secs(10),
            bytes: 0,
            files: vec![],
            directories: BTreeMap::new(),
            stages: vec![],
            sealed_history: None,
            sealed_code_drafts: None,
            sealed_membership: BTreeMap::new(),
            draft_reconciliation: Default::default(),
        };
        assert!(root.join("musebench.sqlite-wal").exists());
        let mut live = make_reader();
        assert!(sqlite_live_fingerprint(&mut live, &file, StoreId::Controller).is_none());
        drop(live);
        drop(db);
        assert!(!root.join("musebench.sqlite-wal").exists());
        assert!(!root.join("musebench.sqlite-shm").exists());
        let original = fs::read(&file).unwrap();
        assert_eq!(&original[18..20], &[2, 2]);
        let mut closed = make_reader();
        let observed = sqlite_live_fingerprint(&mut closed, &file, StoreId::Controller).unwrap();
        assert_eq!(observed.hash, digest(&original));
        assert!(observed.counts.contains(&("app".to_owned(), 1)));
        assert_eq!(fs::read(&file).unwrap(), original);
        drop(closed);
        drop(owner);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn closed_sqlite_comparison_is_byte_only_and_rejects_sidecars() {
        let mut random = [0u8; 16];
        getrandom::fill(&mut random).unwrap();
        let suffix: String = random.iter().map(|b| format!("{b:02x}")).collect();
        let root = std::env::temp_dir().join(format!("musebench-sqlite-review-{suffix}"));
        fs::create_dir(&root).unwrap();
        fs::write(
            root.join("migration-fixture.json"),
            br#"{"schemaVersion":1,"purpose":"MuseBench disposable storage migration fixture"}"#,
        )
        .unwrap();
        let file = root.join("musebench.sqlite");
        let db = rusqlite::Connection::open(&file).unwrap();
        db.execute_batch("CREATE TABLE app(id INTEGER PRIMARY KEY CHECK(id=1),json TEXT NOT NULL);CREATE TABLE projects(id TEXT PRIMARY KEY,json TEXT NOT NULL);CREATE TABLE tasks(id TEXT PRIMARY KEY,json TEXT NOT NULL);CREATE TABLE baselines(task_id TEXT PRIMARY KEY,revision TEXT NOT NULL,json TEXT NOT NULL);CREATE TABLE checkpoints(id TEXT PRIMARY KEY,task_id TEXT NOT NULL,revision TEXT NOT NULL,json TEXT NOT NULL);").unwrap();
        drop(db);
        let owner = Arc::new(
            ProfileLease::acquire(
                FixtureCapability::open(&root).unwrap(),
                super::super::LeaseMode::Snapshot,
            )
            .unwrap(),
        );
        let mut reader = Reader {
            decision_evidence: None,
            owner: owner.clone(),
            root: root.clone(),
            deadline: Instant::now() + Duration::from_secs(10),
            bytes: 0,
            files: vec![],
            directories: BTreeMap::new(),
            stages: vec![],
            sealed_history: None,
            sealed_code_drafts: None,
            sealed_membership: BTreeMap::new(),
            draft_reconciliation: Default::default(),
        };
        let before = fs::read(&file).unwrap();
        let value = sqlite_live_fingerprint(&mut reader, &file, StoreId::Controller)
            .unwrap()
            .hash;
        assert_eq!(value, digest(&before));
        assert_eq!(
            classify_sqlite_bytes(Some(&value), &value, Some(&value)),
            "both equal sealed bytes"
        );
        assert_eq!(
            classify_sqlite_bytes(Some("changed"), "base", Some("base")),
            "original differs; candidate equals sealed bytes"
        );
        assert_eq!(
            classify_sqlite_bytes(Some("base"), "base", Some("changed")),
            "candidate differs; original equals sealed bytes"
        );
        assert_eq!(
            classify_sqlite_bytes(Some("changed"), "base", Some("changed")),
            "both differ from sealed bytes but match each other"
        );
        assert_eq!(
            classify_sqlite_bytes(None, "base", Some("base")),
            "unavailable on one or both sides"
        );
        assert!(classify_sqlite_bytes(Some("a"), "base", Some("b")).contains("byte conflict"));
        drop(reader);
        fs::write(root.join("musebench.sqlite-wal"), b"uncheckpointed").unwrap();
        let mut reader = Reader {
            decision_evidence: None,
            owner: owner.clone(),
            root: root.clone(),
            deadline: Instant::now() + Duration::from_secs(10),
            bytes: 0,
            files: vec![],
            directories: BTreeMap::new(),
            stages: vec![],
            sealed_history: None,
            sealed_code_drafts: None,
            sealed_membership: BTreeMap::new(),
            draft_reconciliation: Default::default(),
        };
        assert!(sqlite_live_fingerprint(&mut reader, &file, StoreId::Controller).is_none());
        assert_eq!(fs::read(&file).unwrap(), before);
        drop(reader);
        fs::remove_file(root.join("musebench.sqlite-wal")).unwrap();
        fs::write(root.join("musebench.sqlite-shm"), b"shared memory").unwrap();
        let mut reader = Reader {
            decision_evidence: None,
            owner: owner.clone(),
            root: root.clone(),
            deadline: Instant::now() + Duration::from_secs(10),
            bytes: 0,
            files: vec![],
            directories: BTreeMap::new(),
            stages: vec![],
            sealed_history: None,
            sealed_code_drafts: None,
            sealed_membership: BTreeMap::new(),
            draft_reconciliation: Default::default(),
        };
        assert!(sqlite_live_fingerprint(&mut reader, &file, StoreId::Controller).is_none());
        drop(reader);
        drop(owner);
        fs::remove_dir_all(root).unwrap();
    }
}
fn partial(name: &str) -> bool {
    name.strip_prefix(".journal-")
        .and_then(|s| s.strip_suffix(".partial"))
        .is_some_and(|s| s.len() == 36 && generation(s))
}
fn label(id: &str) -> &str {
    match id {
        "controller" => "Code controller",
        "work-controller" => "Work controller",
        "sites-controller" => "Sites controller",
        "spaces-hub" => "Spaces",
        "work-documents" => "Work documents",
        "work-assets" => "Work assets",
        "work-inputs" => "Work source inputs",
        "work-journals" => "Work journals",
        "work-jobs" => "Work jobs",
        "source-objects" => "Source objects",
        "code-images" => "Code images",
        "sites-library" => "Sites library",
        "sites-bundles" => "Sites bundles",
        "finance" => "Finance",
        "browser-login" => "Browser sign-in",
        "code-billing" => "Code billing",
        "discovery-oauth" => "Discovery sign-in",
        "spaces-connections" => "Spaces connections",
        "sites-hosting" => "Sites hosting",
        "mobile-pairing" => "Mobile pairing",
        "native-control" => "Native control",
        "preferences" => "Preferences",
        "external-references" => "External references",
        "other-preserved" => "Other preserved settings",
        _ => "Unknown store",
    }
}
#[cfg(windows)]
#[path = "local_migration_work.rs"]
mod local_migration_work;
#[cfg(windows)]
#[path = "local_migration_work_native.rs"]
mod local_migration_work_native;
// Stored Windows workspace roots must use the long DOS path derived from the
// leased destination. A caller may have selected the same profile via 8.3 aliases.
#[cfg(windows)]
fn held_projects_path(destination: &MigrationDestination) -> Result<PathBuf> {
    destination.migration_projects_path().map_err(|_| StorageError("PATH_UNSAFE"))
}

#[path = "local_migration_code_store.rs"]
mod local_migration_code_store;
#[cfg(windows)]
#[path = "local_migration_sites_workspaces.rs"]
mod local_migration_sites_workspaces;
#[cfg(windows)]
#[path = "local_migration_sites_controller.rs"]
mod local_migration_sites_controller;
#[cfg(windows)]
#[path = "local_migration_apply.rs"]
mod local_migration_apply;
#[path = "local_migration_batch.rs"]
mod local_migration_batch;
#[cfg(windows)]
pub use local_migration_batch::{prepare_local_migration_batch, LocalMigrationBatch};

#[path = "local_migration_pins.rs"]
mod local_migration_pins;
#[cfg(windows)]
pub(crate) use local_migration_pins::portable_pins_payload;
#[path = "local_migration_preferences.rs"]
mod local_migration_preferences;
#[cfg(windows)]
pub(crate) use local_migration_preferences::portable_preferences_payload;
#[cfg(windows)]
pub(crate) use local_migration_finance::portable_finance_manifest;

#[path = "local_migration_finance.rs"]
mod local_migration_finance;

// Only a Sites-owned, content-addressed file may accompany this controller.
// A registry row for another workspace is never an import authority.
fn migration_file_limit(root: &str, path: &str) -> usize {
    if root == "data" && path.strip_prefix("sites/bundles/")
        .and_then(|name| name.strip_suffix(".json"))
        .and_then(|stem| stem.rsplit_once('-'))
        .is_some_and(|(id, key)| valid_work_uuid(id) && hash(key))
    { 38 * 1024 * 1024 } else { 16 * 1024 * 1024 }
}

fn sites_controller_object(asset: &Asset) -> bool {
    if asset.kind != "files" || asset.disposition != "snapshot" { return false; }
    let Some(path) = asset.path.strip_prefix("sites/generation/controller/") else { return false };
    match asset.store_id.as_str() {
        "source-objects" => path.strip_prefix("source-objects/")
            .is_some_and(|key| hash(key) && key == asset.sha256),
        "code-images" => path.strip_prefix("code-images/").and_then(|tail| tail.split_once('/'))
            .is_some_and(|(project, name)| hash(project) && name.rsplit_once('.').is_some_and(|(id, ext)|
                hash(id) && id == asset.sha256 && matches!(ext, "png" | "jpg" | "webp"))),
        _ => false,
    }
}

// Filter candidates only. The selected controller must independently bind
// every reported root to an existing project and its manifest association.
fn sites_candidate_roots(roots: &[Value]) -> bool {
    if roots.len() > 200 { return false; }
    let mut distinct = BTreeSet::new();
    roots.iter().all(|value| {
        let Some(raw) = value.as_str() else { return false };
        let path = Path::new(raw);
        path.is_absolute() && raw.len() <= 32760 && !raw.chars().any(char::is_control)
            && path.parent().and_then(Path::file_name).is_some_and(|part| part == "sites")
            && path.file_name().and_then(|s| s.to_str()).and_then(|s| s.strip_prefix("site-"))
                .is_some_and(valid_work_uuid)
            && distinct.insert(spelling(path))
    })
}

fn portable_scope_supported(manifest: &Manifest) -> bool {
    if manifest.work_package.is_some() && manifest.scope != "portable-work-fixture-v1" { return false; }
    if matches!(manifest.scope.as_str(), "portable-work-library-v1" | "portable-work-library-v2" | "portable-work-library-v3" | "portable-work-library-v4") {
        return manifest.issues.is_empty() && manifest.dbs.is_empty()
            && manifest.registry_fingerprint == digest(REGISTRY.as_bytes())
            && manifest.references == json!({"externalRoots":[]})
            && manifest.assets.iter().all(|a| (matches!(a.store_id.as_str(), "work-documents" | "work-assets")
                    || matches!(manifest.scope.as_str(), "portable-work-library-v2" | "portable-work-library-v3" | "portable-work-library-v4") && a.store_id == "work-inputs")
                && a.kind == "files" && a.disposition == "snapshot");
    }
    if local_migration_pins::recognized(&manifest.scope) { return local_migration_pins::supported(manifest); }
    if local_migration_preferences::recognized(&manifest.scope) { return local_migration_preferences::supported(manifest); }
    if manifest.scope == local_migration_finance::SCOPE { return local_migration_finance::scope_supported(manifest); }
    if manifest.scope == "portable-code-fixture-v1" { return local_migration_code_store::scope_supported(manifest); }
    const SITE_STORES: &[&str] = &["controller", "sites-controller", "sites-library", "sites-bundles"];
    const WORK_STORES: &[&str] = &["work-controller", "work-documents", "work-assets", "source-objects"];
    if !matches!(manifest.scope.as_str(), "portable-stores-fixture-v1" | "portable-work-fixture-v1") { return true; }
    let external = manifest.references.get("externalRoots").and_then(Value::as_array);
    let valid_external = match manifest.scope.as_str() {
        "portable-stores-fixture-v1" => external.is_some_and(|roots| sites_candidate_roots(roots)),
        "portable-work-fixture-v1" => external.is_some_and(|roots| roots.len()<=100&&roots.iter().all(|root|root.as_str().is_some_and(|s|Path::new(s).is_absolute()&&s.len()<=32760))),
        _=>false,
    };
    let allowed=if manifest.scope=="portable-work-fixture-v1"{WORK_STORES}else{SITE_STORES};
    manifest.issues.is_empty()
        && valid_external
        && manifest.assets.iter().all(|asset| (allowed.contains(&asset.store_id.as_str()) || (manifest.scope == "portable-stores-fixture-v1" && sites_controller_object(asset))) && asset.disposition == "snapshot" && matches!(asset.kind.as_str(), "files" | "sqlite"))
        && manifest.dbs.iter().all(|db| match manifest.scope.as_str(){"portable-work-fixture-v1"=>matches!(db.store_id,musebench_core::storage::StoreId::WorkController),_=>matches!(db.store_id,musebench_core::storage::StoreId::Controller|musebench_core::storage::StoreId::SitesController)})
}
/// The held read lease and file guards outlive the modal review. No action API.
pub struct MigrationReview {
    text: String,
    _reader: Reader,
    _source: OwnedStagePath,
    manifest: Manifest,
    source_hash: String,
    work_references_checked: bool,
    validated_work_inputs: Option<(String, Arc<local_migration_work::WorkInputs>)>,
    spaces_content_review: Option<String>,
}
impl MigrationReview {
    pub fn text(&self) -> &str {
        &self.text
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalMigrationChoice {
    pub id: String,
    pub label: String,
    pub detail: String,
    // Derived only from the held source. Never parse dependencies out of
    // display strings or accept them from a migration client.
    #[serde(skip)]
    required_ids: Vec<String>,
}
impl LocalMigrationChoice {
    pub fn required_ids(&self) -> &[String] { &self.required_ids }
}

#[cfg(windows)]
type MigrationDestination = crate::ordinary_profile::OrdinarySourceRoots;
#[cfg(not(windows))]
struct MigrationDestination;

pub struct LocalMigrationPreparation {
    summary: String,
    choices: Vec<LocalMigrationChoice>,
    review: MigrationReview,
    destination: MigrationDestination,
    destination_path: PathBuf,
}
pub struct LocalMigrationSourceReview {
    selected_snapshot: PathBuf,
    summary: String,
    choices: Vec<LocalMigrationChoice>,
    template_offer: Option<LocalMigrationChoice>,
    review: MigrationReview,
}
impl LocalMigrationSourceReview {
    pub fn source_snapshot(&self) -> &Path { &self.selected_snapshot }
    pub fn summary(&self) -> &str { &self.summary }
    pub fn choices(&self) -> &[LocalMigrationChoice] { &self.choices }
}
impl LocalMigrationPreparation {
    pub fn summary(&self) -> &str { &self.summary }
    pub fn choices(&self) -> &[LocalMigrationChoice] { &self.choices }
    pub fn commit(self, selected_ids: &[String]) -> Result<LocalMigrationCommit> {
        #[cfg(windows)]
        { local_migration_apply::commit(self, selected_ids, None) }
        #[cfg(not(windows))]
        { let _ = selected_ids; Err(StorageError("UNSUPPORTED")) }
    }
    #[cfg(windows)]
    pub fn commit_with_work(self, selected_ids: &[String], runtime: &crate::process::WorkRehomeRuntime) -> Result<LocalMigrationCommit> {
        local_migration_apply::commit(self, selected_ids, Some(runtime))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalMigrationCommit {
    pub profile_path: PathBuf,
    pub receipt_path: PathBuf,
}

// Indices refer to the immutable receipt. Prepared transfers use the planned
// directory list. Also bind the observed size so that a zero-byte placeholder
// becoming a completed file requires another review.
#[derive(Default, PartialEq)]
struct RollbackInventory {
    files: Vec<(usize, String, u64)>,
    directories: Vec<(usize, String)>,
    // Bind review to the exact staging name as well as its file identity.
    staged: Vec<(usize, String, String)>,
}

pub struct LocalMigrationRollback {
    summary: String,
    receipt: LocalMigrationReceipt,
    destination: MigrationDestination,
    sources: Vec<(usize, MigrationReview)>,
    rollback_started: bool,
    prepared_only: bool,
    rollback_complete: bool,
    remaining: RollbackInventory,
}
impl LocalMigrationRollback {
    pub fn summary(&self) -> &str { &self.summary }
    pub fn is_complete(&self) -> bool { self.rollback_complete }
    pub fn remaining_files(&self) -> usize { self.remaining.files.len() }
    pub fn remaining_directories(&self) -> usize { self.remaining.directories.len() + self.remaining.staged.len() }
    pub fn commit(self) -> Result<()> { commit_local_rollback(self) }
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct LocalMigrationReceipt {
    schema_version: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    parts: Vec<LocalMigrationReceipt>,
    status: String,
    source_snapshot: PathBuf,
    source_generation: String,
    source_manifest_sha256: String,
    destination_identity: String,
    selected_ids: Vec<String>,
    files: Vec<LocalMigrationFileReceipt>,
    #[serde(default)]
    directories: Vec<LocalMigrationDirectoryReceipt>,
    #[serde(default)]
    planned_directories: Vec<(String, String)>,
    #[serde(default)]
    code_receipt: Option<Value>,
    #[serde(default)]
    work_receipt: Option<Value>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct LocalMigrationFileReceipt { pub(crate) root: String, pub(crate) destination: String, pub(crate) sha256: String, pub(crate) bytes: u64, pub(crate) identity: Option<String> }
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct LocalMigrationDirectoryReceipt { pub(crate) root: String, pub(crate) destination: String, pub(crate) identity: String }

#[derive(Clone, Debug)]
pub(crate) struct MigrationOutputFile { pub(crate) root: &'static str, pub(crate) destination: String, pub(crate) bytes: Vec<u8>, pub(crate) sha256: String }
#[derive(Clone, Debug)]
pub(crate) struct MigrationOutputDirectory { pub(crate) root: &'static str, pub(crate) destination: String }
#[derive(Clone, Debug)]
pub(crate) struct MigrationPublishedOutputs { pub(crate) files: Vec<LocalMigrationFileReceipt>, pub(crate) directories: Vec<LocalMigrationDirectoryReceipt> }
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all="camelCase",deny_unknown_fields)]
struct LocalMigrationOutputIntent { schema_version:u32, root:String, destination:String, sha256:String, bytes:u64, identity:String }
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all="camelCase",deny_unknown_fields)]
struct LocalMigrationDirectoryIntent {
    schema_version: u32,
    root: String,
    destination: String,
    identity: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    staging: Option<String>,
}

impl LocalMigrationDirectoryIntent {
    fn valid_staging(&self) -> bool {
        match (self.schema_version, self.staging.as_deref()) {
            (1, None) => true,
            (2, Some(name)) => name.strip_prefix(".migration-directory-")
                .and_then(|value| value.strip_suffix(".tmp"))
                .is_some_and(|nonce| nonce.len() == 32 && nonce.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))),
            _ => false,
        }
    }
}

// Preserve cleanup uncertainty through the storage boundary so callers can
// advise users to retain the destination and its receipts.
pub(crate) fn migration_publication_error(error: crate::ordinary_profile::ProfileError) -> StorageError {
    use crate::ordinary_profile::ProfileError;
    match error {
        ProfileError::CleanupUnknownAfterInvalidRequest | ProfileError::CleanupUnknownAfterCreationFailed => StorageError("CLEANUP_UNKNOWN"),
        _ => StorageError("IO"),
    }
}

// A journal failure must never hide uncertainty about the staging directory.
fn migration_directory_publication_error(
    error: crate::ordinary_profile::ProfileError,
    journal_error: Option<StorageError>,
) -> StorageError {
    use crate::ordinary_profile::ProfileError;
    match error {
        ProfileError::CleanupUnknownAfterInvalidRequest | ProfileError::CleanupUnknownAfterCreationFailed => migration_publication_error(error),
        _ => journal_error.unwrap_or(StorageError("PATH_UNSAFE")),
    }
}

#[cfg(test)]
mod migration_publication_error_tests {
    use super::*;
    use crate::ordinary_profile::ProfileError;

    #[test]
    fn directory_cleanup_uncertainty_overrides_journal_failure() {
        // A failed journal and a failed cleanup can occur in the same publication.
        // Neither outcome authorizes a committed directory.
        assert_eq!(migration_directory_publication_error(ProfileError::CleanupUnknownAfterCreationFailed, Some(StorageError("IO"))).0, "CLEANUP_UNKNOWN");
        assert_eq!(migration_directory_publication_error(ProfileError::CleanupUnknownAfterInvalidRequest, Some(StorageError("INVALID"))).0, "CLEANUP_UNKNOWN");
        assert_eq!(migration_directory_publication_error(ProfileError::CreationFailed, Some(StorageError("IO"))).0, "IO");
        assert_eq!(migration_directory_publication_error(ProfileError::CreationFailed, None).0, "PATH_UNSAFE");
    }

    #[test]
    fn cleanup_uncertainty_survives_storage_boundary() {
        assert_eq!(migration_publication_error(ProfileError::CleanupUnknownAfterInvalidRequest).0, "CLEANUP_UNKNOWN");
        assert_eq!(migration_publication_error(ProfileError::CleanupUnknownAfterCreationFailed).0, "CLEANUP_UNKNOWN");
        assert_eq!(migration_publication_error(ProfileError::CreationFailed).0, "IO");
    }
}

fn migration_output_key(root:&str,destination:&str)->String { digest(format!("{root}\0{destination}").as_bytes()) }
fn migration_root_label(root:MigrationRoot)->&'static str { match root { MigrationRoot::Data=>"data",MigrationRoot::Projects=>"projects",MigrationRoot::NewProjects=>"new-projects" } }

#[cfg(windows)]
fn persist_migration_directory_intent(destination:&MigrationDestination,root:&str,path:&str,identity:&str,staging:&str)->Result<()> {
    let intent = LocalMigrationDirectoryIntent {
        schema_version: 2, root: root.to_owned(), destination: path.to_owned(),
        identity: identity.to_owned(), staging: Some(staging.to_owned()),
    };
    if !intent.valid_staging() { return Err(StorageError("INVALID")); }
    let encoded=serde_json::to_vec(&intent).map_err(|_|StorageError("INVALID"))?;
    let journal=destination.create_migration_directory_intent(&migration_output_key(root,path),&encoded).map_err(migration_publication_error)?;
    journal.sync_all().map_err(|_|StorageError("IO"))?;Ok(())
}

#[cfg(windows)]
pub(crate) fn begin_migration_output(destination:&MigrationDestination,root:&str,path:&str,sha256:&str,bytes:u64)->Result<(File,String)> {
    if !relative(path)||!hash(sha256){return Err(StorageError("INVALID"));}
    let root=migration_root(root)?;
    if destination.migration_file_identity_at(root,path).map_err(|_|StorageError("PATH_UNSAFE"))?.is_some(){return Err(StorageError("CONFLICT"));}
    let (file,identity)=destination.create_pending_migration_file_at(root,path).map_err(|_|StorageError("PATH_UNSAFE"))?;
    let intent=LocalMigrationOutputIntent{schema_version:1,root:migration_root_label(root).to_owned(),destination:path.to_owned(),sha256:sha256.to_owned(),bytes,identity:identity.clone()};
    let encoded=serde_json::to_vec(&intent).map_err(|_|StorageError("INVALID"))?;
    let journal=destination.create_migration_output_intent(&migration_output_key(&intent.root,path),&encoded).map_err(migration_publication_error)?;
    journal.sync_all().map_err(|_|StorageError("IO"))?;
    Ok((file,identity))
}

#[cfg(windows)]
pub(crate) fn publish_migration_outputs(destination: &MigrationDestination, files: &[MigrationOutputFile], directories: &[MigrationOutputDirectory]) -> Result<MigrationPublishedOutputs> {
    publish_migration_outputs_with_boundary(destination, files, directories, |_, _| Ok(()))
}

#[cfg(windows)]
pub(crate) fn publish_migration_outputs_with_boundary(
    destination: &MigrationDestination, files: &[MigrationOutputFile],
    directories: &[MigrationOutputDirectory], mut boundary: impl FnMut(&str, usize) -> Result<()>,
) -> Result<MigrationPublishedOutputs> {
    let mut output_names = BTreeSet::new();
    let mut directory_names = BTreeSet::new();
    for directory in directories {
        if !relative(&directory.destination) || !directory_names.insert((directory.root, directory.destination.as_str())) { return Err(StorageError("INVALID")); }
        migration_root(directory.root)?;
    }
    let mut total = 0u64;
    for file in files {
        if !relative(&file.destination) || !output_names.insert((file.root, file.destination.as_str())) || !hash(&file.sha256) || file.bytes.len() > migration_file_limit(file.root, &file.destination) || digest(&file.bytes) != file.sha256 { return Err(StorageError("CORRUPT")); }
        migration_root(file.root)?;
        total = total.checked_add(file.bytes.len() as u64).filter(|n| *n <= 64 * 1024 * 1024).ok_or(StorageError("UNSUPPORTED"))?;
    }
    let mut directory_receipts = Vec::new();
    for (index, directory) in directories.iter().enumerate() {
        boundary("before-directory", index)?;
        let root = migration_root(directory.root)?;
        let mut journal_error = None;
        let created = destination.publish_migration_directories(root, &directory.destination, |path, identity, staging| {
            persist_migration_directory_intent(destination, directory.root, path, identity, staging)
                .map_err(|error| {
                    journal_error = Some(error);
                    crate::ordinary_profile::ProfileError::CreationFailed
                })
        }).map_err(|error| migration_directory_publication_error(error, journal_error))?;
        if created.is_empty() {
            let identity=destination.migration_directory_identity_at(root,&directory.destination).map_err(|_|StorageError("PATH_UNSAFE"))?.ok_or(StorageError("CONFLICT"))?;
            if !directory_receipts.iter().any(|known:&LocalMigrationDirectoryReceipt|known.root==directory.root&&known.destination==directory.destination&&known.identity==identity){return Err(StorageError("CONFLICT"));}
        }
        for (path, identity) in created {
            directory_receipts.push(LocalMigrationDirectoryReceipt {
                root: directory.root.to_owned(), destination: path, identity,
            });
        }
        boundary("after-directory", index)?;
    }
    let mut file_receipts = Vec::new();
    for (index, file) in files.iter().enumerate() {
        boundary("before-file", index)?;
        let root = migration_root(file.root)?;
        let (mut output,intent_identity) = begin_migration_output(destination,file.root,&file.destination,&file.sha256,file.bytes.len() as u64)?;
        output.write_all(&file.bytes).map_err(|_| StorageError("IO"))?;
        output.flush().map_err(|_| StorageError("IO"))?;
        output.sync_all().map_err(|_| StorageError("IO"))?;
        destination.finish_pending_migration_file(&output,&intent_identity,&file.sha256,file.bytes.len() as u64).map_err(|_|StorageError("CORRUPT"))?;
        drop(output);
        let identity = destination.migration_file_identity_at(root, &file.destination).map_err(|_| StorageError("PATH_UNSAFE"))?.ok_or(StorageError("CONFLICT"))?;
        if identity!=intent_identity || destination.migration_file_matches_at(root, &file.destination, &file.sha256, file.bytes.len() as u64).map_err(|_| StorageError("PATH_UNSAFE"))? != Some(true) { return Err(StorageError("CONFLICT")); }
        file_receipts.push(LocalMigrationFileReceipt { root: file.root.to_owned(), destination: file.destination.clone(), sha256: file.sha256.clone(), bytes: file.bytes.len() as u64, identity: Some(identity) });
        boundary("after-file", index)?;
    }
    Ok(MigrationPublishedOutputs { files: file_receipts, directories: directory_receipts })
}

#[cfg(windows)]
type MigrationRoot = crate::ordinary_profile::MigrationRoot;
#[cfg(not(windows))]
#[derive(Clone, Copy)]
enum MigrationRoot { Data, Projects, NewProjects }

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct LocalMigrationRollbackReceipt { schema_version: u32, status: String, source_manifest_sha256: String, destination_identity: String }

pub fn prepare_local_migration(snapshot: &Path, destination: &Path) -> Result<LocalMigrationPreparation> {
    let source = review_local_migration_source(snapshot)?;
    prepare_local_migration_from_review(source, destination)
}
/// Validate a completed Work library stage under its existing exclusive owner.
/// The caller retains the lease until its publication decision.
#[cfg(windows)]
pub(crate) fn verify_work_export(owner: Arc<ProfileLease>, stage: &Path,
    expected: &std::collections::BTreeSet<String>) -> Result<()> {
    if expected.is_empty() { return Err(StorageError("UNSUPPORTED")); }
    let mut review = review_with_owner(stage, false, false, owner.clone())?;
    if !matches!(review.manifest.scope.as_str(), "portable-work-library-v1" | "portable-work-library-v2" | "portable-work-library-v3" | "portable-work-library-v4") || !review.work_references_checked {
        return Err(StorageError("UNSUPPORTED"));
    }
    // Ensure the manifest itself has exactly the expected set, including rows
    // that the choice builder may omit when an item is unsupported.
    let items = work_source_items(&mut review)?;
    let source: BTreeSet<String> = items.iter().map(|item| {
        item["id"].as_str().map(|id| format!("work:{id}")).ok_or(StorageError("CORRUPT"))
    }).collect::<Result<_>>()?;
    if source.len() != items.len() || &source != expected { return Err(StorageError("CORRUPT")); }
    let choices = local_migration_choices(&mut review);
    let offered: BTreeSet<String> = choices.iter().map(|choice| choice.id.clone()).collect();
    if offered.len() != choices.len() || &offered != expected
        || choices.iter().any(|choice| choice.required_ids.iter().any(|id| !expected.contains(id))) {
        return Err(StorageError("UNSUPPORTED"));
    }
    // Validate legacy artifacts as well as the full combined creative history,
    // under the same size and reference limits used for actual migration.
    let selected: Vec<String> = expected.iter().cloned().collect();
    let batch = local_migration_work::build_work_rehome_batch(&mut review, &selected)?;
    local_migration_work::history::load(&mut review, &batch)?;
    owner.verify()?;
    Ok(())
}

pub fn review_local_migration_source(snapshot: &Path) -> Result<LocalMigrationSourceReview> {
    let selected_snapshot = local_migration_pins::source_path(&local_migration_preferences::source_path(&local_migration_finance::source_path(&local_migration_work::source_path(snapshot))));
    let mut review = review_migration_snapshot(&selected_snapshot)?;
    let mut choices = local_migration_choices(&mut review);
    let template_offer = choices.iter().position(|c| c.id == "code-schedule-templates")
        .map(|index| choices.remove(index));
    let mut summary = format!(
        "Reviewed snapshot {}\nManifest SHA-256 {}\n\n{} eligible selection(s). Review the available Sites library, Work items, detached Code data, Personal pins, local preferences or Finance export. Connected services need a new sign-in.",
        review._source.directory().display(), review.source_hash, choices.len()
    );
    if let Some(spaces_content_review) = &review.spaces_content_review {
        summary.push_str("\n\n");
        summary.push_str(spaces_content_review);
    }
    if matches!(review.manifest.scope.as_str(), "portable-work-fixture-v1" | "portable-work-library-v1" | "portable-work-library-v2" | "portable-work-library-v3" | "portable-work-library-v4") {
        summary.push_str("\nWork copies the versions and managed files included in this export. An omitted revision, external asset reference, source workspace, or provider job needs its original source.");
        if choices.is_empty() {
            summary.push_str(" This snapshot has no eligible Work item. Check the revision pointers, asset catalog and size limits in the original export.");
        }
    }
    Ok(LocalMigrationSourceReview { summary, choices, template_offer, review, selected_snapshot })
}

#[cfg(all(test,windows))]
pub(crate) fn test_work_input_cache(snapshot:&Path)->Result<()> {
    let mut review=review_local_migration_source(snapshot)?.review;
    let raw=migration_asset_bytes(&mut review,"work/manifest.json",1024*1024)?;
    let value=musebench_core::work::source_transfer::parse_unique_json(&raw).ok_or(StorageError("CORRUPT"))?;
    let first=local_migration_work::validated_inputs(&mut review,&value)?;
    let charged=review._reader.bytes;
    for _ in 0..20 {
        let again = local_migration_work::validated_inputs(&mut review, &value)?;
        if !Arc::ptr_eq(&again, &first) || review._reader.bytes != charged {
            return Err(StorageError("CORRUPT"));
        }
    }
    let mut altered=value;
    altered["items"][0]["item"]["title"]=Value::String("Changed cache binding".into());
    if local_migration_work::validated_inputs(&mut review,&altered).is_ok() {return Err(StorageError("CORRUPT"));}
    Ok(())
}
pub fn prepare_local_migration_from_review(source: LocalMigrationSourceReview, destination: &Path) -> Result<LocalMigrationPreparation> {
    let LocalMigrationSourceReview { review, choices, summary: source_summary, .. } = source;
    #[cfg(windows)]
    let destination_owner = crate::ordinary_profile::open_migration_destination(destination).map_err(|_| StorageError("PATH_UNSAFE"))?;
    #[cfg(not(windows))]
    { let _ = destination; return Err(StorageError("UNSUPPORTED")); }
    #[cfg(not(windows))]
    let destination_owner = MigrationDestination;
    let summary = format!(
        "New native profile {}\n\n{source_summary}", destination.display()
    );
    Ok(LocalMigrationPreparation { summary, choices, review, destination: destination_owner, destination_path: destination.to_path_buf() })
}

fn migration_asset_bytes(review: &mut MigrationReview, asset_path: &str, limit: u64) -> Result<Vec<u8>> {
    let asset=review.manifest.assets.iter().find(|asset|asset.path==asset_path).cloned().ok_or(StorageError("UNSUPPORTED"))?;
    if asset.disposition!="snapshot"||!matches!(asset.kind.as_str(),"files"|"sqlite")||asset.bytes>limit{return Err(StorageError("UNSUPPORTED"));}
    review._reader.owner.verify()?;review._source.verify(&review._reader.owner)?;
    let bytes=review._reader.bytes(&review._source.directory().join(&asset.destination),limit)?;
    if bytes.len()as u64!=asset.bytes||digest(&bytes)!=asset.sha256{return Err(StorageError("CORRUPT"));}
    Ok(bytes)
}
fn valid_work_uuid(value:&str)->bool{value.len()==36&&value.bytes().enumerate().all(|(i,b)|if [8,13,18,23].contains(&i){b==b'-'}else{b.is_ascii_digit()||(b'a'..=b'f').contains(&b)})}
fn work_source_items(review:&mut MigrationReview)->Result<Vec<Value>>{
    let bytes=migration_asset_bytes(review,"work/manifest.json",1024*1024)?;
    let value:Value=if matches!(review.manifest.scope.as_str(), "portable-work-library-v2" | "portable-work-library-v3" | "portable-work-library-v4") {
        musebench_core::work::source_transfer::parse_unique_json(&bytes).ok_or(StorageError("CORRUPT"))?
    } else { serde_json::from_slice(&bytes).map_err(|_|StorageError("CORRUPT"))? };
    if review.manifest.scope == "portable-work-library-v1" && !local_migration_work::sanitized_manifest(&value) {
        return Err(StorageError("UNSUPPORTED"));
    }
    if matches!(review.manifest.scope.as_str(), "portable-work-library-v2" | "portable-work-library-v3" | "portable-work-library-v4") {
        local_migration_work::validated_inputs(review, &value)?;
    }
    let rows=value.get("items").and_then(Value::as_array).filter(|rows|!rows.is_empty()&&rows.len()<=100).ok_or(StorageError("UNSUPPORTED"))?;
    if value.get("version").and_then(Value::as_u64)!=Some(1){return Err(StorageError("UNSUPPORTED"));}
    let mut ids=BTreeSet::new();let mut items=Vec::with_capacity(rows.len());
    for row in rows{let item=row.get("item").ok_or(StorageError("CORRUPT"))?;let id=item.get("id").and_then(Value::as_str).ok_or(StorageError("CORRUPT"))?;
        if !valid_work_uuid(id)||!ids.insert(id.to_owned()){return Err(StorageError("CORRUPT"));}
        let kind=item.get("kind").and_then(Value::as_str).ok_or(StorageError("UNSUPPORTED"))?;
        let title=item.get("title").and_then(Value::as_str).filter(|s|!s.is_empty()&&s.chars().count()<=240&&!s.contains('\0')).ok_or(StorageError("UNSUPPORTED"))?;
        let team=item.get("team").and_then(Value::as_str).ok_or(StorageError("UNSUPPORTED"))?;
        if !matches!(team,"finance"|"operations"|"marketing"|"sales"|"analytics"|"engineering"){return Err(StorageError("UNSUPPORTED"));}
        let creative=item.get("documentVersion").and_then(Value::as_u64)==Some(2);
        if creative{if !matches!(kind,"document"|"design"|"image"|"slides"|"motion"|"video")||item.get("documentRevision").and_then(Value::as_u64).is_none(){return Err(StorageError("UNSUPPORTED"));}}
        else if !matches!(kind,"dashboard"|"document"|"slides"|"motion"){return Err(StorageError("UNSUPPORTED"));}
        items.push(json!({"id":id,"title":title,"kind":kind,"team":team,"mode":if creative{"creative"}else{"legacy"},"revision":item.get("documentRevision").and_then(Value::as_u64)}));
    }
    // The portable producer creates sibling profile/ and projects/ folders.
    // Compare only the recorded spelling. Never open the source workspace.
    if matches!(review.manifest.scope.as_str(), "portable-work-library-v1" | "portable-work-library-v2" | "portable-work-library-v3" | "portable-work-library-v4") { return Ok(items); }
    let profile = &review._reader.root;
    if profile.file_name().and_then(|v|v.to_str()) != Some("profile") { return Err(StorageError("UNSUPPORTED")); }
    let projects = profile.parent().ok_or(StorageError("PATH_UNSAFE"))?.join("projects");
    let expected:BTreeSet<String>=items.iter().filter_map(|item|item["id"].as_str()).map(|id|spelling(&projects.join(format!("work-{id}")))).collect();
    let observed:BTreeSet<String>=review.manifest.references.get("externalRoots").and_then(Value::as_array).filter(|rows|rows.len()<=100).ok_or(StorageError("UNSUPPORTED"))?.iter().map(|row|row.as_str().map(|s|spelling(Path::new(s))).ok_or(StorageError("CORRUPT"))).collect::<Result<_>>()?;
    if expected!=observed{return Err(StorageError("UNSUPPORTED"));}
    Ok(items)
}
fn local_migration_choices(review: &mut MigrationReview) -> Vec<LocalMigrationChoice> {
    if !review.manifest.issues.is_empty() { return Vec::new(); }
    if local_migration_pins::recognized(&review.manifest.scope) { return local_migration_pins::choice(review).into_iter().collect(); }
    if local_migration_preferences::recognized(&review.manifest.scope) { return local_migration_preferences::choice(review).into_iter().collect(); }
    #[cfg(windows)]
    if review.manifest.scope==local_migration_finance::SCOPE { return local_migration_finance::choice(review).into_iter().collect(); }
    if review.manifest.scope=="portable-code-fixture-v1" { return local_migration_code_store::choices(review).unwrap_or_default(); }
    #[cfg(windows)]
    if matches!(review.manifest.scope.as_str(), "portable-work-fixture-v1" | "portable-work-library-v1" | "portable-work-library-v2" | "portable-work-library-v3" | "portable-work-library-v4") {
        if !review.work_references_checked{return Vec::new();}
        let Ok(items)=work_source_items(review)else{return Vec::new()};
        return items.into_iter().filter_map(|item|{
            let id=item["id"].as_str()?;
            let title=item["title"].as_str()?;
            let selection=format!("work:{id}");
            let mut required_ids = Vec::new();
            let detail=if item["mode"]=="creative" {
                let batch=local_migration_work::build_work_rehome_batch(review,std::slice::from_ref(&selection)).ok()?;
                let histories=local_migration_work::history::load(review,&batch).ok()?;
                let history=histories.get(id)?;
                let mut record_count = 0;
                let mut required = BTreeSet::new();
                for record in history.assets.values().flat_map(|asset| asset.records()) {
                    record_count += 1;
                    if let Some(other) = record["origin"]["sourceItemId"].as_str().filter(|other| *other != id) {
                        required.insert(other);
                    }
                }
                required_ids = required.iter().map(|id| format!("work:{id}")).collect();
                let extra=if required.is_empty(){String::new()}else{format!(" This item also needs {} linked Work item(s).",required.len())};
                format!("{} saved revisions and {record_count} managed file records. A fresh workspace keeps the document history and its references. External source files and provider jobs stay with the source.{extra}",history.versions.len())
            }else{
                "Original legacy artifact in a fresh workspace. This format contains one saved state.".to_owned()
            };
            Some(LocalMigrationChoice{id:selection,label:format!("Work: {title}"),detail,required_ids})
        }).collect();
    }
    if review.manifest.scope!="portable-stores-fixture-v1"&&review.manifest.scope!="whole-profile-fixture"{return Vec::new();}
    if review.manifest.references.get("externalRoots").and_then(Value::as_array).is_none_or(|roots|!sites_candidate_roots(roots)){return Vec::new();}
    if review.manifest.assets.iter().any(|asset|matches!(asset.store_id.as_str(),"source-objects"|"code-images") && !sites_controller_object(asset)){return Vec::new();}
    let stores:BTreeSet<&str>=review.manifest.assets.iter().filter(|asset|asset.disposition=="snapshot"&&matches!(asset.kind.as_str(),"files"|"sqlite")).map(|asset|asset.store_id.as_str()).collect();
    if ["sites-controller","sites-library","sites-bundles"].iter().all(|store|stores.contains(store)){
        let settings = if review.manifest.assets.iter().any(|asset| asset.path == super::sites_launch_settings::PATH) {
            let result = (|| -> Result<usize> {
                let bytes = migration_asset_bytes(review, super::sites_launch_settings::PATH, super::sites_launch_settings::LIMIT)?;
                let library = migration_asset_bytes(review, "sites/library.json", 4 * 1024 * 1024)?;
                let library: Value = serde_json::from_slice(&library).map_err(|_| StorageError("CORRUPT"))?;
                super::sites_launch_settings::verify(&bytes, &library)
            })();
            match result {
                Ok(count) => format!(" Includes saved local launch preferences for {count} site(s). Review them before launch."),
                Err(_) => return Vec::new(),
            }
        } else {
            " No saved launch preferences are included.".into()
        };
        return vec![LocalMigrationChoice{id:"sites-local".into(),label:"Sites library and local bundles".into(),detail:format!("Copies the Sites library, bundles and conversation history. Recreates managed project folders from verified package records. Unmanaged workspace files and hosting credentials stay behind.{settings}"),required_ids:Vec::new()}];
    }
    Vec::new()
}

fn selected_assets<'a>(review: &'a MigrationReview, selected_ids: &[String], offered: &[LocalMigrationChoice]) -> Result<Vec<&'a Asset>> {
    if selected_ids.is_empty() { return Err(StorageError("INVALID")); }
    let mut ids = BTreeSet::new();
    for id in selected_ids { if !ids.insert(id.as_str()) || !offered.iter().any(|choice| choice.id == *id) { return Err(StorageError("INVALID")); } }
    let mut stores = BTreeSet::new();
    if ids.contains("sites-local") { stores.extend(["sites-controller", "sites-library", "sites-bundles"]); }
    let mut assets: Vec<_> = review.manifest.assets.iter().filter(|asset| (stores.contains(asset.store_id.as_str()) || (ids.contains("sites-local") && sites_controller_object(asset))) && asset.disposition == "snapshot" && matches!(asset.kind.as_str(), "files" | "sqlite")).collect();
    assets.sort_by(|a,b| a.path.cmp(&b.path));
    if assets.is_empty() && !ids.iter().any(|id|id.starts_with("work:")) { return Err(StorageError("UNSUPPORTED")); }
    let mut destinations = BTreeSet::new();
    if assets.iter().any(|asset| !destinations.insert(asset.path.as_str())) { return Err(StorageError("CORRUPT")); }
    Ok(assets)
}
fn migration_root(name: &str) -> Result<MigrationRoot> {
    match name { "data" => Ok(MigrationRoot::Data), "projects" => Ok(MigrationRoot::Projects), "new-projects" => Ok(MigrationRoot::NewProjects), _ => Err(StorageError("INVALID")) }
}
fn verify_migration_receipt(review: &MigrationReview, receipt: &LocalMigrationReceipt, destination_identity: &str) -> Result<()> {
    local_migration_pins::verify_source(review, receipt)?;
    local_migration_preferences::verify_source(review, receipt)?;
    if receipt.schema_version != 1 || receipt.status != "committed" || receipt.destination_identity != destination_identity
        || receipt.source_generation != review.manifest.source_generation || receipt.source_manifest_sha256 != review.source_hash
        || receipt.source_snapshot != review._source.directory() || receipt.selected_ids.is_empty() || receipt.files.is_empty()
    { return Err(StorageError("CORRUPT")); }
    review._reader.owner.verify()?; review._source.verify(&review._reader.owner)?;
    for file in &receipt.files { if !hash(&file.sha256) || !relative(&file.destination) || !matches!(file.root.as_str(), "data" | "projects" | "new-projects") || file.identity.as_deref().is_none_or(|id| !valid_migration_identity(id)) { return Err(StorageError("CORRUPT")); } }
    for directory in &receipt.directories { if !relative(&directory.destination) || !matches!(directory.root.as_str(), "data" | "projects" | "new-projects") || !valid_migration_identity(&directory.identity) { return Err(StorageError("CORRUPT")); } }
    Ok(())
}
fn valid_migration_identity(value:&str)->bool { value.split_once(':').is_some_and(|(volume,file)| !volume.is_empty() && !file.is_empty() && volume.bytes().all(|b|b.is_ascii_digit()) && file.bytes().all(|b|b.is_ascii_digit())) }
fn verify_migration_destination_receipt(receipt:&LocalMigrationReceipt,destination_identity:&str)->Result<()> {
    if receipt.schema_version!=1||receipt.status!="committed"||receipt.destination_identity!=destination_identity||receipt.selected_ids.is_empty()||receipt.files.is_empty(){return Err(StorageError("CORRUPT"));}
    let mut files=BTreeSet::new();for file in &receipt.files{if !hash(&file.sha256)||!relative(&file.destination)||!matches!(file.root.as_str(),"data"|"projects"|"new-projects")||file.identity.as_deref().is_none_or(|id|!valid_migration_identity(id))||!files.insert((file.root.as_str(),file.destination.as_str())){return Err(StorageError("CORRUPT"));}}
    let mut directories=BTreeSet::new();for directory in &receipt.directories{if !relative(&directory.destination)||!matches!(directory.root.as_str(),"data"|"projects"|"new-projects")||!valid_migration_identity(&directory.identity)||!directories.insert((directory.root.as_str(),directory.destination.as_str())){return Err(StorageError("CORRUPT"));}}
    Ok(())
}
fn verify_migration_plan(receipt:&LocalMigrationReceipt,destination_identity:&str)->Result<()> {
    if !receipt.parts.is_empty() || receipt.schema_version == 2 {
        return local_migration_batch::verify_plan(receipt, destination_identity);
    }
    local_migration_finance::verify_plan(receipt)?;
    local_migration_pins::verify_plan(receipt)?;
    local_migration_preferences::verify_plan(receipt)?;
    local_migration_code_store::verify_template_plan(receipt)?;
    if receipt.schema_version != 1
        || receipt.status != "prepared"
        || receipt.destination_identity != destination_identity
        || receipt.selected_ids.is_empty()
        || (receipt.files.is_empty() && receipt.work_receipt.is_none())
        || !receipt.directories.is_empty()
    {
        return Err(StorageError("CORRUPT"));
    }

    let mut files = BTreeSet::new();
    for file in &receipt.files {
        if !hash(&file.sha256)
            || !relative(&file.destination)
            || !matches!(file.root.as_str(), "data" | "projects" | "new-projects")
            || file.identity.is_some()
            || !files.insert((file.root.as_str(), file.destination.as_str()))
        {
            return Err(StorageError("CORRUPT"));
        }
    }

    let mut directories = BTreeSet::new();
    for (root, path) in &receipt.planned_directories {
        if !relative(path)
            || !matches!(root.as_str(), "data" | "projects" | "new-projects")
            || !directories.insert((root.as_str(), path.as_str()))
        {
            return Err(StorageError("CORRUPT"));
        }
    }

    if let Some(work) = &receipt.work_receipt {
        let ids = work
            .get("sourceItemIds")
            .and_then(Value::as_array)
            .ok_or(StorageError("CORRUPT"))?;
        let expected: Vec<_> = receipt
            .selected_ids
            .iter()
            .map(|id| id.strip_prefix("work:").ok_or(StorageError("CORRUPT")))
            .collect::<Result<_>>()?;
        let observed: Vec<_> = ids
            .iter()
            .map(|id| id.as_str().ok_or(StorageError("CORRUPT")))
            .collect::<Result<_>>()?;
        let planned: BTreeSet<_> = receipt.planned_directories.iter().cloned().collect();
        let expected_directories = BTreeSet::from([
            ("data".to_owned(), "work".to_owned()),
            (
                "new-projects".to_owned(),
                "musebench-native-workspaces".to_owned(),
            ),
        ]);
        let mut distinct = BTreeSet::new();
        let native = work["status"] == "native-intent";
        if native {
            verify_work_items(ids, &work["items"], true)?;
            verify_native_work_inventory(receipt, &work["items"])?;
            if !exact_json_keys(work, &["status","sourceManifestSha256","sourceItemIds","items"])
                || !expected_directories.is_subset(&planned) || receipt.files.is_empty()
                || !work["items"].as_array().is_some_and(|rows| rows.len() == ids.len()) {
                return Err(StorageError("CORRUPT"));
            }
        } else if !receipt.files.is_empty() || planned != expected_directories {
            return Err(StorageError("CORRUPT"));
        }
        if (!native && work.get("status").and_then(Value::as_str) != Some("intent"))
            || work.get("sourceManifestSha256").and_then(Value::as_str)
                != Some(receipt.source_manifest_sha256.as_str())
            || ids.is_empty()
            || expected != observed
            || observed
                .iter()
                .any(|id| !valid_work_uuid(id) || !distinct.insert(*id))
        {
            return Err(StorageError("CORRUPT"));
        }
    }
    Ok(())
}

fn exact_json_keys(value: &Value, keys: &[&str]) -> bool {
    value.as_object().is_some_and(|object| {
        object.len() == keys.len() && keys.iter().all(|key| object.contains_key(*key))
    })
}

fn valid_rehome_uuid(value: &str) -> bool {
    value.len() == 36
        && value.bytes().enumerate().all(|(index, byte)| {
            if [8, 13, 18, 23].contains(&index) {
                byte == b'-'
            } else {
                byte.is_ascii_hexdigit()
            }
        })
}

fn verify_work_receipt(plan: &LocalMigrationReceipt, committed: &LocalMigrationReceipt) -> Result<()> {
    let intended = plan.work_receipt.as_ref().ok_or(StorageError("CORRUPT"))?;
    let receipt = committed.work_receipt.as_ref().ok_or(StorageError("CORRUPT"))?;
    let expected_ids = intended
        .get("sourceItemIds")
        .and_then(Value::as_array)
        .ok_or(StorageError("CORRUPT"))?;
    let native = intended["status"] == "native-intent";
    let fields: &[&str] = if native {
        &["status","sourceManifestSha256","sourceItemIds","items","ordinaryReopenConfirmed"]
    } else {
        &["status","sourceManifestSha256","sourceItemIds","items","ordinaryReopenConfirmed","cleanup"]
    };
    if !exact_json_keys(receipt, fields)
        || receipt["status"] != if native { "native-complete" } else { "complete" }
        || (native && receipt["items"] != intended["items"])
        || receipt["sourceManifestSha256"] != plan.source_manifest_sha256
        || receipt["sourceItemIds"] != Value::Array(expected_ids.clone())
        || receipt["ordinaryReopenConfirmed"] != true
    {
        return Err(StorageError("CORRUPT"));
    }

    let cleanup = &receipt["cleanup"];
    if !native && (!exact_json_keys(
        cleanup,
        &["rootExit", "helperExit", "activeProcesses", "reason"],
    ) || cleanup["rootExit"] != 0
        || cleanup["helperExit"] != 0
        || cleanup["activeProcesses"] != 0
        || cleanup["reason"] != "rootExit")
    {
        return Err(StorageError("CORRUPT"));
    }

    verify_work_items(expected_ids, &receipt["items"], native)
}

fn verify_work_items(expected_ids: &[Value], items: &Value, allow_history: bool) -> Result<()> {
    let items = items
        .as_array()
        .filter(|items| items.len() == expected_ids.len())
        .ok_or(StorageError("CORRUPT"))?;
    let mut output_ids = BTreeSet::new();
    let source_ids: BTreeSet<&str> = expected_ids
        .iter()
        .map(|id| id.as_str().ok_or(StorageError("CORRUPT")))
        .collect::<Result<_>>()?;
    let all_source_assets: BTreeSet<&str> = items.iter()
        .flat_map(|record| record["output"]["assets"].as_array().into_iter().flatten())
        .filter_map(|asset| asset["sourceAssetId"].as_str()).collect();

    for (record, expected_id) in items.iter().zip(expected_ids) {
        let expected_id = expected_id.as_str().ok_or(StorageError("CORRUPT"))?;
        let source = &record["source"];
        let output = &record["output"];
        let mode = source["type"].as_str().ok_or(StorageError("CORRUPT"))?;
        let kind = source["kind"].as_str().ok_or(StorageError("CORRUPT"))?;
        let team = source["team"].as_str().ok_or(StorageError("CORRUPT"))?;
        let valid_team = matches!(
            team,
            "finance" | "operations" | "marketing" | "sales" | "analytics" | "engineering"
        );
        let valid_kind = (mode == "legacy"
            && matches!(kind, "dashboard" | "document" | "slides" | "motion"))
            || (mode == "creative"
                && (matches!(kind, "document" | "design")
                    || (allow_history && output.get("history").is_some()
                        && matches!(kind, "image" | "slides" | "motion" | "video"))));
        if !(exact_json_keys(record, &["source", "output", "sourceSha256"])
            || allow_history && exact_json_keys(record, &["source", "output", "sourceSha256", "inputs"]))
            || !hash(record["sourceSha256"].as_str().ok_or(StorageError("CORRUPT"))?)
            || source["itemId"] != expected_id
            || !valid_team
            || !valid_kind
            || output["sourceItemId"] != expected_id
        {
            return Err(StorageError("CORRUPT"));
        }

        let fresh_ids = ["itemId", "projectId", "taskId"].map(|key| output[key].as_str());
        if fresh_ids.iter().any(Option::is_none) {
            return Err(StorageError("CORRUPT"));
        }
        for id in fresh_ids.into_iter().flatten() {
            if !valid_rehome_uuid(id) || source_ids.contains(id)
                || output.get("history").is_some() && all_source_assets.contains(id)
                || !output_ids.insert(id.to_owned()) {
                return Err(StorageError("CORRUPT"));
            }
        }

        if mode == "legacy" {
            if !exact_json_keys(source, &["itemId", "type", "kind", "team", "artifactSha256"])
                || !exact_json_keys(
                    output,
                    &["sourceItemId", "itemId", "projectId", "taskId", "artifactSha256"],
                )
                || !hash(source["artifactSha256"].as_str().ok_or(StorageError("CORRUPT"))?)
                || source["artifactSha256"] != output["artifactSha256"]
            {
                return Err(StorageError("CORRUPT"));
            }
        } else if output.get("history").is_some() {
            if !allow_history { return Err(StorageError("CORRUPT")); }
            verify_historical_work_item(source, output, record, &source_ids, &all_source_assets, &mut output_ids)?;
        } else {
            let assets = output["assets"]
                .as_array()
                .filter(|assets| assets.len() <= 8)
                .ok_or(StorageError("CORRUPT"))?;
            let mut source_assets = BTreeSet::new();
            let mut output_assets = BTreeSet::new();
            if !exact_json_keys(
                source,
                &["itemId", "type", "kind", "team", "revision", "documentSha256"],
            ) || !exact_json_keys(
                output,
                &[
                    "sourceItemId",
                    "itemId",
                    "projectId",
                    "taskId",
                    "documentSha256",
                    "revision",
                    "assets",
                ],
            ) || source["revision"].as_u64().is_none_or(|revision| revision > 9_007_199_254_740_991)
                || output["revision"] != 0
                || !hash(source["documentSha256"].as_str().ok_or(StorageError("CORRUPT"))?)
                || !hash(output["documentSha256"].as_str().ok_or(StorageError("CORRUPT"))?)
            {
                return Err(StorageError("CORRUPT"));
            }
            for asset in assets {
                let source_asset = asset["sourceAssetId"]
                    .as_str()
                    .filter(|value| !value.is_empty() && value.len() <= 128)
                    .ok_or(StorageError("CORRUPT"))?;
                let output_asset = asset["assetId"]
                    .as_str()
                    .filter(|value| !value.is_empty() && value.len() <= 128)
                    .ok_or(StorageError("CORRUPT"))?;
                let bytes = asset["bytes"].as_u64().ok_or(StorageError("CORRUPT"))?;
                if !exact_json_keys(asset, &["sourceAssetId", "assetId", "sha256", "bytes"])
                    || !hash(asset["sha256"].as_str().ok_or(StorageError("CORRUPT"))?)
                    || bytes == 0
                    || bytes > 512 * 1024
                    || !source_assets.insert(source_asset)
                    || !output_assets.insert(output_asset)
                {
                    return Err(StorageError("CORRUPT"));
                }
            }
        }
    }
    Ok(())
}

// History proofs are generated from the authenticated union of both original
// revision pointers. They are distinct from older single-head receipts.
fn verify_historical_work_item(source: &Value, output: &Value, record: &Value, source_ids: &BTreeSet<&str>, all_source_assets: &BTreeSet<&str>, output_ids: &mut BTreeSet<String>) -> Result<()> {
    let bad = || StorageError("CORRUPT");
    let source_fields = ["itemId", "type", "kind", "team", "revision", "documentSha256"];
    let mut package_fields = source_fields.to_vec();
    package_fields.push("package");
    if !(exact_json_keys(source, &source_fields) || exact_json_keys(source, &package_fields))
        || !exact_json_keys(output, &["sourceItemId","itemId","projectId","taskId","documentSha256","revision","assets","history"])
        || !hash(source["documentSha256"].as_str().ok_or_else(bad)?)
        || !hash(output["documentSha256"].as_str().ok_or_else(bad)?) {
        return Err(bad());
    }
    let head = source["revision"].as_u64().filter(|v| *v <= 9_007_199_254_740_991).ok_or_else(bad)?;
    if output["revision"] != head { return Err(bad()); }
    let history = output["history"].as_array().filter(|rows| !rows.is_empty() && rows.len() <= 128).ok_or_else(bad)?;
    let mut revisions = BTreeSet::new();
    let mut last = None;
    let mut current_head = None;
    for row in history {
        let revision = row["revision"].as_u64().filter(|v| *v <= 9_007_199_254_740_991).ok_or_else(bad)?;
        let current = row["current"].as_bool().ok_or_else(bad)?;
        let previous = row["previous"].as_bool().ok_or_else(bad)?;
        if !exact_json_keys(row, &["revision","sourceSha256","documentSha256","current","previous"])
            || !hash(row["sourceSha256"].as_str().ok_or_else(bad)?)
            || !hash(row["documentSha256"].as_str().ok_or_else(bad)?)
            || !current && !previous || last.is_some_and(|v| v >= revision) || !revisions.insert(revision) {
            return Err(bad());
        }
        if current { current_head = Some(revision); }
        if revision == head && (row["documentSha256"] != output["documentSha256"] || row["sourceSha256"] != record["sourceSha256"]) {
            return Err(bad());
        }
        last = Some(revision);
    }
    if current_head != Some(head) { return Err(bad()); }
    let assets = output["assets"].as_array().filter(|rows| rows.len() <= 256).ok_or_else(bad)?;
    let mut pairs = BTreeSet::new();
    let mut source_map = BTreeMap::new();
    let mut destination_map = BTreeMap::new();
    let mut file_shapes: BTreeMap<(&str,&str),(u64,bool)> = BTreeMap::new();
    let mut hash_shapes: BTreeMap<&str,(u64,bool)> = BTreeMap::new();
    for asset in assets {
        let source_id = asset["sourceAssetId"].as_str().filter(|v| !v.is_empty() && v.encode_utf16().count() <= 128 && !v.chars().any(char::is_control)).ok_or_else(bad)?;
        let id = asset["assetId"].as_str().filter(|v| valid_rehome_uuid(v)).ok_or_else(bad)?;
        let sha = asset["sha256"].as_str().filter(|v| hash(v)).ok_or_else(bad)?;
        let ext = asset["extension"].as_str().filter(|v| matches!(*v,"png"|"jpg"|"jpeg"|"webp"|"mp4"|"mov"|"webm"|"mkv"|"mp3"|"wav"|"m4a"|"ogg"|"aac"|"pptx"|"docx"|"xlsx"|"zip")).ok_or_else(bad)?;
        let bytes = asset["bytes"].as_u64().filter(|n| *n > 0 && *n <= 8*1024*1024).ok_or_else(bad)?;
        let thumb = asset["thumbnail"].as_bool().ok_or_else(bad)?;
        if !exact_json_keys(asset,&["sourceAssetId","assetId","sha256","bytes","extension","thumbnail"])
            || !pairs.insert((source_id,sha))
            || source_map.get(source_id).is_some_and(|prior| *prior != id)
            || destination_map.get(id).is_some_and(|prior| *prior != source_id) {
            return Err(bad());
        }
        if !source_map.contains_key(source_id) && (source_ids.contains(id) || all_source_assets.contains(id) || !output_ids.insert(id.to_owned())) { return Err(bad()); }
        source_map.insert(source_id,id);destination_map.insert(id,source_id);
        if file_shapes.insert((sha,ext),(bytes,thumb)).is_some_and(|prior| prior != (bytes,thumb)) { return Err(bad()); }
        if hash_shapes.insert(sha,(bytes,thumb)).is_some_and(|prior| prior != (bytes,thumb)) { return Err(bad()); }
    }
    if let Some(package) = source.get("package") {
        verify_work_package(package, source, &revisions, &pairs)?;
    }
    Ok(())
}

fn verify_work_package(package: &Value, source: &Value, revisions: &BTreeSet<u64>, pairs: &BTreeSet<(&str,&str)>) -> Result<()> {
    let bad = || StorageError("CORRUPT");
    let valid_id = |v: &Value| v.as_str().is_some_and(|s| !s.is_empty() && s.encode_utf16().count() <= 200 && !s.chars().any(char::is_control));
    if !exact_json_keys(package,&["sha256","itemId","snapshotItemId","versions","assets"])
        || !hash(package["sha256"].as_str().ok_or_else(bad)?) || !valid_id(&package["itemId"])
        || package["snapshotItemId"] != source["itemId"]
        || !package["snapshotItemId"].as_str().is_some_and(valid_rehome_uuid) { return Err(bad()); }
    let versions = package["versions"].as_array().filter(|v| !v.is_empty() && v.len() <= 128).ok_or_else(bad)?;
    let mut external = BTreeSet::new();let mut mapped = BTreeSet::new();
    for row in versions {
        let original=row["revision"].as_u64().filter(|v|*v<=9_007_199_254_740_991).ok_or_else(bad)?;
        let snapshot=row["snapshotRevision"].as_u64().filter(|v|*v<=9_007_199_254_740_991).ok_or_else(bad)?;
        if !exact_json_keys(row,&["revision","snapshotRevision","documentSha256"])
            || !hash(row["documentSha256"].as_str().ok_or_else(bad)?) || !external.insert(original) || !mapped.insert(snapshot) {return Err(bad());}
    }
    if &mapped != revisions {return Err(bad());}
    let assets=package["assets"].as_array().filter(|a|a.len()<=256).ok_or_else(bad)?;
    let mut original_pairs=BTreeSet::new();let mut mapped_pairs=BTreeSet::new();let mut snapshot_hashes=BTreeMap::new();
    for row in assets {
        if !exact_json_keys(row,&["assetId","snapshotAssetId","sha256"]) || !valid_id(&row["assetId"])
            || !row["snapshotAssetId"].as_str().is_some_and(valid_rehome_uuid) {return Err(bad());}
        let original=row["assetId"].as_str().ok_or_else(bad)?;
        let snapshot=row["snapshotAssetId"].as_str().ok_or_else(bad)?;
        let sha=row["sha256"].as_str().filter(|v|hash(v)).ok_or_else(bad)?;
        if !original_pairs.insert((original,sha)) {return Err(bad());}
        if snapshot_hashes.insert(snapshot,sha).is_some_and(|previous|previous!=sha) {return Err(bad());}
        mapped_pairs.insert((snapshot,sha));
    }
    if &mapped_pairs != pairs {return Err(bad());}
    Ok(())
}

// The native transform knows all names before publication. Bound even a
// prepared-only recovery to the exact detached IDs and hashed resources.
fn verify_native_work_inventory(plan: &LocalMigrationReceipt, items: &Value) -> Result<()> {
    let mut files: BTreeMap<(String, String), &LocalMigrationFileReceipt> = plan.files.iter()
        .map(|file| ((file.root.clone(),file.destination.clone()),file)).collect();
    let mut parents = BTreeSet::new();
    for file in &plan.files {
        let mut leaf = file.destination.as_str();
        while let Some((parent,_)) = leaf.rsplit_once('/') {
            parents.insert((file.root.as_str(),parent));
            leaf = parent;
        }
    }
    let dirs: BTreeSet<_> = plan.planned_directories.iter().map(|(r,d)|(r.as_str(),d.as_str())).collect();
    if parents != dirs || files.len()!=plan.files.len() || files.len()>2048 || dirs.len()>2048 {return Err(StorageError("CORRUPT"));}
    let mut take = |root:&str, path:&str, expected:Option<&str>, bytes:Option<u64>|->Result<u64> {
        let file = files.remove(&(root.to_owned(),path.to_owned())).ok_or(StorageError("CORRUPT"))?;
        if expected.is_some_and(|hash|hash!=file.sha256) || bytes.is_some_and(|n|n!=file.bytes) { return Err(StorageError("CORRUPT")); }
        Ok(file.bytes)
    };
    take("data","work/controller/musebench.sqlite",None,None)?;
    take("data","work/manifest.json",None,None)?;
    for record in items.as_array().ok_or(StorageError("CORRUPT"))? {
        let output = &record["output"];
        let item = output["itemId"].as_str().ok_or(StorageError("CORRUPT"))?;
        let workspace = format!("musebench-native-workspaces/work-{item}");
        if let Some(inputs) = record.get("inputs") {
            let inputs = inputs.as_array().filter(|rows| !rows.is_empty() && rows.len() <= 8).ok_or(StorageError("CORRUPT"))?;
            let mut ids = BTreeSet::new();
            let mut paths = BTreeSet::new();
            for input in inputs {
                let id = input["id"].as_str().filter(|id| valid_rehome_uuid(id)).ok_or(StorageError("CORRUPT"))?;
                let path = input["path"].as_str().ok_or(StorageError("CORRUPT"))?;
                let leaf = path.strip_prefix("inputs/").ok_or(StorageError("CORRUPT"))?;
                let (stem, ext) = leaf.rsplit_once('.').ok_or(StorageError("CORRUPT"))?;
                let sha = input["sha256"].as_str().filter(|value| hash(value)).ok_or(StorageError("CORRUPT"))?;
                let bytes = input["bytes"].as_u64().filter(|n| *n <= 2 * 1024 * 1024).ok_or(StorageError("CORRUPT"))?;
                if !exact_json_keys(input, &["id", "path", "sha256", "bytes"]) || !ids.insert(id)
                    || stem.is_empty() || !stem.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
                    || !crate::services::WORK_SOURCE_EXTENSIONS.contains(&ext) || !paths.insert(path.to_ascii_lowercase()) {
                    return Err(StorageError("CORRUPT"));
                }
                take("new-projects", &format!("{workspace}/{path}"), Some(sha), Some(bytes))?;
            }
        }
        let package = format!(r#"{{"name":"musebench-work-{item}","private":true,"scripts":{{}}}}"#);
        let package_hash = digest(package.as_bytes());
        take("new-projects",&format!("{workspace}/package.json"),Some(&package_hash),Some(package.len() as u64))?;
        take("data",&format!("work/controller/source-objects/{package_hash}"),Some(&package_hash),Some(package.len() as u64))?;
        if record["source"]["type"]=="legacy" {
            let hash = output["artifactSha256"].as_str().ok_or(StorageError("CORRUPT"))?;
            take("new-projects",&format!("{workspace}/work-artifact.json"),Some(hash),None)?;
            take("data",&format!("work/artifacts/{item}.json"),Some(hash),None)?;
        } else {
            let hash = output["documentSha256"].as_str().ok_or(StorageError("CORRUPT"))?;
            let base = format!("work/documents/{}",digest(item.as_bytes()));
            take("data",&format!("{base}/revisions.json"),None,None)?;
            let head_bytes=take("data",&format!("{base}/work-document.json"),Some(hash),None)?;
            if head_bytes==0 || head_bytes>512*1024 {return Err(StorageError("CORRUPT"));}
            let assets=output["assets"].as_array().ok_or(StorageError("CORRUPT"))?;
            let asset_dir=format!("work/studio/assets/{item}/assets");
            if !assets.is_empty() {take("data",&format!("{asset_dir}/catalog.json"),None,None)?;}
            if let Some(history) = output.get("history") {
                let history=history.as_array().ok_or(StorageError("CORRUPT"))?;
                if history.iter().any(|row|row["previous"]==true) {
                    take("data",&format!("{base}/revisions.previous.json"),None,None)?;
                }
                for row in history {
                    let rev=row["revision"].as_u64().ok_or(StorageError("CORRUPT"))?;
                    let sha=row["documentSha256"].as_str().ok_or(StorageError("CORRUPT"))?;
                    let expected_bytes=(row["revision"]==output["revision"]).then_some(head_bytes);
                    let size=take("data",&format!("{base}/snapshots/r{rev}-{sha}.json"),Some(sha),expected_bytes)?;
                    if size==0 || size>512*1024 {return Err(StorageError("CORRUPT"));}
                }
                let mut originals=BTreeSet::new();let mut thumbnails=BTreeSet::new();
                for asset in assets {
                    let sha=asset["sha256"].as_str().ok_or(StorageError("CORRUPT"))?;
                    let ext=asset["extension"].as_str().ok_or(StorageError("CORRUPT"))?;
                    let bytes=asset["bytes"].as_u64().ok_or(StorageError("CORRUPT"))?;
                    if originals.insert((sha,ext)) {
                        take("data",&format!("{asset_dir}/originals/{sha}.{ext}"),Some(sha),Some(bytes))?;
                    }
                    if asset["thumbnail"]==true && thumbnails.insert(sha) {
                        let size=take("data",&format!("{asset_dir}/thumbnails/{sha}.png"),None,None)?;
                        if size==0 || size>2*1024*1024 {return Err(StorageError("CORRUPT"));}
                    }
                }
                continue;
            }
            take("data",&format!("{base}/snapshots/r0-{hash}.json"),Some(hash),Some(head_bytes))?;
            let mut present=BTreeSet::new();
            for asset in assets {
                let sha=asset["sha256"].as_str().ok_or(StorageError("CORRUPT"))?;
                if !present.insert(sha) {continue;}
                take("data",&format!("{asset_dir}/thumbnails/{sha}.png"),None,None)?;
                let mut count=0;
                for ext in ["png","jpg","webp"] {
                    let name=format!("{asset_dir}/originals/{sha}.{ext}");
                    if plan.files.iter().any(|f|f.root=="data" && f.destination==name){
                        take("data",&name,Some(sha),None)?;
                        count+=1;
                    }
                }
                if count!=1{return Err(StorageError("CORRUPT"));}
            }
        }
    }
    if files.is_empty(){Ok(())}else{Err(StorageError("CORRUPT"))}
}

fn verify_migration_plan_commit(
    plan: &LocalMigrationReceipt,
    committed: &LocalMigrationReceipt,
    destination_identity: &str,
) -> Result<()> {
    if !plan.parts.is_empty() || !committed.parts.is_empty() || plan.schema_version == 2 || committed.schema_version == 2 {
        return local_migration_batch::verify_commit(plan, committed, destination_identity);
    }
    verify_migration_plan(plan, destination_identity)?;
    verify_migration_destination_receipt(committed, destination_identity)?;
    if committed.schema_version != plan.schema_version
        || committed.status != "committed"
        || committed.source_snapshot != plan.source_snapshot
        || committed.source_generation != plan.source_generation
        || committed.source_manifest_sha256 != plan.source_manifest_sha256
        || committed.destination_identity != plan.destination_identity
        || committed.selected_ids != plan.selected_ids
        || committed.planned_directories != plan.planned_directories
        || committed.code_receipt != plan.code_receipt
    {
        return Err(StorageError("CORRUPT"));
    }
    if plan.selected_ids.as_slice()==[local_migration_finance::SELECT] { return local_migration_finance::verify_commit(plan, committed); }
    let native = plan.work_receipt.as_ref().is_some_and(|work| work["status"] == "native-intent");
    if native && (plan.files.len() != committed.files.len()
        || !plan.files.iter().zip(&committed.files).all(|(p,c)| p.root == c.root && p.destination == c.destination && p.sha256 == c.sha256 && p.bytes == c.bytes)
        || plan.planned_directories.len() != committed.directories.len()) {
        return Err(StorageError("CORRUPT"));
    }
    if plan.work_receipt.is_some() {
        verify_work_receipt(plan,committed)?;
        let planned: BTreeSet<_> = plan.planned_directories.iter().cloned().collect();
        let actual: BTreeSet<_> = committed
            .directories
            .iter()
            .map(|row| (row.root.clone(), row.destination.clone()))
            .collect();
        let valid_directory = |row: &LocalMigrationDirectoryReceipt| {
            (row.root == "data"
                && (row.destination == "work" || row.destination.starts_with("work/")))
                || (row.root == "new-projects"
                    && (row.destination == "musebench-native-workspaces"
                        || row.destination.starts_with("musebench-native-workspaces/")))
        };
        let valid_file = |row: &LocalMigrationFileReceipt| {
            (row.root == "data" && row.destination.starts_with("work/"))
                || (row.root == "new-projects"
                    && row.destination.starts_with("musebench-native-workspaces/"))
        };
        if !planned.is_subset(&actual)
            || committed.directories.iter().any(|row| !valid_directory(row))
            || committed.files.is_empty()
            || committed.files.iter().any(|row| !valid_file(row))
        {
            return Err(StorageError("CORRUPT"));
        }

        // The fresh workspace root is derived from each original owner mapping.
        // Requiring it in the frozen output inventory prevents a final receipt
        // from redirecting rollback to an unrelated directory under the prefix.
        let receipt = committed.work_receipt.as_ref().ok_or(StorageError("CORRUPT"))?;
        let items = receipt["items"].as_array().ok_or(StorageError("CORRUPT"))?;
        let mut workspaces = BTreeSet::new();
        for item in items {
            let id = item["output"]["itemId"].as_str().ok_or(StorageError("CORRUPT"))?;
            let name = format!("work-{id}");
            let path = format!("musebench-native-workspaces/{name}");
            if !actual.contains(&("new-projects".to_owned(), path)) {
                return Err(StorageError("CORRUPT"));
            }
            workspaces.insert(name);
        }
        let workspace_allowed = |relative: &str| {
            relative.split('/').nth(1).is_some_and(|name| workspaces.contains(name))
        };
        if committed.files.iter().any(|row| row.root == "new-projects" && !workspace_allowed(&row.destination))
            || committed.directories.iter().any(|row| row.root == "new-projects"
                && row.destination != "musebench-native-workspaces" && !workspace_allowed(&row.destination)) {
            return Err(StorageError("CORRUPT"));
        }
    } else {
        let same_files = plan.files.len() == committed.files.len()
            && plan.files.iter().zip(&committed.files).all(|(planned, finalized)| {
                planned.root == finalized.root
                    && planned.destination == finalized.destination
                    && planned.sha256 == finalized.sha256
                    && planned.bytes == finalized.bytes
                    && planned.identity.is_none()
                    && finalized
                        .identity
                        .as_deref()
                        .is_some_and(valid_migration_identity)
            });
        let planned: BTreeSet<_> = plan.planned_directories.iter().cloned().collect();
        let actual: BTreeSet<_> = committed
            .directories
            .iter()
            .map(|row| (row.root.clone(), row.destination.clone()))
            .collect();
        if !same_files || planned != actual || committed.work_receipt.is_some() {
            return Err(StorageError("CORRUPT"));
        }
    }
    Ok(())
}
#[cfg(windows)]
fn migration_output_intent(destination:&MigrationDestination,root:&str,path:&str)->Result<Option<LocalMigrationOutputIntent>>{
    let bytes=match destination.read_migration_output_intent(&migration_output_key(root,path)){Ok(bytes)=>bytes,Err(crate::ordinary_profile::ProfileError::MissingEntry)=>return Ok(None),Err(_)=>return Err(StorageError("IO"))};
    let intent:LocalMigrationOutputIntent=serde_json::from_slice(&bytes).map_err(|_|StorageError("CORRUPT"))?;
    if intent.schema_version!=1||intent.root!=root||intent.destination!=path||!hash(&intent.sha256)||!valid_migration_identity(&intent.identity){return Err(StorageError("CORRUPT"));}Ok(Some(intent))
}
#[cfg(windows)]
fn migration_directory_intent(destination:&MigrationDestination,root:&str,path:&str)->Result<Option<LocalMigrationDirectoryIntent>>{
    let bytes=match destination.read_migration_directory_intent(&migration_output_key(root,path)){Ok(bytes)=>bytes,Err(crate::ordinary_profile::ProfileError::MissingEntry)=>return Ok(None),Err(_)=>return Err(StorageError("IO"))};
    let intent:LocalMigrationDirectoryIntent=serde_json::from_slice(&bytes).map_err(|_|StorageError("CORRUPT"))?;
    if !intent.valid_staging()||intent.root!=root||intent.destination!=path||!valid_migration_identity(&intent.identity){return Err(StorageError("CORRUPT"));}Ok(Some(intent))
}
#[cfg(windows)]
fn prepared_work_roots_absent(receipt:&LocalMigrationReceipt,destination:&MigrationDestination)->Result<bool>{
    if receipt.work_receipt.as_ref().is_none_or(|work| work["status"] == "native-intent") {
        return Ok(true);
    }
    for (root,path) in &receipt.planned_directories {
        if destination
            .migration_directory_identity_at(migration_root(root)?, path)
            .map_err(|_| StorageError("PATH_UNSAFE"))?
            .is_some()
        {
            return Ok(false);
        }
    }
    Ok(true)
}

#[cfg(windows)]
fn verify_receipt_owned_directory_inventory(
    receipt: &LocalMigrationReceipt,
    destination: &MigrationDestination,
    allow_missing: bool,
) -> Result<()> {
    use std::collections::BTreeSet;
    let mut listed_children: BTreeSet<(String, String, String)> = BTreeSet::new();
    for file in &receipt.files {
        let parent = file.destination.rsplit_once('/').map_or("", |(parent, _)| parent);
        let name = file.destination.rsplit('/').next().ok_or(StorageError("CORRUPT"))?;
        listed_children.insert((file.root.clone(), parent.to_owned(), name.to_owned()));
    }
    for directory in &receipt.directories {
        let parent = directory
            .destination
            .rsplit_once('/')
            .map_or("", |(parent, _)| parent);
        let name = directory
            .destination
            .rsplit('/')
            .next()
            .ok_or(StorageError("CORRUPT"))?;
        listed_children.insert((directory.root.clone(), parent.to_owned(), name.to_owned()));
    }

    let mut scanned = 0usize;
    for directory in &receipt.directories {
        let root = migration_root(&directory.root)?;
        let identity = destination
            .migration_directory_identity_at(root, &directory.destination)
            .map_err(|_| StorageError("PATH_UNSAFE"))?;
        match identity {
            None if allow_missing => continue,
            Some(identity) if identity == directory.identity => {}
            _ => return Err(StorageError("CONFLICT")),
        }

        let base = match root {
            MigrationRoot::Data => destination.data_dir(),
            MigrationRoot::Projects => destination.projects_dir(),
            MigrationRoot::NewProjects => destination.new_projects_dir(),
        };
        let path = directory
            .destination
            .split('/')
            .fold(base.to_path_buf(), |path, component| path.join(component));
        let mut observed = BTreeSet::new();
        for entry in std::fs::read_dir(&path).map_err(|_| StorageError("CONFLICT"))? {
            scanned += 1;
            if scanned > 8192 {
                return Err(StorageError("CONFLICT"));
            }
            let entry = entry.map_err(|_| StorageError("CONFLICT"))?;
            let name = entry
                .file_name()
                .into_string()
                .map_err(|_| StorageError("CONFLICT"))?;
            let entry_type = entry.file_type().map_err(|_| StorageError("CONFLICT"))?;
            if entry_type.is_symlink()
                || !(entry_type.is_file() || entry_type.is_dir())
                || !listed_children.contains(&(
                    directory.root.clone(),
                    directory.destination.clone(),
                    name.clone(),
                ))
                || !observed.insert(name)
            {
                return Err(StorageError("CONFLICT"));
            }
        }
        if destination
            .migration_directory_identity_at(root, &directory.destination)
            .map_err(|_| StorageError("PATH_UNSAFE"))?
            .as_deref()
            != Some(directory.identity.as_str())
        {
            return Err(StorageError("CONFLICT"));
        }

        let expected: BTreeSet<_> = listed_children
            .iter()
            .filter(|(root, parent, _)| {
                root == &directory.root && parent == &directory.destination
            })
            .map(|(_, _, name)| name.clone())
            .collect();
        let children_match = if allow_missing {
            observed.is_subset(&expected)
        } else {
            observed == expected
        };
        if !children_match {
            return Err(StorageError("CONFLICT"));
        }
    }

    for file in &receipt.files {
        let identity = destination
            .migration_file_identity_at(migration_root(&file.root)?, &file.destination)
            .map_err(|_| StorageError("PATH_UNSAFE"))?;
        match (identity, file.identity.as_deref()) {
            (Some(actual), Some(expected)) if actual == expected => {}
            (None, _) if allow_missing => {}
            _ => return Err(StorageError("CONFLICT")),
        }
    }
    destination.revalidate().map_err(|_| StorageError("PATH_UNSAFE"))?;
    Ok(())
}

#[cfg(windows)]
fn verified_committed_outputs(
    receipt: &LocalMigrationReceipt,
    destination: &MigrationDestination,
    allow_missing: bool,
) -> Result<RollbackInventory> {
    verify_receipt_owned_directory_inventory(receipt, destination, allow_missing)?;
    let mut remaining = RollbackInventory::default();
    for (index, file) in receipt.files.iter().enumerate() {
        let root = migration_root(&file.root)?;
        let identity = destination.migration_file_identity_at(root, &file.destination)
            .map_err(|_| StorageError("PATH_UNSAFE"))?;
        let matches = destination.migration_file_matches_at(root, &file.destination, &file.sha256, file.bytes)
            .map_err(|_| StorageError("PATH_UNSAFE"))?;
        match (identity, matches) {
            (Some(id), Some(true)) if Some(id.as_str()) == file.identity.as_deref() => {
                remaining.files.push((index, id, file.bytes));
            }
            (None, None) if allow_missing => {}
            _ => return Err(StorageError("CONFLICT")),
        }
    }
    for (index, dir) in receipt.directories.iter().enumerate() {
        let root = migration_root(&dir.root)?;
        match destination.migration_directory_identity_at(root, &dir.destination)
            .map_err(|_| StorageError("PATH_UNSAFE"))? {
            Some(id) if id == dir.identity => remaining.directories.push((index, id)),
            None if allow_missing => {}
            _ => return Err(StorageError("CONFLICT")),
        }
    }
    Ok(remaining)
}

#[cfg(windows)]
pub fn prepare_local_rollback(destination_path: &Path) -> Result<LocalMigrationRollback> {
    let destination=crate::ordinary_profile::open_existing_migration_profile(destination_path).map_err(|_|StorageError("PATH_UNSAFE"))?;
    let plan_bytes=destination.read_migration_receipt().map_err(|_|StorageError("CORRUPT"))?;
    let plan:LocalMigrationReceipt=serde_json::from_slice(&plan_bytes).map_err(|_|StorageError("CORRUPT"))?;
    verify_migration_plan(&plan,&destination.migration_root_identity())?;
    let (mut receipt,prepared_only)=match destination.read_migration_commit(){
        Ok(bytes)=>{
            let committed:LocalMigrationReceipt=serde_json::from_slice(&bytes).map_err(|_|StorageError("CORRUPT"))?;
            verify_migration_plan_commit(&plan,&committed,&destination.migration_root_identity())?;
            (committed,false)
        },
        Err(crate::ordinary_profile::ProfileError::MissingEntry)=>{
            if !prepared_work_roots_absent(&plan,&destination)?{return Err(StorageError("CONFLICT"));}
            (plan.clone(),true)
        },
        Err(_)=>return Err(StorageError("IO")),
    };
    local_migration_batch::recover_markers(&mut receipt,&destination)?;
    let parts=if receipt.parts.is_empty(){std::slice::from_ref(&receipt)}else{&receipt.parts};
    let sources:Vec<_>=if prepared_only{Vec::new()}else{
        parts.iter().enumerate().filter_map(|(i,part)| {
            let source=review_migration_snapshot(&part.source_snapshot).ok()?;
            verify_migration_receipt(&source,part,&destination.migration_root_identity()).ok()?;
            Some((i,source))
        }).collect()
    };
    let rollback_started=match destination.read_migration_rollback(){
        Ok(bytes)=>{let record:LocalMigrationRollbackReceipt=serde_json::from_slice(&bytes).map_err(|_|StorageError("CORRUPT"))?;if record.schema_version!=1||record.status!="in-progress"||record.source_manifest_sha256!=receipt.source_manifest_sha256||record.destination_identity!=receipt.destination_identity{return Err(StorageError("CORRUPT"));}true},
        Err(crate::ordinary_profile::ProfileError::MissingEntry)=>false,
        Err(_)=>return Err(StorageError("IO")),
    };
    let rollback_complete=match destination.read_migration_rollback_complete(){
        Ok(bytes)=>{let record:LocalMigrationRollbackReceipt=serde_json::from_slice(&bytes).map_err(|_|StorageError("CORRUPT"))?;if record.schema_version!=1||record.status!="complete"||record.source_manifest_sha256!=receipt.source_manifest_sha256||record.destination_identity!=receipt.destination_identity{return Err(StorageError("CORRUPT"));}true},
        Err(crate::ordinary_profile::ProfileError::MissingEntry)=>false,
        Err(_)=>return Err(StorageError("IO")),
    };
    if rollback_complete {
        verify_migration_profile_ready(&destination)?;
        for file in &receipt.files { if destination.migration_file_identity_at(migration_root(&file.root)?,&file.destination).map_err(|_|StorageError("PATH_UNSAFE"))?.is_some(){return Err(StorageError("CONFLICT"));} }
        let directories=if prepared_only{receipt.planned_directories.iter().map(|(root,path)|(root.as_str(),path.as_str())).collect::<Vec<_>>()}else{receipt.directories.iter().map(|directory|(directory.root.as_str(),directory.destination.as_str())).collect::<Vec<_>>()};
        for (root,path) in directories { if destination.migration_directory_identity_at(migration_root(root)?,path).map_err(|_|StorageError("PATH_UNSAFE"))?.is_some(){return Err(StorageError("CONFLICT"));} }
    }
    // Count present, verified outputs. A plan can include files never written.
    let remaining = if prepared_only {
        local_migration_batch::verify_interrupted_inventory(&receipt, &destination)?
    } else {
        verified_committed_outputs(&receipt, &destination, rollback_started)?
    };
    let files = remaining.files.len();
    let dirs = remaining.directories.len() + remaining.staged.len();
    let summary = if rollback_complete {
        if files != 0 || dirs != 0 { return Err(StorageError("CONFLICT")); }
        "Rollback is already complete. No receipt-owned outputs remain.".to_owned()
    } else {
        let source_state = if prepared_only {
            "No commit was published. Recovery includes only files with a matching journal entry that are empty or match the expected contents.".to_owned()
        } else if sources.len() == parts.len() {
            format!("Revalidated {} source export(s). Destination receipt {}.", parts.len(), receipt.source_manifest_sha256)
        } else if parts.len() == 1 {
            "The source export is unavailable or no longer validates. Rollback uses the verified destination receipt.".to_owned()
        } else {
            format!("Revalidated {} of {} source exports. Rollback uses the destination-owned receipt inventory.", sources.len(), parts.len())
        };
        let status = if rollback_started { "Resume the interrupted rollback." }
            else if prepared_only { "Recover an interrupted transfer." }
            else { "Roll back the completed transfer." };
        let action = if files == 0 && dirs == 0 {
            "No files or folders remain to remove. Confirmation records rollback completion.".to_owned()
        } else {
            format!("Verified for removal from the destination\nFiles remaining • {files}\nFolders remaining • {dirs}\n\nChanged or unrelated contents block removal.")
        };
        format!("{status}\n\n{action}\n\n{source_state}")
    };
    Ok(LocalMigrationRollback { summary, receipt, destination, sources, rollback_started, prepared_only, rollback_complete, remaining })
}
#[cfg(not(windows))]
pub fn prepare_local_rollback(_: &Path) -> Result<LocalMigrationRollback> { Err(StorageError("UNSUPPORTED")) }

#[cfg(windows)]
fn pin_rollback_start(destination: &MigrationDestination, receipt: &LocalMigrationReceipt) -> Result<std::fs::File> {
    let guard = destination.pin_rollback_start().map_err(|_| StorageError("CONFLICT"))?;
    let bytes = destination.read_migration_rollback().map_err(|_| StorageError("IO"))?;
    let record: LocalMigrationRollbackReceipt =
        serde_json::from_slice(&bytes).map_err(|_| StorageError("CORRUPT"))?;
    if record.schema_version != 1 || record.status != "in-progress"
        || record.source_manifest_sha256 != receipt.source_manifest_sha256
        || record.destination_identity != receipt.destination_identity
    {
        return Err(StorageError("CORRUPT"));
    }
    Ok(guard)
}

#[cfg(windows)]
fn commit_local_rollback(rollback: LocalMigrationRollback) -> Result<()> {
    commit_local_rollback_observed(rollback, || {})
}

#[cfg(windows)]
fn commit_local_rollback_observed(rollback: LocalMigrationRollback, before_completion: impl FnOnce()) -> Result<()> {
    // Keep these handles alive across validation, removal and final readback.
    let _plan = rollback.destination.pin_migration_plan().map_err(|_| StorageError("CONFLICT"))?;
    let _commit = if rollback.prepared_only {
        None
    } else {
        Some(rollback.destination.pin_migration_commit().map_err(|_| StorageError("CONFLICT"))?)
    };
    let destination=&rollback.destination;
    let current_plan_bytes=destination.read_migration_receipt().map_err(|_|StorageError("CORRUPT"))?;
    let current_plan:LocalMigrationReceipt=serde_json::from_slice(&current_plan_bytes).map_err(|_|StorageError("CORRUPT"))?;
    if rollback.prepared_only {
        verify_migration_plan(&current_plan,&destination.migration_root_identity())?;
        let mut recovered=current_plan.clone();
        local_migration_batch::recover_markers(&mut recovered,destination)?;
        if !matches!(destination.read_migration_commit(), Err(crate::ordinary_profile::ProfileError::MissingEntry))
            || recovered != rollback.receipt
            || local_migration_batch::verify_interrupted_inventory(&recovered,destination)? != rollback.remaining
            ||!prepared_work_roots_absent(&current_plan,destination)?{return Err(StorageError("CONFLICT"));}
    } else {
        let bytes=destination.read_migration_commit().map_err(|_|StorageError("CORRUPT"))?;
        let current_commit:LocalMigrationReceipt=serde_json::from_slice(&bytes).map_err(|_|StorageError("CORRUPT"))?;
        verify_migration_plan_commit(&current_plan,&current_commit,&destination.migration_root_identity())?;
        if serde_json::to_value(&current_commit).map_err(|_|StorageError("CORRUPT"))?!=serde_json::to_value(&rollback.receipt).map_err(|_|StorageError("CORRUPT"))?{return Err(StorageError("CONFLICT"));}
        for (index,source) in &rollback.sources {
            let part=if rollback.receipt.parts.is_empty(){&rollback.receipt}else{rollback.receipt.parts.get(*index).ok_or(StorageError("CORRUPT"))?};
            verify_migration_receipt(source,part,&destination.migration_root_identity())?;
        }
    }
    let complete=match destination.read_migration_rollback_complete(){Ok(bytes)=>{let record:LocalMigrationRollbackReceipt=serde_json::from_slice(&bytes).map_err(|_|StorageError("CORRUPT"))?;if record.status!="complete"||record.schema_version!=1||record.source_manifest_sha256!=rollback.receipt.source_manifest_sha256||record.destination_identity!=rollback.receipt.destination_identity{return Err(StorageError("CORRUPT"));}true},Err(crate::ordinary_profile::ProfileError::MissingEntry)=>false,Err(_)=>return Err(StorageError("IO"))};
    if complete {
        if !rollback.prepared_only {
            verify_receipt_owned_directory_inventory(&rollback.receipt, destination, true)?;
        }
        for file in &rollback.receipt.files { if destination.migration_file_identity_at(migration_root(&file.root)?,&file.destination).map_err(|_|StorageError("PATH_UNSAFE"))?.is_some(){return Err(StorageError("CONFLICT"));} }
        let directories=if rollback.prepared_only{rollback.receipt.planned_directories.iter().map(|(root,path)|(root.as_str(),path.as_str())).collect::<Vec<_>>()}else{rollback.receipt.directories.iter().map(|directory|(directory.root.as_str(),directory.destination.as_str())).collect::<Vec<_>>()};
        for (root,path) in directories { if destination.migration_directory_identity_at(migration_root(root)?,path).map_err(|_|StorageError("PATH_UNSAFE"))?.is_some(){return Err(StorageError("CONFLICT"));} }
        verify_migration_profile_ready(destination)?;
        return Ok(());
    }
    if rollback.rollback_complete || (!rollback.prepared_only &&
        verified_committed_outputs(&rollback.receipt, destination, rollback.rollback_started)? != rollback.remaining)
    {
        return Err(StorageError("CONFLICT"));
    }
    if !rollback.rollback_started {
        let record=LocalMigrationRollbackReceipt{schema_version:1,status:"in-progress".into(),source_manifest_sha256:rollback.receipt.source_manifest_sha256.clone(),destination_identity:rollback.receipt.destination_identity.clone()};
        let bytes=serde_json::to_vec(&record).map_err(|_|StorageError("INVALID"))?;
        destination.create_migration_rollback(&bytes).map_err(migration_publication_error)?;
    }
    let _start = pin_rollback_start(destination, &rollback.receipt)?;
    if !matches!(destination.read_migration_rollback_complete(), Err(crate::ordinary_profile::ProfileError::MissingEntry)) {
        return Err(StorageError("CONFLICT"));
    }
    if rollback.prepared_only {
        if !prepared_work_roots_absent(&rollback.receipt,destination)?{return Err(StorageError("CONFLICT"));}
        for (index, reviewed_id, reviewed_size) in &rollback.remaining.files {
            let file = &rollback.receipt.files[*index];
            let root=migration_root(&file.root)?;
            if let Some((identity,size))=destination.migration_file_facts_at(root,&file.destination).map_err(|_|StorageError("PATH_UNSAFE"))? {
                if &identity != reviewed_id || &size != reviewed_size { return Err(StorageError("CONFLICT")); }
                let intent=migration_output_intent(destination,&file.root,&file.destination)?.ok_or(StorageError("CONFLICT"))?;
                if intent.identity!=identity||intent.sha256!=file.sha256||intent.bytes!=file.bytes{return Err(StorageError("CONFLICT"));}
                if size==0 {destination.remove_migration_empty_file_if_owned_at(root,&file.destination,&identity).map_err(|_|StorageError("CONFLICT"))?;}
                else if destination.migration_file_matches_at(root,&file.destination,&file.sha256,file.bytes).map_err(|_|StorageError("PATH_UNSAFE"))?==Some(true){destination.remove_migration_file_if_owned_at(root,&file.destination,&file.sha256,file.bytes,&identity).map_err(|_|StorageError("CONFLICT"))?;}
                else{return Err(StorageError("CONFLICT"));}
            }
        }
        for (index, staging, reviewed_id) in &rollback.remaining.staged {
            let (root_name, path) = &rollback.receipt.planned_directories[*index];
            let intent = migration_directory_intent(destination, root_name, path)?
                .ok_or(StorageError("CONFLICT"))?;
            if intent.staging.as_ref() != Some(staging) || &intent.identity != reviewed_id {
                return Err(StorageError("CONFLICT"));
            }
            destination.remove_migration_directory_at(migration_root(root_name)?, staging, reviewed_id)
                .map_err(|_| StorageError("CONFLICT"))?;
        }
        let mut planned_directories = rollback.remaining.directories.iter().map(|(index, id)| {
            (&rollback.receipt.planned_directories[*index], id)
        }).collect::<Vec<_>>();
        planned_directories.sort_by_key(|((_,path),_)|std::cmp::Reverse(path.matches('/').count()));
        for ((root_name,path), reviewed_id) in planned_directories {
            if let Some(identity)=destination.migration_directory_identity_at(migration_root(root_name)?,path).map_err(|_|StorageError("PATH_UNSAFE"))? {
                let intent=migration_directory_intent(destination,root_name,path)?.ok_or(StorageError("CONFLICT"))?;
                if &identity != reviewed_id || intent.identity!=identity{return Err(StorageError("CONFLICT"));}
                destination.remove_migration_directory_at(migration_root(root_name)?,path,&identity).map_err(|_|StorageError("CONFLICT"))?;
            }
        }
        if local_migration_batch::verify_interrupted_inventory(&rollback.receipt, destination)? != RollbackInventory::default() {
            return Err(StorageError("CONFLICT"));
        }
    } else {
        for (index, identity, _) in &rollback.remaining.files {
            let file = &rollback.receipt.files[*index];
            destination.remove_migration_file_if_owned_at(migration_root(&file.root)?,&file.destination,&file.sha256,file.bytes,identity).map_err(|_|StorageError("CONFLICT"))?;
        }
        let mut directories = rollback.remaining.directories.iter().map(|(index, _)| &rollback.receipt.directories[*index]).collect::<Vec<_>>();
        directories.sort_by_key(|directory|std::cmp::Reverse(directory.destination.matches('/').count()));
        for directory in directories { destination.remove_migration_directory_at(migration_root(&directory.root)?,&directory.destination,&directory.identity).map_err(|_|StorageError("CONFLICT"))?; }
        if verified_committed_outputs(&rollback.receipt, destination, true)? != RollbackInventory::default() {
            return Err(StorageError("CONFLICT"));
        }
    }
    before_completion();
    let record = LocalMigrationRollbackReceipt {
        schema_version: 1,
        status: "complete".into(),
        source_manifest_sha256: rollback.receipt.source_manifest_sha256.clone(),
        destination_identity: rollback.receipt.destination_identity.clone(),
    };
    let bytes = serde_json::to_vec(&record).map_err(|_| StorageError("INVALID"))?;
    destination.create_migration_rollback_complete(&bytes).map_err(migration_publication_error)?;
    for (_,source) in rollback.sources { source._reader.owner.verify()?; source._source.verify(&source._reader.owner)?; }
    verify_migration_profile_ready(destination)
}
#[cfg(not(windows))]
fn commit_local_rollback(_: LocalMigrationRollback) -> Result<()> { Err(StorageError("UNSUPPORTED")) }

#[cfg(windows)]
enum MigrationControllerState {
    Ordinary,
    CommittedWithoutCode,
    RolledBack,
}

#[cfg(windows)]
fn migration_controller_state(roots: &crate::ordinary_profile::OrdinarySourceRoots) -> Result<MigrationControllerState> {
    let plan = match roots.read_migration_receipt() {
        Ok(bytes) => serde_json::from_slice::<LocalMigrationReceipt>(&bytes).map_err(|_|StorageError("CORRUPT"))?,
        Err(crate::ordinary_profile::ProfileError::MissingEntry) => {
            for marker in [roots.read_migration_commit(), roots.read_migration_rollback(), roots.read_migration_rollback_complete()] { match marker { Ok(_) => return Err(StorageError("CORRUPT")), Err(crate::ordinary_profile::ProfileError::MissingEntry) => {}, Err(_) => return Err(StorageError("IO")) } }
            return Ok(MigrationControllerState::Ordinary);
        },
        Err(_) => return Err(StorageError("IO")),
    };
    verify_migration_plan(&plan,&roots.migration_root_identity())?;
    let committed=match roots.read_migration_commit(){Ok(bytes)=>Some(serde_json::from_slice::<LocalMigrationReceipt>(&bytes).map_err(|_|StorageError("CORRUPT"))?),Err(crate::ordinary_profile::ProfileError::MissingEntry)=>None,Err(_)=>return Err(StorageError("IO"))};
    let rollback=match roots.read_migration_rollback(){Ok(bytes)=>Some(serde_json::from_slice::<LocalMigrationRollbackReceipt>(&bytes).map_err(|_|StorageError("CORRUPT"))?),Err(crate::ordinary_profile::ProfileError::MissingEntry)=>None,Err(_)=>return Err(StorageError("IO"))};
    let rollback_complete=match roots.read_migration_rollback_complete(){Ok(bytes)=>Some(serde_json::from_slice::<LocalMigrationRollbackReceipt>(&bytes).map_err(|_|StorageError("CORRUPT"))?),Err(crate::ordinary_profile::ProfileError::MissingEntry)=>None,Err(_)=>return Err(StorageError("IO"))};
    match (committed,rollback,rollback_complete){
        (None,Some(started),Some(done))=>{if started.schema_version!=1||started.status!="in-progress"||done.schema_version!=1||done.status!="complete"||started.source_manifest_sha256!=plan.source_manifest_sha256||done.source_manifest_sha256!=plan.source_manifest_sha256||started.destination_identity!=plan.destination_identity||done.destination_identity!=plan.destination_identity{return Err(StorageError("CORRUPT"));}if !prepared_work_roots_absent(&plan,roots)?{return Err(StorageError("CONFLICT"));}return Ok(MigrationControllerState::RolledBack);}
        (None,None,None)=>return Err(StorageError("CONFLICT")),
        (None,_,_)=>return Err(StorageError("CORRUPT")),
        (Some(committed),rollback,rollback_complete)=>{
            verify_migration_plan_commit(&plan,&committed,&roots.migration_root_identity())?;
            match (rollback,rollback_complete){
                (Some(started),Some(done))=>{if started.schema_version!=1||started.status!="in-progress"||done.schema_version!=1||done.status!="complete"||started.source_manifest_sha256!=committed.source_manifest_sha256||done.source_manifest_sha256!=committed.source_manifest_sha256||started.destination_identity!=committed.destination_identity||done.destination_identity!=committed.destination_identity{return Err(StorageError("CORRUPT"));} return Ok(MigrationControllerState::RolledBack);}
                (None,None)=>{},(None,Some(_))=>return Err(StorageError("CORRUPT")),(Some(_),None)=>return Err(StorageError("CONFLICT")),
            }
            if committed.code_receipt.is_none()
                && !committed.files.iter().any(|file| file.root=="data" && file.destination.eq_ignore_ascii_case("musebench.sqlite"))
            {
                return Ok(MigrationControllerState::CommittedWithoutCode);
            }
        }
    }
    Ok(MigrationControllerState::Ordinary)
}
#[cfg(windows)]
pub(crate) fn verify_migration_profile_ready(roots: &MigrationDestination) -> Result<()> {
    migration_controller_state(roots).map(|_| ())
}

/// A detached Work or Sites store can be the only selected store. Its destination
/// had no Code database before migration. A completed rollback restores the same
/// empty baseline. Only those reviewed states may create an otherwise absent DB.
#[cfg(windows)]
pub(crate) fn initialize_missing_migration_controller(roots: &MigrationDestination) -> Result<bool> {
    match migration_controller_state(roots)? {
        MigrationControllerState::Ordinary => return Ok(false),
        MigrationControllerState::RolledBack => match roots.require_empty_for_migration() {
            Ok(()) => {}
            Err(crate::ordinary_profile::ProfileError::Collision) => return Ok(false),
            Err(_) => return Err(StorageError("PATH_UNSAFE")),
        },
        MigrationControllerState::CommittedWithoutCode => {}
    }
    if roots.migration_file_identity_at(migration_root("data")?, "musebench.sqlite")
        .map_err(|_| StorageError("PATH_UNSAFE"))?.is_some() {
        return Ok(false);
    }
    roots.publish_empty_controller().map_err(|_| StorageError("CONFLICT"))?;
    Ok(true)
}

#[cfg(not(windows))]
pub(crate) fn verify_migration_profile_ready(_: &MigrationDestination) -> Result<()> { Ok(()) }

#[cfg(test)]
mod migration_plan_commit_tests {
    use super::*;

    fn base_receipt(status:&str,selected_ids:Vec<String>,files:Vec<LocalMigrationFileReceipt>,directories:Vec<LocalMigrationDirectoryReceipt>,planned_directories:Vec<(String,String)>)->LocalMigrationReceipt {
        LocalMigrationReceipt{
            schema_version:1,
            status:status.to_owned(),
            parts:Vec::new(),
            source_snapshot:PathBuf::from(r"C:\migration-fixture\snapshot"),
            source_generation:"fixture-generation".to_owned(),
            source_manifest_sha256:"a".repeat(64),
            destination_identity:"1:2".to_owned(),
            selected_ids,
            files,
            directories,
            planned_directories,
            code_receipt:None,
            work_receipt:None,
        }
    }

    #[test]
    fn migration_commit_must_match_frozen_site_plan() {
        let planned=base_receipt("prepared",vec!["sites-local".to_owned()],vec![LocalMigrationFileReceipt{
            root:"data".to_owned(),destination:"sites/library.json".to_owned(),sha256:"b".repeat(64),bytes:32,identity:None,
        }],vec![],vec![("data".to_owned(),"sites".to_owned())]);
        let mut committed=planned.clone();
        committed.status="committed".to_owned();
        committed.files[0].identity=Some("3:4".to_owned());
        committed.directories.push(LocalMigrationDirectoryReceipt{root:"data".to_owned(),destination:"sites".to_owned(),identity:"3:5".to_owned()});
        assert!(verify_migration_plan_commit(&planned,&committed,"1:2").is_ok());

        committed.selected_ids=vec!["work:11111111-1111-1111-1111-111111111111".to_owned()];
        assert!(verify_migration_plan_commit(&planned,&committed,"1:2").is_err());
    }

    #[test]
    fn migration_work_commit_requires_mapped_items_and_clean_job_result() {
        let source_id="11111111-1111-1111-1111-111111111111";
        let new_item="22222222-2222-2222-2222-222222222222";
        let project="33333333-3333-3333-3333-333333333333";
        let task="44444444-4444-4444-4444-444444444444";
        let selected=vec![format!("work:{source_id}")];
        let planned_dirs=vec![("data".to_owned(),"work".to_owned()),("new-projects".to_owned(),"musebench-native-workspaces".to_owned())];
        let mut plan=base_receipt("prepared",selected,vec![],vec![],planned_dirs.clone());
        plan.work_receipt=Some(json!({"status":"intent","sourceManifestSha256":"a".repeat(64),"sourceItemIds":[source_id]}));

        let digest="b".repeat(64);
        let item=json!({
            "source":{"itemId":source_id,"type":"legacy","kind":"dashboard","team":"operations","artifactSha256":digest},
            "output":{"sourceItemId":source_id,"itemId":new_item,"projectId":project,"taskId":task,"artifactSha256":digest},
            "sourceSha256":"c".repeat(64)
        });
        let mut committed=base_receipt("committed",plan.selected_ids.clone(),vec![LocalMigrationFileReceipt{
            root:"data".to_owned(),destination:"work/artifacts/item.json".to_owned(),sha256:"d".repeat(64),bytes:40,identity:Some("5:6".to_owned()),
        }],vec![
            LocalMigrationDirectoryReceipt{root:"data".to_owned(),destination:"work".to_owned(),identity:"5:7".to_owned()},
            LocalMigrationDirectoryReceipt{root:"new-projects".to_owned(),destination:"musebench-native-workspaces".to_owned(),identity:"5:8".to_owned()},
            LocalMigrationDirectoryReceipt{root:"new-projects".to_owned(),destination:format!("musebench-native-workspaces/work-{new_item}"),identity:"5:9".to_owned()},
        ],planned_dirs);
        committed.work_receipt=Some(json!({
            "status":"complete","sourceManifestSha256":"a".repeat(64),"sourceItemIds":[source_id],"items":[item],"ordinaryReopenConfirmed":true,
            "cleanup":{"rootExit":0,"helperExit":0,"activeProcesses":0,"reason":"rootExit"}
        }));
        assert!(verify_migration_plan_commit(&plan,&committed,"1:2").is_ok());

        committed.work_receipt.as_mut().unwrap()["cleanup"]["helperExit"]=json!(1);
        assert!(verify_migration_plan_commit(&plan,&committed,"1:2").is_err());
        committed.work_receipt.as_mut().unwrap()["cleanup"]["helperExit"]=json!(0);
        committed.files[0].root="projects".to_owned();
        assert!(verify_migration_plan_commit(&plan,&committed,"1:2").is_err());
        committed.files[0].root="data".to_owned();
        committed.work_receipt.as_mut().unwrap()["items"][0]["output"]["itemId"]=json!("55555555-5555-5555-5555-555555555555");
        assert!(verify_migration_plan_commit(&plan,&committed,"1:2").is_err());
    }
    include!("review_work_history_test.rs");
}

#[cfg(all(test, windows))]
#[path = "review_rollback_filesystem_test.rs"]
mod rollback_filesystem_test;

fn review_database(
    reader: &mut Reader,
    path: &Path,
    asset: &Asset,
    receipt: &DatabaseReceipt,
) -> Result<(String, bool)> {
    if asset.sha256 != receipt.sha256
        || asset.bytes != receipt.bytes
        || !hash(&receipt.ddl_fingerprint)
    {
        return Err(StorageError("CORRUPT"));
    }
    const MAX_DATABASE: u64 = 32 * 1024 * 1024;
    if asset.bytes > MAX_DATABASE {
        reader.payload(path, asset)?;
        return Ok((
            format!(
                "{}: file hash verified. Schema review exceeds the 32 MiB limit.",
                label(&asset.store_id)
            ),
            false,
        ));
    }
    // Read once through the same guarded file whose bytes are authenticated.
    // SQLite receives only a private memory image and never opens its pathname or sidecars.
    let bytes = reader.bytes(path, asset.bytes)?;
    if bytes.len() as u64 != asset.bytes || digest(&bytes) != asset.sha256 {
        return Err(StorageError("CORRUPT"));
    }
    if bytes.get(..16) != Some(b"SQLite format 3\0") {
        return Err(StorageError("CORRUPT"));
    }
    if bytes.get(18..20) == Some(&[2, 2]) {
        return Ok((
            format!(
                "{}: file hash verified. WAL-format schema inspection is unavailable.",
                label(&asset.store_id)
            ),
            false,
        ));
    }
    let corrupt = |_| StorageError("CORRUPT");
    let mut db = rusqlite::Connection::open_in_memory().map_err(corrupt)?;
    db.deserialize_read_exact("main", bytes.as_slice(), bytes.len(), true)
        .map_err(corrupt)?;
    drop(bytes);
    db.execute_batch("PRAGMA query_only=ON; PRAGMA trusted_schema=OFF; PRAGMA temp_store=MEMORY")
        .map_err(corrupt)?;
    if !super::inventory::qualify_snapshot(&db, receipt.store_id)? {
        return Err(StorageError("UNSUPPORTED"));
    }
    let (ddl, counts) = schema(&db)?;
    if ddl != receipt.ddl_fingerprint
        || counts.len() != receipt.table_counts.len()
        || counts
            .iter()
            .zip(&receipt.table_counts)
            .any(|((name, count), row)| *name != row.name || count.to_string() != row.row_count)
    {
        return Err(StorageError("CORRUPT"));
    }
    reader.bound()?;
    if receipt.store_id != musebench_core::storage::StoreId::SpacesHub {
        if let Some(rows) = controller_membership_review::read(&db, reader.deadline) {
            reader.sealed_membership.insert(asset.store_id.clone(), rows);
        }
        reader.bound()?;
    }
    if receipt.store_id == musebench_core::storage::StoreId::Controller {
        reader.sealed_history = chat_history_review::read(&db, reader.deadline);
        reader.bound()?;
        reader.sealed_code_drafts = code_draft_review::read(&db, reader.deadline);
        reader.bound()?;
    }
    Ok((
        format!(
            "{}: supported schema and all {} table counts matched the snapshot receipt.",
            label(&asset.store_id),
            counts.len()
        ),
        true,
    ))
}

// Report only content table totals from the held, schema-qualified database.
// Do not inspect connection records, credentials or membership authority.
fn detached_spaces_content_review(
    manifest: &Manifest,
    verified_table_counts: &BTreeSet<String>,
) -> Option<String> {
    let receipt = manifest.dbs.iter().find(|db| {
        db.store_id == musebench_core::storage::StoreId::SpacesHub
    });
    let has_connection_metadata = manifest.assets.iter().any(|asset| {
        matches!(asset.path.as_str(), "spaces/connections.bin" | "spaces/hub.json")
    });
    let description = if let Some(receipt) = receipt {
        let counts = ["spaces", "pages", "revisions", "comments"]
            .map(|name| receipt.table_counts.iter().find(|row| row.name == name));
        match counts {
            [Some(rooms), Some(pages), Some(revisions), Some(comments)]
                if verified_table_counts.contains("spaces-hub") => format!(
                    "Verified Spaces snapshot totals: {} rooms, {} pages, {} revisions and {} comments.",
                    rooms.row_count, pages.row_count, revisions.row_count, comments.row_count
                ),
            _ => "Spaces snapshot file hash verified. Local content inventory is unavailable.".into(),
        }
    } else if has_connection_metadata {
        "Spaces connection or host settings are present, with no local content database in this snapshot.".into()
    } else {
        return None;
    };
    Some(format!(
        "{description} Keep the original source for Spaces content and history. This snapshot cannot prove room ownership. Original protected connections cannot be opened here. Import only a separate owner-exported native content archive to create new local rooms. Spaces rooms, membership, invitations and connections are excluded from the selectable transfer."
    ))
}

pub fn review_migration_snapshot(selected: &Path) -> Result<MigrationReview> {
    review_selected(selected, false, false)
}
fn review_selected(selected: &Path, for_rehearsal: bool, for_reconciliation: bool) -> Result<MigrationReview> {
    review_selected_mode(selected, for_rehearsal, for_reconciliation, false)
}
fn review_selected_mode(selected: &Path, for_rehearsal: bool, for_reconciliation: bool, capture_decisions: bool) -> Result<MigrationReview> {
    let _source_id = selected
        .file_name()
        .and_then(|v| v.to_str())
        .filter(|v| id(v))
        .ok_or(StorageError("INVALID"))?;
    let stages = selected
        .parent()
        .filter(|p| p.file_name().is_some_and(|v| v == "stages"))
        .ok_or(StorageError("INVALID"))?;
    let root = stages.parent().ok_or(StorageError("INVALID"))?;
    let fixture = FixtureCapability::open(root)?;
    let owner = Arc::new(if for_rehearsal {
        ProfileLease::acquire_existing_write(fixture)?
    } else {
        ProfileLease::acquire_existing_read(fixture)?
    });
    review_with_owner(selected, for_reconciliation, capture_decisions, owner)
}
pub(super) fn review_with_owner(selected: &Path, for_reconciliation: bool, capture_decisions: bool, owner: Arc<ProfileLease>) -> Result<MigrationReview> {
    owner.verify()?;
    let source_id = selected.file_name().and_then(|v|v.to_str()).filter(|v|id(v)).ok_or(StorageError("INVALID"))?;
    let source = owner.reopen_stage(source_id)?;
    if spelling(source.directory()) != spelling(selected) {
        return Err(StorageError("PATH_UNSAFE"));
    }
    let root = owner.fixture.root.clone();
    let mut reader = Reader {
        decision_evidence: capture_decisions.then(DecisionEvidence::default),
        owner,
        root,
        deadline: Instant::now() + Duration::from_secs(10),
        bytes: 0,
        files: vec![],
        directories: BTreeMap::new(),
        stages: vec![],
        sealed_history: None,
        sealed_code_drafts: None,
        sealed_membership: BTreeMap::new(),
            draft_reconciliation: Default::default(),
    };
    reader.draft_reconciliation.collect = for_reconciliation;
    let manifest_bytes = reader.bytes(&source.directory().join("snapshot-manifest.json"), 1024 * 1024)?;
    let mut manifest: Manifest = serde_json::from_slice(&manifest_bytes).map_err(|_| StorageError("CORRUPT"))?;
    if matches!(manifest.scope.as_str(), "portable-work-library-v2" | "portable-work-library-v3" | "portable-work-library-v4") {
        let strict = musebench_core::work::source_transfer::parse_unique_json(&manifest_bytes).ok_or(StorageError("CORRUPT"))?;
        manifest = serde_json::from_value(strict).map_err(|_| StorageError("CORRUPT"))?;
    }
    let source_hash = digest(&manifest_bytes);
    let has_launch_settings = manifest.assets.iter().any(|asset| asset.path == super::sites_launch_settings::PATH);
    let extended_registry = super::sites_launch_settings::extended_registry(REGISTRY);
    let extended_fingerprint = digest(extended_registry.as_bytes());
    let registry_valid = if has_launch_settings {
        matches!(manifest.scope.as_str(), "portable-stores-fixture-v1" | "whole-profile-fixture")
            && manifest.registry_fingerprint == extended_fingerprint
    } else {
        manifest.registry_fingerprint == digest(REGISTRY.as_bytes())
            || manifest.registry_fingerprint == extended_fingerprint
    };
    if manifest.schema_version != 1
        || !matches!(manifest.scope.as_str(), "whole-profile-fixture" | "whole-profile-protection-preparation-fixture" | "portable-stores-fixture-v1" | "portable-work-fixture-v1" | "portable-work-library-v1" | "portable-work-library-v2" | "portable-work-library-v3" | "portable-work-library-v4" | "portable-code-fixture-v1" | local_migration_finance::SCOPE | local_migration_preferences::SCOPE | local_migration_preferences::LEGACY_SCOPE | local_migration_preferences::REASONING_SCOPE | local_migration_pins::SCOPE)
        || !registry_valid
        || !generation(&manifest.source_generation)
        || spelling(Path::new(&manifest.stage_directory)) != spelling(source.directory())
        || manifest.assets.len() > 10000
        || manifest.dbs.len() > 4
        || manifest.issues.len() > 10000
        || !portable_scope_supported(&manifest)
    {
        return Err(StorageError("UNSUPPORTED"));
    }
    let mut registry: Vec<RegistryRow> =
        serde_json::from_str(if has_launch_settings { &extended_registry } else { REGISTRY }).map_err(|_| StorageError("INVALID"))?;
    // This explicit export owns only the pin file. In all other scopes it
    // remains in the original opaque preferences group.
    if matches!(manifest.scope.as_str(), "portable-work-library-v2" | "portable-work-library-v3" | "portable-work-library-v4") {
        registry.push(RegistryRow {store_id:"work-inputs".into(),kind:"files".into(),relative_paths:vec!["work-inputs".into()],disposition:"snapshot".into()});
    }
    if local_migration_pins::recognized(&manifest.scope) { registry.insert(0, local_migration_pins::registry()); }
    if local_migration_preferences::recognized(&manifest.scope) { registry.push(local_migration_preferences::registry()); }
    if manifest.scope == local_migration_finance::SCOPE {
        registry.push(RegistryRow {store_id:"finance-local-export".into(),kind:"encrypted".into(),relative_paths:vec!["finance-local.mbfe".into()],disposition:"explicit-export".into()});
    }
    let mut stores: BTreeMap<String, (usize, u64, String)> = BTreeMap::new();
    let mut expected = BTreeSet::from(["snapshot-manifest.json".to_string()]);
    let mut originals = BTreeSet::new();
    let mut database_observations = Vec::new();
    let mut verified_table_counts = BTreeSet::new();
    for asset in &manifest.assets {
        if !relative(&asset.path)
            || (asset.path.starts_with("sites/launch-settings.json/"))
            || !relative(&asset.destination)
            || !hash(&asset.sha256)
            || !originals.insert(asset.path.clone())
        {
            return Err(StorageError("PATH_UNSAFE"));
        }
        let class = registry
            .iter()
            .find(|row| {
                row.relative_paths
                    .iter()
                    .any(|p| asset.path == *p || asset.path.starts_with(&(p.clone() + "/")))
            })
            .ok_or(StorageError("UNSUPPORTED"))?;
        // Native ProfileSnapshotHost places registered files (including ciphertext) in data.
        let destination = format!("data/{}", asset.path);
        if asset.store_id != class.store_id
            || asset.kind != class.kind
            || asset.disposition != class.disposition
            || asset.destination != destination
            || !expected.insert(asset.destination.clone())
        {
            return Err(StorageError("CORRUPT"));
        }
        let path = source.directory().join(&asset.destination);
        if class.kind == "sqlite" {
            let (store, _) = PROFILE_DATABASES
                .iter()
                .find(|(_, name)| *name == asset.path)
                .ok_or(StorageError("CORRUPT"))?;
            let mut receipts = manifest.dbs.iter().filter(|db| db.store_id == *store);
            let receipt = receipts.next().ok_or(StorageError("CORRUPT"))?;
            if receipts.next().is_some() {
                return Err(StorageError("CORRUPT"));
            }
            let (observation, counts_verified) =
                review_database(&mut reader, &path, asset, receipt)?;
            if counts_verified {
                verified_table_counts.insert(asset.store_id.clone());
            }
            database_observations.push(observation);
        } else {
            reader.payload(&path, asset)?;
        }
        let row = stores
            .entry(class.store_id.clone())
            .or_insert((0, 0, class.disposition.clone()));
        row.0 += 1;
        row.1 += asset.bytes;
    }
    if database_observations.len() != manifest.dbs.len() {
        return Err(StorageError("CORRUPT"));
    }
    reader.membership(source.directory(), &expected)?;
    let work_references = work_references::inspect(&mut reader, source.directory(), &manifest);
    let work_references_checked = matches!(&work_references, work_references::Outcome::Checked { .. });
    if reader.owner.receipt().mode == super::LeaseMode::Write {
        match &work_references {
            work_references::Outcome::Inconsistent => return Err(StorageError("CORRUPT")),
            work_references::Outcome::Unavailable => return Err(StorageError("UNSUPPORTED")),
            _ => {}
        }
    }
    let stage_directory = reader.root.join("stages");
    let mut observations = Vec::new();
    let siblings = reader.names(&stage_directory, 128)?;
    for sibling in &siblings {
        if sibling == source_id || !id(sibling) {
            continue;
        }
        let directory = stage_directory.join(sibling);
        reject_links(&directory)?;
        match fs::symlink_metadata(directory.join("profile-pointer.json")) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => {
                reader.draft_reconciliation.blocked = true;
                observations.push("Pointer review blocked: IO.".into());
                continue;
            }
            Ok(_) => {}
        }
        if observations.len() >= 16 {
            reader.draft_reconciliation.blocked = true;
            observations.push("Pointer review blocked: observation limit reached.".into());
            break;
        }
        match reader.pointer(
            sibling,
            source_id,
            &manifest,
            &source_hash,
            &verified_table_counts,
        ) {
            Ok(Some(text)) => { reader.draft_reconciliation.matching_pointers += 1; observations.push(text); },
            Ok(None) => {}
            Err(error) => { reader.draft_reconciliation.blocked = true; observations.push(format!("Pointer review blocked: {}.", error.0)); },
        }
    }
    if reader.names(&stage_directory, 128)? != siblings {
        return Err(StorageError("CONFLICT"));
    }
    source.verify(&reader.owner)?;
    reader.owner.verify()?;
    reader.bound()?;
    let mut text=format!("Disposable migration snapshot review\n\nSelected snapshot: {source_id}\nManifest SHA-256: {source_hash}\n\nSnapshot store classes (byte integrity only):\n");
    if stores.is_empty() {
        text.push_str("No payload stores recorded.\n");
    }
    for (store, (count, bytes, disposition)) in stores {
        let limitation = match disposition.as_str() {
            "reauth-required" => "; ciphertext only, sign-in/protection review required",
            "preserve-opaque" => "; opaque settings, compatibility unverified",
            "regenerate" => "; regeneration required",
            _ if registry
                .iter()
                .any(|row| row.store_id == store && row.kind == "sqlite") =>
            {
                "; database review below"
            }
            _ => "; schema and references not revalidated",
        };
        text.push_str(&format!(
            "{}: {count} files, {bytes} bytes, hash verified{limitation}.\n",
            label(&store)
        ));
    }
    text.push_str(&format!("\n{}\n", work_references.description()));
    for observation in database_observations {
        text.push_str(&observation);
        text.push('\n');
    }
    let spaces_content_review = detached_spaces_content_review(&manifest, &verified_table_counts);
    if let Some(description) = &spaces_content_review {
        text.push_str(&format!("\n{description}\n"));
    }
    if !manifest.issues.is_empty() {
        text.push_str(&format!(
            "\nSnapshot recorded {} unresolved issues; source issue text is not displayed.\n",
            manifest.issues.len()
        ));
    }
    text.push_str("\nRecorded rollback/restore status:\n");
    if observations.is_empty() {
        text.push_str("No matching profile pointer was found.\n");
    } else {
        if observations.len() > 1 {
            text.push_str("Multiple observations; no active profile is inferred.\n");
        }
        for observation in observations {
            text.push_str(&observation);
            text.push('\n');
        }
    }
    text.push_str("\nRestore eligibility has not been established. This observes existing pointer history and snapshot hashes; it does not verify current candidate writes, merge them, reauthenticate accounts, or authorize promotion. Restore/rollback was not performed. Original data and records were not changed.");
    Ok(MigrationReview {
        text,
        _reader: reader,
        _source: source,
        manifest,
        source_hash,
        work_references_checked,
        validated_work_inputs: None,
        spaces_content_review,
    })
}

/// An inert byte-preserving copy. It carries no profile, activation or pointer
/// authority; its original lease and both stage handles live through the UI.
pub struct MigrationRehearsal {
    text: String,
    _review: MigrationReview,
    _destination: OwnedStagePath,
    _outputs: Vec<File>,
}
impl MigrationRehearsal {
    pub fn text(&self) -> &str {
        &self.text
    }
    pub fn directory(&self) -> &Path {
        self._destination.directory()
    }
}

fn supported_rehearsal(manifest: &Manifest) -> bool {
    if manifest.scope != "whole-profile-fixture"
        || !manifest.issues.is_empty()
        || manifest.assets.len() > 256
        || manifest
            .assets
            .iter()
            .try_fold(0u64, |sum, asset| sum.checked_add(asset.bytes))
            .is_none_or(|bytes| bytes > 16 * 1024 * 1024)
        || manifest.assets.iter().any(|asset| {
            asset.disposition != "snapshot" || !matches!(asset.kind.as_str(), "files" | "sqlite")
        })
    {
        return false;
    }
    let Some(refs) = manifest.references.as_object() else {
        return false;
    };
    refs.iter().all(|(key, value)| match key.as_str() {
        "workRevisions"
        | "workAssets"
        | "sourceObjects"
        | "codeImages"
        | "siteBundles"
        | "workProviderJobs"
        | "workProviderOutputs" => value.as_u64().is_some(),
        "externalRoots" => value.as_array().is_some_and(Vec::is_empty),
        _ => false,
    })
}

#[cfg(windows)]
fn publish_no_replace(from: &Path, to: &Path) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows::{core::PCWSTR, Win32::Storage::FileSystem::MoveFileW};
    let old: Vec<u16> = from.as_os_str().encode_wide().chain([0]).collect();
    let new: Vec<u16> = to.as_os_str().encode_wide().chain([0]).collect();
    unsafe { MoveFileW(PCWSTR(old.as_ptr()), PCWSTR(new.as_ptr())) }.map_err(|_| StorageError("IO"))
}
#[cfg(not(windows))]
fn publish_no_replace(from: &Path, to: &Path) -> Result<()> {
    io(fs::hard_link(from, to))?;
    io(fs::remove_file(from))
}

/// Rehearse only an explicit, fully reviewed disposable snapshot. No profile
/// pointer, installed path, source file, or current workspace is modified.
pub fn rehearse_migration_snapshot(selected: &Path) -> Result<MigrationRehearsal> {
    let mut review = review_selected(selected, true, false)?;
    if !supported_rehearsal(&review.manifest) {
        return Err(StorageError("UNSUPPORTED"));
    }
    // Review does not establish schema eligibility for oversized or WAL-mode
    // databases. Such snapshots remain unavailable for this operation.
    for asset in &review.manifest.assets {
        if asset.kind == "sqlite" {
            if asset.bytes > 32 * 1024 * 1024 {
                return Err(StorageError("UNSUPPORTED"));
            }
            let mut input = review
                ._reader
                .file(&review._source.directory().join(&asset.destination))?;
            let mut header = [0u8; 20];
            io(input.read_exact(&mut header))?;
            if &header[..16] != b"SQLite format 3\0" || header[18..20] == [2, 2] {
                return Err(StorageError("UNSUPPORTED"));
            }
        }
    }
    review._reader.deadline = Instant::now() + Duration::from_secs(30);
    let destination = review._reader.owner.new_stage()?;
    let mut outputs = Vec::new();
    let mut total = 0u64;
    for asset in &review.manifest.assets {
        review._source.verify(&review._reader.owner)?;
        destination.verify(&review._reader.owner)?;
        review._reader.bound()?;
        let source = review._source.directory().join(&asset.destination);
        let mut input = review._reader.file(&source)?;
        if io(input.metadata())?.len() != asset.bytes {
            return Err(StorageError("CORRUPT"));
        }
        let target = destination.directory().join(&asset.destination);
        let mut directory = destination.directory().to_path_buf();
        for component in Path::new(&asset.destination)
            .parent()
            .ok_or(StorageError("PATH_UNSAFE"))?
            .components()
        {
            let std::path::Component::Normal(name) = component else {
                return Err(StorageError("PATH_UNSAFE"));
            };
            review._reader.pin(&directory)?;
            directory.push(name);
            match fs::create_dir(&directory) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(_) => return Err(StorageError("IO")),
            }
            reject_links(&directory)?;
            review._reader.pin(&directory)?;
        }
        let mut options = OpenOptions::new();
        options.read(true).write(true).create_new(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            options.share_mode(1).custom_flags(0x00200000);
        }
        let mut output = io(options.open(&target))?;
        let mut digest = Sha256::new();
        let mut count = 0u64;
        let mut buffer = [0u8; 65536];
        loop {
            review._reader.bound()?;
            let n = io(input.read(&mut buffer))?;
            if n == 0 {
                break;
            }
            count = count
                .checked_add(n as u64)
                .filter(|n| *n <= asset.bytes)
                .ok_or(StorageError("CORRUPT"))?;
            digest.update(&buffer[..n]);
            io(output.write_all(&buffer[..n]))?;
        }
        if count != asset.bytes
            || format!("{:x}", digest.finalize()) != asset.sha256
            || io(input.metadata())?.len() != asset.bytes
        {
            return Err(StorageError("CORRUPT"));
        }
        io(output.flush())?;
        io(output.sync_all())?;
        io(output.seek(SeekFrom::Start(0)))?;
        let mut copied = Sha256::new();
        let mut read = 0u64;
        loop {
            let n = io(output.read(&mut buffer))?;
            if n == 0 {
                break;
            }
            read += n as u64;
            copied.update(&buffer[..n]);
        }
        if read != asset.bytes || format!("{:x}", copied.finalize()) != asset.sha256 {
            return Err(StorageError("CORRUPT"));
        }
        total = total
            .checked_add(count)
            .filter(|n| *n <= MAX_BYTES)
            .ok_or(StorageError("UNSUPPORTED"))?;
        outputs.push(output);
    }
    review._source.verify(&review._reader.owner)?;
    destination.verify(&review._reader.owner)?;
    review._reader.owner.verify()?;
    let expected: BTreeSet<String> = review
        .manifest
        .assets
        .iter()
        .map(|asset| asset.destination.clone())
        .collect();
    review
        ._reader
        .membership(destination.directory(), &expected)?;
    let source_id = review
        ._source
        .directory()
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or(StorageError("INVALID"))?;
    let record=serde_json::to_vec(&serde_json::json!({"schemaVersion":1,"purpose":"MuseBench disposable restore rehearsal","sourceStageId":source_id,"sourceManifestSha256":review.source_hash,"sourceGeneration":review.manifest.source_generation,"fileCount":review.manifest.assets.len(),"bytes":total,"status":"complete","compatibility":"unverified"})).map_err(|_|StorageError("INVALID"))?;
    let temporary = destination.directory().join(".restore-rehearsal.partial");
    let published = destination.directory().join("restore-rehearsal.json");
    let mut marker = io(OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary))?;
    io(marker.write_all(&record))?;
    io(marker.sync_all())?;
    drop(marker);
    destination.verify(&review._reader.owner)?;
    publish_no_replace(&temporary, &published)?;
    let marker = review._reader.bytes(&published, 65536)?;
    if marker != record {
        return Err(StorageError("CORRUPT"));
    }
    review._source.verify(&review._reader.owner)?;
    destination.verify(&review._reader.owner)?;
    let text=format!("Disposable restore rehearsal completed.\n\nNew staging workspace: {}\nCopied {} files, {} bytes.\nSource snapshot SHA-256: {}\n\nAll copied bytes were verified. Work reference observations are included in the source review; complete schema, asset, cross-store compatibility and account protection remain unverified. This workspace was not launched, promoted or made active.",destination.directory().display(),review.manifest.assets.len(),total,review.source_hash);
    Ok(MigrationRehearsal {
        text,
        _review: review,
        _destination: destination,
        _outputs: outputs,
    })
}


#[cfg(test)]
mod spelling_tests {
    use super::spelling;
    use std::path::Path;

    #[test]
    fn spelling_distinguishes_invalid_os_units() {
        #[cfg(windows)]
        {
            use std::ffi::OsString;
            use std::os::windows::ffi::OsStringExt;
            let a = OsString::from_wide(&[0xd800]);
            let b = OsString::from_wide(&[0xd801]);
            assert_ne!(spelling(Path::new(&a)), spelling(Path::new(&b)));
            assert_eq!(spelling(Path::new(r"C:\folder")), spelling(Path::new(r"\\?\C:\folder")));
            assert_eq!(spelling(Path::new(r"\\server\share")), spelling(Path::new(r"\\?\UNC\server\share")));
        }
        #[cfg(unix)]
        {
            use std::ffi::OsStr;
            use std::os::unix::ffi::OsStrExt;
            assert_ne!(spelling(Path::new(OsStr::from_bytes(&[0xff]))),
                       spelling(Path::new(OsStr::from_bytes(&[0xfe]))));
        }
        assert_ne!(spelling(Path::new("a")), spelling(Path::new("b")));
    }
}
