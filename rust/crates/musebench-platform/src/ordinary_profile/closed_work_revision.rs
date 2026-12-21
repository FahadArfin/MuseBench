// Retain the exact saved revision while a normal Work operation uses its source.
use super::*;
use WorkSaveError::{Compatibility, Rejected};
pub(super) struct CurrentRevision {
    _owners: Workspaces,
    _manifest: HeldBytes,
    pub(super) pointer: HeldBytes,
    pub(super) snapshot: HeldBytes,
    pub(super) head: u64,
    pub(super) kind: String,
    pub(super) sha: [u8; 32],
    pub(super) path: String,
}
impl OrdinaryWorkLibrary {
    pub(super) fn current_revision(
        &self,
        id: &str,
        revision: u64,
    ) -> Result<CurrentRevision, WorkSaveError> {
        let read = self
            .viewed
            .as_ref()
            .filter(|v| v.id == id && v.revision == revision)
            .ok_or(Rejected)?;
        let catalog = self.catalog.as_ref().ok_or(Rejected)?;
        let row = catalog
            .issued
            .get(id)
            .filter(|r| r.document_revision == Some(revision) && r.supports_preview())
            .ok_or(Rejected)?;
        let m = self.manifest_file()?.ok_or(Rejected)?;
        if <[u8; 32]>::from(Sha256::digest(&m.bytes)) != catalog.hash {
            return Err(Rejected);
        }
        let owners =
            self.check_controller(&saved_library::manifest(&m.bytes).ok_or(Compatibility)?)?;
        let path = format!("work/documents/{:x}", Sha256::digest(id));
        let p = self.file(&format!("{path}/revisions.json"), 2 * 1024 * 1024)?;
        let h = saved_library::head(&p.bytes, id).ok_or(Compatibility)?;
        if h.revision != revision
            || h.sha256 != read.hash
            || h.title != row.title
            || h.updated_at != row.updated_at
        {
            return Err(Rejected);
        }
        let head = self.file(
            &format!("{path}/snapshots/r{revision}-{}.json", h.sha256),
            16 * 1024 * 1024,
        )?;
        if head.bytes.len() as u64 != h.bytes || hex(&Sha256::digest(&head.bytes)) != h.sha256 {
            return Err(Rejected);
        }
        let sha = Sha256::digest(&p.bytes).into();
        Ok(CurrentRevision {
            _owners: owners,
            _manifest: m,
            pointer: p,
            snapshot: head,
            head: revision,
            kind: row.kind.clone(),
            sha,
            path,
        })
    }
}
