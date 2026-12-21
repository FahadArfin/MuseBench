//! Work data shared by native restore and the compatibility importer.
use super::*;
use crate::artifact::ValidatedOrdinaryCodeInputs;

pub(crate) struct WorkRehomeBatch {
    pub source_manifest_sha256: String,
    pub items: Vec<WorkRehomeItem>,
}
pub(crate) struct WorkRehomeItem {
    pub source_item_id: String,
    pub mode: String,
    pub kind: String,
    pub team: String,
    pub revision: Option<u64>,
    pub source_sha256: String,
    pub bytes: Vec<u8>,
    pub assets: Vec<WorkRehomeAsset>,
}
pub(crate) struct WorkRehomeAsset {
    pub source_asset_id: String,
    pub sha256: String,
    pub bytes: Vec<u8>,
}
impl Drop for WorkRehomeBatch {
    fn drop(&mut self) {
        for item in &mut self.items {
            item.bytes.zeroize();
            for asset in &mut item.assets {
                asset.bytes.zeroize();
            }
        }
    }
}

/// The caller cannot supply an executable, working directory or source path.
pub struct WorkRehomeRuntime {
    package: Arc<ValidatedOrdinaryCodeInputs>,
}
impl WorkRehomeRuntime {
    pub fn new(package: Arc<ValidatedOrdinaryCodeInputs>) -> Self {
        Self { package }
    }
    pub fn available(&self) -> bool {
        !cfg!(feature = "standalone-image") && self.package.has_work_rehome_inputs()
    }
}

#[cfg(not(feature = "standalone-image"))]
#[path = "work_rehome_compat.rs"]
mod compatibility;
