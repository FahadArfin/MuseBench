// Immutable archive images are namespaced by an imported chat, never by a
// live project. Keep deny-write handles throughout publication and readback.
use super::*;
use crate::storage::local_migration_code::import_attachments::archive_image_path;
use musebench_core::conversation_import::{ARCHIVE_IMAGE_BYTES, Attachment};

struct ArchiveDirectory {
    base: DirectoryLease,
    bucket: DirectoryLease,
}
impl ArchiveDirectory {
    fn open(roots: &OrdinarySourceRoots, bucket: &str, create: bool) -> Result<Self> {
        fn directory(parent: &DirectoryLease, name: &str, create: bool) -> Result<DirectoryLease> {
            let file = match open_relative(&parent.file, name, false, false) {
                Err(ProfileError::MissingEntry) if create => {
                    match open_relative(&parent.file, name, true, false) {
                        Ok(file) => file,
                        Err(_) => open_relative(&parent.file, name, false, false)?,
                    }
                }
                result => result?,
            };
            let lease = DirectoryLease::from_file(file)?;
            check_parent(&parent.facts, &lease.facts)?;
            Ok(lease)
        }
        roots.revalidate()?;
        let base = directory(&roots.handles.directories[0], "code-images", create)?;
        let bucket = directory(&base, bucket, create)?;
        let directory = Self { base, bucket };
        directory.verify(roots)?;
        Ok(directory)
    }
    fn verify(&self, roots: &OrdinarySourceRoots) -> Result<()> {
        roots.revalidate()?;
        self.base.revalidate()?;
        self.bucket.revalidate()?;
        check_parent(&roots.handles.directories[0].facts, &self.base.facts)?;
        check_parent(&self.base.facts, &self.bucket.facts)?;
        Ok(())
    }
}

fn path(chat_id: &str, sha256: &str, mime: &str) -> Result<(String, String)> {
    let relative = archive_image_path(chat_id, sha256, mime).ok_or(Unsupported)?;
    let (bucket, leaf) = relative
        .strip_prefix("code-images/")
        .ok_or(Unsupported)?
        .split_once('/')
        .ok_or(Unsupported)?;
    Ok((bucket.to_owned(), leaf.to_owned()))
}
fn validate(bytes: &[u8], sha256: &str, mime: &str, size: usize) -> Result<()> {
    if !(1..=ARCHIVE_IMAGE_BYTES).contains(&size)
        || bytes.len() != size
        || format!("{:x}", Sha256::digest(bytes)) != sha256
        || Attachment::from_archive_image("Archived image", bytes, mime).is_none()
    {
        return Err(Stale);
    }
    Ok(())
}

pub(super) struct ImportedImagePin {
    directory: ArchiveDirectory,
    file: File,
    identity: Identity,
    leaf: String,
    sha256: String,
    mime: String,
    size: usize,
}
impl ImportedImagePin {
    fn new(
        directory: ArchiveDirectory,
        file: File,
        leaf: String,
        sha256: &str,
        mime: &str,
        size: usize,
    ) -> Result<Self> {
        let identity = file_identity(&file)?;
        check_regular(&file, identity)?;
        let pin = Self {
            directory,
            file,
            identity,
            leaf,
            sha256: sha256.to_owned(),
            mime: mime.to_owned(),
            size,
        };
        pin.bytes()?;
        Ok(pin)
    }
    pub(super) fn bytes(&self) -> Result<Vec<u8>> {
        check_regular(&self.file, self.identity)?;
        let bytes = bounded_bytes(&self.file, self.size)?;
        validate(&bytes, &self.sha256, &self.mime, self.size)?;
        Ok(bytes)
    }
    pub(super) fn verify(&self, roots: &OrdinarySourceRoots) -> Result<()> {
        self.directory.verify(roots)?;
        check_regular(&self.file, self.identity)?;
        if self.file.metadata().map_err(|_| Stale)?.len() != self.size as u64 {
            return Err(Stale);
        }
        let named = nt_open_shared(
            Some(&self.directory.bucket.file),
            &self.leaf,
            false,
            true,
            Some(1),
        )?;
        check_regular(&named, self.identity)?;
        Ok(())
    }
    /// Caller must have checked the imported chat's absence in the committed
    /// database while a deny-write source read is held.
    pub(super) fn retire(self, roots: &OrdinarySourceRoots) -> Result<()> {
        self.verify(roots)?;
        let Self {
            directory,
            file,
            identity,
            leaf,
            sha256,
            mime,
            size,
        } = self;
        drop(file);
        let deleting = open_relative_for_delete(&directory.bucket.file, &leaf, true)?;
        check_regular(&deleting, identity)?;
        validate(&bounded_bytes(&deleting, size)?, &sha256, &mime, size)?;
        directory.verify(roots)?;
        mark_delete_on_close(&deleting)?;
        drop(deleting);
        directory.verify(roots)
    }
}

pub(super) fn pin(
    roots: &OrdinarySourceRoots,
    chat_id: &str,
    sha256: &str,
    mime: &str,
    size: usize,
) -> Result<ImportedImagePin> {
    if !(1..=ARCHIVE_IMAGE_BYTES).contains(&size) {
        return Err(Unsupported);
    }
    let (bucket, leaf) = path(chat_id, sha256, mime)?;
    let directory = ArchiveDirectory::open(roots, &bucket, false)?;
    let file = nt_open_shared(Some(&directory.bucket.file), &leaf, false, true, Some(1))?;
    let pin = ImportedImagePin::new(directory, file, leaf, sha256, mime, size)?;
    pin.verify(roots)?;
    Ok(pin)
}

struct Staged {
    chat_id: String,
    pin: ImportedImagePin,
    created: bool,
}

#[derive(Default)]
pub(super) struct ImportImages {
    entries: Vec<Staged>,
}
impl ImportImages {
    pub(super) fn publish(
        &mut self,
        roots: &OrdinarySourceRoots,
        chat_id: &str,
        attachment: &Attachment,
    ) -> Result<()> {
        let Some(mime) = attachment.archive_image_mime() else {
            return Ok(());
        };
        let bytes = attachment.bytes();
        let sha = attachment.sha256();
        let (bucket, leaf) = path(chat_id, sha, mime)?;
        validate(bytes, sha, mime, bytes.len())?;
        if let Some(entry) = self
            .entries
            .iter()
            .find(|entry| entry.chat_id == chat_id && entry.pin.leaf == leaf)
        {
            if entry.pin.size != bytes.len() {
                return Err(Stale);
            }
            return entry.pin.verify(roots);
        }
        // The shared raster decoder checks actual MIME, dimensions and
        // allocations (including animated WebP refusal). Drop the decoded
        // frame before touching storage, retaining only the exact archive bytes.
        if crate::image_media::decode_raster(bytes, mime).is_none() {
            return Err(Unsupported);
        }
        let directory = ArchiveDirectory::open(roots, &bucket, true)?;
        let mut created = false;
        let file = store_blob_tracked(&directory.bucket.file, &leaf, bytes, true, || {
            created = true
        })?
        .ok_or(Stale)?;
        // If post-rename verification fails, the exact identity was never
        // retained. Leave the object untouched instead of removing by name.
        let pin = ImportedImagePin::new(directory, file, leaf, sha, mime, bytes.len())?;
        self.entries.push(Staged {
            chat_id: chat_id.to_owned(),
            pin,
            created,
        });
        self.entries.last().ok_or(Stale)?.pin.verify(roots)
    }
    pub(super) fn verify(&self, roots: &OrdinarySourceRoots) -> Result<()> {
        for entry in &self.entries {
            entry.pin.verify(roots)?;
        }
        Ok(())
    }
    pub(super) fn rollback(self, roots: &OrdinarySourceRoots, db: &Connection) -> Result<()> {
        for entry in self.entries {
            if !entry.created {
                continue;
            }
            // The immutable file can only be retired if the whole imported
            // owner is absent. Keep it on any uncertain or concurrent change.
            let absent: bool = db.query_row(
                "SELECT NOT EXISTS(SELECT 1 FROM imported_chats WHERE id=?1)
                 AND NOT EXISTS(SELECT 1 FROM chat_history WHERE task_id=?1)
                 AND NOT EXISTS(SELECT 1 FROM tasks WHERE id=?1)",
                [&entry.chat_id],
                |row| row.get(0),
            )?;
            if !absent {
                return Err(Stale);
            }
            entry.pin.retire(roots)?;
        }
        Ok(())
    }
}
