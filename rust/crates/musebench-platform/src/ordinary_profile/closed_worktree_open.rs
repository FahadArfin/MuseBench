use super::*;

include!("closed_worktree_metadata.rs");

fn staged_status_label(value: Option<bool>) -> &'static str {
    match value { Some(true) => "Index differs from HEAD", Some(false) => "Index matches HEAD", None => "Staged status unknown" }
}

fn untracked_status_label(value: Option<usize>) -> String {
    match value { Some(count) => format!("{count} eligible untracked files"), None => "Eligible untracked count unknown".into() }
}

fn conflict_status_label(value: Option<&(usize,Vec<(String,u8)>)>) -> String {
    match value {
        Some((0,_)) => "No unmerged paths".into(),
        Some((count,paths)) if paths.is_empty() => format!("{count} unmerged paths"),
        Some((count,paths)) => format!("{count} unmerged paths · {}", paths.iter().map(|(path,_)| path.as_str()).collect::<Vec<_>>().join(", ")),
        None => "Unmerged paths unknown".into(),
    }
}

/// Exact bounded text observations from one verified managed checkout.
#[derive(Debug, Clone)]
pub struct GitFileComparison {
    pub unstage_preview: bool,
    pub unstage_token: Option<[u8; 32]>,
    pub stage_token: Option<[u8; 32]>,
    pub path: String,
    pub head: Option<String>,
    pub index: Option<String>,
    pub worktree: Option<String>,
    pub head_mode: Option<u32>,
    pub index_mode: Option<u32>,
    pub head_nontext: bool,
    pub index_nontext: bool,
    pub worktree_nontext: bool,
}

/// One bounded page bound to a verified HEAD and full index.
#[derive(Debug,Clone)]
pub struct GitConflictPage {
    pub start: usize,
    pub paths: Vec<(String,u8)>,
    pub more: bool,
    pub excluded: bool,
    pub fingerprint: String,
}

pub struct SavedWorktreeChoice {
    profile: Arc<OrdinaryProfile>,
    owner: String,
    task: Option<String>,
    file: Identity,
    stamp: DatabaseStamp,
    epoch: u64,
    record: Value,
    head: String,
    recovery_only: bool,
    selected_checkout: bool,
    inspected_at: Option<std::time::SystemTime>,
    lock_at_inspection: Option<bool>,
    index_differs_at_inspection: Option<(usize,bool)>,
    staged_at_inspection: Option<bool>,
    untracked_at_inspection: Option<usize>,
    conflicts_at_inspection: Option<(usize,Vec<(String,u8)>)>,
    listed_chats: Option<usize>,
    setup_scripts:Vec<String>,
}
impl SavedWorktreeChoice {
    pub(super) fn original(&self) -> &Value {
        &self.record
    }
    pub fn setup_scripts(&self)->&[String]{&self.setup_scripts}
    /// Wall-clock time when this picker observation completed.
    pub fn inspected_at(&self) -> Option<std::time::SystemTime> { self.inspected_at }
    pub fn lock_at_inspection(&self) -> Option<bool> { self.lock_at_inspection }
    pub fn index_differs_at_inspection(&self) -> Option<(usize,bool)> { self.index_differs_at_inspection }
    pub fn staged_at_inspection(&self) -> Option<bool> { self.staged_at_inspection }
    pub fn untracked_at_inspection(&self) -> Option<usize> { self.untracked_at_inspection }
    pub fn conflicts_at_inspection(&self) -> Option<&(usize,Vec<(String,u8)>)> { self.conflicts_at_inspection.as_ref() }
    pub fn listed_chats(&self) -> Option<usize> { self.listed_chats }
    pub fn selected_checkout(&self) -> bool { self.selected_checkout }
    pub fn archived(&self) -> bool { self.record["status"] == "archived" }
    pub fn incomplete(&self) -> bool {
        matches!(
            self.record["status"].as_str(),
            Some("creating" | "needs-attention")
        )
    }
    pub fn has_archive(&self) -> bool {
        git_create::valid_archive(&self.record)
    }
    pub fn archive_commit(&self) -> Option<&str> {
        self.record["archiveCommit"].as_str().filter(|_| self.has_archive())
    }
    pub fn recovery_only(&self) -> bool {
        self.recovery_only
    }
    pub(super) fn matches_selection(
        &self,
        project: &str,
        task: Option<&str>,
        file: Identity,
        stamp: &DatabaseStamp,
        epoch: u64,
    ) -> bool {
        self.owner == project
            && self.task.as_deref() == task
            && self.file == file
            && &self.stamp == stamp
            && self.epoch == epoch
    }
    pub fn id(&self) -> &str {
        self.record["id"].as_str().unwrap()
    }
    pub fn branch(&self) -> &str {
        self.record["branch"].as_str().unwrap()
    }
    pub fn base(&self) -> &str {
        self.record["base"].as_str().unwrap()
    }
    pub fn commit(&self) -> &str {
        &self.head
    }
    pub fn path(&self) -> &str {
        self.record["path"].as_str().unwrap()
    }
    pub fn inspect(
        profile: Arc<OrdinaryProfile>,
        project: &str,
        task: Option<&str>,
        deadline: Instant,
    ) -> Result<Vec<Self>> {
        Self::inspect_inner(profile, project, task, deadline, false)?.0.ok_or(Stale)
    }
    // None means the selected checkout itself was blocked. Return the
    // explanation separately so it can never be passed to a checkout action.
    pub fn inspect_picker(
        profile: Arc<OrdinaryProfile>,
        project: &str,
        task: Option<&str>,
        deadline: Instant,
    ) -> Result<(Option<Vec<Self>>, Vec<String>, Option<String>)> {
        Self::inspect_inner(profile, project, task, deadline, true)
    }

    fn inspect_inner(
        profile: Arc<OrdinaryProfile>,
        project: &str,
        task: Option<&str>,
        deadline: Instant,
        metadata: bool,
    ) -> Result<(Option<Vec<Self>>, Vec<String>, Option<String>)> {
        use managed_checkout::Inspection;
        let mut notices = Vec::new();
        let roots = OrdinarySourceRoots::prepare(profile.clone())?;
        let (file, stamp, epoch, target) = read_closed_db(&roots, deadline, |db| {
            no_pending_session_open(&roots)?;
            target_for_checkout(
                db,
                Some(project),
                task,
                project,
                &Operation::Create("", ChatMode::Manual, None),
                true,
            )
        })?;
        let root = target.project["root"].as_str().ok_or(Unsupported)?;
        let workspace = roots.hold_project_workspace(root)?;
        let selected = source::held_checkout_root(&roots, &workspace)?;
        let link = if target.project["worktree"].is_null() {
            None
        } else {
            let checked = match managed_checkout::ManagedCheckout::inspect_head(&roots, root, false)? {
                Inspection::Verified(checked) => checked,
                Inspection::Blocked { common, record, notice, head } => {
                    if !managed_checkout::registered_project(&target.project, &record) {
                        return Err(Stale);
                    }
                    let notice=if metadata { blocked_ref_detail(&common,&head,notice,deadline) } else { notice };
                    return Ok((None, vec![notice], None));
                }
            };
            if !managed_checkout::registered_project(&target.project, checked.record()) {
                return Err(Stale);
            }
            Some(checked)
        };
        let common = if let Some(link) = &link {
            link.common.try_clone().map_err(|_| Stale)?
        } else {
            optional_leaf(&selected, ".git", false)?.ok_or(Unsupported)?
        };
        let (source_head, chat_inventory) = if metadata {
            (
                {
                    let head = source_checkout(&common, link.as_ref()).unwrap_or_else(|| "branch and commit unknown".into());
                    let observed = exec_turn::ReviewedCheckout::inspect_index(&roots,root,deadline.min(Instant::now()+Duration::from_secs(2))).ok()
                        .filter(|_| roots.check_project_workspace(&workspace).is_ok()
                            && link.as_ref().is_none_or(|proof| proof.verify(&roots).is_ok()));
                    let (tracked,staged,untracked,conflicts) = observed.unwrap_or((None,None,None,None));
                    let label = match tracked {
                        Some((_,true)) => "Tracked paths or bytes differ from index",
                        Some((0,false)) => "No tracked entries in index",
                        Some((_,false)) => "Tracked paths and bytes match index",
                        None => "Tracked byte status unknown",
                    };
                    Some(format!("{head} · {label} · {} · {} · {}",staged_status_label(staged),untracked_status_label(untracked), conflict_status_label(conflicts.as_ref())))
                },
                json_value(&target.app).ok().and_then(|app| ChatInventory::from_app(&app)),
            )
        } else {
            (None, None)
        };
        let path = normalized_path(&common, 0)?;
        let key = format!(
            "{:x}",
            Sha256::digest(path.strip_prefix(r"\\?\").ok_or(Unsupported)?.as_bytes())
        );
        let mut choices = Vec::new();
        let status_deadline = deadline.min(Instant::now() + Duration::from_secs(2));
        let mut status_checks = 0usize;
        let mut visited = BTreeSet::new();
        for dir in &roots.handles.directories[..=2] {
            let Some(storage) = optional_leaf(&dir.file, "worktrees", false)? else {
                continue;
            };
            let Some(group) = optional_leaf(&storage, &key, false)? else {
                continue;
            };
            let group_path = normalized_path(&group, 0)?;
            if !visited.insert(group_path.clone()) {
                continue;
            }
            let path = Path::new(group_path.strip_prefix(r"\\?\").ok_or(Unsupported)?);
            for (i, entry) in std::fs::read_dir(path).map_err(|_| Stale)?.enumerate() {
                if i >= 512 || Instant::now() >= deadline {
                    return Err(Unsupported);
                }
                let entry = entry.map_err(|_| Stale)?;
                let name = entry.file_name();
                let Some(id) = name
                    .to_str()
                    .and_then(|n| n.strip_suffix(".json"))
                    .filter(|id| git_create::valid_uuid(id))
                else {
                    continue;
                };
                let location = path.join(id);
                let Some(location) = location.to_str() else {
                    continue;
                };
                let (record, head, recovery_only, lock_at_inspection, index_differs_at_inspection, staged_at_inspection, untracked_at_inspection, conflicts_at_inspection) = match managed_checkout::ManagedCheckout::inspect_head(&roots, location, false)
                {
                    Ok(Inspection::Blocked { common: observed, notice, head, .. })
                        if file_identity(&observed)? == file_identity(&common)? => {
                        if notices.len() >= 100 {
                            return Err(Unsupported);
                        }
                        let notice=if metadata { blocked_ref_detail(&observed,&head,notice,deadline) } else { notice };
                        notices.push(format!("{notice} · {location}"));
                        continue;
                    }
                    Ok(Inspection::Verified(proof)) if file_identity(&proof.common)? == file_identity(&common)? => {
                        let lock = if metadata {
                            marker_present(optional_leaf(&proof.admin, "locked", true))
                        } else {
                            None
                        };
                        let indexed = if metadata && status_checks < 8 && Instant::now() < status_deadline {
                            status_checks += 1;
                            exec_turn::ReviewedCheckout::inspect_index(&roots,location,status_deadline).ok()
                                .filter(|_| proof.verify(&roots).is_ok())
                        } else { None };
                        {
                            let (tracked,staged,untracked,conflicts) = indexed.unwrap_or((None,None,None,None));
                            (proof.record().clone(), proof.head.clone(), false, lock, tracked, staged, untracked, conflicts)
                        }
                    }
                    _ => {
                        // An interrupted creation or a missing folder can leave a
                        // registry record behind. Neither grants an openable checkout.
                        let Some(f) = optional_leaf(&group, &format!("{id}.json"), true)? else {
                            continue;
                        };
                        let Ok(bytes) = bounded_bytes(&f, 32768) else {
                            continue;
                        };
                        let Some(row) = musebench_core::work::source_transfer::parse_unique_json(&bytes) else {
                            continue;
                        };
                        let source = target.project["worktree"]["sourceRoot"]
                            .as_str()
                            .unwrap_or(root);
                        // A retained archive survives deletion of its checkout. Never
                        // treat a present but unverifiable directory as a missing one.
                        let recovery_only = git_create::valid_archive(&row)
                            && matches!(optional_leaf(&group, id, false), Ok(None));
                        if row["id"] != id
                            || row["sourceRoot"] != source
                            || row["path"] != location
                            || !(recovery_only || matches!(
                                row["status"].as_str(),
                                Some("creating" | "needs-attention")
                            ))
                            || !row["branch"].as_str().is_some_and(git_create::branch)
                            || !row["base"].as_str().is_some_and(|v| {
                                v.len() <= 200 && !v.is_empty() && !v.chars().any(char::is_control)
                            })
                            || !row["commit"].as_str().is_some_and(git_create::hash)
                        {
                            continue;
                        }
                        let head = if recovery_only { &row["archiveCommit"] } else { &row["commit"] };
                        let head = head.as_str().ok_or(Stale)?.to_owned();
                        (row, head, recovery_only, None, None, None, None, None)
                    }
                };
                if choices.len() >= 100 || choices.iter().any(|item: &Self| item.id() == id) {
                    return Err(Unsupported);
                }
                choices.push(Self {
                    profile: profile.clone(),
                    owner: project.to_owned(),
                    task: task.map(str::to_owned),
                    file,
                    stamp: stamp.clone(),
                    epoch,
                    setup_scripts:target.project["scripts"].as_object().into_iter().flatten().filter(|(name,cmd)|cmd.as_str().is_some_and(|s|crate::process::GoalValidationReview::supports_setup(name,s))).map(|(k,_)|k.clone()).take(100).collect(),
                    selected_checkout: target.project["worktree"]["id"]==record["id"] && target.project["root"]==record["path"],
                    inspected_at: metadata.then(std::time::SystemTime::now),
                    lock_at_inspection,
                    index_differs_at_inspection,
                    staged_at_inspection,
                    untracked_at_inspection,
                    conflicts_at_inspection,
                    listed_chats: chat_inventory.as_ref().and_then(|inventory| inventory.listed(&record)),
                    record,
                    head,
                    recovery_only,
                });
            }
        }
        choices.sort_by(|a, b| a.branch().cmp(b.branch()).then_with(|| a.id().cmp(b.id())));
        Ok((Some(choices), notices, source_head))
    }
    /// Bounded tracked candidates only; true means the list is incomplete.
    pub fn changed_git_files(&self, deadline:Instant) -> Result<(Vec<String>,bool)> {
        if self.incomplete() || self.recovery_only() || self.archived() { return Err(Unsupported); }
        let roots=OrdinarySourceRoots::prepare(self.profile.clone())?;
        let proof=managed_checkout::ManagedCheckout::open(&roots,self.path())?;
        if proof.record()!=&self.record || proof.head!=self.head { return Err(Stale); }
        let inspect=|db:&Connection| {
            no_pending_session_open(&roots)?;
            target_for_checkout(db,Some(&self.owner),self.task.as_deref(),&self.owner,
                &Operation::Create("",ChatMode::Manual,None),true)
        };
        let (file,stamp,epoch,target)=read_closed_db(&roots,deadline,inspect)?;
        if (file,epoch)!=(self.file,self.epoch) || stamp!=self.stamp { return Err(Stale); }
        let selected=target.project["root"].as_str().ok_or(Unsupported)?;
        let bound=target.project["worktree"]["sourceRoot"].as_str().unwrap_or(selected);
        if self.record["sourceRoot"]!=bound { return Err(Stale); }
        let result=exec_turn::ReviewedCheckout::changed_git_files(&roots,self.path(),deadline)?;
        proof.verify(&roots)?;
        let (f,s,e,t)=read_closed_db(&roots,deadline,inspect)?;
        if (f,e)!=(file,epoch) || s!=stamp || t!=target { return Err(Stale); }
        Ok(result)
    }

    pub fn changed_git_files_page(&self, start:usize, expected:Option<&str>, deadline:Instant) -> std::result::Result<(Vec<String>,bool,bool,String), crate::ordinary_profile::ChangedFilesPageError> {
        if self.incomplete() || self.recovery_only() || self.archived() { return Err(Unsupported.into()); }
        let roots=OrdinarySourceRoots::prepare(self.profile.clone())?;
        let proof=managed_checkout::ManagedCheckout::open(&roots,self.path())?;
        if proof.record()!=&self.record || proof.head!=self.head { return Err(Stale.into()); }
        let inspect=|db:&Connection| {
            no_pending_session_open(&roots)?;
            target_for_checkout(db,Some(&self.owner),self.task.as_deref(),&self.owner,
                &Operation::Create("",ChatMode::Manual,None),true)
        };
        let (file,stamp,epoch,target)=read_closed_db(&roots,deadline,inspect)?;
        if (file,epoch)!=(self.file,self.epoch) || stamp!=self.stamp { return Err(Stale.into()); }
        let selected=target.project["root"].as_str().ok_or(Unsupported)?;
        let bound=target.project["worktree"]["sourceRoot"].as_str().unwrap_or(selected);
        if self.record["sourceRoot"]!=bound { return Err(Stale.into()); }
        let result=exec_turn::ReviewedCheckout::changed_git_files_page(&roots,self.path(),start,expected,deadline).map_err(|error| error.with_deadline(deadline))?;
        proof.verify(&roots)?;
        let (f,s,e,t)=read_closed_db(&roots,deadline,inspect)?;
        if (f,e)!=(file,epoch) || s!=stamp || t!=target { return Err(Stale.into()); }
        Ok(result)
    }

    /// Base, ours and theirs, respectively. None is an absent stage; a
    /// present stage with no text is non-text, not an empty file.
    pub fn inspect_git_conflict(&self, path:&str, deadline:Instant) -> Result<crate::ordinary_profile::GitConflictStages> {
        if self.incomplete() || self.recovery_only() || self.archived() {return Err(Unsupported);}
        let reviewed=self.conflicts_at_inspection.as_ref().and_then(|(_,paths)|
            paths.iter().find(|(name,_)|name==path).map(|(_,mask)|*mask)).ok_or(Stale)?;
        self.with_git_read_owner(deadline, |roots| {
            exec_turn::ReviewedCheckout::inspect_git_conflict(roots,self.path(),path,reviewed,None,None,deadline)
        })
    }

    /// Page through eligible conflict paths, binding continuation to HEAD and the full index.
    pub fn git_conflict_page(&self,start:usize,expected:Option<&str>,deadline:Instant)
        -> Result<GitConflictPage> {
        self.with_git_read_owner(deadline, |roots| {
            exec_turn::ReviewedCheckout::git_conflict_page(
                roots, self.path(), start, expected, deadline,
            )
        })
    }

    /// Read a path and stage mask from a verified conflict page.
    pub fn inspect_git_conflict_page(&self,path:&str,mask:u8,start:usize,fingerprint:&str,deadline:Instant)
        -> Result<crate::ordinary_profile::GitConflictStages> {
        self.with_git_read_owner(deadline, |roots| {
            exec_turn::ReviewedCheckout::inspect_git_conflict(roots,self.path(),path,mask,Some(start),Some(fingerprint),deadline)
        })
    }

    fn with_git_read_owner<T>(&self,deadline:Instant,
        read:impl FnOnce(&OrdinarySourceRoots)->Result<T>) -> Result<T> {
        if self.incomplete() || self.recovery_only() || self.archived() {return Err(Unsupported);}
        let roots=OrdinarySourceRoots::prepare(self.profile.clone())?;
        let proof=managed_checkout::ManagedCheckout::open(&roots,self.path())?;
        if proof.record()!=&self.record || proof.head!=self.head {return Err(Stale);}
        let inspect=|db:&Connection| {
            no_pending_session_open(&roots)?;
            target_for_checkout(db,Some(&self.owner),self.task.as_deref(),&self.owner,
                &Operation::Create("",ChatMode::Manual,None),true)
        };
        let (file,stamp,epoch,target)=read_closed_db(&roots,deadline,inspect)?;
        if (file,epoch)!=(self.file,self.epoch) || stamp!=self.stamp {return Err(Stale);}
        let selected=target.project["root"].as_str().ok_or(Unsupported)?;
        let bound=target.project["worktree"]["sourceRoot"].as_str().unwrap_or(selected);
        if self.record["sourceRoot"]!=bound {return Err(Stale);}
        let result=read(&roots)?;
        proof.verify(&roots)?;
        let (f,s,e,t)=read_closed_db(&roots,deadline,inspect)?;
        if (f,e)!=(file,epoch) || s!=stamp || t!=target {return Err(Stale);}
        Ok(result)
    }

    pub fn git_commit_history(
        &self, start: usize, deadline: Instant,
    ) -> Result<crate::ordinary_profile::GitHistoryPage> {
        self.with_git_read_owner(deadline, |roots| {
            exec_turn::ReviewedCheckout::git_commit_history(
                roots, self.path(), self.commit(), start, deadline,
            )
        })
    }

    pub fn discover_commit_changes(&self, base:&str, tip:&str, deadline:Instant) -> Result<Vec<String>> {
        self.with_git_read_owner(deadline, |roots| {
            exec_turn::ReviewedCheckout::discover_commit_changes(roots,self.path(),base,tip,deadline)
        })
    }

    /// Read two immutable revisions without resolving labels or executing Git.
    pub fn compare_git_commits(
        &self, path: &str, base: &str, tip: &str, deadline: Instant,
    ) -> Result<crate::ordinary_profile::GitCommitComparison> {
        self.with_git_read_owner(deadline, |roots| {
            exec_turn::ReviewedCheckout::compare_git_commits(
                roots, self.path(), path, base, tip, deadline,
            )
        })
    }

    pub fn review_git_commit(
        &self, draft: &crate::ordinary_profile::GitCommitDraft, deadline: Instant,
    ) -> Result<crate::ordinary_profile::GitCommitReview> {
        if !self.selected_checkout || self.lock_at_inspection != Some(false) { return Err(Unsupported); }
        self.with_git_read_owner(deadline, |roots| {
            let (file, stamp, epoch, target) = read_closed_db(roots, deadline, |db| {
                no_pending_session_open(roots)?;
                target_for_checkout(db, Some(&self.owner), self.task.as_deref(), &self.owner,
                    &Operation::Create("", ChatMode::Manual, None), true)
            })?;
            if (file, epoch) != (self.file, self.epoch) || stamp != self.stamp
                || !managed_checkout::registered_project(&target.project, &self.record)
            { return Err(Stale); }
            exec_turn::ReviewedCheckout::review_git_commit(roots, &target.project, draft, None, &mut Vec::new(), deadline)
        })
    }

    pub fn publish_git_commit(
        &self, draft: &crate::ordinary_profile::GitCommitDraft,
        review: &crate::ordinary_profile::GitCommitReview, deadline: Instant,
    ) -> Result<()> {
        if !self.selected_checkout || self.lock_at_inspection != Some(false)
            || self.archived() || self.incomplete() || self.recovery_only()
            || review.parent != self.head || review.branch != self.branch()
        { return Err(Stale); }
        let roots = OrdinarySourceRoots::prepare(self.profile.clone())?;
        crate::storage::verify_migration_profile_ready(&roots).map_err(|_| Stale)?;
        let mut proof = managed_checkout::ManagedCheckout::open(&roots, self.path())?;
        if proof.record() != &self.record || proof.head != self.head
            || optional_leaf(&proof.admin, "locked", true)?.is_some()
        { return Err(Stale); }
        let inspect = |db: &Connection| {
            no_pending_session_open(&roots)?;
            target_for_checkout(db, Some(&self.owner), self.task.as_deref(), &self.owner,
                &Operation::Create("", ChatMode::Manual, None), true)
        };
        let (file, stamp, epoch, target) = read_closed_db(&roots, deadline, inspect)?;
        if (file, epoch) != (self.file, self.epoch) || stamp != self.stamp
            || !managed_checkout::registered_project(&target.project, &self.record)
        { return Err(Stale); }
        let _index = optional_leaf(&proof.admin, "index", true)?.ok_or(Stale)?;
        let _config = optional_leaf(&proof.common, "config", true)?.ok_or(Stale)?;
        let mut object_pins = Vec::new();
        exec_turn::ReviewedCheckout::review_git_commit(&roots, &target.project, draft, Some(review), &mut object_pins, deadline)?;
        let mut attempted = false;
        let result = read_closed_db(&roots, deadline, |db| {
            if inspect(db)? != target || roots.controller_epoch().load(Ordering::Acquire) != epoch
                || proof.verify(&roots).is_err() { return Err(Stale); }
            attempted = true;
            super::git_create::advance_reviewed_branch(&roots, &mut proof, self.path(), review, draft, deadline)
        });
        match result {
            Ok((f,s,e,())) if (f,e) == (file,epoch) && s == stamp => Ok(()),
            _ if attempted => Err(Unknown),
            _ => Err(Stale),
        }
    }

    /// Apply one explicitly reviewed index change. Working files are never opened for writing.
    pub fn unstage_git_file(&self, path: &str, token: [u8; 32], deadline: Instant) -> Result<()> {
        self.apply_git_index_change(path, token, exec_turn::IndexAction::Unstage, deadline)
    }

    pub fn stage_git_file(&self, path: &str, token: [u8; 32], deadline: Instant) -> Result<()> {
        self.apply_git_index_change(path, token, exec_turn::IndexAction::StageTracked, deadline)
    }

    pub fn stage_new_git_file(&self, path: &str, token: [u8; 32], deadline: Instant) -> Result<()> {
        self.apply_git_index_change(path, token, exec_turn::IndexAction::StageNew, deadline)
    }

    fn apply_git_index_change(&self, path: &str, token: [u8; 32], action: exec_turn::IndexAction, deadline: Instant) -> Result<()> {
        if !self.selected_checkout || self.lock_at_inspection != Some(false) {
            return Err(Unsupported);
        }
        self.with_git_read_owner(deadline, |roots| {
            crate::storage::verify_migration_profile_ready(roots).map_err(|_| Stale)?;
            let proof = managed_checkout::ManagedCheckout::open(roots, self.path())?;
            let inspect = |db: &Connection| {
                no_pending_session_open(roots)?;
                target_for_checkout(db, Some(&self.owner), self.task.as_deref(), &self.owner,
                    &Operation::Create("", ChatMode::Manual, None), true)
            };
            let (file, stamp, epoch, target) = read_closed_db(roots, deadline, inspect)?;
            if (file, epoch) != (self.file, self.epoch) || stamp != self.stamp
                || !managed_checkout::registered_project(&target.project, &self.record)
                || proof.record() != &self.record || proof.head != self.head
                || optional_leaf(&proof.admin, "locked", true)?.is_some()
            { return Err(Stale); }
            exec_turn::ReviewedCheckout::apply_git_index_change(roots, &target.project, path, token, action, deadline, || {
                proof.verify(roots).is_ok()
                    && matches!(optional_leaf(&proof.admin, "locked", true), Ok(None))
                    && crate::storage::verify_migration_profile_ready(roots).is_ok()
                    && read_closed_db(roots, deadline, inspect)
                        .is_ok_and(|(f, s, e, t)| (f, e) == (file, epoch) && s == stamp && t == target)
            })
        })
    }

    pub fn compare_git_file(&self, path: &str, deadline: Instant) -> Result<GitFileComparison> {
        self.review_index_path(path, false, deadline)
    }

    pub fn review_new_git_file(&self, path: &str, deadline: Instant) -> Result<GitFileComparison> {
        if !self.selected_checkout || self.lock_at_inspection != Some(false) {
            return Err(Unsupported);
        }
        self.review_index_path(path, true, deadline)
    }

    fn review_index_path(&self, path: &str, new_file: bool, deadline: Instant) -> Result<GitFileComparison> {
        let result = self.with_git_read_owner(deadline, |roots| {
            exec_turn::ReviewedCheckout::compare_git_file(roots, self.path(), path, new_file, deadline)
        })?;
        Ok(GitFileComparison {
            unstage_preview: result.unstage_preview,
            unstage_token: result.unstage_token.filter(|_| self.selected_checkout),
            stage_token: result.stage_token.filter(|_| self.selected_checkout),
            path: path.to_owned(),
            head: result.head,
            index: result.index,
            worktree: result.worktree,
            head_mode: result.head_mode,
            index_mode: result.index_mode,
            head_nontext: result.head_nontext,
            index_nontext: result.index_nontext,
            worktree_nontext: result.worktree_nontext,
        })
    }

    pub fn open(&self, deadline: Instant) -> Result<String> {
        if self.incomplete() || self.recovery_only() {
            return Err(Unsupported);
        }
        let roots = OrdinarySourceRoots::prepare(self.profile.clone())?;
        let proof = managed_checkout::ManagedCheckout::open(&roots, self.path())?;
        if proof.record() != &self.record || proof.head != self.head {
            return Err(Stale);
        }
        let inspect = |db: &Connection| {
            no_pending_session_open(&roots)?;
            target_for_checkout(
                db,
                Some(&self.owner),
                self.task.as_deref(),
                &self.owner,
                &Operation::Create("", ChatMode::Manual, None),
                true,
            )
        };
        let (file, stamp, epoch, target) = read_closed_db(&roots, deadline, inspect)?;
        if (file, epoch) != (self.file, self.epoch) || stamp != self.stamp {
            return Err(Stale);
        }
        let selected = target.project["root"].as_str().ok_or(Unsupported)?;
        let bound = target.project["worktree"]["sourceRoot"]
            .as_str()
            .unwrap_or(selected);
        if self.record["sourceRoot"] != bound {
            return Err(Stale);
        }
        let mut app = json_value(&target.app)?;
        let list = app["projects"].as_array().ok_or(Unsupported)?;
        let matching: Vec<_> = list
            .iter()
            .filter(|p| p["root"] == self.record["path"])
            .collect();
        if let [existing] = matching.as_slice() {
            if !managed_checkout::registered_project(existing, &self.record) {
                return Err(Stale);
            }
            let project = existing["id"].as_str().ok_or(Stale)?;
            OrdinarySavedNavigation::apply_checked(
                self.profile.clone(),
                Some(&self.owner),
                self.task.as_deref(),
                project,
                Operation::Select(None, None),
                Some((file, &stamp, epoch)),
                deadline,
            )?;
            return Ok(project.into());
        }
        if !matching.is_empty() || list.len() >= 100 {
            return Err(Unsupported);
        }
        let capture = if self.record.get("recoveredFrom").and_then(Value::as_str).is_some_and(git_create::valid_uuid) {
            source::SourceCapture::open_recovered(&roots, self.path(), deadline)?
        } else {
            source::SourceCapture::open_for_navigation(&roots, self.path(), deadline, true)?
        };
        let ((id, after), post_epoch) = commit_closed(
            &roots,
            file,
            &stamp,
            epoch,
            deadline,
            |db| {
                if inspect(db)? != target {
                    return Err(Stale);
                }
                let id = journal::uuid(db)?;
                let label = target.project["name"]
                    .as_str()
                    .ok_or(Unsupported)?
                    .split(" · ")
                    .next()
                    .ok_or(Unsupported)?;
                let worktree = json!({"id":self.id(),"sourceRoot":self.record["sourceRoot"],"branch":self.branch(),"base":self.base()});
                let mut row = json!({"id":id,"name":format!("{label} · {}",self.branch()),"root":self.path(),"demo":false,"scripts":capture.scripts,"worktree":worktree,"branch":null,"repositoryUrl":null});
                if let Some(instructions) = target.project.get("instructions") {
                    row["instructions"] = instructions.clone();
                }
                db.execute(
                    "INSERT INTO projects(id,json) VALUES(?,?)",
                    params![id, row.to_string()],
                )?;
                app["projects"]
                    .as_array_mut()
                    .ok_or(Unsupported)?
                    .push(row.clone());
                app["activeProject"] = row;
                app["task"] = Value::Null;
                app["error"] = Value::Null;
                let after = app.to_string();
                if after.len() > MEMBERS_LIMIT as usize {
                    return Err(Unsupported);
                }
                if db.execute(
                    "UPDATE app SET json=? WHERE id=1 AND json=?",
                    params![after, target.app],
                )? != 1
                {
                    return Err(Stale);
                }
                Ok((id, after))
            },
            || {
                no_pending_session_open(&roots)?;
                proof.verify(&roots)?;
                capture.verify(&roots, deadline)
            },
        )?;
        let (actual, _, observed, stored) = read_closed_db(&roots, deadline, |db| {
            Ok(db.query_row("SELECT json FROM app WHERE id=1", [], |r| {
                r.get::<_, String>(0)
            })?)
        })
        .map_err(|_| Unknown)?;
        if actual != file || observed != post_epoch || stored != after {
            return Err(Unknown);
        }
        Ok(id)
    }
}
