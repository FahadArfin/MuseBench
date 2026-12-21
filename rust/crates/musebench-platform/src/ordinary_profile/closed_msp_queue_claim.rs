use super::*;

/// Bind one reviewed prompt to its position and the ordered remainder of the queue.
/// Older receipts omit position and always describe the first prompt.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct QueueClaim {
    id: String,
    revision: u64,
    head: String,
    tail: String,
    #[serde(default, skip_serializing_if = "first_position")]
    pub(super) position: usize,
}
fn first_position(position: &usize) -> bool { *position == 0 }
fn hash(value: &Value) -> String { digest(&value.to_string()) }
// A handoff is an attributed text-only Chat prompt. The ordinary manual
// review still validates its model, permission settings and exact contents.
fn valid_handoff(task: &Value, row: &Value) -> bool {
    let Some(origin) = row.get("handoff") else { return true; };
    origin.as_object().is_some_and(|o| o.len() == 3)
        && origin["id"].as_str().is_some_and(valid_id)
        && origin["sourceTaskId"].as_str().is_some_and(valid_id)
        && origin["sourceTaskId"] != task["id"]
        && origin["sourceTitle"].as_str().is_some_and(|s| !s.contains('\0') && s.encode_utf16().count() <= 16000)
        && row["recentContext"].is_null()
        && ["files","images","annotations"].iter().all(|key| row.get(*key)
            .is_none_or(|v| v.as_array().is_some_and(Vec::is_empty)))
        && task["handoffReceipts"].as_array().is_some_and(|rs| rs.len() <= 100
            && rs.iter().filter(|r| r["id"] == origin["id"]).count() == 1
            && rs.iter().any(|r| r["id"] == origin["id"] && r["digest"].as_str().is_some_and(|s|
                s.len() == 64 && s.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)))))
}
fn remaining_hash(rows: &[Value], position: usize) -> String {
    let mut remainder = rows.to_vec();
    remainder.remove(position);
    hash(&Value::Array(remainder))
}
fn head_hash(row: &Value) -> Result<String> {
    let mut row = row.clone();
    row.as_object_mut().ok_or(Unsupported)?.shift_remove("delivery");
    Ok(hash(&row))
}
impl QueueClaim {
    pub(super) fn review(task: &Value, session: &str) -> Result<(Self, Value)> {
        Self::review_at(task, session, 0)
    }
    pub(super) fn review_at(task: &Value, session: &str, position: usize) -> Result<(Self, Value)> {
        let rows = task["promptQueue"].as_array().filter(|q| !q.is_empty() && q.len() <= 5).ok_or(Unsupported)?;
        let row = rows.get(position).ok_or(Stale)?;
        let id = row["id"].as_str().filter(|v| valid_id(v)).ok_or(Unsupported)?;
        if rows.iter().any(|v| v["delivery"] == "sending")
            || rows.iter().filter(|v| v["id"] == id).count() != 1 {
            return Err(Stale);
        }
        let revision = row.get("revision").map_or(Some(0), Value::as_u64)
            .filter(|n| *n <= 9_007_199_254_740_991).ok_or(Unsupported)?;
        if task["queuePaused"] != true || task["queueHold"] != true || row["mode"] != "chat"
            || !(row["delivery"].is_null() || row["delivery"] == "ready")
            || !row.as_object().is_some_and(|o| o.keys().all(|k| matches!(k.as_str(),
                "id"|"revision"|"text"|"mode"|"files"|"images"|"annotations"|"runOptions"|"at"|"updatedAt"|"delivery"|"recentContext"|"handoff")))
            || !valid_handoff(task, row)
            || row["text"].as_str().is_none_or(|s| s.trim_matches(|c:char| c == '\u{feff}' || c != '\u{85}' && c.is_whitespace()).is_empty()
                || s.contains('\0') || s.encode_utf16().count() > 16000) {
            return Err(Unsupported);
        }
        exec_turn::validate_options(&row["runOptions"], true)?;
        super::super::super::draft_files::references(row)?;
        PromptMedia::read(row)?;
        if !row["recentContext"].is_null() { recent_context::validate(task, session, &row["recentContext"])?; }
        Ok((Self { id:id.into(), revision, head:head_hash(row)?, tail:remaining_hash(rows, position), position }, row.clone()))
    }
    fn selected<'a>(&self, task: &'a Value) -> Result<&'a Value> {
        let rows = task["promptQueue"].as_array().filter(|q| q.len() <= 5).ok_or(Stale)?;
        let row = rows.get(self.position).ok_or(Stale)?;
        if row["id"] != self.id || row.get("revision").map_or(Some(0), Value::as_u64) != Some(self.revision)
            || head_hash(row)? != self.head || remaining_hash(rows, self.position) != self.tail
            || rows.iter().enumerate().any(|(i,r)| i != self.position && (r["id"] == self.id || r["delivery"] == "sending")) {
            return Err(Stale);
        }
        Ok(row)
    }
    pub(super) fn sending(&self, task: &mut Value) -> Result<()> {
        let head = self.selected(task)?;
        if !(head["delivery"].is_null() || head["delivery"] == "ready") { return Err(Stale); }
        task["promptQueue"][self.position]["delivery"] = json!("sending");
        Ok(())
    }
    pub(super) fn verify_sending<'a>(&self, task: &'a Value) -> Result<&'a Value> {
        let row = self.selected(task)?;
        if row["delivery"] != "sending" { return Err(Stale); }
        Ok(row)
    }
    pub(super) fn settle(&self, task: &mut Value, outcome: &str) -> Result<()> {
        if hash(&task["promptQueue"]) == self.tail {
            return if outcome == "accepted" { Ok(()) } else { Err(Stale) };
        }
        self.verify_sending(task)?;
        match outcome {
            "accepted" => { task["promptQueue"].as_array_mut().ok_or(Stale)?.remove(self.position); }
            "rejected" => { task["promptQueue"][self.position]["delivery"] = json!("ready"); task["queueError"] = json!("Request was not accepted. Review and send it when ready."); }
            "unknown" => { task["promptQueue"][self.position]["delivery"] = json!("unknown"); task["queueError"] = json!("Request outcome is unknown. Check the session before sending again."); }
            _ => return Err(Unsupported),
        }
        task["queuePaused"] = json!(true);
        task["queueHold"] = json!(true);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn task() -> Value {
        json!({"queuePaused":true,"queueHold":true,"promptQueue":[
            {"id":"queued","text":"Check this","mode":"chat","files":[],"images":[],"annotations":[],
             "runOptions":{"reasoning":"high","approval":"ask","budget":"extended"},"at":"time"}
        ]})
    }
    #[test]
    fn queue_claim_retries_only_definite_rejection() {
        let original = task();
        let mut malformed = original.clone();
        malformed["promptQueue"][0]["delivery"] = json!(42);
        assert!(QueueClaim::review(&malformed, "session").is_err());
        let mut blank = original.clone();
        blank["promptQueue"][0]["text"] = json!(" \u{feff}\n");
        assert!(QueueClaim::review(&blank, "session").is_err());
        let (claim, _) = QueueClaim::review(&original, "session").unwrap();
        let mut rejected = original.clone();
        claim.sending(&mut rejected).unwrap();
        claim.settle(&mut rejected, "rejected").unwrap();
        assert!(QueueClaim::review(&rejected, "session").is_ok());
        let mut unknown = original.clone();
        claim.sending(&mut unknown).unwrap();
        claim.settle(&mut unknown, "unknown").unwrap();
        assert!(QueueClaim::review(&unknown, "session").is_err());
        let mut accepted = original;
        claim.sending(&mut accepted).unwrap();
        claim.settle(&mut accepted, "accepted").unwrap();
        assert!(accepted["promptQueue"].as_array().unwrap().is_empty());
        assert!(claim.settle(&mut accepted, "accepted").is_ok());
        assert!(claim.settle(&mut accepted, "rejected").is_err());
    }
}
