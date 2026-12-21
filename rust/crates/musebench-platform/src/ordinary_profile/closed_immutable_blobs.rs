fn optional_leaf(dir: &File, name: &str, regular: bool) -> Result<Option<File>> {
    match nt_open_shared(Some(dir), name, false, regular, Some(1)) {
        Ok(file) => {
            if regular {
                check_regular(&file, file_identity(&file)?)?;
            } else {
                check_directory(&file)?;
            }
            Ok(Some(file))
        }
        Err(ProfileError::MissingEntry) => Ok(None),
        Err(error) => Err(error.into()),
    }
}
fn bounded_bytes(file: &File, limit: usize) -> Result<Vec<u8>> {
    use std::os::windows::fs::FileExt;
    let len =
        usize::try_from(file.metadata().map_err(|_| Stale)?.len()).map_err(|_| Unsupported)?;
    if len > limit {
        return Err(Unsupported);
    }
    let mut bytes = vec![0; len];
    let mut offset = 0;
    while offset < len {
        let n = file
            .seek_read(&mut bytes[offset..], offset as u64)
            .map_err(|_| Stale)?;
        if n == 0 {
            return Err(Stale);
        }
        offset += n;
    }
    Ok(bytes)
}
fn store_blob(dir: &File, hash: &str, bytes: &[u8], publish: bool) -> Result<Option<File>> {
    store_blob_tracked(dir, hash, bytes, publish, || {})
}
// A process exit during a write must not retain a partial attachment under a
// staging name. Only a fully synced and verified stage may survive a crash.
pub(in crate::ordinary_profile) fn prepare_blob_stage(
    stage: &File, bytes: &[u8], current: impl Fn() -> bool,
) -> Result<()> {
    use std::io::Write;
    check_regular(stage, file_identity(stage)?)?;
    mark_delete_on_close(stage)?;
    let mut output = stage;
    output.write_all(bytes).map_err(|_| Stale)?;
    if !current() { return Err(Stale); }
    stage.sync_all().map_err(|_| Stale)?;
    if bounded_bytes(stage, bytes.len())? != bytes { return Err(Stale); }
    super::ordinary_pins_transfer::retain_created_file(stage)?;
    Ok(())
}
fn store_blob_tracked(
    dir: &File, hash: &str, bytes: &[u8], publish: bool, created: impl FnOnce(),
) -> Result<Option<File>> {
    let verified = |file: File| {
        if bounded_bytes(&file, bytes.len())? != bytes {
            return Err(Stale);
        }
        Ok(Some(file))
    };
    if let Some(existing) = optional_leaf(dir, hash, true)? {
        return verified(existing);
    }
    if !publish {
        return Ok(None);
    }
    let mut nonce = [0u8; 16];
    getrandom::fill(&mut nonce).map_err(|_| Unsupported)?;
    let leaf = format!(".capture-{:032x}", u128::from_be_bytes(nonce));
    let stage = nt_open_shared_inner(Some(dir), &leaf, true, true, Some(1), true)?;
    let prepared = prepare_blob_stage(&stage, bytes, || true);
    if let Err(err) = prepared {
        let _ = mark_delete_on_close(&stage);
        return Err(err);
    }
    if fresh_controller::rename_new(&stage, hash).is_err() {
        mark_delete_on_close(&stage)?;
    } else {
        // Only the winner of the create-new rename can claim this digest
        // for rollback, including when the subsequent verification fails.
        created();
    }
    drop(stage);
    // A concurrent writer may have won the create-new rename. Reuse only
    // complete, byte-identical content from a checked, non-linked handle.
    verified(optional_leaf(dir, hash, true)?.ok_or(Stale)?)
}
