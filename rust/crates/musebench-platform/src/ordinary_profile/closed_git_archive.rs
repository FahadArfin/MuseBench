use super::*;
use std::collections::BTreeMap;

#[derive(Clone, PartialEq, Eq)]
struct ArchiveFile {
    name: String,
    mode: String,
    staged: Option<String>,
    base: Option<(String, String)>,
    content: Option<(Identity, String, usize)>,
}
impl ArchiveFile {
    fn state(&self) -> &'static str {
        match (&self.content, &self.staged) {
            (None, None) => "Removed from index",
            (None, _) => "Deleted",
            (Some(_), None) => "Untracked",
            (Some((_, oid, _)), Some(staged)) if oid != staged => "Modified",
            _ if self.base.as_ref().map(|(mode, blob)| (mode, blob))
                != self.staged.as_ref().map(|oid| (&self.mode, oid)) =>
            {
                "Staged"
            }
            _ => "Tracked",
        }
    }
}
#[derive(PartialEq, Eq)]
struct Inventory {
    files: Vec<ArchiveFile>,
    config: [u8; 32],
    stage: [u8; 32],
}
fn staged_tree_matches(inventory:&Inventory, tree:&[tree::TreeFile])->bool {
    let expected:BTreeMap<_,_>=inventory.files.iter().filter_map(|row|row.staged.as_deref()
        .map(|oid|(row.name.as_str(),(row.mode.as_str(),oid)))).collect();
    if expected.len()!=tree.len() {return false;}
    tree.iter().all(|file| {
        let mode=match file.mode {0o100644=>"100644",0o100755=>"100755",_=>return false};
        expected.get(file.path.as_str())==Some(&(mode,file.oid.as_str()))
    })
}

#[cfg(test)]
#[test]
fn staged_archive_tree_requires_every_exact_index_entry() {
    let mut sha=ring::digest::Context::new(&ring::digest::SHA1_FOR_LEGACY_USE_ONLY);
    sha.update(b"blob 5\0hello");
    let oid=sha.finish().as_ref().iter().map(|v|format!("{v:02x}")).collect::<String>();
    let entry=ArchiveFile {name:"saved.txt".into(),mode:"100755".into(),staged:Some(oid.clone()),base:None,content:None};
    let inventory=Inventory {files:vec![entry],config:[0;32],stage:[0;32]};
    let encoded=format!("100755 blob {oid}\tsaved.txt\0");
    let parsed=tree::raw_tree(encoded.as_bytes(),|_|Ok(b"hello".to_vec())).unwrap();
    assert!(staged_tree_matches(&inventory,&parsed));
    assert!(!staged_tree_matches(&inventory,&[]));
    let wrong=format!("100644 blob {oid}\tsaved.txt\0");
    let parsed=tree::raw_tree(wrong.as_bytes(),|_|Ok(b"hello".to_vec())).unwrap();
    assert!(!staged_tree_matches(&inventory,&parsed));
    let empty=Inventory {files:vec![],config:[0;32],stage:[0;32]};
    assert!(staged_tree_matches(&empty,&[]));
}
fn nul_rows(raw: &[u8]) -> Result<impl Iterator<Item = &str>> {
    let s = std::str::from_utf8(raw).map_err(|_| Unsupported)?;
    if !s.is_empty() && !s.ends_with('\0') {
        return Err(Unsupported);
    }
    Ok(s.split_terminator('\0'))
}
fn path_entry(root: &File, path: &str, held: &mut Vec<File>) -> Result<Option<File>> {
    let mut dir = root.try_clone().map_err(|_| Stale)?;
    let mut parts = path.split('/').peekable();
    while let Some(part) = parts.next() {
        let last = parts.peek().is_none();
        let Some(next) = optional_leaf(&dir, part, last)? else {
            held.push(dir);
            return Ok(None);
        };
        if last {
            held.push(dir);
            return Ok(Some(next));
        }
        held.push(dir);
        dir = next;
    }
    Err(Unsupported)
}
fn inventory(
    root: &File,
    head: &str,
    run: &impl Fn(Step<'_>) -> Result<Vec<u8>>,
) -> Result<(Inventory, Vec<File>)> {
    let config = Sha256::digest(run(Step::Config)?).into();
    let staged = run(Step::Staged)?;
    let names = run(Step::Inventory)?;
    let tree = run(Step::Tree(head))?;
    let mut base = BTreeMap::new();
    for row in nul_rows(&tree)? {
        let (meta, name) = row.split_once('\t').ok_or(Unsupported)?;
        let fields: Vec<_> = meta.split(' ').collect();
        let [mode, "blob", oid] = fields.as_slice() else {
            return Err(Unsupported);
        };
        if !matches!(*mode, "100644" | "100755")
            || !hash(oid)
            || name.len() > 220
            || !name.split('/').all(tree::safe_component)
            || base.insert(name, (*mode, *oid)).is_some()
            || base.len() > 256
        {
            return Err(Unsupported);
        }
    }
    let mut modes = BTreeMap::new();
    for row in nul_rows(&staged)? {
        let (meta, name) = row.split_once('\t').ok_or(Unsupported)?;
        let fields: Vec<_> = meta.split(' ').collect();
        let [mode, blob, "0"] = fields.as_slice() else {
            return Err(Unsupported);
        };
        if !matches!(*mode, "100644" | "100755")
            || !hash(blob)
            || modes.insert(name, (*mode, *blob)).is_some()
            || modes.len() > 256
        {
            return Err(Unsupported);
        }
    }
    let mut files = Vec::new();
    let mut held = Vec::new();
    let mut seen = BTreeMap::new();
    let mut total = 0;
    for name in nul_rows(&names)? {
        if name.len() > 220
            || name.starts_with('-')
            || files.len() >= 256
            || !name.split('/').all(tree::safe_component)
        {
            return Err(Unsupported);
        }
        let mut prefix = String::new();
        let mut components = name.split('/').peekable();
        while let Some(p) = components.next() {
            if !prefix.is_empty() {
                prefix.push('/');
            }
            prefix.push_str(p);
            let dir = components.peek().is_some();
            if let Some((prev, was_dir)) =
                seen.insert(prefix.to_ascii_lowercase(), (prefix.clone(), dir))
            {
                if prev != prefix || !was_dir || !dir {
                    return Err(Unsupported);
                }
            }
        }
        let staged = modes.remove(name);
        let content = if let Some(file) = path_entry(root, name, &mut held)? {
            let bytes = bounded_bytes(&file, 1048576)?;
            total += bytes.len();
            if total > 16 * 1024 * 1024 {
                return Err(Unsupported);
            }
            let mut sha = ring::digest::Context::new(&ring::digest::SHA1_FOR_LEGACY_USE_ONLY);
            sha.update(format!("blob {}\0", bytes.len()).as_bytes());
            sha.update(&bytes);
            let oid = sha
                .finish()
                .as_ref()
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>();
            let identity = file_identity(&file)?;
            held.push(file);
            Some((identity, oid, bytes.len()))
        } else {
            if staged.is_none() {
                return Err(Stale);
            }
            None
        };
        files.push(ArchiveFile {
            name: name.into(),
            mode: staged.map_or("100644", |v| v.0).into(),
            staged: staged.map(|v| v.1.into()),
            base: base
                .remove(name)
                .map(|(mode, oid)| (mode.into(), oid.into())),
            content,
        });
    }
    for (name, (mode, oid)) in base {
        files.push(ArchiveFile {
            name: name.into(),
            mode: mode.into(),
            staged: None,
            base: Some((mode.into(), oid.into())),
            content: None,
        });
    }
    if files.len() > 256 {
        return Err(Unsupported);
    }
    if !modes.is_empty() {
            #[cfg(test)]
            eprintln!("Archive review changed: index");
        return Err(Stale);
    }
    Ok((
        Inventory {
            files,
            config,
            stage: Sha256::digest(&staged).into(),
        },
        held,
    ))
}
pub struct SavedGitArchive {
    profile: Arc<OrdinaryProfile>,
    project: String,
    task: Option<String>,
    record: Value,
    file: Identity,
    stamp: DatabaseStamp,
    epoch: u64,
    head: String,
    inventory: Inventory,
    tools: GitImages,
    archive_id: String,
    used: std::sync::atomic::AtomicBool,
}
impl SavedGitArchive {
    pub fn reference(&self) -> String {
        format!(
            "refs/musebench/archives/{}/{}",
            self.record["id"].as_str().unwrap(),
            self.archive_id
        )
    }
    pub fn branch(&self) -> &str {
        self.record["branch"].as_str().unwrap()
    }
    pub fn head(&self) -> &str {
        &self.head
    }
    pub fn path(&self) -> &str {
        self.record["path"].as_str().unwrap()
    }
    /// Entries that differ from the working snapshot, including files
    /// deleted from disk after staging. An omitted index entry is a deletion.
    pub fn separate_index_entries(&self) -> impl Iterator<Item = (&str, Option<&str>)> {
        self.inventory.files.iter().filter_map(|row| {
            let staged = row.staged.as_deref();
            let working = row.content.as_ref().map(|(_, oid, _)| oid.as_str());
            (staged != working && (staged.is_some() || row.base.is_some()))
                .then_some((row.name.as_str(), staged))
        })
    }
    pub fn files(&self) -> impl Iterator<Item = (&str, &str, Option<(&str, usize)>)> {
        self.inventory.files.iter().map(|f| {
            (
                f.name.as_str(),
                f.state(),
                f.content.as_ref().map(|(_, oid, n)| (oid.as_str(), *n)),
            )
        })
    }
    pub fn inspect(
        profile: Arc<OrdinaryProfile>,
        project: &str,
        task: Option<&str>,
        choice: &SavedWorktreeChoice,
        deadline: Instant,
    ) -> Result<Self> {
        if !choice.selected_checkout() || choice.incomplete() || choice.archived() {
            return Err(Unsupported);
        }
        let roots = OrdinarySourceRoots::prepare(profile.clone())?;
        let (file, stamp, epoch, ()) = read_closed_db(&roots, deadline, |db| {
            validate_owner(&roots, db, project, task, choice.original())
        })?;
        if !choice.matches_selection(project, task, file, &stamp, epoch) {
            #[cfg(test)]
            eprintln!("Archive review changed: selection");
            return Err(Stale);
        }
        let tools = GitImages::acquire(&roots, deadline)?;
        let repo = GitRepository::open(
            &roots,
            choice.original()["sourceRoot"]
                .as_str()
                .ok_or(Unsupported)?,
            deadline,
        )?;
        let proof = managed_checkout::ManagedCheckout::open(&roots, choice.path())?;
        if proof.record() != choice.original() || proof.head != choice.commit() {
            #[cfg(test)]
            eprintln!("Archive review changed: head");
            return Err(Stale);
        }
        let workspace = roots.hold_project_workspace(choice.path())?;
        let checkout = source::held_checkout_root(&roots, &workspace)?;
        let admin = dos(&proof.admin)?;
        let current = || gate(&roots, file, &stamp, epoch, &repo, &proof).is_ok();
        let run = |step: Step<'_>| {
            let (code, bytes) = tools.run(
                Path::new(choice.path()),
                &admin,
                &repo.common_path,
                step,
                deadline,
                current,
            )?;
            if code != 0 {
                return Err(Unsupported);
            }
            Ok(bytes)
        };
        let (inventory, _holds) = inventory(&checkout, &proof.head, &run)?;
        if !current() {
            #[cfg(test)]
            eprintln!("Archive review changed: snapshot");
            return Err(Stale);
        }
        Ok(Self {
            profile,
            project: project.into(),
            task: task.map(str::to_owned),
            record: choice.original().clone(),
            file,
            stamp,
            epoch,
            head: proof.head.clone(),
            inventory,
            tools,
            archive_id: uuid()?,
            used: false.into(),
        })
    }
    pub fn archive(&self, deadline: Instant) -> Result<String> {
        if self.used.swap(true, Ordering::AcqRel) {
            return Err(Stale);
        }
        let roots = OrdinarySourceRoots::prepare(self.profile.clone())?;
        let started = std::cell::Cell::new(false);
        let (_, _, _, commit) = read_closed_db(&roots, deadline, |db| {
            validate_owner(
                &roots,
                db,
                &self.project,
                self.task.as_deref(),
                &self.record,
            )?;
            let repo = GitRepository::open(
                &roots,
                self.record["sourceRoot"].as_str().ok_or(Unsupported)?,
                deadline,
            )?;
            let proof = managed_checkout::ManagedCheckout::open(&roots, self.path())?;
            if proof.record() != &self.record || proof.head != self.head {
                return Err(Stale);
            }
            let workspace = roots.hold_project_workspace(self.path())?;
            let checkout = source::held_checkout_root(&roots, &workspace)?;
            let admin = dos(&proof.admin)?;
            let path = Path::new(self.path());
            let current =
                || gate(&roots, self.file, &self.stamp, self.epoch, &repo, &proof).is_ok();
            let run = |step: Step<'_>| {
                let (code, bytes) =
                    self.tools
                        .run(path, &admin, &repo.common_path, step, deadline, current)?;
                if code != 0 {
                    return Err(Unsupported);
                }
                Ok(bytes)
            };
            let (review, holds) = inventory(&checkout, &proof.head, &run)?;
            if review != self.inventory || !current() {
                return Err(Stale);
            }
            let id = self.record["id"].as_str().ok_or(Stale)?;
            let archive = &self.archive_id;
            let reference = self.reference();
            let (code, _) = self.tools.run(
                path,
                &admin,
                &repo.common_path,
                Step::ArchivePresent {
                    worktree: id,
                    archive,
                },
                deadline,
                current,
            )?;
            if code != 1 {
                return Err(Stale);
            }
            let n = review.files.iter().filter(|r| r.content.is_some()).count();
            let time: String =
                db.query_row("SELECT strftime('%Y-%m-%dT%H:%M:%fZ','now')", [], |r| {
                    r.get(0)
                })?;
            run(Step::EmptyIndex)?;
            started.set(true);
            let result = (|| {
                // Reconstruct the reviewed stage-zero index in the private
                // index. Deleted and untracked paths have no staged entry.
                for row in &review.files {
                    if let Some(blob)=&row.staged {
                        run(Step::AddBlob {mode:&row.mode,blob,name:&row.name})?;
                    }
                }
                let index_tree=text(run(Step::WriteTree)?)?;
                if !hash(&index_tree) {return Err(Stale);}
                let index_commit=text(run(Step::CommitTree {tree:&index_tree,parent:&self.head})?)?;
                if !hash(&index_commit) {return Err(Stale);}
                let staged=tree::raw_tree(&run(Step::Tree(&index_commit))?,|oid|run(Step::Blob(oid)))?;
                if !staged_tree_matches(&review,&staged) || !current() {return Err(Stale);}
                run(Step::EmptyIndex)?;
                for row in &review.files {
                    if let Some((_, expected, _)) = &row.content {
                        let target = path.join(&row.name);
                        if text(run(Step::HashFile(&target))?)? != *expected {
                            return Err(Stale);
                        }
                        run(Step::AddBlob {
                            mode: &row.mode,
                            blob: expected,
                            name: &row.name,
                        })?;
                    }
                }
                let tree = text(run(Step::WriteTree)?)?;
                if !hash(&tree) {return Err(Stale);}
                let commit = text(run(Step::CommitArchive {
                    tree: &tree,
                    parent: &self.head,
                    index: &index_commit,
                })?)?;
                if !hash(&commit)
                    || inventory(&checkout, &proof.head, &run)?.0 != review
                    || !current()
                {
                    return Err(Stale);
                }
                let layers=json!({"archiveCommit":commit,"archiveBaseCommit":self.head,"archiveIndexCommit":index_commit});
                if archive_layers(&layers,&run)? != Some((self.head.clone(),index_commit.clone())) {
                    return Err(Stale);
                }
                run(Step::PublishArchive {
                    worktree: id,
                    archive,
                    commit: &commit,
                })?;
                if text(run(Step::Resolve(&reference))?)? != commit
                    || inventory(&checkout, &proof.head, &run)?.0 != review
                    || !current()
                {
                    return Err(Stale);
                }
                Ok((commit,index_commit))
            })();
            // Record the private index identity so its pinned owner can retire it.
            let private = self.tools.read_index();
            let (commit,index_commit) = result.map_err(|_| Unknown)?;
            private.map_err(|_| Unknown)?;
            let parent = path.parent().ok_or(Unknown)?;
            let group = pin_existing(parent).map_err(|_| Unknown)?;
            let leaf = format!("{id}.json");
            let held = optional_leaf(&group.last().file, &leaf, true)?.ok_or(Unknown)?;
            let raw = bounded_bytes(&held, 32768)?;
            if musebench_core::work::source_transfer::parse_unique_json(&raw).as_ref() != Some(&self.record)
                || !current()
            {
                return Err(Unknown);
            }
            let mut next = self.record.clone();
            next["status"] = json!("archived");
            next["archiveCommit"] = json!(commit);
            next["archiveIndexCommit"] = json!(index_commit);
            next["archiveBaseCommit"] = json!(self.head);
            next["archiveRef"] = json!(reference);
            next["archivedAt"] = json!(time);
            next["archiveFiles"] = json!(n);
            // The original service persists the availability/lock observations on archive.
            next["available"] = json!(true);
            next["locked"] = json!(false);
            drop(held);
            drop(proof);
            save_record(&group.last().file, &next, Some(&raw)).map_err(|_| Unknown)?;
            drop(holds);
            Ok(commit)
        })
        .map_err(|e| if started.get() { Unknown } else { e })?;
        Ok(commit)
    }
}
fn validate_owner(
    roots: &OrdinarySourceRoots,
    db: &Connection,
    project: &str,
    task: Option<&str>,
    record: &Value,
) -> Result<()> {
    no_pending_session_open(roots)?;
    let target = target_for_checkout(
        db,
        Some(project),
        task,
        project,
        &Operation::Create("", ChatMode::Manual, None),
        true,
    )?;
    if !managed_checkout::registered_project(&target.project, record) {
        return Err(Stale);
    }
    Ok(())
}
fn gate(
    roots: &OrdinarySourceRoots,
    file: Identity,
    stamp: &DatabaseStamp,
    epoch: u64,
    repo: &GitRepository,
    proof: &managed_checkout::ManagedCheckout,
) -> Result<()> {
    let db = database_file(roots, 1)?;
    if roots.handles.code_write_epoch.load(Ordering::Acquire) != epoch
        || file_identity(&db)? != file
        || &database_stamp(&db)? != stamp
        || optional_leaf(&proof.admin, "locked", true)?.is_some()
    {
        return Err(Stale);
    }
    no_pending_session_open(roots)?;
    repo.verify(roots)?;
    proof.verify(roots)
}
