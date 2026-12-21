use super::*;
use crate::process::{InteractiveMspSession, InteractiveResumedUpdate};

// connectNative binds a resumed run by native session, root turn, execution receipt
// and task run. It has no live before-snapshot from the process that began it.
impl OrdinaryMspSession {
    pub fn observe_resumed_turn(
        &mut self,
        peer: &InteractiveMspSession,
        update: &InteractiveResumedUpdate,
        deadline: Instant,
    ) -> Result<bool> {
        self.observe_resumed_turn_with(peer, update, deadline, || Ok(()))
    }

    pub(crate) fn observe_resumed_turn_with(
        &mut self,
        peer: &InteractiveMspSession,
        update: &InteractiveResumedUpdate,
        deadline: Instant,
        before_commit: impl FnOnce() -> Result<()>,
    ) -> Result<bool> {
        if !update.matches(
            peer,
            self.project_id(),
            self.task_id(),
            self.session_id(),
            &self.opening_command,
        ) {
            return Err(Stale);
        }
        if self.recovery || update.sequence() <= self.resumed_sequence {
            return Ok(false);
        }
        if update.follows_completed_turn() {
            let previous = self
                .completed_resumed
                .as_ref()
                .or(self.restored_turn.as_ref())
                .filter(|r| r.turn == update.root_turn_id())
                .cloned();
            let Some(previous) = previous else {
                return Ok(false);
            };
            if let Err(error) = self.reopen_completed_report(&previous.prompt, &previous.turn, deadline) {
                self.recovery = true;
                return Err(error);
            }
        }
        let Some(owner) = self
            .restored_turn
            .as_ref()
            .filter(|r| r.turn == update.root_turn_id())
            .cloned()
        else {
            return Ok(false);
        };
        if self.needs_recovery() {
            return Ok(false);
        }
        let current = self
            .source
            .basis
            .retained
            .iter()
            .find(|r| r.prompt == owner.prompt && r.turn == owner.turn)
            .cloned()
            .ok_or(Stale)?;
        let task_id = self.task_id().to_owned();
        let project = self.project_id().to_owned();
        let session = self.id.clone();
        let status = update.status();
        let terminal = matches!(status, "completed" | "failed" | "cancelled" | "unknown");
        if !terminal && status != "running" {
            return Err(Unsupported);
        }
        let persisted = self.source.edit_with_app(deadline,|db,task,app|{
            if task["id"]!=task_id || task["projectId"]!=project || task["nativeSession"]["id"]!=session
                || app["task"]["id"]!=task_id || app["activeProject"]["id"]!=project {return Err(Stale);}
            let mut receipt:Value=serde_json::from_str(&current.receipt).map_err(|_|Unsupported)?;
            if receipt["id"]!=current.prompt || receipt["taskId"]!=task_id || receipt["runId"]!=current.turn
                || receipt["nativeSessionId"]!=session || receipt["phase"]!="running" || receipt["result"]!="unknown"
                || !matches!(receipt["acceptance"].as_str(),Some("unknown"|"accepted")) {return Err(Stale);}
            let at:String=db.query_row("SELECT strftime('%Y-%m-%dT%H:%M:%fZ','now')",[],|r|r.get(0))?;
            let shown=match status {
                "running"=>if update.waiting_for_input(){"waiting"}else{"working"},
                "unknown"=>"failed",
                s=>s,
            };
            let reason=update.reason();
            primary::records::merge_selected_tools(db,task,&task_id,&current.prompt,&current.turn,update.tool_rows(),update.tools_truncated())?;
            {
                let mut matching=task["runs"].as_array_mut().ok_or(Unsupported)?.iter_mut()
                    .filter(|r|r["id"]==current.prompt || r["runId"]==current.turn);
                let run=matching.next().ok_or(Stale)?;
                if matching.next().is_some() || run["id"]!=current.prompt || run["promptId"]!=current.prompt
                    || run["runId"]!=current.turn || !matches!(run["status"].as_str(),Some("working"|"waiting")) {
                    return Err(Stale);
                }
                run["status"]=json!(shown);
                run["ownedRunIds"]=json!(update.owned_turn_ids());
                if terminal {
                    run["endedAt"]=json!(at);run["reason"]=json!(reason.unwrap_or(""));
                    if let Some(activities)=run.get_mut("activities").and_then(Value::as_array_mut){
                        for item in activities.iter_mut().filter(|i|matches!(i["status"].as_str(),Some("queued"|"working"|"waiting"))){
                            item["status"]=json!(if status=="cancelled"{"cancelled"}else{"interrupted"});
                        }
                    }
                }
            }
            primary::records::save_items(db,task,&task_id,&current.prompt,update.assistant_items(),Some(shown),&at)?;
            let message=task["messages"].as_array_mut().ok_or(Unsupported)?.iter_mut()
                .find(|m|m["id"]==current.prompt && m["role"]=="user").ok_or(Stale)?;
            message["outcome"]=json!(shown);
            if db.execute("UPDATE chat_history SET metadata=json_set(metadata,'$.outcome',?3) WHERE task_id=?1 AND message_id=?2 AND role='user' AND json_extract(metadata,'$.id')=message_id",
                params![task_id,current.prompt,shown])?!=1{return Err(Stale);}
            receipt["updatedAt"]=json!(at);
            if status!="unknown" {receipt["acceptance"]=json!("accepted");}
            task["runtimeComplete"]=json!(status=="completed");
            if terminal {
                receipt["phase"]=json!("settled");receipt["result"]=json!(status);
                receipt["cleanup"]=json!(if status=="unknown"{"unknown"}else{"confirmed"});
                receipt["reason"]=json!(reason.map(|s| String::from_utf16_lossy(&s.encode_utf16().take(1000).collect::<Vec<_>>())));
                task["nativeSession"]["status"]=json!(if status=="completed"{"ready"}else{"needs-recovery"});
                if status!="completed" {
                    task["queuePaused"]=json!(true);
                    task["queueHold"]=json!(task["promptQueue"].as_array().is_some_and(|q|!q.is_empty()));
                }
                if !update.follows_completed_turn(){unavailable_capture(db,&task_id,&current.prompt)?;}
                let kind=match status{"completed"=>"run_completed","cancelled"=>"run_stopped",_=>"run_attention"};
                let key=digest(&json!([task_id,"run",current.prompt,kind,""]).to_string());
                db.execute("INSERT OR IGNORE INTO activity_inbox VALUES(?1,?2,'run',?3,?4,?5,NULL)",
                    params![key,task_id,current.prompt,kind,at])?;
            }
            primary::records::update_summary(app,task)?;
            if db.execute("UPDATE execution_receipts SET json=?1 WHERE id=?2 AND task_id=?3 AND json=?4",
                params![receipt.to_string(),current.prompt,task_id,current.receipt])?!=1{return Err(Stale);}
            before_commit()
        },|_|Ok(()));
        if let Err(error) = persisted {
            // A failed write or an unconfirmed commit must fence further work.
            // The saved receipt remains authoritative on the next connection.
            self.recovery = true;
            return Err(error);
        }
        self.resumed_sequence = update.sequence();
        if terminal {
            self.completed_resumed = if status == "completed" && update.may_report_late() {
                Some(current.clone())
            } else {
                None
            };
            self.restored_turn = None;
            self.recovery = status != "completed";
            let binding = self.source.transaction.as_ref().ok_or(Unknown)
                .and_then(|tx| tx.bind(Some(&self.id), None));
            if let Err(error) = binding {
                self.recovery = true;
                return Err(error);
            }
        }
        Ok(true)
    }
}
fn unavailable_capture(db: &Connection, task: &str, prompt: &str) -> Result<()> {
    let row:Option<Option<String>>=db.query_row(
        "SELECT CASE WHEN length(CAST(json AS BLOB))<=16777216 THEN json END FROM run_changes WHERE task_id=?1 AND run_id=?2",
        params![task,prompt],|r|r.get(0)).optional()?;
    let Some(raw) = row else { return Ok(()) };
    let raw = raw.ok_or(Unsupported)?;
    let before: Value = serde_json::from_str(&raw).map_err(|_| Unsupported)?;
    if before["taskId"] != task || before["runId"] != prompt || !before["createdAt"].is_string() {
        return Err(Stale);
    }
    let unavailable = json!({"taskId":task,"runId":prompt,"status":"unavailable","createdAt":before["createdAt"],
        "reason":"The run did not report a confirmed owned terminal outcome."});
    if db.execute(
        "UPDATE run_changes SET json=?1 WHERE task_id=?2 AND run_id=?3 AND json=?4",
        params![unavailable.to_string(), task, prompt, raw],
    )? != 1
    {
        return Err(Stale);
    }
    Ok(())
}
