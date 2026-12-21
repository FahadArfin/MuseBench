use super::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SavedRelationAction {
    Side { text: String },
    Fork { message_id: Option<String> },
    QueuedSide { item: String, revision: u64 },
}
#[derive(Clone, Debug)]
pub struct SavedRelationMessage {
    pub id: String,
    pub role: String,
    pub text: String,
}
#[derive(Clone, Debug)]
pub struct SavedRelationQueueItem {
    pub id: String,
    pub revision: u64,
    pub text: String,
    pub mode: String,
    pub files: Vec<String>,
    pub images: usize,
    pub annotations: usize,
}
pub struct OrdinarySavedRelations {
    roots: OrdinarySourceRoots,
    basis: Target,
    reviewed_owners: Vec<SavedNavigationBinding>,
    project: String,
    task: String,
    file: Identity,
    stamp: DatabaseStamp,
    epoch: u64,
    workspace_revision: String,
    prior_project: Option<String>,
    prior_task: Option<String>,
    previous_workspace: Option<OrdinaryModelWorkspace>,
    switch_scripts: Option<Value>,
    pub project_name: String,
    pub title: String,
    pub side_parent_title: String,
    pub can_fork: bool,
    pub messages: Vec<SavedRelationMessage>,
    pub queue: Vec<SavedRelationQueueItem>,
}

fn ancestry(
    db: &Connection,
    project: &str,
    source: &Value,
    app: &Value,
) -> Result<(String, String)> {
    let summary = |task: &Value| -> Result<(String, String)> {
        let id = task["id"]
            .as_str()
            .filter(|s| valid_id(s))
            .ok_or(Unsupported)?;
        let title = task["title"]
            .as_str()
            .filter(|s| !s.is_empty() && s.encode_utf16().count() <= 100)
            .ok_or(Unsupported)?;
        Ok((id.into(), title.into()))
    };
    let original = summary(source)?;
    let mut current = source.clone();
    let mut visited = BTreeSet::new();
    loop {
        let relation = &current["chatRelation"];
        if relation["kind"] != "side" {
            return summary(&current);
        }
        let bounded = |field: &str, n| {
            relation[field]
                .as_str()
                .is_some_and(|v| !v.trim().is_empty() && v.encode_utf16().count() <= n)
        };
        if relation["context"] != "fresh"
            || !bounded("parentTaskId", 200)
            || !bounded("parentTitle", 100)
            || !bounded("createdAt", 80)
            || relation
                .get("messageId")
                .is_some_and(|_| !bounded("messageId", 200))
        {
            return summary(&current);
        }
        let stamp = relation["createdAt"].as_str().ok_or(Unsupported)?;
        let valid: bool =
            db.query_row("SELECT julianday(?1) IS NOT NULL", [stamp], |r| r.get(0))?;
        if !valid {
            return Err(Unsupported);
        }
        let id = relation["parentTaskId"].as_str().ok_or(Unsupported)?;
        let current_id = current["id"].as_str().ok_or(Unsupported)?;
        if id == current_id {
            return summary(&current);
        }
        if !visited.insert(current_id.to_string()) {
            return Ok(original);
        }
        if visited.contains(id) {
            return Ok(original);
        }
        let Some(row) = app["tasks"]
            .as_array()
            .ok_or(Unsupported)?
            .iter()
            .find(|r| r["id"] == id && r["projectId"] == project && r["archived"] != true)
        else {
            return Ok(original);
        };
        let raw: Option<String> = db
            .query_row(
                "SELECT json FROM tasks WHERE id=?1 AND length(CAST(json AS BLOB))<=?2",
                params![id, MEMBERS_LIMIT],
                |r| r.get(0),
            )
            .optional()?;
        let Some(raw) = raw else { return Err(Stale) };
        let t = json_value(&raw)?;
        if t["id"] != id
            || t["archived"] == true
            || t["projectId"] != project
            || t["title"] != row["title"]
            || t["updatedAt"] != row["updatedAt"]
            || t["chatRelation"] != row["chatRelation"]
        {
            return Err(Stale);
        }
        current = t;
    }
}
pub(super) fn queue_choice(row: &Value) -> Option<SavedRelationQueueItem> {
    let obj = row.as_object()?;
    if !obj.keys().all(|k| {
        matches!(
            k.as_str(),
            "id" | "revision"
                | "text"
                | "mode"
                | "files"
                | "images"
                | "annotations"
                | "at"
                | "updatedAt"
                | "runOptions"
                | "delivery"
                | "requiredChecks"
        )
    }) || !(row["delivery"].is_null() || row["delivery"] == "ready")
        || !(row["requiredChecks"].is_null()
            || row["requiredChecks"]
                .as_array()
                .is_some_and(|c| c.is_empty()))
        || !matches!(row["mode"].as_str(), Some("chat" | "plan"))
        || obj
            .get("runOptions")
            .is_some_and(|v| task_edit::restored_run_options(v) != *v)
    {
        return None;
    }
    let id = row["id"].as_str().filter(|s| valid_id(s))?;
    let text = row["text"]
        .as_str()
        .filter(|s| !s.trim().is_empty() && s.encode_utf16().count() <= 16000)?;
    let revision = obj
        .get("revision")
        .map_or(Some(0), Value::as_u64)
        .filter(|n| *n <= 9_007_199_254_740_991)?;
    check_fork_media(row).ok()?;
    let files = row["files"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|f| f["path"].as_str().map(str::to_owned))
        .collect::<Option<Vec<_>>>()?;
    Some(SavedRelationQueueItem {
        id: id.into(),
        text: text.into(),
        revision,
        mode: row["mode"].as_str()?.into(),
        files,
        images: row["images"].as_array().map_or(0, Vec::len),
        annotations: row["annotations"].as_array().map_or(0, Vec::len),
    })
}
fn source_rows(
    roots: &OrdinarySourceRoots,
    db: &Connection,
    selected: (Option<&str>, Option<&str>),
    project: &str,
    task: &str,
) -> Result<(Target, (String, String))> {
    source_rows_scoped(roots,db,selected,project,task,&[])
}

fn source_rows_scoped(
    roots: &OrdinarySourceRoots,
    db: &Connection,
    selected: (Option<&str>, Option<&str>),
    project: &str,
    task: &str,
    owners: &[SavedNavigationBinding],
) -> Result<(Target, (String, String))> {
    no_pending_session_open(roots)?;
    let basis = target_for_navigation(
        db, selected.0, selected.1, project,
        &Operation::Select(Some(task), None), false, owners,
    )?;
    let app = json_value(&basis.app)?;
    let t = basis.task.as_ref().ok_or(Stale)?;
    if !t["reviewContract"].is_null()
        || t["goal"]["driver"]["armed"] == true
        || t["archived"] == true
        || !matches!(t["mode"].as_str(), Some("manual" | "demo" | "muse"))
    {
        return Err(Unsupported);
    }
    let previous: Option<String> = db
        .query_row(
            "SELECT json FROM code_drafts WHERE draft_key=?1 AND length(CAST(json AS BLOB))<=?2",
            params![format!("{project}:{task}"), DRAFT_LIMIT],
            |r| r.get(0),
        )
        .optional()?;
    if previous.map(|v| json_value(&v)).transpose()?.as_ref()
        != app["drafts"].get(format!("{project}:{task}"))
    {
        return Err(Stale);
    }
    let parent = ancestry(db, project, t, &app)?;
    Ok((basis, parent))
}
fn retained_history(t: &Value) -> Result<Vec<SavedRelationMessage>> {
    if t["promptQueue"].as_array().is_some_and(|rows| {
        rows.iter()
            .any(|r| matches!(r["delivery"].as_str(), Some("sending" | "unknown")))
    }) || t["forkReceipts"].as_array().is_some_and(|rows| {
        rows.iter()
            .any(|r| !matches!(r["status"].as_str(), Some("released" | "rejected")))
    }) {
        return Err(Unsupported);
    }
    let mut messages = Vec::new();
    let mut ids = BTreeSet::new();
    for m in t["messages"]
        .as_array()
        .filter(|rows| rows.len() <= 150)
        .ok_or(Unsupported)?
    {
        let id = m["id"]
            .as_str()
            .filter(|s| !s.is_empty() && s.encode_utf16().count() <= 200)
            .ok_or(Unsupported)?;
        if !ids.insert(id) || !m["at"].is_string() {
            return Err(Unsupported);
        }
        if m["role"] == "system" {
            continue;
        }
        let role = m["role"]
            .as_str()
            .filter(|s| matches!(*s, "user" | "assistant"))
            .ok_or(Unsupported)?;
        let text = m["text"]
            .as_str()
            .filter(|s| s.encode_utf16().count() <= 16000)
            .ok_or(Unsupported)?;
        check_fork_media(m)?;
        messages.push(SavedRelationMessage {
            id: id.into(),
            role: role.into(),
            text: text.into(),
        });
    }
    Ok(messages)
}
fn local_fork_messages(source: &Value) -> Option<Vec<SavedRelationMessage>> {
    if source["nativeSession"]["transport"] == "msp" {
        None
    } else {
        retained_history(source).ok()
    }
}
impl OrdinarySavedRelations {
    /// Advisory only. Recheck the source, workspace and chosen cut on review.
    /// Avoid a workspace snapshot and keep all message bodies on the reader thread.
    pub fn retained_reply_ids(
        profile: Arc<OrdinaryProfile>,
        project: &str,
        task: &str,
        deadline: Instant,
    ) -> Result<Option<BTreeSet<String>>> {
        if !valid_id(project) || !valid_id(task) {
            return Err(Unsupported);
        }
        let roots = OrdinarySourceRoots::prepare(profile)?;
        let (_, _, _, ids) = read_closed_db(&roots, deadline, |db| {
            let (basis, _) = source_rows(&roots, db, (Some(project), Some(task)), project, task)?;
            let source = basis.task.as_ref().ok_or(Stale)?;
            Ok(local_fork_messages(source).map(|rows| {
                rows.into_iter().filter(|row| row.role == "assistant").map(|row| row.id).collect()
            }))
        })?;
        Ok(ids)
    }

    pub fn queued_side_index(&self, queue: &SavedQueue, item: &str, revision: u64) -> Option<usize> {
        if !queue.matches_relation_source(&self.project, &self.task, self.file, self.epoch, &self.stamp) {
            return None;
        }
        self.queue.iter().position(|q| q.id == item && q.revision == revision)
    }

    pub fn load(
        profile: Arc<OrdinaryProfile>,
        project: &str,
        task: &str,
        deadline: Instant,
    ) -> Result<Self> {
        Self::load_review(
            profile,
            (Some(project), Some(task)),
            project,
            task,
            None,
            deadline,
        )
    }
    pub fn load_search_result(
        profile: Arc<OrdinaryProfile>,
        active: (Option<&str>, Option<&str>),
        project: &str,
        task: &str,
        last_updated: &str,
        deadline: Instant,
    ) -> Result<Self> {
        Self::load_review(profile, active, project, task, Some(last_updated), deadline)
    }
    fn load_review(
        profile: Arc<OrdinaryProfile>,
        active: (Option<&str>, Option<&str>),
        project: &str,
        task: &str,
        updated: Option<&str>,
        deadline: Instant,
    ) -> Result<Self> {
        Self::load_scoped(profile,active,project,task,updated,&[],deadline)
    }

    pub fn review_workspace_side(
        profile: Arc<OrdinaryProfile>,
        active: (Option<&str>, Option<&str>),
        project: &str,
        task: &str,
        updated: &str,
        owners: &[SavedChatNavigation],
        deadline: Instant,
    ) -> Result<Self> {
        if owners.is_empty() {
            return Self::load_search_result(profile,active,project,task,updated,deadline);
        }
        let roots=OrdinarySourceRoots::prepare(profile.clone())?;
        SavedChatNavigation::with_owners_write(owners,&roots,deadline,|held| {
            Self::load_scoped(profile,active,project,task,Some(updated),held,deadline)
        })
    }

    fn load_scoped(
        profile: Arc<OrdinaryProfile>,
        active: (Option<&str>, Option<&str>),
        project: &str,
        task: &str,
        updated: Option<&str>,
        owners: &[SavedNavigationBinding],
        deadline: Instant,
    ) -> Result<Self> {
        if !valid_id(project)
            || !valid_id(task)
            || active.0.is_some_and(|id| !valid_id(id))
            || active.1.is_some_and(|id| !valid_id(id))
        {
            return Err(Unsupported);
        }
        let roots = OrdinarySourceRoots::prepare(profile)?;
        let (file, stamp, epoch, (basis, (_, side_parent_title))) =
            read_closed_db(&roots, deadline, |db| {
                source_rows_scoped(&roots, db, active, project, task, owners)
            })?;
        let t = basis.task.as_ref().ok_or(Stale)?;
        if updated.is_some_and(|stamp| t["updatedAt"] != stamp) {
            return Err(Stale);
        }
        let title = t["title"].as_str().ok_or(Unsupported)?.into();
        let project_name = basis.project["name"].as_str().ok_or(Unsupported)?.into();
        let root = basis.project["root"].as_str().ok_or(Unsupported)?;
        if active.0 != Some(project) && owners.iter().any(|o|o.project==project) {
            return Err(Unsupported);
        }
        let (workspace_revision, switch_scripts, previous_workspace) = if active.0 != Some(project)
        {
            // Normal local navigation refreshes scripts and Git metadata. The plain-root
            // reader admits a project switch only when it can reproduce that projection.
            let src = source::SourceCapture::open(&roots, root, deadline)?;
            let app = json_value(&basis.app)?;
            let previous = app["activeProject"]["root"]
                .as_str()
                .map(|path| roots.hold_project_workspace(path))
                .transpose()?;
            (src.revision.clone(), Some(src.scripts.clone()), previous)
        } else {
            (
                super::super::exec_turn::reviewer_snapshot(
                    &roots,
                    root,
                    deadline,
                    None,
                    |_, revision, verify| {
                        verify()?;
                        Ok(revision.to_owned())
                    },
                )?,
                None,
                None,
            )
        };
        let messages = local_fork_messages(t);
        let queue = t["promptQueue"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|_| active == (Some(project), Some(task)))
            .filter_map(queue_choice)
            .collect();
        Ok(Self {
            roots,
            basis,
            reviewed_owners: owners.to_vec(),
            project: project.into(),
            task: task.into(),
            file,
            stamp,
            epoch,
            workspace_revision,
            prior_project: active.0.map(str::to_owned),
            prior_task: active.1.map(str::to_owned),
            previous_workspace,
            switch_scripts,
            project_name,
            title,
            side_parent_title,
            can_fork: messages.is_some(),
            messages: messages.unwrap_or_default(),
            queue,
        })
    }
    pub fn project_id(&self) -> &str {
        &self.project
    }
    pub fn task_id(&self) -> &str {
        &self.task
    }
    pub fn workspace_root(&self) -> Option<&str> {
        self.basis.project["root"].as_str()
    }
    pub fn matches_active(&self, project: Option<&str>, task: Option<&str>) -> bool {
        self.prior_project.as_deref() == project && self.prior_task.as_deref() == task
    }
    pub fn create(&self, action: &SavedRelationAction, deadline: Instant) -> Result<String> {
        if !self.reviewed_owners.is_empty() {return Err(Stale);}
        let _msp = super::super::msp_session::session_slot(&self.roots, true)?;
        let _exec = super::super::exec_turn::offline_slot(&self.roots)?;
        self.create_scoped(action,&[],deadline)
    }

    pub fn create_workspace_side(
        &self, text: &str, owners: &[SavedChatNavigation], deadline: Instant,
    ) -> Result<String> {
        if text.is_empty() || text.trim()!=text || text.contains('\0') || text.encode_utf16().count()>12000 {
            return Err(Unsupported);
        }
        let action=SavedRelationAction::Side {text:text.to_owned()};
        if owners.is_empty() {return self.create(&action,deadline);}
        // Only a new text draft may be linked while other sessions own chats.
        // Forks and queue transfers keep their exclusive offline checks.
        SavedChatNavigation::with_owners_write(owners,&self.roots,deadline,|held| {
            if self.reviewed_owners.as_slice()!=held {return Err(Stale);}
            self.create_scoped(&action,held,deadline)
        })
    }

    fn create_scoped(&self, action:&SavedRelationAction, owners:&[SavedNavigationBinding], deadline:Instant) -> Result<String> {
        let source = self.basis.task.as_ref().ok_or(Stale)?;
        let root = self.basis.project["root"].as_str().ok_or(Unsupported)?;
        let choice = match action {
            SavedRelationAction::QueuedSide { item, revision } => {
                if !self.matches_active(Some(&self.project), Some(&self.task)) {
                    return Err(Stale);
                }
                // Require the exact item exposed by this review, not merely an
                // otherwise valid row in its saved source snapshot.
                let mut reviewed = self.queue.iter().filter(|row| row.id == *item);
                if reviewed.next().is_none_or(|row| row.revision != *revision) || reviewed.next().is_some() {
                    return Err(Stale);
                }
                let rows = source["promptQueue"].as_array().ok_or(Stale)?;
                let mut matching = rows.iter().filter(|r| r["id"] == *item);
                let row = matching.next().ok_or(Stale)?;
                if matching.next().is_some()
                    || queue_choice(row).is_none_or(|q| q.revision != *revision)
                {
                    return Err(Stale);
                }
                Some(row)
            }
            SavedRelationAction::Fork { message_id } => {
                if source["nativeSession"]["transport"] == "msp" {
                    return Err(Unsupported);
                }
                let rows = retained_history(source)?;
                if message_id
                    .as_ref()
                    .is_some_and(|id| !rows.iter().any(|r| r.id == *id))
                {
                    return Err(Stale);
                }
                None
            }
            SavedRelationAction::Side { text } => {
                if text.encode_utf16().count() > 16000 {
                    return Err(Unsupported);
                }
                None
            }
        };
        let references = choice
            .and_then(|r| r["files"].as_array())
            .map_or(&[][..], Vec::as_slice);
        let held_files = if references.is_empty() {
            None
        } else {
            Some(steering_sources(&self.roots, root, references, deadline)?.2)
        };
        let _media = choice
            .map(|v| shelf::hold_relation_images(&self.roots, &self.project, v))
            .transpose()?;
        let latest = |db: &Connection| {
            source_rows_scoped(
                &self.roots, db, (self.prior_project.as_deref(), self.prior_task.as_deref()),
                &self.project, &self.task, owners,
            )
        };
        let (id, stamp, epoch, (basis, _)) = read_closed_db(&self.roots, deadline, latest)?;
        if id != self.file || stamp != self.stamp || epoch != self.epoch || basis != self.basis {
            return Err(Stale);
        }
        let switching = self
            .switch_scripts
            .as_ref()
            .map(|scripts| {
                let src = source::SourceCapture::open(&self.roots, root, deadline)?;
                if src.scripts != *scripts || src.revision != self.workspace_revision {
                    return Err(Stale);
                }
                Ok(src)
            })
            .transpose()?;
        let next_project = self.switch_scripts.as_ref().map(|scripts| {
            let mut p = self.basis.project.clone();
            p["scripts"] = scripts.clone();
            p["branch"] = Value::Null;
            p["repositoryUrl"] = Value::Null;
            p
        });
        let ((child, post), epoch) = super::super::exec_turn::reviewer_snapshot(
            &self.roots,
            root,
            deadline,
            Some(&self.workspace_revision),
            |files, revision, verify| {
                commit_closed(
                    &self.roots,
                    self.file,
                    &self.stamp,
                    self.epoch,
                    deadline,
                    |db| {
                        let (observed, main) = latest(db)?;
                        if observed != self.basis {
                            return Err(Stale);
                        }
                        create_relation(
                            db,
                            &self.project,
                            source,
                            &observed.app,
                            next_project.as_ref(),
                            main,
                            action,
                            choice,
                            files,
                            revision,
                        )
                    },
                    || {
                        if let Some(src) = &switching {
                            src.verify(&self.roots, deadline)?;
                        }
                        if let Some(prev) = &self.previous_workspace {
                            self.roots.check_project_workspace(prev)?;
                        }
                        no_pending_session_open(&self.roots)?;
                        if let Some(held) = &held_files {
                            held(deadline)?;
                        }
                        verify()
                    },
                )
            },
        )?;
        let (file, _, actual, app) = read_closed_db(&self.roots, deadline, |db| {
            Ok(db.query_row("SELECT json FROM app WHERE id=1", [], |r| {
                r.get::<_, String>(0)
            })?)
        })
        .map_err(|_| Unknown)?;
        if file != self.file || actual != epoch || app != post {
            return Err(Unknown);
        }
        Ok(child)
    }
}

include!("closed_code_relations_publish.rs");
