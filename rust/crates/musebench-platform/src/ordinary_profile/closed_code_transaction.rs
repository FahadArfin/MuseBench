mod closed_index {
    include!("closed_code_empty_index.rs");
}
use closed_index::prepare_closed;
fn immutable_connection(file: &File) -> Result<Connection> {
    let normalized = normalized_path(&file, 0)?;
    let uri = immutable_file_uri(&normalized)?;
    Ok(Connection::open_with_flags(
        uri.as_str(),
        OpenFlags::SQLITE_OPEN_URI
            | OpenFlags::SQLITE_OPEN_READ_ONLY
            | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?)
}
// SQLite URI authorities depend on build options. Accept only a witnessed
// absolute local drive path and require a lossless URL round trip. Extended
// UNC paths must never be reinterpreted as a relative local filename.
fn immutable_file_uri(normalized: &str) -> Result<url::Url> {
    let path = normalized.strip_prefix(r"\\?\").ok_or(Unsupported)?;
    let bytes = path.as_bytes();
    if bytes.len() < 3 || !bytes[0].is_ascii_alphabetic()
        || bytes[1] != b':' || bytes[2] != b'\\'
    {
        return Err(Unsupported);
    }
    let mut uri = url::Url::from_file_path(path).map_err(|_| Unsupported)?;
    if uri.host_str().is_some() || uri.to_file_path().map_err(|_| Unsupported)? != std::path::Path::new(path) {
        return Err(Unsupported);
    }
    uri.set_query(Some("mode=ro&immutable=1"));
    Ok(uri)
}

#[cfg(test)]
#[test]
fn immutable_uri_preserves_local_filename_and_rejects_unc() {
    let uri = immutable_file_uri(r"\\?\C:\fixture\a # % é.sqlite").unwrap();
    assert_eq!(uri.query(), Some("mode=ro&immutable=1"));
    assert_eq!(uri.to_file_path().unwrap(), std::path::Path::new(r"C:\fixture\a # % é.sqlite"));
    for path in [r"\\?\UNC\server\share\file.sqlite", r"\\?\relative.sqlite", r"C:\fixture\file.sqlite"] {
        assert!(immutable_file_uri(path).is_err());
    }
}

fn read_closed_db<T>(
    roots: &OrdinarySourceRoots,
    deadline: Instant,
    read: impl FnOnce(&Connection) -> Result<T>,
) -> Result<(Identity, DatabaseStamp, u64, T)> {
    let _reader = roots.controller_access().read(deadline)?;
    prepare_closed(roots, deadline)?;
    let file = database_file(roots, 1)?;
    clean(roots)?;
    let id = file_identity(&file)?;
    let mut db = immutable_connection(&file)?;
    db.progress_handler(1000, Some(move || Instant::now() >= deadline))?;
    db.execute_batch("PRAGMA trusted_schema=OFF;PRAGMA query_only=ON;BEGIN")?;
    let value = read(&db)?;
    db.close().map_err(|_| Unsupported)?;
    clean(roots)?;
    check_regular(&database_file(roots, 1)?, id)?;
    if Instant::now() >= deadline {
        return Err(Unsupported);
    }
    Ok((
        id,
        database_stamp(&file)?,
        roots.controller_epoch().load(Ordering::Acquire),
        value,
    ))
}
// Some reviewed operations deliberately carry a deny-write handle past the
// end of their SQL read (for example, a pending child command on the wire).
// Wait only for Windows sharing/locking contention, before SQLite or the
// caller's edit is entered. Keep the writer handle to exclude new such reads.
fn reserve_closed_writer(file: &File, expected: Identity, deadline: Instant) -> Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    let name = normalized_path(file, 0)?;
    loop {
        if Instant::now() >= deadline { return Err(Unsupported); }
        match std::fs::OpenOptions::new().read(true).write(true).share_mode(3)
            .custom_flags(0x0020_0000) // FILE_FLAG_OPEN_REPARSE_POINT
            .open(&name)
        {
            Ok(reserved) => {
                check_regular(&reserved, expected)?;
                return Ok(reserved);
            }
            Err(e) if matches!(e.raw_os_error(), Some(32 | 33)) => {
                std::thread::sleep(Duration::from_millis(3));
            }
            Err(_) => return Err(Unsupported),
        }
    }
}
fn rollback_failure(original: ColdComposerError, rollback: rusqlite::Result<()>) -> ColdComposerError {
    if rollback.is_ok() { original } else { Unknown }
}

#[cfg(test)]
#[test]
fn closed_transaction_reports_unknown_when_rollback_fails() {
    let mut db = Connection::open_in_memory().unwrap();
    db.execute_batch("CREATE TABLE sample(value TEXT)").unwrap();
    let tx = db.transaction().unwrap();
    tx.execute("INSERT INTO sample VALUES ('synthetic')", []).unwrap();
    assert_eq!(rollback_failure(Stale, tx.rollback()), Stale);
    assert_eq!(db.query_row("SELECT count(*) FROM sample", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
    assert_eq!(rollback_failure(Stale, Err(rusqlite::Error::InvalidQuery)), Unknown);
}
fn commit_closed<T>(
    roots: &OrdinarySourceRoots,
    expected_file: Identity,
    expected_stamp: &DatabaseStamp,
    expected_epoch: u64,
    deadline: Instant,
    edit: impl FnOnce(&Connection) -> Result<T>,
    check: impl FnOnce() -> Result<()>,
) -> Result<(T, u64)> {
    chat_transactions::guard_commit(roots,deadline,|| {
    let _writer = roots.controller_access().write(deadline)?;
    prepare_closed(roots, deadline)?;
    let file = database_file(roots, 3)?;
    check_regular(&file, expected_file)?;
    clean(roots)?;
    let _reservation = reserve_closed_writer(&file, expected_file, deadline)?;
    clean(roots)?;
    if database_stamp(&file)? != *expected_stamp
        || roots.controller_epoch().load(Ordering::Acquire) != expected_epoch {
        return Err(Stale);
    }
    let mut db = Connection::open_with_flags(
        normalized_path(&file, 0)?,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    if db.is_readonly(rusqlite::MAIN_DB)? { return Err(Unsupported); }
    db.progress_handler(1000, Some(move || Instant::now() >= deadline))?;
    db.busy_timeout(
        deadline
            .saturating_duration_since(Instant::now())
            .min(Duration::from_millis(250)),
    )?;
    db.execute_batch("PRAGMA trusted_schema=OFF;PRAGMA foreign_keys=ON;PRAGMA synchronous=FULL;PRAGMA secure_delete=ON")?;
    if db.query_row("PRAGMA journal_mode", [], |r| r.get::<_, String>(0))? != "wal" {
        return Err(Unsupported);
    }
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let dir = roots.controller_directory();
    let prepared: Result<(T, u64)> = (|| {
    match open_relative(dir, "musebench.sqlite-wal", false, true) {
        Ok(wal) => {
            check_regular(&wal, file_identity(&wal)?)?;
            if wal.metadata().map_err(|_| Unsupported)?.len() > 32 {
                return Err(Stale);
            }
        }
        Err(ProfileError::MissingEntry) => {}
        Err(error) => return Err(error.into()),
    }
    if roots.controller_epoch().load(Ordering::Acquire) != expected_epoch
        || &database_stamp(&file)? != expected_stamp
    {
        return Err(Stale);
    }
    let after = edit(&tx)?;
    check()?;
    crate::storage::verify_migration_profile_ready(roots).map_err(|_| Stale)?;
    check_regular(
        &open_relative(dir, "musebench.sqlite", false, true)?,
        expected_file,
    )?;
    if Instant::now() >= deadline {
        return Err(Unsupported);
    }
    let epoch = expected_epoch.checked_add(1).ok_or(Unsupported)?;
    roots.controller_epoch()
        .compare_exchange(expected_epoch, epoch, Ordering::AcqRel, Ordering::Acquire)
        .map_err(|_| Stale)?;
    Ok((after, epoch))
    })();
    let (after, epoch) = match prepared {
        Ok(value) => value,
        Err(error) => return Err(rollback_failure(error, tx.rollback())),
    };
    tx.commit().map_err(|_| Unknown)?;
    db.close().map_err(|_| Unknown)?;
    Ok((after, epoch))
    })
}
