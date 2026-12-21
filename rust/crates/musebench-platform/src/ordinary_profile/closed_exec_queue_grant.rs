use super::super::super::restricted_wire::{Exchange, Request, RestrictedWire};
use super::*;
use crate::process::{ProcessError, SavedRestrictedConnection, SavedTurnError, SavedTurnProgress};
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum QueueResumeState {
    Complete,
    Paused,
    Changed,
    ReadyForReview,
    Unconfirmed,
}
pub struct RetainedQueueResume<'a> {
    wire: RestrictedWire,
    sequence: &'a mut SavedQueueSequence,
    conn: &'a SavedRestrictedConnection,
    state: Option<QueueResumeState>,
}
impl SavedQueueSequence {
    pub fn retained_resume<'a>(
        &'a mut self,
        conn: &'a SavedRestrictedConnection,
        until: Instant,
    ) -> Exchange<RetainedQueueResume<'a>> {
        if self.mode != RestrictedTurnMode::Plan {
            return Err(ProcessError::Rejected);
        }
        self.restricted_grant(conn, until)
    }
    /// The desktop confirmation is for exactly this prepared Chat. No grant
    /// is returned to the reusable Plan client or a subsequent queue row.
    pub fn submit_reviewed_chat(
        &mut self,
        conn: &SavedRestrictedConnection,
        until: Instant,
        pause: &AtomicBool,
        cancel: &AtomicBool,
        progress: impl FnMut(bool),
    ) -> Exchange<QueueResumeState> {
        let input = self.reviewed_chat().ok_or(ProcessError::Rejected)?;
        if input.mode != RestrictedTurnMode::ChatNoShell
            || input.approval != "ask"
            || !input.files.is_empty()
            || !input
                .queued
                .as_ref()
                .is_some_and(|q| q.chat_no_shell && !q.resumed && !q.single_chat)
        {
            return Err(ProcessError::Rejected);
        }
        self.restricted_grant(conn, until)?
            .submit(pause, cancel, progress)
    }
    // Re-read the original queue and the durable receipt after an interrupted
    // step. A stale pre-admission error by itself cannot prove that the row
    // is still ready. A confirmed rejection must name this exact step.
    fn ready_for_review(&self, rejected: Option<&SavedExecResult>, until: Instant) -> bool {
        let Some(position) = self.consumed.checked_sub(1) else { return false; };
        let Some(step) = self.steps.get(position) else { return false; };
        let Ok(roots) = OrdinarySourceRoots::prepare(self.profile.clone()) else { return false; };
        let Ok((file, stamp, epoch, raw)) = read_closed_db(&roots, until, |db| {
            let raw = rows(db, &self.project, &self.task)?;
            records::eligible(db, &self.task)?;
            let (app, task, project) = (parse(&raw.app)?, parse(&raw.task)?, parse(&raw.project)?);
            state(&app, &task, &project, None)?;
            let mut expected = self.rows.get(position..).ok_or(Stale)?.to_vec();
            if let Some(result) = rejected {
                let record: String = db.query_row(
                    "SELECT json FROM execution_receipts WHERE id=?1 AND task_id=?2",
                    params![result.prompt_id, self.task], |row| row.get(0),
                )?;
                let receipt = parse(&record)?;
                let marker = &receipt["nativeQueuedPlan"];
                if result.result != "rejected" || result.acceptance != "rejected"
                    || !result.cleanup_confirmed || receipt["id"] != result.prompt_id
                    || receipt["taskId"] != self.task || receipt["phase"] != "settled"
                    || receipt["result"] != "rejected" || receipt["acceptance"] != "rejected"
                    || receipt["cleanup"] != "confirmed" || marker["id"] != step.id
                    || marker["revision"] != step.revision || marker["resumed"] != true
                    || marker["position"].as_u64().unwrap_or(0) != 0
                    || (marker["chatNoShell"] == true) != (self.mode == RestrictedTurnMode::ChatNoShell)
                { return Err(Stale); }
                expected[0]["delivery"] = json!("ready");
            }
            if task["promptQueue"] != json!(expected)
                || task["queuePaused"] != true || task["queueHold"] != true
                || task["promptQueue"][0].get("delivery").is_some_and(|d| d != "ready")
            { return Err(Stale); }
            Ok(raw)
        }) else { return false; };
        if rejected.is_some() { return true; }
        // Before any confirmed rejection, require the precise source of the
        // step to survive, including the controller epoch and every row.
        let mut hash = Sha256::new();
        for part in [&raw.task, &raw.app, &raw.project] {
            hash.update((part.len() as u64).to_le_bytes());
            hash.update(part.as_bytes());
        }
        if let Some(draft) = &raw.draft {
            hash.update([1]);
            hash.update(draft.as_bytes());
        }
        self.expected == SequenceBasis {
            file, epoch, change:stamp.counter, modified:stamp.modified,
            bytes:stamp.bytes, source:hash.finalize().into(),
        }
    }
    fn restricted_grant<'a>(
        &'a mut self,
        conn: &'a SavedRestrictedConnection,
        until: Instant,
    ) -> Exchange<RetainedQueueResume<'a>> {
        if self.consumed != 0
            || self.awaiting
            || !conn.grants_task(&self.profile, &self.project, &self.task)
        {
            return Err(ProcessError::Rejected);
        }
        self.first
            .as_ref()
            .ok_or(ProcessError::Rejected)?
            .source
            .current(until)
            .map_err(|_| ProcessError::Rejected)?;
        let wire = RestrictedWire::new(
            "code.queue.resume",
            "code.ordinary.restricted.queue-resume.v1",
            &self.project,
            &self.task,
            json!({}),
        )?;
        Ok(RetainedQueueResume {
            wire,
            sequence: self,
            conn,
            state: None,
        })
    }
}
impl RetainedQueueResume<'_> {
    pub fn generation(&self) -> &str {
        &self.wire.generation
    }
    pub fn selection(&self) -> String {
        format!("{}:0", self.generation())
    }
    pub fn request(
        &mut self,
        frame: &Value,
        pause: &AtomicBool,
        cancel: &AtomicBool,
        mut progress: impl FnMut(bool),
    ) -> Exchange<Value> {
        if let Request::Reply(r) = self.wire.admit(frame)? {
            return Ok(r);
        }
        let deadline = || Instant::now() + Duration::from_secs(8);
        let mut first = None;
        let mut dispatched = false;
        let seq = &mut self.sequence;
        let outcome = loop {
            if pause.load(Ordering::Acquire) || cancel.load(Ordering::Acquire) {
                break QueueResumeState::Paused;
            }
            let turn = match seq.next_restricted_turn(deadline()) {
                Ok(Some(t)) => t,
                Ok(None) => break QueueResumeState::Complete,
                Err(_) => break QueueResumeState::Changed,
            };
            if pause.load(Ordering::Acquire) || cancel.load(Ordering::Acquire) {
                break QueueResumeState::Paused;
            }
            if !self.conn.grants_task(&seq.profile, &seq.project, &seq.task) {
                break QueueResumeState::Changed;
            }
            let actual = match self.conn.run(turn, cancel, |p| {
                if matches!(p, SavedTurnProgress::Started) {
                    dispatched = true;
                    progress(false)
                }
            }) {
                Ok(r) => r,
                Err(SavedTurnError::Stale | SavedTurnError::Invalid) if seq.ready_for_review(None, deadline()) =>
                    break QueueResumeState::ReadyForReview,
                Err(_) => break QueueResumeState::Unconfirmed,
            };
            if first.is_none() && actual.acceptance == "accepted" {
                // Acceptance itself proves the turn reached the worker even
                // if a later native progress/readback callback was lost.
                dispatched = true;
                let Ok(roots) = OrdinarySourceRoots::prepare(seq.profile.clone()) else {
                    break QueueResumeState::Unconfirmed;
                };
                let task = &seq.task;
                let project = &seq.project;
                let head = &seq.steps[0];
                first=read_closed_db(&roots,deadline(),|db|{
                    let raw=rows(db,project,task)?;let task_value=parse(&raw.task)?;
                    let rec:String=db.query_row("SELECT json FROM execution_receipts WHERE id=? AND task_id=?",params![actual.prompt_id,task],|r|r.get(0))?;
                    let r=parse(&rec)?;
                    let queued = &r["nativeQueuedPlan"];
                    let chat_marker = if seq.mode == RestrictedTurnMode::ChatNoShell {Value::Bool(true)} else {Value::Null};
                    if r["id"]!=actual.prompt_id||r["taskId"]!=*task||r["acceptance"]!="accepted"||
                        queued["id"]!=head.id || queued["revision"]!=head.revision || queued["resumed"]!=true ||
                        queued["chatNoShell"] != chat_marker ||
                        task_value["promptQueue"]!=json!(&seq.rows[1..]) {return Err(Stale);}
                    Ok(json!({"taskId":task,"queuedId":head.id,"receiptId":actual.prompt_id,"runId":r["runId"],"acceptance":"accepted"}))
                }).ok().map(|(_,_,epoch,value)|(epoch,value));
                if first.is_none() {
                    break QueueResumeState::Unconfirmed;
                }
            }
            if actual.result == "rejected" && actual.acceptance == "rejected" && actual.cleanup_confirmed {
                // The shared journal has restored only the rejected row.
                // Stop the sequence but keep a definitely unsent prompt
                // available for a new explicit review.
                break if seq.ready_for_review(Some(&actual), deadline()) {
                    QueueResumeState::ReadyForReview
                } else {
                    QueueResumeState::Unconfirmed
                };
            }
            if seq.confirm_completed(&actual).is_err() {
                break QueueResumeState::Unconfirmed;
            }
            progress(true);
            if seq.mode == RestrictedTurnMode::ChatNoShell {
                break QueueResumeState::Complete;
            }
        };
        self.state = Some(outcome);
        if let Some((epoch, value)) = first {
            self.wire.applied(frame, epoch, value)
        } else if outcome == QueueResumeState::ReadyForReview {
            self.wire.failure(
                frame, "rejected", "stale",
                "The reviewed prompt was not accepted. Review the paused queue before sending again.",
            )
        } else if dispatched || outcome == QueueResumeState::Unconfirmed {
            self.wire.failure(
                frame,
                "unknown",
                "unknown",
                "No accepted first queue receipt was confirmed. Review this chat before resuming.",
            )
        } else {
            self.wire.failure(
                frame,
                "rejected",
                "stale",
                "The reviewed queue or its restricted connection changed before acceptance.",
            )
        }
    }
    pub fn submit(
        mut self,
        pause: &AtomicBool,
        cancel: &AtomicBool,
        mut progress: impl FnMut(bool),
    ) -> Exchange<QueueResumeState> {
        self.request(&self.wire.hello_request()?, pause, cancel, &mut progress)?;
        self.request(&self.wire.submission()?, pause, cancel, progress)?;
        self.state.ok_or(ProcessError::Rejected)
    }
}

#[cfg(test)]
impl SavedQueueSequence {
    pub(crate) fn original_public_fixture(&mut self, conn: &SavedRestrictedConnection) {
        let until = || Instant::now() + Duration::from_secs(8);
        let profile = self.profile.clone();
        let project = self.project.clone();
        let task = self.task.clone();
        let source = || {
            let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
            read_closed_db(&roots, until(), |db| {
                let mut t = parse(&rows(db, &project, &task)?.task)?;
                let mut q = db.prepare(
                    "SELECT json FROM execution_receipts WHERE task_id=? ORDER BY rowid",
                )?;
                let raw = q
                    .query_map([&task], |r| r.get::<_, String>(0))?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                t["executionReceipts"] =
                    Value::Array(raw.iter().map(|r| parse(r)).collect::<Result<Vec<_>>>()?);
                Ok(t)
            })
            .unwrap()
            .3
        };
        let before = source();
        let head = self.steps[0].id.clone();
        let mut service = self.retained_resume(conn, until()).unwrap();
        let generation = service.generation().to_owned();
        let params = service.wire.params.to_string();
        let mut completed = 0;
        super::super::super::msp_session::retained_grant::fixture_client(
            "native-restricted-queue-client.mjs",
            &[&generation, &head, &params],
            |frame| {
                if frame == json!({"fixture":"observed-source"}) {
                    json!({"before":before,"after":source()})
                } else {
                    service
                        .request(
                            &frame,
                            &AtomicBool::new(false),
                            &AtomicBool::new(false),
                            |done| {
                                if done {
                                    completed += 1
                                }
                            },
                        )
                        .unwrap()
                }
            },
        );
        assert_eq!(service.state, Some(QueueResumeState::Complete));
        assert_eq!(completed, 2);
    }
}
