use super::*;

#[derive(Debug, Clone)]
pub enum SavedWorkflowChange {
    Save(Value),
    Delete(String),
    Queue {
        workflow: String,
        request: String,
        objective: String,
    },
}

#[derive(Debug, Clone)]
pub struct SavedWorkflows {
    project: String,
    task: Option<String>,
    updated: Option<String>,
    fingerprint: [u8; 32],
    owner: TaskReviewStamp,
    pub library: Vec<Value>,
    pub queue: Option<Vec<String>>,
    pub receipt_review_unavailable: bool,
    receipts: Vec<(String, String)>,
    steps: Vec<(String, String)>,
    repeat: Option<(String, String)>,
    held_prompts: Vec<String>,
    phase_rows: Vec<(String, usize, usize)>,
}

// Read the controller's atomic queue/receipt record. A workflow receipt
// confirms local acceptance only. Missing phases do not prove delivery.
fn workflow_inbox(task: &Value) -> Result<(Vec<(String, String)>, Vec<(String, String)>)> {
    let mut receipts = Vec::new();
    if let Some(value) = task.get("workflowReceipts") {
        for row in value
            .as_array()
            .filter(|rows| rows.len() <= 100)
            .ok_or(Unsupported)?
        {
            let id = row["id"]
                .as_str()
                .filter(|id| valid_id(id))
                .ok_or(Unsupported)?;
            let digest = row["digest"]
                .as_str()
                .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
                .ok_or(Unsupported)?;
            if receipts.iter().any(|(key, _): &(String, String)| key == id) {
                return Err(Unsupported);
            }
            receipts.push((id.to_owned(), digest.to_ascii_lowercase()));
        }
    }
    let mut steps = Vec::new();
    if let Some(items) = task.get("promptQueue").and_then(Value::as_array) {
        for (position, row) in items.iter().take(5).enumerate() {
            let step = &row["workflow"];
            if step.is_null() {
                continue;
            }
            let id = step["id"]
                .as_str()
                .filter(|id| valid_id(id))
                .ok_or(Unsupported)?;
            let index = step["index"]
                .as_u64()
                .filter(|i| *i < 5)
                .ok_or(Unsupported)?;
            let total = step["total"]
                .as_u64()
                .filter(|n| *n > index && *n <= 5)
                .ok_or(Unsupported)?;
            let title = step["title"].as_str().ok_or(Unsupported)?;
            let phase = step["phase"].as_str().ok_or(Unsupported)?;
            let status = match row["delivery"].as_str() {
                Some("sending") => "Sending",
                Some("unknown") => "Outcome unknown",
                _ if task["queuePaused"] == true && task["queueHold"] == true => "Paused",
                _ => "Queued",
            };
            let revision = row["revision"].as_u64().unwrap_or(0);
            steps.push((id.to_owned(), format!("{status} · Queue {} · {title} · Step {} of {total} · {phase} · revision {revision}",
                position + 1, index + 1)));
        }
    }
    Ok((receipts, steps))
}

impl SavedWorkflows {
    pub fn held_prompts(&self) -> &[String] {
        &self.held_prompts
    }
    pub fn confirms_held_run(&self, workflow: &str, objective: &str, request: &str) -> bool {
        if self.prior_workflow(workflow, objective) != Some((request, true)) {
            return false;
        }
        let Some(template) = self.library.iter().find(|row| row["id"] == workflow) else {
            return false;
        };
        let Ok(expected) = Self::preview_phases(template, objective) else {
            return false;
        };
        let Some(queue) = &self.queue else {
            return false;
        };
        let mut found = self.phase_rows.iter().filter(|(id, _, _)| id == request);
        expected.iter().enumerate().all(|(index, text)| {
            found.next().is_some_and(|(_, position, step)| {
                *step == index && queue.get(*position) == Some(text)
            })
        }) && found.next().is_none()
    }
    pub fn pending_steps(&self) -> &[(String, String)] {
        &self.steps
    }
    pub fn has_receipt(&self, request: &str) -> bool {
        self.receipts.iter().any(|(id, _)| id == request)
    }
    fn prior_digest(&self, digest: &str) -> Option<(&str, bool)> {
        let mut previous = None;
        for (id, _) in self.receipts.iter().rev().filter(|(_, d)| d == digest) {
            if self.steps.iter().any(|(owner, _)| owner == id) {
                return Some((id, true));
            }
            previous.get_or_insert((id.as_str(), false));
        }
        previous
    }
    pub fn prior_workflow(&self, workflow: &str, objective: &str) -> Option<(&str, bool)> {
        let row = self.library.iter().find(|w| w["id"] == workflow)?;
        self.prior_digest(&receipt_digest(row, objective).ok()?)
    }
    pub fn choose_new_run(
        &mut self,
        workflow: &str,
        objective: &str,
        prior: &str,
        request: &str,
    ) -> Result<()> {
        if self.prior_workflow(workflow, objective) != Some((prior, false))
            || self.has_receipt(request)
            || !valid_id(request)
        {
            return Err(Stale);
        }
        self.repeat = Some((prior.to_owned(), request.to_owned()));
        Ok(())
    }
}

fn library(value: &Value) -> Result<Vec<Value>> {
    super::super::super::super::ordinary_history_find::supported_workflows(&value.to_string())
        .ok_or(Unsupported)
}

fn disconnected(runtime: &Value) -> bool {
    runtime["cleanup"] == "confirmed"
        || *runtime
            == json!({
                "status":"unavailable",
                "reason":"Muse is not connected. Select an installed Muse CLI in Setup. Tutorial and manual review work without Muse.",
                "binary":null, "sdkVersion":"unavailable", "liveVerified":false
            })
}

fn inspect(
    db: &Connection,
    p: &str,
    t: Option<&str>,
) -> Result<(
    String,
    String,
    Vec<Value>,
    Option<Vec<String>>,
    Option<String>,
)> {
    let state = target(
        db,
        Some(p),
        t,
        p,
        &Operation::Create("", ChatMode::Manual, None),
    )?;
    let app = json_value(&state.app)?;
    if app["activeProject"] != state.project
        && !OrdinarySourceRoots::selected_project_matches(&app["activeProject"], &state.project)
    {
        return Err(Stale);
    }
    let rows = library(&app["workflows"])?;
    let task = &app["task"];
    let queue = if t.is_some()
        && task["mode"] == "muse"
        && task["archived"] != true
        && task["queueEnabled"] != false
        && task["queuePaused"] == true
        && disconnected(&app["runtime"])
    {
        Some(queue::items(task)?.into_iter().map(|r| r.text).collect())
    } else {
        None
    };
    let root = state.project["root"]
        .as_str()
        .ok_or(Unsupported)?
        .to_owned();
    let updated = task["updatedAt"].as_str().map(str::to_owned);
    Ok((state.app, root, rows, queue, updated))
}

impl OrdinarySavedNavigation {
    pub fn workflows(
        profile: Arc<OrdinaryProfile>,
        project: &str,
        task: Option<&str>,
        deadline: Instant,
    ) -> Result<SavedWorkflows> {
        if !valid_id(project) || task.is_some_and(|s| !valid_id(s)) {
            return Err(Unsupported);
        }
        let roots = OrdinarySourceRoots::prepare(profile)?;
        let (file, stamp, epoch, (raw, root, library, queue, updated)) =
            read_closed_db(&roots, deadline, |db| inspect(db, project, task))?;
        let workspace = roots.hold_project_workspace(&root)?;
        roots.check_project_workspace(&workspace)?;
        let app = json_value(&raw)?;
        let inbox = workflow_inbox(&app["task"]);
        let receipt_review_unavailable = inbox.is_err();
        let (receipts, steps) = inbox.unwrap_or_default();
        let queue = queue.filter(|_| !receipt_review_unavailable);
        let mut held_prompts = Vec::new();
        let mut phase_rows = Vec::new();
        let selected = &app["task"];
        if queue.is_some() && selected["queueHold"] == true {
            for (position, row) in queue::items(selected)?.iter().enumerate() {
                let workflow = &selected["promptQueue"][position]["workflow"];
                if let Some(request) = workflow["id"].as_str() {
                    if row.delivery == "ready" && row.revision == 0 {
                        phase_rows.push((
                            request.to_owned(),
                            position,
                            usize::try_from(workflow["index"].as_u64().filter(|index| *index < 5).ok_or(Unsupported)?).map_err(|_| Unsupported)?,
                        ));
                    }
                } else {
                    let status = match row.delivery.as_str() {
                        "ready" => "Paused",
                        "sending" => "Sending",
                        _ => "Outcome unknown",
                    };
                    held_prompts.push(format!(
                        "{status} · Queue {} · {} · Prompt {} · revision {}",
                        position + 1,
                        row.mode,
                        row.id,
                        row.revision
                    ));
                }
            }
        }
        Ok(SavedWorkflows {
            receipt_review_unavailable,
            receipts,
            steps,
            repeat: None,
            held_prompts,
            phase_rows,
            project: project.into(),
            task: task.map(str::to_owned),
            updated,
            fingerprint: Sha256::digest(raw.as_bytes()).into(),
            owner: TaskReviewStamp::from(file, epoch, &stamp),
            library,
            queue,
        })
    }

    pub fn change_workflow(
        profile: Arc<OrdinaryProfile>,
        review: SavedWorkflows,
        action: SavedWorkflowChange,
        deadline: Instant,
    ) -> Result<()> {
        let project = review.project.clone();
        let task = review.task.clone();
        if let SavedWorkflowChange::Queue {
            workflow,
            request,
            objective,
        } = action
        {
            let task = task.ok_or(Unsupported)?;
            let updated = review.updated.clone().ok_or(Stale)?;
            return Self::edit_chat(
                profile,
                Some(&project),
                Some(&task),
                &project,
                &task,
                &updated,
                SavedChatChange::Workflow(review, workflow, request, objective),
                deadline,
            );
        }
        let roots = OrdinarySourceRoots::prepare(profile)?;
        let read = |db: &Connection| inspect(db, &project, task.as_deref());
        let (file, stamp, epoch, (raw, root, mut rows, _, _)) =
            read_closed_db(&roots, deadline, read)?;
        if TaskReviewStamp::from(file, epoch, &stamp) != review.owner
            || <[u8; 32]>::from(Sha256::digest(raw.as_bytes())) != review.fingerprint
        {
            return Err(Stale);
        }
        let workspace = roots.hold_project_workspace(&root)?;
        match action {
            SavedWorkflowChange::Save(row) => {
                if let Some(i) = rows.iter().position(|w| w["id"] == row["id"]) {
                    rows[i] = row;
                } else {
                    rows.push(row);
                }
            }
            SavedWorkflowChange::Delete(id) => {
                let at = rows.iter().position(|r| r["id"] == id).ok_or(Stale)?;
                rows.remove(at);
            }
            SavedWorkflowChange::Queue { .. } => unreachable!(),
        }
        let rows = Value::Array(rows);
        library(&rows)?;
        let (post, ep) = commit_closed(
            &roots,
            file,
            &stamp,
            epoch,
            deadline,
            |db| {
                if read(db)?.0 != raw {
                    return Err(Stale);
                }
                let value: String = db.query_row(
                    "SELECT json_set(?1,'$.workflows',json(?2),'$.error',NULL)",
                    params![raw, rows.to_string()],
                    |r| r.get(0),
                )?;
                if value.len() > MEMBERS_LIMIT as usize
                    || db.execute(
                        "UPDATE app SET json=? WHERE id=1 AND json=?",
                        params![value, raw],
                    )? != 1
                {
                    return Err(Stale);
                }
                if read(db)?.0 != value {
                    return Err(Unsupported);
                }
                Ok(value)
            },
            || Ok(roots.check_project_workspace(&workspace)?),
        )?;
        let (id, _, actual, (after, _, _, _, _)) =
            read_closed_db(&roots, deadline, read).map_err(|_| Unknown)?;
        if file != id
            || ep != actual
            || post != after
            || roots.check_project_workspace(&workspace).is_err()
        {
            return Err(Unknown);
        }
        Ok(())
    }
}

fn strings(v: &Value) -> Result<Vec<&str>> {
    v.as_array()
        .ok_or(Unsupported)?
        .iter()
        .map(|x| x.as_str().ok_or(Unsupported))
        .collect()
}

// The controller hashes JSON.stringify({workflow,objective}). Serialize each property in
// validateWorkflow's insertion order independent of serde_json map feature unification.
fn receipt_digest(w: &Value, objective: &str) -> Result<String> {
    let ordered = |v: &Value, keys: &[&str]| -> String {
        keys.iter()
            .filter_map(|k| v.get(*k).map(|val| format!("\"{k}\":{val}")))
            .collect::<Vec<_>>()
            .join(",")
    };
    let phases = w["phases"]
        .as_array()
        .ok_or(Unsupported)?
        .iter()
        .map(|p| {
            format!(
                "{{{}}}",
                ordered(p, &["title", "instructions", "budget", "requiredChecks"])
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    let base = ordered(w, &["id", "title", "scope", "checks"]);
    let raw = format!(
        "{{\"workflow\":{{{base},\"phases\":[{phases}]}},\"objective\":{}}}",
        json!(objective)
    );
    Ok(format!("{:x}", Sha256::digest(raw.as_bytes())))
}

fn phase_text(w: &Value, p: &Value, index: usize, total: usize, objective: &str) -> Result<String> {
    let scope = strings(&w["scope"])?.join(", ");
    let scope = if scope.is_empty() {
        "None; review only"
    } else {
        &scope
    };
    let checks = strings(&w["checks"])?
        .iter()
        .map(|s| format!("- {s}"))
        .collect::<Vec<_>>()
        .join("\n");
    let title = w["title"].as_str().ok_or(Unsupported)?;
    let phase = p["title"].as_str().ok_or(Unsupported)?;
    let instructions = p["instructions"].as_str().ok_or(Unsupported)?;
    Ok(format!(
        "Workflow: {title}\nPhase {}/{total}: {phase}\nObjective: {objective}\n\n{instructions}\n\nRequested writable scope: {scope}. This is a task instruction, not a separate filesystem sandbox. Existing permissions still apply.\n\nCompletion checks:\n{checks}\n\nReport evidence and unmet checks. A completed model turn alone does not prove these checks passed.",
        index + 1
    ))
}

impl SavedWorkflows {
    /// Use the same canonical schema and prompt expansion in the editor and at commit.
    /// This preview is entirely local and carries no authority to enqueue the result.
    pub fn supports_template(row: &Value) -> bool {
        library(&json!([row])).is_ok()
    }

    pub fn preview_phases(row: &Value, objective: &str) -> Result<Vec<String>> {
        if !Self::supports_template(row)
            || objective.contains('\0')
            || objective.is_empty()
            || objective.encode_utf16().count() > 3000
            || musebench_core::msp_handshake::source_trim(objective) != objective
        {
            return Err(Unsupported);
        }
        let phases = row["phases"].as_array().ok_or(Unsupported)?;
        phases
            .iter()
            .enumerate()
            .map(|(index, phase)| {
                let text = phase_text(row, phase, index, phases.len(), objective)?;
                if text.encode_utf16().count() > 16000 || text.contains('\0') {
                    return Err(Unsupported);
                }
                Ok(text)
            })
            .collect()
    }
}

pub(super) fn queue_phases(
    db: &Connection,
    review: &SavedWorkflows,
    workflow: &str,
    request: &str,
    objective: &str,
    owner: TaskReviewStamp,
    before: &Review,
    t: &mut Value,
    now: &str,
) -> Result<()> {
    let app = json_value(&before.app)?;
    if owner != review.owner
        || review.fingerprint != <[u8; 32]>::from(Sha256::digest(before.app.as_bytes()))
        || app["activeProject"]["id"] != review.project
        || t["projectId"] != review.project
        || app["task"]["id"].as_str() != review.task.as_deref()
        || t["id"].as_str() != review.task.as_deref()
    {
        return Err(Stale);
    }
    if review.queue.is_none()
        || t["mode"] != "muse"
        || t["archived"] == true
        || t["queueEnabled"] == false
        || t["queuePaused"] != true
        || !disconnected(&app["runtime"])
        || !valid_id(request)
    {
        return Err(Unsupported);
    }
    let rows = library(&app["workflows"])?;
    let w = rows.iter().find(|w| w["id"] == workflow).ok_or(Stale)?;
    let phases = w["phases"].as_array().ok_or(Unsupported)?;
    let prompts = SavedWorkflows::preview_phases(w, objective)?;
    let digest = receipt_digest(w, objective)?;
    // The saved task and app were checked together by edit_chat. Recheck
    // the sender key even when the new review generated a new request ID.
    let (recorded, steps) = workflow_inbox(t)?;
    if recorded != review.receipts || steps != review.steps {
        return Err(Stale);
    }
    if let Some((previous, pending)) = review.prior_digest(&digest) {
        if pending
            || !review
                .repeat
                .as_ref()
                .is_some_and(|(prior, next)| prior == previous && next == request)
        {
            return Err(Stale);
        }
    }
    if review.steps.iter().any(|(id, _)| !review.has_receipt(id)) {
        return Err(Stale);
    }
    let mut receipts = t
        .get("workflowReceipts")
        .map(|v| v.as_array().cloned().ok_or(Unsupported))
        .transpose()?
        .unwrap_or_default();
    if receipts.len() > 100
        || receipts
            .iter()
            .any(|r| r["id"].as_str().is_none() || r["digest"].as_str().is_none())
    {
        return Err(Unsupported);
    }
    if receipts.iter().any(|r| r["id"] == request) {
        return Err(Stale);
    }
    if queue::items(t)?.len() + phases.len() > 5 {
        return Err(Unsupported);
    }
    let mut options = if queue::options(&t["runOptions"]) {
        t["runOptions"].clone()
    } else {
        json!({"reasoning":"high","approval":"ask","budget":"extended"})
    };
    if t.get("promptQueue").is_none() {
        t["promptQueue"] = json!([]);
    }
    let items = t["promptQueue"].as_array_mut().ok_or(Unsupported)?;
    for (index, (p, text)) in phases.iter().zip(prompts).enumerate() {
        options["budget"] = p["budget"].clone();
        let mut row = json!({"id":journal::uuid(db)?,"text":text,"files":[],"images":[],"mode":"chat","runOptions":options,"at":now,
            "workflow":{"id":request,"title":w["title"],"phase":p["title"],"index":index,"total":phases.len()}});
        if let Some(checks) = p.get("requiredChecks") {
            row["requiredChecks"] = checks.clone();
        }
        items.push(row);
    }
    if receipts.len() == 100 {
        // Keep evidence for older phases that are still awaiting a decision.
        let expired = receipts
            .iter()
            .position(|entry| {
                !review
                    .steps
                    .iter()
                    .any(|(id, _)| entry["id"].as_str() == Some(id.as_str()))
            })
            .ok_or(Unsupported)?;
        receipts.remove(expired);
    }
    receipts.push(json!({"id":request,"digest":digest}));
    t["workflowReceipts"] = Value::Array(receipts);
    t["queuePaused"] = json!(true);
    t["queueHold"] = json!(true);
    Ok(())
}
