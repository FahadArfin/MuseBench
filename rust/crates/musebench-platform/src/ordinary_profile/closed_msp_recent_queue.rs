use super::*;

/// A selected-peer review of the exact draft, queue and staged capsule.
pub struct PrimaryQueueReview {
    project: String,
    task: String,
    session: String,
    opening: String,
    basis: String,
    raw: String,
    draft: Value,
    recent: Option<Value>,
    options: Value,
}
impl PrimaryQueueReview {
    pub fn text(&self) -> &str { self.draft["text"].as_str().unwrap_or("") }
    pub fn submission_text(&self) -> &str { submission_text(&self.draft, self.text()).expect("reviewed submission") }
    pub fn includes_recent(&self) -> bool { self.recent.is_some() }
}

fn queue_rows(task: &Value) -> Result<&[Value]> {
    let rows = task["promptQueue"].as_array().ok_or(Unsupported)?;
    if rows.len() >= 5 || serde_json::to_vec(rows).map_err(|_| Unsupported)?.len() > 512 * 1024 {
        return Err(Unsupported);
    }
    let mut seen = BTreeSet::new();
    for row in rows {
        let id = row["id"].as_str().filter(|v| valid_id(v)).ok_or(Unsupported)?;
        if !seen.insert(id) || row["text"].as_str().is_none_or(|s| s.contains('\0') || s.encode_utf16().count() > 16000)
            || !matches!(row["mode"].as_str(), Some("chat" | "plan"))
            || !(row["delivery"].is_null() || matches!(row["delivery"].as_str(), Some("ready" | "sending" | "unknown")))
            || row.get("revision").is_some_and(|v| v.as_u64().is_none_or(|n| n > 9_007_199_254_740_991)) {
            return Err(Unsupported);
        }
    }
    Ok(rows)
}

fn append_bounded(queue: &mut Vec<Value>, entry: Value) -> Result<()> {
    queue.push(entry);
    let fits = serde_json::to_vec(&*queue).is_ok_and(|bytes| bytes.len() <= 512 * 1024);
    if !fits {
        queue.pop();
        return Err(Unsupported);
    }
    Ok(())
}

impl OrdinaryMspSession {
    /// A separate text composer stays usable while the owned turn is streaming.
    /// This writes one held item only. It never sends, edits the main draft, or
    /// consumes a context capsule the user staged in that other composer.
    pub fn queue_connected_text(
        &mut self,
        peer: &InteractiveMspSession,
        expected_turn: Option<&str>,
        text: &str,
        mode: &str,
        deadline: Instant,
    ) -> Result<usize> {
        self.queue_connected_text_inner(peer, expected_turn, text, mode, deadline, 0)
    }

    // Injection is reachable only through the test wrapper below. Production
    // always passes zero and preserves the original result.
    fn queue_connected_text_inner(
        &mut self, peer: &InteractiveMspSession, expected_turn: Option<&str>,
        text: &str, mode: &str, deadline: Instant, injection: u8,
    ) -> Result<usize> {
        if !matches!(mode, "chat" | "plan") || text.encode_utf16().take(16001).count() > 16000 || text.contains('\0') {
            return Err(Unsupported);
        }
        let text = text.trim_matches(|c: char| c == '\u{feff}' || c != '\u{85}' && c.is_whitespace());
        if text.is_empty() { return Err(Unsupported); }
        retained_grant::current(self, peer, deadline).map_err(|_| Stale)?;
        if self.needs_recovery() || self.owned_active_turn_id() != expected_turn { return Err(Stale); }
        if let Some(root) = expected_turn {
            let live = peer.pending_requests(deadline).map_err(|_| Stale)?;
            if live.foreground_for(root).is_none() { return Err(Stale); }
        } else {
            self.selected_primary(peer, deadline)?;
        }
        let (project, chat, session) = (self.project_id().to_owned(), self.task_id().to_owned(), self.id.clone());
        let id = command_uuid_v7()?;
        let mut count = 0;
        self.commit_connected_queue(peer, expected_turn, deadline, injection, |db, task, app| {
            if app["activeProject"]["id"] != project || app["task"]["id"] != chat
                || task["projectId"] != project || task["id"] != chat || task["nativeSession"]["id"] != session {
                return Err(Stale);
            }
            if task["mode"] != "muse" || task["archived"] == true || task["queueEnabled"] == false
                || !task["reviewContract"].is_null() || task["goal"]["driver"]["armed"] == true
                || recent_context::staged(task, &session)?.is_some() {
                return Err(Unsupported);
            }
            if task.get("promptQueue").is_none() { task["promptQueue"] = json!([]); }
            if queue_rows(task)?.iter().any(|r| r["delivery"] == "sending" || r["id"] == id) {
                return Err(Stale);
            }
            let entry = json!({"id":id, "text":text, "mode":mode, "runOptions":options(task)?,
                "files":[], "images":[], "annotations":[], "at":now(db)?});
            let queue = task["promptQueue"].as_array_mut().ok_or(Unsupported)?;
            queue.push(entry);
            if serde_json::to_vec(queue).map_err(|_| Unsupported)?.len() > 512 * 1024 {
                return Err(Unsupported);
            }
            count = queue.len();
            task["queuePaused"] = json!(true);
            task["queueHold"] = json!(true);
            Ok(())
        })?;
        Ok(count)
    }

    // Connected queue views deliberately omit attachment records. Only the
    // session transaction knows the exact postimage of a mutation. Reconcile
    // a lost response here, without reapplying the user's action.
    pub(super) fn commit_connected_queue(
        &mut self,
        peer: &InteractiveMspSession,
        expected_turn: Option<&str>,
        deadline: Instant,
        injection: u8,
        apply: impl FnOnce(&Connection, &mut Value, &mut Value) -> Result<()>,
    ) -> Result<()> {
        let expected_epoch = self.source.epoch.checked_add(1).ok_or(Unsupported)?;
        let mut attempted = None;
        let result = self.source.edit_with_app(deadline, apply, |after| {
            attempted = Some(after.clone());
            Ok(())
        });
        #[cfg(test)]
        let result = if injection != 0 && result.is_ok() { Err(Unknown) } else { result };
        #[cfg(not(test))]
        let _ = injection;
        if let Err(error) = result {
            if !matches!(error, Unknown) { return Err(error); }
            // The in-transaction snapshot contains the generated ID, timestamp,
            // complete queue and all controller postimages. Never repeat the write.
            let expected = attempted.ok_or(Unknown)?;
            let project = self.project_id().to_owned();
            let chat = self.task_id().to_owned();
            let session = self.id.clone();
            #[cfg(test)]
            let expected = if injection == 2 { let mut altered = expected; altered.task.push(' '); altered } else { expected };
            let opened = peer.opened();
            if !peer.admits_code_reads() || !opened.verified_binding()
                || opened.command_id != self.opening_command || opened.project != project
                || opened.task != chat || opened.session_id != session { return Err(Unknown); }
            let source = &self.source;
            let transaction = source.transaction.as_ref().ok_or(Unknown)?;
            let (stamp, epoch, actual) = transaction.with_read(&source.roots, deadline, |owners| {
                source.roots.check_project_workspace(&source.workspace).map_err(|_| Unknown)?;
                let (file, stamp, epoch, actual) = read_closed_db(&source.roots, deadline, |db|
                    snapshot_for(db, &source.project, &source.task, source.kind, owners))
                    .map_err(|_| Unknown)?;
                if file != source.file || epoch != expected_epoch || actual != expected { return Err(Unknown); }
                Ok((stamp, epoch, actual))
            }).map_err(|_| Unknown)?;
            // Do not adopt a row if the peer or active turn changed while reading.
            let opened = peer.opened();
            if !peer.admits_code_reads() || !opened.verified_binding()
                || opened.command_id != self.opening_command || opened.project != project
                || opened.task != chat || opened.session_id != session
                || self.owned_active_turn_id() != expected_turn { return Err(Unknown); }
            if Instant::now() >= deadline || self.source.roots.check_project_workspace(&self.source.workspace).is_err() {
                return Err(Unknown);
            }
            if let Some(root) = expected_turn {
                if peer.pending_requests(deadline).map_err(|_| Unknown)?.foreground_for(root).is_none() {
                    return Err(Unknown);
                }
            }
            self.source.stamp = stamp;
            self.source.epoch = epoch;
            self.source.basis = actual;
        }
        Ok(())
    }

    #[cfg(test)]
    pub(in crate::ordinary_profile::native) fn fixture_append_lost_ack(
        &mut self, peer: &InteractiveMspSession, mismatch: bool, deadline: Instant,
    ) -> Result<usize> {
        self.queue_connected_text_inner(peer, None, "fixture append", "chat", deadline, if mismatch {2} else {1})
    }

    pub fn review_primary_queue_add(&self, peer: &InteractiveMspSession, deadline: Instant) -> Result<PrimaryQueueReview> {
        retained_grant::current(self, peer, deadline).map_err(|_| Stale)?;
        if self.needs_recovery() { return Err(Unknown); }
        let task = self.task_record()?;
        if task["mode"] != "muse" || task["archived"] == true || task["queueEnabled"] == false
            || task["goal"]["driver"]["armed"] == true { return Err(Unsupported); }
        queue_rows(&task)?;
        let options = options(&task)?;
        let recent = recent_context::staged(&task, &self.id)?;
        self.source.read_owned(deadline, |db| {
            let app = current_app(db)?;
            if app["activeProject"]["id"] != self.project_id() || app["task"]["id"] != self.task_id() { return Err(Stale); }
            let (raw, draft) = saved_draft(db, &app, self.project_id(), self.task_id())?;
            let raw = raw.ok_or(Unsupported)?;
            let text = draft["text"].as_str().ok_or(Unsupported)?;
            if text.contains('\0') { return Err(Unsupported); }
            submission_text(&draft, text).ok_or(Unsupported)?;
            let refs = super::super::super::draft_files::references(&draft)?;
            PromptMedia::read(&draft)?;
            let images = navigation::prompt_images(&self.source.roots, self.project_id(), &draft, deadline)?;
            exec_turn::draft_file_snapshot(&self.source.roots, self.workspace_root(), &refs, deadline, |_, verify| {
                images.verify(&self.source.roots, deadline)?;
                verify()
            })?;
            Ok(PrimaryQueueReview { project:self.project_id().into(), task:self.task_id().into(), session:self.id.clone(),
                opening:self.opening_command.clone(), basis:self.source.basis.task.clone(), raw, draft, recent, options })
        })
    }

    /// Atomically transfers the reviewed draft and capsule into a held queue.
    pub fn enqueue_primary_draft(&mut self, peer: &InteractiveMspSession, review: PrimaryQueueReview, deadline: Instant) -> Result<String> {
        let current = self.review_primary_queue_add(peer, deadline)?;
        if current.project != review.project || current.task != review.task || current.session != review.session
            || current.opening != review.opening || current.basis != review.basis || current.raw != review.raw
            || current.draft != review.draft || current.recent != review.recent || current.options != review.options { return Err(Stale); }
        let id = command_uuid_v7()?;
        let key = format!("{}:{}", review.project, review.task);
        let refs = super::super::super::draft_files::references(&review.draft)?;
        let media = PromptMedia::read(&review.draft)?;
        let images = navigation::prompt_images(&self.source.roots, &review.project, &review.draft, deadline)?;
        let roots = self.source.roots.clone();
        let root = self.workspace_root().to_owned();
        exec_turn::draft_file_snapshot(&roots, &root, &refs, deadline, |_, verify| self.source.edit_with_app(deadline, |db, task, app| {
            images.verify(&roots, deadline)?;
            verify()?;
            if app["activeProject"]["id"] != review.project || app["task"]["id"] != review.task
                || task["queueEnabled"] == false || options(task)? != review.options
                || recent_context::staged(task, &review.session)? != review.recent { return Err(Stale); }
            queue_rows(task)?;
            let (raw, draft) = saved_draft(db, app, &review.project, &review.task)?;
            if raw.as_deref() != Some(review.raw.as_str()) || draft != review.draft { return Err(Stale); }
            let at = now(db)?;
            let mut entry = json!({"id":id,"text":review.submission_text(),"files":refs,"images":media.images,"annotations":media.annotations,
                "mode":"chat","runOptions":review.options,"at":at});
            if let Some(capsule) = &review.recent {
                entry["recentContext"] = capsule.clone();
                recent_context::consume(task, capsule)?;
            }
            let queue = task["promptQueue"].as_array_mut().ok_or(Unsupported)?;
            // Reject before deleting the draft if the expanded queue would
            // exceed the limit used by subsequent queue reads.
            append_bounded(queue, entry)?;
            task["queuePaused"] = json!(true);
            task["queueHold"] = json!(true);
            if db.execute("DELETE FROM code_drafts WHERE draft_key=?1 AND json=?2", params![key, review.raw])? != 1 { return Err(Stale); }
            if let Some(mirror) = app["drafts"].as_object_mut() {
                if mirror.get(&key).is_some_and(|value| value["text"] == review.draft["text"]
                    && (value["mode"].is_null() || value["mode"] == "chat")
                    && super::super::super::draft_files::references(value).is_ok_and(|f| f == refs)
                    && PromptMedia::read(value).is_ok_and(|m| m.images == media.images && m.annotations == media.annotations)) {
                    mirror.shift_remove(&key);
                }
            }
            Ok(())
        }, |_| Ok(())))?;
        Ok(id)
    }
}

#[cfg(test)]
mod bounded_append_tests {
    use super::*;

    #[test]
    fn oversized_queue_append_is_rejected_before_draft_deletion() {
        let mut queue = Vec::new();
        assert!(append_bounded(&mut queue, json!({"text":"x".repeat(512 * 1024)})).is_err());
        assert!(queue.is_empty());
        let mut small = Vec::new();
        assert!(append_bounded(&mut small, json!({"text":"ok"})).is_ok());
    }
}
