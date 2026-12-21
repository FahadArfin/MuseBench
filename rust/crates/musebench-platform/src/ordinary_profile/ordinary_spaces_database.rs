use super::*;
use rusqlite::{Connection, OpenFlags};
use std::time::{Duration, Instant};

const BAD: ProfileError = ProfileError::IdentityChanged;
const SETUPS: &str = "CREATE TABLE owner_setups(space_id TEXT PRIMARY KEY REFERENCES spaces(id),member_id TEXT NOT NULL UNIQUE REFERENCES members(id),secret_hash TEXT NOT NULL UNIQUE,expires_at TEXT NOT NULL,used_at TEXT)";
const INDEXES: &[(&str, &str)] = &[
    (
        "members_space",
        "CREATE INDEX members_space ON members(space_id)",
    ),
    (
        "invites_space",
        "CREATE INDEX invites_space ON invites(space_id)",
    ),
    ("pages_space", "CREATE INDEX pages_space ON pages(space_id)"),
    (
        "comments_page",
        "CREATE INDEX comments_page ON comments(page_id)",
    ),
];

fn schema(db: &Connection) -> Result<(), ProfileError> {
    let mut list = db
        .prepare("SELECT name, sql FROM sqlite_schema WHERE name NOT LIKE 'sqlite\\_%' ESCAPE '\\'")
        .map_err(|_| BAD)?;
    let mut actual = list.query([]).map_err(|_| BAD)?;
    let expected: Vec<(&str, &str)> = snapshot::TABLES
        .iter()
        .copied()
        .chain([("owner_setups", SETUPS)])
        .chain(INDEXES.iter().copied())
        .collect();
    let mut count = 0;
    while let Some(row) = actual.next().map_err(|_| BAD)? {
        let name: String = row.get(0).map_err(|_| BAD)?;
        let sql: String = row.get(1).map_err(|_| BAD)?;
        if !expected.iter().any(|(n, ddl)| *n == name && *ddl == sql) {
            return Err(BAD);
        }
        count += 1;
    }
    if count != expected.len() {
        return Err(BAD);
    }
    Ok(())
}

impl OrdinarySpacesOwner {
    pub(super) fn open_existing_for_hub(roots: OrdinarySourceRoots) -> Result<Self, ProfileError> {
        Self::open_scoped(roots, false)
    }
    fn check_hub_sidecars(&self) -> Result<(), ProfileError> {
        for leaf in [
            "spaces.sqlite-wal",
            "spaces.sqlite-shm",
            "spaces.sqlite-journal",
        ] {
            match open_relative(&self.hub.file, leaf, false, true) {
                Ok(file) => {
                    check_regular(&file, file_identity(&file)?)?;
                    if file.metadata().map_err(|_| BAD)?.len() > 64 * 1024 * 1024 {
                        return Err(BAD);
                    }
                }
                Err(ProfileError::MissingEntry) => (),
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }
    pub(super) fn with_hub_database<T>(
        &self,
        deadline: Instant,
        run: impl FnOnce(&mut Connection) -> Result<T, ProfileError>,
    ) -> Result<T, ProfileError> {
        self.checked_database(false, deadline, |db, _| run(db))
    }

    /// The retained main-file handle denies rename/replacement while SQLite owns
    /// the transaction. A closed writer leaves the original checkpointed WAL DB.
    pub(super) fn checked_database<T>(
        &self,
        initialize: bool,
        deadline: Instant,
        run: impl FnOnce(&mut Connection, &File) -> Result<T, ProfileError>,
    ) -> Result<T, ProfileError> {
        self.revalidate()?;
        self.check_hub_sidecars()?;
        let file = nt_open_shared(Some(&self.hub.file), "spaces.sqlite", false, true, Some(3))?;
        let identity = file_identity(&file)?;
        check_regular(&file, identity)?;
        let size = file.metadata().map_err(|_| BAD)?.len();
        if size > 64 * 1024 * 1024 || size == 0 && !initialize || Instant::now() >= deadline {
            return Err(BAD);
        }
        let mut db = Connection::open_with_flags(
            normalized_path(&file, 0)?,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(|_| BAD)?;
        db.progress_handler(1000, Some(move || Instant::now() >= deadline)).map_err(|_| BAD)?;
        db.busy_timeout(
            deadline
                .saturating_duration_since(Instant::now())
                .min(Duration::from_secs(2)),
        )
        .map_err(|_| BAD)?;
        db.execute_batch(
            "PRAGMA trusted_schema=OFF; PRAGMA synchronous=FULL; PRAGMA foreign_keys=ON",
        )
        .map_err(|_| BAD)?;
        if size == 0 {
            db.execute_batch("PRAGMA journal_mode=WAL")
                .map_err(|_| BAD)?;
            let tx = db
                .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
                .map_err(|_| BAD)?;
            for &(_, ddl) in snapshot::TABLES
                .iter()
                .chain([("owner_setups", SETUPS)].iter())
                .chain(INDEXES.iter())
            {
                tx.execute_batch(ddl).map_err(|_| BAD)?;
            }
            tx.commit().map_err(|_| BAD)?;
        }
        let mode: String = db
            .query_row("PRAGMA journal_mode", [], |r| r.get(0))
            .map_err(|_| BAD)?;
        if mode != "wal" {
            return Err(BAD);
        }
        schema(&db)?;
        let result = run(&mut db, &file)?;
        db.close().map_err(|_| BAD)?;
        check_regular(
            &open_relative(&self.hub.file, "spaces.sqlite", false, true)?,
            identity,
        )?;
        self.check_hub_sidecars()?;
        self.revalidate()?;
        Ok(result)
    }
}
