use super::*;
use serde_json::Value;
use WorkSaveError::{Compatibility, Rejected, Unknown};
type Result<T> = std::result::Result<T, WorkSaveError>;
#[path = "closed_work_package_data.rs"]
mod data;
#[path="closed_work_project_conversion.rs"]
pub(super) mod conversion;
#[path = "closed_work_project_install.rs"]
pub(super) mod install;
#[path = "closed_work_project_open.rs"]
mod open;
#[path = "closed_work_project_rebase.rs"]
pub(super) mod rebase;

impl OrdinaryWorkLibrary {
    pub fn export_portable_project(
        &self,
        _package: &WorkPackage,
        id: &str,
        revision: u64,
        history: bool,
        destination: &mut File,
        current: impl Fn() -> bool,
    ) -> Result<usize> {
        self.export_reviewed_package(id, revision, history, destination, current)
    }
    #[cfg(test)]
    pub(in super::super) fn fixture_export_package(
        &self,
        id: &str,
        revision: u64,
        history: bool,
        destination: &mut File,
    ) -> Result<usize> {
        self.export_reviewed_package(id, revision, history, destination, || true)
    }
    fn export_reviewed_package(
        &self,
        id: &str,
        revision: u64,
        history: bool,
        destination: &mut File,
        current: impl Fn() -> bool,
    ) -> Result<usize> {
        if self.write_unknown {
            return Err(Unknown);
        }
        if !current() {
            return Err(Rejected);
        }
        let scope = self.current_revision(id, revision)?;
        let head: Value =
            serde_json::from_slice(&scope.snapshot.bytes).map_err(|_| Compatibility)?;
        let pointer: Value =
            serde_json::from_slice(&scope.pointer.bytes).map_err(|_| Compatibility)?;
        let mut versions = Vec::new();
        let mut total = scope.snapshot.bytes.len();
        if history {
            let entries = pointer["history"]
                .as_array()
                .filter(|e| e.len() <= data::MAX_HISTORY + 1)
                .ok_or(Compatibility)?;
            for e in entries {
                let n = e["revision"].as_u64().ok_or(Compatibility)?;
                if n == revision {
                    continue;
                }
                if !current() || n > revision {
                    return Err(Rejected);
                }
                let digest = e["hash"].as_str().ok_or(Rejected)?;
                let name = format!("r{n}-{digest}.json");
                if musebench_core::work::document_journal::snapshot_revision(&name) != Some(n)
                    || e["file"] != name
                {
                    return Err(Rejected);
                }
                let size = e["bytes"]
                    .as_u64()
                    .filter(|v| *v <= 4 * 1024 * 1024)
                    .ok_or(Compatibility)? as usize;
                total = total
                    .checked_add(size)
                    .filter(|v| *v <= data::MAX_FILE)
                    .ok_or(Compatibility)?;
                let file = self.file(&format!("{}/snapshots/{name}", scope.path), size)?;
                if file.bytes.len() != size || hex(&Sha256::digest(&file.bytes)) != digest {
                    return Err(Rejected);
                }
                let doc: Value = serde_json::from_slice(&file.bytes).map_err(|_| Compatibility)?;
                if doc["id"] != id
                    || doc["kind"] != scope.kind
                    || doc["revision"] != n
                    || doc["title"] != e["title"]
                {
                    return Err(Rejected);
                }
                versions.push(doc);
            }
        }
        let mut library = None;
        let output = data::export(&head, &versions, |_, asset| {
            if !current() {
                return Err(Rejected);
            }
            if library.is_none() {
                library = Some(self.asset_index(id)?);
            }
            let (_, registry) = library.as_ref().ok_or(Rejected)?;
            let row = registry["assets"]
                .as_array()
                .into_iter()
                .flatten()
                .chain(registry["history"].as_array().into_iter().flatten())
                .find(|r| r["id"] == asset["id"] && r["hash"] == asset["hash"])
                .ok_or(Rejected)?;
            for key in ["bytes", "mediaType", "storageRef"] {
                if asset[key] != row[key] {
                    return Err(Rejected);
                }
            }
            let storage = row["storageRef"].as_str().ok_or(Rejected)?;
            let f = self.file(
                &format!("work/studio/assets/{id}/assets/{storage}"),
                data::MAX_ASSET,
            )?;
            Ok(f.bytes)
        })?;
        self.roots.revalidate()?;
        self.publish_selected_bytes(&output, destination, current)
    }
}
