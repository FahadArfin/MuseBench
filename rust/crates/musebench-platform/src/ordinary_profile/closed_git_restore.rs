use super::*;

pub struct SavedGitRestore {
    profile: Arc<OrdinaryProfile>,
    project: String,
    task: Option<String>,
    record: Value,
    file: Identity,
    stamp: DatabaseStamp,
    epoch: u64,
    head: String,
    selected_branch: String,
    selected_commit: String,
    tools: GitImages,
}
impl SavedGitRestore {
    pub fn path(&self) -> &str {
        self.record["path"].as_str().unwrap()
    }
    pub fn branch(&self) -> &str {
        self.record["branch"].as_str().unwrap()
    }
    pub fn commit(&self) -> &str {
        self.record["archiveCommit"].as_str().unwrap()
    }
    pub fn reference(&self) -> &str {
        self.record["archiveRef"].as_str().unwrap()
    }
    pub fn inspect(
        profile: Arc<OrdinaryProfile>,
        project: &str,
        task: Option<&str>,
        choice: &SavedWorktreeChoice,
        deadline: Instant,
    ) -> Result<Self> {
        let row = choice.original();
        if !choice.archived()
            || !choice.has_archive()
            || !row["archiveCommit"].as_str().is_some_and(hash)
            || !row["archiveRef"]
                .as_str()
                .and_then(|v| v.strip_prefix(&format!("refs/musebench/archives/{}/", choice.id())))
                .is_some_and(valid_uuid)
        {
            return Err(Unsupported);
        }
        let roots = OrdinarySourceRoots::prepare(profile.clone())?;
        let tools = GitImages::acquire(&roots, deadline)?;
        let (file, stamp, epoch, (selected_branch, selected_commit)) =
            read_closed_db(&roots, deadline, |db| {
                let current = restore_bindings(&roots, db, project, task, row, &tools, deadline)?;
                if current.record() != row || current.head() != choice.commit() {
                    return Err(Stale);
                }
                Ok((current.selected_branch, current.selected_commit))
            })?;
        if !choice.matches_selection(project, task, file, &stamp, epoch) {
            return Err(Stale);
        }
        Ok(Self {
            profile,
            project: project.into(),
            task: task.map(str::to_owned),
            record: row.clone(),
            file,
            stamp,
            epoch,
            head: choice.commit().into(),
            selected_branch,
            selected_commit,
            tools,
        })
    }
    pub fn restore(&self, deadline: Instant) -> Result<()> {
        let roots = OrdinarySourceRoots::prepare(self.profile.clone())?;
        let started = std::cell::Cell::new(false);
        read_closed_db(&roots, deadline, |db| {
            let current = restore_bindings(
                &roots,
                db,
                &self.project,
                self.task.as_deref(),
                &self.record,
                &self.tools,
                deadline,
            )?;
            let file = database_file(&roots, 1)?;
            if current.record() != &self.record
                || current.head() != self.head
                || current.selected_branch != self.selected_branch
                || current.selected_commit != self.selected_commit
                || file_identity(&file)? != self.file
                || database_stamp(&file)? != self.stamp
                || roots.handles.code_write_epoch.load(Ordering::Acquire) != self.epoch
            {
                return Err(Stale);
            }
            let group = pin_existing(Path::new(self.path()).parent().ok_or(Unsupported)?)?;
            let id = self.record["id"].as_str().ok_or(Stale)?;
            let stored =
                optional_leaf(&group.last().file, &format!("{id}.json"), true)?.ok_or(Stale)?;
            let raw = bounded_bytes(&stored, 32768)?;
            if musebench_core::work::source_transfer::parse_unique_json(&raw).as_ref() != Some(&self.record)
                || !current.valid(&roots)
            {
                return Err(Stale);
            }
            let mut row = self.record.clone();
            row["status"] = json!("ready");
            row["available"] = json!(true);
            row["locked"] = json!(false);
            drop(stored);
            drop(current);
            started.set(true);
            save_record(&group.last().file, &row, Some(&raw)).map_err(|_| Unknown)?;
            Ok(())
        })
        .map_err(|e| if started.get() { Unknown } else { e })?;
        Ok(())
    }
}
struct Binding {
    repo: GitRepository,
    checkout: managed_checkout::ManagedCheckout,
    selected: Option<managed_checkout::ManagedCheckout>,
    selected_branch: String,
    selected_commit: String,
}
impl Binding {
    fn record(&self) -> &Value {
        self.checkout.record()
    }
    fn head(&self) -> &str {
        &self.checkout.head
    }
    fn valid(&self, roots: &OrdinarySourceRoots) -> bool {
        self.repo.verify(roots).is_ok()
            && self.checkout.verify(roots).is_ok()
            && self
                .selected
                .as_ref()
                .is_none_or(|p| p.verify(roots).is_ok())
            && matches!(
                optional_leaf(&self.checkout.admin, "locked", true),
                Ok(None)
            )
            && no_pending_session_open(roots).is_ok()
    }
}
fn restore_bindings(
    roots: &OrdinarySourceRoots,
    db: &Connection,
    project: &str,
    task: Option<&str>,
    row: &Value,
    tools: &GitImages,
    deadline: Instant,
) -> Result<Binding> {
    no_pending_session_open(roots)?;
    let p = target_for_checkout(
        db,
        Some(project),
        task,
        project,
        &Operation::Create("", ChatMode::Manual, None),
        true,
    )?
    .project;
    let source = row["sourceRoot"].as_str().ok_or(Unsupported)?;
    let repo = GitRepository::open(roots, source, deadline)?;
    let current = p["root"].as_str().ok_or(Unsupported)?;
    let checkout =
        managed_checkout::ManagedCheckout::open(roots, row["path"].as_str().ok_or(Unsupported)?)?;
    if checkout.record() != row || file_identity(&checkout.common)? != file_identity(&repo.common)?
    {
        return Err(Stale);
    }
    let selected = if p["worktree"].is_null() {
        if current != source {
            return Err(Stale);
        }
        None
    } else {
        let proof = managed_checkout::ManagedCheckout::open(roots, current)?;
        if !managed_checkout::registered_project(&p, proof.record())
            || file_identity(&proof.common)? != file_identity(&repo.common)?
        {
            return Err(Stale);
        }
        Some(proof)
    };
    let mut b = Binding {
        repo,
        checkout,
        selected,
        selected_branch: String::new(),
        selected_commit: String::new(),
    };
    if !b.valid(roots) {
        return Err(Stale);
    }
    let admin = b
        .selected
        .as_ref()
        .map(|p| &p.admin)
        .unwrap_or(&b.repo.common);
    let head = optional_leaf(admin, "HEAD", true)?.ok_or(Stale)?;
    let branch = text(bounded_bytes(&head, 8192)?)?;
    if !branch
        .strip_prefix("ref: refs/heads/")
        .is_some_and(super::branch)
        && !hash(&branch)
    {
        return Err(Unsupported);
    }
    let run = |reference: &str| -> Result<String> {
        let (code, data) = tools.run(
            Path::new(current),
            &dos(admin)?,
            &b.repo.common_path,
            Step::Resolve(reference),
            deadline,
            || b.valid(roots),
        )?;
        if code != 0 {
            return Err(Stale);
        }
        text(data)
    };
    let commit = run("HEAD")?;
    if !hash(&commit) || run(row["archiveRef"].as_str().ok_or(Stale)?)? != row["archiveCommit"] {
        return Err(Stale);
    }
    archive_layers(row, &|step| {
        let (code, bytes) = tools.run(
            Path::new(current), &dos(admin)?, &b.repo.common_path, step, deadline,
            || b.valid(roots),
        )?;
        if code != 0 { return Err(Stale); }
        Ok(bytes)
    })?;
    b.selected_branch = branch;
    b.selected_commit = commit;
    Ok(b)
}
