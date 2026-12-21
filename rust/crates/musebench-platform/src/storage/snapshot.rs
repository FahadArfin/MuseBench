use super::lease::{
    identity, io, nonce, open, reject_links, LeaseMode, ProfileLease, Result, StorageError,
};
use musebench_core::storage::{SchemaObject, StoreId, TableCount};
use rusqlite::{
    backup::{Backup, StepResult},
    Connection, OpenFlags,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
    },
    time::{Duration, Instant},
};

/// Created only by the retained lease. Neither a path string nor a receipt can construct this.
pub struct OwnedStagePath {
    directory: PathBuf,
    stage: File,
    parent: File,
    generation: String,
}
impl OwnedStagePath {
    pub fn directory(&self) -> &Path {
        &self.directory
    }
    #[cfg(windows)]
    pub(crate) fn held_directory(&self) -> &File {
        &self.stage
    }
    pub(super) fn verify(&self, owner: &ProfileLease) -> Result<()> {
        owner.verify()?;
        if self.generation != owner.receipt().generation {
            return Err(StorageError("STALE_OWNER"));
        }
        reject_links(&self.directory)?;
        if identity(&open(&self.directory, true, false)?)? != identity(&self.stage)?
            || identity(&open(
                self.directory.parent().ok_or(StorageError("PATH_UNSAFE"))?,
                true,
                false,
            )?)? != identity(&self.parent)?
        {
            return Err(StorageError("PATH_UNSAFE"));
        }
        Ok(())
    }
}
impl ProfileLease {
    /// A retained native directory capability, never a copied ownership receipt.
    pub fn verify_owned_stage(&self, stage: &OwnedStagePath) -> Result<()> {
        stage.verify(self)
    }

    pub(crate) fn reopen_stage(&self, stage_id: &str) -> Result<OwnedStagePath> {
        self.verify()?;
        if stage_id.len() != 32
            || !stage_id
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        {
            return Err(StorageError("INVALID"));
        }
        let parent = self.fixture.root.join("stages");
        let directory = parent.join(stage_id);
        reject_links(&directory)?;
        let result = OwnedStagePath {
            stage: open(&directory, true, false)?,
            parent: open(&parent, true, false)?,
            directory,
            generation: self.receipt().generation,
        };
        result.verify(self)?;
        Ok(result)
    }

    pub fn new_stage(&self) -> Result<OwnedStagePath> {
        self.verify()?;
        let parent = self.fixture.root.join("stages");
        match fs::create_dir(&parent) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(_) => return Err(StorageError("IO")),
        }
        reject_links(&parent)?;
        let parent_handle = open(&parent, true, false)?;
        let directory = parent.join(nonce());
        io(fs::create_dir(&directory))?;
        let stage = open(&directory, true, false)?;
        let result = OwnedStagePath {
            directory,
            stage,
            parent: parent_handle,
            generation: self.receipt().generation,
        };
        result.verify(self)?;
        Ok(result)
    }
}

/// Additional fixture journal stages retain directory ancestry across JS awaits.
/// Reacquisition accepts only a generated ID with a durable native ownership
/// marker bound to this fixture's OS root identity. It grants no migration or
/// cutover approval: the caller must independently qualify the journal and data.
pub struct JournalStage {
    owner: Arc<ProfileLease>,
    stage: OwnedStagePath,
    directories: Vec<(PathBuf, File)>,
    marker: File,
    marker_bytes: Vec<u8>,
}
impl JournalStage {
    fn read_marker(file: &File) -> Result<Vec<u8>> {
        use std::io::{Seek, SeekFrom};
        let mut file = io(file.try_clone())?;
        io(file.seek(SeekFrom::Start(0)))?;
        let mut bytes = Vec::new();
        io(file.take(1025).read_to_end(&mut bytes))?;
        if bytes.len() > 1024 {
            return Err(StorageError("CORRUPT"));
        }
        Ok(bytes)
    }
    pub fn new(owner: Arc<ProfileLease>) -> Result<Self> {
        let stage = owner.new_stage()?;
        let id = stage
            .directory
            .file_name()
            .and_then(|v| v.to_str())
            .ok_or(StorageError("INVALID"))?;
        let bytes = serde_json::to_vec(&serde_json::json!({
            "schemaVersion":1,"purpose":"MuseBench journal stage", "stageId":id,
            "rootIdentity":owner.receipt().root_identity,
        }))
        .map_err(|_| StorageError("INVALID"))?;
        let marker_path = stage.directory.join(".journal-stage.json");
        let mut marker = io(OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&marker_path))?;
        use std::io::Write;
        io(marker.write_all(&bytes))?;
        io(marker.sync_all())?;
        drop(marker);
        let marker = open(&marker_path, false, false)?;
        let result = Self {
            owner,
            stage,
            directories: Vec::new(),
            marker,
            marker_bytes: bytes,
        };
        result.verify()?;
        Ok(result)
    }
    pub fn reopen(owner: Arc<ProfileLease>, stage_id: &str) -> Result<Self> {
        let stage = owner.reopen_stage(stage_id)?;
        let marker_path = stage.directory.join(".journal-stage.json");
        reject_links(&marker_path)?;
        let marker = open(&marker_path, false, false)?;
        if io(marker.metadata())?.len() > 1024 {
            return Err(StorageError("CORRUPT"));
        }
        let bytes = Self::read_marker(&marker)?;
        let expected = serde_json::json!({"schemaVersion":1,"purpose":"MuseBench journal stage", "stageId":stage_id,"rootIdentity":owner.receipt().root_identity});
        let actual: serde_json::Value =
            serde_json::from_slice(&bytes).map_err(|_| StorageError("CORRUPT"))?;
        if actual != expected {
            return Err(StorageError("CORRUPT"));
        }
        let mut result = Self {
            owner,
            stage,
            directories: Vec::new(),
            marker,
            marker_bytes: bytes,
        };
        result.retain_tree(result.path().to_path_buf())?;
        result.verify()?;
        Ok(result)
    }
    pub fn path(&self) -> &Path {
        &self.stage.directory
    }
    pub fn stage_id(&self) -> &str {
        self.path()
            .file_name()
            .and_then(|v| v.to_str())
            .expect("generated stage ID")
    }
    pub fn verify(&self) -> Result<()> {
        self.owner.verify_owned_stage(&self.stage)?;
        let marker_path = self.path().join(".journal-stage.json");
        reject_links(&marker_path)?;
        if identity(&open(&marker_path, false, false)?)? != identity(&self.marker)?
            || Self::read_marker(&self.marker)? != self.marker_bytes
        {
            return Err(StorageError("STALE_OWNER"));
        }
        for (path, handle) in &self.directories {
            reject_links(path)?;
            if identity(&open(path, true, false)?)? != identity(handle)? {
                return Err(StorageError("PATH_UNSAFE"));
            }
        }
        Ok(())
    }
    fn retain(&mut self, path: PathBuf) -> Result<()> {
        if self.directories.iter().any(|(p, _)| p == &path) {
            return Ok(());
        }
        if self.directories.len() >= 4096 {
            return Err(StorageError("INVALID"));
        }
        reject_links(&path)?;
        let handle = open(&path, true, false)?;
        self.directories.push((path, handle));
        Ok(())
    }
    fn retain_tree(&mut self, root: PathBuf) -> Result<()> {
        let mut pending = vec![(root, 0u8)];
        let mut count = 0usize;
        while let Some((directory, depth)) = pending.pop() {
            if depth > 32 {
                return Err(StorageError("INVALID"));
            }
            self.retain(directory.clone())?;
            for entry in io(fs::read_dir(directory))? {
                let entry = io(entry)?;
                count += 1;
                if count > 12000 {
                    return Err(StorageError("INVALID"));
                }
                reject_links(&entry.path())?;
                if io(entry.file_type())?.is_dir() {
                    pending.push((entry.path(), depth + 1));
                }
            }
        }
        Ok(())
    }
    pub fn directory(&mut self, relative: &str) -> Result<()> {
        self.verify()?;
        if relative.len() > 1024
            || relative.split('/').count() > 32
            || relative
                .split('/')
                .any(|p| p.is_empty() || p == "." || p == ".." || p.contains(['\\', ':', '\0']))
        {
            return Err(StorageError("PATH_UNSAFE"));
        }
        let mut current = self.path().to_path_buf();
        for part in relative.split('/') {
            current.push(part);
            match fs::create_dir(&current) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(_) => return Err(StorageError("IO")),
            }
            self.retain(current.clone())?;
        }
        self.verify()
    }
    pub fn pin_source(&mut self, stage_id: &str) -> Result<()> {
        self.verify()?;
        let source = self.owner.reopen_stage(stage_id)?;
        if source.directory == self.stage.directory {
            return Err(StorageError("INVALID"));
        }
        reject_links(&source.directory.join("snapshot-manifest.json"))?;
        self.retain_tree(source.directory.clone())?;
        self.verify()
    }
}
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotReceipt {
    pub schema_version: u8,
    pub transaction_id: String,
    pub source_generation: String,
    pub sqlite_version: String,
    pub manifest_sha256: String,
    pub dbs: Vec<DatabaseReceipt>,
    pub status: &'static str,
    pub issues: Vec<String>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DatabaseReceipt {
    pub store_id: StoreId,
    pub ddl_fingerprint: String,
    pub sha256: String,
    pub bytes: u64,
    pub table_counts: Vec<TableCount>,
}
pub struct SnapshotJob {
    receiver: mpsc::Receiver<Result<VerifiedSnapshot>>,
    settled: Option<Result<VerifiedSnapshot>>,
    worker: Option<std::thread::JoinHandle<()>>,
}
impl SnapshotJob {
    /// A timeout is only a caller observation; the worker continues owning the lease.
    pub fn wait_timeout(&mut self, timeout: Duration) -> Result<bool> {
        if self.settled.is_some() {
            return Ok(true);
        }
        match self.receiver.recv_timeout(timeout) {
            Ok(result) => {
                self.settled = Some(result);
                Ok(true)
            }
            Err(mpsc::RecvTimeoutError::Timeout) => Ok(false),
            Err(_) => Err(StorageError("UNKNOWN")),
        }
    }
    pub fn wait(mut self) -> Result<SnapshotReceipt> {
        self.finish().map(|snapshot| snapshot.receipt)
    }
    /// A native retained capability, never reconstructed from a receipt or path.
    pub fn wait_verified(mut self) -> Result<VerifiedSnapshot> {
        self.finish()
    }
    fn finish(&mut self) -> Result<VerifiedSnapshot> {
        let result = match self.settled.take() {
            Some(result) => result,
            None => self.receiver.recv().map_err(|_| StorageError("UNKNOWN"))?,
        };
        // Receipt delivery precedes thread-local handle destruction. Join before
        // reporting settled ownership; dropping a waiting caller still detaches
        // the worker and leaves its Arc lease alive until actual completion.
        self.worker
            .take()
            .ok_or(StorageError("UNKNOWN"))?
            .join()
            .map_err(|_| StorageError("UNKNOWN"))?;
        result
    }
}
pub struct VerifiedSnapshot {
    pub(super) stage: OwnedStagePath,
    pub(super) owner: Arc<ProfileLease>,
    file: File,
    receipt: SnapshotReceipt,
}
impl VerifiedSnapshot {
    pub fn receipt(&self) -> &SnapshotReceipt {
        &self.receipt
    }
    pub(super) fn path(&self) -> PathBuf {
        self.stage.directory.join("musebench.sqlite")
    }
    pub(super) fn verify(&self) -> Result<()> {
        self.verify_with_cancel(None)
    }
    fn verify_with_cancel(&self, cancel: Option<&AtomicBool>) -> Result<()> {
        if let Some(flag) = cancel { cancelled(flag)?; }
        self.stage.verify(&self.owner)?;
        let mut file = open(&self.path(), false, false)?;
        if identity(&file)? != identity(&self.file)? {
            return Err(StorageError("STALE_OWNER"));
        }
        let mut hash = Sha256::new();
        let mut buffer = [0; 64 * 1024];
        loop {
            if let Some(flag) = cancel { cancelled(flag)?; }
            let n = io(file.read(&mut buffer))?;
            if n == 0 {
                break;
            }
            hash.update(&buffer[..n]);
        }
        if let Some(flag) = cancel { cancelled(flag)?; }
        if format!("{:x}", hash.finalize()) != self.receipt.dbs[0].sha256 {
            return Err(StorageError("CORRUPT"));
        }
        Ok(())
    }
}
/// Host-private synthetic fixture entry. Live owners require Task 5's barrier.
/// The caller passes a live native lease and freshly allocated destination capability.
pub fn snapshot_controller(
    owner: Arc<ProfileLease>,
    store: StoreId,
    stage: OwnedStagePath,
    cancel: Arc<AtomicBool>,
) -> Result<SnapshotJob> {
    if store != StoreId::Controller {
        return Err(StorageError("UNSUPPORTED"));
    }
    snapshot_store(owner, store, stage, cancel)
}
fn snapshot_store(
    owner: Arc<ProfileLease>,
    store: StoreId,
    stage: OwnedStagePath,
    cancel: Arc<AtomicBool>,
) -> Result<SnapshotJob> {
    if owner.receipt().mode != LeaseMode::Snapshot {
        return Err(StorageError("INVALID"));
    }
    let relative = match store {
        StoreId::Controller => "musebench.sqlite",
        StoreId::WorkController => "work/controller/musebench.sqlite",
        StoreId::SitesController => "sites/generation/controller/musebench.sqlite",
        StoreId::SpacesHub => "spaces/hub/spaces.sqlite",
        _ => return Err(StorageError("UNSUPPORTED")),
    };
    stage.verify(&owner)?;
    let (tx, receiver) = mpsc::channel();
    let worker = std::thread::Builder::new()
        .name("storage-snapshot".into())
        .spawn(move || {
            let result = copy(&owner, store, relative, &stage, &cancel).and_then(|receipt| {
                let path = stage.directory.join("musebench.sqlite");
                let mut options = OpenOptions::new();
                options.read(true);
                #[cfg(windows)]
                {
                    use std::os::windows::fs::OpenOptionsExt;
                    options.share_mode(1);
                }
                let file = io(options.open(&path))?;
                let snapshot = VerifiedSnapshot {
                    stage,
                    owner,
                    file,
                    receipt,
                };
                snapshot.verify_with_cancel(Some(&cancel))?;
                Ok(snapshot)
            });
            let _ = tx.send(result);
        })
        .map_err(|_| StorageError("IO"))?;
    Ok(SnapshotJob {
        receiver,
        settled: None,
        worker: Some(worker),
    })
}
fn sqlite<T>(result: rusqlite::Result<T>) -> Result<T> {
    result.map_err(|e| match e {
        rusqlite::Error::SqliteFailure(e, _) if e.code == rusqlite::ErrorCode::OperationInterrupted => {
            StorageError("CANCELLED")
        }
        rusqlite::Error::SqliteFailure(e, _)
            if matches!(
                e.code,
                rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked
            ) =>
        {
            StorageError("BUSY")
        }
        _ => StorageError("CORRUPT"),
    })
}
fn cancelled(flag: &AtomicBool) -> Result<()> {
    if flag.load(Ordering::Acquire) {
        Err(StorageError("CANCELLED"))
    } else {
        Ok(())
    }
}
// Schema counts and integrity_check can execute for much longer than one
// backup step. Give both SQLite connections the same cancellation fence.
fn install_sqlite_cancellation(db: &mut Connection, flag: &Arc<AtomicBool>) -> Result<()> {
    let flag = Arc::clone(flag);
    sqlite(db.progress_handler(1_000, Some(move || flag.load(Ordering::Acquire))))
}

#[cfg(test)]
#[test]
fn sqlite_cancellation_interrupts_long_queries_and_connection_recovers() {
    let mut db=Connection::open_in_memory().unwrap();
    let cancel=Arc::new(AtomicBool::new(false));
    install_sqlite_cancellation(&mut db,&cancel).unwrap();
    let query="WITH RECURSIVE n(x) AS (VALUES(1) UNION ALL SELECT x+1 FROM n WHERE x<100000) SELECT sum(x) FROM n";
    cancel.store(true,Ordering::Release);
    assert!(matches!(sqlite(db.query_row(query,[],|r|r.get::<_,i64>(0))),Err(StorageError("CANCELLED"))));
    cancel.store(false,Ordering::Release);
    assert_eq!(sqlite(db.query_row("SELECT 1",[],|r|r.get::<_,i64>(0))).unwrap(),1);
    assert!(matches!(sqlite(db.execute("SELECT * FROM absent_table",[])),Err(StorageError("CORRUPT"))));
}
fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
pub(super) fn schema(db: &Connection) -> Result<(String, Vec<(String, i64)>)> {
    let mut statement =
        sqlite(db.prepare("SELECT type,name,tbl_name,sql FROM sqlite_schema ORDER BY name"))?;
    let rows = sqlite(statement.query_map([], |r| {
        Ok(SchemaObject {
            object_type: r.get::<_, String>(0)?,
            name: r.get::<_, String>(1)?,
            table_name: r.get::<_, String>(2)?,
            sql: r.get::<_, Option<String>>(3)?,
        })
    }))?;
    let mut objects = Vec::new();
    for row in rows {
        let row = sqlite(row)?;
        if row
            .sql
            .as_ref()
            .is_some_and(|s| s.to_uppercase().starts_with("CREATE VIRTUAL TABLE"))
        {
            return Err(StorageError("UNSUPPORTED"));
        }
        objects.push(row);
        if objects.len() > 4096 {
            return Err(StorageError("INVALID"));
        }
    }
    let bytes = serde_json::to_vec(&objects).map_err(|_| StorageError("INVALID"))?;
    if bytes.len() > 1024 * 1024 {
        return Err(StorageError("INVALID"));
    }
    let mut counts = Vec::new();
    for object in &objects {
        if object.object_type == "table" {
            let query = format!(
                "SELECT count(*) FROM \"{}\"",
                object.name.replace('"', "\"\"")
            );
            counts.push((
                object.name.clone(),
                sqlite(db.query_row(&query, [], |r| r.get(0)))?,
            ));
        }
    }
    Ok((digest(&bytes), counts))
}
fn sidecar_path(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(suffix);
    PathBuf::from(name)
}

#[cfg(all(test, unix))]
#[test]
fn sidecar_path_preserves_non_utf8_root() {
    use std::os::unix::ffi::{OsStrExt, OsStringExt};
    let source = PathBuf::from(std::ffi::OsString::from_vec(b"/tmp/fixture-\xff/db".to_vec()));
    assert_eq!(sidecar_path(&source, "-wal").as_os_str().as_bytes(), b"/tmp/fixture-\xff/db-wal");
}

fn copy(
    owner: &ProfileLease,
    store: StoreId,
    relative: &str,
    stage: &OwnedStagePath,
    cancel: &Arc<AtomicBool>,
) -> Result<SnapshotReceipt> {
    cancelled(cancel)?;
    stage.verify(owner)?;
    let source = owner.fixture.root.join(relative);
    reject_links(&source)?;
    // Pin source and every directory/sidecar currently present. SQLite reads committed WAL itself.
    let mut pinned = Vec::new();
    let mut current = source.parent();
    while let Some(p) = current {
        pinned.push((p.to_path_buf(), open(p, true, false)?));
        if p == owner.fixture.root {
            break;
        }
        current = p.parent();
    }
    pinned.push((source.clone(), open(&source, false, false)?));
    for suffix in ["-wal", "-shm", "-journal"] {
        let p = sidecar_path(&source, suffix);
        if p.exists() {
            reject_links(&p)?;
            pinned.push((p.clone(), open(&p, false, false)?));
        }
    }
    let mut db = sqlite(Connection::open_with_flags(
        &source,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    ))?;
    install_sqlite_cancellation(&mut db, cancel)?;
    sqlite(db.busy_timeout(Duration::from_millis(200)))?;
    sqlite(db.execute_batch("PRAGMA query_only=ON;PRAGMA trusted_schema=OFF;BEGIN"))?;
    let source_schema = schema(&db)?;
    cancelled(cancel)?;
    let partial = stage.directory.join(".sqlite-backup.partial");
    let final_path = stage.directory.join("musebench.sqlite");
    let mut create = OpenOptions::new();
    create.write(true).create_new(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        create.share_mode(3); // SQLite may write, but the new entry cannot be replaced.
    }
    let owned = io(create.open(&partial))?;
    let owned_identity = identity(&owned)?;
    let result = (|| {
        let mut destination = sqlite(Connection::open(&partial))?;
        install_sqlite_cancellation(&mut destination, cancel)?;
        sqlite(destination.busy_timeout(Duration::from_millis(200)))?;
        {
            let backup = sqlite(Backup::new(&db, &mut destination))?;
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                cancelled(cancel)?;
                match sqlite(backup.step(64))? {
                    StepResult::Done => break,
                    StepResult::More => {}
                    StepResult::Busy | StepResult::Locked => return Err(StorageError("BUSY")),
                    _ => return Err(StorageError("UNKNOWN")),
                }
                if Instant::now() > deadline {
                    return Err(StorageError("BUSY"));
                }
            }
        }
        cancelled(cancel)?;
        // The destination is a new, exclusively owned backup, not the source.
        // Make its complete image independently readable without a WAL before
        // closing and hashing it. Never change the source journal mode.
        let mode: String = sqlite(destination.query_row("PRAGMA journal_mode=DELETE", [], |r| r.get(0)))?;
        if !mode.eq_ignore_ascii_case("delete") {
            return Err(StorageError("UNSUPPORTED"));
        }
        let integrity: String =
            sqlite(destination.query_row("PRAGMA integrity_check", [], |r| r.get(0)))?;
        if integrity != "ok" || schema(&destination)? != source_schema {
            return Err(StorageError("CORRUPT"));
        }
        cancelled(cancel)?;
        sqlite(destination.close().map_err(|(_, e)| e))?;
        for suffix in ["-wal", "-shm", "-journal"] {
            let sidecar = sidecar_path(&partial, suffix);
            match fs::symlink_metadata(sidecar) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                _ => return Err(StorageError("CORRUPT")),
            }
        }
        stage.verify(owner)?;
        for (path, file) in &pinned {
            reject_links(path)?;
            if identity(&open(path, io(file.metadata())?.is_dir(), false)?)? != identity(file)? {
                return Err(StorageError("STALE_OWNER"));
            }
        }
        let mut output = open(&partial, false, false)?;
        if identity(&output)? != owned_identity {
            return Err(StorageError("PATH_UNSAFE"));
        }
        let mut header = [0u8; 20];
        io(output.read_exact(&mut header))?;
        if &header[..16] != b"SQLite format 3\0" || header[18..20] != [1, 1] {
            return Err(StorageError("CORRUPT"));
        }
        io(output.seek(SeekFrom::Start(0)))?;
        // Keep the create-new handle through SQLite close, validation and flush.
        // FlushFileBuffers on Windows requires this write-capable handle.
        io(owned.sync_all())?;
        let byte_count = io(output.metadata())?.len();
        let mut hash = Sha256::new();
        let mut buffer = [0u8; 64 * 1024];
        loop {
            cancelled(cancel)?;
            let count = io(output.read(&mut buffer))?;
            if count == 0 {
                break;
            }
            hash.update(&buffer[..count]);
        }
        let sha256 = format!("{:x}", hash.finalize());
        drop(output);
        cancelled(cancel)?;
        if final_path.exists() {
            return Err(StorageError("CONFLICT"));
        }
        drop(owned);
        io(fs::rename(&partial, &final_path))?;
        if identity(&open(&final_path, false, false)?)? != owned_identity {
            return Err(StorageError("PATH_UNSAFE"));
        }
        let database = DatabaseReceipt {
            store_id: store,
            ddl_fingerprint: source_schema.0,
            sha256,
            bytes: byte_count,
            table_counts: source_schema
                .1
                .into_iter()
                .map(|(name, count)| TableCount {
                    name,
                    row_count: count.to_string(),
                })
                .collect(),
        };
        let manifest_sha256 =
            digest(&serde_json::to_vec(&database).map_err(|_| StorageError("INVALID"))?);
        Ok(SnapshotReceipt {
            schema_version: 1,
            transaction_id: nonce(),
            source_generation: owner.receipt().generation,
            sqlite_version: rusqlite::version().into(),
            manifest_sha256,
            dbs: vec![database],
            status: "complete",
            issues: vec![],
        })
    })();
    if result.is_err() {
        if let Ok(file) = open(&partial, false, false) {
            if identity(&file).ok() == Some(owned_identity) {
                drop(file);
                let _ = fs::remove_file(&partial);
            }
        }
    }
    result
}
// Whole-profile fixture host. This child-owned object retains the OS lease,
// stage directories and immutable output handles across the complete JS barrier.
pub(super) const PROFILE_DATABASES: &[(StoreId, &str)] = &[
    (StoreId::Controller, "musebench.sqlite"),
    (StoreId::WorkController, "work/controller/musebench.sqlite"),
    (
        StoreId::SitesController,
        "sites/generation/controller/musebench.sqlite",
    ),
    (StoreId::SpacesHub, "spaces/hub/spaces.sqlite"),
];
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileFileReceipt {
    pub path: String,
    pub destination: String,
    pub sha256: String,
    pub bytes: u64,
}
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileCaptureReceipt {
    pub stage_directory: String,
    pub source_generation: String,
    pub files: Vec<ProfileFileReceipt>,
    pub dbs: Vec<DatabaseReceipt>,
    pub issues: Vec<String>,
}
struct PinnedInput {
    relative: String,
    file: File,
    hash: String,
    bytes: u64,
}
pub struct ProfileSnapshotHost {
    owner: Arc<ProfileLease>,
    stage: Option<OwnedStagePath>,
    inputs: Vec<PinnedInput>,
    directories: Vec<(PathBuf, File)>,
    membership: Vec<String>,
    outputs: Vec<(PathBuf, File, String)>,
    capture: Option<ProfileCaptureReceipt>,
    max_bytes: u64,
    written: u64,
    completed: bool,
    failed: bool,
    // Retain the exact file when publication cannot be confirmed.
    failed_manifest: Option<File>,
}
trait ManifestSink: std::io::Write {
    fn sync_manifest(&mut self) -> std::io::Result<()>;
}
impl ManifestSink for File {
    fn sync_manifest(&mut self) -> std::io::Result<()> { self.sync_all() }
}
fn write_manifest_bytes(sink: &mut impl ManifestSink, bytes: &[u8]) -> Result<()> {
    use std::io::Write;
    io(sink.write_all(bytes))?;
    io(sink.sync_manifest())
}

fn hash_handle(file: &File) -> Result<(String, u64)> {
    use std::io::{Seek, SeekFrom};
    let mut file = io(file.try_clone())?;
    io(file.seek(SeekFrom::Start(0)))?;
    let mut hash = Sha256::new();
    let mut count = 0u64;
    let mut buffer = [0; 65536];
    loop {
        let n = io(file.read(&mut buffer))?;
        if n == 0 {
            break;
        }
        count += n as u64;
        if count > 256 * 1024 * 1024 {
            return Err(StorageError("INVALID"));
        }
        hash.update(&buffer[..n]);
    }
    Ok((format!("{:x}", hash.finalize()), count))
}
fn source_membership(root: &Path) -> Result<Vec<String>> {
    fn walk(root: &Path, relative: &str, depth: u8, result: &mut Vec<String>) -> Result<()> {
        if depth > 32 {
            return Err(StorageError("INVALID"));
        }
        // Bound allocation before sorting, including the three excluded root entries.
        let mut children = io(fs::read_dir(root.join(relative)))?
            .take(10004)
            .collect::<std::io::Result<Vec<_>>>()
            .map_err(|_| StorageError("IO"))?;
        if children.len() > 10003 {
            return Err(StorageError("INVALID"));
        }
        children.sort_by_key(|e| e.file_name());
        for entry in children {
            let name = entry
                .file_name()
                .into_string()
                .map_err(|_| StorageError("PATH_UNSAFE"))?;
            if relative.is_empty()
                && ["stages", ".storage-owner.lock", "migration-fixture.json"]
                    .contains(&name.as_str())
            {
                continue;
            }
            let rel = if relative.is_empty() {
                name
            } else {
                format!("{relative}/{name}")
            };
            let path = root.join(&rel);
            reject_links(&path)?;
            let meta = io(fs::symlink_metadata(&path))?;
            if result.len() >= 10000 {
                return Err(StorageError("INVALID"));
            }
            result.push(if meta.is_dir() {
                format!("{rel}/")
            } else {
                rel.clone()
            });
            if meta.is_dir() {
                walk(root, &rel, depth + 1, result)?;
            } else if !meta.is_file() {
                return Err(StorageError("PATH_UNSAFE"));
            }
        }
        Ok(())
    }
    let mut result = Vec::new();
    walk(root, "", 0, &mut result)?;
    Ok(result)
}
fn db_part(relative: &str) -> bool {
    PROFILE_DATABASES.iter().any(|(_, p)| {
        relative == *p
            || ["-wal", "-shm", "-journal"]
                .iter()
                .any(|s| relative == format!("{p}{s}"))
    })
}
fn registered_asset(relative: &str) -> bool {
    const ROOTS: &[&str] = &[
        "work/manifest.json",
        "work/artifacts",
        "work/documents",
        "work/studio/assets",
        "work/studio/templates",
        "work/studio/brands",
        "work/studio/conversion-reports",
        "work/studio/media-cache",
        "work/studio/journals",
        "work/studio/provider-jobs.json",
        "work/studio/jobs",
        "source-objects",
        "file-reviews",
        "code-images",
        "work/controller/source-objects",
        "work/controller/file-reviews",
        "work/controller/code-images",
        "sites/generation/controller/source-objects",
        "sites/generation/controller/file-reviews",
        "sites/generation/controller/code-images",
        "sites/library.json",
        "sites/launch-settings.json",
        "sites/generation/manifest.json",
        "sites/bundles",
        "work/finance/finance.bin",
        "browser-login.bin",
        "Partitions",
        "Cookies",
        "Network",
        "code-billing.bin",
        "discovery-oauth.bin",
        "spaces/connections.bin",
        "sites/hosting.bin",
        "mobile-devices.bin",
        "native-control/connection.json",
        "Local Storage",
        "Session Storage",
        "Preferences",
        "Local State",
        "background-engine.json",
        "file-editor.json",
        "meta-chat-pins.json",
        "spaces/hub.json",
        "native-control/settings.json",
        "native-control/http-grant.json",
        "desktop-assist.json",
        "extension-reviews.json",
        "skill-imports.json",
        "catalog-installations.json",
        "skill-drafts",
        "hook-presets.json",
        "hook-presets.lock",
        "extension-catalog-cache",
        "catalog-staging",
        "empty-git-hooks",
    ];
    ROOTS
        .iter()
        .any(|p| relative == *p || relative.starts_with(&format!("{p}/")))
}
impl ProfileSnapshotHost {
    pub fn new(owner: Arc<ProfileLease>) -> Result<Self> {
        owner.verify()?;
        if owner.receipt().mode != LeaseMode::Snapshot {
            return Err(StorageError("INVALID"));
        }
        let staging = owner.fixture.root.join("stages");
        match fs::symlink_metadata(&staging) {
            Ok(meta) => {
                reject_links(&staging)?;
                if !meta.is_dir() || io(fs::read_dir(&staging))?.next().is_some() {
                    // Existing unknown/failed stages need a separately authorized
                    // recovery decision. Never silently omit or reuse their bytes.
                    return Err(StorageError("UNSUPPORTED"));
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return Err(StorageError("IO")),
        }
        Ok(Self {
            owner,
            stage: None,
            inputs: vec![],
            directories: vec![],
            membership: vec![],
            outputs: vec![],
            capture: None,
            max_bytes: 16 * 1024 * 1024 * 1024,
            written: 0,
            completed: false,
            failed: false,
            failed_manifest: None,
        })
    }
    pub fn verify(&self) -> Result<super::lease::OwnerReceipt> {
        self.owner.verify()?;
        if let Some(stage) = &self.stage {
            stage.verify(&self.owner)?;
        }
        Ok(self.owner.receipt())
    }
    pub fn create_stage(&mut self, max_bytes: u64) -> Result<String> {
        self.verify()?;
        if self.stage.is_some() || max_bytes > 16 * 1024 * 1024 * 1024 {
            return Err(StorageError("INVALID"));
        }
        self.owner.fixture.root.to_str().ok_or(StorageError("PATH_UNSAFE"))?;
        let stage = self.owner.new_stage()?;
        let path = stage.directory.to_str().ok_or(StorageError("PATH_UNSAFE"))?.to_owned();
        self.max_bytes = max_bytes;
        self.stage = Some(stage);
        Ok(path)
    }
    fn check_inputs(&self) -> Result<()> {
        self.verify()?;
        if source_membership(&self.owner.fixture.root)? != self.membership {
            return Err(StorageError("CONFLICT"));
        }
        for (path, file) in &self.directories {
            if identity(&open(path, true, false)?)? != identity(file)? {
                return Err(StorageError("PATH_UNSAFE"));
            }
        }
        for input in &self.inputs {
            let path = self.owner.fixture.root.join(&input.relative);
            reject_links(&path)?;
            if identity(&open(&path, false, false)?)? != identity(&input.file)? {
                return Err(StorageError("PATH_UNSAFE"));
            }
            // SQLite shared-memory reader marks are coordination, not durable input.
            if !input.relative.ends_with("-shm")
                && hash_handle(&input.file)? != (input.hash.clone(), input.bytes)
            {
                return Err(StorageError("CONFLICT"));
            }
        }
        Ok(())
    }
    fn output(
        &mut self,
        relative: &str,
        source: &File,
        expected: &str,
    ) -> Result<ProfileFileReceipt> {
        use std::io::{Seek, SeekFrom, Write};
        self.verify()?;
        let stage = self.stage.as_ref().ok_or(StorageError("INVALID"))?;
        let path = stage.directory.join(relative);
        let parent = path.parent().ok_or(StorageError("PATH_UNSAFE"))?;
        let mut missing = Vec::new();
        let mut at = parent;
        while !at.exists() {
            missing.push(at.to_path_buf());
            at = at.parent().ok_or(StorageError("PATH_UNSAFE"))?;
        }
        for directory in missing.iter().rev() {
            reject_links(directory.parent().ok_or(StorageError("PATH_UNSAFE"))?)?;
            io(fs::create_dir(directory))?;
            self.directories
                .push((directory.clone(), open(directory, true, false)?));
        }
        reject_links(parent)?;
        let mut options = OpenOptions::new();
        options.read(true).write(true).create_new(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            options.share_mode(1);
        }
        let mut out = io(options.open(&path))?;
        let mut input = io(source.try_clone())?;
        io(input.seek(SeekFrom::Start(0)))?;
        let mut hash = Sha256::new();
        let mut bytes = 0u64;
        let mut buffer = [0; 65536];
        loop {
            let n = io(input.read(&mut buffer))?;
            if n == 0 {
                break;
            }
            bytes += n as u64;
            self.written += n as u64;
            // Deterministic staging-capacity refusal uses the same retained partial-output path as ENOSPC.
            if self.written > self.max_bytes {
                return Err(StorageError("IO"));
            }
            io(out.write_all(&buffer[..n]))?;
            hash.update(&buffer[..n]);
        }
        let sha = format!("{:x}", hash.finalize());
        if sha != expected {
            return Err(StorageError("CONFLICT"));
        }
        io(out.sync_all())?;
        self.outputs.push((path, out, sha.clone()));
        Ok(ProfileFileReceipt {
            path: String::new(),
            destination: relative.into(),
            sha256: sha,
            bytes,
        })
    }
    pub fn capture(&mut self) -> Result<ProfileCaptureReceipt> {
        if self.capture.is_some() || self.failed || self.completed || self.stage.is_none() {
            return Err(StorageError("INVALID"));
        }
        let result = self.capture_inner();
        if result.is_err() {
            self.failed = true;
        }
        result
    }
    fn capture_inner(&mut self) -> Result<ProfileCaptureReceipt> {
        self.verify()?;
        self.membership = source_membership(&self.owner.fixture.root)?;
        let mut source_bytes = 0u64;
        // Bound the complete input by metadata before streaming any payload.
        // This also avoids hashing terabytes before discovering stage exhaustion.
        for rel in self.membership.iter().filter(|rel| !rel.ends_with('/')) {
            let bytes = io(fs::symlink_metadata(self.owner.fixture.root.join(rel)))?.len();
            source_bytes = source_bytes
                .checked_add(bytes)
                .ok_or(StorageError("INVALID"))?;
            if bytes > 256 * 1024 * 1024 || source_bytes > 16 * 1024 * 1024 * 1024 {
                return Err(StorageError("INVALID"));
            }
        }
        for rel in &self.membership {
            let path = self.owner.fixture.root.join(rel.trim_end_matches('/'));
            if rel.ends_with('/') {
                self.directories
                    .push((path.clone(), open(&path, true, false)?));
            } else {
                let file = open(&path, false, false)?;
                let (hash, bytes) = hash_handle(&file)?;
                self.inputs.push(PinnedInput {
                    relative: rel.clone(),
                    file,
                    hash,
                    bytes,
                });
            }
        }
        let mut files = Vec::new();
        let mut dbs = Vec::new();
        let mut issues = Vec::new();
        for (store, rel) in PROFILE_DATABASES {
            if !self.inputs.iter().any(|i| i.relative == *rel) {
                // A registered recovery family is not empty merely because its
                // main file is absent. Preserve every retained sidecar before
                // the generic asset loop excludes database-owned paths.
                let orphans: Vec<_> = self
                    .inputs
                    .iter()
                    .enumerate()
                    .filter(|(_, input)| {
                        ["-wal", "-shm", "-journal"]
                            .iter()
                            .any(|suffix| input.relative == format!("{rel}{suffix}"))
                    })
                    .map(|(index, _)| index)
                    .collect();
                if !orphans.is_empty() {
                    issues.push(format!("CORRUPT:{rel}"));
                }
                for index in orphans {
                    let input = &self.inputs[index];
                    let file = io(input.file.try_clone())?;
                    let relative = input.relative.clone();
                    let expected = input.hash.clone();
                    let mut receipt =
                        self.output(&format!("opaque/{relative}"), &file, &expected)?;
                    receipt.path = relative;
                    files.push(receipt);
                }
                continue;
            }
            let temp = self.owner.new_stage()?;
            let copied = snapshot_store(
                self.owner.clone(),
                *store,
                temp,
                Arc::new(AtomicBool::new(false)),
            )?
            .wait_verified();
            match copied {
                Ok(copy) => {
                    let db = sqlite(Connection::open_with_flags(
                        copy.path(),
                        OpenFlags::SQLITE_OPEN_READ_ONLY,
                    ))?;
                    sqlite(db.execute_batch("PRAGMA query_only=ON; PRAGMA trusted_schema=OFF"))?;
                    if !super::inventory::qualify_snapshot(&db, *store)? {
                        issues.push(format!("UNSUPPORTED:{rel}"));
                    } else {
                        let mut receipt = self.output(
                            &format!("data/{rel}"),
                            &copy.file,
                            &copy.receipt.dbs[0].sha256,
                        )?;
                        receipt.path = (*rel).into();
                        files.push(receipt);
                        dbs.push(copy.receipt.dbs[0].clone());
                        continue;
                    }
                }
                Err(e) if ["CORRUPT", "UNSUPPORTED"].contains(&e.0) => {
                    issues.push(format!("{}:{rel}", e.0))
                }
                Err(e) => return Err(e),
            }
            // Required-store failures preserve the actual main AND available WAL/journal bytes privately.
            let indexes: Vec<_> = self
                .inputs
                .iter()
                .enumerate()
                .filter(|(_, i)| {
                    i.relative == *rel
                        || ["-wal", "-shm", "-journal"]
                            .iter()
                            .any(|s| i.relative == format!("{rel}{s}"))
                })
                .map(|(n, _)| n)
                .collect();
            for n in indexes {
                let i = &self.inputs[n];
                let file = io(i.file.try_clone())?;
                let rel = i.relative.clone();
                let hash = hash_handle(&file)?.0;
                let mut receipt = self.output(&format!("opaque/{rel}"), &file, &hash)?;
                receipt.path = rel;
                files.push(receipt);
            }
        }
        for n in 0..self.inputs.len() {
            let i = &self.inputs[n];
            if db_part(&i.relative) {
                continue;
            }
            let rel = i.relative.clone();
            let hash = i.hash.clone();
            let file = io(i.file.try_clone())?;
            let category = if registered_asset(&rel) {
                "data"
            } else {
                "opaque"
            };
            let mut receipt = self.output(&format!("{category}/{rel}"), &file, &hash)?;
            receipt.path = rel;
            files.push(receipt);
        }
        self.check_inputs()?;
        let receipt = ProfileCaptureReceipt {
            stage_directory: self
                .stage
                .as_ref()
                .unwrap()
                .directory
                .to_str().ok_or(StorageError("PATH_UNSAFE"))?
                .to_owned(),
            source_generation: self.owner.receipt().generation,
            files,
            dbs,
            issues,
        };
        if serde_json::to_vec(&receipt)
            .map_err(|_| StorageError("INVALID"))?
            .len()
            > 1024 * 1024
        {
            return Err(StorageError("INVALID"));
        }
        self.capture = Some(receipt.clone());
        Ok(receipt)
    }
    pub fn verify_capture(&self) -> Result<()> {
        self.check_inputs()?;
        if self.capture.is_none() || self.failed {
            return Err(StorageError("INVALID"));
        }
        for (path, file, hash) in &self.outputs {
            reject_links(path)?;
            if identity(&open(path, false, false)?)? != identity(file)?
                || hash_handle(file)?.0 != *hash
            {
                return Err(StorageError("CORRUPT"));
            }
        }
        Ok(())
    }
    /// Passive metadata bound to the same live fixture owner and the complete,
    /// still-verified snapshot; this is not an activation or rollback token.
    pub(crate) fn update_rollback_metadata(&self, owner: &ProfileLease) -> Result<(String, String)> {
        if self.owner.receipt() != owner.receipt() || !self.completed {
            return Err(StorageError("STALE_OWNER"));
        }
        self.verify_capture()?;
        let capture = self.capture.as_ref().ok_or(StorageError("INVALID"))?;
        if !capture.issues.is_empty() || capture.source_generation != owner.receipt().generation {
            return Err(StorageError("INVALID"));
        }
        let manifest = self.outputs.iter().find(|(path, _, _)| path.file_name().is_some_and(|n| n == "snapshot-manifest.json"))
            .ok_or(StorageError("INVALID"))?;
        Ok((capture.source_generation.clone(), manifest.2.clone()))
    }
    /// Reuse the existing source-authoritative inventory and journal reader
    /// under the same retained fixture lease; the result remains read-only.
    pub(crate) fn update_source_review(&self, owner: &ProfileLease) -> Result<super::review::MigrationReview> {
        self.update_rollback_metadata(owner)?;
        let stage = self.stage.as_ref().ok_or(StorageError("INVALID"))?;
        super::review::review_with_owner(stage.directory(), false, false, self.owner.clone())
    }
    pub fn complete(&mut self, manifest: &str) -> Result<String> {
        self.verify_capture()?;
        if self.completed
            || !self.capture.as_ref().unwrap().issues.is_empty()
            || manifest.len() > 1024 * 1024
        {
            return Err(StorageError("INVALID"));
        }
        let _: serde_json::Value =
            serde_json::from_str(manifest).map_err(|_| StorageError("INVALID"))?;
        let path = self
            .stage
            .as_ref()
            .unwrap()
            .directory
            .join("snapshot-manifest.json");
        let mut options = OpenOptions::new();
        options.read(true).write(true).create_new(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            options.share_mode(1);
        }
        let mut file = io(options.open(&path))?;
        // Once create_new succeeds, even a failed write can leave a partial
        // manifest. Fence this host and retain the exact handle on every
        // subsequent failure. Never delete by path or permit a blind retry.
        let hash = digest(manifest.as_bytes());
        let confirmed = (|| {
            write_manifest_bytes(&mut file, manifest.as_bytes())?;
            let readonly = open(&path, false, false)?;
            if identity(&readonly)? != identity(&file)? || hash_handle(&readonly)?.0 != hash {
                return Err(StorageError("CONFLICT"));
            }
            Ok(readonly)
        })();
        let readonly = match confirmed {
            Ok(readonly) => readonly,
            Err(_) => {
                self.failed = true;
                self.failed_manifest = Some(file);
                return Err(StorageError("UNKNOWN"));
            }
        };
        drop(file);
        self.outputs.push((path, readonly, hash.clone()));
        self.completed = true;
        Ok(hash)
    }
}

#[cfg(test)]
mod manifest_write_tests {
    use super::*;

    struct FaultSink {
        remaining: usize,
        sync_fails: bool,
        synced: bool,
    }
    impl std::io::Write for FaultSink {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            if self.remaining == 0 {
                return Err(std::io::Error::other("injected write failure"));
            }
            let count = bytes.len().min(self.remaining);
            self.remaining -= count;
            Ok(count)
        }
        fn flush(&mut self) -> std::io::Result<()> { Ok(()) }
    }
    impl ManifestSink for FaultSink {
        fn sync_manifest(&mut self) -> std::io::Result<()> {
            self.synced = true;
            if self.sync_fails { Err(std::io::Error::other("injected sync failure")) }
            else { Ok(()) }
        }
    }

    #[test]
    fn manifest_partial_write_and_sync_failure_require_uncertain_publication() {
        let mut partial = FaultSink { remaining: 2, sync_fails: false, synced: false };
        assert!(write_manifest_bytes(&mut partial, b"manifest").is_err());
        assert!(!partial.synced);
        let mut sync = FaultSink { remaining: 8, sync_fails: true, synced: false };
        assert!(write_manifest_bytes(&mut sync, b"manifest").is_err());
        assert!(sync.synced);
        let mut success = FaultSink { remaining: 8, sync_fails: false, synced: false };
        assert!(write_manifest_bytes(&mut success, b"manifest").is_ok());
        assert!(success.synced);
    }
}
