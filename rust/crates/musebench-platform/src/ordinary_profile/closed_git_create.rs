use super::*;
use crate::process::LocalGitStep as Step;
use std::io::Write;
mod images {
    include!("closed_git_images.rs");
}
mod tree {
    include!("closed_git_tree.rs");
}
use images::GitImages;

pub(super) fn advance_reviewed_branch(
    roots: &OrdinarySourceRoots,
    checkout: &mut managed_checkout::ManagedCheckout,
    path: &str,
    review: &crate::ordinary_profile::GitCommitReview,
    draft: &crate::ordinary_profile::GitCommitDraft,
    deadline: Instant,
) -> Result<()> {
    let tools = GitImages::acquire(roots, deadline)?;
    let (common, admin) = (dos(&checkout.common)?, dos(&checkout.admin)?);
    checkout.release_loose_tip(&review.branch)?;
    let outcome = tools.run(Path::new(path), &admin, &common,
        Step::PublishReviewed {
            branch: &review.branch, parent: &review.parent, commit: &review.commit,
            name: &draft.name, email: &draft.email,
        }, deadline, || Instant::now() < deadline && checkout.verify(roots).is_ok()
            && matches!(optional_leaf(&checkout.admin, "locked", true), Ok(None)));
    if !matches!(outcome, Ok((0, _))) { return Err(Unknown); }
    let after = managed_checkout::ManagedCheckout::open(roots, path).map_err(|_| Unknown)?;
    if after.head != review.commit || after.record() != checkout.record() {
        return Err(Unknown);
    }
    Ok(())
}
use tree::{GitRepository, TreeFile};
include!("closed_git_recovery.rs");

pub(super) fn hash(s: &str) -> bool {
    s.len() == 40
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
pub(super) fn branch(s: &str) -> bool {
    s.len() <= 100
        && !s.is_empty()
        && !s.starts_with('-')
        && !s.contains("..")
        && s.split('/').all(|n| {
            !n.is_empty()
                && !n.starts_with('.')
                && !n.ends_with('.')
                && !n.ends_with(".lock")
                && n.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
        })
}
fn text(raw: Vec<u8>) -> Result<String> {
    String::from_utf8(raw)
        .map(|v| v.trim_end_matches(['\r', '\n']).to_owned())
        .map_err(|_| Unsupported)
}
fn child(parent: &File, name: &str) -> Result<File> {
    if let Some(f) = optional_leaf(parent, name, false)? {
        return Ok(f);
    }
    match open_relative(parent, name, true, false) {
        Ok(f) => {
            check_directory(&f)?;
            Ok(f)
        }
        Err(ProfileError::Collision) => optional_leaf(parent, name, false)?.ok_or(Stale),
        Err(e) => Err(e.into()),
    }
}
fn dos_spelling(path: &str) -> Result<PathBuf> {
    let path = PathBuf::from(path.strip_prefix(r"\\?\").ok_or(Unsupported)?);
    // Stripping the extended prefix from a UNC spelling produces a relative
    // `UNC\server` path. Never allow a pinned root to turn into a relative path.
    if !path.is_absolute() { return Err(Unsupported); }
    Ok(path)
}
fn dos(file: &File) -> Result<PathBuf> {
    dos_spelling(&normalized_path(file, 0)?)
}
#[cfg(test)]
mod dos_spelling_tests {
    use super::dos_spelling;
    #[test]
    fn rejects_relative_and_extended_unc_spelling() {
        assert!(dos_spelling(r"\\?\C:\project").is_ok());
        assert!(dos_spelling(r"\\?\UNC\server\share").is_err());
        assert!(dos_spelling(r"\\?\relative").is_err());
        assert!(dos_spelling(r"C:\project").is_err());
    }
}

fn uuid() -> Result<String> {
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).map_err(|_| Unsupported)?;
    b[6] = b[6] & 15 | 64;
    b[8] = b[8] & 63 | 128;
    let hex = b.iter().map(|n| format!("{n:02x}")).collect::<String>();
    Ok(format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    ))
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum RecordCheckpoint { BeforePublish, AfterPublish }

fn save_record(dir: &File, row: &Value, previous: Option<&[u8]>) -> Result<Vec<u8>> {
    save_record_checked(dir, row, previous, |_| Ok(()))
}

fn save_record_checked(dir: &File, row: &Value, previous: Option<&[u8]>,
    mut checkpoint: impl FnMut(RecordCheckpoint) -> Result<()>) -> Result<Vec<u8>> {
    let id = row["id"].as_str().ok_or(Unsupported)?;
    let leaf = format!("{id}.json");
    let raw = serde_json::to_vec_pretty(row).map_err(|_| Unsupported)?;
    let stage_name = format!("{}.managed.tmp", uuid()?);
    let mut stage = ordinary_appearance_store::open_fixed(dir, &stage_name, true)?;
    let stage_id = file_identity(&stage).map_err(|_| Unknown)?;
    check_regular(&stage, stage_id).map_err(|_| Unknown)?;
    let mut publication_attempted = false;
    let result = (|| {
        stage
            .write_all(&raw)
            .and_then(|_| stage.sync_all())
            .map_err(|_| Stale)?;
        checkpoint(RecordCheckpoint::BeforePublish)?;
        let old = optional_leaf(dir, &leaf, true)?;
        match (previous, old) {
            (None, None) => {
                publication_attempted = true;
                fresh_controller::rename_new(&stage, &leaf).map_err(|_| Unknown)?;
            }
            (Some(expected), Some(file)) if bounded_bytes(&file, 32768)? == expected => {
                drop(file);
                publication_attempted = true;
                ordinary_appearance_store::replace_worktree_record(&stage, id)
                    .map_err(|_| Unknown)?;
            }
            _ => return Err(Stale),
        }
        checkpoint(RecordCheckpoint::AfterPublish).map_err(|_| Unknown)?;
        Ok(())
    })();
    // A failed rename may have published the open handle. Never delete it
    // after publication was attempted; leave any uncertain stage for review.
    if result.is_err() && !publication_attempted && mark_delete_on_close(&stage).is_err() {
        return Err(Unknown);
    }
    result?;
    drop(stage);
    let post = optional_leaf(dir, &leaf, true).map_err(|_| Unknown)?.ok_or(Unknown)?;
    if file_identity(&post).map_err(|_| Unknown)? != stage_id
        || bounded_bytes(&post, 32768).map_err(|_| Unknown)? != raw {
        return Err(Unknown);
    }
    Ok(raw)
}

#[cfg(test)]
mod record_cleanup_tests {
    use super::*;
    #[test]
    fn interrupted_record_publication_preserves_or_reports_uncertainty() {
        let mut nonce = [0u8; 16];
        getrandom::fill(&mut nonce).unwrap();
        let path = std::env::temp_dir().join(format!("muse-git-fault-{:032x}", u128::from_be_bytes(nonce)));
        std::fs::create_dir(&path).unwrap();
        let chain = pin_existing(&path).unwrap();
        let dir = &chain.last().file;
        let original = serde_json::json!({"id":"00000000-0000-4000-8000-000000000001","status":"creating"});
        let updated = serde_json::json!({"id":"00000000-0000-4000-8000-000000000001","status":"ready"});
        let raw = save_record(dir, &original, None).unwrap();
        let leaf = path.join("00000000-0000-4000-8000-000000000001.json");
        let before = save_record_checked(dir, &updated, Some(&raw), |point|
            if point == RecordCheckpoint::BeforePublish { Err(Stale) } else { Ok(()) });
        assert_eq!(before, Err(Stale));
        assert_eq!(std::fs::read(&leaf).unwrap(), raw);
        assert_eq!(std::fs::read_dir(&path).unwrap().count(), 1);
        let after = save_record_checked(dir, &updated, Some(&raw), |point|
            if point == RecordCheckpoint::AfterPublish { Err(Stale) } else { Ok(()) });
        assert_eq!(after, Err(Unknown));
        assert_eq!(serde_json::from_slice::<Value>(&std::fs::read(&leaf).unwrap()).unwrap(), updated);
        assert_eq!(std::fs::read_dir(&path).unwrap().count(), 1);
        drop(chain);
        std::fs::remove_file(leaf).unwrap();
        std::fs::remove_dir(path).unwrap();
    }

    #[test]
    fn stale_record_replacement_preserves_original_and_cleans_stage() {
        let mut nonce = [0u8; 16];
        getrandom::fill(&mut nonce).unwrap();
        let path = std::env::temp_dir().join(format!("muse-git-record-{:032x}", u128::from_be_bytes(nonce)));
        std::fs::create_dir(&path).unwrap();
        let chain = pin_existing(&path).unwrap();
        let row = serde_json::json!({"id":"00000000-0000-4000-8000-000000000001","status":"creating"});
        let original = save_record(&chain.last().file, &row, None).unwrap();
        assert!(save_record(&chain.last().file, &row, Some(b"stale")).is_err());
        let leaf = path.join("00000000-0000-4000-8000-000000000001.json");
        assert_eq!(std::fs::read(&leaf).unwrap(), original);
        assert_eq!(std::fs::read_dir(&path).unwrap().count(), 1);
        drop(chain);
        std::fs::remove_file(leaf).unwrap();
        std::fs::remove_dir(path).unwrap();
    }
}
// While the reviewed files and their directories are pinned, reject extra
// names as well. A valid Git index alone would miss newly added working files.
fn reviewed_layout(root: &File, prepared: &[TreeFile], deadline: Instant) -> Result<()> {
    let top = dos(root)?;
    let mut listings = std::collections::BTreeMap::new();
    listings.insert(top.clone(), BTreeSet::from([".git"]));
    for row in prepared {
        let mut parent = top.clone();
        for part in row.path.split('/') {
            listings.entry(parent.clone()).or_default().insert(part);
            parent.push(part);
        }
    }
    for (path, mut expected) in listings {
        if Instant::now() >= deadline {
            return Err(Stale);
        }
        for entry in std::fs::read_dir(path).map_err(|_| Stale)? {
            let name = entry.map_err(|_| Stale)?.file_name();
            if !expected.remove(name.to_str().ok_or(Stale)?) {
                return Err(Stale);
            }
        }
        if !expected.is_empty() {
            return Err(Stale);
        }
    }
    Ok(())
}
fn write_contents(root: &File, prepared: &[TreeFile], deadline: Instant) -> Result<Vec<File>> {
    reviewed_layout(root, &[], deadline)?;
    let mut held = Vec::new();
    for row in prepared {
        if Instant::now() >= deadline {
            return Err(Stale);
        }
        let mut dir = root.try_clone().map_err(|_| Stale)?;
        let mut parts = row.path.split('/').peekable();
        while let Some(name) = parts.next() {
            if parts.peek().is_some() {
                let next = child(&dir, name)?;
                held.push(dir);
                dir = next;
            } else {
                let mut file = open_relative(&dir, name, true, true)?;
                let id = file_identity(&file)?;
                check_regular(&file, id)?;
                file.write_all(&row.bytes)
                    .and_then(|_| file.sync_all())
                    .map_err(|_| Stale)?;
                drop(file);
                let file = optional_leaf(&dir, name, true)?.ok_or(Stale)?;
                if file_identity(&file)? != id || bounded_bytes(&file, 1048576)? != row.bytes {
                    return Err(Stale);
                }
                held.push(file);
            }
        }
        held.push(dir);
    }
    Ok(held)
}
// A v2 archive has three independent snapshots. The public branch starts
// at the original HEAD. Only working files are materialized in the checkout.
struct RecoveryIndex {
    commit: String,
    digest: [u8; 32],
    files: Vec<TreeFile>,
}

pub struct SavedGitCreation {
    profile: Arc<OrdinaryProfile>,
    project: String,
    task: Option<String>,
    root: String,
    file: Identity,
    stamp: DatabaseStamp,
    epoch: u64,
    tools: GitImages,
    branch: String,
    base: String,
    resolve: String,
    working_commit: String,
    index: Option<RecoveryIndex>,
    commit: String,
    common: Identity,
    config: [u8; 32],
    tree_digest: [u8; 32],
    new_id: String,
    destination: String,
    files: Vec<TreeFile>,
    archive: Option<RecoveryReview>,
    used: std::sync::atomic::AtomicBool,
}
impl SavedGitCreation {
    pub fn branch(&self) -> &str {
        &self.branch
    }
    pub fn base(&self) -> &str {
        &self.base
    }
    pub fn commit(&self) -> &str {
        &self.commit
    }
    pub fn root(&self) -> &str {
        &self.root
    }
    pub fn destination(&self) -> &str {
        &self.destination
    }
    pub fn recovery_index_commit(&self) -> Option<&str> {
        self.index.as_ref().map(|index| index.commit.as_str())
    }
    pub fn recovery_index_files(&self) -> impl Iterator<Item = (&str, &str, usize)> {
        self.index.iter().flat_map(|index| index.files.iter())
            .map(|file| (file.path.as_str(), file.oid.as_str(), file.bytes.len()))
    }
    pub fn recovery_source(&self) -> Option<(&str, &str, &str, bool)> {
        let review = self.archive.as_ref()?;
        Some((
            review.row["branch"].as_str()?,
            review.row["path"].as_str()?,
            &self.resolve,
            review.checkout_head.is_none(),
        ))
    }
    pub fn files(&self) -> impl Iterator<Item = (&str, &str, usize)> {
        self.files
            .iter()
            .map(|f| (f.path.as_str(), f.oid.as_str(), f.bytes.len()))
    }
    pub fn inspect(
        profile: Arc<OrdinaryProfile>,
        project: &str,
        task: Option<&str>,
        name: &str,
        base: &str,
        archive: Option<&SavedWorktreeChoice>,
        deadline: Instant,
    ) -> Result<Self> {
        let generated = if archive.is_some() && name.is_empty() {
            Some(format!("muse/recovered-{}", &uuid()?[..8]))
        } else {
            None
        };
        let name = generated.as_deref().unwrap_or(name);
        if !branch(name) || archive.is_none() && !(hash(base) || branch(base)) {
            return Err(Unsupported);
        }
        let roots = OrdinarySourceRoots::prepare(profile.clone())?;
        let (file, stamp, epoch, project_row) = read_closed_db(&roots, deadline, |db| {
            no_pending_session_open(&roots)?;
            Ok(target_for_checkout(
                db,
                Some(project),
                task,
                project,
                &Operation::Create("", ChatMode::Manual, None),
                archive.is_some(),
            )?
            .project)
        })?;
        let root = project_row["worktree"]["sourceRoot"]
            .as_str()
            .or_else(|| project_row["root"].as_str())
            .ok_or(Unsupported)?
            .to_owned();
        let repo = GitRepository::open(&roots, &root, deadline)?;
        let common = file_identity(&repo.common)?;
        let new_id = uuid()?;
        let destination = dos(&roots.handles.directories[1].file)?
            .join("worktrees")
            .join(repository_key(&repo)?)
            .join(&new_id);
        if destination.starts_with(&repo.root) {
            return Err(Unsupported);
        }
        let destination = destination.to_str().ok_or(Unsupported)?.to_owned();
        let tools = GitImages::acquire(&roots, deadline)?;
        let (archive, recovery_hold) = if let Some(row) = archive {
            if !row.matches_selection(project, task, file, &stamp, epoch)
                || row.branch().eq_ignore_ascii_case(name)
            {
                return Err(Stale);
            }
            let (review, hold) = RecoveryHold::bind(
                &roots, &repo, &project_row, row.original(), row.recovery_only(),
            )?;
            if review.checkout_head.as_deref().is_some_and(|v| v != row.commit()) {
                return Err(Stale);
            }
            (Some(review), Some(hold))
        } else {
            (None, None)
        };
        let reference = archive
            .as_ref()
            .and_then(|review| review.row["archiveRef"].as_str())
            .unwrap_or(base)
            .to_owned();
        let owner = || {
            roots.handles.code_write_epoch.load(Ordering::Acquire) == epoch
                && repo.verify(&roots).is_ok()
                && recovery_hold.as_ref().is_none_or(|hold| hold.valid(&roots))
        };
        let run = |cmd: Step<'_>| {
            tools.run(
                &repo.root,
                &repo.common_path,
                &repo.common_path,
                cmd,
                deadline,
                owner,
            )
        };
        if run(Step::BranchExists(name))?.0 != 1 {
            return Err(Unsupported);
        }
        let ok = |cmd: Step<'_>| {
            let (code, data) = run(cmd)?;
            if code == 0 {
                Ok(data)
            } else {
                Err(Unsupported)
            }
        };
        let config = Sha256::digest(ok(Step::Config)?).into();
        let commit = text(ok(Step::Resolve(&reference))?)?;
        if !hash(&commit)
            || archive
                .as_ref()
                .is_some_and(|review| review.row["archiveCommit"] != commit)
        {
            return Err(Stale);
        }
        let working_commit = commit;
        let encoded = ok(Step::Tree(&working_commit))?;
        let files = tree::raw_tree(&encoded, |oid| ok(Step::Blob(oid)))?;
        let layers = match &archive {
            Some(review) => archive_layers(&review.row, &ok)?,
            None => None,
        };
        let (commit, index) = if let Some((base, staged)) = layers {
            // A synthetic archive commit is never the new branch tip. Keeping
            // HEAD separate makes staged deletions and untracked files visible.
            if text(ok(Step::Resolve(&base))?)? != base {
                return Err(Stale);
            }
            let bytes = ok(Step::Tree(&staged))?;
            let index = RecoveryIndex {
                commit: staged,
                digest: Sha256::digest(&bytes).into(),
                files: tree::raw_tree(&bytes, |oid| ok(Step::Blob(oid)))?,
            };
            (base, Some(index))
        } else {
            (working_commit.clone(), None)
        };
        let basis = if archive.is_some() {
            commit.clone()
        } else {
            base.into()
        };
        if !owner() {
            return Err(Stale);
        }
        let plan = Self {
            profile,
            project: project.into(),
            task: task.map(str::to_owned),
            file,
            stamp,
            epoch,
            root,
            tools,
            branch: name.into(),
            base: basis,
            resolve: reference,
            working_commit,
            index,
            commit,
            common,
            config,
            tree_digest: Sha256::digest(&encoded).into(),
            new_id,
            destination,
            files,
            archive,
            used: false.into(),
        };
        plan.current(&roots)?;
        Ok(plan)
    }
    fn current(&self, roots: &OrdinarySourceRoots) -> Result<()> {
        let db = database_file(roots, 1)?;
        if file_identity(&db)? != self.file
            || database_stamp(&db)? != self.stamp
            || roots.handles.code_write_epoch.load(Ordering::Acquire) != self.epoch
        {
            return Err(Stale);
        }
        no_pending_session_open(roots)
    }
    pub fn create(&self, deadline: Instant) -> Result<String> {
        if self.used.swap(true, Ordering::AcqRel) {
            return Err(Stale);
        }
        let roots = OrdinarySourceRoots::prepare(self.profile.clone())?;
        self.current(&roots)?;
        let wrote = std::cell::Cell::new(false);
        let (_, _, _, (created, (dest, _held))) = read_closed_db(&roots, deadline, |db| {
            let proj = target_for_checkout(
                db,
                Some(&self.project),
                self.task.as_deref(),
                &self.project,
                &Operation::Create("", ChatMode::Manual, None),
                self.archive.is_some(),
            )?
            .project;
            if proj["worktree"]["sourceRoot"].as_str().or_else(|| proj["root"].as_str())
                != Some(self.root.as_str())
            {
                return Err(Stale);
            }
            let repo = GitRepository::open(&roots, &self.root, deadline)?;
            if file_identity(&repo.common)? != self.common {
                return Err(Stale);
            }
            let recovery_hold = if let Some(saved) = &self.archive {
                let (now, hold) = RecoveryHold::bind(
                    &roots, &repo, &proj, &saved.row, saved.checkout_head.is_none(),
                )?;
                if &now != saved {
                    return Err(Stale);
                }
                Some(hold)
            } else {
                None
            };
            let is_current = || {
                repo.verify(&roots).is_ok()
                    && self.current(&roots).is_ok()
                    && recovery_hold.as_ref().is_none_or(|hold| hold.valid(&roots))
            };
            let run = |step: Step<'_>| {
                self.tools.run(
                    &repo.root,
                    &repo.common_path,
                    &repo.common_path,
                    step,
                    deadline,
                    is_current,
                )
            };
            let same_config = || -> Result<bool> {
                let (code, raw) = run(Step::Config)?;
                Ok(code == 0 && <[u8; 32]>::from(Sha256::digest(raw)) == self.config)
            };
            if !is_current()
                || run(Step::BranchExists(&self.branch))?.0 != 1
                || !same_config()?
            {
                return Err(Stale);
            }
            let (code, resolved) = run(Step::Resolve(&self.resolve))?;
            if code != 0 || text(resolved)? != self.working_commit {
                return Err(Stale);
            }
            let (code, tree) = run(Step::Tree(&self.working_commit))?;
            if code != 0 || <[u8; 32]>::from(Sha256::digest(tree)) != self.tree_digest {
                return Err(Stale);
            }
            if let Some(review) = &self.archive {
                let layers = archive_layers(&review.row, &|step| {
                    let (code, bytes) = run(step)?;
                    if code != 0 { return Err(Stale); }
                    Ok(bytes)
                })?;
                if layers.as_ref().map(|(base, index)| (base, index))
                    != self.index.as_ref().map(|index| (&self.commit, &index.commit))
                {
                    return Err(Stale);
                }
            }
            if let Some(index) = &self.index {
                let (code, tree) = run(Step::Tree(&index.commit))?;
                if code != 0 || <[u8; 32]>::from(Sha256::digest(tree)) != index.digest {
                    return Err(Stale);
                }
            }
            let projects = &roots.handles.directories[1].file;
            if dos(projects)?.join("worktrees").starts_with(&self.root) {
                return Err(Unsupported);
            }
            let bucket = child(projects, "worktrees")?;
            let key = repository_key(&repo)?;
            let group = child(&bucket, &key)?;
            let id = self.new_id.clone();
            let to = dos(&group)?.join(&id);
            let to_str = to.to_str().ok_or(Unsupported)?;
            if to_str != self.destination
                || optional_leaf(&group, &id, false)?.is_some()
                || optional_leaf(&group, &format!("{id}.json"), true)?.is_some()
            {
                return Err(Stale);
            }
            if let Some(admins) = optional_leaf(&repo.common, "worktrees", false)? {
                if optional_leaf(&admins, &id, false)?.is_some() {
                    return Err(Stale);
                }
            }
            let now: String =
                db.query_row("SELECT strftime('%Y-%m-%dT%H:%M:%fZ','now')", [], |r| {
                    r.get(0)
                })?;
            let mut record = json!({"id":id,"branch":self.branch,"base":self.base,"commit":self.commit,"path":to_str,"sourceRoot":self.root,"createdAt":now,"status":"creating"});
            if let Some(saved) = &self.archive {
                record["recoveredFrom"] = saved.row["id"].clone();
            }
            if !is_current() {
                return Err(Stale);
            }
            let original = save_record(&group, &record, None)?;
            wrote.set(true);
            let job = (|| {
                let (code, _) = run(Step::Add {
                    branch: &self.branch,
                    destination: &to,
                    oid: &self.commit,
                })?;
                if code != 0 {
                    return Err(Unsupported);
                }
                let proof =
                    managed_checkout::ManagedCheckout::open_for_creation(&roots, to_str, true)?;
                if proof.record() != &record || proof.head != self.commit {
                    return Err(Stale);
                }
                let dest = optional_leaf(&group, &id, false)?.ok_or(Stale)?;
                let mut held = write_contents(&dest, &self.files, deadline)?;
                let admin = dos(&proof.admin)?;
                let (code, _) = self.tools.run(
                    &to,
                    &admin,
                    &repo.common_path,
                    Step::ReadTree(self.recovery_index_commit().unwrap_or(&self.commit)),
                    deadline,
                    || is_current() && proof.verify(&roots).is_ok(),
                )?;
                if code != 0 || !is_current() {
                    return Err(Stale);
                }
                let bytes = self.tools.read_index()?;
                let expected = self.index.as_ref().map_or(&self.files, |index| &index.files);
                tree::validate_index(&bytes, expected)?;
                let stage_name = format!("{}.managed.tmp", uuid()?);
                let mut stage =
                    ordinary_appearance_store::open_fixed(&proof.admin, &stage_name, true)?;
                let mut publication_attempted = false;
                let publish: Result<()> = (|| {
                    stage
                        .write_all(&bytes)
                        .and_then(|_| stage.sync_all())
                        .map_err(|_| Stale)?;
                    proof.verify(&roots)?;
                    if !is_current() {
                        return Err(Stale);
                    }
                    publication_attempted = true;
                    fresh_controller::rename_new(&stage, "index").map_err(|_| Unknown)?;
                    Ok(())
                })();
                if publish.is_err() && !publication_attempted {
                    let _ = mark_delete_on_close(&stage);
                }
                publish?;
                drop(stage);
                let index = optional_leaf(&proof.admin, "index", true)?.ok_or(Stale)?;
                if bounded_bytes(&index, bytes.len())? != bytes {
                    return Err(Stale);
                }
                if !same_config()? || !is_current() {
                    return Err(Stale);
                }
                reviewed_layout(&dest, &self.files, deadline)?;
                held.push(index);
                held.push(optional_leaf(&dest, ".git", true)?.ok_or(Stale)?);
                Ok((dest, held))
            })();
            let Ok(contents) = job else {
                record["status"] = json!("needs-attention");
                let _ = save_record(&group, &record, Some(&original));
                return Err(Unknown);
            };
            record["status"] = json!("ready");
            save_record(&group, &record, Some(&original)).map_err(|_| Unknown)?;
            Ok((record, contents))
        })
        .map_err(|e| if wrote.get() { Unknown } else { e })?;
        let choices = SavedWorktreeChoice::inspect(
            self.profile.clone(),
            &self.project,
            self.task.as_deref(),
            deadline,
        )
        .map_err(|_| Unknown)?;
        reviewed_layout(&dest, &self.files, deadline).map_err(|_| Unknown)?;
        choices
            .into_iter()
            .find(|v| {
                v.original() == &created
                    && !v.recovery_only()
                    && v.commit() == self.commit.as_str()
                    && v.matches_selection(
                        &self.project, self.task.as_deref(), self.file, &self.stamp, self.epoch,
                    )
            })
            .ok_or(Unknown)?
            .open(deadline)
            .map_err(|_| Unknown)
    }
}
pub(super) fn valid_uuid(v: &str) -> bool {
    v.len() == 36
        && v.bytes().enumerate().all(|(i, c)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                c == b'-'
            } else {
                c.is_ascii_digit() || (b'a'..=b'f').contains(&c)
            }
        })
}

mod archive { include!("closed_git_archive.rs"); }
pub use archive::SavedGitArchive;

mod restore {include!("closed_git_restore.rs");}
pub use restore::SavedGitRestore;
