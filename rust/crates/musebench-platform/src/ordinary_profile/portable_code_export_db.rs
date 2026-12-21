use super::*;
use super::super::ordinary_history_find::ReadError;
use rusqlite::{backup::{Backup, StepResult}, Connection};
use std::{collections::BTreeMap, time::Instant};

const MAX_DATABASE_BYTES: i64 = 32 * 1024 * 1024;

pub(super) struct CodeDatabase {
    pub(super) bytes: Vec<u8>,
    pub(super) external_roots: Vec<String>,
    pub(super) references: BTreeMap<String, Option<u64>>,
    roots: OrdinarySourceRoots,
    source: File,
    identity: Identity,
}

impl CodeDatabase {
    pub(super) fn revalidate(&self) -> Result<(), ProfileError> {
        self.roots.revalidate()?;
        check_regular(&self.source, self.identity)?;
        let directory = &self.roots.handles.directories[0].file;
        check_regular(&open_relative(directory, "musebench.sqlite", false, true)?, self.identity)
    }
}

pub(super) fn capture(roots: &OrdinarySourceRoots, deadline: Instant) -> Result<CodeDatabase, ProfileError> {
    roots.revalidate()?;
    let directory = &roots.handles.directories[0].file;
    // The regular canonical DB remains pinned while the result is reviewed
    // and published. Native reader admission handles live WAL or cold mode.
    let source = open_relative(directory, "musebench.sqlite", false, true)?;
    let identity = file_identity(&source)?;
    check_regular(&source, identity)?;
    let image = roots.with_bootstrap_db(deadline, |db| {
        let pages: i64 = db.query_row("PRAGMA page_count", [], |row| row.get(0))?;
        let size: i64 = db.query_row("PRAGMA page_size", [], |row| row.get(0))?;
        if pages <= 0 || size <= 0 || pages.checked_mul(size).is_none_or(|size| size > MAX_DATABASE_BYTES)
            || Instant::now() >= deadline {
            return Err(ReadError::Compatibility);
        }
        let mut copy = Connection::open_in_memory()?;
        {
            let backup = Backup::new(db, &mut copy)?;
            loop {
                if Instant::now() >= deadline { return Err(ReadError::Stale); }
                match backup.step(64)? {
                    StepResult::Done => break,
                    StepResult::More => {},
                    _ => return Err(ReadError::Compatibility),
                }
            }
        }
        copy.progress_handler(2000, Some(move || Instant::now() >= deadline))?;
        crate::storage::local_migration_code::portable_code_source::sanitize(&mut copy, deadline)
            .map_err(|_| ReadError::Compatibility)
    })?.ok_or(ProfileError::InvalidRequest)?;
    let database = CodeDatabase {
        bytes: image.bytes, external_roots: image.external_roots,
        references: image.references, roots: roots.clone(), source, identity,
    };
    database.revalidate()?;
    Ok(database)
}
