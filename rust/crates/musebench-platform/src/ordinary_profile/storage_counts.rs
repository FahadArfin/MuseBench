// Snapshot of retained data, never deletion eligibility. No paths or identities
// escape this module. All sizes are for regular single-link files only.
#[derive(Default)]
pub struct StorageCount {
    pub files: usize,
    pub logical: u128,
    pub allocated: u128,
    pub unknown: usize,
    pub shared: usize,
}

impl StorageCount {
    fn record(&mut self, links: u32, logical: u64, allocation: Option<u64>) {
        if links != 1 {
            self.shared += 1;
            return;
        }
        self.files += 1;
        self.logical += u128::from(logical);
        if let Some(bytes) = allocation {
            self.allocated += u128::from(bytes);
        } else {
            self.unknown += 1;
        }
    }
}

#[derive(Default)]
pub struct StorageReport {
    pub groups: [StorageCount; 8],
    pub total: StorageCount,
    pub excluded: usize,
    pub unavailable: usize,
    pub limited: bool,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum Owner {
    Code,
    Sources,
    Images,
    Work,
    Sites,
    Spaces,
    Finance,
    Preferences,
}

impl StorageReport {
    pub fn rows(&self) -> impl Iterator<Item = (&'static str, &'static str, &StorageCount)> {
        [
            (
                Owner::Code,
                "Code database",
                "Chats, checkpoints and pending operations share this database.",
            ),
            (
                Owner::Sources,
                "Code source snapshots",
                "Saved checkpoints may share source files across projects.",
            ),
            (
                Owner::Images,
                "Code images",
                "Drafts and retained messages can reference the same image.",
            ),
            (
                Owner::Work,
                "Work",
                "Documents, versions, assets and jobs can depend on earlier revisions.",
            ),
            (
                Owner::Sites,
                "Sites library",
                "Saved sites depend on this library.",
            ),
            (
                Owner::Spaces,
                "Spaces",
                "Local history and connection state may be needed to resume a space.",
            ),
            (
                Owner::Finance,
                "Finance",
                "Retained records and imported statements belong to the ledger.",
            ),
            (
                Owner::Preferences,
                "Settings and recovery",
                "Preferences and unsent dictation can be needed after restart.",
            ),
        ]
        .into_iter()
        .map(|(owner, label, reason)| (label, reason, &self.groups[owner as usize]))
    }
}

// Only traverse named data stores. In particular no projects, CLI, browser,
// render sessions, migration backups, user-selected paths or build trees.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Scope {
    Data,
    Sources,
    Images,
    ProjectImages,
    Work,
    WorkData,
    Sites,
    SiteBundles,
    SiteGeneration,
    SiteController,
    SiteSourceObjects,
    SiteImages,
    SiteProjectImages,
    SiteFileReviews,
    SiteComparison,
    Spaces,
    SpacesHub,
    Finance,
}

fn digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
}

fn site_bundle(name: &str) -> bool {
    name.strip_suffix(".json")
        .and_then(|stem| stem.rsplit_once('-'))
        .is_some_and(|(id, hash)| work_item_uuid(id) && digest(hash))
}

fn site_comparison(name: &str) -> bool {
    name.strip_prefix("comparison-")
        .and_then(|rest| rest.split_once('-'))
        .is_some_and(|(pid, id)| {
            !pid.is_empty()
                && pid.len() <= 10
                && !pid.starts_with('0')
                && pid.bytes().all(|byte| byte.is_ascii_digit())
                && work_item_uuid(id)
        })
}

fn directory(scope: Scope, name: &str) -> Option<Scope> {
    use Scope::*;
    match (scope, name) {
        (Data, "source-objects") => Some(Sources),
        (Data, "code-images") => Some(Images),
        (Data, "work") => Some(Work),
        (Data, "sites") => Some(Sites),
        (Data, "spaces") => Some(Spaces),
        (Data, "finance") => Some(Finance),
        (Images, id) if digest(id) => Some(ProjectImages),
        (Work, "documents" | "artifacts" | "studio" | "controller") => Some(WorkData),
        (Work, "finance") => Some(Finance),
        (Spaces, "hub") => Some(SpacesHub),
        (Sites, "bundles") => Some(SiteBundles),
        (Sites, "generation") => Some(SiteGeneration),
        (SiteGeneration, "controller") => Some(SiteController),
        (SiteController, "source-objects") => Some(SiteSourceObjects),
        (SiteController, "code-images") => Some(SiteImages),
        (SiteImages, id) if digest(id) => Some(SiteProjectImages),
        (SiteController, "file-reviews") => Some(SiteFileReviews),
        (SiteFileReviews, name) if site_comparison(name) => Some(SiteComparison),
        (WorkData, _)
            if !name.starts_with('.')
                && !matches!(
                    name.to_ascii_lowercase().as_str(),
                    "node_modules" | "target" | "backups" | "onedrive" | "worktrees" | "projects"
                ) =>
        {
            Some(WorkData)
        }
        _ => None,
    }
}

fn owner(scope: Scope, name: &str) -> Option<Owner> {
    match (scope, name) {
        (
            Scope::Data,
            "musebench.sqlite"
            | "musebench.sqlite-wal"
            | "musebench.sqlite-shm"
            | "musebench.sqlite-journal",
        ) => Some(Owner::Code),
        (Scope::Data, "settings-local-storage.json" | "dictation-recovery-v1.json") => {
            Some(Owner::Preferences)
        }
        (Scope::Sources, id) if digest(id) => Some(Owner::Sources),
        (Scope::ProjectImages, name)
            if name
                .split_once('.')
                .is_some_and(|(id, ext)| digest(id) && matches!(ext, "png" | "jpg" | "webp")) =>
        {
            Some(Owner::Images)
        }
        (Scope::Work, "manifest.json") | (Scope::WorkData, _) => Some(Owner::Work),
        (Scope::Sites, "library.json" | "hosting.bin") => Some(Owner::Sites),
        (Scope::SiteBundles, name) if site_bundle(name) => Some(Owner::Sites),
        (Scope::SiteGeneration, "manifest.json") => Some(Owner::Sites),
        (
            Scope::SiteController,
            "musebench.sqlite"
            | "musebench.sqlite-wal"
            | "musebench.sqlite-shm"
            | "musebench.sqlite-journal",
        ) => Some(Owner::Sites),
        (Scope::SiteSourceObjects, id) if digest(id) => Some(Owner::Sites),
        (Scope::SiteProjectImages, name)
            if name
                .split_once('.')
                .is_some_and(|(id, ext)| digest(id) && matches!(ext, "png" | "jpg" | "webp")) =>
        {
            Some(Owner::Sites)
        }
        (Scope::SiteComparison, "before" | "after" | "rows" | "empty-config") => Some(Owner::Sites),
        (
            Scope::SpacesHub,
            "spaces.sqlite" | "spaces.sqlite-wal" | "spaces.sqlite-shm" | "spaces.sqlite-journal",
        ) => Some(Owner::Spaces),
        (
            Scope::Spaces,
            "spaces.sqlite"
            | "spaces.sqlite-wal"
            | "spaces.sqlite-shm"
            | "spaces.sqlite-journal"
            | "connections.bin"
            | "hosting.bin"
            | "hub.json",
        ) => Some(Owner::Spaces),
        (Scope::Finance, "finance.bin" | "disconnected-statements.mbfe") => Some(Owner::Finance),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shared_links_never_inflate_totals_or_unknown_allocation() {
        let mut count = StorageCount::default();
        count.record(2, 1024, Some(4096));
        count.record(2, 1024, None);
        count.record(1, 8192, Some(0));
        count.record(1, 1, Some(4096));
        count.record(1, 123, None);
        assert_eq!(
            (
                count.files,
                count.logical,
                count.allocated,
                count.shared,
                count.unknown
            ),
            (3, 8316, 4096, 2, 1)
        );
    }
    #[test]
    fn stores_are_scoped_by_owner_and_parent() {
        for name in [
            "projects",
            "new-projects",
            "cli-profile",
            "personal",
            "render-001",
            "backup",
            "OneDrive",
            "target",
            "worktrees",
        ] {
            assert_eq!(directory(Scope::Data, name), None);
        }
        assert_eq!(
            owner(Scope::Data, "musebench.sqlite-wal"),
            Some(Owner::Code)
        );
        assert_eq!(owner(Scope::Data, "finance.bin"), None);
        assert_eq!(owner(Scope::Finance, "finance.bin"), Some(Owner::Finance));
        assert_eq!(directory(Scope::Work, "finance"), Some(Scope::Finance));
        assert_eq!(directory(Scope::Spaces, "hub"), Some(Scope::SpacesHub));
        assert_eq!(owner(Scope::SpacesHub, "spaces.sqlite-wal"), Some(Owner::Spaces));
        assert_eq!(owner(Scope::SpacesHub, "connections.bin"), None);
        assert_eq!(directory(Scope::SpacesHub, "backups"), None);
        let site = "01234567-89ab-cdef-0123-456789abcdef";
        let hash = "ab".repeat(32);
        assert_eq!(directory(Scope::Sites, "bundles"), Some(Scope::SiteBundles));
        assert_eq!(owner(Scope::SiteBundles, &format!("{site}-{hash}.json")), Some(Owner::Sites));
        assert_eq!(owner(Scope::SiteBundles, "arbitrary.json"), None);
        assert_eq!(directory(Scope::Sites, "generation"), Some(Scope::SiteGeneration));
        assert_eq!(owner(Scope::SiteGeneration, "manifest.json"), Some(Owner::Sites));
        assert_eq!(directory(Scope::SiteGeneration, "controller"), Some(Scope::SiteController));
        assert_eq!(owner(Scope::SiteController, "musebench.sqlite"), Some(Owner::Sites));
        assert_eq!(directory(Scope::SiteController, "source-objects"), Some(Scope::SiteSourceObjects));
        assert_eq!(owner(Scope::SiteSourceObjects, &hash), Some(Owner::Sites));
        assert_eq!(directory(Scope::SiteController, "code-images"), Some(Scope::SiteImages));
        assert_eq!(directory(Scope::SiteImages, &hash), Some(Scope::SiteProjectImages));
        assert_eq!(owner(Scope::SiteProjectImages, &format!("{hash}.png")), Some(Owner::Sites));
        assert_eq!(directory(Scope::SiteController, "file-reviews"), Some(Scope::SiteFileReviews));
        assert_eq!(directory(Scope::SiteFileReviews, &format!("comparison-123-{site}")), Some(Scope::SiteComparison));
        assert_eq!(owner(Scope::SiteComparison, "rows"), Some(Owner::Sites));
        assert_eq!(directory(Scope::SiteComparison, "projects"), None);
        assert_eq!(directory(Scope::SiteController, "target"), None);
        assert_eq!(directory(Scope::SiteBundles, "backup"), None);
        assert_eq!(directory(Scope::Images, "project"), None);
        assert_eq!(
            directory(Scope::Images, &"a".repeat(64)),
            Some(Scope::ProjectImages)
        );
        assert_eq!(directory(Scope::Work, "backups"), None);
        assert_eq!(directory(Scope::WorkData, ".git"), None);
        assert_eq!(owner(Scope::Sources, &"a".repeat(64)), Some(Owner::Sources));
        assert_eq!(owner(Scope::Sources, "other"), None);
        assert_eq!(owner(Scope::ProjectImages, "foreign.png"), None);
        assert_eq!(StorageReport::default().rows().count(), 8);
    }
}
