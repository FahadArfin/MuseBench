// A review can only produce a draft. Neither inspection nor adoption starts
// a session, applies changes to a checkout, or drains the parent's queue.
#[derive(serde::Serialize)]
struct Finding<'a> {
    severity: &'a str,
    path: &'a str,
    line: u64,
    message: &'a str,
    evidence: &'a str,
}

#[derive(serde::Serialize)]
struct Report<'a> {
    findings: Vec<Finding<'a>>,
    unresolved: Vec<&'a str>,
}

fn space(c: char) -> bool {
    c == '\u{feff}' || c != '\u{85}' && c.is_whitespace()
}

fn bounded(value: &Value, limit: usize) -> Result<&str> {
    value.as_str().filter(|s| s.encode_utf16().take(limit + 1).count() <= limit).ok_or(Unsupported)
}

// Mirrors parseReview in src/shared/reviewer-contracts.mjs. Serialize only
// the documented fields, in the same order as the original parent draft.
fn report_json(text: &str) -> Result<String> {
    if text.encode_utf16().take(30001).count() > 30000 { return Err(Unsupported); }
    let text = text.strip_prefix("```").map_or(text, |s| s.strip_prefix("json").unwrap_or(s).trim_start_matches(space));
    let text = text.strip_suffix("```").map_or(text, |s| s.trim_end_matches(space));
    let value = json_value(text)?;
    let rows = value["findings"].as_array().filter(|v| v.len() <= 20).ok_or(Unsupported)?;
    let checks = value["unresolved"].as_array().filter(|v| v.len() <= 20).ok_or(Unsupported)?;
    let mut findings = Vec::with_capacity(rows.len());
    for row in rows {
        let severity = row["severity"].as_str().filter(|s| matches!(*s, "high" | "medium" | "low")).ok_or(Unsupported)?;
        let path = bounded(&row["path"], 1024)?;
        let message = bounded(&row["message"], 2000)?;
        let evidence = bounded(&row["evidence"], 2000)?;
        let line = row["line"].as_f64().filter(|n| n.fract() == 0.0 && (1.0..=10_000_000.0).contains(n))
            .ok_or(Unsupported)? as u64;
        if path.is_empty() || path.starts_with('/') || path.contains(['\\', ':', '\0'])
            || path.split('/').any(|part| matches!(part, ".." | "."))
            || message.trim_matches(space).is_empty() || evidence.trim_matches(space).is_empty()
        { return Err(Unsupported); }
        findings.push(Finding { severity, path, line, message, evidence });
    }
    let unresolved = checks.iter().map(|s| bounded(s, 1000)).collect::<Result<Vec<_>>>()?;
    serde_json::to_string_pretty(&Report { findings, unresolved }).map_err(|_| Unsupported)
}

fn empty_draft(value: &Value) -> bool {
    value.as_object().is_some_and(|v| v.iter().all(|(key, item)| match key.as_str() {
        "text" => item == "",
        "files" | "images" | "annotations" => item.as_array().is_some_and(Vec::is_empty),
        "mode" => matches!(item.as_str(), Some("plan" | "chat")),
        "updatedAt" => item.is_string(),
        _ => false,
    }))
}

// The sidebar's app mirror and the independently saved code_drafts row
// can disagree, e.g. after a local draft edit. Neither may be overwritten.
fn check_parent_draft(db: &Connection, app: &Value, key: &str) -> Result<Option<String>> {
    let mirror = app["drafts"].as_object().ok_or(Unsupported)?;
    if mirror.get(key).is_some_and(|v| !empty_draft(v)) { return Err(Unsupported); }
    let raw: Option<String> = db.query_row(
        "SELECT CASE WHEN length(CAST(json AS BLOB))<=?2 THEN json END FROM code_drafts WHERE draft_key=?1",
        params![key, DRAFT_LIMIT], |r| r.get(0),
    ).optional()?;
    if let Some(s) = raw.as_deref() {
        if !empty_draft(&json_value(s)?) { return Err(Unsupported); }
    }
    Ok(raw)
}

#[derive(PartialEq, Eq)]
struct Basis {
    parent: Target,
    checkout: Value,
    receipt: String,
    draft_key: String,
    draft_raw: Option<String>,
    report: String,
    revision: String,
}

fn basis(db: &Connection, project: &str, task: &str) -> Result<Basis> {
    let (raw, app) = navigation_owner(db, Some(project), Some(task), true, &[])?;
    let child = &app["task"];
    let contract = &child["reviewContract"];
    let parent_project = contract["parentProjectId"].as_str().filter(|s| valid_id(s)).ok_or(Unsupported)?;
    let parent_task = contract["parentTaskId"].as_str().filter(|s| valid_id(s)).ok_or(Unsupported)?;
    let revision = contract["sourceRevision"].as_str().filter(|s| s.len() == 64
        && s.bytes().all(|b| b.is_ascii_hexdigit())).ok_or(Unsupported)?;
    let role = contract["role"].as_str().filter(|s| matches!(*s, "correctness" | "tests" | "investigator")).ok_or(Unsupported)?;
    let question = bounded(&contract["question"], 2000)?;
    if !ledger_idle(db)? || parent_task == task || child["projectId"] != project || child["mode"] != "muse"
        || child["archived"] == true || child["runtimeComplete"] != true || child["runtimeBusy"] == true
        || child["goal"]["driver"]["armed"] == true || child["revision"] != revision
        || contract["inputRevision"] != revision || contract["budget"] != "standard"
        || !contract["integratedAt"].is_null() || question.trim_matches(space).is_empty()
        || !matches!(app["runtime"]["cleanup"].as_str(), None | Some("confirmed"))
    { return Err(Unsupported); }
    let parent = target_for_checkout(db, Some(project), Some(task), parent_project,
        &Operation::Select(Some(parent_task), None), true)?;
    let target = parent.task.as_ref().ok_or(Stale)?;
    let children = target["reviewChildren"].as_array().filter(|ids| ids.len() <= 3).ok_or(Unsupported)?;
    let mut ids = BTreeSet::new();
    for id in children {
        let id = id.as_str().filter(|s| valid_id(s)).ok_or(Unsupported)?;
        if !ids.insert(id) { return Err(Stale); }
    }
    if parent.app != raw || !ids.contains(task) || target["runtimeBusy"] == true
        || target["goal"]["driver"]["armed"] == true || !target["reviewContract"].is_null()
        || !matches!(target["mode"].as_str(), Some("manual" | "muse"))
    { return Err(Stale); }
    for t in [child, target] {
        let mut matches = app["tasks"].as_array().ok_or(Unsupported)?.iter().filter(|r| r["id"] == t["id"]);
        let row = matches.next().ok_or(Stale)?;
        if matches.next().is_some() || row["projectId"] != t["projectId"] || row["archived"] == true
            || row["runtimeBusy"] == true || row["updatedAt"] != t["updatedAt"]
        { return Err(Stale); }
    }
    let checkout = review_projects(db, &app, &parent.project, project)?;
    let (prompt, receipt): (String, String) = db.query_row(
        "SELECT id,CASE WHEN length(CAST(json AS BLOB))<=524288 THEN json END
         FROM execution_receipts WHERE task_id=?1 ORDER BY rowid DESC LIMIT 1",
        [task], |r| Ok((r.get(0)?, r.get(1)?)),
    ).optional()?.ok_or(Unsupported)?;
    let received = json_value(&receipt)?;
    if !valid_id(&prompt) || received["id"] != prompt || received["taskId"] != task
        || received["phase"] != "settled" || received["result"] != "completed"
        || received["acceptance"] != "accepted" || received["cleanup"] != "confirmed"
        || received["revision"] != revision
    { return Err(Unsupported); }
    let messages = child["messages"].as_array().ok_or(Unsupported)?;
    let answer = messages.iter().rev().find(|m| m["role"] == "assistant").ok_or(Unsupported)?;
    let text = bounded(&answer["text"], 30000)?;
    let message = answer["id"].as_str().ok_or(Unsupported)?;
    if answer["turnId"] != prompt || answer["contextTruncated"] == true || answer["outcome"] != "completed"
        || !child["runs"].as_array().is_some_and(|runs| runs.iter().any(|r|
            r["promptId"] == prompt && r["status"] == "completed"))
        || !db.query_row("SELECT EXISTS(SELECT 1 FROM chat_history WHERE task_id=?1 AND message_id=?2
            AND role='assistant' AND text=?3 AND json_extract(metadata,'$.id')=?2
            AND json_extract(metadata,'$.turnId')=?4 AND json_extract(metadata,'$.captureTruncated') IS NOT 1)",
            params![task, message, text, prompt], |r| r.get::<_, bool>(0))?
    { return Err(Unsupported); }
    let draft_key = format!("{parent_project}:{parent_task}");
    let draft_raw = check_parent_draft(db, &app, &draft_key)?;
    let report = format!("Independent {role} findings from chat {task}, revision {revision}. Review these claims before applying changes.\n\n{}", report_json(text)?);
    if report.encode_utf16().take(16001).count() > 16000 { return Err(Unsupported); }
    Ok(Basis { parent, checkout, receipt, draft_key, draft_raw, report, revision: revision.into() })
}

pub struct SavedReviewerIntegration {
    profile: Arc<OrdinaryProfile>,
    project: String,
    task: String,
    file: Identity,
    stamp: DatabaseStamp,
    epoch: u64,
    reviewed: Basis,
}

impl SavedReviewerIntegration {
    pub fn review(
        profile: Arc<OrdinaryProfile>, project: &str, task: &str, deadline: Instant,
    ) -> Result<Option<Self>> {
        if !valid_id(project) || !valid_id(task) { return Err(Unsupported); }
        let roots = OrdinarySourceRoots::prepare(profile.clone())?;
        let _slot = exec_turn::offline_slot(&roots)?;
        no_pending_session_open(&roots)?;
        let (file, stamp, epoch, reviewed) = read_closed_db(&roots, deadline, |db| {
            current_schema(db)?;
            let selected: bool = db.query_row(
                "SELECT json_extract(json,'$.task.reviewContract') IS NOT NULL FROM app
                 WHERE id=1 AND length(CAST(json AS BLOB))<=?3 AND json_extract(json,'$.activeProject.id')=?1
                   AND json_extract(json,'$.task.id')=?2",
                params![project, task, MEMBERS_LIMIT], |r| r.get(0),
            ).optional()?.ok_or(Stale)?;
            if !selected { return Ok(None); }
            basis(db, project, task).map(Some)
        })?;
        let Some(reviewed) = reviewed else { return Ok(None) };
        paired_snapshot(&roots, &reviewed.parent.project, &reviewed.checkout, deadline, None, |_, revision, verify| {
            if revision != reviewed.revision { return Err(Stale); }
            verify()
        })?;
        Ok(Some(Self { profile, project: project.into(), task: task.into(), file, stamp, epoch, reviewed }))
    }

    pub fn parent_title(&self) -> &str {
        self.reviewed.parent.task.as_ref().and_then(|t| t["title"].as_str()).unwrap_or("Parent chat")
    }
    pub fn parent_project(&self) -> &str {
        self.reviewed.parent.project["name"].as_str().unwrap_or("Parent project")
    }
    pub fn draft(&self) -> &str { &self.reviewed.report }
    pub fn matches_parent(&self, project: Option<&str>, task: Option<&str>) -> bool {
        let Some(parent) = self.reviewed.parent.task.as_ref() else { return false };
        parent["projectId"].as_str() == project && parent["id"].as_str() == task
    }

    pub fn apply(&self, project: Option<&str>, task: Option<&str>, deadline: Instant) -> Result<()> {
        if project != Some(self.project.as_str()) || task != Some(self.task.as_str()) { return Err(Stale); }
        let roots = OrdinarySourceRoots::prepare(self.profile.clone())?;
        let _slot = exec_turn::offline_slot(&roots)?;
        no_pending_session_open(&roots)?;
        let old = &self.reviewed;
        paired_snapshot(&roots, &old.parent.project, &old.checkout, deadline, None, |files, revision, verify| {
            if revision != old.revision { return Err(Stale); }
            let changes = snapshot_changes(old.parent.baseline.as_ref().ok_or(Stale)?,
                old.parent.baseline_revision.as_deref().ok_or(Stale)?, files, revision, deadline)?;
            let recheck = || -> Result<()> {
                no_pending_session_open(&roots)?;
                verify()
            };
            let (expected, next_epoch) = commit_closed(&roots, self.file, &self.stamp, self.epoch, deadline, |db| {
                if basis(db, &self.project, &self.task)? != *old { return Err(Stale); }
                let mut app = json_value(&old.parent.app)?;
                let mut child = app["task"].clone();
                let mut parent = old.parent.task.clone().ok_or(Stale)?;
                let parent_id = parent["id"].as_str().ok_or(Stale)?.to_owned();
                let at: String = db.query_row(
                    "SELECT max(strftime('%Y-%m-%dT%H:%M:%fZ','now'),
                        strftime('%Y-%m-%dT%H:%M:%fZ',?1,'+0.001 seconds'),
                        strftime('%Y-%m-%dT%H:%M:%fZ',?2,'+0.001 seconds'))",
                    params![child["updatedAt"].as_str(), parent["updatedAt"].as_str()], |r| r.get(0),
                )?;
                let selected: String = db.query_row("SELECT strftime('%Y-%m-%dT%H:%M:%fZ',?1,'+0.001 seconds')",
                    [&at], |r| r.get(0))?;
                let draft = json!({"text":old.report, "mode":"chat", "files":[], "images":[], "annotations":[], "updatedAt":at});
                let inserted = match &old.draft_raw {
                    Some(previous) => db.execute("UPDATE code_drafts SET json=?1 WHERE draft_key=?2 AND json=?3",
                        params![draft.to_string(), old.draft_key, previous])?,
                    None => db.execute("INSERT INTO code_drafts(draft_key,json) VALUES(?1,?2)",
                        params![old.draft_key, draft.to_string()])?,
                };
                if inserted != 1 { return Err(Stale); }
                child["reviewContract"]["integratedAt"] = json!(at);
                child["updatedAt"] = json!(at);
                parent["updatedAt"] = json!(selected);
                parent["queuePaused"] = json!(true);
                parent["queueHold"] = json!(parent["promptQueue"].as_array().is_some_and(|q| !q.is_empty()));
                parent["previewRevision"] = Value::Null;
                if parent["revision"] != revision {
                    parent["revision"] = json!(revision);
                    parent["acceptedRevision"] = Value::Null;
                    if let Some(check) = parent["check"].as_object_mut() {
                        check.insert("status".into(), json!("stale"));
                    }
                }
                parent["changes"] = changes;
                let rows = app["tasks"].as_array_mut().ok_or(Unsupported)?;
                for row in [&child, &parent] {
                    let raw = row.to_string();
                    if raw.len() > MEMBERS_LIMIT as usize || db.execute("UPDATE tasks SET json=?1 WHERE id=?2",
                        params![raw, row["id"].as_str()])? != 1 { return Err(Stale); }
                    let summary = rows.iter_mut().find(|s| s["id"] == row["id"]).ok_or(Stale)?;
                    summary["updatedAt"] = row["updatedAt"].clone();
                    summary["acceptedRevision"] = row["acceptedRevision"].clone();
                }
                rows.sort_by(|a,b| b["updatedAt"].as_str().cmp(&a["updatedAt"].as_str()));
                app["activeProject"] = old.parent.project.clone();
                app["task"] = parent;
                app["drafts"][&old.draft_key] = draft.clone();
                app["error"] = Value::Null;
                let raw = app.to_string();
                if raw.len() > MEMBERS_LIMIT as usize || db.execute("UPDATE app SET json=?1 WHERE id=1 AND json=?2",
                    params![raw, old.parent.app])? != 1 { return Err(Stale); }
                Ok((raw, parent_id, child.to_string(), draft.to_string()))
            }, recheck)?;
            let (file, _, epoch, confirmed) = read_closed_db(&roots, deadline, |db| {
                Ok(db.query_row(
                    "SELECT EXISTS(SELECT 1 FROM app a JOIN tasks c ON c.id=?1 JOIN tasks p ON p.id=?2
                     JOIN code_drafts d ON d.draft_key=?3 WHERE a.id=1 AND a.json=?4 AND c.json=?5 AND d.json=?6
                       AND json_extract(a.json,'$.task')=json(p.json))",
                    params![self.task, expected.1, old.draft_key, expected.0, expected.2, expected.3],
                    |r| r.get::<_, bool>(0),
                )?)
            }).map_err(|_| Unknown)?;
            if file != self.file || epoch != next_epoch || !confirmed || recheck().is_err() { return Err(Unknown); }
            Ok(())
        })
    }
}
