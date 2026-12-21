use musebench_core::work::legacy_export::Format;
use std::io::{Seek, Write};

const BACKUP_PREFIX: &str = ".work-export-recovery-";
const BACKUP_MAX: u64 = 256 * 1024 * 1024;

#[cfg(test)]
static INTERRUPT_SELECTED_EXPORT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
#[cfg(test)]
pub(in super::super) fn interrupt_selected_export_for_child_fixture() {
    INTERRUPT_SELECTED_EXPORT.store(true, std::sync::atomic::Ordering::SeqCst);
}

fn backup_name(id: &str) -> Option<String> {
    if id.len() != 36 || !id.bytes().enumerate().all(|(i,b)| {
        if matches!(i,8|13|18|23) { b == b'-' } else { b.is_ascii_digit() || (b'a'..=b'f').contains(&b) }
    }) { return None; }
    Some(format!("{BACKUP_PREFIX}{id}.bak"))
}

fn backup_digest(file: &mut File, size: u64) -> Result<String, WorkSaveError> {
    backup_digest_current(file, size, || true)
}

// Cancellation is checked between bounded transfers. Individual filesystem
// calls remain synchronous; restoration must use the uncancellable wrapper.
fn backup_digest_current(file: &mut File, size: u64, current: impl Fn() -> bool) -> Result<String, WorkSaveError> {
    if size == 0 || size > BACKUP_MAX { return Err(WorkSaveError::Rejected); }
    file.rewind().map_err(|_| WorkSaveError::Rejected)?;
    let mut hash = Sha256::new();
    let mut left = size;
    let mut buffer = [0u8; 65536];
    while left > 0 {
        if !current() { return Err(WorkSaveError::Rejected); }
        let length = left.min(buffer.len() as u64) as usize;
        file.read_exact(&mut buffer[..length]).map_err(|_| WorkSaveError::Rejected)?;
        hash.update(&buffer[..length]);
        left -= length as u64;
    }
    if file.metadata().map_err(|_| WorkSaveError::Rejected)?.len() != size { return Err(WorkSaveError::Rejected); }
    file.rewind().map_err(|_| WorkSaveError::Rejected)?;
    Ok(format!("{:x}", hash.finalize()))
}

fn backup_inventory(parent: &File) -> Result<Vec<String>,WorkSaveError> {
    let entries = std::fs::read_dir(normalized_path(parent, 1)?).map_err(|_|WorkSaveError::Rejected)?;
    let mut ids=Vec::new();
    for (index,entry) in entries.enumerate() {
        if index >= 4096 { return Err(WorkSaveError::Rejected); }
        let name=entry.map_err(|_|WorkSaveError::Rejected)?.file_name();
        let name=name.to_string_lossy();
        if !name.starts_with(BACKUP_PREFIX) {continue;}
        let id=name.strip_prefix(BACKUP_PREFIX).and_then(|s|s.strip_suffix(".bak"))
            .filter(|id|backup_name(id).as_deref()==Some(name.as_ref())).ok_or(WorkSaveError::Rejected)?;
        ids.push(id.to_owned());
    }
    ids.sort();
    if ids.windows(2).any(|pair|pair[0]==pair[1]) {return Err(WorkSaveError::Rejected);}
    Ok(ids)
}

impl OrdinaryWorkLibrary {
    /// The window passes only the original handle consumed from its Save dialog grant.
    pub fn export_legacy_selected(
        &self,
        id: &str,
        digest: [u8; 32],
        format: Format,
        _package: &WorkPackage,
        destination: &mut File,
        current: impl Fn() -> bool,
    ) -> Result<usize, WorkSaveError> {
        self.write_selected_legacy(id, digest, format, destination, current)
    }
    pub(in super::super) fn write_selected_legacy(
        &self,
        id: &str,
        digest: [u8; 32],
        format: Format,
        destination: &mut File,
        current: impl Fn() -> bool,
    ) -> Result<usize, WorkSaveError> {
        let (_held, text) = self.render_legacy(id, digest, format)?;
        self.publish_selected_bytes(text.as_bytes(),destination,current)
    }
    /// Replace only a nonempty, exclusively held chooser destination after
    /// explicit consent to retain recovery bytes in this profile.
    pub fn replace_reviewed_document(
        &self,
        bytes: &[u8],
        expected_sha: &str,
        destination: &mut File,
        current: impl Fn() -> bool,
        verify_owner: impl FnOnce() -> bool,
    ) -> Result<usize, WorkSaveError> {
        if bytes.is_empty() || bytes.len() > 40 * 1024 * 1024
            || destination.metadata().map_err(|_| WorkSaveError::Rejected)?.len() == 0
            || format!("{:x}", Sha256::digest(bytes)) != expected_sha
        {
            return Err(WorkSaveError::Rejected);
        }
        self.publish_checked_bytes(bytes, destination, &current, || verify_owner() && current())
    }

    pub(in super::super) fn publish_selected_bytes(&self,bytes:&[u8],destination:&mut File,current:impl Fn()->bool)->Result<usize,WorkSaveError>{
        self.publish_checked_bytes(bytes, destination, current, || true)
    }

    fn publish_checked_bytes(
        &self,
        bytes: &[u8],
        destination: &mut File,
        current: impl Fn() -> bool,
        verify_before_commit: impl FnOnce() -> bool,
    ) -> Result<usize, WorkSaveError> {
        use WorkSaveError::{Rejected, Unknown};
        let written = bytes.len();
        if !current() {
            return Err(Rejected);
        }
        let identity = file_identity(destination)?;
        check_regular(destination, identity)?;
        let size = destination.metadata().map_err(|_| Rejected)?.len();
        if size > 256 * 1024 * 1024 {
            return Err(Rejected);
        }
        let mut backup = None;
        let mut backup_hash = None;
        if size != 0 {
            // The chooser may confirm replacement. Preserve the original selected handle's
            // complete contents until the replacement has been flushed and read back.
            let parent = &self.roots.handles.directories[0];
            let leaf = backup_name(&save::random_uuid()?).ok_or(Rejected)?;
            let mut original =
                nt_open_shared_inner(Some(&parent.file), &leaf, true, true, Some(0), true)?;
            mark_delete_on_close(&original)?;
            destination.rewind().map_err(|_| Rejected)?;
            let mut left = size;
            let mut block = [0u8; 65536];
            while left > 0 {
                if !current() { return Err(Rejected); }
                let count = left.min(block.len() as u64) as usize;
                destination.read_exact(&mut block[..count]).map_err(|_| Rejected)?;
                original.write_all(&block[..count]).map_err(|_| Rejected)?;
                left -= count as u64;
            }
            if !current() || destination.metadata().map_err(|_| Rejected)?.len() != size {
                return Err(Rejected);
            }
            original.sync_all().map_err(|_| Rejected)?;
            // Keep the complete backup before the first destination write.
            // A process interruption can then leave a recoverable original.
            let digest = backup_digest_current(&mut original, size, &current)?;
            if backup_digest_current(destination, size, &current)? != digest { return Err(Rejected); }
            super::super::ordinary_pins_transfer::retain_created_file(&original)?;
            original.rewind().map_err(|_| Rejected)?;
            backup_hash = Some(digest);
            backup = Some(original);
        }
        self.roots.revalidate()?;
        crate::storage::verify_migration_profile_ready(&self.roots).map_err(|_| Rejected)?;
        if !current() {
            if let Some(original) = &backup { mark_delete_on_close(original).map_err(|_| Unknown)?; }
            return Err(Rejected);
        }
        let operation = (|| -> std::io::Result<()> {
            destination.rewind()?;
            #[cfg(test)]
            if INTERRUPT_SELECTED_EXPORT.swap(false, std::sync::atomic::Ordering::SeqCst) {
                destination.write_all(&bytes[..bytes.len().min(4)])?;
                destination.sync_all()?;
                std::process::exit(86);
            }
            destination.write_all(bytes)?;
            destination.set_len(written as u64)?;
            destination.sync_all()?;
            destination.rewind()?;
            let mut buffer = [0; 16384];
            for expected in bytes.chunks(buffer.len()) {
                destination.read_exact(&mut buffer[..expected.len()])?;
                if expected != &buffer[..expected.len()] {
                    return Err(std::io::Error::other("export readback changed"));
                }
            }
            if destination.metadata()?.len() != written as u64 {
                return Err(std::io::Error::other("export length changed"));
            }
            if !verify_before_commit() {
                return Err(std::io::Error::other("document selection changed"));
            }
            Ok(())
        })();
        if operation.is_err() {
            let restored = (|| -> std::io::Result<()> {
                destination.rewind()?;
                if let Some(original) = backup.as_mut() {
                    if std::io::copy(original, destination)? != size {
                        return Err(std::io::Error::other("incomplete restoration"));
                    }
                }
                destination.set_len(size)?;
                destination.sync_all()?;
                if let Some(expected) = &backup_hash {
                    if backup_digest(destination,size).map_err(|_|std::io::Error::other("restoration readback failed"))? != *expected {
                        return Err(std::io::Error::other("restoration digest changed"));
                    }
                }
                Ok(())
            })();
            if restored.is_ok() {
                if let Some(original) = &backup { mark_delete_on_close(original).map_err(|_| Unknown)?; }
                return Err(Rejected);
            }
            return Err(Unknown);
        }
        if !current() || check_regular(destination, identity).is_err() {
            return Err(Unknown);
        }
        if let Some(original) = &backup { mark_delete_on_close(original).map_err(|_| Unknown)?; }
        Ok(written)
    }

    /// List complete retained originals without exposing their original paths.
    /// Call on a background worker; bytes and digest bind a later copy request.
    pub fn work_export_backups(&self) -> Result<Vec<(String,u64,String)>,WorkSaveError> {
        self.work_export_backups_page(None).map(|(rows,_)|rows)
    }

    /// Cursor binds the last returned canonical ID to the complete sorted
    /// inventory. A changed inventory requires a fresh first-page review.
    pub fn work_export_backups_page(&self, after:Option<&str>) -> Result<(Vec<(String,u64,String)>,Option<String>),WorkSaveError> {
        self.roots.revalidate()?;
        let parent = &self.roots.handles.directories[0].file;
        let ids=backup_inventory(parent)?;
        let mut hash=Sha256::new();
        for id in &ids {hash.update(id.as_bytes());}
        let revision=format!("{:x}",hash.finalize());
        let start=if let Some(cursor)=after {
            let (id,expected)=cursor.split_once(':').ok_or(WorkSaveError::Rejected)?;
            if expected!=revision || backup_name(id).is_none() {return Err(WorkSaveError::Rejected);}
            ids.binary_search_by(|candidate|candidate.as_str().cmp(id)).map_err(|_|WorkSaveError::Rejected)?+1
        } else {0};
        let mut found = Vec::new();
        let mut total = 0u64;
        for id in &ids[start..] {
            if found.len() >= 16 {break;}
            let name=backup_name(id).ok_or(WorkSaveError::Rejected)?;
            let mut file = nt_open_shared(Some(parent),&name,false,true,Some(1))?;
            let identity = file_identity(&file)?;
            check_regular(&file,identity)?;
            let size = file.metadata().map_err(|_|WorkSaveError::Rejected)?.len();
            if size == 0 || size > BACKUP_MAX {return Err(WorkSaveError::Rejected);}
            let Some(next) = total.checked_add(size).filter(|n|*n <= 512*1024*1024) else { break };
            total = next;
            let digest = backup_digest(&mut file,size)?;
            check_regular(&file,identity)?;
            found.push((id.clone(),size,digest));
        }
        self.roots.revalidate()?;
        if backup_inventory(parent)? != ids {return Err(WorkSaveError::Rejected);}
        self.roots.revalidate()?;
        let next=if start+found.len()<ids.len() {
            Some(format!("{}:{revision}",found.last().ok_or(WorkSaveError::Rejected)?.0))
        } else {None};
        Ok((found,next))
    }

    /// Copy a reviewed original to a separately selected empty file. Never
    /// reopen the old destination and never delete the retained original.
    pub fn copy_work_export_backup(&self,id:&str,size:u64,sha256:&str,mut output:crate::windows_services::WorkBackupDestination,
        current:impl Fn()->bool) -> Result<usize,WorkSaveError> {
        use WorkSaveError::{Rejected,Unknown};
        if !current() || sha256.len()!=64 { return Err(Rejected); }
        self.roots.revalidate()?;
        let name=backup_name(id).ok_or(Rejected)?;
        let parent=&self.roots.handles.directories[0].file;
        let mut source=nt_open_shared(Some(parent),&name,false,true,Some(1))?;
        let source_id=file_identity(&source)?;
        check_regular(&source,source_id)?;
        if backup_digest(&mut source,size)? != sha256 { return Err(Rejected); }
        let destination=output.file_mut();
        let target_id=file_identity(destination)?;
        if destination.metadata().map_err(|_|Rejected)?.len()!=0 || !current() { return Err(Rejected); }
        destination.rewind().map_err(|_|Rejected)?;
        let mut left=size;
        let mut block=[0u8;65536];
        while left>0 {
            if !current() {return Err(Rejected);}
            let count=left.min(block.len() as u64) as usize;
            source.read_exact(&mut block[..count]).map_err(|_|Rejected)?;
            destination.write_all(&block[..count]).map_err(|_|Rejected)?;
            left-=count as u64;
        }
        destination.sync_all().map_err(|_|Rejected)?;
        if backup_digest(destination,size).map_err(|_|Unknown)? != sha256 {return Err(Unknown);}
        if !current() || file_identity(destination).ok()!=Some(target_id)
            || check_regular(&source,source_id).is_err() || self.roots.revalidate().is_err() {return Err(Unknown);}
        if !current() {return Err(Rejected);}
        output.publish().map_err(|_|Unknown)?;
        Ok(size as usize)
    }
}

#[cfg(test)]
#[test]
fn recovery_names_reject_paths_and_noncanonical_ids() {
    assert!(backup_name("11111111-1111-4111-8111-111111111111").is_some());
    assert!(backup_name("../11111111-1111-4111-8111-111111111111").is_none());
    assert!(backup_name("11111111-1111-4111-8111-11111111111A").is_none());
}
