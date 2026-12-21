use super::*;

pub(super) const CAPTURE_REASON: &str = "The native run resumed after this source capture.";
pub(super) fn invalidated(row: &Value, task: &str, prompt: &str) -> bool {
    row["taskId"] == task
        && row["runId"] == prompt
        && row["status"] == "unavailable"
        && row["reason"] == CAPTURE_REASON
        && row["createdAt"].is_string()
}

impl OrdinaryMspSession {
    /// Called only with a verified same-pipe reporting event. No native command is sent.
    pub(super) fn reopen_completed_report(
        &mut self,
        prompt: &str,
        turn: &str,
        deadline: Instant,
    ) -> Result<()> {
        if self.needs_recovery() {
            return Err(Stale);
        }
        if self
            .late_report
            .as_ref()
            .is_some_and(|(p, t)| p == prompt && t == turn)
            && self
                .restored_turn
                .as_ref()
                .is_some_and(|r| r.prompt == prompt && r.turn == turn)
        {
            return Ok(());
        }
        if self
            .restored_turn
            .as_ref()
            .is_some_and(|r| r.prompt != prompt || r.turn != turn)
        {
            return Err(Stale);
        }
        let task_id = self.task_id().to_owned();
        let project = self.project_id().to_owned();
        let session = self.session_id().to_owned();
        self.source.edit_with_app(deadline,|db,t,app|{
            if app["task"]["id"]!=task_id || app["activeProject"]["id"]!=project ||
                t["id"]!=task_id || t["projectId"]!=project || t["nativeSession"]["id"]!=session {return Err(Stale);}
            // Once another prompt has been admitted, an older receipt can no longer become current.
            let (latest,raw):(String,Option<String>)=db.query_row(
                "SELECT id,CASE WHEN length(CAST(json AS BLOB))<=524288 THEN json END FROM execution_receipts WHERE task_id=?1 ORDER BY rowid DESC LIMIT 1",
                [&task_id],|r|Ok((r.get(0)?,r.get(1)?)))?;
            if latest!=prompt{return Err(Stale);}
            let raw=raw.ok_or(Unsupported)?;
            let mut record:Value=serde_json::from_str(&raw).map_err(|_|Unsupported)?;
            let complete=record["phase"]=="settled" && record["result"]=="completed" && record["cleanup"]=="confirmed";
            let running=record["phase"]=="running" && record["result"]=="unknown";
            if record["id"]!=prompt || record["taskId"]!=task_id || record["runId"]!=turn
                || record["nativeSessionId"]!=session || record["acceptance"]!="accepted" || !(complete||running) {return Err(Stale);}
            let runs=t["runs"].as_array_mut().ok_or(Unsupported)?;
            let Some(run)=runs.last_mut().filter(|r|r["id"]==prompt && r["promptId"]==prompt && r["runId"]==turn) else{return Err(Stale)};
            if complete && run["status"]!="completed" || running && run["status"]!="working" {return Err(Stale);}
            run["status"]=json!("working");
            run.as_object_mut().ok_or(Unsupported)?.remove("endedAt");
            let at:String=db.query_row("SELECT strftime('%Y-%m-%dT%H:%M:%fZ','now')",[],|r|r.get(0))?;
            let mut user=false;
            for message in t["messages"].as_array_mut().ok_or(Unsupported)?.iter_mut()
                .filter(|m|m["id"]==prompt || m["turnId"]==prompt) {
                user|=message["id"]==prompt && message["role"]=="user";
                message["outcome"]=json!("working");
                let id=message["id"].as_str().ok_or(Unsupported)?;
                if db.execute("UPDATE chat_history SET metadata=json_set(metadata,'$.outcome','working') WHERE task_id=?1 AND message_id=?2 AND json_extract(metadata,'$.id')=message_id",
                    params![task_id,id])?!=1{return Err(Stale);}
            }
            if !user{return Err(Stale);}
            record["phase"]=json!("running");record["result"]=json!("unknown");record["updatedAt"]=json!(at);
            if db.execute("UPDATE execution_receipts SET json=?1 WHERE id=?2 AND task_id=?3 AND json=?4",
                params![record.to_string(),prompt,task_id,raw])?!=1 {return Err(Stale);}
            let raw:Option<Option<String>>=db.query_row("SELECT CASE WHEN length(CAST(json AS BLOB))<=16777216 THEN json END FROM run_changes WHERE task_id=?1 AND run_id=?2",
                params![task_id,prompt],|r|r.get(0)).optional()?;
            if let Some(raw)=raw {
                let raw=raw.ok_or(Unsupported)?;
                let prior:Value=serde_json::from_str(&raw).map_err(|_|Unsupported)?;
                if prior["taskId"]!=task_id || prior["runId"]!=prompt || !prior["createdAt"].is_string()
                    || !matches!(prior["status"].as_str(),Some("pending"|"complete"|"unavailable")){return Err(Stale);}
                let replacement=json!({"taskId":task_id,"runId":prompt,"status":"unavailable","createdAt":prior["createdAt"],"reason":CAPTURE_REASON});
                if db.execute("UPDATE run_changes SET json=?1 WHERE task_id=?2 AND run_id=?3 AND json=?4",params![replacement.to_string(),task_id,prompt,raw])?!=1 {return Err(Stale);}
            }
            t["runtimeComplete"]=json!(false);primary::records::update_summary(app,t)?;
            Ok(())
        },|_|Ok(()))?;
        let active = self
            .source
            .basis
            .retained
            .iter()
            .find(|r| r.prompt == prompt && r.turn == turn)
            .cloned()
            .ok_or(Unknown)?;
        self.restored_turn = Some(active);
        self.late_report = Some((prompt.into(), turn.into()));
        self.source
            .transaction
            .as_ref()
            .ok_or(Unknown)?
            .bind(Some(&self.id), Some(prompt))?;
        Ok(())
    }
}
