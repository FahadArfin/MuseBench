use super::*;

const NATIVE_DRIVER: &str = "restricted-chat-direct-check-v1";
const GOAL_SLOT: &str = "ordinary-goal-continuation.lock";

pub struct SavedGoalReview {
    source: Source,
    pub objective: String,
    pub scripts: Vec<String>,
    pub workspace_root: String,
    rounds: u8,
    minutes: u8,
    revision: String,
}

#[derive(Clone, Debug)]
pub(super) struct GoalTurn {
    pub(super) id: String,
    pub(super) deadline: Instant,
    pub(super) prompt: String,
    pub(super) driver: Value,
    pub(super) before: sequence::SequenceBasis,
    pub(super) after: Arc<Mutex<Option<sequence::SequenceBasis>>>,
}

pub(crate) struct ActiveGoal {
    review: SavedGoalReview,
    id: String,
    deadline: Instant,
    _slot: File,
}

fn source(
    profile: Arc<OrdinaryProfile>,
    project: &str,
    task: &str,
    deadline: Instant,
) -> Result<Source> {
    if !valid_id(project) || !valid_id(task) {
        return Err(Unsupported);
    }
    let roots = OrdinarySourceRoots::prepare(profile)?;
    let (file, stamp, epoch, rows) =
        read_closed_db(&roots, deadline, |db| rows(db, project, task))?;
    let p = parse(&rows.project)?;
    let workspace = Arc::new(roots.hold_project_workspace(p["root"].as_str().ok_or(Unsupported)?)?);
    Ok(Source {
        roots,
        workspace,
        rows,
        file,
        stamp,
        epoch,
        project: project.into(),
        task: task.into(),
        scheduled: None,
        transaction: None,
    })
}

fn project_revision(s: &Source, deadline: Instant) -> Result<String> {
    let p = parse(&s.rows.project)?;
    context::reviewer_snapshot(
        &s.roots,
        p["root"].as_str().ok_or(Unsupported)?,
        deadline,
        None,
        |_, rev, verify| {
            verify()?;
            Ok(rev.into())
        },
    )
}

fn millis() -> Result<u64> {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|d| u64::try_from(d.as_millis()).ok())
        .ok_or(Unsupported)
}



fn turn_prompt(t: &Value, objective: &str) -> Result<String> {
    let mut prompt = format!(
        "Continue this objective within the current run budget: {}\nVerify the existing work. Avoid repeating completed external actions. The app will run the saved validation profile when you finish.",
        objective
    );
    if t["check"]["status"] == "failed" {
        prompt.push_str(&format!(
            "\nValidation failed ({}):\n{}",
            t["check"]["script"].as_str().ok_or(Stale)?,
            super::super::project_check_record::tail(t["check"]["log"].as_str().ok_or(Stale)?, 6000)
        ));
    }
    Ok(prompt)
}

fn valid_scripts(list: &Value) -> Result<Vec<String>> {
    let names: Vec<String> = serde_json::from_value(list.clone()).map_err(|_| Unsupported)?;
    let mut unique = std::collections::HashSet::new();
    if !(1..=8).contains(&names.len())
        || names.iter().any(|name| {
            let mut chars = name.bytes();
            !matches!(chars.next(),Some(c) if c.is_ascii_alphanumeric() || c==b'_')
                || name.len() > 100
                || !chars.all(|c| c.is_ascii_alphanumeric() || b"_:.-".contains(&c))
                || !unique.insert(name)
        })
    {
        return Err(Unsupported);
    }
    Ok(names)
}

fn recover(s: &mut Source, deadline: Instant) -> Result<()> {
    let t = parse(&s.rows.task)?;
    if t["goal"]["driver"]["armed"] != true || t["goal"]["driver"]["nativeOwner"] != NATIVE_DRIVER {
        return Ok(());
    }
    let task = s.task.clone();
    let _slot = recovery::named_slot(&s.roots, GOAL_SLOT)?;
    // A lost process cannot authorize another round. The real receipt remains
    // available through the ordinary recovery path even if delivery was uncertain.
    s.edit(deadline, |db,raw|{
                let mut t=parse(&raw.task)?;
                if t["check"]["status"]=="running" && (t["goal"]["driver"]["phase"]!="checking" || t["check"]["id"]!=t["goal"]["driver"]["nativeCheckId"]){return Err(Unknown);}
                t["goal"]["driver"]["armed"]=false.into();
                t["goal"]["driver"]["reason"]="Restarted; explicitly start a new bounded continuation".into();
                if t["validationRun"]["status"]=="running" {t["validationRun"]["status"]="interrupted".into();}
                if t["check"]["status"]=="running" {
                    let id=t["check"]["id"].as_str().ok_or(Unsupported)?.to_owned();
                    db.execute("UPDATE captured_outputs SET status='interrupted' WHERE task_id=?1 AND id=?2 AND status='running'",params![&task,id])?;
                    t["check"]["status"]="unknown".into(); t["check"]["cleanupConfirmed"]=false.into();
                }
                records::save(db,raw,&mut t)
            })?;
    Ok(())
}

impl SavedGoalReview {
    pub(crate) fn recover_selected(
        profile: Arc<OrdinaryProfile>,
        project: &str,
        task: &str,
        deadline: Instant,
    ) -> Result<()> {
        let roots = OrdinarySourceRoots::prepare(profile.clone())?;
        let (_, _, _, has_owner) = read_closed_db(&roots, deadline, |db| {
            let yes: bool=db.query_row("SELECT EXISTS(SELECT 1 FROM app a JOIN tasks t ON t.id=?1 WHERE a.id=1 AND json_extract(a.json,'$.task.id')=t.id AND json_extract(a.json,'$.activeProject.id')=?2 AND json_extract(t.json,'$.projectId')=?2 AND json_extract(t.json,'$.goal.driver.nativeOwner')=?3 AND json_extract(t.json,'$.goal.driver.armed')=1)",params![task,project,NATIVE_DRIVER],|r|r.get(0))?;
            Ok(yes)
        })?;
        if has_owner {
            recover(&mut source(profile, project, task, deadline)?, deadline)?;
        }
        Ok(())
    }

    pub fn load(
        profile: Arc<OrdinaryProfile>,
        project: &str,
        task: &str,
        rounds: u8,
        minutes: u8,
        deadline: Instant,
    ) -> Result<Self> {
        if !(1..=8).contains(&rounds) || !(1..=60).contains(&minutes) {
            return Err(Unsupported);
        }
        let mut s = source(profile, project, task, deadline)?;
        recover(&mut s, deadline)?;
        let a = parse(&s.rows.app)?;
        let t = parse(&s.rows.task)?;
        let p = parse(&s.rows.project)?;
        state_for(&a, &t, &p, None, None)?;
        let objective = t["goal"]["objective"]
            .as_str()
            .filter(|s| !s.trim().is_empty() && s.encode_utf16().count() <= 1000)
            .ok_or(Unsupported)?
            .to_owned();
        if t["promptQueue"].as_array().is_some_and(|v| !v.is_empty())
            || !matches!(t["goal"]["status"].as_str(), Some("active" | "paused"))
        {
            return Err(Unsupported);
        }
        let scripts = valid_scripts(&p["validationScripts"])?;
        let workspace_root = p["root"].as_str().ok_or(Unsupported)?.to_owned();
        let options = t
            .get("runOptions")
            .cloned()
            .unwrap_or_else(|| json!({"reasoning":"high","approval":"ask","budget":"extended"}));
        validate_options(&options, true)?;
        // Reject unsupported replay or input before issuing an armed receipt.
        let mut first = t.clone();
        first["goal"]["status"] = "active".into();
        let prompt = turn_prompt(&first, &objective)?;
        let revision = context::assemble(
            &first,
            &p,
            a["memories"].as_str().ok_or(Unsupported)?,
            &prompt,
            &[],
            &s.roots,
            &s.workspace,
            deadline,
        )?
        .revision;
        s.current(deadline)?;
        Ok(Self {
            source: s,
            objective,
            scripts,
            workspace_root,
            rounds,
            minutes,
            revision,
        })
    }

    pub(crate) fn scope(&self) -> (Arc<OrdinaryProfile>, &str, &str, &str) {
        (
            self.source.roots.profile.clone(),
            &self.source.project,
            &self.source.task,
            &self.workspace_root,
        )
    }
    #[cfg(test)]
    pub(crate) fn read_goal_task(
        profile: Arc<OrdinaryProfile>,
        project: &str,
        task: &str,
        deadline: Instant,
    ) -> Result<Value> {
        let s = source(profile, project, task, deadline)?;
        let t = parse(&s.rows.task)?;
        Ok(json!({"id":t["id"],"goal":t["goal"]}))
    }
    pub fn budget(&self) -> (u8, u8) {
        (self.rounds, self.minutes)
    }

    pub(crate) fn arm(mut self, deadline: Instant) -> Result<ActiveGoal> {
        let slot = recovery::named_slot(&self.source.roots, GOAL_SLOT)?;
        let _turn_idle = recovery::process_slot(&self.source.roots)?;
        if project_revision(&self.source, deadline)? != self.revision {
            return Err(Stale);
        }
        let ends = Instant::now() + Duration::from_secs(u64::from(self.minutes) * 60);
        let wall = millis()? + u64::from(self.minutes) * 60000;
        let mut id = String::new();
        let task = self.source.task.clone();
        self.source.edit(deadline,|db,raw|{
            records::eligible(db,&task)?;
            id=journal::uuid(db)?;
            let mut t=parse(&raw.task)?;
            t["goal"]["status"]="active".into();
            t["goal"]["driver"]=json!({"id":id,"armed":true,"phase":"pending","rounds":0,"maxRounds":self.rounds,"deadline":wall,"minutes":self.minutes,"repeatedFailures":0,"lastFailure":"","reason":"","nativeOwner":NATIVE_DRIVER});
            records::save(db,raw,&mut t)
        })?;
        Ok(ActiveGoal {
            review: self,
            id,
            deadline: ends,
            _slot: slot,
        })
    }
}

impl ActiveGoal {
    pub(crate) fn start_receipt(&self, deadline: Instant) -> Result<(Value, u64)> {
        self.review.source.current(deadline)?;
        let t = parse(&self.review.source.rows.task)?;
        let d = &t["goal"]["driver"];
        if d["id"] != self.id || d["armed"] != true || d["phase"] != "pending" || d["rounds"] != 0 {
            return Err(Stale);
        }
        Ok((
            json!({"taskId":t["id"],"driverId":d["id"],"armed":true,"maxRounds":d["maxRounds"],"deadline":d["deadline"]}),
            self.review.source.epoch,
        ))
    }
    pub(crate) fn deadline(&self) -> Instant {
        self.deadline
    }
    pub(crate) fn id(&self) -> &str {
        &self.id
    }
    pub(crate) fn count(&self) -> usize {
        self.review.scripts.len()
    }
    fn edit(
        &mut self,
        deadline: Instant,
        f: impl FnOnce(&Connection, &mut Value) -> Result<()>,
    ) -> Result<()> {
        let id = &self.id;
        self.review.source.edit(deadline, |db, raw| {
            let mut t = parse(&raw.task)?;
            if t["goal"]["driver"]["id"] != *id || t["goal"]["driver"]["armed"] != true {
                return Err(Stale);
            }
            f(db, &mut t)?;
            records::save(db, raw, &mut t)
        })
    }
    pub(crate) fn pause(&mut self, reason: &str, deadline: Instant) -> Result<()> {
        self.edit(deadline, |_, t| {
            t["goal"]["driver"]["armed"] = false.into();
            t["goal"]["driver"]["reason"] = reason.into();
            if t["validationRun"]["status"] == "running" {
                t["validationRun"]["status"] = "cancelled".into();
            }
            Ok(())
        })
    }
    pub(crate) fn turn(&mut self, deadline: Instant) -> Result<(SavedExecReview, GoalPost)> {
        if Instant::now() >= self.deadline {
            return Err(Stale);
        }
        let max = self.review.rounds;
        self.edit(deadline, |_, t| {
            let d = &mut t["goal"]["driver"];
            let n = d["rounds"].as_u64().ok_or(Stale)?;
            if n >= u64::from(max) || !matches!(d["phase"].as_str(), Some("pending" | "checking")) {
                return Err(Stale);
            }
            d["rounds"] = (n + 1).into();
            d["phase"] = "running".into();
            Ok(())
        })?;
        let t = parse(&self.review.source.rows.task)?;
        let prompt = turn_prompt(&t, &self.review.objective)?;
        let after = Arc::new(Mutex::new(None));
        let issued = GoalTurn {
            id: self.id.clone(),
            deadline: self.deadline,
            prompt,
            driver: t["goal"]["driver"].clone(),
            before: sequence::SequenceBasis::read(&self.review.source),
            after: after.clone(),
        };
        let (profile, p, t, _) = self.review.scope();
        let review =
            SavedExecReview::load_source(profile, p, t, None, None, None, Some(&issued), deadline)?;
        Ok((review, GoalPost(after)))
    }
    pub(crate) fn accept_post(&mut self, post: GoalPost, deadline: Instant) -> Result<()> {
        let (profile, p, t, _) = self.review.scope();
        let actual = source(profile, p, t, deadline)?;
        if post.0.lock().map_err(|_| Unknown)?.take().as_ref()
            != Some(&sequence::SequenceBasis::read(&actual))
        {
            return Err(Unknown);
        }
        self.review.source = actual;
        Ok(())
    }
    pub(crate) fn begin_checks(&mut self, deadline: Instant) -> Result<String> {
        let rev = project_revision(&self.review.source, deadline)?;
        let scripts = self.review.scripts.clone();
        self.edit(deadline, |_, t| {
            if t["goal"]["driver"]["phase"] != "running" {
                return Err(Stale);
            }
            t["goal"]["driver"]["phase"] = "checking".into();
            t["validationRun"] =
                json!({"scripts":scripts,"revision":rev,"index":0,"status":"running"});
            Ok(())
        })?;
        Ok(rev)
    }
    pub(crate) fn start_check(
        &mut self,
        index: usize,
        command: &str,
        revision: &str,
        deadline: Instant,
    ) -> Result<String> {
        if self.deadline <= Instant::now()
            || project_revision(&self.review.source, deadline)? != revision
        {
            return Err(Stale);
        }
        let name = self.review.scripts.get(index).ok_or(Stale)?.clone();
        let mut id = String::new();
        self.edit(deadline,|db,t|{
            if t["goal"]["driver"]["phase"]!="checking" || t["validationRun"]["status"]!="running" || t["validationRun"]["revision"]!=revision{return Err(Stale);}
            t["validationRun"]["index"]=index.into();id=journal::uuid(db)?;
            t["goal"]["driver"]["nativeCheckId"]=id.clone().into();
            super::super::project_check_record::begin(db,t,&id,&name,command,revision)?;
            Ok(())
        })?;
        Ok(id)
    }
    pub(crate) fn check_fence(&self) -> impl Fn() -> bool + Send + Sync + 'static {
        let s = &self.review.source;
        let fence = Fence {
            transaction:None,
            roots: s.roots.clone(),
            workspace: s.workspace.clone(),
            file: s.file,
            sample: Mutex::new((s.stamp(), s.epoch, None)),
            valid: AtomicBool::new(true),
        };
        move || fence.current()
    }
    pub(crate) fn end_check(
        &mut self,
        index: usize,
        id: &str,
        status: &str,
        code: Option<u32>,
        log: &str,
        cleanup: bool,
        deadline: Instant,
    ) -> Result<String> {
        let t = parse(&self.review.source.rows.task)?;
        let before = t["validationRun"]["revision"].as_str().ok_or(Stale)?;
        let status = if !cleanup {
            "unknown"
        } else if matches!(status, "passed" | "failed")
            && project_revision(&self.review.source, deadline)
                .ok()
                .as_deref()
                != Some(before)
        {
            "stale"
        } else {
            status
        };
        let last = index + 1 == self.count();
        self.edit(deadline,|db,t|{
            if t["check"]["id"]!=id || t["check"]["status"]!="running" || t["validationRun"]["index"].as_u64()!=Some(index as u64){return Err(Stale);}
            if t["goal"]["driver"]["nativeCheckId"]!=id{return Err(Stale);}
            t["goal"]["driver"].as_object_mut().ok_or(Stale)?.remove("nativeCheckId");
            super::super::project_check_record::end(db,t,id,status,code,log,log,cleanup,None)?;
            if last || status!="passed" {t["validationRun"]["status"]=status.into();}
            Ok(())
        })?;
        Ok(status.into())
    }
    pub(crate) fn after_checks(&mut self, deadline: Instant) -> Result<Option<&'static str>> {
        let t = parse(&self.review.source.rows.task)?;
        let d = &t["goal"]["driver"];
        if t["validationRun"]["status"] == "passed" {
            return Ok(Some(
                if project_revision(&self.review.source, deadline)
                    .ok()
                    .as_deref()
                    == t["validationRun"]["revision"].as_str()
                {
                    "Checks passed; review the result"
                } else {
                    "Validation unavailable, cancelled or stale"
                },
            ));
        }
        if t["validationRun"]["status"] != "failed" {
            return Ok(Some("Validation unavailable, cancelled or stale"));
        }
        let key = failure::fingerprint(&t["check"])?;
        let repeated = if d["lastFailure"] == key {
            d["repeatedFailures"].as_u64().ok_or(Stale)? + 1
        } else {
            1
        };
        self.edit(deadline, |_, t| {
            t["goal"]["driver"]["lastFailure"] = key.into();
            t["goal"]["driver"]["repeatedFailures"] = repeated.into();
            Ok(())
        })?;
        Ok(if repeated >= 2 {
            Some("Repeated identical validation failure")
        } else if d["rounds"].as_u64() == Some(u64::from(self.review.rounds)) {
            Some("Round budget reached")
        } else {
            None
        })
    }
}
pub(crate) struct GoalPost(Arc<Mutex<Option<sequence::SequenceBasis>>>);
#[path = "closed_goal_check_fingerprint.rs"]
mod failure;
