use super::child_receipts::{ChildDispatchToken, DispatchProof};
use super::*;
use crate::process::{
    InteractiveMspSession, InteractivePendingReceipt, PendingResponseAction,
    ReviewedInteractiveRequest,
};

pub struct PendingInteractiveResponse {
    target: ReviewedInteractiveRequest,
    action: PendingResponseAction,
    command: String,
    prompt_id: String,
    dispatch: Arc<DispatchProof>,
    approval: Option<(String, OwnedBytes)>,
}
impl PendingInteractiveResponse {
    pub fn command_id(&self) -> &str {
        &self.command
    }
    pub fn action(&self) -> &PendingResponseAction {
        &self.action
    }
    pub fn reviewed_target(&self) -> &ReviewedInteractiveRequest {
        &self.target
    }
    pub(crate) fn take_dispatch_token(&self) -> Result<ChildDispatchToken> {
        self.dispatch.claim()
    }
}
impl Drop for PendingInteractiveResponse {
    fn drop(&mut self) {
        self.dispatch.cancel();
    }
}
fn bounded_rows(task: &mut Value) -> Result<&mut Vec<Value>> {
    if task.get("inputReceipts").is_none() {
        task["inputReceipts"] = json!([]);
    }
    let rows = task["inputReceipts"].as_array_mut().ok_or(Unsupported)?;
    if rows.len() > 20
        || rows
            .iter()
            .any(|v| !v["sessionId"].is_string() || !v["userInputId"].is_string())
    {
        return Err(Unsupported);
    }
    Ok(rows)
}
pub(super) fn interrupt_saved(task: &mut Value) -> Result<()> {
    if !task.get("inputReceipts").is_some_and(|v| v.is_array()) {
        return Ok(());
    }
    // restoreTask treats an acknowledgement with no settlement as uncertain.
    // Keep the original prompt, submitted answers, and all extension fields.
    for row in bounded_rows(task)? {
        if matches!(row["status"].as_str(), Some("submitting" | "accepted")) {
            row["status"] = json!("unknown");
        }
    }
    Ok(())
}
fn reserve_input(task: &mut Value, row: Value) -> Result<()> {
    let rows = bounded_rows(task)?;
    if rows.iter().any(|v| {
        v["commandId"] == row["commandId"]
            || v["sessionId"] == row["sessionId"]
                && v["userInputId"] == row["userInputId"]
                && v["status"] != "rejected"
    }) {
        return Err(Stale);
    }
    rows.retain(|v| {
        !(v["sessionId"] == row["sessionId"] && v["userInputId"] == row["userInputId"])
    });
    if rows.len() == 20 {
        if !matches!(rows[0]["status"].as_str(), Some("rejected" | "settled")) {
            return Err(Unsupported);
        }
        rows.remove(0);
    }
    rows.push(row);
    Ok(())
}
fn response_text(prompt: &Value, answers: &Value) -> Result<String> {
    let questions = prompt["questions"].as_array().ok_or(Unsupported)?;
    let answers = answers.as_array().ok_or(Unsupported)?;
    if !(1..=3).contains(&questions.len()) || answers.len() != questions.len() {
        return Err(Unsupported);
    }
    let mut lines = Vec::new();
    for q in questions {
        let question = q["question"].as_str().ok_or(Unsupported)?;
        let answer = answers
            .iter()
            .find(|a| a["questionId"] == q["id"])
            .ok_or(Unsupported)?;
        let text = if let Some(v) = answer["freeText"]
            .as_str()
            .or_else(|| answer["selectedLabel"].as_str())
        {
            v.to_owned()
        } else {
            answer["selectedLabels"]
                .as_array()
                .ok_or(Unsupported)?
                .iter()
                .map(|v| v.as_str().ok_or(Unsupported))
                .collect::<Result<Vec<_>>>()?
                .join(", ")
        };
        lines.push(format!("{question}\nMy answer: {text}"));
    }
    let body = lines.join("\n\n");
    if body.encode_utf16().count() > 16000 {
        return Err(Unsupported);
    }
    Ok(body)
}
// Reject oversized persisted values inside SQLite before allocating Rust strings.
// A stored row can originate from an older or externally modified profile.
fn read_confirmed_history(db: &Connection, task: &str, id: &str)
    -> Result<Option<(String, String, String)>> {
    let row: Option<(Option<String>, Option<String>, Option<String>)> = db.query_row(
        "SELECT CASE WHEN length(CAST(role AS BLOB)) <= 64 THEN role END,
                CASE WHEN length(CAST(text AS BLOB)) <= 65536 THEN text END,
                CASE WHEN length(CAST(metadata AS BLOB)) <= 2097152 THEN metadata END
         FROM chat_history WHERE task_id=?1 AND message_id=?2",
        params![task, id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    ).optional()?;
    row.map(|(role, text, metadata)| Ok((
        role.ok_or(Unsupported)?, text.ok_or(Stale)?, metadata.ok_or(Unsupported)?,
    ))).transpose()
}

fn append_confirmed(
    db: &Connection,
    task: &mut Value,
    pending: &PendingInteractiveResponse,
    body: &str,
) -> Result<()> {
    let id = format!(
        "input:{}:{}",
        pending.target.session_id(),
        pending.target.request_id()
    );
    let task_id = task["id"].as_str().ok_or(Unsupported)?.to_owned();
    let list = task["messages"].as_array_mut().ok_or(Unsupported)?;
    let prior = read_confirmed_history(db, &task_id, &id)?;
    if let Some((role, stored, meta)) = prior {
        let value: Value = serde_json::from_str(&meta).map_err(|_| Unsupported)?;
        if role != "user"
            || stored != body
            || value["turnId"] != pending.prompt_id
            || value["id"] != id
        {
            return Err(Stale);
        }
        if list.iter().any(|r| {
            r["id"] == id
                && (r["role"] != "user" || r["text"] != body || r["turnId"] != pending.prompt_id)
        }) {
            return Err(Stale);
        }
        return Ok(());
    }
    if list.len() > 150 || list.iter().any(|r| r["id"] == id) {
        return Err(Stale);
    }
    let at: String = db.query_row("SELECT strftime('%Y-%m-%dT%H:%M:%fZ','now')", [], |r| {
        r.get(0)
    })?;
    let mut meta =
        json!({"id":id,"role":"user","at":at,"turnId":pending.prompt_id,"captureTruncated":false});
    db.execute("INSERT INTO chat_history(task_id,message_id,role,text,metadata) VALUES(?1,?2,'user',?3,?4)",params![task_id,id,body,meta.to_string()])?;
    let mut terms =
        db.prepare("INSERT INTO history_terms(task_id,term,message_id) VALUES(?1,?2,?3)")?;
    for term in musebench_core::history_find::history_terms(body) {
        terms.execute(params![task_id, term, id])?;
    }
    db.execute(
        "INSERT OR IGNORE INTO analytics_events VALUES(?1,?2,'messages',?3,'')",
        params![task_id, id, at],
    )?;
    meta.as_object_mut()
        .ok_or(Unsupported)?
        .remove("captureTruncated");
    meta["text"] = json!(body);
    if list.len() == 150 {
        list.remove(0);
    }
    list.push(meta);
    Ok(())
}
impl OrdinaryMspSession {
    pub fn owned_active_turn_id(&self) -> Option<&str> {
        self.restored_turn.as_ref().map(|r| r.turn.as_str())
    }
    pub fn needs_recovery(&self) -> bool {
        self.recovery
    }

    fn approval_identity(&self, target: &ReviewedInteractiveRequest, index: u64) -> String {
        digest(&json!([self.project_id(), self.task_id(), target.session_id(),
            target.turn_id(), target.request_id(), index]).to_string())
    }

    /// Read-only projection for a reissued request. Admission still independently
    /// claims the response and checks the owner immediately before dispatch.
    pub fn pending_response_barriers(
        &self, peer: &InteractiveMspSession, requests: &[ReviewedInteractiveRequest], deadline: Instant,
    ) -> Result<Vec<Option<&'static str>>> {
        if requests.len() > 32 || peer.opened().command_id != self.opening_command
            || !peer.opened().verified_binding() {
            return Err(Stale);
        }
        self.assert_current(deadline)?;
        let mut task = self.task_record()?;
        let rows = bounded_rows(&mut task)?;
        let mut results = Vec::with_capacity(requests.len());
        for target in requests {
            if Instant::now() >= deadline || !peer.owns_request(target) || target.session_id() != self.id
                || target.project() != self.project_id() || target.task() != self.task_id() {
                return Err(Stale);
            }
            let request = target.original_prompt();
            let reason = match request["kind"].as_str() {
                Some("input") => {
                    let mut matching = rows.iter().filter(|row|
                        row["sessionId"] == target.session_id() && row["userInputId"] == target.request_id());
                    let prior = matching.next();
                    if matching.next().is_some() { return Err(Unknown); }
                    match prior.map(|r| r["status"].as_str()) {
                        None | Some(Some("rejected")) => None,
                        Some(Some("settled")) => Some("Muse already settled this question. Check the chat history."),
                        Some(Some("accepted")) => Some("Muse accepted the response. Waiting for the final result."),
                        _ => Some("The previous response may have reached Muse. Check the saved chat before continuing."),
                    }
                }
                Some("approval") => {
                    let index = request["currentRequirementId"]["sourceIndex"].as_u64().ok_or(Unsupported)?;
                    let id = self.approval_identity(target, index);
                    if let Some(guard) = marker(&self.source.roots, &format!("ordinary-msp-approval-{id}.json"))? {
                        let record: Value = serde_json::from_slice(&guard.bytes).map_err(|_| Unknown)?;
                        let command = record["command"].as_str().filter(|s| uuid_v7(s)).ok_or(Unknown)?;
                        if record != json!({"version":1,"command":command,"requirement":id}) { return Err(Unknown); }
                        let mut reason = "An earlier decision may have reached Muse. Its outcome is unknown.";
                        for (status, text) in [
                            ("settled", "Muse already settled this decision."),
                            ("rejected", "Muse rejected the earlier decision. Wait for a new request."),
                            ("accepted", "Muse accepted the decision. Waiting for the final result."),
                        ] {
                            let leaf = format!("ordinary-msp-response-{command}-{status}.json");
                            if let Some(file) = marker(&self.source.roots, &leaf)? {
                                let stored: Value = serde_json::from_slice(&file.bytes).map_err(|_| Unknown)?;
                                if stored != json!({"version":1,"command":command,"status":status}) { return Err(Unknown); }
                                reason = text;
                                break;
                            }
                        }
                        Some(reason)
                    } else { None }
                }
                _ => return Err(Unsupported),
            };
            results.push(reason);
        }
        self.assert_current(deadline)?;
        Ok(results)
    }

    pub fn begin_pending_response(
        &mut self,
        peer: &InteractiveMspSession,
        target: &ReviewedInteractiveRequest,
        action: PendingResponseAction,
        deadline: Instant,
    ) -> Result<PendingInteractiveResponse> {
        self.assert_current(deadline)?;
        let owner = self.restored_turn.as_ref().ok_or(Unsupported)?;
        if self.recovery
            || !peer.opened().verified_binding()
            || peer.opened().command_id != self.opening_command
            || !peer.owns_request(target)
            || target.session_id() != self.id
            || target.project() != self.source.project
            || target.task() != self.source.task
            || target.root_turn_id() != Some(owner.turn.as_str())
            || !target.allows(&action)
            || target.revision() == 0
        {
            return Err(Stale);
        }
        let prompt_id = owner.prompt.clone();
        let command = command_uuid_v7()?;
        let request = target.original_prompt();
        let approval = match request["kind"].as_str() {
            Some("input") => {
                let answers = action.submitted_answers();
                let operation = if answers.is_some() {
                    "answer"
                } else {
                    "cancel"
                };
                let row = json!({"commandId":command,"sessionId":target.session_id(),"turnId":target.turn_id(),"userInputId":target.request_id(),"prompt":request,
                    "operation":operation,"submittedAnswers":answers.unwrap_or_else(||json!([])),"status":"submitting"});
                self.source
                    .edit(deadline, |_, task| reserve_input(task, row), |_| Ok(()))?;
                None
            }
            Some("approval") => {
                // The original app does not persist approval contents. The private
                // guard stores only command correlation and an opaque requirement digest.
                let index = request["currentRequirementId"]["sourceIndex"]
                    .as_u64()
                    .ok_or(Unsupported)?;
                let identity = self.approval_identity(target, index);
                let leaf = format!("ordinary-msp-approval-{identity}.json");
                if marker(&self.source.roots, &leaf)?.is_some() {
                    return Err(Stale);
                }
                let record = json!({"version":1,"command":command,"requirement":identity});
                let owned = publish(&self.source.roots, &leaf, &record)?;
                self.assert_current(deadline)?;
                Some((leaf, owned))
            }
            _ => return Err(Unsupported),
        };
        let dispatch = DispatchProof::capture(self, approval.clone())?;
        Ok(PendingInteractiveResponse {
            target: target.clone(),
            action,
            command,
            prompt_id,
            approval,
            dispatch,
        })
    }
    pub fn finish_pending_response(
        &mut self,
        pending: &PendingInteractiveResponse,
        reply: &InteractivePendingReceipt,
        deadline: Instant,
    ) -> Result<()> {
        if !reply.matches_response(&pending.target, pending.command_id(), &pending.action) {
            return Err(Stale);
        }
        self.record_response(
            pending,
            reply.status(),
            reply.outcome(),
            reply.confirmed_answers(),
            deadline,
        )
    }
    pub fn abandon_pending_response(
        &mut self,
        pending: &PendingInteractiveResponse,
        deadline: Instant,
    ) -> Result<()> {
        self.record_response(pending, "unknown", None, None, deadline)
    }
    fn record_response(
        &mut self,
        pending: &PendingInteractiveResponse,
        status: &str,
        outcome: Option<&str>,
        answers: Option<&Value>,
        deadline: Instant,
    ) -> Result<()> {
        let target = &pending.target;
        let owner = self.restored_turn.as_ref().ok_or(Stale)?;
        if pending.prompt_id != owner.prompt
            || target.root_turn_id() != Some(owner.turn.as_str())
            || target.session_id() != self.id
            || target.project() != self.project_id()
            || target.task() != self.task_id()
            || !matches!(status, "accepted" | "unknown" | "rejected" | "settled")
        {
            return Err(Stale);
        }
        pending.dispatch.cancel();
        self.assert_current(deadline)?;
        if let Some((leaf, expected)) = &pending.approval {
            if marker(&self.source.roots, leaf)?
                .is_none_or(|r| r.id != expected.id || r.bytes != expected.bytes)
            {
                return Err(Unknown);
            }
            // Keep only the outcome of the correlated one-time command. The
            // original task has no approval body/answer ledger.
            let record = json!({"version":1,"command":pending.command,"status":status});
            let status_leaf = format!("ordinary-msp-response-{}-{status}.json", pending.command);
            if let Some(stored) = marker(&self.source.roots, &status_leaf)? {
                if serde_json::from_slice::<Value>(&stored.bytes).map_err(|_| Unknown)? != record {
                    return Err(Unknown);
                }
            } else {
                publish(&self.source.roots, &status_leaf, &record)?;
            }
            return Ok(());
        }
        self.source.edit(
            deadline,
            |db, task| {
                let rows = bounded_rows(task)?;
                let mut hits = rows.iter_mut().filter(|r| {
                    r["sessionId"] == target.session_id() && r["userInputId"] == target.request_id()
                });
                let row = hits.next().ok_or(Stale)?;
                if hits.next().is_some()
                    || row["commandId"] != pending.command
                    || row["turnId"] != target.turn_id()
                    || row["prompt"] != *target.original_prompt()
                {
                    return Err(Stale);
                }
                let previous = row["status"].as_str().ok_or(Unsupported)?;
                if previous == status {
                    if status == "settled"
                        && (row["outcome"].as_str() != outcome
                            || row.get("confirmedAnswers") != answers)
                    {
                        return Err(Stale);
                    }
                    return Ok(());
                }
                // An acknowledged call and a settlement can race through two UI callbacks.
                if previous == "settled" && status == "accepted" {
                    return Ok(());
                }
                if !matches!(previous, "submitting" | "unknown" | "accepted")
                    || previous == "accepted" && status == "rejected"
                {
                    return Err(Stale);
                }
                row["status"] = json!(status);
                if status == "settled" {
                    let outcome = outcome.ok_or(Unsupported)?;
                    row["outcome"] = json!(outcome);
                    if let Some(confirmed) = answers {
                        if outcome != "answered" {
                            return Err(Stale);
                        }
                        let body = response_text(&row["prompt"], confirmed)?;
                        row["confirmedAnswers"] = confirmed.clone();
                        append_confirmed(db, task, pending, &body)?;
                    }
                }
                Ok(())
            },
            |_| Ok(()),
        )
    }
}

#[cfg(test)]
pub(crate) fn fixture(profile: Arc<OrdinaryProfile>, project: &str, task: &str, owned: bool) {
    use crate::process::InputAnswer;
    let until = || Instant::now() + Duration::from_secs(8);
    let admission = OrdinaryMspReview::load(profile, project, task, until())
        .unwrap()
        .prepare(until())
        .unwrap();
    let command = admission.command_id().to_owned();
    crate::process::with_inert_interactive(project, task, "pending-resume", &command, |peer| {
        let mut saved = admission.confirm(peer.opened(), until()).unwrap();
        let request = |id: &str| {
            let deadline = until();
            loop {
                let view = peer.pending_requests(deadline).unwrap();
                assert_eq!(view.active_turn_id.as_deref(), Some("owned-turn"));
                if let Some(r) = view.requests.into_iter().find(|r| r.request_id() == id) {
                    break r;
                }
                assert!(Instant::now() < deadline, "request not reissued: {id}");
                std::thread::sleep(Duration::from_millis(15));
            }
        };
        let approval = request("approval-one");
        let deny = PendingResponseAction::Choice {
            choice_id: "deny".into(),
        };
        if !owned {
            assert!(saved.needs_recovery());
            assert_eq!(saved.owned_active_turn_id(), None);
            assert!(matches!(
                saved.begin_pending_response(peer, &approval, deny, until()),
                Err(Unsupported)
            ));
            return;
        }
        assert!(!saved.needs_recovery());
        assert_eq!(saved.owned_active_turn_id(), Some("owned-turn"));
        let reason = |s: &OrdinaryMspSession, r: &ReviewedInteractiveRequest| {
            s.pending_response_barriers(peer, std::slice::from_ref(r), until()).unwrap()[0]
        };
        assert!(reason(&saved, &approval).is_none());
        let decision = saved
            .begin_pending_response(peer, &approval, deny.clone(), until())
            .unwrap();
        assert!(matches!(
            saved.begin_pending_response(peer, &approval, deny, until()),
            Err(Stale)
        ));
        assert!(reason(&saved, &approval).unwrap().contains("unknown"));
        let ack = peer.respond_admitted(&decision, until()).unwrap();
        assert!(matches!(ack.status(), "accepted" | "settled"));
        saved
            .finish_pending_response(&decision, &ack, until())
            .unwrap();
        assert!(peer.respond_admitted(&decision, until()).is_err());
        assert!(!reason(&saved, &approval).unwrap().contains("unknown"));
        let question = request("question-one");
        assert!(reason(&saved, &question).is_none());
        let answer = PendingResponseAction::Answer {
            answers: vec![InputAnswer::Single {
                question_id: "color".into(),
                label: "Blue".into(),
            }],
        };
        let submitted = super::public_input::fixture(&mut saved, peer, &question, &answer);
        assert!(matches!(
            saved.begin_pending_response(peer, &question, answer, until()),
            Err(Stale)
        ));
        settle_fixture(&mut saved, peer, &submitted, until());
        assert!(reason(&saved, &question).unwrap().contains("settled"));
        let cancelled = request("question-cancel");
        let submitted = super::public_input::fixture(
            &mut saved,
            peer,
            &cancelled,
            &PendingResponseAction::CancelInput,
        );
        settle_fixture(&mut saved, peer, &submitted, until());
        let question = request("question-lost");
        super::public_input::fixture(
            &mut saved,
            peer,
            &question,
            &PendingResponseAction::CancelInput,
        );
        assert!(reason(&saved, &question).is_some());
        assert!(matches!(
            saved.begin_pending_response(
                peer,
                &question,
                PendingResponseAction::CancelInput,
                until()
            ),
            Err(Stale)
        ));
    });
}

#[cfg(test)]
fn settle_fixture(
    saved: &mut OrdinaryMspSession,
    peer: &InteractiveMspSession,
    command: &str,
    deadline: Instant,
) {
    loop {
        if let Some(crate::process::InteractiveMspEvent::PendingResponse(r)) = peer.try_event() {
            if r.command_id() == command && r.status() == "settled" {
                assert!(saved.record_pending_event(&r, deadline).unwrap());
                assert!(!saved.record_pending_event(&r, deadline).unwrap());
                return;
            }
        }
        assert!(Instant::now() < deadline, "response was not settled");
        std::thread::sleep(std::time::Duration::from_millis(15));
    }
}


#[cfg(test)]
mod history_bounds_tests {
    use super::*;

    #[test]
    fn confirmed_history_bounds_persisted_values_before_decode() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE chat_history(task_id TEXT, message_id TEXT, role TEXT, text TEXT, metadata TEXT)").unwrap();
        assert!(read_confirmed_history(&db, "task", "id").unwrap().is_none());
        let insert = |role: &str, text: &str, metadata: &str| {
            db.execute("DELETE FROM chat_history", []).unwrap();
            db.execute("INSERT INTO chat_history VALUES('task','id',?1,?2,?3)",
                params![role, text, metadata]).unwrap();
        };
        insert("user", &"é".repeat(32768), "{}");
        assert_eq!(read_confirmed_history(&db, "task", "id").unwrap().unwrap().1.len(), 65536);
        insert("user", &"é".repeat(32769), "{}");
        assert!(matches!(read_confirmed_history(&db, "task", "id"), Err(Stale)));
        insert("user", "answer", &"x".repeat(2097153));
        assert!(matches!(read_confirmed_history(&db, "task", "id"), Err(Unsupported)));
        insert(&"x".repeat(65), "answer", "{}");
        assert!(matches!(read_confirmed_history(&db, "task", "id"), Err(Unsupported)));
    }
}
