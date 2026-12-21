//! A reviewed move is anchored by a listed binary asset. Neither the file
//! list nor individual destinations can be provided by the UI.
use super::*;
use std::collections::BTreeMap;

fn contains(parent: &str, path: &str) -> bool {
    path == parent || path.strip_prefix(parent).is_some_and(|rest| rest.starts_with('/'))
}

impl LocalSitesActor {
    pub(crate) fn asset_folder_conflicts(folder: &str, path: &str) -> bool {
        let (destination, existing) = (folder.to_lowercase(), path.to_lowercase());
        contains(&destination, &existing) || contains(&existing, &destination)
    }

    pub(crate) fn asset_folder_target(anchor: &str, folder: &str, path: &str) -> Option<String> {
        let (old, _) = anchor.rsplit_once('/')?;
        let leaf = path.strip_prefix(old)?.strip_prefix('/')?;
        if !sites_bundle::asset_path(anchor) || !sites_bundle::admits_entry(folder, true)
            || Self::asset_folder_conflicts(folder, old)
        {
            return None;
        }
        let target = format!("{folder}/{leaf}");
        Self::asset_destination(path, &target).then_some(target)
    }
}

#[derive(serde::Serialize)]
pub(super) struct Destination {
    before: String,
    after: String,
    bytes: usize,
}

pub(super) struct Plan {
    pub(super) targets: BTreeMap<String, String>,
    pub(super) rows: Vec<Destination>,
}

impl Plan {
    pub(super) fn new(
        files: &[(String, Vec<u8>)], anchor: &str, folder: &str,
        listed: impl Fn(&str, usize) -> bool,
    ) -> Result<Self, HostError> {
        let (old, _) = anchor.rsplit_once('/').ok_or(HostError::Rejected)?;
        let mut targets = BTreeMap::new();
        let mut rows = Vec::new();
        for (path, bytes) in files {
            // Never merge with another folder, reinterpret a file as a
            // directory, or rely on case-sensitive destination identity.
            if LocalSitesActor::asset_folder_conflicts(folder, path) {
                return Err(HostError::Rejected);
            }
            if !contains(old, path) || !sites_bundle::asset_path(path) { continue; }
            let target = LocalSitesActor::asset_folder_target(anchor, folder, path)
                .ok_or(HostError::Rejected)?;
            if !listed(path, bytes.len()) { return Err(HostError::Stale); }
            rows.push(Destination { before: path.clone(), after: target.clone(), bytes: bytes.len() });
            if targets.insert(path.clone(), target).is_some() { return Err(HostError::Rejected); }
        }
        if !targets.contains_key(anchor) { return Err(HostError::Stale); }
        rows.sort_by(|a,b| a.before.encode_utf16().cmp(b.before.encode_utf16()));
        Ok(Self { targets, rows })
    }

    pub(super) fn apply(self, files: &mut [(String, Vec<u8>)]) -> Result<(), HostError> {
        // The reference pass reorders the files and can edit text only.
        // Resolve every reviewed binary again before changing the first path.
        let mut pending = Vec::with_capacity(self.rows.len());
        for row in self.rows {
            let index = files.iter().position(|(name, data)|
                name == &row.before && data.len() == row.bytes).ok_or(HostError::Stale)?;
            pending.push((index, row.after));
        }
        for (index, target) in pending { files[index].0 = target; }
        Ok(())
    }
}
