mod git_inventory {
    use super::*;
    include!("closed_exec_git_inventory.rs");
}

pub(in super::super::super) use git_inventory::EditStamp;

/// Keep Git's metadata pinned only during the actual check or write. A
/// foreground editor retains a stamp, never a long-lived Git lock.
pub(in super::super::super) struct EditLease {
    inventory: git_inventory::Inventory,
    pub(in super::super::super) stamp: EditStamp,
}

impl EditLease {
    pub(in super::super::super) fn open(
        roots: &OrdinarySourceRoots, location: &str, root: &File,
        project: &Value, deadline: Instant,
    ) -> Result<Self> {
        let mut inventory = git_inventory::Inventory::open(roots, location, root, deadline)?;
        let stamp = inventory.edit_stamp(project, roots, deadline)?;
        inventory.verify_before(roots, deadline)?;
        Ok(Self { inventory, stamp })
    }
    pub(in super::super::super) fn verify(&self, roots: &OrdinarySourceRoots, deadline: Instant) -> Result<()> {
        self.inventory.verify_before(roots, deadline)
    }
}

// Keep the names observed before Git filtering with the directory handles
// that are rechecked by verify(). A file missing from files_json may merely
// be ignored, or live below a directory we did not enter.
type DirectoryListings<H> = BTreeMap<String, (H, BTreeMap<String, bool>)>;

fn confirmed_absent<H>(listings: &DirectoryListings<H>, path: &str) -> bool {
    if path.contains(['\\', ':', '\0'])
        || path.split('/').any(|s| matches!(s, "" | "." | "..") || excluded(s))
    {
        return false;
    }
    let mut parent = "";
    for name in path.split('/') {
        let Some((_, entries)) = listings.get(parent) else { return false };
        match entries.get(name) {
            None => {
                // A differently cased entry could be the same Windows path.
                return !entries.keys().any(|candidate| {
                    if candidate.is_ascii() && name.is_ascii() {
                        candidate.eq_ignore_ascii_case(name)
                    } else {
                        same_path(candidate, name)
                    }
                });
            }
            Some(false) => return false,
            Some(true) => {
                let len = parent.len() + usize::from(!parent.is_empty()) + name.len();
                parent = &path[..len];
            }
        }
    }
    false
}

// The ordinary source object directory is an immutable SHA-256 store. Review
// hashes the workspace without adding content. Admission and completion pin
// verified existing objects or publish new ones atomically, without replacement.
pub(super) struct TurnCapture {
    workspace: OrdinaryModelWorkspace,
    listings: DirectoryListings<File>,
    complete_walk: bool,
    pub(super) unverified_sibling: bool,
    held: Vec<File>,
    objects: Option<File>,
    missing_objects: BTreeMap<String, usize>,
    git: git_inventory::Inventory,
    bytes: usize,
    inline: InlineBudget,
    pub(super) revision: String,
    pub(super) files_json: Value,
    pub(super) skipped_untracked: bool,
}

#[derive(Clone, Copy)]
enum CaptureScope<'a> {
    All,
    Recovery,
    Finished,
    Draft(&'a [String]),
    Report(&'a std::collections::BTreeSet<&'a str>),
}

impl CaptureScope<'_> {
    fn includes(self, path: &str, directory: bool) -> bool {
        let under = |name: &str| directory && name.strip_prefix(path).is_some_and(|s| s.starts_with('/'));
        match self {
            Self::All | Self::Recovery | Self::Finished => true,
            Self::Draft(paths) => super::super::super::draft_files::allowed_path(path)
                && (paths.is_empty() || paths.iter().any(|p| p == path || under(p))),
            // The report reader needs complete file bytes, including files
            // outside the smaller, user-selected draft context budget.
            Self::Report(paths) => if directory {
                paths.iter().any(|p| under(p))
            } else {
                paths.contains(path)
            },
        }
    }

    fn visit(
        self, git: &git_inventory::Inventory, path: &str, directory: bool,
        unverified_sibling: &mut bool,
    ) -> bool {
        let selected = self.includes(path, directory);
        // A mark still requires a strict checkout. Flag a known blocker from
        // the names already listed along the selected path, without opening
        // any sibling or expanding the scope of this read-only observation.
        if !selected && matches!(self, Self::Report(_)) && !*unverified_sibling {
            *unverified_sibling = !matches!(git.inclusion(path, directory), Ok(Some(_)));
        }
        selected
    }
}

impl TurnCapture {
    pub(super) fn inspect_index(roots: &OrdinarySourceRoots, location: &str, deadline: Instant) -> Result<(Option<(usize,bool)>,Option<bool>,Option<usize>,Option<(usize,Vec<(String,u8)>)>)> {
        let workspace = roots.hold_project_workspace(location)?;
        let root = held_root(roots,&workspace)?;
        let mut inventory = git_inventory::Inventory::open_status(roots,location,&root,deadline)?;
        let conflicts = inventory.conflict_preview();
        let (tracked, staged, untracked) = if conflicts.as_ref().is_some_and(|(count,_)| *count > 0) {
            (None, None, None)
        } else if inventory.has_special_index_modes() {
            // Scan regular tracked paths only. An incomplete scan may prove
            // a difference but cannot report a match. Do not walk untracked
            // paths through a submodule or link.
            (inventory.indexed_working_bytes(roots,&root,deadline).ok(),
             inventory.staged_status(roots,deadline).ok(), None)
        } else {
            (inventory.indexed_working_bytes(roots,&root,deadline).ok(),
             inventory.staged_status(roots,deadline).ok(), inventory.untracked_status(roots,&root,deadline).ok())
        };
        roots.check_project_workspace(&workspace)?;
        inventory.verify_before(roots, deadline)?;
        Ok((tracked,staged,untracked,conflicts))
    }

    pub(super) fn git_commit_history(
        roots: &OrdinarySourceRoots, root: &str, head: &str, start: usize, deadline: Instant,
    ) -> Result<crate::ordinary_profile::GitHistoryPage> {
        let workspace = roots.hold_project_workspace(root)?;
        let held = held_root(roots, &workspace)?;
        let mut inventory = git_inventory::Inventory::open_comparison(roots, root, &held, deadline)?;
        let result = inventory.commit_history(roots, head, start, deadline)?;
        roots.check_project_workspace(&workspace)?;
        inventory.verify_before(roots, deadline)?;
        Ok(result)
    }

    pub(super) fn discover_commit_changes(roots:&OrdinarySourceRoots, root:&str, base:&str, tip:&str, deadline:Instant) -> Result<Vec<String>> {
        let workspace=roots.hold_project_workspace(root)?;
        let held=held_root(roots,&workspace)?;
        let mut inventory=git_inventory::Inventory::open_comparison(roots,root,&held,deadline)?;
        let result=inventory.discover_commit_changes(roots,base,tip,deadline)?;
        roots.check_project_workspace(&workspace)?; inventory.verify_before(roots,deadline)?; Ok(result)
    }

    pub(super) fn compare_git_commits(
        roots: &OrdinarySourceRoots, root: &str, path: &str,
        base: &str, tip: &str, deadline: Instant,
    ) -> Result<crate::ordinary_profile::GitCommitComparison> {
        let workspace = roots.hold_project_workspace(root)?;
        let held = held_root(roots, &workspace)?;
        let mut inventory = git_inventory::Inventory::open_comparison(roots, root, &held, deadline)?;
        let result = inventory.compare_commits(roots, path, base, tip, deadline)?;
        roots.check_project_workspace(&workspace)?;
        inventory.verify_before(roots, deadline)?;
        Ok(result)
    }

    pub(super) fn review_git_commit(
        roots: &OrdinarySourceRoots, project: &Value, draft: &crate::ordinary_profile::GitCommitDraft,
        publish: Option<&crate::ordinary_profile::GitCommitReview>,
        object_pins: &mut Vec<std::fs::File>,
        deadline: Instant,
    ) -> Result<crate::ordinary_profile::GitCommitReview> {
        let location = project["root"].as_str().ok_or(Unsupported)?;
        let workspace = roots.hold_project_workspace(location)?;
        let root = held_root(roots, &workspace)?;
        let mut inventory = git_inventory::Inventory::open_comparison(roots, location, &root, deadline)?;
        let stamp = inventory.edit_stamp(project, roots, deadline)?;
        let review = inventory.review_commit(roots, &stamp, draft, publish, object_pins, deadline)?;
        roots.check_project_workspace(&workspace)?;
        Ok(review)
    }

    pub(super) fn apply_git_index_change(
        roots: &OrdinarySourceRoots, project: &Value, path: &str, token: [u8; 32], action: IndexAction,
        deadline: Instant, confirm: impl Fn() -> bool,
    ) -> Result<()> {
        let location = project["root"].as_str().ok_or(Unsupported)?;
        let workspace = roots.hold_project_workspace(location)?;
        let root = held_root(roots, &workspace)?;
        let mut inventory = git_inventory::Inventory::open_comparison(roots, location, &root, deadline)?;
        let staging = action != IndexAction::Unstage;
        let review = inventory.compare_file(roots, &root, path, action == IndexAction::StageNew, deadline)?;
        let fresh = if staging { review.stage_token } else { review.unstage_token };
        if fresh != Some(token) { return Err(Stale); }
        let stamp = inventory.edit_stamp(project, roots, deadline)?;
        inventory.publish_reviewed_change(roots, stamp, staging, deadline, || {
            roots.check_project_workspace(&workspace).is_ok() && confirm()
        })
    }

    pub(super) fn compare_git_file(roots: &OrdinarySourceRoots, location: &str, path: &str, new_file: bool, deadline: Instant)
        -> Result<GitComparisonData> {
        let workspace = roots.hold_project_workspace(location)?;
        let root = held_root(roots,&workspace)?;
        let mut inventory = git_inventory::Inventory::open_comparison(roots,location,&root,deadline)?;
        let result = inventory.compare_file(roots,&root,path,new_file,deadline)?;
        roots.check_project_workspace(&workspace)?;
        inventory.verify_before(roots, deadline)?;
        Ok(result)
    }

    pub(super) fn inspect_git_conflict(roots:&OrdinarySourceRoots, location:&str, path:&str,
        reviewed:u8, page:Option<usize>, expected:Option<&str>, deadline:Instant) -> Result<crate::ordinary_profile::GitConflictStages> {
        let workspace=roots.hold_project_workspace(location)?;
        let root=held_root(roots,&workspace)?;
        let mut inventory=git_inventory::Inventory::open_comparison(roots,location,&root,deadline)?;
        if let Some(start)=page {
            let page = inventory.conflict_page(roots, start, expected, deadline)?;
            if !page.paths.iter().any(|(name,mask)|name==path && *mask==reviewed) {return Err(Stale);}
        }
        let result=inventory.inspect_conflict(roots,path,reviewed,expected,deadline)?;
        roots.check_project_workspace(&workspace)?;
        inventory.verify_before(roots,deadline)?;
        Ok(result)
    }

    pub(super) fn git_conflict_page(roots:&OrdinarySourceRoots, location:&str, start:usize,
        expected:Option<&str>, deadline:Instant) -> Result<crate::ordinary_profile::GitConflictPage> {
        let workspace=roots.hold_project_workspace(location)?;
        let root=held_root(roots,&workspace)?;
        let mut inventory=git_inventory::Inventory::open_comparison(roots,location,&root,deadline)?;
        let result=inventory.conflict_page(roots,start,expected,deadline)?;
        roots.check_project_workspace(&workspace)?;
        inventory.verify_before(roots,deadline)?;
        Ok(result)
    }

    pub(super) fn changed_git_files(roots:&OrdinarySourceRoots, location:&str, deadline:Instant) -> Result<(Vec<String>,bool)> {
        let workspace=roots.hold_project_workspace(location)?;
        let root=held_root(roots,&workspace)?;
        let mut inventory=git_inventory::Inventory::open_comparison(roots,location,&root,deadline)?;
        let result=inventory.changed_files(roots,&root,deadline)?;
        roots.check_project_workspace(&workspace)?;
        inventory.verify_before(roots, deadline)?;
        Ok(result)
    }

    pub(super) fn changed_git_files_page(roots:&OrdinarySourceRoots, location:&str, start:usize, expected:Option<&str>, deadline:Instant) -> std::result::Result<(Vec<String>,bool,bool,String), crate::ordinary_profile::ChangedFilesPageError> {
        let workspace=roots.hold_project_workspace(location)?;
        let root=held_root(roots,&workspace)?;
        let mut inventory=git_inventory::Inventory::open_comparison(roots,location,&root,deadline)?;
        let result=inventory.changed_files_page(roots,&root,start,expected,deadline)?;
        roots.check_project_workspace(&workspace)?; inventory.verify_before(roots, deadline)?;
        Ok(result)
    }

    pub(super) fn objects_available(&self) -> bool {
        self.missing_objects.is_empty()
    }
    pub(super) fn open(
        roots: &OrdinarySourceRoots,
        location: &str,
        deadline: Instant,
    ) -> Result<Self> {
        Self::open_scope(roots, location, deadline, None)
    }

    pub(super) fn open_scope(
        roots: &OrdinarySourceRoots,
        location: &str,
        deadline: Instant,
        context_paths: Option<&[String]>,
    ) -> Result<Self> {
        Self::capture_scope(roots, location, deadline, context_paths.map_or(CaptureScope::All, CaptureScope::Draft))
    }

    // Only the post-turn report can omit an unverified new file. Approval,
    // draft context, undo and editing continue to require strict capture.
    pub(super) fn finished(
        roots: &OrdinarySourceRoots, location: &str, deadline: Instant, before: &Value,
    ) -> Result<Self> {
        let existing = before.as_object().ok_or(Unsupported)?;
        let after = Self::capture_scope(roots, location, deadline, CaptureScope::Finished)?;
        // Do not turn a changed ignore rule into a deletion in the run ledger.
        for path in existing.keys() {
            if Instant::now() >= deadline || (after.files_json.get(path).is_none()
                && !confirmed_absent(&after.listings, path))
            {
                return Err(Unsupported);
            }
        }
        Ok(after)
    }

    pub(super) fn matches_after(&self, row: &Value) -> bool {
        let Some(path) = row["path"].as_str() else { return false };
        let Some(files) = self.files_json.as_object() else { return false };
        match files.get(path) {
            Some(current) => row["afterHash"].is_string() && current["hash"] == row["afterHash"],
            None => self.complete_walk && row.get("afterHash").is_some_and(Value::is_null)
                && confirmed_absent(&self.listings, path),
        }
    }

    pub(super) fn recovered_navigation(
        roots: &OrdinarySourceRoots, location: &str, deadline: Instant,
    ) -> Result<Self> {
        Self::capture_scope(roots, location, deadline, CaptureScope::Recovery)
    }

    pub(super) fn report_files(
        roots: &OrdinarySourceRoots, location: &str, deadline: Instant, paths: &std::collections::BTreeSet<&str>,
    ) -> Result<Self> {
        if paths.is_empty() || paths.len() > 100 { return Err(Unsupported); }
        Self::capture_scope(roots, location, deadline, CaptureScope::Report(paths))
    }

    fn capture_scope(
        roots: &OrdinarySourceRoots, location: &str, deadline: Instant,
        scope: CaptureScope<'_>,
    ) -> Result<Self> {
        let workspace = roots.hold_project_workspace(location)?;
        let root = held_root(roots, &workspace)?;
        let git = git_inventory::Inventory::open(roots, location, &root, deadline)?;
        let data = roots.controller_directory();
        let objects = optional_leaf(data, "source-objects", false)?;
        let mut source = Self {
            workspace,
            listings: BTreeMap::new(),
            complete_walk: matches!(scope, CaptureScope::All | CaptureScope::Finished),
            unverified_sibling: false,
            held: Vec::new(),
            objects,
            missing_objects: BTreeMap::new(),
            git,
            bytes: 0,
            inline: InlineBudget::default(),
            revision: String::new(),
            files_json: json!({}),
            skipped_untracked: false,
        };
        source.walk(root, "", 0, deadline, scope)?;
        let mut paths: Vec<_> = source
            .files_json
            .as_object()
            .ok_or(Unsupported)?
            .keys()
            .collect();
        paths.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
        let mut digest = Sha256::new();
        for path in paths {
            digest.update(path.as_bytes());
            digest.update([0]);
            digest.update(
                source.files_json[path]["hash"]
                    .as_str()
                    .ok_or(Unsupported)?
                    .as_bytes(),
            );
            digest.update([0]);
        }
        source.revision = format!("{:x}", digest.finalize());
        source.verify(roots, deadline)?;
        Ok(source)
    }
    fn walk(&mut self, parent: File, prefix: &str, depth: usize, deadline: Instant, scope: CaptureScope<'_>) -> Result<()> {
        if depth > 16 || Instant::now() >= deadline || self.listings.len() + depth + self.files_json.as_object().ok_or(Unsupported)?.len() >= SOURCE_ENTRIES
        {
            return Err(Unsupported);
        }
        self.git.check_directory(&parent, prefix, deadline)?;
        let entries = names(&parent, false, deadline)?;
        for (name, is_dir) in self.inline.siblings(&entries) {
            if Instant::now() >= deadline || self.listings.len() + depth + self.files_json.as_object().ok_or(Unsupported)?.len() >= SOURCE_ENTRIES {
                return Err(Unsupported);
            }
            let path = if prefix.is_empty() {
                name.clone()
            } else {
                format!("{prefix}/{name}")
            };
            if !scope.visit(&self.git, &path, *is_dir, &mut self.unverified_sibling) { continue; }
            if matches!(scope, CaptureScope::Recovery) && !self.git.tracked_for_recovery(&path, *is_dir)? {
                continue;
            }
            if let CaptureScope::Finished = scope {
                match self.git.inclusion(&path, *is_dir)? {
                    Some(true) => {}
                    Some(false) => continue,
                    None => {
                        // Do not open, save, or disclose the file or its name.
                        self.skipped_untracked = true;
                        continue;
                    }
                }
            } else if !self.git.include(&path, *is_dir)? {
                continue;
            }
            if path.len() > 1024 {
                return Err(Unsupported);
            }
            if *is_dir {
                let child = open_relative(&parent, name, false, false)?;
                check_directory(&child)?;
                self.walk(child, &path, depth + 1, deadline, scope)?;
                continue;
            }
            let (file, bytes) = if matches!(scope, CaptureScope::Draft(_)) {
                let file = optional_leaf(&parent, name, true)?.ok_or(Stale)?;
                if file.metadata().map_err(|_| Stale)?.len() > 96_000 { continue; }
                let bytes = bounded_bytes(&file, 96_000)?;
                (file, bytes)
            } else {
                contents(&parent, name, 2 * 1024 * 1024)?
            };
            self.bytes += bytes.len();
            if self.bytes > 16 * 1024 * 1024 {
                return Err(Unsupported);
            }
            let hash = format!("{:x}", Sha256::digest(&bytes));
            let text = std::str::from_utf8(&bytes)
                .ok()
                .filter(|s| !s.contains('\0'));
            let mut row = json!({"hash":hash,"binary":text.is_none(),"size":bytes.len()});
            if let Some(text) = text {
                row["object"] = json!(hash);
                if self.inline.include(bytes.len())? {
                    row["text"] = json!(text);
                }
                let existing = match &self.objects {
                    Some(dir) => store_blob(dir, &hash, &bytes, false)?,
                    None => None,
                };
                if let Some(blob) = existing {
                    self.held.push(blob);
                } else {
                    self.missing_objects.entry(hash).or_insert(self.held.len());
                }
            } else {
                row["text"] = json!("");
            }
            self.files_json[&path] = row;
            self.held.push(file);
        }
        if self.listings.insert(prefix.to_owned(), (parent, entries)).is_some() {
            return Err(Stale);
        }
        Ok(())
    }
    pub(super) fn publish_objects(
        &mut self,
        roots: &OrdinarySourceRoots,
        deadline: Instant,
    ) -> Result<()> {
        self.verify(roots, deadline)?;
        if self.missing_objects.is_empty() {
            return Ok(());
        }
        let data = roots.controller_directory();
        if self.objects.is_none() {
            self.objects = Some(match open_relative(data, "source-objects", true, false) {
                Ok(dir) => {
                    check_directory(&dir)?;
                    dir
                }
                Err(ProfileError::Collision) => {
                    optional_leaf(data, "source-objects", false)?.ok_or(Stale)?
                }
                Err(error) => return Err(error.into()),
            });
        }
        let dir = self.objects.as_ref().ok_or(Stale)?;
        for (hash, source) in &self.missing_objects {
            if Instant::now() >= deadline {
                return Err(Stale);
            }
            let bytes = bounded_bytes(&self.held[*source], 2 * 1024 * 1024)?;
            if format!("{:x}", Sha256::digest(&bytes)) != *hash {
                return Err(Stale);
            }
            self.held
                .push(store_blob(dir, hash, &bytes, true)?.ok_or(Stale)?);
        }
        self.verify(roots, deadline)
    }
    pub(super) fn verify(&self, roots: &OrdinarySourceRoots, deadline: Instant) -> Result<()> {
        roots.check_project_workspace(&self.workspace)?;
        self.git.verify(roots)?;
        for (dir, entries) in self.listings.values() {
            if names(dir, false, deadline)? != *entries {
                return Err(Stale);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod snapshot_budget_tests {
    use super::*;

    #[test]
    fn review_deletion_requires_absence_before_git_filtering() {
        // These are the directory listings before Git filtering. Neither
        // local.txt nor ignored/ has any entry in the captured content.
        let mut listings: DirectoryListings<()> = BTreeMap::from([
            (String::new(), ((), BTreeMap::from([
                ("src".into(), true),
                ("ignored".into(), true),
                ("local.txt".into(), false),
            ]))),
            ("src".into(), ((), BTreeMap::from([("new.txt".into(), false)]))),
        ]);
        assert!(confirmed_absent(&listings, "old.txt"));
        assert!(confirmed_absent(&listings, "src/old.txt"));
        assert!(confirmed_absent(&listings, "removed/sub/file.txt"));
        for path in [
            "local.txt", "LOCAL.TXT", "src/new.txt", "src/NEW.txt", "ignored/previous.txt",
            "ignored", "src", "local.txt/child", ".env", "vendor/library.rs", "../other",
        ] {
            assert!(!confirmed_absent(&listings, path), "{path}");
        }
        // Restoring a deleted file under an ignore rule must invalidate its
        // old review mark even though there are still no captured bytes.
        listings.get_mut("src").unwrap().1.insert("old.txt".into(), false);
        assert!(!confirmed_absent(&listings, "src/old.txt"));
    }

    #[test]
    fn review_deletion_requires_a_verified_parent_or_missing_ancestor() {
        let mut listings = DirectoryListings::<()>::new();
        assert!(!confirmed_absent(&listings, "src/a/file.rs"));
        listings.insert(String::new(), ((), BTreeMap::from([("src".into(), true)])));
        assert!(!confirmed_absent(&listings, "src/a/file.rs"));
        listings.insert("src".into(), ((), BTreeMap::from([("a".into(), true)])));
        assert!(!confirmed_absent(&listings, "src/a/file.rs"));
        listings.insert("src/a".into(), ((), BTreeMap::new()));
        assert!(confirmed_absent(&listings, "src/a/file.rs"));
        assert!(!confirmed_absent(&listings, "src/a/.git/config"));
    }

    #[test]
    fn review_scope_checks_exact_files_and_ancestor_boundaries() {
        let paths=std::collections::BTreeSet::from(["src/a.rs","docs/en/usage.md"]);
        let scope=CaptureScope::Report(&paths);
        for dir in ["src", "docs", "docs/en"] { assert!(scope.includes(dir,true)); }
        for file in paths.iter() { assert!(scope.includes(file,false)); }
        for other in ["sr", "src/b.rs", "docs/e", "src/a.rs/extra", "docs/en-old"] {
            assert!(!scope.includes(other,true) && !scope.includes(other,false));
        }
        assert!(!scope.includes("src",false) && !scope.includes("src/a.rs",true));
    }

    #[test]
    fn source_snapshot_overflow_keeps_small_files_in_english_order() {
        let mut budget = InlineBudget::default();
        let names = BTreeMap::from([("Zoo".to_owned(),false),("Éclair".to_owned(),true),("alpha".to_owned(),false)]);
        let ordered: Vec<_> = budget.siblings(&names).into_iter().map(|(n,_)|n.as_str()).collect();
        assert_eq!(ordered,["alpha","Éclair","Zoo"]);
        for _ in 0..7 {assert!(budget.include(128*1024).unwrap());}
        assert!(!budget.include(128*1024+1).unwrap());
        assert!(budget.include(128*1024-5).unwrap());
        assert!(!budget.include(6).unwrap());
        assert!(budget.include(5).unwrap());
        assert!(!budget.include(1).unwrap());
        assert!(budget.include(0).unwrap());
    }

    #[test]
    fn source_snapshot_ambiguous_collation_never_guesses_at_overflow() {
        let mut budget = InlineBudget::default();
        let names=BTreeMap::from([("é".to_owned(),true),("e\u{301}".to_owned(),false)]);
        assert_eq!(budget.siblings(&names).len(),2);
        assert!(budget.ambiguous_order);
        for _ in 0..8 {assert!(budget.include(128*1024).unwrap());}
        assert!(budget.include(1).is_err());
    }
}
