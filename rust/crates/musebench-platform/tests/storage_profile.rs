use musebench_platform::storage::{
    FixtureCapability, JournalStage, LeaseMode, ProfileLease, ProfileSnapshotHost,
};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};
fn fixture() -> PathBuf {
    let mut nonce = [0u8; 8];
    getrandom::fill(&mut nonce).unwrap();
    let root = std::env::temp_dir().join(format!("musebench-profile-native-{:x?}", nonce));
    fs::create_dir(&root).unwrap();
    fs::write(
        root.join("migration-fixture.json"),
        r#"{"schemaVersion":1,"purpose":"MuseBench disposable storage migration fixture"}"#,
    )
    .unwrap();
    root
}
fn owner(root: &Path) -> Arc<ProfileLease> {
    Arc::new(
        ProfileLease::acquire(FixtureCapability::open(root).unwrap(), LeaseMode::Snapshot).unwrap(),
    )
}
#[test]
fn snapshot_review_checks_the_original_database_receipt_and_preserves_files() {
    use musebench_platform::storage::review_migration_snapshot;
    use serde_json::json;
    use sha2::{Digest, Sha256};
    let root = fixture();
    let path = root.join("musebench.sqlite");
    let db = rusqlite::Connection::open(&path).unwrap();
    db.execute_batch("CREATE TABLE app(id INTEGER PRIMARY KEY CHECK(id=1),json TEXT NOT NULL);
        CREATE TABLE projects(id TEXT PRIMARY KEY,json TEXT NOT NULL);
        CREATE TABLE tasks(id TEXT PRIMARY KEY,json TEXT NOT NULL);
        CREATE TABLE baselines(task_id TEXT PRIMARY KEY,revision TEXT NOT NULL,json TEXT NOT NULL);
        CREATE TABLE checkpoints(id TEXT PRIMARY KEY,task_id TEXT NOT NULL,revision TEXT NOT NULL,json TEXT NOT NULL);
        INSERT INTO projects VALUES('fixture','{}');").unwrap();
    drop(db);
    let initial = fs::read(&path).unwrap();
    let mut host = ProfileSnapshotHost::new(owner(&root)).unwrap();
    host.create_stage(1024 * 1024).unwrap();
    let capture = host.capture().unwrap();
    let stage = PathBuf::from(&capture.stage_directory);
    let mut file = serde_json::to_value(&capture.files[0]).unwrap();
    file["storeId"] = json!("controller");
    file["kind"] = json!("sqlite");
    file["disposition"] = json!("snapshot");
    let registry = include_bytes!("../src/storage/review_registry.json");
    let mut manifest = json!({"schemaVersion":1, "transactionId":"fixture-review", "scope":"whole-profile-fixture",
        "registryFingerprint":format!("{:x}", Sha256::digest(registry)), "sourceGeneration":capture.source_generation,
        "stageDirectory":capture.stage_directory, "dbs":capture.dbs, "assets":[file], "issues":[], "references":{}});
    host.complete(&manifest.to_string()).unwrap();
    drop(host);
    let copy = stage.join("data/musebench.sqlite");
    let copied = fs::read(&copy).unwrap();
    let review = review_migration_snapshot(&stage).unwrap();
    assert!(review.text().contains("supported schema and all 5 table counts matched"));
    drop(review);
    manifest["dbs"][0]["tableCounts"][0]["rowCount"] = json!("9001");
    fs::write(stage.join("snapshot-manifest.json"), manifest.to_string()).unwrap();
    assert_eq!(review_migration_snapshot(&stage).err().unwrap().0, "CORRUPT");
    assert_eq!(fs::read(&path).unwrap(), initial);
    assert_eq!(fs::read(&copy).unwrap(), copied);
    assert_eq!(fs::read_dir(stage.join("data")).unwrap().count(), 1);
    fs::remove_dir_all(root).unwrap();
}
#[test]
fn journal_stage_reacquires_only_marked_ids_and_pins_ancestry() {
    let root = fixture();
    let lease = owner(&root);
    let mut stage = JournalStage::new(lease.clone()).unwrap();
    let id = stage.stage_id().to_string();
    stage.directory("journal/nested").unwrap();
    #[cfg(windows)]
    {
        assert!(fs::rename(stage.path(), root.join("replacement")).is_err());
        assert!(fs::rename(stage.path().join("journal"), stage.path().join("moved")).is_err());
    }
    assert!(stage.directory("../outside").is_err());
    assert!(stage.directory("data/./outside").is_err());
    assert!(stage.directory("data\\outside").is_err());
    drop(stage);
    drop(lease);
    let lease = owner(&root);
    let stage = JournalStage::reopen(lease.clone(), &id).unwrap();
    stage.verify().unwrap();
    assert!(JournalStage::reopen(lease.clone(), "../outside").is_err());
    let plain = lease.new_stage().unwrap();
    let plain_id = plain.directory().file_name().unwrap().to_str().unwrap();
    assert!(JournalStage::reopen(lease.clone(), plain_id).is_err());
    drop(plain);
    drop(stage);
    drop(lease);
    fs::remove_dir_all(root).unwrap();
}
#[test]
fn native_copy_pins_output_and_os_lease_until_host_drops() {
    let root = fixture();
    fs::write(root.join("unknown.bin"), b"original bytes").unwrap();
    let lease = owner(&root);
    let mut host = ProfileSnapshotHost::new(lease.clone()).unwrap();
    host.create_stage(1024).unwrap();
    let receipt = host.capture().unwrap();
    assert_eq!(receipt.files.len(), 1);
    let output = PathBuf::from(&receipt.stage_directory).join("opaque/unknown.bin");
    assert_eq!(fs::read(&output).unwrap(), b"original bytes");
    assert!(
        ProfileLease::acquire(FixtureCapability::open(&root).unwrap(), LeaseMode::Snapshot)
            .is_err()
    );
    #[cfg(windows)]
    assert!(fs::write(&output, b"changed").is_err());
    host.verify_capture().unwrap();
    drop(lease);
    assert!(
        ProfileLease::acquire(FixtureCapability::open(&root).unwrap(), LeaseMode::Snapshot)
            .is_err()
    );
    drop(host);
    drop(owner(&root));
    fs::remove_dir_all(root).unwrap();
}
#[test]
fn membership_and_bytes_are_reverified_before_completion() {
    for membership in [true, false] {
        let root = fixture();
        fs::write(root.join("asset.bin"), b"first").unwrap();
        let mut host = ProfileSnapshotHost::new(owner(&root)).unwrap();
        host.create_stage(1024).unwrap();
        let r = host.capture().unwrap();
        if membership {
            fs::write(root.join("late.bin"), b"late").unwrap();
        } else {
            fs::write(root.join("asset.bin"), b"other").unwrap();
        }
        assert_eq!(host.complete("{}").unwrap_err().0, "CONFLICT");
        assert!(!PathBuf::from(r.stage_directory)
            .join("snapshot-manifest.json")
            .exists());
        drop(host);
        fs::remove_dir_all(root).unwrap();
    }
}
#[test]
fn exhausted_stage_capacity_preserves_original_and_never_completes() {
    let root = fixture();
    fs::write(root.join("asset.bin"), vec![7; 128 * 1024]).unwrap();
    let mut host = ProfileSnapshotHost::new(owner(&root)).unwrap();
    let stage = host.create_stage(1).unwrap();
    assert_eq!(host.capture().unwrap_err().0, "IO");
    assert!(host.complete("{}").is_err());
    assert!(!PathBuf::from(stage).join("snapshot-manifest.json").exists());
    assert_eq!(
        fs::read(root.join("asset.bin")).unwrap(),
        vec![7; 128 * 1024]
    );
    drop(host);
    fs::remove_dir_all(root).unwrap();
}
#[test]
fn preexisting_unowned_stage_content_is_never_silently_excluded() {
    let root = fixture();
    fs::create_dir(root.join("stages")).unwrap();
    fs::write(
        root.join("stages/original.bin"),
        b"unknown retained original",
    )
    .unwrap();
    let result = ProfileSnapshotHost::new(owner(&root));
    assert!(matches!(result,Err(e) if e.0=="UNSUPPORTED"));
    assert_eq!(
        fs::read(root.join("stages/original.bin")).unwrap(),
        b"unknown retained original"
    );
    fs::remove_dir_all(root).unwrap();
}
#[test]
fn orphan_registered_recovery_sidecars_are_preserved_and_refuse_completion() {
    for database in [
        "musebench.sqlite",
        "work/controller/musebench.sqlite",
        "sites/generation/controller/musebench.sqlite",
        "spaces/hub/spaces.sqlite",
    ] {
        for suffix in ["-wal", "-shm", "-journal"] {
            let root = fixture();
            let relative = format!("{database}{suffix}");
            let source = root.join(&relative);
            fs::create_dir_all(source.parent().unwrap()).unwrap();
            let bytes = b"orphan recovery bytes\0\xff";
            fs::write(&source, bytes).unwrap();
            let mut host = ProfileSnapshotHost::new(owner(&root)).unwrap();
            let stage = host.create_stage(1024).unwrap();
            let capture = host.capture().unwrap();
            assert!(capture
                .issues
                .iter()
                .any(|issue| issue == &format!("CORRUPT:{database}")));
            let entry = capture
                .files
                .iter()
                .find(|entry| entry.path == relative)
                .expect("orphan must not be omitted");
            assert_eq!(entry.destination, format!("opaque/{relative}"));
            assert_eq!(
                fs::read(PathBuf::from(&stage).join(&entry.destination)).unwrap(),
                bytes
            );
            assert!(host.complete("{}").is_err());
            assert!(!PathBuf::from(stage).join("snapshot-manifest.json").exists());
            assert_eq!(fs::read(source).unwrap(), bytes);
            drop(host);
            fs::remove_dir_all(root).unwrap();
        }
    }
}
