use super::*;

pub struct SavedScheduleOutcome {
    pub status: String,
    pub due: Option<String>,
    pub ended: Option<String>,
    pub reason: Option<String>,
    pub has_chat: bool,
    pub chat_id: Option<String>,
    pub occurrence: Option<String>,
    pub pending_receipt: Option<bool>,
}

pub struct SavedScheduleHistory {
    // Keep an outstanding occurrence separate from the indexed settled
    // history. A read cannot settle an occurrence or authorize another run.
    pub outstanding: Option<SavedScheduleOutcome>,
    pub outcomes: Vec<SavedScheduleOutcome>,
    pub truncated: bool,
}

fn run_chat(db: &Connection, project: &str, schedule: &str, run: &Value) -> Result<Option<String>> {
    let (Some(task), Some(occurrence)) = (run["taskId"].as_str(), run["id"].as_str()) else {
        return Ok(None);
    };
    if !valid_id(task) || !valid_id(occurrence) {
        return Ok(None);
    }
    let linked:bool=db.query_row("SELECT EXISTS (SELECT 1 FROM app a JOIN tasks t ON t.id=?1
        WHERE a.id=1 AND length(CAST(t.json AS BLOB))<=?5
        AND t.id=json_extract(t.json,'$.id') AND json_extract(t.json,'$.projectId')=?2
        AND json_extract(t.json,'$.scheduleOrigin.id')=?3 AND json_extract(t.json,'$.scheduleOrigin.runId')=?4
        AND (coalesce(json_extract(t.json,'$.archived'),0)=0 OR json_extract(a.json,'$.task.id')=t.id)
        AND 1=(SELECT count(*) FROM json_each(a.json,'$.tasks') s WHERE json_extract(s.value,'$.id')=t.id
                 AND json_extract(s.value,'$.projectId')=?2
                 AND coalesce(json_extract(s.value,'$.archived'),0)=coalesce(json_extract(t.json,'$.archived'),0)))",
        params![task,project,schedule,occurrence,MEMBERS_LIMIT],|r|r.get(0))?;
    Ok(linked.then(|| task.to_owned()))
}

impl OrdinarySavedSchedules {
    fn inspect_outcomes<T>(
        &self,
        index: usize,
        deadline: Instant,
        inspect: impl FnOnce(&Connection, &SavedScheduleRow, &Value) -> Result<T>,
    ) -> Result<T> {
        let row = self.rows.get(index).ok_or(Stale)?;
        let folder = folder_identity(&self.roots, &self.workspace, &self.root)?;
        let (file, stamp, epoch, result) = read_closed_db(&self.roots, deadline, |db| {
            if selection(db, &self.project, self.task.as_deref())?
                != (self.root.clone(), self.app_digest)
            {
                return Err(Stale);
            }
            let raw:String=db.query_row("SELECT json FROM code_schedules WHERE id=?1 AND length(CAST(json AS BLOB))<=262144",
                [&row.id],|r|r.get(0)).optional()?.ok_or(Stale)?;
            if Sha256::digest(raw.as_bytes()).as_slice() != row.digest {
                return Err(Stale);
            }
            let value: Value = serde_json::from_str(&raw).map_err(|_| Unsupported)?;
            if value["root"] != self.root || !folder.matches(&value["rootIdentity"]) {
                return Err(Stale);
            }
            inspect(db, row, &value)
        })?;
        if (file, epoch) != (self.file, self.epoch) || stamp != self.stamp {
            return Err(Stale);
        }
        self.roots.check_project_workspace(&self.workspace)?;
        Ok(result)
    }
    pub fn history(&self, index: usize, deadline: Instant) -> Result<SavedScheduleHistory> {
        self.inspect_outcomes(index, deadline, |db, row, value| {
            let runs = value["history"]
                .as_array()
                .filter(|a| a.len() <= 30)
                .ok_or(Unsupported)?;
            let mut outcomes = Vec::with_capacity(runs.len());
            for run in runs {
                let status = run["status"]
                    .as_str()
                    .filter(|s| {
                        matches!(
                            *s,
                            "completed"
                                | "failed"
                                | "stopped"
                                | "uncertain"
                                | "timed-out"
                                | "skipped"
                        )
                    })
                    .ok_or(Unsupported)?;
                let reason = match run.get("reason") {
                    None | Some(Value::Null) => None,
                    Some(Value::String(s)) if s.encode_utf16().count() <= 500 => Some(
                        s.chars()
                            .map(|c| if c.is_control() { ' ' } else { c })
                            .collect(),
                    ),
                    _ => return Err(Unsupported),
                };
                let chat_id = run_chat(db, &self.project, &row.id, run)?;
                let pending_receipt = if status == "uncertain" && chat_id.is_some() {
                    super::super::exec_turn::scheduled_receipt_pending(db, &self.project, &row.id, run)
                        .ok().flatten()
                } else { None };
                outcomes.push(SavedScheduleOutcome {
                    pending_receipt,
                    occurrence: run["id"].as_str().filter(|id| valid_id(id)).map(str::to_owned),
                    has_chat: chat_id.is_some(), chat_id,
                    status: status.into(),
                    due: instant(db, &run["dueAt"])?,
                    ended: instant(db, &run["endedAt"])?,
                    reason,
                });
            }
            let outstanding = if row.interrupted {
                let run = &value["active"];
                let status = run["status"].as_str()
                    .filter(|s| matches!(*s, "starting" | "running" | "waiting"))
                    .ok_or(Stale)?;
                let reason = run["reason"].as_str()
                    .filter(|s| !s.trim().is_empty() && s.encode_utf16().count() <= 500)
                    .map(|s| s.chars().map(|c| if c.is_control() { ' ' } else { c }).collect());
                let chat_id = run_chat(db, &self.project, &row.id, run)?;
                Some(SavedScheduleOutcome {
                    pending_receipt: None,
                    occurrence: run["id"].as_str().filter(|id| valid_id(id)).map(str::to_owned),
                    has_chat: chat_id.is_some(), chat_id,
                    status: status.into(),
                    due: instant(db, &run["dueAt"])?,
                    ended: None,
                    reason,
                })
            } else { None };
            Ok(SavedScheduleHistory {
                outstanding,
                outcomes,
                truncated: value["historyTruncated"] == true,
            })
        })
    }
    pub fn chat(
        &self,
        index: usize,
        outcome: usize,
        before: Option<&str>,
        deadline: Instant,
    ) -> Result<Value> {
        self.occurrence_chat(index, Some(outcome), before, deadline)
    }
    pub fn outstanding_chat(
        &self,
        index: usize,
        before: Option<&str>,
        deadline: Instant,
    ) -> Result<Value> {
        self.occurrence_chat(index, None, before, deadline)
    }
    fn occurrence_chat(
        &self,
        index: usize,
        outcome: Option<usize>,
        before: Option<&str>,
        deadline: Instant,
    ) -> Result<Value> {
        // Both reads are guarded by the same non-writable database handle.
        // The caller can choose a reviewed occurrence and a message cursor,
        // never a task ID or path. The ordinary history reader owns pagination.
        let held = database_file(&self.roots, 1)?;
        check_regular(&held, self.file)?;
        let task = self.inspect_outcomes(index, deadline, |db, row, value| {
            let run = match outcome {
                Some(position) => value["history"].as_array().and_then(|a| a.get(position)).ok_or(Stale)?,
                None if row.interrupted => &value["active"],
                None => return Err(Stale),
            };
            run_chat(db, &self.project, &row.id, run)?.ok_or(Stale)
        })?;
        let page = self
            .roots
            .read_bootstrap_history(&task, before, deadline)?
            .ok_or(Unsupported)?;
        check_regular(&held, self.file)?;
        self.roots.check_project_workspace(&self.workspace)?;
        Ok(page)
    }
}
