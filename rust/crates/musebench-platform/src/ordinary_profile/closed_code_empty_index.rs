use super::*;
use rusqlite::config::DbConfig;

const WAL: &str = "musebench.sqlite-wal";
const INDEX: &str = "musebench.sqlite-shm";

struct EmptyIndex {
    wal: File,
    index: File,
}
impl EmptyIndex {
    fn open(roots: &OrdinarySourceRoots, share: u32) -> Result<Self> {
        let directory = &roots.handles.directories[0].file;
        let open = |name| -> Result<File> {
            let file = nt_open_shared(Some(directory), name, false, true, Some(share))
                .map_err(|_| Unsupported)?;
            check_regular(&file, file_identity(&file)?)?;
            Ok(file)
        };
        let held = Self {
            wal: open(WAL)?,
            index: open(INDEX)?,
        };
        held.check()?;
        Ok(held)
    }
    fn check(&self) -> Result<()> {
        if self.wal.metadata().map_err(|_| Unsupported)?.len() != 0
            || self.index.metadata().map_err(|_| Unsupported)?.len() != 32768
        {
            return Err(Unsupported);
        }
        // The sole admitted format is the pristine first 32-KiB WAL-index
        // page SQLite writes when a read-only client opens a closed WAL DB.
        // It has two checksummed headers, zero frames, and no mapped pages.
        let mut expected = [0u8; 32768];
        expected[..4].copy_from_slice(&3_007_000u32.to_le_bytes());
        expected[12] = 1;
        let (mut a, mut b) = (0u32, 0u32);
        for word in expected[..40].chunks_exact(8) {
            a = a
                .wrapping_add(u32::from_le_bytes(word[..4].try_into().unwrap()))
                .wrapping_add(b);
            b = b
                .wrapping_add(u32::from_le_bytes(word[4..].try_into().unwrap()))
                .wrapping_add(a);
        }
        expected[40..44].copy_from_slice(&a.to_le_bytes());
        expected[44..48].copy_from_slice(&b.to_le_bytes());
        expected.copy_within(..48, 48);
        expected[104..120].fill(255); // four unused reader marks
        let mut actual = [0u8; 32768];
        if self
            .index
            .seek_read(&mut actual, 0)
            .map_err(|_| Unsupported)?
            != actual.len()
            || actual != expected
        {
            return Err(Unsupported);
        }
        Ok(())
    }
    fn identities(&self) -> Result<(Identity, Identity)> {
        Ok((file_identity(&self.wal)?, file_identity(&self.index)?))
    }
}
fn no_journal(roots: &OrdinarySourceRoots) -> Result<()> {
    if !matches!(
        open_relative(
            &roots.handles.directories[0].file,
            "musebench.sqlite-journal",
            false,
            true
        ),
        Err(ProfileError::MissingEntry)
    ) {
        return Err(Unsupported);
    }
    Ok(())
}
pub(super) fn prepare_closed(roots: &OrdinarySourceRoots, deadline: Instant) -> Result<()> {
    if roots.work_controller.is_some() {return clean(roots)}
    if clean(roots).is_ok() {
        return Ok(());
    }
    roots.revalidate()?;
    crate::storage::verify_migration_profile_ready(roots).map_err(|_| Unsupported)?;
    no_journal(roots)?;
    let first = EmptyIndex::open(roots, 1)?;
    let exclusive = database_file(roots, 0).map_err(|_| Unsupported)?;
    let identity = file_identity(&exclusive)?;
    let stamp = database_stamp(&exclusive)?;
    drop(exclusive);

    // Hold deny-write/delete handles while qualifying the canonical schema.
    // An immutable reader may bypass recovery only with a proven empty WAL.
    let review = database_file(roots, 1)?;
    check_regular(&review, identity)?;
    if database_stamp(&review)? != stamp {
        return Err(Stale);
    }
    let mut db = immutable_connection(&review)?;
    db.progress_handler(1000, Some(move || Instant::now() >= deadline))?;
    current_schema(&db)?;
    db.close().map_err(|_| Unsupported)?;
    let file = database_file(roots, 3)?;
    let held = EmptyIndex::open(roots, 3)?;
    if held.identities()? != first.identities()? || file_identity(&file)? != identity {
        return Err(Stale);
    }
    drop((review, first));
    let mut db = Connection::open_with_flags(
        normalized_path(&file, 0)?,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    db.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)?;
    db.busy_timeout(Duration::ZERO)?;
    db.progress_handler(1000, Some(move || Instant::now() >= deadline))?;
    // Open the real WAL index before switching to exclusive mode. Starting
    // in exclusive mode would bypass the shared index and leave an orphan.
    db.execute_batch("PRAGMA trusted_schema=OFF;SELECT rootpage FROM sqlite_schema LIMIT 1;PRAGMA locking_mode=EXCLUSIVE;BEGIN EXCLUSIVE")?;
    no_journal(roots)?;
    held.check()?;
    if database_stamp(&file)? != stamp || Instant::now() >= deadline {
        return Err(Stale);
    }
    roots.revalidate()?;
    crate::storage::verify_migration_profile_ready(roots).map_err(|_| Unsupported)?;
    db.execute_batch("COMMIT")?;
    // Exclusive locking mode keeps the SQLite lock through close. Its VFS
    // owns both sidecars. Only SQLite can retire them via normal last-close.
    drop(held);
    db.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, false)?;
    db.close().map_err(|_| Unsupported)?;
    check_regular(&database_file(roots, 1)?, identity)?;
    clean(roots)
}
