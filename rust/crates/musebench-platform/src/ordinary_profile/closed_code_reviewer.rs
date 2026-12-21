// A one-use, source-bound invitation to run the original independent review contract.
pub struct SavedReviewerRequest {
    profile: Arc<OrdinaryProfile>,
    project: String,
    parent: String,
    root: String,
    destination:Value,
    source_project:Value,
    role: String,
    question: String,
    revision: String,
    file: Identity,
    stamp: DatabaseStamp,
    epoch: u64,
}
fn reviewer_prompt(role: &str, question: &str, revision: &str) -> String {
    format!("Independent {role} review. Source revision: {revision}.\nQuestion: {question}\nInspect current files, find concrete evidence and do not edit files. This instruction is not a filesystem permission boundary; existing sandbox and approval controls still apply. Do not start child agents or external side effects.\nReturn only JSON: {{\"findings\":[{{\"severity\":\"high|medium|low\",\"path\":\"relative/file\",\"line\":1,\"message\":\"concrete problem\",\"evidence\":\"observed evidence\"}}],\"unresolved\":[\"checks or facts you could not verify\"]}}. Use an empty findings array when no supported findings exist. Do not infer passing tests from the absence of errors.")
}
fn parent_rows(
    roots: &OrdinarySourceRoots,
    db: &Connection,
    project: &str,
    parent: &str,
) -> Result<(Value, Value)> {
    no_pending_session_open(roots)?;
    let reviewed = target_for_checkout(
        db,
        Some(project),
        Some(parent),
        project,
        &Operation::Create("", ChatMode::DisconnectedMuse, None),true,
    )?;
    let app = json_value(&reviewed.app)?;
    if app["task"]["archived"] == true
        || !app["task"]["reviewContract"].is_null()
        || app["task"]["goal"]["driver"]["armed"] == true
    {
        return Err(Unsupported);
    }
    let children = &app["task"]["reviewChildren"];
    if let Some(children) = children.as_array() {
        if children.len() >= 3 {
            return Err(Unsupported);
        }
        let mut seen = BTreeSet::new();
        for id in children {
            let id = id.as_str().filter(|id| valid_id(id)).ok_or(Unsupported)?;
            if !seen.insert(id) || !db.query_row("SELECT EXISTS(SELECT 1 FROM tasks WHERE id=? AND json_extract(json,'$.reviewContract.parentTaskId')=? AND json_extract(json,'$.reviewContract.parentProjectId')=?)",params![id,parent,project],|r|r.get::<_,bool>(0))?{
                return Err(Stale);
            }
        }
    } else if !children.is_null() {
        return Err(Unsupported);
    }
    Ok((app, reviewed.project))
}

impl SavedReviewerRequest {
    pub fn inspect(
        profile: Arc<OrdinaryProfile>,
        project: &str,
        parent: &str,
        role: &str,
        question: &str,
        deadline: Instant,
    ) -> Result<Self> {
        Self::inspect_checkout(profile,project,parent,project,role,question,deadline)
    }
    pub fn inspect_checkout(profile:Arc<OrdinaryProfile>,project:&str,parent:&str,destination:&str,role:&str,question:&str,deadline:Instant)->Result<Self>{
        if !valid_id(project)
            || !valid_id(parent)
            || !matches!(role, "correctness" | "tests" | "investigator")
            || question.trim().is_empty()
            || question.contains('\0')
            || question.encode_utf16().count() > 2000
        {
            return Err(Unsupported);
        }
        let roots = OrdinarySourceRoots::prepare(profile.clone())?;
        let (file, stamp, epoch, (app, proj, dest)) = read_closed_db(&roots, deadline, |db| {
            let (app,proj)=parent_rows(&roots, db, project, parent)?;
            let dest=review_projects(db,&app,&proj,destination)?;
            Ok((app,proj,dest))
        })?;
        let root = dest["root"].as_str().ok_or(Unsupported)?.to_owned();
        let revision =
            paired_snapshot(&roots, &proj,&dest, deadline, None, |_, revision, verify| {
                if app["task"]["revision"] != revision {
                    return Err(Stale);
                }
                verify()?;
                Ok(revision.to_owned())
            })?;
        Ok(Self {
            profile,
            project: project.into(),
            parent: parent.into(),
            root,
            source_project:proj,
            destination:dest,
            role: role.into(),
            question: question.into(),
            revision,
            file,
            stamp,
            epoch,
        })
    }
    pub fn project_id(&self) -> &str {
        &self.project
    }
    pub fn parent_id(&self) -> &str {
        &self.parent
    }
    pub fn workspace_root(&self) -> &str {
        &self.root
    }
    pub fn revision(&self) -> &str {
        &self.revision
    }
    pub fn role(&self) -> &str {
        &self.role
    }
    pub fn question(&self) -> &str {
        &self.question
    }
    pub fn prompt(&self) -> String {
        reviewer_prompt(&self.role, &self.question, &self.revision)
    }
    pub(crate) fn profile(&self) -> Arc<OrdinaryProfile> {
        self.profile.clone()
    }
    pub(crate) fn verify_parent(&self, deadline: Instant) -> Result<()> {
        let roots = OrdinarySourceRoots::prepare(self.profile.clone())?;
        let (file, stamp, epoch, (app, p)) = read_closed_db(&roots, deadline, |db| {
            parent_rows(&roots, db, &self.project, &self.parent)
        })?;
        if file != self.file
            || stamp != self.stamp
            || epoch != self.epoch
            || p != self.source_project
            || !app["projects"].as_array().is_some_and(|ps|ps.contains(&self.destination))
            || app["task"]["revision"] != self.revision
        {
            return Err(Stale);
        }
        hold_project_link(&roots, &self.source_project)?;
        hold_project_link(&roots, &self.destination)?;
        Ok(())
    }
    pub(crate) fn activate(self, deadline: Instant) -> Result<SavedExecReview> {
        self.verify_parent(deadline)?;
        let roots = OrdinarySourceRoots::prepare(self.profile.clone())?;
        let prompt = self.prompt();
        let to=self.destination["id"].as_str().ok_or(Unsupported)?;
        let (child, contract) = paired_snapshot(
            &roots,
            &self.source_project,&self.destination,
            deadline,
            Some(&self.revision),
            |files, revision, verify| {
                if revision != self.revision {
                    return Err(Stale);
                }
                let ((id, contract), epoch) = commit_closed(
                    &roots,
                    self.file,
                    &self.stamp,
                    self.epoch,
                    deadline,
                    |db| {
                        let (mut app, p) = parent_rows(&roots, db, &self.project, &self.parent)?;
                        if p!=self.source_project||review_projects(db,&app,&p,to)?!=self.destination{return Err(Stale);}
                        let old = app.to_string();
                        let mut parent = app["task"].clone();
                        let now:String=db.query_row("SELECT max(strftime('%Y-%m-%dT%H:%M:%fZ','now'),strftime('%Y-%m-%dT%H:%M:%fZ',?,'+0.001 seconds'))",[parent["updatedAt"].as_str().ok_or(Unsupported)?],|r|r.get(0))?;
                        let mut options=task_edit::restored_run_options(&parent["runOptions"]);
                        options["approval"] = json!("ask");
                        options["budget"] = json!("standard");
                        let mut child = create_task(
                            db,
                            to,
                            &format!("Review · {}", self.question),
                            ChatMode::DisconnectedMuse,
                            Some(&options),
                            files,
                            revision,
                            &now,
                        )?;
                        let id = child["id"].as_str().ok_or(Unsupported)?.to_owned();
                        let contract = json!({"parentTaskId":self.parent,"parentProjectId":self.project,"sourceRevision":revision,"inputRevision":revision,
                    "role":self.role,"question":self.question,"budget":"standard","createdAt":now});
                        child["reviewContract"] = contract.clone();
                        parent["queuePaused"] = json!(true);
                        parent["queueHold"] = json!(parent["promptQueue"]
                            .as_array()
                            .is_some_and(|q| !q.is_empty()));
                        parent["updatedAt"] = json!(now);
                        if parent["reviewChildren"].is_null() {
                            parent["reviewChildren"] = json!([]);
                        }
                        parent["reviewChildren"]
                            .as_array_mut()
                            .ok_or(Unsupported)?
                            .push(json!(id));
                        let summaries = app["tasks"].as_array_mut().ok_or(Unsupported)?;
                        let summary = summaries
                            .iter_mut()
                            .find(|s| s["id"] == self.parent)
                            .ok_or(Stale)?;
                        summary["updatedAt"] = json!(now);
                        summaries.insert(0,json!({"id":id,"projectId":to,"title":child["title"],"chatRelation":null,"mode":"muse",
                    "createdAt":now,"updatedAt":now,"acceptedRevision":null,"runtimeBusy":false,"runtimeStatus":null,"runtimeComplete":false,"pinned":false,"archived":false,"archivedAt":null}));
                        summaries
                            .sort_by(|a, b| b["updatedAt"].as_str().cmp(&a["updatedAt"].as_str()));
                        if to!=self.project {
                            let mut dest=self.destination.clone();
                            let mut scripts=serde_json::Map::new();
                            if let Some(package)=files.as_object().and_then(|fs|fs.iter().find(|(k,_)|k.eq_ignore_ascii_case("package.json")).map(|(_,v)|v)){
                                let data=json_value(package["text"].as_str().ok_or(Unsupported)?)?;
                                for(key,value)in data["scripts"].as_object().into_iter().flatten(){
                                    let mut chars=key.bytes();
                                    if value.is_string()&&chars.next().is_some_and(|c|c.is_ascii_alphanumeric()||c==b'_')&&chars.all(|c|c.is_ascii_alphanumeric()||b"_:.-".contains(&c)){scripts.insert(key.clone(),value.clone());}
                                }
                            }
                            dest["scripts"]=Value::Object(scripts);
                            dest["branch"]=Value::Null; dest["repositoryUrl"]=Value::Null;
                            if db.execute("UPDATE projects SET json=? WHERE id=?",params![dest.to_string(),to])?!=1{return Err(Stale);}
                            let list=app["projects"].as_array_mut().ok_or(Unsupported)?;
                            *list.iter_mut().find(|v|v["id"]==to).ok_or(Stale)?=dest.clone();
                            app["activeProject"]=dest;
                        }
                        let draft_key = format!("{to}:{id}");
                        let draft = json!({"text":prompt,"mode":"plan","files":[],"images":[],"annotations":[],"updatedAt":now});
                        app["drafts"][&draft_key] = draft.clone();
                        app["task"] = child.clone();
                        app["error"] = Value::Null;
                        let app = app.to_string();
                        if app.len() > MEMBERS_LIMIT as usize {
                            return Err(Unsupported);
                        }
                        db.execute(
                            "INSERT INTO tasks(id,json) VALUES(?,?)",
                            params![id, child.to_string()],
                        )?;
                        db.execute(
                            "INSERT INTO code_drafts(draft_key,json) VALUES(?,?)",
                            params![draft_key, draft.to_string()],
                        )?;
                        if db.execute(
                            "UPDATE tasks SET json=? WHERE id=?",
                            params![parent.to_string(), self.parent],
                        )? != 1
                        {
                            return Err(Stale);
                        }
                        if db.execute(
                            "UPDATE app SET json=? WHERE id=1 AND json(json)=json(?)",
                            params![app, old],
                        )? != 1
                        {
                            return Err(Stale);
                        }
                        Ok((id, contract))
                    },
                    || {
                        no_pending_session_open(&roots)?;
                        verify()
                    },
                )?;
                let (file,_,actual,bound)=read_closed_db(&roots,deadline,|db|{
                Ok(db.query_row("SELECT EXISTS(SELECT 1 FROM tasks c JOIN tasks p ON p.id=?2 JOIN app a ON a.id=1 WHERE c.id=?1
                    AND json_extract(a.json,'$.task')=json(c.json) AND json_extract(c.json,'$.reviewContract.parentTaskId')=p.id
                    AND EXISTS(SELECT 1 FROM json_each(p.json,'$.reviewChildren') WHERE value=c.id))",params![id,self.parent],|r|r.get::<_,bool>(0))?)
            }).map_err(|_|Unknown)?;
                if file != self.file || actual != epoch || !bound {
                    return Err(Unknown);
                }
                Ok((id, contract))
            },
        )?;
        SavedExecReview::issued_reviewer(
            self.profile,
            to,
            &child,
            &contract,
            &prompt,
            deadline,
        )
        .map_err(|_| Unknown)
    }
}

include!("closed_reviewer_checkout.rs");

mod public {include!("closed_reviewer_grant.rs");}
pub use public::RetainedReviewerCreation;

mod stop {include!("closed_reviewer_stop.rs");}
pub use stop::ReviewedReviewerStop;

mod integration { use super::*; include!("closed_reviewer_integration.rs"); }
pub use integration::SavedReviewerIntegration;
