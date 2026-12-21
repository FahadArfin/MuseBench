//! One reviewed subtree move over the already verified in-memory bundle.
use super::*;
use std::collections::BTreeMap;

fn contains(parent: &str, path: &str) -> bool {
    path == parent
        || path
            .strip_prefix(parent)
            .is_some_and(|rest| rest.starts_with('/'))
}
impl LocalSitesActor {
    pub(crate) fn source_folder_conflicts(folder: &str, path: &str) -> bool {
        let folder = folder.to_lowercase();
        let path = path.to_lowercase();
        contains(&folder, &path) || contains(&path, &folder)
    }
    pub(crate) fn source_folder_target(anchor: &str, folder: &str, path: &str) -> Option<String> {
        let (old, _) = anchor.rsplit_once('/')?;
        if !sites_bundle::editable_path(anchor)
            || !sites_bundle::admits_entry(folder, true)
            || Self::source_folder_conflicts(folder, old)
        {
            return None;
        }
        let leaf = path.strip_prefix(old)?.strip_prefix('/')?;
        let target = format!("{folder}/{leaf}");
        (sites_bundle::admits_entry(path, false) && sites_bundle::admits_entry(&target, false))
            .then_some(target)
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
        files: &[(String, Vec<u8>)],
        anchor: &str,
        folder: &str,
    ) -> Result<Self, HostError> {
        let (old, _) = anchor.rsplit_once('/').ok_or(HostError::Rejected)?;
        let mut targets = BTreeMap::new();
        let mut rows = Vec::new();
        for (path, bytes) in files {
            if LocalSitesActor::source_folder_conflicts(folder, path) {
                return Err(HostError::Rejected);
            }
            if !path
                .strip_prefix(old)
                .is_some_and(|tail| tail.starts_with('/'))
            {
                continue;
            }
            let target = LocalSitesActor::source_folder_target(anchor, folder, path)
                .ok_or(HostError::Rejected)?;
            rows.push(Destination {
                before: path.clone(),
                after: target.clone(),
                bytes: bytes.len(),
            });
            if targets.insert(path.clone(), target).is_some() {
                return Err(HostError::Rejected);
            }
        }
        if !targets.contains_key(anchor) {
            return Err(HostError::Stale);
        }
        rows.sort_by(|a, b| a.before.encode_utf16().cmp(b.before.encode_utf16()));
        Ok(Self { targets, rows })
    }
    pub(super) fn apply(self, files: &mut [(String, Vec<u8>)]) -> Result<(), HostError> {
        let mut pending = Vec::with_capacity(self.rows.len());
        for row in self.rows {
            let index = files
                .iter()
                .position(|(name, _)| name == &row.before)
                .ok_or(HostError::Stale)?;
            pending.push((index, row.after));
        }
        for (index, target) in pending {
            files[index].0 = target;
        }
        Ok(())
    }
}
#[cfg(test)]
#[::core::prelude::v1::test]
fn folder_move_covers_nested_text_and_assets_and_rejects_collisions() {
    let files = vec![
        ("pages/index.html".into(), vec![1]),
        ("pages/css/site.css".into(), vec![2]),
        ("pages/img/logo.png".into(), vec![3]),
        ("index.html".into(), vec![4]),
    ];
    let plan = Plan::new(&files, "pages/index.html", "docs").unwrap();
    assert_eq!(plan.rows.len(), 3);
    let mut updated = files.clone();
    plan.apply(&mut updated).unwrap();
    assert!(updated.iter().any(|(path, _)| path == "docs/css/site.css"));
    assert!(updated.iter().any(|(path, _)| path == "docs/img/logo.png"));
    assert!(Plan::new(&files, "pages/index.html", "pages/nested").is_err());
    assert!(Plan::new(&files, "pages/index.html", "index.html").is_err());
}
