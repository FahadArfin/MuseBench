//! One worker owns every SQLite connection. Public operations are closed typed commands.
use super::{
    inventory::{inventory, page, require_writer, sql},
    lease::{identity, io, nonce, open, Result, StorageError},
    snapshot::{OwnedStagePath, VerifiedSnapshot},
    OwnerReceipt, ProfileLease,
};
use musebench_core::storage::{
    BoundCursor, ControllerTable, SchemaInventory, TablePage, MAX_PAGE_ROWS, MAX_RESPONSE_BYTES,
};
use rusqlite::{
    backup::{Backup, StepResult},
    Connection, OpenFlags, OptionalExtension,
};
use serde::Serialize;
use std::{
    collections::HashMap,
    fs::{File, OpenOptions},
    path::{Path, PathBuf},
    sync::{mpsc, Arc},
    thread,
    time::{Duration, Instant},
};

pub struct DraftKey(String);
impl DraftKey {
    pub fn new(value: String) -> Result<Self> {
        if value.is_empty() || value.len() > 1024 || value.contains('\0') {
            Err(StorageError("INVALID"))
        } else {
            Ok(Self(value))
        }
    }
}
pub enum ExpectedDraftBytes {
    Absent,
    Present(String),
}
pub struct RawJson(String);
impl RawJson {
    pub fn new(value: String) -> Result<Self> {
        if value.len() > MAX_RESPONSE_BYTES
            || serde_json::from_str::<serde_json::Value>(&value).is_err()
        {
            Err(StorageError("INVALID"))
        } else {
            Ok(Self(value))
        }
    }
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DraftWriteReceipt {
    pub changed: bool,
    pub committed: bool,
}
type Reply<T> = mpsc::SyncSender<Result<T>>;
enum Command {
    Inspect(Reply<SchemaInventory>),
    Page(ControllerTable, Option<BoundCursor>, u16, Reply<TablePage>),
    Draft(
        DraftKey,
        ExpectedDraftBytes,
        Option<RawJson>,
        Reply<DraftWriteReceipt>,
    ),
    Begin(Reply<()>),
    Commit(Reply<()>),
    Rollback(Reply<()>),
    Close(Reply<OwnerReceipt>),
}
pub struct StoreSession {
    sender: mpsc::Sender<Command>,
    worker: Option<thread::JoinHandle<()>>,
    path: PathBuf,
}
impl StoreSession {
    pub fn open_fixture(
        snapshot: VerifiedSnapshot,
        lease: Arc<ProfileLease>,
        expected_ddl: String,
    ) -> Result<Self> {
        Self::start(snapshot, lease, Some(expected_ddl))
    }
    pub fn open_fixture_read(snapshot: VerifiedSnapshot, lease: Arc<ProfileLease>) -> Result<Self> {
        Self::start(snapshot, lease, None)
    }
    fn start(
        snapshot: VerifiedSnapshot,
        lease: Arc<ProfileLease>,
        expected: Option<String>,
    ) -> Result<Self> {
        if !Arc::ptr_eq(&snapshot.owner, &lease) {
            return Err(StorageError("STALE_OWNER"));
        }
        drop(lease);
        let (sender, receiver) = mpsc::channel();
        let (ready, opened) = mpsc::sync_channel(1);
        let worker = thread::Builder::new()
            .name("storage-owned-session".into())
            .spawn(move || match State::open(snapshot, expected) {
                Ok(mut state) => {
                    if ready.send(Ok(state.path.clone())).is_err() {
                        return;
                    }
                    while let Ok(command) = receiver.recv() {
                        match command {
                            Command::Inspect(reply) => {
                                let _ =
                                    reply.send(state.verify().and_then(|_| inventory(&state.db)));
                            }
                            Command::Page(table, cursor, limit, reply) => {
                                let _ = reply.send(state.read(table, cursor, limit));
                            }
                            Command::Draft(key, expected, value, reply) => {
                                let _ = reply.send(state.write(key, expected, value));
                            }
                            Command::Begin(reply) => {
                                let _ = reply.send(state.transaction(Transaction::Begin));
                            }
                            Command::Commit(reply) => {
                                let _ = reply.send(state.transaction(Transaction::Commit));
                            }
                            Command::Rollback(reply) => {
                                let _ = reply.send(state.transaction(Transaction::Rollback));
                            }
                            Command::Close(reply) => {
                                let _ = reply.send(state.close());
                                return;
                            }
                        }
                    }
                }
                Err(error) => {
                    let _ = ready.send(Err(error));
                }
            })
            .map_err(|_| StorageError("IO"))?;
        match opened.recv().map_err(|_| StorageError("UNKNOWN"))? {
            Ok(path) => Ok(Self {
                sender,
                worker: Some(worker),
                path,
            }),
            Err(error) => {
                worker.join().map_err(|_| StorageError("UNKNOWN"))?;
                Err(error)
            }
        }
    }
    /// Diagnostic fixture path only; it cannot be submitted as native authority.
    pub fn owned_path(&self) -> &Path {
        &self.path
    }
    fn request<T>(&self, make: impl FnOnce(Reply<T>) -> Command) -> Result<T> {
        let (tx, rx) = mpsc::sync_channel(1);
        self.sender
            .send(make(tx))
            .map_err(|_| StorageError("STALE_OWNER"))?;
        rx.recv().map_err(|_| StorageError("UNKNOWN"))?
    }
    pub fn begin_fixture_transaction(&mut self) -> Result<()> {
        self.request(Command::Begin)
    }
    pub fn commit_fixture_transaction(&mut self) -> Result<()> {
        self.request(Command::Commit)
    }
    pub fn rollback_fixture_transaction(&mut self) -> Result<()> {
        self.request(Command::Rollback)
    }
    fn finish(&mut self) -> Result<OwnerReceipt> {
        let result = self.request(Command::Close);
        if let Some(worker) = self.worker.take() {
            worker.join().map_err(|_| StorageError("UNKNOWN"))?;
        }
        result
    }
    pub fn close(mut self) -> Result<OwnerReceipt> {
        self.finish()
    }
}
impl Drop for StoreSession {
    fn drop(&mut self) {
        if self.worker.is_some() {
            let _ = self.finish();
        }
    }
}
pub fn inspect_owned_store(session: &StoreSession) -> Result<SchemaInventory> {
    session.request(Command::Inspect)
}
pub fn read_table_page(
    session: &StoreSession,
    table: ControllerTable,
    cursor: Option<BoundCursor>,
    limit: u16,
) -> Result<TablePage> {
    session.request(|reply| Command::Page(table, cursor, limit, reply))
}
pub fn write_fixture_draft(
    session: &mut StoreSession,
    key: DraftKey,
    expected: ExpectedDraftBytes,
    value: Option<RawJson>,
) -> Result<DraftWriteReceipt> {
    session.request(|reply| Command::Draft(key, expected, value, reply))
}

struct Cursor {
    table: ControllerTable,
    offset: i64,
    ddl: String,
    version: i64,
}
struct State {
    db: Connection,
    snapshot: VerifiedSnapshot,
    stage: OwnedStagePath,
    file: File,
    path: PathBuf,
    expected: Option<String>,
    cursors: HashMap<String, Cursor>,
    outer: bool,
    poisoned: bool,
}
enum Transaction {
    Begin,
    Commit,
    Rollback,
}
impl State {
    fn open(snapshot: VerifiedSnapshot, expected: Option<String>) -> Result<Self> {
        snapshot.verify()?;
        let source = sql(Connection::open_with_flags(
            snapshot.path(),
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        ))?;
        sql(source.execute_batch("PRAGMA query_only=ON;PRAGMA trusted_schema=OFF;BEGIN"))?;
        let initial = inventory(&source)?;
        if let Some(expected) = &expected {
            require_writer(&initial, expected)?;
        }
        let stage = snapshot.owner.new_stage()?;
        let path = stage.directory().join("musebench.sqlite");
        let mut options = OpenOptions::new();
        options.read(true).write(true).create_new(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            options.share_mode(3);
        }
        let file = io(options.open(&path))?;
        let mut db = sql(Connection::open_with_flags(
            &path,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        ))?;
        sql(db.busy_timeout(Duration::from_millis(200)))?;
        {
            let backup = sql(Backup::new(&source, &mut db))?;
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                match sql(backup.step(64))? {
                    StepResult::Done => break,
                    StepResult::More => {}
                    StepResult::Busy | StepResult::Locked => return Err(StorageError("BUSY")),
                    _ => return Err(StorageError("UNKNOWN")),
                };
                if Instant::now() > deadline {
                    return Err(StorageError("BUSY"));
                }
            }
        }
        sql(source.close().map_err(|(_, e)| e))?;
        let integrity: String = sql(db.query_row("PRAGMA integrity_check", [], |r| r.get(0)))?;
        if integrity != "ok" || inventory(&db)?.ddl_fingerprint != initial.ddl_fingerprint {
            return Err(StorageError("CORRUPT"));
        }
        // Acquire and retain SQLite ownership before exposing the new stage path.
        // Cooperative JS clients receive BUSY until this worker closes the DB.
        sql(db.execute_batch("PRAGMA trusted_schema=OFF;PRAGMA secure_delete=ON;PRAGMA locking_mode=EXCLUSIVE;BEGIN EXCLUSIVE;COMMIT"))?;
        if expected.is_none() {
            sql(db.execute_batch("PRAGMA query_only=ON"))?;
        }
        let state = Self {
            db,
            snapshot,
            stage,
            file,
            path,
            expected,
            cursors: HashMap::new(),
            outer: false,
            poisoned: false,
        };
        state.verify()?;
        Ok(state)
    }
    fn verify(&self) -> Result<()> {
        if self.poisoned {
            return Err(StorageError("UNKNOWN"));
        }
        self.stage.verify(&self.snapshot.owner)?;
        if identity(&open(&self.path, false, false)?)? != identity(&self.file)? {
            return Err(StorageError("STALE_OWNER"));
        }
        Ok(())
    }
    fn write_allowed(&self) -> Result<()> {
        self.verify()?;
        require_writer(
            &inventory(&self.db)?,
            self.expected
                .as_deref()
                .ok_or(StorageError("UNSUPPORTED"))?,
        )
    }
    fn read(
        &mut self,
        table: ControllerTable,
        cursor: Option<BoundCursor>,
        limit: u16,
    ) -> Result<TablePage> {
        self.verify()?;
        if limit == 0 || usize::from(limit) > MAX_PAGE_ROWS {
            return Err(StorageError("INVALID"));
        }
        let ddl = inventory(&self.db)?.ddl_fingerprint;
        let version: i64 = sql(self.db.query_row("PRAGMA data_version", [], |r| r.get(0)))?;
        let offset = if let Some(cursor) = cursor {
            let bound = self
                .cursors
                .get(cursor.as_str())
                .ok_or(StorageError("STALE_OWNER"))?;
            if bound.table != table {
                return Err(StorageError("INVALID"));
            }
            if bound.ddl != ddl || bound.version != version {
                return Err(StorageError("STALE_OWNER"));
            }
            bound.offset
        } else {
            0
        };
        let (rows, more) = page(&self.db, table, offset, limit)?;
        let next_cursor = if more {
            if self.cursors.len() >= 4096 {
                self.cursors.clear();
            }
            let token = nonce();
            self.cursors.insert(
                token.clone(),
                Cursor {
                    table,
                    offset: offset + rows.len() as i64,
                    ddl,
                    version,
                },
            );
            Some(BoundCursor::try_from(token).map_err(|_| StorageError("INVALID"))?)
        } else {
            None
        };
        Ok(TablePage { rows, next_cursor })
    }
    fn transaction(&mut self, operation: Transaction) -> Result<()> {
        self.write_allowed()?;
        match operation {
            Transaction::Begin if !self.outer => {
                sql(self.db.execute_batch("BEGIN IMMEDIATE"))?;
                self.outer = true;
            }
            Transaction::Commit if self.outer => {
                if self.db.execute_batch("COMMIT").is_err() {
                    self.poisoned = true;
                    return Err(StorageError("UNKNOWN"));
                }
                self.outer = false;
            }
            Transaction::Rollback if self.outer => {
                if self.db.execute_batch("ROLLBACK").is_err() {
                    self.poisoned = true;
                    return Err(StorageError("UNKNOWN"));
                }
                self.outer = false;
            }
            _ => return Err(StorageError("INVALID")),
        }
        self.cursors.clear();
        Ok(())
    }
    fn write(
        &mut self,
        key: DraftKey,
        expected: ExpectedDraftBytes,
        value: Option<RawJson>,
    ) -> Result<DraftWriteReceipt> {
        self.write_allowed()?;
        if matches!(&expected,ExpectedDraftBytes::Present(s) if s.len()>MAX_RESPONSE_BYTES) {
            return Err(StorageError("INVALID"));
        }
        sql(self.db.execute_batch("SAVEPOINT musebench_code_drafts"))?;
        let result = (|| {
            let bytes: Option<i64> = sql(self
                .db
                .query_row(
                    "SELECT length(CAST(json AS BLOB)) FROM code_drafts WHERE draft_key=?",
                    [&key.0],
                    |r| r.get(0),
                )
                .optional())?;
            if bytes.is_some_and(|bytes| bytes > MAX_RESPONSE_BYTES as i64) {
                return Err(StorageError("INVALID"));
            }
            let prior: Option<String> = sql(self
                .db
                .query_row(
                    "SELECT json FROM code_drafts WHERE draft_key=?",
                    [&key.0],
                    |r| r.get(0),
                )
                .optional())?;
            let expected = match expected {
                ExpectedDraftBytes::Absent => None,
                ExpectedDraftBytes::Present(s) => Some(s),
            };
            if prior != expected {
                return Err(StorageError("CONFLICT"));
            }
            let next = value.map(|v| v.0);
            let changed = prior != next;
            match next {
                Some(json) => {
                    sql(self.db.execute("INSERT INTO code_drafts(draft_key,json) VALUES(?,?) ON CONFLICT(draft_key) DO UPDATE SET json=excluded.json",rusqlite::params![key.0,json]))?;
                }
                None => {
                    sql(self
                        .db
                        .execute("DELETE FROM code_drafts WHERE draft_key=?", [key.0]))?;
                }
            }
            sql(self.db.execute_batch("RELEASE musebench_code_drafts"))?;
            Ok(DraftWriteReceipt {
                changed,
                committed: !self.outer,
            })
        })();
        self.cursors.clear();
        if result.is_err()
            && self
                .db
                .execute_batch("ROLLBACK TO musebench_code_drafts;RELEASE musebench_code_drafts")
                .is_err()
        {
            self.poisoned = true;
            return Err(StorageError("UNKNOWN"));
        }
        result
    }
    fn close(self) -> Result<OwnerReceipt> {
        let Self {
            db,
            snapshot,
            stage,
            file,
            ..
        } = self;
        let mut receipt = snapshot.owner.receipt();
        // Connection close rolls back an uncommitted outer transaction.
        sql(db.close().map_err(|(_, e)| e))?;
        io(file.sync_all())?;
        receipt.outcome = if Arc::strong_count(&snapshot.owner) == 1 {
            "released"
        } else {
            "held"
        };
        drop(file);
        drop(stage);
        drop(snapshot);
        Ok(receipt)
    }
}
