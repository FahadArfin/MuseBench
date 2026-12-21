use musebench_core::storage::StoreId;
use musebench_core::storage::{ControllerTable, SqlValue};
use musebench_platform::storage::{
    inspect_owned_store, read_table_page, snapshot_controller, write_fixture_draft, DraftKey,
    ExpectedDraftBytes, FixtureCapability, LeaseMode, ProfileLease, RawJson, StoreSession,
};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::{atomic::AtomicBool, Arc},
};

fn script() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../scripts/rust-migration/storage-compatibility.mjs")
}
fn node(mode: &str, root: &Path, extra: Option<&Path>) -> serde_json::Value {
    let mut cmd = Command::new("node");
    cmd.arg(script()).arg(mode).arg(root);
    if let Some(path) = extra {
        cmd.arg(path);
    }
    let output = cmd.output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}
fn fixture() -> (PathBuf, serde_json::Value) {
    let mut nonce = [0u8; 16];
    getrandom::fill(&mut nonce).unwrap();
    let root = std::env::temp_dir().join(format!(
        "musebench-storage-compat-{}-{:x?}",
        std::process::id(),
        nonce
    ));
    fs::create_dir(&root).unwrap();
    let expected = node("--create", &root, None);
    (root, expected)
}
fn hash(path: &Path) -> String {
    format!("{:x}", Sha256::digest(fs::read(path).unwrap()))
}
fn verified(
    root: &Path,
) -> (
    musebench_platform::storage::VerifiedSnapshot,
    Arc<ProfileLease>,
) {
    let lease = Arc::new(
        ProfileLease::acquire(FixtureCapability::open(root).unwrap(), LeaseMode::Snapshot).unwrap(),
    );
    let stage = lease.new_stage().unwrap();
    let snapshot = snapshot_controller(
        lease.clone(),
        StoreId::Controller,
        stage,
        Arc::new(AtomicBool::new(false)),
    )
    .unwrap()
    .wait_verified()
    .unwrap();
    (snapshot, lease)
}
fn key() -> DraftKey {
    DraftKey::new("draft:α".into()).unwrap()
}
fn expected() -> ExpectedDraftBytes {
    ExpectedDraftBytes::Present(" {\"text\":\"old\",\"keep\":null} ".into())
}

#[test]
fn js_rust_js_preserves_types_and_order() {
    let (root, oracle) = fixture();
    let original = hash(&root.join("musebench.sqlite"));
    let (snapshot, lease) = verified(&root);
    let frozen = snapshot.receipt().dbs[0].sha256.clone();
    let mut session = StoreSession::open_fixture(
        snapshot,
        lease,
        oracle["inventory"]["ddlFingerprint"]
            .as_str()
            .unwrap()
            .into(),
    )
    .unwrap();
    let inventory = inspect_owned_store(&session).unwrap();
    println!("STORAGE_NATIVE_SQLITE={}", inventory.sqlite_version);
    println!(
        "STORAGE_NATIVE_TEST_SHA256={}",
        hash(&std::env::current_exe().unwrap())
    );
    assert_eq!(
        inventory.ddl_fingerprint,
        oracle["inventory"]["ddlFingerprint"]
    );
    for (name, expected_rows) in oracle["tables"].as_object().unwrap() {
        let table: ControllerTable =
            serde_json::from_value(serde_json::Value::String(name.clone())).unwrap();
        let mut rows = Vec::new();
        let mut cursor = None;
        loop {
            let page = read_table_page(&session, table, cursor, 2).unwrap();
            rows.extend(page.rows);
            cursor = page.next_cursor;
            if cursor.is_none() {
                break;
            }
        }
        assert_eq!(
            serde_json::to_value(rows).unwrap(),
            *expected_rows,
            "table {name}"
        );
    }
    let page = read_table_page(&session, ControllerTable::Projects, None, 1).unwrap();
    assert!(read_table_page(&session, ControllerTable::Projects, None, 0).is_err());
    assert!(read_table_page(&session, ControllerTable::Projects, None, 201).is_err());
    assert!(
        serde_json::from_str::<ControllerTable>("\"projects; DROP TABLE code_drafts\"").is_err()
    );
    assert_eq!(page.rows[0].rowid.as_deref(), Some("7"));
    let types = read_table_page(&session, ControllerTable::CapturedOutputs, None, 1).unwrap();
    assert!(
        matches!(&types.rows[0].values[5],SqlValue::Integer{value} if value=="9007199254740993")
    );
    let cursor = page.next_cursor.unwrap();
    assert!(read_table_page(&session, ControllerTable::Tasks, Some(cursor.clone()), 1).is_err());
    let second = read_table_page(&session, ControllerTable::Projects, Some(cursor), 1).unwrap();
    assert_eq!(second.rows[0].rowid.as_deref(), Some("999"));
    let stale = read_table_page(&session, ControllerTable::Projects, None, 1)
        .unwrap()
        .next_cursor;
    write_fixture_draft(
        &mut session,
        key(),
        expected(),
        Some(RawJson::new("{\"text\":\"native\",\"emoji\":\"🦀\"}".into()).unwrap()),
    )
    .unwrap();
    assert!(read_table_page(&session, ControllerTable::Projects, stale, 1).is_err());
    let owned = session.owned_path().to_path_buf();
    assert_eq!(node("--probe-owned", &root, Some(&owned))["busy"], true);
    let receipt = session.close().unwrap();
    assert_eq!(receipt.outcome, "released");
    let actual = node("--verify", &root, Some(&owned));
    assert_eq!(actual["unchanged"], true);
    assert_eq!(actual["triggerPreserved"], true);
    assert_eq!(hash(&root.join("musebench.sqlite")), original);
    let frozen_file = fs::read_dir(root.join("stages"))
        .unwrap()
        .map(|e| e.unwrap().path().join("musebench.sqlite"))
        .find(|p| fs::canonicalize(p).unwrap() != owned)
        .unwrap();
    assert_eq!(hash(&frozen_file), frozen);
    fs::remove_dir_all(root).unwrap();
}
#[test]
fn draft_cas_and_outer_rollback() {
    let (root, oracle) = fixture();
    let (snapshot, lease) = verified(&root);
    let mut session = StoreSession::open_fixture(
        snapshot,
        lease,
        oracle["inventory"]["ddlFingerprint"]
            .as_str()
            .unwrap()
            .into(),
    )
    .unwrap();
    session.begin_fixture_transaction().unwrap();
    write_fixture_draft(
        &mut session,
        key(),
        expected(),
        Some(RawJson::new("{\"text\":\"temporary\"}".into()).unwrap()),
    )
    .unwrap();
    session.rollback_fixture_transaction().unwrap();
    assert_eq!(
        write_fixture_draft(&mut session, key(), ExpectedDraftBytes::Absent, None)
            .unwrap_err()
            .0,
        "CONFLICT"
    );
    write_fixture_draft(&mut session, key(), expected(), None).unwrap();
    write_fixture_draft(
        &mut session,
        key(),
        ExpectedDraftBytes::Absent,
        Some(RawJson::new("{\"text\":\"native\",\"emoji\":\"🦀\"}".into()).unwrap()),
    )
    .unwrap();
    session.close().unwrap();
    fs::remove_dir_all(root).unwrap();
}
#[test]
fn schema_mismatch_refuses_write() {
    let (root, _) = fixture();
    let (snapshot, lease) = verified(&root);
    assert!(StoreSession::open_fixture(snapshot, lease, "wrong".into()).is_err());
    node("--unknown", &root, None);
    let (snapshot, lease) = verified(&root);
    let ddl = snapshot.receipt().dbs[0].ddl_fingerprint.clone();
    assert!(StoreSession::open_fixture(snapshot, lease, ddl).is_err());
    let (snapshot, lease) = verified(&root);
    let mut reader = StoreSession::open_fixture_read(snapshot, lease).unwrap();
    assert!(inspect_owned_store(&reader)
        .unwrap()
        .unsupported_objects
        .iter()
        .any(|s| s == "unknown_required"));
    assert_eq!(
        write_fixture_draft(&mut reader, key(), expected(), None)
            .unwrap_err()
            .0,
        "UNSUPPORTED"
    );
    reader.close().unwrap();
    fs::remove_dir_all(root).unwrap();
}
#[test]
fn corrupt_input_is_not_reinitialized() {
    let (root, _) = fixture();
    fs::write(root.join("musebench.sqlite"), b"not a database\0original").unwrap();
    let before = hash(&root.join("musebench.sqlite"));
    let lease = Arc::new(
        ProfileLease::acquire(FixtureCapability::open(&root).unwrap(), LeaseMode::Snapshot)
            .unwrap(),
    );
    assert!(snapshot_controller(
        lease.clone(),
        StoreId::Controller,
        lease.new_stage().unwrap(),
        Arc::new(AtomicBool::new(false))
    )
    .unwrap()
    .wait_verified()
    .is_err());
    assert_eq!(hash(&root.join("musebench.sqlite")), before);
    drop(lease);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn invalid_text_and_oversized_rows_are_preserved_and_refused() {
    for (value, code) in [
        ("CAST(x'80' AS TEXT)", "CORRUPT"),
        ("zeroblob(1048577)", "INVALID"),
    ] {
        let (root, oracle) = fixture();
        let db = rusqlite::Connection::open(root.join("musebench.sqlite")).unwrap();
        db.execute_batch(&format!("INSERT INTO projects VALUES('bad',{value})"))
            .unwrap();
        drop(db);
        let original = hash(&root.join("musebench.sqlite"));
        let (snapshot, lease) = verified(&root);
        let session = StoreSession::open_fixture(
            snapshot,
            lease,
            oracle["inventory"]["ddlFingerprint"]
                .as_str()
                .unwrap()
                .into(),
        )
        .unwrap();
        assert_eq!(
            read_table_page(&session, ControllerTable::Projects, None, 200)
                .unwrap_err()
                .0,
            code
        );
        session.close().unwrap();
        assert_eq!(hash(&root.join("musebench.sqlite")), original);
        fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn oversized_draft_cas_refuses_before_loading_payload() {
    let (root, oracle) = fixture();
    let db = rusqlite::Connection::open(root.join("musebench.sqlite")).unwrap();
    db.execute(
        "INSERT INTO code_drafts VALUES('large',?)",
        ["x".repeat(1048577)],
    )
    .unwrap();
    drop(db);
    let (snapshot, lease) = verified(&root);
    let mut session = StoreSession::open_fixture(
        snapshot,
        lease,
        oracle["inventory"]["ddlFingerprint"]
            .as_str()
            .unwrap()
            .into(),
    )
    .unwrap();
    assert_eq!(
        write_fixture_draft(
            &mut session,
            DraftKey::new("large".into()).unwrap(),
            ExpectedDraftBytes::Absent,
            None
        )
        .unwrap_err()
        .0,
        "INVALID"
    );
    session.close().unwrap();
    fs::remove_dir_all(root).unwrap();
}
