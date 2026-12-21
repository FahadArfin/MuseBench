use crate::process::{InteractiveReadStatus, InteractiveTurnUpdate};

fn options(task: &Value) -> Result<Value> {
    let options = task
        .get("runOptions")
        .cloned()
        .unwrap_or_else(|| json!({"reasoning":"high","approval":"ask","budget":"extended"}));
    exec_turn::validate_options(&options, true)?;
    Ok(options)
}
// A companion command owns only its text. Its durable user message and
// recovery marker must never refer to the desktop's independent composer.
fn mobile_payload(text: &str) -> Result<Value> {
    if text.contains('\0') || text.encode_utf16().count() > 16_000
        || submission_text(&Value::Null, text).is_none()
    {
        return Err(Unsupported);
    }
    Ok(json!({"text":text,"mode":"chat","files":[],"images":[],"annotations":[]}))
}
use crate::ordinary_profile::MobileCommandReceipt;

impl OrdinaryMspSession {
    pub fn save_primary_draft(
        &mut self,
        peer: &InteractiveMspSession,
        review: &PrimaryDraftReview,
        text: &str,
        deadline: Instant,
    ) -> Result<PrimaryDraftReview> {
        self.selected_primary(peer, deadline)?;
        if !self.matches_primary(review)
            || text.contains('\0')
            || text.encode_utf16().count() > 16_000
        {
            return Err(Stale);
        }
        if review.text() == text {
            let current=self.review_primary_draft(peer,deadline)?;
            return if current.raw==review.raw && current.value==review.value {Ok(current)} else {Err(Stale)};
        }
        let key = format!("{}:{}", review.project, review.task);
        self.source.edit_with_app(deadline,|db,_,app|{
            if app["task"]["id"]!=review.task || app["activeProject"]["id"]!=review.project {return Err(Stale);}
            let (raw,mut next)=saved_draft(db,app,&review.project,&review.task)?;
            if raw!=review.raw || next!=review.value {return Err(Stale);}
            let empty=text.is_empty() && !review.has_references()
                && next.as_object().is_some_and(|map|map.keys().all(|k|matches!(k.as_str(),"text"|"mode"|"files"|"images"|"annotations"|"updatedAt")));
            let mirror=app["drafts"].as_object_mut().ok_or(Unsupported)?;
            if empty {
                db.execute("DELETE FROM code_drafts WHERE draft_key=?1",[&key])?;
                mirror.remove(&key);
            } else {
                next["text"]=json!(text);
                next["updatedAt"]=json!(now(db)?);
                let saved=next.to_string();
                if saved.len()>1_048_576{return Err(Unsupported);}
                db.execute("INSERT INTO code_drafts(draft_key,json) VALUES(?1,?2) ON CONFLICT(draft_key) DO UPDATE SET json=excluded.json",params![key,saved])?;
                mirror.insert(key.clone(),next);
            }
            Ok(())
        }, |_| Ok(()))?;
        self.review_primary_draft(peer, deadline)
    }
    pub fn review_primary_turn(
        &self,
        peer: &InteractiveMspSession,
        deadline: Instant,
    ) -> Result<PrimaryTurnReview> {
        self.primary_prompt(peer, None, deadline).map(|(review,_)|review)
    }
    fn primary_prompt(&self, peer: &InteractiveMspSession, mobile_text: Option<&str>, deadline: Instant)
        -> Result<(PrimaryTurnReview, navigation::PromptImages)>
    {
        let mobile = mobile_text.is_some();
        let draft = if let Some(text) = mobile_text {
            let selected = self.selected_primary(peer, deadline)?;
            if selected["mode"] != "muse" || selected["archived"] == true
                || selected["goal"]["driver"]["armed"] == true
                || selected["validationRun"]["status"] == "running"
                || selected["check"]["status"] == "running"
            {
                return Err(Stale);
            }
            PrimaryDraftReview {
                opening: self.opening_command.clone(),
                session: self.id.clone(),
                project: self.project_id().into(),
                task: self.task_id().into(),
                basis: self.source.basis.task.clone(),
                raw: None,
                value: mobile_payload(text)?,
            }
        } else {
            let draft = self.review_primary_draft(peer, deadline)?;
            if draft.raw.is_none() { return Err(Unsupported); }
            draft
        };
        let submitted = if mobile { draft.text() } else { draft.submission_text().ok_or(Unsupported)? };
        let media=PromptMedia::read(&draft.value)?;
        let images=navigation::prompt_images(&self.source.roots,&draft.project,&draft.value,deadline)?;
        let task = self.task_record()?;
        let opts = options(&task)?;
        let reasoning = opts["reasoning"].as_str().ok_or(Unsupported)?.to_owned();
        let model = peer
            .review_start(opts["model"].as_str(), &reasoning, deadline)
            .map_err(|_| Unsupported)?;
        let recent = if mobile { None } else { recent_context::staged(&task, &self.id)? };
        let refs = super::super::draft_files::references(&draft.value)?;
        let prepared = self.source.read_owned(deadline, |db| {
            assemble_selected_context(
                db, &self.source, &task, &draft.project, &draft.task, (!mobile).then_some(&draft.raw),
                submitted, &refs, recent.as_ref(), &media, deadline,
            )
        })?;
        Ok((PrimaryTurnReview {
            mobile,
            media,
            draft,
            model,
            reasoning,
            recent,
            prepared,
        },images))
    }
    pub fn begin_primary_turn(
        &mut self,
        peer: &InteractiveMspSession,
        review: PrimaryTurnReview,
        deadline: Instant,
    ) -> Result<PendingInteractiveTurn> {
        let (fresh,images) = self.primary_prompt(peer, None, deadline)?;
        if review.mobile || !self.matches_primary(&review.draft)
            || fresh.draft.raw != review.draft.raw
            || fresh.model != review.model
            || fresh.reasoning != review.reasoning
            || fresh.recent != review.recent
            || fresh.prepared.summary != review.prepared.summary
            || fresh.prepared.files != review.prepared.files
            || fresh.prepared.prompt != review.prepared.prompt
        {
            return Err(Stale);
        }
        self.commit_primary(review, images, peer, None, deadline)
    }
    /// Reuse the selected, verified interactive connection only. Recheck the
    /// device before recording intent and again when its wire token is used.
    pub fn begin_mobile_turn(
        &mut self,
        peer: &InteractiveMspSession,
        text: &str,
        receipt: MobileCommandReceipt,
        deadline: Instant,
    ) -> Result<PendingInteractiveTurn> {
        if !receipt.owns_profile(&self.source.roots.profile)
            || !receipt.permits("send", self.project_id(), self.task_id(), Some(text))
            || !receipt.authorized()
        { return Err(Stale); }
        let (review, images) = self.primary_prompt(peer, Some(text), deadline)?;
        self.commit_primary(review, images, peer, Some(receipt), deadline)
    }
    fn commit_primary(
        &mut self,
        review: PrimaryTurnReview,
        images: navigation::PromptImages,
        peer: &InteractiveMspSession,
        mobile_grant: Option<MobileCommandReceipt>,
        deadline: Instant,
    ) -> Result<PendingInteractiveTurn> {
        // Avoid writing a pending local prompt when the retained host cannot accept it.
        if peer.restored_queue_held()
            || review.mobile != mobile_grant.is_some() || !self.matches_primary(&review.draft) {
            return Err(Stale);
        }
        let version = peer.opened().verified_host_version().ok_or(Stale)?;
        let roots = self.source.roots.clone();
        let snapshot = Arc::new(exec_turn::ReviewedCheckout::open(
            &roots,
            self.workspace_root(),
            deadline,
        )?);
        if snapshot.revision() != review.prepared.revision
            || snapshot.files() != &review.prepared.files
        {
            return Err(Stale);
        }
        let (command, prompt, model_command) = (command_uuid_v7()?, command_uuid_v7()?,command_uuid_v7()?);
        let mut evicted = Vec::new();
        self.source.edit_with_app(
            deadline,
            |db, task, app| {
                snapshot.verify(&roots, deadline)?;
                images.verify(&roots,deadline)?;
                if mobile_grant.as_ref().is_some_and(|receipt| !receipt.authorized())
                    || !review.mobile && recent_context::staged(task, &review.draft.session)? != review.recent
                {
                    return Err(Stale);
                }
                evicted = records::begin(db, task, app, &prompt, &command, &review, version)?;
                if let Some(capsule) = &review.recent {
                    recent_context::consume(task, capsule)?;
                }
                Ok(())
            },
            |_| Ok(()),
        )?;
        self.source
            .transaction
            .as_ref()
            .ok_or(Unknown)?
            .bind(Some(&self.id), Some(&prompt))
            .map_err(|_| Unknown)?;
        if !evicted.is_empty() {
            self.source.read_owned(deadline, |db| {
                for image in &evicted {
                    navigation::release_removed_images(db, &roots, &review.draft.project, &json!({"images":[image]}), &json!({"images":[]}))?;
                }
                Ok(())
            }).map_err(|_| Unknown)?;
        }
        let pictures=images.wire.clone();
        let grant = DispatchProof::capture_primary_source(
            self,
            Arc::new(move |until| {
                images.verify(&roots,until)?;
                snapshot.verify(&roots, until)
            }),
            mobile_grant,
        )
        .map_err(|_| Unknown)?;
        Ok(PendingInteractiveTurn {
            owner: peer.turn_owner(),
            opening: self.opening_command.clone(),
            project: review.draft.project,
            task: review.draft.task,
            session: self.id.clone(),
            command,
            prompt,
            model_command,
            model: review.model,
            reasoning: review.reasoning,
            wire: review.prepared.prompt,
            pictures,
            draft: review.draft.value,
            recent: review.recent,
            queue: None,
            mobile: review.mobile,
            files: review.prepared.files,
            observed: std::sync::atomic::AtomicU64::new(0),
            issued: std::sync::atomic::AtomicBool::new(false),
            dispatch: grant,
        })
    }
    fn primary_owner(&self, peer: &InteractiveMspSession, p: &PendingInteractiveTurn) -> bool {
        p.owner.same(&peer.turn_owner())
            && p.opening == self.opening_command
            && p.session == self.id
            && p.project == self.source.project
            && p.task == self.source.task
    }
    fn primary_accepted(
        &mut self,
        p: &PendingInteractiveTurn,
        turn: &str,
        deadline: Instant,
    ) -> Result<()> {
        if let Some(active) = &self.restored_turn {
            return if active.prompt == p.prompt && active.turn == turn {
                Ok(())
            } else {
                Err(Stale)
            };
        }
        self.source.edit_with_app(
            deadline,
            |db, task, app| records::accept(db, task, app, p, turn),
            |_| Ok(()),
        )?;
        self.restored_turn = Some(
            self.source
                .basis
                .retained
                .iter()
                .find(|r| r.turn == turn && r.prompt == p.prompt)
                .cloned()
                .ok_or(Unknown)?,
        );
        Ok(())
    }
    /// Only the actor can distinguish definite refusal before writing from an uncertain delivery.
    pub fn dispatch_primary_turn(
        &mut self,
        peer: &InteractiveMspSession,
        p: &PendingInteractiveTurn,
        deadline: Instant,
    ) -> Result<InteractiveReadStatus> {
        if !self.primary_owner(peer, p) || self.restored_turn.is_some() {
            return Err(Stale);
        }
        let bound = self
            .source
            .transaction
            .as_ref()
            .ok_or(Stale)?
            .navigation()
            .active_binding()
            .ok_or(Stale)?;
        if bound.prompt.as_deref() != Some(&p.prompt) {
            return Err(Stale);
        }
        // A second attempt must never reinterpret a spent ticket as a pre-write rejection.
        if p.issued.swap(true, std::sync::atomic::Ordering::AcqRel) {
            return Err(Stale);
        }
        let fold_until = || Instant::now() + std::time::Duration::from_secs(8);
        match peer.start_admitted(p, deadline) {
            Ok(receipt)
                if receipt.matches(p) && receipt.status() == InteractiveReadStatus::Accepted =>
            {
                self.primary_accepted(p, receipt.turn_id().ok_or(Unknown)?, fold_until())?;
                Ok(InteractiveReadStatus::Accepted)
            }
            Ok(_) => {
                self.primary_settle(p, None, "unknown", &[], None, fold_until())?;
                Ok(InteractiveReadStatus::Unconfirmed)
            }
            Err(_) => {
                p.dispatch.cancel();
                self.primary_settle(p, None, "not-sent", &[], None, fold_until())?;
                Ok(InteractiveReadStatus::Rejected)
            }
        }
    }
    fn primary_settle(
        &mut self,
        p: &PendingInteractiveTurn,
        turn: Option<&str>,
        status: &str,
        items: &[(String, String)],
        evidence: Option<&InteractiveTurnUpdate>,
        deadline: Instant,
    ) -> Result<()> {
        let terminal = matches!(status, "completed" | "failed" | "cancelled");
        let late_capture=self.late_report.as_ref().is_some_and(|(prompt,root)|prompt==&p.prompt && Some(root.as_str())==turn);
        let capture = if terminal && !late_capture {
            exec_turn::primary_changes(
                &self.source.roots,
                &self.source.workspace,
                self.workspace_root(),
                &p.files,
                deadline,
            )
            .ok()
        } else {
            None
        };
        self.source.edit_with_app(
            deadline,
            |db, task, app| {
                if let (Some(event),Some(root))=(evidence,turn){records::observe_chain(task,p,root,event.owned_turn_ids())?;
                    records::merge_observed_tools(db,task,p,root,event.tool_rows(),event.tools_truncated())?;
                }
                records::settle(db,task,app,p,turn,status,items,capture.as_ref(),evidence.and_then(|event|event.reason()),late_capture)?;
                if status == "not-sent" && p.queue.is_none() {
                    if let Some(capsule) = &p.recent {
                        recent_context::restage(task, capsule)?;
                    }
                }
                if terminal
                    && task["recentContext"]["autoPrepare"] == true
                    && task["recentContext"]["stagedDigest"].is_null()
                {
                    let count = task["recentContext"]["count"].as_u64().unwrap_or(4) as usize;
                    if let Ok(capsule) = recent_context::prepare(task, &p.session, count) {
                        task["recentContext"]["prepared"] = capsule;
                    }
                }
                Ok(())
            },
            |_| Ok(()),
        )?;
        self.restored_turn = None;
        self.recovery = !matches!(status, "completed" | "not-sent");
        self.source
            .transaction
            .as_ref()
            .ok_or(Unknown)?
            .bind(Some(&self.id), None)?;
        Ok(())
    }
    pub fn apply_primary_update(
        &mut self,
        peer: &InteractiveMspSession,
        p: &PendingInteractiveTurn,
        update: &InteractiveTurnUpdate,
        deadline: Instant,
    ) -> Result<()> {
        if !self.primary_owner(peer, p) || !update.matches(p) {
            return Err(Stale);
        }
        let sequence = update.sequence();
        if sequence == 0 || sequence <= p.observed.load(std::sync::atomic::Ordering::Acquire) {
            return Err(Stale);
        }
        let turn = update.turn_id();
        if update.follows_completed_turn() {
            self.reopen_completed_report(&p.prompt,turn.ok_or(Stale)?,deadline)?;
        }
        let items = update
            .assistant_items()
            .map(|(id, text)| (id.to_owned(), text.to_owned()))
            .collect::<Vec<_>>();
        let result = match update.status() {
            "accepted" => self.primary_accepted(p, turn.ok_or(Unknown)?, deadline),
            "running" => {
                let turn = turn.ok_or(Unknown)?;
                self.primary_accepted(p, turn, deadline)?;
                self.source.edit(deadline,|db,task|{
                    records::observe_chain(task,p,turn,update.owned_turn_ids())?;
                    records::merge_observed_tools(db,task,p,turn,update.tool_rows(),update.tools_truncated())?;
                    if !items.is_empty(){records::observe_items(db,task,p,turn,&items)?;}
                    Ok(())
                },|_|Ok(()))
            }
            "completed" | "failed" | "cancelled" => {
                self.primary_accepted(p, turn.ok_or(Unknown)?, deadline)?;
                self.primary_settle(p, turn, update.status(), &items, Some(update), deadline)
            }
            "unknown" => {
                let turn = self
                    .restored_turn
                    .as_ref()
                    .filter(|r| r.prompt == p.prompt)
                    .map(|r| r.turn.clone());
                if turn.is_some() && update.turn_id() != turn.as_deref() {
                    return Err(Stale);
                }
                self.primary_settle(
                    p,
                    turn.as_deref(),
                    "unknown",
                    if turn.is_some() { &items } else { &[] },
                    Some(update),deadline,
                )
            }
            _ => Err(Unsupported),
        };
        if result.is_ok() {
            p.observed
                .store(sequence, std::sync::atomic::Ordering::Release);
        }
        result
    }
    pub fn close_unconfirmed_primary(
        &mut self,
        peer: &InteractiveMspSession,
        p: &PendingInteractiveTurn,
        deadline: Instant,
    ) -> Result<()> {
        if !self.primary_owner(peer, p) || peer.terminal().is_none() {
            return Err(Stale);
        }
        let turn = self
            .restored_turn
            .as_ref()
            .filter(|r| r.prompt == p.prompt)
            .map(|r| r.turn.clone());
        self.primary_settle(p, turn.as_deref(), "unknown", &[], None, deadline)
    }
}
