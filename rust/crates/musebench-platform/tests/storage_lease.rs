use musebench_platform::storage::{FixtureCapability, LeaseMode, ProfileLease};
use std::{
    fs,
    path::PathBuf,
    process::{Command, Stdio},
    time::Duration,
};
struct ChildGuard(std::process::Child);
impl std::ops::Deref for ChildGuard {
    type Target = std::process::Child;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}
impl std::ops::DerefMut for ChildGuard {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}
impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
fn fixture() -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "musebench-storage-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&root).unwrap();
    fs::write(
        root.join("migration-fixture.json"),
        r#"{"schemaVersion":1,"purpose":"MuseBench disposable storage migration fixture"}"#,
    )
    .unwrap();
    root
}
fn lease(root: &std::path::Path) -> ProfileLease {
    ProfileLease::acquire(FixtureCapability::open(root).unwrap(), LeaseMode::Snapshot).unwrap()
}
#[test]
fn pid_metadata_is_not_a_lock() {
    let root = fixture();
    fs::write(
        root.join(".storage-owner.lock"),
        std::process::id().to_string(),
    )
    .unwrap();
    let owner = lease(&root);
    let receipt = owner.receipt();
    owner.verify_receipt(&receipt).unwrap();
    drop(owner);
    let next = lease(&root);
    assert!(next.verify_receipt(&receipt).is_err());
    drop(next);
    assert!(root.join(".storage-owner.lock").exists());
    fs::remove_dir_all(root).unwrap();
}
#[test]
fn child_owner() {
    let Some(root) = std::env::var_os("MUSEBENCH_STORAGE_TEST_ROOT") else {
        return;
    };
    let result = ProfileLease::acquire(
        FixtureCapability::open(&PathBuf::from(&root)).unwrap(),
        LeaseMode::Snapshot,
    );
    if let Ok(_lease) = result {
        println!("OWNER_ACQUIRED");
        std::thread::sleep(Duration::from_secs(30));
    } else {
        std::process::exit(23)
    }
}
fn child(root: &std::path::Path) -> ChildGuard {
    ChildGuard(
        Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "child_owner", "--nocapture"])
            .env("MUSEBENCH_STORAGE_TEST_ROOT", root)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    )
}
fn await_owned(child: &mut std::process::Child) {
    use std::io::{BufRead, BufReader};
    let mut reader = BufReader::new(child.stdout.take().unwrap());
    let mut line = String::new();
    loop {
        line.clear();
        assert!(reader.read_line(&mut line).unwrap() > 0);
        if line.contains("OWNER_ACQUIRED") {
            break;
        }
    }
}
#[test]
fn one_owner_after_contention() {
    let root = fixture();
    let mut first = child(&root);
    await_owned(&mut first);
    let mut second = child(&root);
    assert_eq!(second.wait().unwrap().code(), Some(23));
    first.kill().unwrap();
    first.wait().unwrap();
    let owner = lease(&root);
    drop(owner);
    fs::remove_dir_all(root).unwrap();
}
#[test]
fn crashed_owner_can_be_reacquired() {
    let root = fixture();
    let mut first = child(&root);
    await_owned(&mut first);
    first.kill().unwrap();
    first.wait().unwrap();
    let owner = lease(&root);
    owner.verify().unwrap();
    drop(owner);
    assert!(root.join(".storage-owner.lock").exists());
    fs::remove_dir_all(root).unwrap();
}
#[test]
fn alias_replacement_rejected() {
    let root = fixture();
    let owner = lease(&root);
    let moved = root.with_extension("moved");
    if fs::rename(&root, &moved).is_ok() {
        fs::create_dir(&root).unwrap();
        assert!(owner.verify().is_err());
        drop(owner);
        fs::remove_dir_all(moved).unwrap();
    } else {
        owner.verify().unwrap();
        drop(owner);
    }
    fs::remove_dir_all(root).unwrap();
}
#[test]
fn hardlinked_marker_and_lock_rejected() {
    for file in ["migration-fixture.json", ".storage-owner.lock"] {
        let root = fixture();
        if file.starts_with('.') {
            fs::write(root.join(file), b"").unwrap();
        }
        fs::hard_link(root.join(file), root.join("alias")).unwrap();
        assert!(FixtureCapability::open(&root)
            .and_then(|f| ProfileLease::acquire(f, LeaseMode::Snapshot))
            .is_err());
        fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn online_backup_preserves_wal_schema_rowids_and_sequences() {
    use musebench_core::storage::StoreId;
    use musebench_platform::storage::snapshot_controller;
    use std::sync::{atomic::AtomicBool, Arc};
    let root = fixture();
    let source = root.join("musebench.sqlite");
    // Node stays open with committed WAL frames and an uncommitted transaction.
    let script = r#"void(async()=>{const{openControllerStorage}=await import(require('node:url').pathToFileURL(process.argv[2]));const d=openControllerStorage({dataDir:require('node:path').dirname(process.argv[1])}).connection;d.exec(`PRAGMA wal_autocheckpoint=0;CREATE TABLE sparse(id TEXT PRIMARY KEY,json TEXT);CREATE TABLE history(seq INTEGER PRIMARY KEY AUTOINCREMENT,body BLOB);CREATE INDEX by_body ON history(body);CREATE TRIGGER sparse_delete AFTER DELETE ON sparse BEGIN DELETE FROM history WHERE seq=old.rowid;END;INSERT INTO sparse(rowid,id,json)VALUES(7,'a',' wal-only-sentinel-9468 '),(999,'b','{}');INSERT INTO history(seq,body)VALUES(23,x'00FF');BEGIN;INSERT INTO sparse(rowid,id,json)VALUES(555,'uncommitted','no');`);console.log('OWNER_ACQUIRED');setInterval(()=>{},1000);})();"#;
    let facade = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(3)
        .unwrap()
        .join("src/controller/storage-service.mjs");
    let mut child = ChildGuard(
        Command::new("node")
            .args([
                "-e",
                script,
                source.to_str().unwrap(),
                facade.to_str().unwrap(),
            ])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    await_owned(&mut child);
    assert!(root.join("musebench.sqlite-wal").exists());
    let marker = b"wal-only-sentinel-9468";
    assert!(!fs::read(&source).unwrap().windows(marker.len()).any(|v| v == marker));
    assert!(fs::read(root.join("musebench.sqlite-wal")).unwrap().windows(marker.len()).any(|v| v == marker));
    let source_read = rusqlite::Connection::open_with_flags(
        &source,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    ).unwrap();
    assert_eq!(source_read.query_row("PRAGMA journal_mode", [], |r| r.get::<_, String>(0)).unwrap(), "wal");
    let owner = Arc::new(lease(&root));
    let stage = owner.new_stage().unwrap();
    let output = stage.directory().join("musebench.sqlite");
    let job = snapshot_controller(
        owner.clone(),
        StoreId::Controller,
        stage,
        Arc::new(AtomicBool::new(false)),
    )
    .unwrap();
    let receipt = job.wait().unwrap();
    assert_eq!(receipt.status, "complete");
    assert_eq!(receipt.sqlite_version, rusqlite::version());
    let image = fs::read(&output).unwrap();
    assert_eq!(&image[18..20], &[1, 1]);
    for suffix in ["-wal", "-shm", "-journal"] {
        assert!(!PathBuf::from(format!("{}{suffix}", output.display())).exists());
    }
    assert_eq!(source_read.query_row("PRAGMA journal_mode", [], |r| r.get::<_, String>(0)).unwrap(), "wal");
    let copy = rusqlite::Connection::open(&output).unwrap();
    let rows: Vec<(i64, String)> = copy
        .prepare("SELECT rowid,id FROM sparse ORDER BY rowid")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(rows, vec![(7, "a".into()), (999, "b".into())]);
    assert_eq!(copy.query_row("SELECT json FROM sparse WHERE id='a'", [], |r| r.get::<_, String>(0)).unwrap(), " wal-only-sentinel-9468 ");
    assert_eq!(
        copy.query_row(
            "SELECT seq FROM sqlite_sequence WHERE name='history'",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        23
    );
    assert_eq!(
        copy.query_row(
            "SELECT count(*) FROM sqlite_schema WHERE type='trigger'",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        1
    );
    assert_eq!(
        copy.query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0))
            .unwrap(),
        "ok"
    );
    drop(copy);
    let reopened=Command::new("node").args(["-e",r#"const{DatabaseSync}=require('node:sqlite');const d=new DatabaseSync(process.argv[1],{readOnly:true});const assert=require('node:assert/strict');assert.deepEqual(d.prepare('SELECT rowid,id,json FROM sparse ORDER BY rowid').all().map(r=>[r.rowid,r.id,r.json]),[[7,'a',' wal-only-sentinel-9468 '],[999,'b','{}']]);assert.equal(d.prepare('SELECT count(*) n FROM projects').get().n,0);assert.equal(d.prepare('SELECT hex(body) b FROM history WHERE seq=23').get().b,'00FF');const schema=d.prepare('SELECT type,name,tbl_name AS tableName,sql FROM sqlite_schema ORDER BY name').all();assert.equal(require('node:crypto').createHash('sha256').update(JSON.stringify(schema)).digest('hex'),process.argv[2]);d.close();"#,output.to_str().unwrap(),&receipt.dbs[0].ddl_fingerprint]).status().unwrap();
    assert!(reopened.success());
    drop(source_read);
    child.kill().unwrap();
    child.wait().unwrap();
    let original = rusqlite::Connection::open(&source).unwrap();
    assert_eq!(
        original
            .query_row("SELECT group_concat(rowid) FROM sparse", [], |r| r
                .get::<_, String>(0))
            .unwrap(),
        "7,999"
    );
    drop(original);
    drop(owner);
    fs::remove_dir_all(root).unwrap();
}
#[test]
fn cancelled_failed_and_busy_never_complete() {
    use musebench_core::storage::StoreId;
    use musebench_platform::storage::snapshot_controller;
    use std::sync::{atomic::AtomicBool, Arc};
    let root = fixture();
    let owner = Arc::new(lease(&root));
    fs::write(root.join("musebench.sqlite"), b"not sqlite").unwrap();
    let stage = owner.new_stage().unwrap();
    let job = snapshot_controller(
        owner.clone(),
        StoreId::Controller,
        stage,
        Arc::new(AtomicBool::new(false)),
    )
    .unwrap();
    assert!(job.wait().is_err());
    let stage = owner.new_stage().unwrap();
    let job = snapshot_controller(
        owner.clone(),
        StoreId::Controller,
        stage,
        Arc::new(AtomicBool::new(true)),
    )
    .unwrap();
    assert_eq!(job.wait().unwrap_err().0, "CANCELLED");
    drop(owner);
    fs::remove_file(root.join("musebench.sqlite")).unwrap();
    let db = rusqlite::Connection::open(root.join("musebench.sqlite")).unwrap();
    db.execute_batch("CREATE TABLE t(x);BEGIN EXCLUSIVE;INSERT INTO t VALUES(1)")
        .unwrap();
    let owner = Arc::new(lease(&root));
    let stage = owner.new_stage().unwrap();
    let job = snapshot_controller(
        owner.clone(),
        StoreId::Controller,
        stage,
        Arc::new(AtomicBool::new(false)),
    )
    .unwrap();
    assert!(job.wait().is_err());
    drop(db);
    drop(owner);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn timeout_does_not_release_native_ownership() {
    use musebench_core::storage::StoreId;
    use musebench_platform::storage::snapshot_controller;
    use std::sync::{atomic::AtomicBool, Arc};
    let root = fixture();
    let db = rusqlite::Connection::open(root.join("musebench.sqlite")).unwrap();
    db.execute_batch("CREATE TABLE t(x); BEGIN EXCLUSIVE; INSERT INTO t VALUES(1)")
        .unwrap();
    let owner = Arc::new(lease(&root));
    let stage = owner.new_stage().unwrap();
    let mut job = snapshot_controller(
        owner.clone(),
        StoreId::Controller,
        stage,
        Arc::new(AtomicBool::new(false)),
    )
    .unwrap();
    drop(owner);
    assert!(!job.wait_timeout(Duration::ZERO).unwrap());
    assert!(
        ProfileLease::acquire(FixtureCapability::open(&root).unwrap(), LeaseMode::Snapshot)
            .is_err()
    );
    assert!(job.wait().is_err());
    drop(db);
    let owner = lease(&root);
    drop(owner);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn source_hardlink_and_cross_generation_stage_refused() {
    use musebench_core::storage::StoreId;
    use musebench_platform::storage::snapshot_controller;
    use std::sync::{atomic::AtomicBool, Arc};
    let root = fixture();
    let db = rusqlite::Connection::open(root.join("musebench.sqlite")).unwrap();
    db.execute_batch("CREATE TABLE t(x)").unwrap();
    drop(db);
    fs::hard_link(root.join("musebench.sqlite"), root.join("db-alias")).unwrap();
    let owner = Arc::new(lease(&root));
    let stage = owner.new_stage().unwrap();
    let job = snapshot_controller(
        owner.clone(),
        StoreId::Controller,
        stage,
        Arc::new(AtomicBool::new(false)),
    )
    .unwrap();
    assert!(job.wait().is_err());
    let stale = owner.new_stage().unwrap();
    drop(owner);
    let owner = Arc::new(lease(&root));
    assert!(snapshot_controller(
        owner.clone(),
        StoreId::Controller,
        stale,
        Arc::new(AtomicBool::new(false))
    )
    .is_err());
    let stage = owner.new_stage().unwrap();
    assert!(snapshot_controller(
        owner.clone(),
        StoreId::WorkController,
        stage,
        Arc::new(AtomicBool::new(false))
    )
    .is_err());
    drop(owner);
    fs::remove_dir_all(root).unwrap();
}

#[cfg(windows)]
#[test]
fn junction_fixture_is_refused() {
    let root = fixture();
    let alias = root.with_extension("junction");
    let command = format!(
        "New-Item -ItemType Junction -Path '{}' -Target '{}' | Out-Null",
        alias.display(),
        root.display()
    );
    assert!(Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", &command])
        .status()
        .unwrap()
        .success());
    assert!(FixtureCapability::open(&alias).is_err());
    fs::remove_dir(&alias).unwrap();
    fs::remove_dir_all(root).unwrap();
}
