use super::*;
use rusqlite::config::DbConfig;

mod frames {
    include!("closed_project_check_wal_frames.rs");
}

const WAL: &str = "musebench.sqlite-wal";
const INDEX: &str = "musebench.sqlite-shm";
struct Held {
    main: File,
    wal: File,
    index: File,
}
impl Held {
    fn open(roots: &OrdinarySourceRoots, sharing: u32) -> Result<Self> {
        let dir = roots.controller_directory();
        if !matches!(
            open_relative(dir, "musebench.sqlite-journal", false, true),
            Err(ProfileError::MissingEntry)
        ) {
            return Err(Unsupported);
        }
        let side = |name| -> Result<File> {
            let f = nt_open_shared(Some(dir), name, false, true, Some(sharing))?;
            check_regular(&f, file_identity(&f)?)?;
            Ok(f)
        };
        let held = Self {
            main: database_file(roots, sharing)?,
            wal: side(WAL)?,
            index: side(INDEX)?,
        };
        let wal_bytes = held.wal.metadata().map_err(|_| Unsupported)?.len();
        let index_bytes = held.index.metadata().map_err(|_| Unsupported)?.len();
        if !(33..=32 * 1024 * 1024).contains(&wal_bytes)
            || !(32768..=1024 * 1024).contains(&index_bytes)
            || index_bytes % 32768 != 0
        {
            return Err(Unsupported);
        }
        let mut header = [0; 12];
        if held
            .wal
            .seek_read(&mut header, 0)
            .map_err(|_| Unsupported)?
            != header.len()
            || !matches!(
                u32::from_be_bytes(header[..4].try_into().unwrap()),
                0x377f0682 | 0x377f0683
            )
            || u32::from_be_bytes(header[4..8].try_into().unwrap()) != 3_007_000
        {
            return Err(Unsupported);
        }
        Ok(held)
    }
    fn identity(&self) -> Result<(Identity, Identity, Identity)> {
        Ok((
            file_identity(&self.main)?,
            file_identity(&self.wal)?,
            file_identity(&self.index)?,
        ))
    }
    fn digest(&self, deadline: Instant) -> Result<[u8; 32]> {
        let len = self.wal.metadata().map_err(|_| Unsupported)?.len();
        let mut buf = [0u8; 64 * 1024];
        let mut offset = 0;
        let mut hash = Sha256::new();
        while offset < len {
            if Instant::now() >= deadline {
                return Err(Stale);
            }
            let n =
                usize::try_from((len - offset).min(buf.len() as u64)).map_err(|_| Unsupported)?;
            if self
                .wal
                .seek_read(&mut buf[..n], offset)
                .map_err(|_| Unsupported)?
                != n
            {
                return Err(Stale);
            }
            hash.update(&buf[..n]);
            offset += n as u64;
        }
        Ok(hash.finalize().into())
    }
}

// Qualify the existing main image *and* SQLite's real committed view. An
// immutable read of the main image alone is never sufficient for recovery.
fn binding(db: &Connection, project: &str, task: &str) -> Result<(Value, String)> {
    let source = selected_check(db, project, task)?;
    Ok((
        source.task["check"]["nativeCheckOwner"].clone(),
        source.root,
    ))
}

pub(super) fn checkpoint(
    roots: &OrdinarySourceRoots,
    project: &str,
    task: &str,
    deadline: Instant,
) -> Result<()> {
    if roots.work_controller.is_some() {
        return Err(Unsupported);
    }
    let _exclusive = exec_turn::offline_slot(roots)?;
    chat_transactions::guard_commit(roots, deadline, || {
        let _writer = roots.controller_access().write(deadline)?;
        roots.revalidate()?;
        no_pending_session_open(roots)?;
        crate::storage::verify_migration_profile_ready(roots).map_err(|_| Stale)?;
        // Prove that no external SQLite reader or writer still holds the main,
        // WAL or SHM. Then pin their identities throughout SQLite's own recovery.
        let alone = Held::open(roots, 0)?;
        frames::committed_prefix(&alone, deadline)?;
        let identities = alone.identity()?;
        let stamp = database_stamp(&alone.main)?;
        let epoch = roots.controller_epoch().load(Ordering::Acquire);
        let digest = alone.digest(deadline)?;
        drop(alone);
        let held = Held::open(roots, 3)?;
        if held.identity()? != identities
            || database_stamp(&held.main)? != stamp
            || held.digest(deadline)? != digest
        {
            return Err(Stale);
        }
        let mut baseline = immutable_connection(&held.main)?;
        baseline.progress_handler(1000, Some(move || Instant::now() >= deadline))?;
        baseline.execute_batch("PRAGMA trusted_schema=OFF;PRAGMA query_only=ON;BEGIN")?;
        let prior = binding(&baseline, project, task)?;
        baseline.close().map_err(|_| Unsupported)?;
        let workspace = roots.hold_project_workspace(&prior.1)?;
        let mut db = Connection::open_with_flags(
            normalized_path(&held.main, 0)?,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        db.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)?;
        db.busy_timeout(Duration::ZERO)?;
        db.progress_handler(1000, Some(move || Instant::now() >= deadline))?;
        db.execute_batch("PRAGMA trusted_schema=OFF;PRAGMA synchronous=FULL;SELECT rootpage FROM sqlite_schema LIMIT 1;PRAGMA locking_mode=EXCLUSIVE;BEGIN EXCLUSIVE")?;
        if binding(&db, project, task)? != prior
            || database_stamp(&held.main)? != stamp
            || held.digest(deadline)? != digest
            || Held::open(roots, 3)?.identity()? != identities
        {
            return Err(Stale);
        }
        frames::committed_prefix(&held, deadline)?;
        roots.check_project_workspace(&workspace)?;
        roots.revalidate()?;
        crate::storage::verify_migration_profile_ready(roots).map_err(|_| Stale)?;
        db.execute_batch("COMMIT")?;
        roots
            .controller_epoch()
            .compare_exchange(
                epoch,
                epoch.checked_add(1).ok_or(Unsupported)?,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .map_err(|_| Stale)?;
        let (busy, frames, applied): (i64, i64, i64) =
            db.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            }).map_err(|_| Unknown)?;
        if (busy, frames, applied) != (0, 0, 0) {
            return Err(Unknown);
        }
        let main = held.main;
        drop((held.wal, held.index));
        // Once checkpointing has started, a failure cannot establish whether
        // SQLite changed the database or sidecars. Require a fresh review.
        db.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, false).map_err(|_| Unknown)?;
        db.close().map_err(|_| Unknown)?;
        check_regular(&main, identities.0).map_err(|_| Unknown)?;
        clean(roots).map_err(|_| Unknown)?;
        Ok(())
    })
}
