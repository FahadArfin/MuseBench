use musebench_platform::storage::{
    review_migration_snapshot, rehearse_migration_snapshot, FixtureCapability, JournalStage, LeaseMode, ProfileLease,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{fs, path::PathBuf, sync::Arc};
fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
struct Fixture {
    root: PathBuf,
    stage: PathBuf,
    manifest: Value,
    manifest_hash: String,
    generation: String,
}
impl Fixture {
    fn new() -> Self {
        let mut random = [0u8; 8];
        getrandom::fill(&mut random).unwrap();
        let root = std::env::temp_dir().join(format!("musebench-review-{:x?}", random));
        fs::create_dir(&root).unwrap();
        fs::write(
            root.join("migration-fixture.json"),
            br#"{"schemaVersion":1,"purpose":"MuseBench disposable storage migration fixture"}"#,
        )
        .unwrap();
        let owner = Arc::new(
            ProfileLease::acquire(FixtureCapability::open(&root).unwrap(), LeaseMode::Snapshot)
                .unwrap(),
        );
        let owned = owner.new_stage().unwrap();
        let stage = owned.directory().to_path_buf();
        fs::create_dir_all(stage.join("data/work")).unwrap();
        let payload = br#"{"version":1,"items":[]}"#;
        fs::write(stage.join("data/work/manifest.json"), payload).unwrap();
        let registry = include_bytes!("../src/storage/review_registry.json");
        let generation = owner.receipt().generation;
        let manifest = json!({"schemaVersion":1,"transactionId":"fixture-review","scope":"whole-profile-fixture","registryFingerprint":hash(registry),"sourceGeneration":generation,"stageDirectory":stage.to_string_lossy().trim_start_matches(r"\\?\"),"dbs":[],"assets":[{"path":"work/manifest.json","destination":"data/work/manifest.json","sha256":hash(payload),"bytes":payload.len(),"storeId":"work-documents","kind":"files","disposition":"snapshot"}],"issues":[],"references":{}});
        let bytes = serde_json::to_vec(&manifest).unwrap();
        let manifest_hash = hash(&bytes);
        fs::write(stage.join("snapshot-manifest.json"), bytes).unwrap();
        drop(owned);
        drop(owner);
        Self {
            root,
            stage,
            manifest,
            manifest_hash,
            generation,
        }
    }
    fn pointer(&self) -> PathBuf {
        let owner = Arc::new(
            ProfileLease::acquire(
                FixtureCapability::open(&self.root).unwrap(),
                LeaseMode::Snapshot,
            )
            .unwrap(),
        );
        let mut stage = JournalStage::new(owner.clone()).unwrap();
        stage.directory("pointer-history").unwrap();
        let dir = stage.path().to_path_buf();
        // Existing JS coordinator's exact property order, not a new pointer format.
        let bytes=format!("{{\"schemaVersion\":1,\"generation\":{},\"profileDirectory\":{},\"previousHash\":null,\"transactionId\":null,\"sourceGeneration\":{},\"sourceManifestSha256\":{}}}",serde_json::to_string(&self.generation).unwrap(),serde_json::to_string(&self.root.to_str().unwrap()).unwrap(),serde_json::to_string(&self.generation).unwrap(),serde_json::to_string(&self.manifest_hash).unwrap());
        fs::write(dir.join("profile-pointer.json"), &bytes).unwrap();
        fs::write(
            dir.join("pointer-history")
                .join(format!("{}.json", self.generation)),
            bytes,
        )
        .unwrap();
        dir
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let expected = std::env::temp_dir();
        if self.root.is_absolute()
            && self.root.parent() == Some(expected.as_path())
            && self
                .root
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("musebench-review-"))
        {
            let _ = fs::remove_dir_all(&self.root);
        }
    }
}
#[test]
fn selected_snapshot_verifies_bytes_and_never_claims_restore_eligibility() {
    let f = Fixture::new();
    let before = fs::read(f.stage.join("snapshot-manifest.json")).unwrap();
    let selected = PathBuf::from(f.stage.to_string_lossy().trim_start_matches(r"\\?\"));
    let review = review_migration_snapshot(&selected).unwrap();
    let text = review.text();
    assert!(text.contains("Work documents"));
    assert!(text.contains("hash verified"));
    assert!(text.contains("Restore eligibility has not been established"));
    assert!(text.contains("No matching profile pointer"));
    assert_eq!(
        before,
        fs::read(f.stage.join("snapshot-manifest.json")).unwrap()
    );
    #[cfg(windows)]
    assert!(fs::write(f.stage.join("data/work/manifest.json"), b"changed").is_err());
}
#[test]
fn original_pointer_observation_and_orphan_partial_are_truthful() {
    let f = Fixture::new();
    let pointer = f.pointer();
    fs::write(
        pointer.join(".journal-00000000-0000-0000-0000-000000000000.partial"),
        b"incomplete",
    )
    .unwrap();
    let before = fs::read(pointer.join("profile-pointer.json")).unwrap();
    let review = review_migration_snapshot(&f.stage).unwrap();
    let text = review.text();
    assert!(text.contains("Original profile recorded"));
    assert!(text.contains("1 incomplete"));
    assert!(text.contains("not performed"));
    assert_eq!(
        before,
        fs::read(pointer.join("profile-pointer.json")).unwrap()
    );
}
#[test]
fn missing_lock_or_unmarked_selection_is_not_created_or_accepted() {
    let f = Fixture::new();
    fs::remove_file(f.root.join(".storage-owner.lock")).unwrap();
    assert!(review_migration_snapshot(&f.stage).is_err());
    assert!(!f.root.join(".storage-owner.lock").exists());
    fs::remove_file(f.root.join("migration-fixture.json")).unwrap();
    assert!(review_migration_snapshot(&f.stage).is_err());
    assert!(review_migration_snapshot(&f.root).is_err());
}
#[test]
fn tampered_payload_registry_and_unsafe_destination_are_rejected() {
    let mut f = Fixture::new();
    fs::write(f.stage.join("data/work/manifest.json"), b"tampered").unwrap();
    assert!(review_migration_snapshot(&f.stage).is_err());
    f.manifest["assets"][0]["destination"] = json!("../../outside");
    fs::write(
        f.stage.join("snapshot-manifest.json"),
        serde_json::to_vec(&f.manifest).unwrap(),
    )
    .unwrap();
    assert!(review_migration_snapshot(&f.stage).is_err());
    f.manifest["registryFingerprint"] = json!("0".repeat(64));
    fs::write(
        f.stage.join("snapshot-manifest.json"),
        serde_json::to_vec(&f.manifest).unwrap(),
    )
    .unwrap();
    assert!(review_migration_snapshot(&f.stage).is_err());
}
#[test]
fn malformed_pointer_is_blocked_without_hiding_verified_store_content() {
    let f = Fixture::new();
    let pointer = f.pointer();
    fs::write(pointer.join("profile-pointer.json"), b"{bad}").unwrap();
    let review = review_migration_snapshot(&f.stage).unwrap();
    assert!(review.text().contains("Pointer review blocked"));
    assert!(review.text().contains("Work documents"));
}
#[test]
fn active_owner_blocks_review_without_stealing_its_lease() {
    let f = Fixture::new();
    let owner = ProfileLease::acquire(
        FixtureCapability::open(&f.root).unwrap(),
        LeaseMode::Snapshot,
    )
    .unwrap();
    assert!(review_migration_snapshot(&f.stage).is_err());
    owner.verify().unwrap();
}
#[test]
fn unlisted_payload_and_hardlink_are_not_hash_success() {
    let f = Fixture::new();
    fs::write(f.stage.join("data/extra.json"), b"{}").unwrap();
    assert!(review_migration_snapshot(&f.stage).is_err());
    fs::remove_file(f.stage.join("data/extra.json")).unwrap();
    fs::hard_link(
        f.stage.join("data/work/manifest.json"),
        f.root.join("alias"),
    )
    .unwrap();
    assert!(review_migration_snapshot(&f.stage).is_err());
}
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct PointerRecord {
    schema_version: u32,
    generation: String,
    profile_directory: String,
    previous_hash: Option<String>,
    transaction_id: Option<String>,
    source_generation: String,
    source_manifest_sha256: String,
}
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct JournalRecord {
    schema_version: u32,
    transaction_id: String,
    source_generation: String,
    source_manifest_sha256: String,
    source_stage_id: String,
    predecessor_hash: Option<String>,
    sequence: usize,
    state: String,
}
impl Fixture {
    fn switch_and_return_records(&self, pointer: &std::path::Path) -> (PathBuf, Vec<u8>, Vec<u8>) {
        let owner = Arc::new(
            ProfileLease::acquire(
                FixtureCapability::open(&self.root).unwrap(),
                LeaseMode::Snapshot,
            )
            .unwrap(),
        );
        let mut candidate = JournalStage::new(owner.clone()).unwrap();
        candidate.directory("journal").unwrap();
        candidate.directory("data/work").unwrap();
        let dir = candidate.path().to_path_buf();
        fs::write(
            dir.join("data/work/manifest.json"),
            b"candidate edits retained separately",
        )
        .unwrap();
        let mut manifest = self.manifest.clone();
        manifest["stageDirectory"] = json!(dir.to_string_lossy().trim_start_matches(r"\\?\"));
        fs::write(
            dir.join("snapshot-manifest.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        let transaction = "00000000-0000-0000-0000-000000000001".to_string();
        let mut previous = None;
        for (sequence, state) in [
            "inventoried",
            "leased",
            "quiesced",
            "snapshotted",
            "validated",
            "migrated",
            "ready",
        ]
        .into_iter()
        .enumerate()
        {
            let record = JournalRecord {
                schema_version: 1,
                transaction_id: transaction.clone(),
                source_generation: self.generation.clone(),
                source_manifest_sha256: self.manifest_hash.clone(),
                source_stage_id: self.stage.file_name().unwrap().to_str().unwrap().into(),
                predecessor_hash: previous,
                sequence,
                state: state.into(),
            };
            let bytes = serde_json::to_vec(&record).unwrap();
            previous = Some(hash(&bytes));
            fs::write(
                dir.join("journal")
                    .join(format!("{sequence:04}-{state}.json")),
                bytes,
            )
            .unwrap();
        }
        let original = fs::read(pointer.join("profile-pointer.json")).unwrap();
        let switched = PointerRecord {
            schema_version: 1,
            generation: "00000000-0000-0000-0000-000000000002".into(),
            profile_directory: dir
                .join("data")
                .to_string_lossy()
                .trim_start_matches(r"\\?\")
                .into(),
            previous_hash: Some(hash(&original)),
            transaction_id: Some(transaction.clone()),
            source_generation: self.generation.clone(),
            source_manifest_sha256: self.manifest_hash.clone(),
        };
        let switch = serde_json::to_vec(&switched).unwrap();
        fs::write(
            pointer
                .join("pointer-history")
                .join(format!("{}.json", switched.generation)),
            &switch,
        )
        .unwrap();
        let returned = PointerRecord {
            schema_version: 1,
            generation: "00000000-0000-0000-0000-000000000003".into(),
            profile_directory: self.root.to_str().unwrap().into(),
            previous_hash: Some(hash(&switch)),
            transaction_id: Some(transaction),
            source_generation: self.generation.clone(),
            source_manifest_sha256: self.manifest_hash.clone(),
        };
        let returned_bytes = serde_json::to_vec(&returned).unwrap();
        fs::write(
            pointer
                .join("pointer-history")
                .join(format!("{}.json", returned.generation)),
            &returned_bytes,
        )
        .unwrap();
        (dir, switch, returned_bytes)
    }
}
#[test]
fn candidate_and_return_records_do_not_merge_or_validate_new_writes() {
    let f = Fixture::new();
    let pointer = f.pointer();
    let (candidate, switched, returned) = f.switch_and_return_records(&pointer);
    fs::create_dir_all(f.root.join("work")).unwrap();
    fs::copy(f.stage.join("data/work/manifest.json"), f.root.join("work/manifest.json")).unwrap();
    let before = fs::read(candidate.join("data/work/manifest.json")).unwrap();
    fs::write(pointer.join("profile-pointer.json"), switched).unwrap();
    let review = review_migration_snapshot(&f.stage).unwrap();
    assert!(review.text().contains("Candidate profile recorded"));
    assert!(review.text().contains("0 matched, 1 differed, 0 unavailable"));
    assert!(review.text().contains("1 orphan"));
    assert!(review.text().contains("1 changed only in the candidate"));
    drop(review);
    fs::write(f.root.join("work/manifest.json"), br#"{"local":"independent change"}"#).unwrap();
    fs::write(pointer.join("profile-pointer.json"), returned).unwrap();
    let review = review_migration_snapshot(&f.stage).unwrap();
    assert!(review
        .text()
        .contains("Return to original recorded (merge not verified)"));
    assert!(review.text().contains("0 orphan"));
    assert!(review.text().contains("0 matched, 1 differed, 0 unavailable"));
    assert!(review.text().contains("1 changed differently on both sides"));
    assert_eq!(
        before,
        fs::read(candidate.join("data/work/manifest.json")).unwrap()
    );
}
#[test]
fn history_only_switch_and_return_are_orphans_not_a_restored_pointer() {
    let f = Fixture::new();
    let pointer = f.pointer();
    let (_candidate, _, _) = f.switch_and_return_records(&pointer);
    let review = review_migration_snapshot(&f.stage).unwrap();
    assert!(review.text().contains("Original profile recorded"));
    assert!(review.text().contains("2 orphan"));
    assert!(!review.text().contains("Candidate Work library"));
    assert!(!review.text().contains("Return to original recorded"));
}
#[test]
fn ciphertext_is_hash_only_and_does_not_grant_signin_or_restore() {
    let mut f = Fixture::new();
    let bytes = b"disposable opaque bytes, not an OS credential";
    fs::create_dir_all(f.stage.join("data/work/finance")).unwrap();
    fs::write(f.stage.join("data/work/finance/finance.bin"), bytes).unwrap();
    f.manifest["scope"] = json!("whole-profile-protection-preparation-fixture");
    f.manifest["assets"].as_array_mut().unwrap().push(json!({"path":"work/finance/finance.bin","destination":"data/work/finance/finance.bin","sha256":hash(bytes),"bytes":bytes.len(),"storeId":"finance","kind":"encrypted","disposition":"reauth-required"}));
    fs::write(
        f.stage.join("snapshot-manifest.json"),
        serde_json::to_vec(&f.manifest).unwrap(),
    )
    .unwrap();
    let review = review_migration_snapshot(&f.stage).unwrap();
    assert!(review.text().contains("ciphertext only"));
    assert!(review.text().contains("sign-in/protection review required"));
    assert!(!review.text().contains("disposable opaque bytes"));
}

#[test]
fn rehearsal_copies_exact_bytes_into_new_sibling_and_retains_owner() {
    let fixture = Fixture::new();
    let source = fixture.stage.join("data/work/manifest.json");
    let original = fs::read(&source).unwrap();
    let manifest_before = fs::read(fixture.stage.join("snapshot-manifest.json")).unwrap();
    let rehearsal = rehearse_migration_snapshot(&fixture.stage).unwrap();
    let target = rehearsal.directory().to_path_buf();
    assert_ne!(target, fixture.stage);
    assert_eq!(target.parent(), fixture.stage.parent());
    assert_eq!(
        fs::read(target.join("data/work/manifest.json")).unwrap(),
        original
    );
    let marker: Value =
        serde_json::from_slice(&fs::read(target.join("restore-rehearsal.json")).unwrap()).unwrap();
    assert_eq!(marker["status"], "complete");
    assert_eq!(marker["compatibility"], "unverified");
    assert_eq!(marker["sourceManifestSha256"], fixture.manifest_hash);
    assert!(
        rehearse_migration_snapshot(&fixture.stage).is_err(),
        "held original owner remains exclusive"
    );
    assert_eq!(fs::read(&source).unwrap(), original);
    assert_eq!(
        fs::read(fixture.stage.join("snapshot-manifest.json")).unwrap(),
        manifest_before
    );
    drop(rehearsal);
    let next = rehearse_migration_snapshot(&fixture.stage).unwrap();
    assert_ne!(next.directory(), target);
}

#[test]
fn rehearsal_refuses_unresolved_and_protected_sources_without_creating_stage() {
    let mut fixture = Fixture::new();
    let stages = fixture.root.join("stages");
    let count = || fs::read_dir(&stages).unwrap().count();
    let before = count();
    fixture.manifest["issues"] = json!(["UNSUPPORTED:fixture"]);
    fs::write(
        fixture.stage.join("snapshot-manifest.json"),
        serde_json::to_vec(&fixture.manifest).unwrap(),
    )
    .unwrap();
    assert!(rehearse_migration_snapshot(&fixture.stage).is_err());
    assert_eq!(count(), before);
    fixture.manifest["issues"] = json!([]);
    fixture.manifest["scope"] = json!("whole-profile-protection-preparation-fixture");
    fs::write(
        fixture.stage.join("snapshot-manifest.json"),
        serde_json::to_vec(&fixture.manifest).unwrap(),
    )
    .unwrap();
    assert!(rehearse_migration_snapshot(&fixture.stage).is_err());
    assert_eq!(count(), before);
    fixture.manifest["scope"] = json!("whole-profile-fixture");
    fixture.manifest["references"] = json!({"unsupportedReference":1});
    fs::write(
        fixture.stage.join("snapshot-manifest.json"),
        serde_json::to_vec(&fixture.manifest).unwrap(),
    )
    .unwrap();
    assert!(rehearse_migration_snapshot(&fixture.stage).is_err());
    assert_eq!(count(), before);
    fixture.manifest["references"] = json!({});
    let protected = b"opaque fixture ciphertext";
    fs::create_dir_all(fixture.stage.join("data/work/finance")).unwrap();
    fs::write(
        fixture.stage.join("data/work/finance/finance.bin"),
        protected,
    )
    .unwrap();
    fixture.manifest["assets"].as_array_mut().unwrap().push(json!({"path":"work/finance/finance.bin","destination":"data/work/finance/finance.bin","sha256":hash(protected),"bytes":protected.len(),"storeId":"finance","kind":"encrypted","disposition":"reauth-required"}));
    fs::write(
        fixture.stage.join("snapshot-manifest.json"),
        serde_json::to_vec(&fixture.manifest).unwrap(),
    )
    .unwrap();
    assert!(rehearse_migration_snapshot(&fixture.stage).is_err());
    assert_eq!(count(), before);
}

#[test]
fn work_revision_cross_file_review_checks_heads_and_preserves_unknown_versions() {
    let mut f = Fixture::new();
    let owner = "fixture-work-item";
    let base = format!("work/documents/{}", hash(owner.as_bytes()));
    let original = b"disposable managed original";
    let original_hash = hash(original);
    let storage = format!("originals/{original_hash}.png");
    let doc = serde_json::to_vec(&json!({"version":2,"id":owner,"revision":3,"assets":[{"id":"asset-one","hash":original_hash}]})).unwrap();
    let doc_hash = hash(&doc);
    let filename = format!("r3-{doc_hash}.json");
    let pointer = serde_json::to_vec(&json!({"version":1,"itemId":owner,"head":3,"history":[{"revision":3,"file":filename,"hash":doc_hash,"bytes":doc.len()}]})).unwrap();
    let work = serde_json::to_vec(&json!({"version":1,"items":[{"item":{"id":owner,"documentVersion":2,"documentRevision":3}}]})).unwrap();
    let mut set = |path: String, bytes: &[u8]| {
        let dest = format!("data/{path}");
        fs::create_dir_all(f.stage.join(&dest).parent().unwrap()).unwrap();
        fs::write(f.stage.join(&dest), bytes).unwrap();
        let store = if path.starts_with("work/studio/assets/") { "work-assets" } else { "work-documents" };
        let row = json!({"path":path,"destination":dest,"sha256":hash(bytes),"bytes":bytes.len(),"storeId":store,"kind":"files","disposition":"snapshot"});
        let assets = f.manifest["assets"].as_array_mut().unwrap();
        if let Some(old) = assets.iter_mut().find(|a| a["path"] == row["path"]) { *old = row; } else { assets.push(row); }
    };
    set("work/manifest.json".into(), &work);
    set(format!("{base}/revisions.json"), &pointer);
    set(format!("{base}/snapshots/{filename}"), &doc);
    let catalog_path = format!("work/studio/assets/{owner}/assets/catalog.json");
    let catalog = serde_json::to_vec(&json!({"version":1,"assets":[],"history":[{"id":"asset-one","hash":original_hash,"storageRef":storage,"mediaType":"image/png","bytes":original.len()}]})).unwrap();
    set(catalog_path.clone(), &catalog);
    set(format!("work/studio/assets/{owner}/assets/{storage}"), original);
    drop(set);
    fs::write(f.stage.join("snapshot-manifest.json"), serde_json::to_vec(&f.manifest).unwrap()).unwrap();
    let review = review_migration_snapshot(&f.stage).unwrap();
    assert!(review.text().contains("1 revision pointers, 1 referenced revisions and 1 manifest item heads"));
    assert!(review.text().contains("1 distinct document assets matched"));
    assert!(review.text().contains("Full Work schemas, legacy mirrors"));
    drop(review);
    let missing_catalog = serde_json::to_vec(&json!({"version":1,"assets":[],"history":[]})).unwrap();
    fs::write(f.stage.join(format!("data/{catalog_path}")), &missing_catalog).unwrap();
    let catalog_asset = f.manifest["assets"].as_array_mut().unwrap().iter_mut().find(|a| a["path"] == catalog_path).unwrap();
    catalog_asset["sha256"] = json!(hash(&missing_catalog));
    catalog_asset["bytes"] = json!(missing_catalog.len());
    fs::write(f.stage.join("snapshot-manifest.json"), serde_json::to_vec(&f.manifest).unwrap()).unwrap();
    let review = review_migration_snapshot(&f.stage).unwrap();
    assert!(review.text().contains("found an inconsistent"));
    drop(review);
    assert!(rehearse_migration_snapshot(&f.stage).is_err());
    fs::write(f.stage.join(format!("data/{catalog_path}")), &catalog).unwrap();
    let catalog_asset = f.manifest["assets"].as_array_mut().unwrap().iter_mut().find(|a| a["path"] == catalog_path).unwrap();
    catalog_asset["sha256"] = json!(hash(&catalog));
    catalog_asset["bytes"] = json!(catalog.len());
    let changed = serde_json::to_vec(&json!({"version":1,"items":[{"item":{"id":owner,"documentVersion":2,"documentRevision":4}}]})).unwrap();
    fs::write(f.stage.join("data/work/manifest.json"), &changed).unwrap();
    let asset = &mut f.manifest["assets"][0];
    asset["sha256"] = json!(hash(&changed));
    asset["bytes"] = json!(changed.len());
    fs::write(f.stage.join("snapshot-manifest.json"), serde_json::to_vec(&f.manifest).unwrap()).unwrap();
    let review = review_migration_snapshot(&f.stage).unwrap();
    assert!(review.text().contains("found an inconsistent"));
    drop(review);
    assert!(rehearse_migration_snapshot(&f.stage).is_err());
    let unknown = serde_json::to_vec(&json!({"version":9,"items":[]})).unwrap();
    fs::write(f.stage.join("data/work/manifest.json"), &unknown).unwrap();
    f.manifest["assets"][0]["sha256"] = json!(hash(&unknown));
    f.manifest["assets"][0]["bytes"] = json!(unknown.len());
    fs::write(f.stage.join("snapshot-manifest.json"), serde_json::to_vec(&f.manifest).unwrap()).unwrap();
    let review = review_migration_snapshot(&f.stage).unwrap();
    assert!(review.text().contains("Work reference subset unavailable"));
}
