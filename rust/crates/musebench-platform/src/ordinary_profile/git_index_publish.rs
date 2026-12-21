// Publish the validated replacement of a managed checkout's index.
// Cooperates with Git's create-new index.lock protocol. No path or shell input.
use super::*;
use std::os::windows::io::AsRawHandle;

pub(super) enum Failure {
    Rejected,
    Unknown,
}

fn replace_index(admin: &File, lock: &File) -> bool {
    #[repr(C)]
    struct Rename {
        replace: u8,
        root: *mut std::ffi::c_void,
        bytes: u32,
        name: [u16; 5],
    }
    let info = Rename {
        replace: 1,
        root: admin.as_raw_handle(),
        bytes: 10,
        name: [
            b'i' as u16,
            b'n' as u16,
            b'd' as u16,
            b'e' as u16,
            b'x' as u16,
        ],
    };
    let mut ios = IoStatusBlock {
        status_or_pointer: 0,
        information: 0,
    };
    // SAFETY: synchronous FileRenameInformation, fixed UTF-16 leaf, held
    // source and parent. No POSIX override of another reader's sharing mode.
    let status = unsafe {
        NtSetInformationFile(
            lock.as_raw_handle(),
            &mut ios,
            (&raw const info).cast(),
            std::mem::size_of::<Rename>() as u32,
            10,
        )
    };
    status == 0 && ios.status_or_pointer == 0
}

fn exact(file: &File, bytes: &[u8]) -> bool {
    use std::os::windows::fs::FileExt;
    if file
        .metadata()
        .map_or(true, |m| m.len() != bytes.len() as u64)
    {
        return false;
    }
    let mut buf = [0u8; 16384];
    let mut offset = 0;
    while offset < bytes.len() {
        let length = buf.len().min(bytes.len() - offset);
        let Ok(n) = file.seek_read(&mut buf[..length], offset as u64) else {
            return false;
        };
        if n == 0 || buf[..n] != bytes[offset..offset + n] {
            return false;
        }
        offset += n;
    }
    true
}

// Check the retained authority again after staging potentially slow objects.
// The index lock is already held; a rejected stage never publishes the index.
pub(super) fn confirm_staged(confirm: impl Fn() -> bool, stage: impl FnOnce() -> bool) -> bool {
    confirm() && stage() && confirm()
}

/// The caller verifies the checkout, owner, HEAD and cancellation under the
/// acquired lock, then drops its duplicate index handles. The independent
/// reader below guards the exact preimage until the rename boundary.
pub(super) fn publish(
    admin: &File,
    expected: (u64, u64),
    original: &[u8],
    replacement: &[u8],
    confirm: impl FnOnce() -> bool,
) -> Result<(), Failure> {
    publish_with_steps(admin, expected, original, replacement, confirm,
        replace_index, mark_delete_on_close, |lock, id, bytes| {
            lock.sync_all().is_ok() && check_regular(lock, id).is_ok() && exact(lock, bytes)
        })
}

// Separate the irreversible boundary from its confirmation and cleanup so
// disposable fixtures can exercise uncertain outcomes without real I/O faults.
fn publish_with_steps(
    admin: &File, expected: (u64, u64), original: &[u8], replacement: &[u8],
    confirm: impl FnOnce() -> bool,
    rename: impl FnOnce(&File, &File) -> bool,
    cleanup: impl FnOnce(&File) -> Result<(), ProfileError>,
    verify: impl FnOnce(&File, Identity, &[u8]) -> bool,
) -> Result<(), Failure> {
    use Failure::{Rejected, Unknown};
    if original == replacement
        || [original, replacement]
            .iter()
            .any(|b| !(32..=2 * 1024 * 1024).contains(&b.len()) || !b.starts_with(b"DIRC"))
    {
        return Err(Rejected);
    }
    check_directory(admin).map_err(|_| Rejected)?;
    let lock = ordinary_pins_transfer::write_pending(admin, "index.lock", replacement)
        .map_err(|_| Rejected)?;
    let reader = nt_open_shared_inner(Some(admin), "index", false, true, Some(1), false)
        .map_err(|_| Rejected)?;
    let id = file_identity(&reader).map_err(|_| Rejected)?;
    check_regular(&reader, id).map_err(|_| Rejected)?;
    if (id.volume, id.file) != expected || !exact(&reader, original) || !confirm() {
        return Err(Rejected);
    }
    let published_id = file_identity(&lock).map_err(|_| Rejected)?;
    ordinary_pins_transfer::retain_created_file(&lock).map_err(|_| Unknown)?;
    drop(reader);
    if !rename(admin, &lock) {
        cleanup(&lock).map_err(|_| Unknown)?;
        return Err(Rejected);
    }
    // Never mark the handle for deletion after a successful rename.
    if !verify(&lock, published_id, replacement) {
        return Err(Unknown);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::Cell, fs::OpenOptions, os::windows::fs::OpenOptionsExt};

    #[test]
    fn index_publication_reports_uncertain_cleanup_and_post_rename_confirmation() {
        let mut nonce = [0u8; 16];
        getrandom::fill(&mut nonce).unwrap();
        let dir = std::env::temp_dir().join(format!("musebench-index-fault-{:02x?}", nonce));
        std::fs::create_dir(&dir).unwrap();
        let admin = OpenOptions::new().read(true).custom_flags(0x0200_0000).open(&dir).unwrap();
        let path = dir.join("index");
        let mut original = vec![0u8; 32];
        original[..4].copy_from_slice(b"DIRC");
        let mut replacement = original.clone();
        replacement[8] = 1;
        std::fs::write(&path, &original).unwrap();
        let index = OpenOptions::new().read(true).open(&path).unwrap();
        let id = file_identity(&index).unwrap();
        drop(index);
        let expected = (id.volume, id.file);
        let result = publish_with_steps(&admin, expected, &original, &replacement, || true,
            |_, _| false, |_| Err(ProfileError::CreationFailed), |_, _, _| panic!("not renamed"));
        assert!(matches!(result, Err(Failure::Unknown)));
        assert_eq!(std::fs::read(&path).unwrap(), original);
        assert!(dir.join("index.lock").exists());
        std::fs::remove_file(dir.join("index.lock")).unwrap();

        let result = publish_with_steps(&admin, expected, &original, &replacement, || true,
            replace_index, mark_delete_on_close, |_, _, _| false);
        assert!(matches!(result, Err(Failure::Unknown)));
        assert_eq!(std::fs::read(&path).unwrap(), replacement);
        assert!(!dir.join("index.lock").exists());
        drop(admin);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn locked_index_publication_rechecks_after_staging_and_rejects_stale_bytes() {
        let mut nonce = [0u8; 16];
        getrandom::fill(&mut nonce).unwrap();
        let dir = std::env::temp_dir().join(format!("musebench-index-fixture-{:02x?}", nonce));
        std::fs::create_dir(&dir).unwrap();
        let admin = OpenOptions::new().read(true).custom_flags(0x0200_0000).open(&dir).unwrap();
        let mut original = vec![0u8; 32]; original[..4].copy_from_slice(b"DIRC");
        let mut replacement = original.clone(); replacement[8] = 1;
        let path = dir.join("index");
        std::fs::write(&path, &original).unwrap();
        let index = OpenOptions::new().read(true).open(&path).unwrap();
        let id = file_identity(&index).unwrap(); drop(index);
        let allowed = Cell::new(true);
        let checks = Cell::new(0);
        let result = publish(&admin, (id.volume, id.file), &original, &replacement, || {
            confirm_staged(|| { checks.set(checks.get() + 1); allowed.get() }, || {
                assert!(dir.join("index.lock").exists());
                allowed.set(false);
                true
            })
        });
        assert!(matches!(result, Err(Failure::Rejected)));
        assert_eq!(checks.get(), 2);
        assert_eq!(std::fs::read(&path).unwrap(), original);
        assert!(!dir.join("index.lock").exists());

        let mut changed = original.clone(); changed[9] = 2;
        std::fs::write(&path, &changed).unwrap();
        let called = Cell::new(false);
        let result = publish(&admin, (id.volume, id.file), &original, &replacement, || {
            called.set(true); true
        });
        assert!(matches!(result, Err(Failure::Rejected)));
        assert!(!called.get());
        assert_eq!(std::fs::read(&path).unwrap(), changed);
        assert!(!dir.join("index.lock").exists());

        std::fs::write(&path, &original).unwrap();
        let checks = Cell::new(0);
        let result = publish(&admin, (id.volume, id.file), &original, &replacement, || {
            confirm_staged(|| { checks.set(checks.get() + 1); true }, || true)
        });
        assert!(result.is_ok());
        assert_eq!(checks.get(), 2);
        assert_eq!(std::fs::read(&path).unwrap(), replacement);
        assert!(!dir.join("index.lock").exists());
        drop(admin);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
