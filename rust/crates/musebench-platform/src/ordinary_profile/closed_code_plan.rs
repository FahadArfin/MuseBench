/// A plan review is tied to the selected original chat, database generation
/// and checkout. It grants no runtime, file editing or queue authority.
pub struct SavedTaskPlan {
    roots: OrdinarySourceRoots,
    project: String,
    task: String,
    file: Identity,
    stamp: DatabaseStamp,
    epoch: u64,
    folder: Identity,
    current_revision: String,
    review: Review,
}

pub enum SavedPlanChange {
    Update { plan: String, criteria: Vec<String> },
    Approve,
}

#[derive(PartialEq, Eq)]
struct Review {
    app_hash: [u8; 32],
    task_hash: [u8; 32],
    root: String,
    title: String,
    mode: String,
    revision: String,
    approved: bool,
    plan: String,
    criteria: Vec<String>,
}

fn bounded(plan: &str, criteria: &[String]) -> bool {
    !plan.contains('\0')
        && plan.encode_utf16().count() <= 16_000
        && criteria.len() <= 20
        && criteria
            .iter()
            .all(|item| !item.contains('\0') && item.encode_utf16().count() <= 1_000)
}

fn idle(roots: &OrdinarySourceRoots) -> Result<()> {
    no_pending_session_open(roots)?;
    if roots
        .profile
        .schedule_runtime_in_use
        .load(Ordering::Acquire)
    {
        return Err(Unsupported);
    }
    Ok(())
}

fn review(db: &Connection, project: &str, task: &str) -> Result<Review> {
    let (app, state) = navigation_owner(db, Some(project), Some(task), true, &[])?;
    let record = &state["task"];
    let mut summaries = state["tasks"]
        .as_array()
        .ok_or(Unsupported)?
        .iter()
        .filter(|s| s["id"] == task);
    let summary = summaries.next().ok_or(Stale)?;
    if summaries.next().is_some()
        || record["projectId"] != project
        || summary["projectId"] != project
        || summary["updatedAt"] != record["updatedAt"]
        || summary["title"] != record["title"]
        || summary["mode"] != record["mode"]
        || (summary["runtimeComplete"] == true) != (record["runtimeComplete"] == true)
        || summary["acceptedRevision"] != record["acceptedRevision"]
        || summary["archived"] == true
        || record["archived"] == true
    {
        return Err(Stale);
    }
    if !matches!(record["mode"].as_str(), Some("manual" | "demo" | "muse"))
        || !record["runtimeComplete"].is_boolean()
        || record["goal"]["driver"]["armed"] == true
        || !record["promptQueue"].is_null()
            && record["promptQueue"].as_array().is_none_or(|q| {
                !q.is_empty()
                    && (record["queuePaused"] != true
                        || record["queueHold"] != true
                        || q.iter().any(|row| {
                            matches!(row["delivery"].as_str(), Some("sending" | "unknown"))
                        }))
            })
    {
        return Err(Unsupported);
    }
    let raw: String = db.query_row(
        "SELECT json FROM tasks WHERE id=?1 AND octet_length(json)<=?2",
        params![task, MEMBERS_LIMIT],
        |r| r.get(0),
    )?;
    let consistent: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM history_coverage WHERE task_id=?1
                    AND coverage IN ('app-received','retained-legacy'))
            AND NOT EXISTS(SELECT 1 FROM json_each(?2,'$.messages') m LEFT JOIN chat_history h
                ON h.task_id=?1 AND h.message_id=m.value->>'$.id'
                WHERE h.message_id IS NULL OR h.role IS NOT m.value->>'$.role'
                   OR h.metadata->>'$.id' IS NOT h.message_id OR h.metadata->>'$.role' IS NOT h.role
                   OR (CASE WHEN m.value->>'$.contextTruncated' THEN substr(h.text,1,length(m.value->>'$.text'))
                            ELSE h.text END) IS NOT m.value->>'$.text')",
        params![task,raw], |r| r.get(0),
    )?;
    if !consistent || json_value(&raw)? != *record {
        return Err(Stale);
    }
    let plan = record["plan"].as_str().ok_or(Unsupported)?;
    let criteria: Vec<String> =
        serde_json::from_value(record["criteria"].clone()).map_err(|_| Unsupported)?;
    let revision = record["revision"].as_str().ok_or(Unsupported)?;
    if !bounded(plan, &criteria)
        || revision.len() != 64
        || !revision.bytes().all(|c| c.is_ascii_hexdigit())
    {
        return Err(Unsupported);
    }
    Ok(Review {
        app_hash: Sha256::digest(app.as_bytes()).into(),
        task_hash: Sha256::digest(raw.as_bytes()).into(),
        root: state["activeProject"]["root"]
            .as_str()
            .ok_or(Unsupported)?
            .into(),
        title: record["title"].as_str().ok_or(Unsupported)?.into(),
        mode: record["mode"].as_str().ok_or(Unsupported)?.into(),
        revision: revision.into(),
        plan: plan.into(),
        criteria,
        approved: record["planApproved"].as_bool().ok_or(Unsupported)?,
    })
}

fn root_id(roots: &OrdinarySourceRoots, path: &str) -> Result<Identity> {
    let workspace = roots.hold_project_workspace(path)?;
    Ok(file_identity(&project_document_root(roots, &workspace)?)?)
}

impl SavedTaskPlan {
    pub fn read(
        profile: Arc<OrdinaryProfile>,
        project: &str,
        task: &str,
        deadline: Instant,
    ) -> Result<Self> {
        if !valid_id(project) || !valid_id(task) {
            return Err(Unsupported);
        }
        let roots = OrdinarySourceRoots::prepare(profile)?;
        idle(&roots)?;
        let (file, stamp, epoch, review) =
            read_closed_db(&roots, deadline, |db| review(db, project, task))?;
        let folder = root_id(&roots, &review.root)?;
        // Read without publishing new source objects. Release deny-write file
        // handles while the user edits, then recapture at submission.
        let source = exec_turn::ReviewedCheckout::observe(&roots, &review.root, deadline)?;
        source.verify(&roots, deadline)?;
        if folder != root_id(&roots, &review.root)?
            || roots.controller_epoch().load(Ordering::Acquire) != epoch
        {
            return Err(Stale);
        }
        Ok(Self {
            roots,
            project: project.into(),
            task: task.into(),
            file,
            stamp,
            epoch,
            folder,
            current_revision: source.revision().into(),
            review,
        })
    }

    pub fn title(&self) -> &str {
        &self.review.title
    }
    pub fn mode(&self) -> &str {
        &self.review.mode
    }
    pub fn revision(&self) -> &str {
        &self.review.revision
    }
    pub fn source_current(&self) -> bool {
        self.current_revision == self.review.revision
    }
    pub fn plan(&self) -> &str {
        &self.review.plan
    }
    pub fn criteria(&self) -> &[String] {
        &self.review.criteria
    }
    pub fn approved(&self) -> bool {
        self.review.approved
    }
    pub fn can_approve(&self) -> bool {
        let present = |s: &str| {
            !s.trim_matches(|c: char| c == '\u{feff}' || c != '\u{85}' && c.is_whitespace())
                .is_empty()
        };
        !self.approved()
            && self.source_current()
            && present(self.plan())
            && !self.criteria().is_empty()
            && self.criteria().iter().all(|s| present(s))
    }

    pub fn apply(&self, change: SavedPlanChange, deadline: Instant) -> Result<Self> {
        match &change {
            SavedPlanChange::Update { plan, criteria }
                if !bounded(plan, criteria)
                    || plan == self.plan() && criteria.as_slice() == self.criteria() =>
            {
                return Err(Unsupported)
            }
            SavedPlanChange::Approve if !self.can_approve() => return Err(Unsupported),
            _ => {}
        }
        idle(&self.roots)?;
        let source =
            exec_turn::ReviewedCheckout::observe(&self.roots, &self.review.root, deadline)?;
        let verify = || {
            idle(&self.roots)?;
            if source.revision() != self.current_revision
                || self.folder != root_id(&self.roots, &self.review.root)?
            {
                return Err(Stale);
            }
            source.verify(&self.roots, deadline)
        };
        verify()?;
        let read = |db: &Connection| review(db, &self.project, &self.task);
        let (expected, epoch) = commit_closed(
            &self.roots,
            self.file,
            &self.stamp,
            self.epoch,
            deadline,
            |db| {
                if read(db)? != self.review {
                    return Err(Stale);
                }
                self.write(db, &change)?;
                let saved = read(db)?;
                match &change {
                    SavedPlanChange::Approve
                        if !saved.approved
                            || saved.plan != self.review.plan
                            || saved.criteria != self.review.criteria =>
                    {
                        return Err(Stale)
                    }
                    SavedPlanChange::Update { plan, criteria }
                        if saved.approved || saved.plan != *plan || saved.criteria != *criteria =>
                    {
                        return Err(Stale)
                    }
                    _ => {}
                }
                Ok(saved)
            },
            verify,
        )?;
        let (file, stamp, current, actual) =
            read_closed_db(&self.roots, deadline, read).map_err(|_| Unknown)?;
        if file != self.file || current != epoch || actual != expected || verify().is_err() {
            return Err(Unknown);
        }
        Ok(Self {
            roots: self.roots.clone(),
            project: self.project.clone(),
            task: self.task.clone(),
            file,
            stamp,
            epoch,
            folder: self.folder,
            current_revision: self.current_revision.clone(),
            review: actual,
        })
    }

    fn write(&self, db: &Connection, change: &SavedPlanChange) -> Result<()> {
        let task = &self.task;
        let (previous,app,at):(String,String,String)=db.query_row(
            "SELECT t.json,a.json,strftime('%Y-%m-%dT%H:%M:%fZ','now') FROM tasks t,app a WHERE a.id=1 AND t.id=?",
            [task], |r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?;
        let updated: String = db.query_row(
            "SELECT max(?1,strftime('%Y-%m-%dT%H:%M:%fZ',?2->>'$.updatedAt','+0.001 seconds'))",
            params![at, previous],
            |r| r.get(0),
        )?;
        // Patch only plan-owned fields. Approval also records a system message
        // through the regular history index in this same transaction.
        let mut expected = json_value(&previous)?;
        expected["updatedAt"] = json!(updated);
        let next: String = match change {
            SavedPlanChange::Update { plan, criteria } => {
                expected["plan"] = json!(plan);
                expected["criteria"] = json!(criteria);
                expected["planApproved"] = json!(false);
                expected["runtimeComplete"] = json!(false);
                expected["acceptedRevision"] = Value::Null;
                db.query_row(
                "SELECT json_set(?1,'$.updatedAt',?2,'$.plan',?3,'$.criteria',json(?4),
                    '$.planApproved',json('false'),'$.runtimeComplete',json('false'),'$.acceptedRevision',NULL)",
                params![previous,updated,plan,expected["criteria"].to_string()],|r|r.get(0))?
            }
            SavedPlanChange::Approve => {
                let manual = self.mode() == "manual";
                expected["planApproved"] = json!(true);
                expected["runtimeComplete"] = json!(manual);
                let text = if manual {
                    "Plan approved. Manual work context explicitly confirmed."
                } else {
                    "Plan approved."
                };
                let message = json!({"id":journal::uuid(db)?,"role":"system","text":text,"at":at});
                exec_turn::append_relation_message(db, &mut expected, message.clone())?;
                db.query_row(
                    "SELECT json_set(CASE WHEN json_array_length(?1,'$.messages')=150
                        THEN json_remove(?1,'$.messages[0]') ELSE ?1 END,
                        '$.updatedAt',?2,'$.planApproved',json('true'),'$.runtimeComplete',json(?3),
                        '$.messages[#]',json(?4))",
                    params![
                        previous,
                        updated,
                        if manual { "true" } else { "false" },
                        message.to_string()
                    ],
                    |r| r.get(0),
                )?
            }
        };
        if next.len() > MEMBERS_LIMIT as usize
            || json_value(&next)? != expected
            || db.execute(
                "UPDATE tasks SET json=?1 WHERE id=?2 AND json=?3",
                params![next, task, previous],
            )? != 1
        {
            return Err(Stale);
        }
        let after:String=db.query_row(
            "SELECT json_set(?1,'$.task',json(?2),'$.error',NULL,
                '$.tasks',json((SELECT json_group_array(json(item)) FROM (
                    SELECT CASE WHEN s.value->>'$.id'=?3 THEN json_set(s.value,
                        '$.updatedAt',?4,'$.runtimeComplete',json(?2->'$.runtimeComplete'),
                        '$.acceptedRevision',?2->>'$.acceptedRevision') ELSE s.value END item
                    FROM json_each(?1,'$.tasks') s
                    ORDER BY CASE WHEN s.value->>'$.id'=?3 THEN ?4 ELSE s.value->>'$.updatedAt' END DESC,s.key))))",
            params![app,next,task,updated], |r|r.get(0))?;
        if after.len() > MEMBERS_LIMIT as usize
            || db.execute(
                "UPDATE app SET json=?1 WHERE id=1 AND json=?2",
                params![after, app],
            )? != 1
        {
            return Err(Stale);
        }
        Ok(())
    }
}
