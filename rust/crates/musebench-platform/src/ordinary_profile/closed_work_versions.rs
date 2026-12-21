use super::super::work_publication::{DestinationBefore, WorkPublicationPhase as Phase};
use super::*;
use serde_json::Value;
use WorkSaveError::{Compatibility, Rejected, Unknown};
type Result<T> = std::result::Result<T, WorkSaveError>;
pub(super) const PAGE: usize = 20;

#[derive(Clone)]
pub struct WorkVersion {
    pub revision: u64,
    pub title: String,
    pub name: Option<String>,
    pub saved_at: String,
    pub origin: String,
    pub bytes: u64,
    pub current: bool,
}
pub struct WorkVersions {
    pub entries: Vec<WorkVersion>,
    pub offset: usize,
    pub total: usize,
    pub bytes: u64,
    pub preserved_bytes: u64,
}
pub struct WorkVersionText {
    pub title: String,
    pub text: String,
    pub index: usize,
    pub more: bool,
}
pub(super) struct Reviewed {
    pub(super) hash: [u8; 32],
    pub(super) entries: BTreeMap<u64, String>,
    offset: usize,
    total: usize,
    text: Option<(u64, usize)>,
    compare_slide: Option<(u64, String)>,
}
use super::revision::CurrentRevision as Scope;
#[path = "closed_work_history_compare.rs"]
mod compare;
impl OrdinaryWorkLibrary {
    pub fn saved_versions(
        &mut self,
        id: &str,
        revision: u64,
        offset: usize,
    ) -> Result<WorkVersions> {
        let scope = self.current_revision(id, revision)?;
        let pointer: Value =
            serde_json::from_slice(&scope.pointer.bytes).map_err(|_| Compatibility)?;
        let h = pointer["history"].as_array().ok_or(Compatibility)?;
        let v = self.viewed.as_mut().ok_or(Rejected)?;
        if offset != 0
            && !v.versions.as_ref().is_some_and(|p| {
                p.hash == scope.sha
                    && p.total == h.len()
                    && p.offset.abs_diff(offset) == PAGE
                    && offset < h.len()
            })
        {
            return Err(Rejected);
        }
        let mut entries = Vec::new();
        let mut issued = BTreeMap::new();
        let (mut bytes, mut preserved) = (0u64, 0u64);
        for (i, e) in h.iter().enumerate() {
            let n = e["revision"].as_u64().ok_or(Compatibility)?;
            let size = e["bytes"].as_u64().ok_or(Compatibility)?;
            let current = n == scope.head;
            bytes += size;
            if current || e.get("name").is_some() {
                preserved += size;
            }
            if i >= offset && i < offset + PAGE {
                issued.insert(n, e["hash"].as_str().ok_or(Compatibility)?.into());
                entries.push(WorkVersion {
                    revision: n,
                    title: e["title"].as_str().ok_or(Compatibility)?.into(),
                    name: e["name"].as_str().map(str::to_owned),
                    saved_at: e["createdAt"].as_str().ok_or(Compatibility)?.into(),
                    origin: e["origin"].as_str().ok_or(Compatibility)?.into(),
                    bytes: size,
                    current,
                });
            }
        }
        v.versions = Some(Reviewed {
            hash: scope.sha,
            entries: issued,
            offset,
            total: h.len(),
            text: None,
            compare_slide: None,
        });
        Ok(WorkVersions {
            entries,
            offset,
            total: h.len(),
            bytes,
            preserved_bytes: preserved,
        })
    }
    pub(super) fn historical_file(&self, id: &str, scope: &Scope, n: u64) -> Result<HeldBytes> {
        let issued = self
            .viewed
            .as_ref()
            .and_then(|v| v.versions.as_ref())
            .filter(|v| v.hash == scope.sha)
            .ok_or(Rejected)?;
        let hash = issued.entries.get(&n).ok_or(Rejected)?;
        let p: Value = serde_json::from_slice(&scope.pointer.bytes).map_err(|_| Compatibility)?;
        let entry = p["history"]
            .as_array()
            .ok_or(Compatibility)?
            .iter()
            .find(|e| e["revision"] == n && e["hash"] == hash.as_str())
            .ok_or(Rejected)?;
        let file = self.file(
            &format!("{}/snapshots/r{n}-{hash}.json", scope.path),
            16 * 1024 * 1024,
        )?;
        let d: Value = serde_json::from_slice(&file.bytes).map_err(|_| Compatibility)?;
        if file.bytes.len() as u64 != entry["bytes"].as_u64().ok_or(Compatibility)?
            || hex(&Sha256::digest(&file.bytes)) != *hash
            || d["id"] != id
            || d["kind"] != scope.kind
            || d["revision"] != n
            || d["title"] != entry["title"]
        {
            return Err(Rejected);
        }
        musebench_core::work::validate_work_document(&d).map_err(|_| Compatibility)?;
        Ok(file)
    }
    pub fn preview_version(
        &mut self,
        id: &str,
        head: u64,
        n: u64,
        page: usize,
    ) -> Result<WorkVersionText> {
        let scope = self.current_revision(id, head)?;
        let file = self.historical_file(id, &scope, n)?;
        let reviewed = self
            .viewed
            .as_mut()
            .and_then(|v| v.versions.as_mut())
            .ok_or(Rejected)?;
        if page > 0
            && reviewed
                .text
                .is_none_or(|(prior, last)| prior != n || page > last)
        {
            return Err(Rejected);
        }
        let view = if scope.kind == "document" {
            musebench_core::work::document_preview::from_snapshot(&file.bytes, id, n, page, 0)
        } else {
            musebench_core::work::creative_preview::from_snapshot(
                &file.bytes,
                id,
                &scope.kind,
                n,
                page,
                0,
                None,
                None,
            )
            .map(|v| v.page)
        }
        .ok_or(Compatibility)?;
        reviewed.text = Some((n, page + usize::from(view.more_text)));
        Ok(WorkVersionText {
            title: view.title,
            text: view.text,
            index: page,
            more: view.more_text,
        })
    }
    pub fn name_current_version(
        &mut self,
        _package: &WorkPackage,
        id: &str,
        head: u64,
        name: &str,
    ) -> Result<()> {
        self.name_version(id, head, name)
    }
    #[cfg(test)]
    pub(in super::super) fn fixture_name_version(
        &mut self,
        id: &str,
        head: u64,
        name: &str,
    ) -> Result<()> {
        self.name_version(id, head, name)
    }
    fn name_version(&mut self, id: &str, head: u64, name: &str) -> Result<()> {
        if self.write_unknown {
            return Err(Unknown);
        }
        let label=name.trim_matches(musebench_core::work::document::js_whitespace);
        if label.is_empty() || name.encode_utf16().count() > 120 || name.contains('\0') {
            return Err(Rejected);
        }
        let scope = self.current_revision(id, head)?;
        if self
            .viewed
            .as_ref()
            .and_then(|v| v.versions.as_ref())
            .is_none_or(|v| v.hash != scope.sha)
        {
            return Err(Rejected);
        }
        let mut p: Value =
            serde_json::from_slice(&scope.pointer.bytes).map_err(|_| Compatibility)?;
        let backup_bytes = musebench_core::work::json::js_stringify(&p)
            .map_err(|_| Compatibility)?
            .into_bytes();
        if backup_bytes.len() > 2 * 1024 * 1024
            || serde_json::from_slice::<Value>(&backup_bytes).ok().as_ref() != Some(&p)
        {
            return Err(Compatibility);
        }
        let entries = p["history"].as_array_mut().ok_or(Compatibility)?;
        let current = entries
            .last_mut()
            .filter(|e| e["revision"] == head)
            .ok_or(Rejected)?;
        current["name"] = label.into();
        let updated = musebench_core::work::json::js_stringify(&p)
            .map_err(|_| Compatibility)?
            .into_bytes();
        if updated.len() > 2 * 1024 * 1024
            || serde_json::from_slice::<Value>(&updated).ok().as_ref() != Some(&p)
            || saved_library::head(&updated, id).is_none()
        {
            return Err(Compatibility);
        }
        let mut lease = self.roots.acquire_work_write(id)?;
        let old_backup = match self.file(
            &format!("{}/revisions.previous.json", scope.path),
            2 * 1024 * 1024,
        ) {
            Ok(f) => Some(f),
            Err(ProfileError::MissingEntry) => None,
            Err(e) => return Err(e.into()),
        };
        if old_backup
            .as_ref()
            .is_some_and(|b| saved_library::head(&b.bytes, id).is_none_or(|h| h.revision > head))
        {
            return Err(Compatibility);
        }
        let backup_stage = save::Staged::new(&lease, Phase::Backup, &backup_bytes)?;
        let pointer_stage = match save::Staged::new(&lease, Phase::Pointer, &updated) {
            Ok(s) => s,
            Err(e) => {
                backup_stage.discard(&lease);
                return Err(e);
            }
        };
        let stages = [backup_stage, pointer_stage];
        let mut before = [old_backup, Some(scope.pointer)];
        let result = (|| {
            for (stage, old) in stages.iter().zip(&mut before) {
                let previous = match old.take() {
                    None => DestinationBefore::Absent,
                    Some(o) => DestinationBefore::Present {
                        identity: file_identity(&o._file)?,
                        bytes: o.bytes.len() as u64,
                        sha256: Sha256::digest(&o.bytes).into(),
                    },
                };
                stage.publish(&mut lease, head, previous)?;
            }
            let saved = self
                .file(&format!("{}/revisions.json", scope.path), 2 * 1024 * 1024)
                .map_err(|_| Unknown)?;
            let backup = self
                .file(
                    &format!("{}/revisions.previous.json", scope.path),
                    2 * 1024 * 1024,
                )
                .map_err(|_| Unknown)?;
            if saved.bytes != updated || backup.bytes != backup_bytes {
                return Err(Unknown);
            }
            Ok(())
        })();
        if let Err(e) = result {
            if lease.dispatched {
                lease.fence_unknown();
                self.write_unknown = true;
                self.catalog = None;
                self.viewed = None;
                return Err(Unknown);
            }
            for s in &stages {
                s.discard(&lease);
            }
            return Err(e);
        }
        if lease.finish_after_verified_readback().is_err() {
            self.write_unknown = true;
            self.catalog = None;
            self.viewed = None;
            return Err(Unknown);
        }
        if let Some(v) = self.viewed.as_mut() {
            v.versions = None;
        }
        Ok(())
    }
    pub fn restore_selected_version(
        &mut self,
        _package: &WorkPackage,
        id: &str,
        head: u64,
        n: u64,
    ) -> Result<WorkSaveReceipt> {
        self.restore_version(id, head, n)
    }
    #[cfg(test)]
    pub(in super::super) fn fixture_restore_version(
        &mut self,
        id: &str,
        head: u64,
        n: u64,
    ) -> Result<WorkSaveReceipt> {
        self.restore_version(id, head, n)
    }
    fn restore_version(&mut self, id: &str, head: u64, n: u64) -> Result<WorkSaveReceipt> {
        if head == n {
            return Err(Rejected);
        }
        let (pointer_hash, source) = {
            let scope = self.current_revision(id, head)?;
            (scope.sha, self.historical_file(id, &scope, n)?)
        };
        let document: Value = serde_json::from_slice(&source.bytes).map_err(|_| Compatibility)?;
        let title = document["title"].as_str().ok_or(Compatibility)?;
        self.restore_admitted(id, head, pointer_hash, title, &document)
    }
}
pub(super) fn authored(
    source: &Value,
    original: &[u8],
    id: &str,
    previous: u64,
    revision: u64,
    stamp: &str,
) -> Option<Vec<u8>> {
    let before: Value = serde_json::from_slice(original).ok()?;
    if before["id"] != id
        || before["revision"] != previous
        || source["id"] != id
        || source["kind"] != before["kind"]
        || source["revision"].as_u64()? >= previous
    {
        return None;
    }
    let mut document = source.clone();
    document["createdAt"] = before["createdAt"].clone();
    document["updatedAt"] = stamp.into();
    document["revision"] = revision.into();
    musebench_core::work::validate_work_document(&document).ok()?;
    let result = musebench_core::work::json::js_stringify(&document)
        .ok()?
        .into_bytes();
    (result.len() <= 16 * 1024 * 1024 && serde_json::from_slice::<Value>(&result).ok()? == document)
        .then_some(result)
}
