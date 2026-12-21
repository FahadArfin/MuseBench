use super::*;
use std::collections::BTreeMap;

// This object is session-local. Its baseline only holds names and digests.
// It cannot authorize opening a project, writing files, or changing a task.
pub struct TaskRootChanges {
    owner: (String, String),
    identity: Identity,
    ancestry: Vec<Identity>,
    canonical: String,
    pub project: String,
    pub name: String,
    pub path: String,
    baseline: Option<BTreeMap<String, String>>,
    fingerprint: String,
    pub changes: Vec<(String, &'static str)>,
}

// The shared closed-profile reader can ask SQLite to retire empty WAL files.
// Browsing pins must not request a writable connection, even for cleanup.
fn root_catalog<T>(
    roots: &OrdinarySourceRoots, deadline: Instant, read: impl FnOnce(&Connection) -> Result<T>,
) -> Result<(Identity, DatabaseStamp, u64, T)> {
    let _reader = roots.controller_access().read(deadline)?;
    clean(roots)?;
    let file = database_file(roots, 1)?;
    let id = file_identity(&file)?;
    clean(roots)?;
    let mut db = immutable_connection(&file)?;
    db.progress_handler(1000, Some(move || Instant::now() >= deadline))?;
    db.execute_batch("PRAGMA trusted_schema=OFF;PRAGMA query_only=ON;BEGIN")?;
    let value = read(&db)?;
    db.close().map_err(|_| Unsupported)?;
    clean(roots)?;
    check_regular(&database_file(roots, 1)?, id)?;
    if Instant::now() >= deadline {return Err(Unsupported);}
    Ok((id, database_stamp(&file)?, roots.controller_epoch().load(Ordering::Acquire), value))
}

fn digest_map(files: &Value) -> Result<BTreeMap<String, String>> {
    let entries = files.as_object().ok_or(Unsupported)?;
    if entries.len() > 1024 {
        return Err(Unsupported);
    }
    entries
        .iter()
        .map(|(name, row)| {
            if name.is_empty()
                || name.len() > 1024
                || name.chars().any(char::is_control)
                || name.contains([':', '\\'])
                || name.split('/').any(|s| matches!(s, "" | "." | ".."))
            {
                return Err(Unsupported);
            }
            let hash = row["hash"].as_str().ok_or(Unsupported)?;
            if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(Unsupported);
            }
            Ok((name.clone(), hash.to_owned()))
        })
        .collect()
}

fn changed_paths(
    base: &BTreeMap<String, String>,
    now: &BTreeMap<String, String>,
) -> Vec<(String, &'static str)> {
    base.keys()
        .chain(now.keys())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .filter_map(|path| {
            let state = match (base.get(path), now.get(path)) {
                (None, Some(_)) => "Added",
                (Some(_), None) => "Deleted",
                (Some(old), Some(new)) if old != new => "Modified",
                _ => return None,
            };
            Some((path.clone(), state))
        })
        .collect()
}

fn overlap(left: &str, right: &str) -> bool {
    let a = left.replace('/', "\\").to_lowercase();
    let b = right.replace('/', "\\").to_lowercase();
    Path::new(&a).starts_with(&b) || Path::new(&b).starts_with(&a)
}

// The workspace was opened only relative to the two designated project
// roots. Use those same held leases, never open ancestors from a saved path
// or assume that a drive spelling identifies the Windows directory.
fn held_ancestry(
    roots: &OrdinarySourceRoots, workspace: &OrdinaryModelWorkspace, identity: Identity,
) -> Result<Vec<Identity>> {
    let mut bases = roots.handles.directories[1..=2].iter().filter(|base| {
        workspace.held.first().map_or(base.facts.identity == identity,
            |child| check_parent(&base.facts, &child.facts).is_ok())
    });
    let base = bases.next().ok_or(Stale)?;
    if bases.next().is_some() { return Err(Stale); }
    let mut ancestors = vec![base.facts.identity];
    let mut parent = &base.facts;
    for directory in &workspace.held {
        check_parent(parent, &directory.facts)?;
        if ancestors.contains(&directory.facts.identity) { return Err(Stale); }
        ancestors.push(directory.facts.identity);
        parent = &directory.facts;
    }
    if ancestors.last() != Some(&identity) { return Err(Stale); }
    Ok(ancestors)
}

fn held_overlap(
    left: Identity, left_ancestry: &[Identity], left_path: &str,
    right: Identity, right_ancestry: &[Identity], right_path: &str,
) -> bool {
    // Canonical handle paths also cover the case of two designated bases
    // whose own registered chains start at different depths.
    left == right || left_ancestry.contains(&right) || right_ancestry.contains(&left)
        || overlap(left_path, right_path)
}
impl TaskRootChanges {
    pub fn overlaps(&self, other: &Self) -> bool {
        held_overlap(self.identity, &self.ancestry, &self.canonical,
            other.identity, &other.ancestry, &other.canonical)
            || overlap(&self.path, &other.path)
    }

    pub fn inspect(
        profile: Arc<OrdinaryProfile>,
        owner: &str,
        task: &str,
        project: &str,
        prior: Option<&Self>,
        deadline: Instant,
    ) -> Result<Self> {
        Self::read_root(profile, owner, task, project, prior, true, deadline)
    }

    pub fn scanned(&self) -> bool {
        self.baseline.is_some()
    }

    pub fn same_folder(&self, other: &Self) -> bool {
        self.owner == other.owner && self.project == other.project && self.fingerprint == other.fingerprint
            && self.ancestry == other.ancestry && self.canonical == other.canonical
    }

    fn read_root(
        profile: Arc<OrdinaryProfile>, owner: &str, task: &str, project: &str,
        prior: Option<&Self>, scan: bool, deadline: Instant,
    ) -> Result<Self> {
        if ![owner, task, project].into_iter().all(valid_id) {
            return Err(Unsupported);
        }
        let roots = OrdinarySourceRoots::prepare(profile)?;
        no_pending_session_open(&roots)?;
        let load = |db: &Connection| {
            let op = if owner == project {
                Operation::Select(Some(task), None)
            } else {
                Operation::Create("", ChatMode::Manual, None)
            };
            target_for_checkout(db, Some(owner), Some(task), project, &op, true)
        };
        let (file, stamp, epoch, target) = root_catalog(&roots, deadline, load)?;
        let app = json_value(&target.app)?;
        if app["task"]["projectId"] != owner || app["task"]["archived"] == true {
            return Err(Stale);
        }
        let path = target.project["root"].as_str().ok_or(Unsupported)?;
        let name = target.project["name"].as_str().ok_or(Unsupported)?;
        if owner != project && overlap(path, app["activeProject"]["root"].as_str().ok_or(Stale)?) {
            return Err(Unsupported);
        }
        let workspace = roots.hold_project_workspace(path)?;
        let dir = source::held_checkout_root(&roots, &workspace)?;
        let identity = file_identity(&dir)?;
        let ancestry = held_ancestry(&roots, &workspace, identity)?;
        let canonical = normalized_path(&dir, 1)?;
        // The primary project also participates in direct inspection. The
        // catalog already checked its registered owner and exact task; hold
        // its directory through the complete additional-folder comparison.
        let active_workspace = if owner != project {
            let active = roots.hold_project_workspace(app["activeProject"]["root"].as_str().ok_or(Stale)?)?;
            let active_dir = source::held_checkout_root(&roots, &active)?;
            let active_identity = file_identity(&active_dir)?;
            let active_ancestry = held_ancestry(&roots, &active, active_identity)?;
            let active_canonical = normalized_path(&active_dir, 1)?;
            if held_overlap(identity, &ancestry, &canonical, active_identity, &active_ancestry, &active_canonical) {
                return Err(Unsupported);
            }
            Some(active)
        } else {
            None
        };
        let fingerprint = fingerprint(project, path, identity, &target.project["worktree"])?;
        if prior.is_some_and(|p| {
            p.fingerprint != fingerprint ||
            p.owner.0 != owner
                || p.owner.1 != task
                || p.project != project
                || p.path != path
                || p.identity != identity
                || p.ancestry != ancestry
                || p.canonical != canonical
        }) {
            return Err(Stale);
        }
        let managed = if !target.project["worktree"].is_null() {
            let proof = managed_checkout::ManagedCheckout::open(&roots, path)?;
            if !managed_checkout::registered_project(&target.project, proof.record())
                || proof.record()["status"] != "ready"
            {
                return Err(Stale);
            }
            Some(proof)
        } else {
            // A linked checkout must also have its matching registration.
            let _ = optional_leaf(&dir, ".git", false)?;
            None
        };
        // Opening the picker or changing a pin must not read source files.
        let snapshot = scan.then(|| exec_turn::ReviewedCheckout::observe(&roots, path, deadline)).transpose()?;
        let (baseline, changes) = if let Some(snapshot) = &snapshot {
            let current = digest_map(snapshot.files())?;
            let previous = prior.and_then(|p| p.baseline.as_ref());
            let baseline = if owner == project {
                let saved = target.baseline.as_ref().ok_or(Stale)?;
                let base = digest_map(saved)?;
                let revision = target.baseline_revision.as_deref().ok_or(Stale)?;
                snapshot_changes(saved, revision, saved, revision, deadline)?;
                if previous.is_some_and(|old| old != &base) {return Err(Stale);}
                base
            } else {
                previous.cloned().unwrap_or_else(|| current.clone())
            };
            let changes = changed_paths(&baseline, &current);
            (Some(baseline), changes)
        } else {
            (None, Vec::new())
        };
        let (new_file, new_stamp, new_epoch, check) = root_catalog(&roots, deadline, load)?;
        if file != new_file || stamp != new_stamp || epoch != new_epoch || target != check {
            return Err(Stale);
        }
        no_pending_session_open(&roots)?;
        roots.check_project_workspace(&workspace)?;
        if let Some(active) = &active_workspace { roots.check_project_workspace(active)?; }
        if let Some(proof) = managed {
            proof.verify(&roots)?;
        }
        if let Some(snapshot) = snapshot { snapshot.verify(&roots, deadline)?; }
        Ok(Self {
            owner: (owner.into(), task.into()),
            identity,
            ancestry,
            canonical,
            fingerprint,
            project: project.into(),
            name: name.into(),
            path: path.into(),
            baseline,
            changes,
        })
    }
}

include!("closed_task_root_pins.rs");

#[cfg(test)]
mod task_root_tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn changes_stay_scoped_even_for_duplicate_paths() {
        let path = "src/main.rs".to_owned();
        let base = BTreeMap::from([(path.clone(), "old".into())]);
        let changed = BTreeMap::from([(path.clone(), "new".into())]);
        assert_eq!(changed_paths(&base, &changed), [(path.clone(), "Modified")]);
        assert_eq!(
            changed_paths(&base, &BTreeMap::new()),
            [(path.clone(), "Deleted")]
        );
        assert_eq!(changed_paths(&BTreeMap::new(), &base), [(path, "Added")]);
        assert!(changed_paths(&base, &base).is_empty());
    }
    #[::core::prelude::v1::test]
    fn rejects_overlaps_and_invalid_historical_entries() {
        assert!(overlap("C:/src/one", r"c:\SRC\one\sub"));
        assert!(overlap("C:/src/one/sub", "C:/src/one"));
        assert!(!overlap("C:/src/one", "C:/src/one-more"));
        assert!(digest_map(&json!({"../outside":{"hash":"a".repeat(64)}})).is_err());
        assert!(digest_map(&json!({"good":{"hash":"short"}})).is_err());
    }
}
